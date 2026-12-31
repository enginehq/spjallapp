//! The call we are in, from joining to leaving.
//!
//! Two things are joined: the call in the chat, where the library says who is there and brings
//! the keys, and the call's server, which carries the sound and the pictures. Either connection
//! can be lost and come back without the other.

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use async_trait::async_trait;
use futures_util::StreamExt;
use futures_util::future::BoxFuture;
use futures_util::stream::{self, Stream};
use matrix_rtc_call::{
    CallEnd, CallIntent, CallJoinOptions, CallKind, CallStatus, ConnectionLossReason, GroupNotify,
    JOIN_BUDGET, RingConfig, RtcCall, RtcError, SignallingHealth,
};
use matrix_rtc_core::{
    IdentitySubject, JoinError, JoinedMembership, LeaveSessionParams, LiveKitTokenRequest,
    MatrixBackend, RtcIdentity, RtcTransport, SlotEncryption, TransportIntent,
};
use matrix_rtc_matrix_sdk::SdkMatrixBackend;
use matrix_rtc_transport::keys::{FrameKeyRing, MediaKeyHandler};
use matrix_rtc_transport::livekit::{LiveKitTarget, first_livekit, identity_mapper};
use matrix_sdk::Room;
use matrix_sdk_base::crypto::{IdentityState, IdentityStatusChange};
use spjallapp_call::{Call, Keys, Line, Profile, Scene, Seat};
use spjallapp_model::{ChatId, PersonId};
use tokio::sync::{Mutex, OwnedMutexGuard, mpsc, oneshot, watch};
use tokio::task::JoinSet;
use tokio::time::Instant;

use crate::ours::Ours;
use crate::view::{CallAsk, Current, Link, Somebody, Stage, Video, Why};
use crate::work::{Rtc, SLOT, is_private, now};
use crate::{Desk, ring, trust};

/// How long the call's server is tried, at the start and when it is lost.
const PATIENCE: Duration = Duration::from_secs(40);
/// How often it is looked whether the others see us again.
const LOOK_AGAIN: Duration = Duration::from_millis(500);
/// How long the library has to say itself that we are here, after it could again.
const SLOW: Duration = Duration::from_secs(2);

pub struct Plan {
    pub chat: ChatId,
    pub room: Room,
    pub rtc: Arc<Rtc>,
    pub private: bool,
    /// Nobody is in it yet, and the others are to be told.
    pub ring: bool,
    /// What says whether the invitation it answers is still open, just before the others are told
    /// that we come. When it is not, there is no call.
    pub answers: Option<Still>,
    pub video: bool,
    pub camera: bool,
    pub muted: bool,
    /// Changes when somebody's devices have.
    pub devices: watch::Receiver<u64>,
    /// Whose turn it is to be in the chat's call from this device. A call keeps it until it has
    /// been left, also when nobody waits for that any more.
    pub turn: Turn,
}

pub type Turn = Arc<Mutex<()>>;

pub type Still = Box<dyn FnOnce() -> oneshot::Receiver<bool> + Send + Sync>;

pub enum Wish {
    Leave,
    /// Stops here without telling the others: whoever asks does that.
    Drop,
    /// Something about what we send: see [`Ours::asked`].
    Ours(CallAsk),
}

type InChat = RtcCall<SdkMatrixBackend>;

/// Runs the call until it is over, and says why it is.
pub async fn run(
    desk: Arc<Desk>,
    mut plan: Plan,
    mut wishes: mpsc::UnboundedReceiver<Wish>,
) -> Why {
    let mut view = Current {
        chat: plan.chat.clone(),
        stage: Stage::Joining,
        people: Vec::new(),
        muted: plan.muted,
        camera: plan.camera,
        sharing: false,
        trouble: None,
    };
    let show = |view: &Current| {
        let view = Arc::new(view.clone());
        desk.change(|all| all.current = Some(view));
    };
    show(&view);

    // The user may be asked about the microphone, so it is opened while the call is joined.
    let mut ours = Ours::new(desk.options.media.clone(), plan.muted, plan.camera);

    let told = Arc::new(AtomicBool::new(false));
    let mut joining: BoxFuture<'static, _> = Box::pin(join(
        plan.rtc.clone(),
        plan.room.clone(),
        options(&plan, &desk),
        plan.answers.take(),
        plan.turn.clone(),
        told.clone(),
        #[cfg(feature = "testing")]
        desk.options.joining_takes,
    ));
    let joined = loop {
        tokio::select! {
            joined = &mut joining => break joined,
            wish = wishes.recv() => match wish {
                Some(Wish::Leave | Wish::Drop) | None => {
                    // Stopping halfway could leave us in the call for the others. It is left as
                    // soon as it is joined, and the chat's next call waits for that. Before the
                    // others are told there is nothing to leave.
                    if told.load(Ordering::SeqCst) {
                        let room = plan.room.clone();
                        tokio::spawn(async move {
                            if let Ok((call, turn)) = joining.await {
                                leave(Arc::new(call), room, turn).await;
                            }
                        });
                    }
                    return Why::Left;
                }
                Some(Wish::Ours(ask)) => ours.asked(ask),
            },
        }
        ours.show(&mut view);
        show(&view);
    };
    let (call, turn) = match joined {
        Ok((call, turn)) => (Arc::new(call), turn),
        Err(why) => return why,
    };
    // It ends with the call: nobody is to be woken for one that was given up.
    let mut waking = JoinSet::new();
    if plan.ring {
        let until = now() + desk.options.ring_for.as_millis() as u64;
        let ring = spjallapp_push::Ring { rings: plan.private, video: plan.video, until };
        waking.spawn(ring::wake(plan.room.clone(), ring));
    }
    let live = match Live::new(desk.clone(), &mut plan, view, call.clone(), ours).await {
        Ok(live) => live,
        Err(error) => {
            let why = over(&call).await;
            tokio::spawn(leave(call, plan.room.clone(), turn));
            return why.unwrap_or_else(|| Why::Failed(format!("{error:#}").into()));
        }
    };
    live.run(&mut plan, wishes, turn).await
}

fn options(plan: &Plan, desk: &Desk) -> CallJoinOptions {
    let intent = if plan.video { CallIntent::Video } else { CallIntent::Audio };
    let said = Some(intent.as_str().to_owned());
    let lifetime_ms = Some(desk.options.ring_for.as_millis() as u64);
    let kind = match (plan.private, plan.ring) {
        (true, true) => CallKind::Direct { ring: Some(RingConfig { lifetime_ms, intent: said }) },
        (true, false) => CallKind::Direct { ring: None },
        (false, true) => CallKind::Group {
            notify: Some(GroupNotify { intent: said, lifetime_ms, ..Default::default() }),
        },
        (false, false) => CallKind::Group { notify: None },
    };
    let gone_after = desk.options.gone_after.as_millis() as u64;
    let mut options = CallJoinOptions::new().kind(kind).intent(intent);
    options.join = options
        .join
        .encryption_config(desk.options.keys.clone())
        .keep_alive_timeout_ms(gone_after)
        .keep_alive_interval_ms(gone_after / 3);
    options
}

/// Joins the call in the chat, and makes the chat able to have one first. `told` becomes true just
/// before the others are told: until then this can be dropped, and nothing has happened.
async fn join(
    rtc: Arc<Rtc>,
    room: Room,
    options: CallJoinOptions,
    answers: Option<Still>,
    turn: Turn,
    told: Arc<AtomicBool>,
    #[cfg(feature = "testing")] takes: Duration,
) -> Result<(InChat, OwnedMutexGuard<()>), Why> {
    let turn = turn.lock_owned().await;
    match room.latest_encryption_state().await {
        Ok(state) if state.is_encrypted() => {}
        Ok(_) => return Err(Why::NotEncrypted),
        Err(error) => return Err(Why::Failed(error.to_string().into())),
    }
    let open = async {
        rtc.seeded().await;
        let is_open = async || rtc.slot_state(SLOT).await.is_some_and(|slot| slot.is_open());
        if is_open().await {
            return Ok(());
        }
        let encryption =
            SlotEncryption { encryption_type: "m.per_member".into(), extra: Default::default() };
        if let Err(error) = rtc.open_slot(SLOT, "m.call", Some(encryption)).await {
            // Somebody else may have done it in the meantime.
            if !is_open().await {
                return Err(error);
            }
        }
        // The library reads it from the server again when it hears of it, and does not say when
        // it has. Before that it would take us out of the call again: it is not open yet.
        while !is_open().await {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        Ok(())
    };
    match tokio::time::timeout(JOIN_BUDGET, open).await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => return Err(why(&error)),
        Err(_) => return Err(Why::Failed("the chat could not be made ready for calls".into())),
    }
    #[cfg(feature = "testing")]
    tokio::time::sleep(takes).await;
    // All of that can take long. In the meantime the caller may have given up, or another device of
    // ours may have answered or declined.
    if let Some(still) = answers
        && !still().await.unwrap_or(false)
    {
        return Err(Why::Nobody);
    }
    told.store(true, Ordering::SeqCst);
    let call = rtc.join_call(options).await.map_err(|error| why(&error))?;
    // What the server says of the chat has no say in this.
    if !call.encrypts_media().await {
        // A call that is over does not encrypt anything either.
        let why = over(&call).await.unwrap_or(Why::NotEncrypted);
        tokio::spawn(leave(Arc::new(call), room, turn));
        return Err(why);
    }
    Ok((call, turn))
}

/// Why the call is over, if it is. That something is wrong with it can show a moment before that.
async fn over(call: &InChat) -> Option<Why> {
    let mut status = call.subscribe_status();
    let end = status.wait_for(|status| matches!(status, CallStatus::Ended { .. }));
    let end = tokio::time::timeout(Duration::from_secs(1), end).await;
    match &*end.ok()?.ok()? {
        CallStatus::Ended { reason } => Some(ended(reason.clone())),
        _ => None,
    }
}

fn why(error: &RtcError) -> Why {
    log::warn!("joining: {error}");
    let text = error.to_string();
    if text.contains("M_FORBIDDEN") {
        return Why::NotAllowed;
    }
    match error {
        RtcError::Join(JoinError::TimedOut) => Why::Lost,
        _ => Why::Failed(text.into()),
    }
}

/// Where the library puts the keys it gets.
struct Ring(Keys);

#[async_trait]
impl FrameKeyRing for Ring {
    fn ring_size(&self) -> u16 {
        Keys::SLOTS
    }

    async fn set_key(&self, identity: &str, index: u8, key: Vec<u8>) -> bool {
        self.0.set(identity, index, key)
    }
}

struct Live {
    desk: Arc<Desk>,
    view: Current,
    call: Arc<InChat>,
    me: PersonId,
    server: String,
    keys: Keys,
    /// The connection to the call's server, and how many there have been.
    line: Option<(Arc<Call>, watch::Receiver<Scene>)>,
    lines: u64,
    dialing: Option<BoxFuture<'static, Result<(Call, watch::Receiver<Scene>)>>>,
    /// When we give up on the call's server.
    until: Option<Instant>,
    /// Who may be heard, by their names for the call's server, and everybody else in the call.
    members: Vec<Member>,
    /// Whose keys are others than before: see [`Somebody::changed`].
    changed: HashSet<PersonId>,
    /// Whether anybody else has been in the call.
    met: bool,
    /// The others do not see us in the call any more, because the chat's server has not heard from
    /// us. Then we do not hear either who comes and goes, and send nothing.
    lapsed: bool,
    ours: Ours,
}

/// Whether the others still see us in the call. They only do for as long as the chat's server hears
/// from us now and then.
struct Presence {
    lapsed: watch::Receiver<bool>,
    signalling: watch::Receiver<SignallingHealth>,
    away: Away,
}

impl Presence {
    /// Nothing when we are out of the call.
    async fn of(call: &InChat) -> Option<Self> {
        let lapsed = call.subscribe_own_membership_lapsed().await?;
        let signalling = call.subscribe_signalling_health().await;
        Some(Self { lapsed, signalling, away: Away::default() })
    }

    /// Fails when we are out of the call, which its status says as well.
    async fn changed(&mut self) -> Result<(), watch::error::RecvError> {
        tokio::select! {
            changed = self.lapsed.changed() => changed,
            changed = self.signalling.changed() => changed,
        }
    }

    async fn has_lapsed(
        &mut self,
        call: &InChat,
        members: &watch::Receiver<Vec<JoinedMembership>>,
    ) -> bool {
        let said = call.membership_event_id().await;
        let sight = Sight {
            lapsed: *self.lapsed.borrow_and_update(),
            reachable: *self.signalling.borrow_and_update() == SignallingHealth::Reachable,
            listed: (members.borrow().iter())
                .find(|member| member.member_id == call.member_id())
                .map(|member| member.membership_event_id.clone()),
            said,
        };
        let away = self.away.look(&sight, Instant::now());
        if away == Some(Again::Say)
            && let TransportIntent::Publish(transport) = call.transport()
        {
            log::info!("we were away, and nobody has said since that we are here: saying it");
            call.media_status_reporter().moved(transport.clone());
        }
        away.is_some()
    }
}

/// What can be seen of our own membership.
struct Sight {
    /// It has run out by our clock. This ends as soon as the library begins to tell the server that
    /// we are here, and not only when the server has heard it.
    lapsed: bool,
    reachable: bool,
    /// The event that says that we are in the call: the last one we sent, and the one the server
    /// gave us, if we are among those in the call.
    said: Option<String>,
    listed: Option<Option<String>>,
}

/// Whether we are out of the call for the others, for all we know.
#[derive(Default)]
struct Away {
    /// We have been among those in the call.
    was_there: bool,
    /// Since we are away: the last event that said that we are here.
    old: Option<Option<String>>,
    /// Since when nothing but another such event is missing.
    waits: Option<Instant>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Again {
    /// Whatever is to be done is being done.
    Wait,
    /// Our membership has to be sent again.
    Say,
}

impl Away {
    /// Nothing when we are in the call. After we were away, only an event that was sent since, and
    /// that the server has given back to us, says so: the old one may have been undone already,
    /// without our having heard of it.
    fn look(&mut self, sight: &Sight, now: Instant) -> Option<Again> {
        self.was_there |= sight.listed.is_some();
        let gone = sight.lapsed || self.was_there && sight.listed.is_none();
        if self.old.is_none() && gone {
            self.old = Some(sight.said.clone());
        }
        let old = self.old.as_ref()?;
        let could_be = !gone && sight.reachable;
        if could_be && sight.listed.as_ref() == Some(&sight.said) && sight.said != *old {
            *self = Self { was_there: true, ..Self::default() };
            return None;
        }
        // The library does not send it again when the server still knew of us after all.
        if !could_be || sight.said != *old {
            self.waits = None;
            return Some(Again::Wait);
        }
        if now - *self.waits.get_or_insert(now) < SLOW {
            return Some(Again::Wait);
        }
        self.waits = Some(now);
        Some(Again::Say)
    }
}

struct Member {
    id: Arc<str>,
    person: PersonId,
    /// Their name for the call's server; nothing when they may not be heard.
    who: Option<String>,
}

impl Live {
    async fn new(
        desk: Arc<Desk>,
        plan: &mut Plan,
        view: Current,
        call: Arc<InChat>,
        ours: Ours,
    ) -> Result<Self> {
        let TransportIntent::Publish(transport) = call.transport().clone() else {
            bail!("the server has no calls");
        };
        let user = plan.room.own_user_id().to_owned();
        let mapper = identity_mapper();
        let me = mapper(&IdentitySubject {
            user_id: user.as_str(),
            device_id: None,
            member_id: call.member_id(),
            transports: std::slice::from_ref(&transport),
        });
        let Some(RtcIdentity::Single(me)) = me else { bail!("no name for the call's server") };
        let server = server_of(std::slice::from_ref(&transport), user.as_str())
            .context("the call's server is of an unknown kind")?;

        // In this order: a key that comes before the names are known is filed under a name that
        // nobody has.
        let keys = Keys::new();
        #[cfg(feature = "testing")]
        desk.keys.lock().unwrap().replace(keys.clone());
        let handler = Arc::new(MediaKeyHandler::with_ring(Arc::new(Ring(keys.clone()))));
        handler.set_key_discard_listener(Box::new(|key| log::warn!("a key was refused: {key:?}")));
        let sender = keys.clone();
        handler.set_local_sender(me.clone(), Box::new(move |index| sender.send_under(index)));
        call.set_encryption_identity_mapper(mapper, me.clone()).await;
        if !call.set_encryption_signal_handler(handler).await
            || !call.replay_encryption_keys().await
        {
            bail!("the call ended while it was joined");
        }
        Ok(Self {
            desk,
            view,
            call,
            me: PersonId::from(user.as_str()),
            server,
            keys,
            line: None,
            lines: 0,
            dialing: None,
            until: None,
            members: Vec::new(),
            changed: HashSet::new(),
            met: false,
            lapsed: false,
            ours,
        })
    }

    async fn run(
        mut self,
        plan: &mut Plan,
        mut wishes: mpsc::UnboundedReceiver<Wish>,
        turn: OwnedMutexGuard<()>,
    ) -> Why {
        let mut members = self.call.subscribe_memberships().await;
        let mut status = self.call.subscribe_status();
        let mut presence = Presence::of(&self.call).await;
        let mut info = plan.room.subscribe_info();
        let mut identities = identities(plan.room.clone()).boxed().fuse();
        let there = members.borrow_and_update().clone();
        self.meet(plan, &there).await;
        self.met = self.others();
        loop {
            if let CallStatus::Ended { reason } = status.borrow_and_update().clone() {
                tokio::spawn(leave(self.call.clone(), plan.room.clone(), turn));
                return ended(reason);
            }
            if let Some(presence) = &mut presence {
                self.lapsed = presence.has_lapsed(&self.call, &members).await;
            }
            self.advance(plan);
            self.show(&status);
            let scene = async {
                match &mut self.line {
                    Some((_, scene)) => scene.changed().await.is_ok(),
                    None => std::future::pending().await,
                }
            };
            let dialed = async {
                match &mut self.dialing {
                    Some(dialing) => dialing.await,
                    None => std::future::pending().await,
                }
            };
            let lapse = async {
                match &mut presence {
                    Some(presence) => presence.changed().await,
                    None => std::future::pending().await,
                }
            };
            let until = self.until;
            tokio::select! {
                wish = wishes.recv() => match wish {
                    Some(Wish::Leave) | None => {
                        self.hush();
                        tokio::spawn(leave(self.call.clone(), plan.room.clone(), turn));
                        return Why::Left;
                    }
                    Some(Wish::Drop) => return Why::Left,
                    Some(Wish::Ours(ask)) => self.ours.asked(ask),
                },
                lapse = lapse => if lapse.is_err() {
                    presence = None;
                },
                // Being back is said by the server's list, which can come before the library knows
                // that it is about us.
                () = tokio::time::sleep(LOOK_AGAIN), if self.lapsed => {}
                // Whichever of these comes first sees all that has changed by then, so all lead to
                // the same.
                Some(()) = async { tokio::select! {
                    changed = members.changed() => changed.ok(),
                    changed = plan.devices.changed() => changed.ok(),
                    // The chat may turn out to be private.
                    changed = info.next() => changed.map(|_| ()),
                } } => {
                    let there = members.borrow_and_update().clone();
                    self.meet(plan, &there).await;
                    if self.deserted(plan).await {
                        self.hush();
                        tokio::spawn(leave(self.call.clone(), plan.room.clone(), turn));
                        return Why::OtherLeft;
                    }
                }
                Some(changes) = identities.next() => self.identities(changes),
                Ok(()) = status.changed() => {}
                _ = scene => self.scene(),
                dialed = dialed => {
                    self.dialing = None;
                    match dialed {
                        Ok((call, scene)) => self.connected(call, scene),
                        // `advance` tries again until the time is up.
                        Err(error) => log::warn!("the call's server: {error:#}"),
                    }
                }
                () = self.ours.step() => {}
                () = async { tokio::time::sleep_until(until.unwrap()).await }, if until.is_some() => {
                    self.until = None;
                    self.dialing = None;
                    // The library leaves the chat's call, and says when.
                    self.call.media_status_reporter()
                        .lost(ConnectionLossReason::Budget, "the call's server");
                }
            }
        }
    }

    /// Who is in the call, and who of them may be heard.
    async fn meet(&mut self, plan: &Plan, members: &[JoinedMembership]) {
        let client = plan.room.client();
        let mapper = identity_mapper();
        self.members.clear();
        #[cfg(feature = "testing")]
        self.desk.names.lock().unwrap().clear();
        for member in members {
            if member.member_id == self.call.member_id() {
                continue;
            }
            let who = mapper(&IdentitySubject {
                user_id: &member.sender,
                device_id: member.origin.sender_device_id(),
                member_id: &member.member_id,
                transports: &member.transports,
            });
            let trusted = trust::trusted(&client, member).await;
            if !trusted {
                log::warn!("a device of {} is not signed: it is not heard", member.sender);
            }
            if server_of(&member.transports, &member.sender).as_ref() != Some(&self.server) {
                log::warn!(
                    "{} sends to another server, which Spjallapp does not go to",
                    member.sender
                );
            }
            let who = match who {
                Some(RtcIdentity::Single(who)) if trusted => Some(who),
                _ => None,
            };
            let id: Arc<str> = member.member_id.as_str().into();
            #[cfg(feature = "testing")]
            if let Some(who) = &who {
                self.desk.names.lock().unwrap().insert(id.clone(), who.clone());
            }
            self.members.push(Member { id, person: PersonId::from(member.sender.as_str()), who });
        }
        self.let_in();
    }

    fn identities(&mut self, changes: Vec<IdentityStatusChange>) {
        for IdentityStatusChange { user_id, changed_to } in changes {
            let person = PersonId::from(user_id.as_str());
            match changed_to {
                IdentityState::PinViolation | IdentityState::VerificationViolation => {
                    log::warn!("{user_id} has other keys than before");
                    self.changed.insert(person);
                }
                IdentityState::Pinned | IdentityState::Verified => {
                    self.changed.remove(&person);
                }
            }
        }
    }

    fn others(&self) -> bool {
        self.members.iter().any(|member| member.person != self.me)
    }

    /// The library ends a private call when the other one has left. We may have joined before we
    /// knew that the chat is private, and then it takes the call for a group's, which goes on.
    async fn deserted(&mut self, plan: &Plan) -> bool {
        let others = self.others();
        self.met |= others;
        !plan.private && self.met && !others && is_private(&plan.room).await
    }

    fn let_in(&self) {
        if let Some((line, _)) = &self.line {
            let who: HashSet<_> = self.members.iter().filter_map(|m| m.who.clone()).collect();
            line.let_in(who);
        }
    }

    fn connected(&mut self, call: Call, scene: watch::Receiver<Scene>) {
        self.lines += 1;
        let call = Arc::new(call);
        #[cfg(feature = "testing")]
        self.desk.call.lock().unwrap().replace(call.clone());
        self.line = Some((call, scene));
        self.until = None;
        self.let_in();
        self.call.media_status_reporter().connected();
    }

    fn scene(&mut self) {
        let Some((_, scene)) = &mut self.line else { return };
        let line = scene.borrow_and_update().line.clone();
        match line {
            Line::Up => self.call.media_status_reporter().degraded(false),
            Line::Down => self.call.media_status_reporter().degraded(true),
            Line::Ended(why) => {
                log::warn!("the call's server is gone: {why}");
                self.line = None;
                self.ours.disconnected();
                self.call.media_status_reporter().degraded(true);
            }
        }
    }

    /// Takes everything one step nearer to how it should be. What takes time is done beside.
    fn advance(&mut self, plan: &Plan) {
        // The sound first: it is also what the others are heard with.
        if self.line.is_none() && self.dialing.is_none() && (self.lines > 0 || self.ours.can_hear())
        {
            self.until.get_or_insert_with(|| Instant::now() + PATIENCE);
            self.dialing = Some(Box::pin(dial(
                plan.rtc.clone(),
                self.call.transport().clone(),
                self.call.member_id().to_owned(),
                plan.room.own_user_id().to_string(),
                self.keys.clone(),
            )));
        }
        let codecs = self.line.as_ref().map(|(_, scene)| scene.borrow().codecs).unwrap_or_default();
        let call = self.line.as_ref().map(|(call, _)| call);
        self.ours.advance(call, self.lapsed, |kind| Profile::Tuned(codecs.of(kind)));
    }

    fn hush(&mut self) {
        self.ours.hush(self.line.as_ref().map(|(call, _)| call));
    }

    fn show(&mut self, status: &watch::Receiver<CallStatus>) {
        let scene = self.line.as_ref().map(|(_, scene)| scene.borrow().clone());
        let up = scene.as_ref().is_some_and(|scene| scene.line == Line::Up);
        self.view.stage = match &*status.borrow() {
            CallStatus::Connecting if self.lines > 0 && !up => Stage::Lost,
            CallStatus::Connecting | CallStatus::Ended { .. } => Stage::Joining,
            _ if self.lapsed => Stage::Lost,
            CallStatus::Calling { .. } => Stage::Calling,
            CallStatus::Connected { .. } if !up => Stage::Lost,
            CallStatus::Connected { since_ms, .. } => Stage::On { since: *since_ms },
        };
        self.ours.show(&mut self.view);
        let scene = scene.unwrap_or_default();
        let (camera, screen) = self.ours.seen();
        let theirs = |video: Option<spjallapp_call::RemoteVideo>| {
            let video = video?;
            Some(Video { id: video.id.into(), track: video.track })
        };
        let me = Somebody {
            id: self.call.member_id().into(),
            person: self.me.clone(),
            mine: true,
            muted: self.view.muted,
            speaking: scene.speaking && !self.view.muted,
            link: Link::Ok,
            changed: false,
            camera,
            screen,
        };
        let others = self.members.iter().map(|member| {
            let heard = scene.members.iter().find(|heard| Some(&heard.who) == member.who.as_ref());
            let heard = heard.cloned();
            Somebody {
                id: member.id.clone(),
                person: member.person.clone(),
                mine: false,
                muted: heard.as_ref().is_none_or(|heard| heard.muted),
                speaking: heard.as_ref().is_some_and(|heard| heard.speaking),
                link: match (&member.who, &heard) {
                    (None, _) => Link::Untrusted,
                    (_, None) => Link::Coming,
                    (_, Some(heard)) if !heard.has_key => Link::WaitingForKey,
                    _ => Link::Ok,
                },
                changed: self.changed.contains(&member.person),
                camera: heard.as_ref().and_then(|heard| theirs(heard.camera.clone())),
                screen: heard.and_then(|heard| theirs(heard.screen)),
            }
        });
        self.view.people = std::iter::once(me).chain(others).collect();
        let view = Arc::new(self.view.clone());
        self.desk.change(|all| all.current = Some(view));
    }
}

impl Drop for Live {
    /// However it ended, the microphone is off now.
    fn drop(&mut self) {
        self.hush();
        let Some((line, _)) = self.line.take() else { return };
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move { line.leave().await });
        }
    }
}

/// Leaves, and keeps the turn until the server knows it. The library only says that a call ended
/// before it has left it, and stops leaving when its object goes. So that is kept until then too.
async fn leave(call: Arc<InChat>, room: Room, _turn: OwnedMutexGuard<()>) {
    // Fails when it has ended by itself.
    let _ = call.leave(LeaveSessionParams::new()).await;
    let gone = async {
        while call.subscribe_own_membership_lapsed().await.is_some() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    let _ = tokio::time::timeout(Duration::from_secs(30), gone).await;
    // It is said once. If it did not get there, the server misses us some time later.
    let known = async {
        while !ring::has_left(&room, call.member_id()) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    let _ = tokio::time::timeout(Duration::from_secs(5), known).await;
}

fn ended(reason: CallEnd) -> Why {
    match reason {
        CallEnd::Left | CallEnd::SlotClosed => Why::Left,
        CallEnd::Declined => Why::Declined,
        CallEnd::Unanswered => Why::NoAnswer,
        CallEnd::RingNotSent => Why::NotReached,
        CallEnd::OthersLeft => Why::OtherLeft,
        CallEnd::Empty => Why::Nobody,
        CallEnd::ConnectionClosed { .. } => Why::Lost,
    }
}

/// Says whose keys are others than before in this chat: first how it is now, then what changes. It
/// may have to ask the server who is in the chat, and the call does not wait for that.
fn identities(room: Room) -> impl Stream<Item = Vec<IdentityStatusChange>> {
    let changes = stream::once(async move {
        room.subscribe_to_identity_status_changes()
            .await
            .inspect_err(|error| log::warn!("whose keys have changed: {error}"))
            .ok()
    });
    changes.filter_map(std::future::ready).flatten()
}

/// The call's server somebody sends to.
fn server_of(transports: &[RtcTransport], person: &str) -> Option<String> {
    match LiveKitTarget::for_transport(first_livekit(transports)?, person) {
        LiveKitTarget::CsApi { url, .. } => Some(url),
        LiveKitTarget::SfuGet { .. } => None,
    }
}

/// Gets the permission from our own server, and joins on the call's server. Tried until it works:
/// the caller knows when to give up.
async fn dial(
    rtc: Arc<Rtc>,
    transport: TransportIntent,
    member_id: String,
    user: String,
    keys: Keys,
) -> Result<(Call, watch::Receiver<Scene>)> {
    let TransportIntent::Publish(RtcTransport::LiveKit(transport)) = transport else {
        bail!("no server for the call");
    };
    let url = transport.url().context("the call's server has no address")?.to_owned();
    let request = LiveKitTokenRequest {
        server_name: Some(transport.sfu_server_name(&user).to_owned()),
        url: url.clone(),
        room_id: rtc.room_id().to_owned(),
        slot_id: SLOT.to_owned(),
        member_id,
    };
    let mut pause = Duration::from_millis(250);
    loop {
        // A new permission every time: an old one may have run out.
        let tried = async {
            let token = rtc
                .backend()
                .livekit_token(&request)
                .await
                .map_err(|error| anyhow!("{error}"))
                .context("the permission to join")?;
            Call::sit(Seat { url: url.clone(), token, keys: keys.clone() }).await
        };
        match tried.await {
            Ok(call) => return Ok(call),
            Err(error) => log::warn!("the call's server: {error:#}"),
        }
        tokio::time::sleep(pause).await;
        pause = (pause * 2).min(Duration::from_secs(4));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sight(lapsed: bool, reachable: bool, said: &str, listed: Option<&str>) -> Sight {
        let listed = listed.map(|event| Some(event.to_owned()));
        Sight { lapsed, reachable, said: Some(said.into()), listed }
    }

    #[test]
    fn who_was_away_is_back_when_the_server_says_so() {
        let mut away = Away::default();
        let start = Instant::now();
        let mut look = |sight: Sight, ms| away.look(&sight, start + Duration::from_millis(ms));
        assert_eq!(look(sight(false, true, "$1", None), 0), None, "just joined");
        assert_eq!(look(sight(false, true, "$1", Some("$1")), 1), None);
        // A short loss of the connection is none for the others.
        assert_eq!(look(sight(false, false, "$1", Some("$1")), 2), None);
        assert_eq!(look(sight(true, false, "$1", Some("$1")), 3), Some(Again::Wait));
        // The library begins to say that we are here, and takes us for present.
        assert_eq!(look(sight(false, false, "$1", Some("$1")), 4), Some(Again::Wait));
        assert_eq!(look(sight(false, true, "$1", Some("$1")), 5), Some(Again::Wait));
        // The server had taken us out, and only now we hear it.
        assert_eq!(look(sight(false, true, "$1", None), 6), Some(Again::Wait));
        assert_eq!(look(sight(false, true, "$2", None), 7), Some(Again::Wait));
        assert_eq!(look(sight(false, true, "$2", Some("$2")), 8), None);
        // And so it is every time.
        assert_eq!(look(sight(false, true, "$2", None), 9), Some(Again::Wait));
        assert_eq!(look(sight(false, true, "$2", Some("$2")), 10), Some(Again::Wait));
        assert_eq!(look(sight(false, true, "$3", Some("$2")), 11), Some(Again::Wait));
        assert_eq!(look(sight(false, true, "$3", Some("$3")), 12), None);
    }

    #[test]
    fn who_was_away_says_so_if_nobody_else_does() {
        let mut away = Away::default();
        let start = Instant::now();
        let mut look = |sight: Sight, ms| away.look(&sight, start + Duration::from_millis(ms));
        assert_eq!(look(sight(true, true, "$1", Some("$1")), 0), Some(Again::Wait));
        assert_eq!(look(sight(false, true, "$1", Some("$1")), 10), Some(Again::Wait));
        assert_eq!(look(sight(false, true, "$1", Some("$1")), 1000), Some(Again::Wait));
        assert_eq!(look(sight(false, true, "$1", Some("$1")), 2010), Some(Again::Say));
        assert_eq!(look(sight(false, true, "$1", Some("$1")), 2510), Some(Again::Wait), "once");
        assert_eq!(look(sight(false, true, "$2", Some("$1")), 3000), Some(Again::Wait));
        assert_eq!(look(sight(false, true, "$2", Some("$2")), 3010), None);
    }
}
