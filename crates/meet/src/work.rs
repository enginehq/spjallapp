//! Follows every chat's calls, and holds the one we are in.

use std::collections::{BTreeMap, HashMap};
use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use futures_util::FutureExt;
use futures_util::future::join_all;
use matrix_rtc_call::{CallIntent, RtcClient, RtcRoom};
use matrix_rtc_core::compat::MembershipFormat;
use matrix_rtc_core::{JoinedMembership, RoomOptions};
use matrix_rtc_matrix_sdk::SdkMatrixBackend;
use matrix_sdk::ruma::OwnedRoomId;
use matrix_sdk::{Client, Room, RoomState};
use spjallapp_model::{ChatId, Millis, PersonId};
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::{AbortHandle, JoinSet};

use crate::Desk;
use crate::current::{self, Plan, Still, Turn, Wish};
use crate::ring::{self, Present};
use crate::trust;
use crate::view::{CallAsk, CallsView, Ended, Invite, Ongoing, Why};

/// The one call a chat has.
pub const SLOT: &str = "m.call#room";

/// How long the server may take to tell the others that we left, for whoever waits for that.
const GOODBYE: Duration = Duration::from_secs(4);

/// Whoever leaves so soon after we came was on the way out: somebody who has hung up and calls again
/// at once is faster than the other's goodbye.
const JUST_LEFT: Duration = Duration::from_secs(3);

pub type Rtc = RtcRoom<SdkMatrixBackend>;

pub enum Order {
    Ask(CallAsk),
    /// Leaves, and says when that is done.
    Leave(oneshot::Sender<()>),
    Stop(oneshot::Sender<()>),
}

enum News {
    /// Chats may have come or gone.
    Chats,
    Chat(OwnedRoomId),
    /// Something about somebody's devices.
    Devices,
    /// Asks whether an invitation that is being answered here is still open.
    Still(OwnedRoomId, Arc<str>, oneshot::Sender<bool>),
    /// Our call number so-and-so is over.
    Over(u64, Why),
}

/// Does the work for whoever is signed in, one account after another.
pub async fn run(
    desk: Arc<Desk>,
    mut client: watch::Receiver<Option<Client>>,
    mut orders: mpsc::UnboundedReceiver<Order>,
) {
    loop {
        let now = client.borrow_and_update().clone();
        let stop = match now {
            Some(now) => {
                let mut house = House::new(desk.clone(), now);
                tokio::select! {
                    stop = house.live(&mut orders) => stop,
                    changed = client.changed() => {
                        if changed.is_err() { return }
                        None
                    }
                }
            }
            None => tokio::select! {
                order = orders.recv() => match order {
                    Some(Order::Stop(done)) => Some(done),
                    Some(Order::Ask(_)) => None,
                    Some(Order::Leave(done)) => {
                        let _ = done.send(());
                        None
                    }
                    None => return,
                },
                changed = client.changed() => {
                    if changed.is_err() { return }
                    None
                }
            },
        };
        desk.change(|view| *view = CallsView::default());
        if let Some(done) = stop {
            let _ = done.send(());
            return;
        }
    }
}

/// Everything for one account. Dropping it ends it.
struct House {
    desk: Arc<Desk>,
    client: Client,
    rtc: RtcClient<SdkMatrixBackend>,
    chats: HashMap<OwnedRoomId, Chat>,
    current: Option<Running>,
    /// Invitations that need no answer any more, until they run out: those we declined here,
    /// before the server has said so, and those that we answered, on any device.
    settled: HashMap<String, Millis>,
    /// Those of them that another device of ours has answered.
    elsewhere: HashMap<String, Millis>,
    count: u64,
    news: mpsc::UnboundedSender<News>,
    heard: mpsc::UnboundedReceiver<News>,
    /// Goes up when somebody's devices change.
    devices: watch::Sender<u64>,
    /// What runs for as long as this does.
    tasks: JoinSet<()>,
}

struct Chat {
    room: Room,
    /// Open only while there is a call: it asks the server for things at every message.
    rtc: Option<Arc<Rtc>>,
    members: watch::Receiver<Vec<JoinedMembership>>,
    /// When each of them joined. What the event says moves when it is sent again.
    since: HashMap<String, Millis>,
    call: Option<Ongoing>,
    invite: Option<(Invite, ring::Call)>,
    /// The invitations that nobody else has settled: neither another device of ours nor whoever
    /// called. While this device is on its way into the call, that is how it knows.
    open: Vec<String>,
    follows: Vec<AbortHandle>,
    /// Taken for as long as this device is in the call, or on its way in or out.
    turn: Turn,
}

impl Drop for Chat {
    fn drop(&mut self) {
        for task in &self.follows {
            task.abort();
        }
    }
}

/// Whether joining tells the others.
#[derive(Clone, Copy, PartialEq)]
enum Ring {
    Never,
    /// If nobody is there yet.
    First,
    Always,
}

/// How a call is joined.
struct How {
    ring: Ring,
    /// The invitation it answers.
    answers: Option<Arc<str>>,
    video: bool,
    camera: bool,
    muted: bool,
}

impl How {
    fn new(ring: Ring, video: bool, camera: bool) -> Self {
        Self { ring, answers: None, video, camera, muted: false }
    }
}

/// The call we are in.
struct Running {
    number: u64,
    chat: OwnedRoomId,
    /// We have asked to be out of it. However it ends now, that is why.
    left: bool,
    /// It was to ring, but somebody seemed to be in it already: with the camera or not.
    unrung: Option<bool>,
    began: Instant,
    wishes: mpsc::UnboundedSender<Wish>,
    task: AbortHandle,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl House {
    fn new(desk: Arc<Desk>, client: Client) -> Self {
        let (news, heard) = mpsc::unbounded_channel();
        let mut tasks = JoinSet::new();
        let tell = news.clone();
        tasks.spawn(trust::watch(client.clone(), move || {
            let _ = tell.send(News::Devices);
        }));
        let tell = news.clone();
        let mut updates = client.subscribe_to_all_room_updates();
        tasks.spawn(async move {
            while !matches!(updates.recv().await, Err(RecvError::Closed)) {
                if tell.send(News::Chats).is_err() {
                    return;
                }
            }
        });
        let _ = news.send(News::Chats);
        Self {
            rtc: RtcClient::new(Arc::new(SdkMatrixBackend::new(client.clone()))),
            chats: HashMap::new(),
            current: None,
            settled: HashMap::new(),
            elsewhere: HashMap::new(),
            count: 0,
            devices: watch::channel(0).0,
            desk,
            client,
            news,
            heard,
            tasks,
        }
    }

    /// Until it is asked to stop.
    async fn live(
        &mut self,
        orders: &mut mpsc::UnboundedReceiver<Order>,
    ) -> Option<oneshot::Sender<()>> {
        loop {
            self.settled.retain(|_, until| now() < *until);
            self.elsewhere.retain(|_, until| now() < *until);
            // When the next call has rung for long enough.
            let next =
                self.chats.values().filter_map(|chat| Some(chat.invite.as_ref()?.0.until)).min();
            let rung = Duration::from_millis(next.unwrap_or(Millis::MAX / 2).saturating_sub(now()));
            tokio::select! {
                order = orders.recv() => match order? {
                    Order::Ask(ask) => self.ask(ask).await,
                    Order::Leave(done) => {
                        self.leave().await;
                        // Beside, so that the next call can be asked for meanwhile.
                        let turns = self.chats.values().map(|chat| chat.turn.clone());
                        let known = turns.map(|turn| async move { drop(turn.lock().await) });
                        let known = join_all(known.collect::<Vec<_>>());
                        self.tasks.spawn(async move {
                            let _ = tokio::time::timeout(GOODBYE, known).await;
                            let _ = done.send(());
                        });
                    }
                    Order::Stop(done) => {
                        self.stop().await;
                        return Some(done);
                    }
                },
                Some(news) = self.heard.recv() => self.hear(news).await,
                // They are kept until they are asked for.
                Some(done) = self.tasks.join_next() => if let Err(error) = done
                    && error.is_panic()
                {
                    log::error!("{error}");
                },
                () = tokio::time::sleep(rung), if next.is_some() => {
                    let ringing = self.chats.iter().filter(|(_, chat)| chat.invite.is_some());
                    for id in ringing.map(|(id, _)| id.clone()).collect::<Vec<_>>() {
                        self.look(&id).await;
                    }
                }
            }
            self.show();
        }
    }

    async fn hear(&mut self, news: News) {
        match news {
            News::Chats => {
                self.chats.retain(|_, chat| chat.room.state() == RoomState::Joined);
                let current = self.current.as_ref();
                if current.is_some_and(|current| !self.chats.contains_key(&current.chat)) {
                    // We left the chat, on any device, or were put out of it.
                    Box::pin(self.leave()).await;
                }
                for room in self.client.joined_rooms() {
                    let id = room.room_id().to_owned();
                    if !self.chats.contains_key(&id) {
                        self.follow(id.clone(), room);
                        self.look(&id).await;
                    }
                }
            }
            News::Chat(id) => self.look(&id).await,
            News::Devices => {
                self.devices.send_modify(|count| *count += 1);
                let calls = self.chats.iter().filter(|(_, chat)| chat.rtc.is_some());
                for id in calls.map(|(id, _)| id.clone()).collect::<Vec<_>>() {
                    self.look(&id).await;
                }
            }
            News::Still(id, event, tell) => {
                self.look(&id).await;
                let chat = self.chats.get(&id);
                let _ =
                    tell.send(chat.is_some_and(|chat| chat.open.iter().any(|one| **one == *event)));
            }
            News::Over(number, why) => {
                if let Some(current) = self.current.take_if(|current| current.number == number) {
                    let why = if current.left { Why::Left } else { why };
                    // Who seemed to be there had just left, and we had not heard yet.
                    let gone = why == Why::Nobody
                        || why == Why::OtherLeft && current.began.elapsed() < JUST_LEFT;
                    if gone && let Some(video) = current.unrung {
                        let chat = ChatId::from(current.chat.as_str());
                        drop(current);
                        let mut how = How::new(Ring::Always, video, video);
                        // What was turned on and off while the first was joined.
                        if let Some(now) = &self.desk.view.lock().unwrap().current {
                            (how.camera, how.muted) = (now.camera, now.muted);
                        }
                        return Box::pin(self.join(&chat, how)).await;
                    }
                    self.over(&current.chat, why);
                    self.look_when_out(&current.chat);
                    self.look(&current.chat).await;
                }
            }
        }
    }

    /// Being out of a call for the server can take longer than it does for us.
    fn look_when_out(&mut self, id: &OwnedRoomId) {
        let Some(chat) = self.chats.get(id).filter(|chat| chat.turn.try_lock().is_err()) else {
            return;
        };
        let (turn, tell, id) = (chat.turn.clone(), self.news.clone(), id.clone());
        self.tasks.spawn(async move {
            drop(turn.lock().await);
            let _ = tell.send(News::Chat(id));
        });
    }

    fn over(&self, chat: &OwnedRoomId, why: Why) {
        let chat = ChatId::from(chat.as_str());
        self.desk.change(|view| {
            view.current = None;
            view.ended = Some(Ended { chat, why });
        });
    }

    fn follow(&mut self, id: OwnedRoomId, room: Room) {
        let mut sticky = room.sticky_events().subscribe();
        let (tell, chat) = (self.news.clone(), id.clone());
        let follow = self.tasks.spawn(async move {
            while !matches!(sticky.recv().await, Err(RecvError::Closed)) {
                if tell.send(News::Chat(chat.clone())).is_err() {
                    return;
                }
            }
        });
        // That a chat is private is written down after joining it, and may come later than its
        // first call: that rings then all the same.
        let (tell, about, private) = (self.news.clone(), id.clone(), room.clone());
        let mark = self.tasks.spawn(async move {
            let mut info = private.subscribe_info();
            let mut before = false;
            loop {
                let after = is_private(&private).await;
                if after != before && tell.send(News::Chat(about.clone())).is_err() {
                    return;
                }
                before = after;
                if info.next().await.is_none() {
                    return;
                }
            }
        });
        let chat = Chat {
            room,
            rtc: None,
            members: watch::channel(Vec::new()).1,
            since: HashMap::new(),
            call: None,
            invite: None,
            open: Vec::new(),
            follows: vec![follow, mark],
            turn: Turn::default(),
        };
        self.chats.insert(id, chat);
    }

    /// The chat's calls as the library sees them.
    async fn rtc(&mut self, id: &OwnedRoomId) -> Result<Arc<Rtc>> {
        let chat = self.chats.get_mut(id).ok_or_else(|| anyhow::anyhow!("not in this chat"))?;
        if let Some(rtc) = &chat.rtc {
            return Ok(rtc.clone());
        }
        let options = RoomOptions { format: MembershipFormat::Msc };
        let rtc = Arc::new(self.rtc.room(id.as_str(), options).await?);
        chat.members = rtc.observe(SLOT).await;
        let (tell, about, mut members) = (self.news.clone(), id.clone(), chat.members.clone());
        chat.follows.push(self.tasks.spawn(async move {
            while members.changed().await.is_ok() {
                if tell.send(News::Chat(about.clone())).is_err() {
                    return;
                }
            }
        }));
        chat.rtc = Some(rtc.clone());
        Ok(rtc)
    }

    /// Finds out anew whether the chat has a call, and whether it rings.
    async fn look(&mut self, id: &OwnedRoomId) {
        let Some(chat) = self.chats.get(id) else { return };
        let mine = self.current.as_ref().is_some_and(|current| current.chat == *id);
        // A chat can only be opened once, and who is on the way out still has it.
        let out = chat.turn.try_lock().is_ok();
        if !mine && out && !ring::somebody(&chat.room) {
            let chat = self.chats.get_mut(id).expect("looked up above");
            chat.rtc = None;
            (chat.call, chat.invite) = (None, None);
            chat.open.clear();
            chat.since.clear();
            for task in chat.follows.drain(2..) {
                task.abort();
            }
            return;
        }
        if let Err(error) = self.rtc(id).await {
            // It is tried again at the next event.
            log::warn!("the call in {id}: {error:#}");
            return;
        }
        let chat = self.chats.get_mut(id).expect("looked up above");
        let mut members = chat.members.borrow_and_update().clone();
        let (me, here) = (chat.room.own_user_id().as_str(), self.client.device_id());
        let here = here.map(|id| id.as_str());
        if !mine {
            // What the server still has of this device, from a call it has just left.
            members
                .retain(|member| member.sender != me || member.origin.sender_device_id() != here);
        }
        chat.since.retain(|id, _| members.iter().any(|member| member.member_id == *id));
        let mut there = Vec::new();
        for member in &members {
            if trust::trusted(&self.client, member).await {
                let since = *chat
                    .since
                    .entry(member.member_id.clone())
                    .or_insert_with(|| member.origin_server_ts.unwrap_or_else(now));
                there.push((since, member));
            }
        }
        there.sort_by_key(|(since, _)| *since);

        let video = |member: &JoinedMembership| CallIntent::of(member) != Some(CallIntent::Audio);
        chat.call = there.first().map(|(since, _)| {
            let mut who = Vec::<PersonId>::new();
            for (_, member) in &there {
                let id = PersonId::from(member.sender.as_str());
                if !who.contains(&id) {
                    who.push(id);
                }
            }
            Ongoing {
                who,
                since: *since,
                video: there.iter().any(|(_, member)| video(member)),
                elsewhere: there.iter().any(|(_, member)| {
                    member.sender == me && member.origin.sender_device_id() != here
                }),
            }
        });

        let present: Vec<_> = there
            .iter()
            .map(|(since, member)| Present {
                who: &member.sender,
                device: member.origin.sender_device_id(),
                since: *since,
            })
            .collect();
        let mut rings = ring::read(&chat.room);
        let this = |somebody: &Present| somebody.who == me && somebody.device == here;
        let others: Vec<_> = present.iter().copied().filter(|one| !this(one)).collect();
        let answered = ring::answered(&rings, me, &others, false);
        self.elsewhere.extend(answered.map(|call| (call.event.clone(), call.until())));
        let open = ring::waiting(&rings, me, &others, now()).map(|call| call.event.clone());
        chat.open = open.filter(|event| !self.elsewhere.contains_key(event)).collect();
        let answered = ring::answered(&rings, me, &present, mine);
        self.settled.extend(answered.map(|call| (call.event.clone(), call.until())));
        rings.calls.retain(|call| !self.settled.contains_key(&call.event));
        let call = ring::now(&rings, me, &present, now()).cloned();
        chat.invite = match call {
            Some(call) => {
                let from = there.iter().find(|(_, member)| member.sender == call.from);
                let invite = Invite {
                    chat: ChatId::from(id.as_str()),
                    event: call.event.as_str().into(),
                    from: PersonId::from(call.from.as_str()),
                    video: from.is_some_and(|(_, member)| video(member)),
                    rings: is_private(&chat.room).await,
                    until: call.until(),
                };
                Some((invite, call))
            }
            None => None,
        };
    }

    fn show(&self) {
        let calls = self
            .chats
            .iter()
            .filter_map(|(id, chat)| Some((ChatId::from(id.as_str()), chat.call.clone()?)));
        let calls: BTreeMap<_, _> = calls.collect();
        let mut invites: Vec<_> =
            self.chats.values().filter_map(|chat| Some(chat.invite.as_ref()?.0.clone())).collect();
        invites.sort_by(|a, b| (a.until, &a.chat).cmp(&(b.until, &b.chat)));
        self.desk.change(|view| {
            if *view.chats != calls {
                view.chats = Arc::new(calls);
            }
            if *view.invites != invites {
                view.invites = Arc::new(invites);
            }
        });
    }

    async fn ask(&mut self, ask: CallAsk) {
        log::debug!("{ask:?}");
        let wish = match ask {
            CallAsk::Start { chat, video } => {
                return self.join(&chat, How::new(Ring::First, video, video)).await;
            }
            CallAsk::Join(chat) => {
                let video = self.is_video(&chat);
                return self.join(&chat, How::new(Ring::Never, video, false)).await;
            }
            CallAsk::Answer { chat, event } => return self.answer(&chat, &event).await,
            CallAsk::Decline { chat, event } => return self.decline(&chat, &event).await,
            CallAsk::Leave => Wish::Leave,
            ask => {
                if ask == CallAsk::Dismiss {
                    self.desk.change(|view| view.ended = None);
                }
                Wish::Ours(ask)
            }
        };
        if let Some(current) = &mut self.current {
            current.left |= matches!(wish, Wish::Leave);
            let _ = current.wishes.send(wish);
        }
    }

    /// The invitation `event` in this chat, if it can still be answered.
    async fn invited(&mut self, chat: &ChatId, event: &str) -> Option<(Invite, ring::Call)> {
        let id = matrix_sdk::ruma::RoomId::parse(&*chat.0).ok()?;
        // What was last seen of it may have changed since.
        self.look(&id).await;
        let invite = self.chats.get(&id)?.invite.clone();
        let invite = invite.filter(|(_, call)| now() < call.until() && event == call.event);
        if invite.is_none() {
            log::info!("the invitation to a call in {id} is over");
        }
        invite
    }

    async fn answer(&mut self, chat: &ChatId, event: &str) {
        let Some((invite, _)) = self.invited(chat, event).await else { return };
        let mut how = How::new(Ring::Never, invite.video, invite.video);
        how.answers = Some(invite.event);
        self.join(chat, how).await;
    }

    async fn decline(&mut self, chat: &ChatId, event: &str) {
        let Some((_, call)) = self.invited(chat, event).await else { return };
        self.settled.insert(call.event.clone(), call.until());
        let chat = self.chats.values_mut().find(|known| known.room.room_id().as_str() == &*chat.0);
        if let Some(chat) = chat {
            chat.invite = None;
            self.tasks.spawn(ring::decline(chat.room.clone(), call));
        }
    }

    fn is_video(&self, chat: &ChatId) -> bool {
        let calls = self.chats.iter().find(|(id, _)| id.as_str() == &*chat.0);
        calls.and_then(|(_, chat)| Some(chat.call.as_ref()?.video)).unwrap_or(false)
    }

    async fn join(&mut self, chat: &ChatId, how: How) {
        let Ok(id) = matrix_sdk::ruma::RoomId::parse(&*chat.0) else { return };
        if self.current.as_ref().is_some_and(|current| current.chat == id && !current.left) {
            return;
        }
        self.leave().await;
        // Leaving the other call took a moment.
        if let Some(event) = &how.answers
            && self.invited(chat, event).await.is_none()
        {
            return self.over(&id, Why::Nobody);
        }
        self.desk.change(|view| view.ended = None);
        let rtc = match self.rtc(&id).await {
            Ok(rtc) => rtc,
            Err(error) => {
                log::warn!("a call in {id}: {error:#}");
                return self.over(&id, Why::Failed(format!("{error:#}").into()));
            }
        };
        let known = &self.chats[&id];
        let nobody = known.call.is_none();
        let How { ring, answers, video, camera, muted } = how;
        let unrung = (ring == Ring::First && !nobody).then_some(video);
        let (ask, about) = (self.news.clone(), id.clone());
        let answers = answers.map(|event| -> Still {
            Box::new(move || {
                let (tell, told) = oneshot::channel();
                let _ = ask.send(News::Still(about, event, tell));
                told
            })
        });
        let plan = Plan {
            chat: chat.clone(),
            private: is_private(&known.room).await,
            room: known.room.clone(),
            rtc,
            ring: ring == Ring::Always || ring == Ring::First && nobody,
            answers,
            video,
            camera,
            muted,
            devices: self.devices.subscribe(),
            turn: known.turn.clone(),
        };
        self.count += 1;
        let (number, tell, began) = (self.count, self.news.clone(), Instant::now());
        let (wishes, waiting) = mpsc::unbounded_channel();
        let desk = self.desk.clone();
        let task = self.tasks.spawn(async move {
            // However it ends, it has to be said: leaving waits for that, and so does the next call.
            let why =
                or_failed(current::run(desk, plan, waiting), |why| Why::Failed(why.into())).await;
            log::info!("the call is over: {why:?}");
            let _ = tell.send(News::Over(number, why));
        });
        self.current =
            Some(Running { number, chat: id.clone(), left: false, unrung, began, wishes, task });
        self.look(&id).await;
    }

    /// Leaves the call we are in, if there is one, and waits until that is done here.
    async fn leave(&mut self) {
        self.out(Wish::Leave).await;
    }

    async fn out(&mut self, wish: Wish) {
        let Some(current) = &mut self.current else { return };
        current.left = true;
        let _ = current.wishes.send(wish);
        while self.current.is_some() {
            let Some(news) = self.heard.recv().await else { return };
            self.hear(news).await;
        }
    }

    /// Leaves, and waits until the server knows.
    async fn stop(&mut self) {
        // Without the library's object for the call the leaving is up to its room, which waits
        // for the server; else it would be sent at some later time.
        self.out(Wish::Drop).await;
        for chat in self.chats.values_mut() {
            // One that was hung up while it was joined may still be on its way in and out.
            drop(chat.turn.lock().await);
            if let Some(rtc) = chat.rtc.take().and_then(Arc::into_inner) {
                rtc.close().await;
            }
        }
    }
}

/// What `work` comes to, also when it panics.
pub async fn or_failed<T>(work: impl Future<Output = T>, failed: impl FnOnce(&str) -> T) -> T {
    match AssertUnwindSafe(work).catch_unwind().await {
        Ok(done) => done,
        Err(panic) => {
            let text = panic.downcast_ref::<&str>().copied();
            let text = text.or_else(|| panic.downcast_ref::<String>().map(String::as_str));
            failed(text.unwrap_or("a panic without a word"))
        }
    }
}

/// A chat with one other person: there it rings, and the call is over when one of them leaves.
pub async fn is_private(room: &Room) -> bool {
    room.is_direct().await.unwrap_or(false) && room.active_members_count() <= 2
}

pub fn now() -> Millis {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_millis() as Millis)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MadeUp, Options};

    /// Something of the call's own panics, and the call is over for the app all the same.
    #[tokio::test]
    async fn what_panics_is_over() {
        let failed = |why: &str| Why::Failed(why.into());
        assert_eq!(or_failed(async { Why::Left }, failed).await, Why::Left);
        let badly = or_failed(async { panic!("no {}", "server") }, failed).await;
        assert_eq!(badly, Why::Failed("no server".into()));
        let badly = or_failed(async { panic!("plainly") }, failed).await;
        assert_eq!(badly, Why::Failed("plainly".into()));
    }

    /// It turns out that nobody is there at the moment we hang up. That must not call them.
    #[tokio::test]
    async fn who_hung_up_does_not_call_again() {
        let client = Client::builder().homeserver_url("http://127.0.0.1:1").build().await.unwrap();
        let desk = Arc::new(Desk::new(Options::new(Arc::new(MadeUp::default()), || {})));
        let mut house = House::new(desk.clone(), client);
        let chat = matrix_sdk::ruma::RoomId::parse("!chat:x").unwrap();
        let (wishes, mut waiting) = mpsc::unbounded_channel();
        let tell = house.news.clone();
        let task = house.tasks.spawn(async move {
            waiting.recv().await;
            let _ = tell.send(News::Over(1, Why::Nobody));
        });
        let unrung = Some(false);
        house.current = Some(Running {
            number: 1,
            chat,
            left: false,
            unrung,
            began: Instant::now(),
            wishes,
            task,
        });
        house.ask(CallAsk::Leave).await;
        while house.current.is_some() {
            let news = house.heard.recv().await.unwrap();
            house.hear(news).await;
        }
        let ended = desk.view.lock().unwrap().ended.clone();
        assert_eq!(ended.map(|ended| ended.why), Some(Why::Left));
        assert_eq!(house.count, 0, "it was called again");
    }
}
