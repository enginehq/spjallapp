//! Joining with a key per person, as calls in chats do: everybody sends under a key of their own,
//! which changes when somebody comes or goes, and somebody else says who may be in the call.
//! Nothing the call's server says is trusted: it may only carry what it cannot read.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use livekit::e2ee::{
    E2eeOptions, EncryptionType,
    key_provider::{KeyDerivationAlgorithm, KeyProvider, KeyProviderOptions},
};
use livekit::options::VideoCodec;
use livekit::prelude::*;
use livekit::webrtc::native::frame_cryptor::EncryptionState;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::sync::{Notify, watch};

use crate::codecs::{self, Choice, Codecs};
use crate::publish::VideoKind;
use crate::room::{Call, RemoteVideo};

/// Everybody's keys. They can come before the call is joined.
#[derive(Clone)]
pub struct Keys {
    provider: KeyProvider,
    known: Arc<Mutex<Known>>,
    /// The number of the key we send under.
    index: Arc<AtomicU8>,
    /// Everybody's own key 0, by name. Ours is not always in its place: see [`Keys::present`],
    /// which holds this for as long as it changes anything.
    zero: Arc<Mutex<HashMap<String, Vec<u8>>>>,
    changed: Arc<Notify>,
}

#[derive(Default)]
struct Known {
    /// Whose keys have come.
    have: HashSet<String>,
    /// Who sent something under a key that has not come.
    missing: HashSet<String>,
}

impl Default for Keys {
    fn default() -> Self {
        Self::new()
    }
}

impl Keys {
    /// How many keys of one person are held at a time; an index is a byte, so any fits.
    pub const SLOTS: u16 = 256;

    pub fn new() -> Self {
        let options = KeyProviderOptions {
            // What other MatrixRTC apps derive with.
            key_derivation_algorithm: KeyDerivationAlgorithm::HKDF,
            key_ring_size: Self::SLOTS.into(),
            // New keys are sent, never derived from old ones: who has left could derive them too.
            ratchet_window_size: 0,
            ..Default::default()
        };
        Self {
            provider: KeyProvider::new(options),
            known: Arc::default(),
            index: Arc::default(),
            zero: Arc::default(),
            changed: Arc::new(Notify::new()),
        }
    }

    /// Puts in `who`'s key number `index`.
    pub fn set(&self, who: &str, index: u8, key: Vec<u8>) -> bool {
        let mut zero = self.zero.lock().unwrap();
        if index == 0 {
            zero.insert(who.to_owned(), key.clone());
        }
        let ok = self.provider.set_key(&who.to_owned().into(), index.into(), key);
        drop(zero);
        if ok {
            let mut known = self.known.lock().unwrap();
            known.have.insert(who.to_owned());
            known.missing.remove(who);
            drop(known);
            self.changed.notify_one();
        }
        ok
    }

    /// Sends under our own key number `index` from now on, also in a call that is joined later.
    pub fn send_under(&self, index: u8) {
        self.index.store(index, Ordering::SeqCst);
        self.changed.notify_one();
    }

    /// The number of the key we send under.
    pub fn index(&self) -> u8 {
        self.index.load(Ordering::SeqCst)
    }

    /// Makes our present key the one that everything of ours is encrypted with. `has` gives its
    /// number to what is sent.
    ///
    /// LiveKit starts every track with key 0, also those it sends anew after a lost connection. So
    /// until such a track has been given the number, key 0 is the present one as well: somebody
    /// who has left still has the old key 0.
    ///
    /// Tracks are sent while keys change, and both lead here. Only one may be at it at a time, and
    /// asks for the number only then: the other would put an old key back that it had read before.
    fn present(&self, me: &ParticipantIdentity, has: impl FnOnce(i32)) {
        let zero = self.zero.lock().unwrap();
        let index = i32::from(self.index());
        let key = match index {
            0 => zero.get(me.as_str()).cloned(),
            index => self.provider.get_key(me, index),
        };
        if let Some(key) = key.filter(|key| self.provider.get_key(me, 0).as_ref() != Some(key)) {
            self.provider.set_key(me, 0, key);
        }
        has(index);
    }

    fn can_read(&self, who: &str) -> bool {
        let known = self.known.lock().unwrap();
        known.have.contains(who) && !known.missing.contains(who)
    }
}

/// A place in a call: where, the permission to join it, and the keys.
pub struct Seat {
    pub url: String,
    pub token: String,
    pub keys: Keys,
}

/// Somebody else in the call.
#[derive(Clone, Debug, PartialEq)]
pub struct Member {
    /// Their name in the call: the one their keys are filed under.
    pub who: String,
    /// The microphone is off, or there is none.
    pub muted: bool,
    pub speaking: bool,
    pub camera: Option<RemoteVideo>,
    pub screen: Option<RemoteVideo>,
    /// Whether what they send can be decrypted, as far as is known.
    pub has_key: bool,
    /// The video they can decode, once they have sent anything. Other apps do not say it, and
    /// then nothing is in here.
    pub decodes: Option<Vec<VideoCodec>>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Line {
    #[default]
    Up,
    /// Lost, and being tried again.
    Down,
    /// Over, and why.
    Ended(String),
}

/// What the call looks like now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scene {
    pub line: Line,
    /// Only those who were let in, in no order.
    pub members: Vec<Member>,
    /// Whether we are heard speaking.
    pub speaking: bool,
    /// What our videos are to be sent with, so that all of them can decode it.
    pub codecs: Codecs,
    /// What we send, by the server's names for it. They are others after the connection had to be
    /// made from scratch: see [`Call::sent`].
    pub ours: Vec<String>,
}

/// What only a call with a key per person has.
pub(crate) struct Keyed {
    keys: Keys,
    let_in: Mutex<HashSet<String>>,
}

impl Call {
    /// Joins with a key per person. Nobody is heard or seen before [`Call::let_in`].
    pub async fn sit(seat: Seat) -> Result<(Self, watch::Receiver<Scene>)> {
        let mut options = RoomOptions::default();
        options.dynacast = true;
        // Whom to listen to is not for the call's server to say.
        options.auto_subscribe = false;
        options.encryption = Some(E2eeOptions {
            encryption_type: EncryptionType::Gcm,
            key_provider: seat.keys.provider.clone(),
        });
        let (room, events) =
            Room::connect(&seat.url, &seat.token, options).await.context("joining the call")?;
        // What ends with these bytes, which the server chooses, is taken as it is and not
        // decrypted. It is for the server's own silence; ours is made here.
        seat.keys.provider.set_sif_trailer(Vec::new());

        let keyed = Arc::new(Keyed { keys: seat.keys, let_in: Mutex::default() });
        let room = Arc::new(room);
        let mut choice = Choice::new();
        let (codecs, _) = choice.look(std::iter::empty(), Instant::now());
        let (scene, scenes) = watch::channel(Scene { codecs, ..Default::default() });
        tokio::spawn(follow(Arc::downgrade(&room), keyed.clone(), events, scene, choice));
        Ok((Self { room, keyed: Some(keyed) }, scenes))
    }

    /// Says who is in the call. Everybody else is neither heard nor seen, whatever the call's
    /// server says of them.
    pub fn let_in(&self, who: HashSet<String>) {
        if let Some(keyed) = &self.keyed {
            *keyed.let_in.lock().unwrap() = who;
            keyed.keys.changed.notify_one();
        }
    }

    /// The key a track that is about to be sent must have: see [`Keyed::stamp`].
    pub(crate) fn stamp(&self) {
        if let Some(keyed) = &self.keyed {
            keyed.stamp(&self.room);
        }
    }
}

impl Keyed {
    /// Has everything we send encrypted with our present key: see [`Keys::present`].
    fn stamp(&self, room: &Room) {
        let me = room.local_participant().identity();
        self.keys.present(&me, |index| {
            for ((who, _), cryptor) in room.e2ee_manager().frame_cryptors() {
                if who == me {
                    cryptor.set_key_index(index);
                }
            }
        });
    }

    /// Listens to those who were let in and to nobody else, and says how it looks. `new` has just
    /// been announced.
    ///
    /// LiveKit lists a track a moment before it can be asked for. Asked in that moment it only
    /// notes that it was, and nothing would ever come. So what is announced is asked for again,
    /// and so is what does not come.
    fn look(&self, room: &Room, line: Line, new: Option<TrackSid>, asked: &mut Asked) -> Scene {
        let now = Instant::now();
        let mut waiting = HashSet::new();
        let let_in = self.let_in.lock().unwrap().clone();
        let cryptors = room.e2ee_manager().frame_cryptors();
        let mut members = Vec::new();
        for (who, person) in room.remote_participants() {
            let may = let_in.contains(who.as_str());
            let mut member = Member {
                who: who.to_string(),
                muted: true,
                speaking: person.is_speaking(),
                camera: None,
                screen: None,
                has_key: self.keys.can_read(who.as_str()),
                decodes: None,
            };
            for publication in person.track_publications().into_values() {
                let said = member.decodes.take().filter(|said| !said.is_empty());
                member.decodes =
                    Some(said.or_else(|| codecs::said(&publication.name())).unwrap_or_default());
                let encrypted = publication.encryption_type() == EncryptionType::Gcm;
                let Some(track) = publication.track() else {
                    let new = new.as_ref() == Some(&publication.sid());
                    if may && encrypted {
                        waiting.insert(publication.sid());
                        match asked.about(publication.sid(), new || !publication.is_desired(), now)
                        {
                            Again::No => {}
                            Again::Ask => publication.set_subscribed(true),
                            Again::Anew => {
                                log::warn!("a track of {who} does not come: asking anew");
                                publication.set_subscribed(false);
                                publication.set_subscribed(true);
                            }
                        }
                    }
                    continue;
                };
                // Without a cryptor it would be played as it came, from whoever made it.
                let sealed = cryptors.contains_key(&(who.clone(), publication.sid()));
                if !may || !sealed {
                    // Taking it again after giving it up is not reliable, so it is only stopped:
                    // somebody whose membership was late may be let in after all.
                    if publication.is_enabled() {
                        publication.set_enabled(false);
                    }
                    continue;
                }
                if !publication.is_enabled() {
                    publication.set_enabled(true);
                }
                if publication.is_muted() {
                    continue;
                }
                match track {
                    RemoteTrack::Audio(_) => member.muted = false,
                    RemoteTrack::Video(track) => {
                        let kind = VideoKind::of(publication.source());
                        let video = RemoteVideo { who: who.to_string(), kind, track };
                        match kind {
                            VideoKind::Camera => member.camera = Some(video),
                            VideoKind::Screen => member.screen = Some(video),
                        }
                    }
                }
            }
            if may {
                members.push(member);
            }
        }
        asked.0.retain(|sid, _| waiting.contains(sid));
        members.sort_by(|a, b| a.who.cmp(&b.who));
        let me = room.local_participant();
        let mut ours: Vec<_> = me.track_publications().keys().map(ToString::to_string).collect();
        ours.sort();
        Scene { line, members, speaking: me.is_speaking(), codecs: Codecs::default(), ours }
    }
}

/// The tracks that were asked for and have not come: when the next step is due, and how many there
/// were.
#[derive(Default)]
struct Asked(HashMap<TrackSid, (Instant, u32)>);

#[derive(Debug, PartialEq)]
enum Again {
    No,
    Ask,
    /// Give it up and take it once more, for when the server believes that it is on its way.
    Anew,
}

impl Asked {
    /// What to do about a track that is not here. A slow line needs some seconds for it.
    fn about(&mut self, sid: TrackSid, new: bool, now: Instant) -> Again {
        const SOON: Duration = Duration::from_secs(3);
        const LATER: Duration = Duration::from_secs(10);
        let (due, times) = self.0.entry(sid).or_insert((now, 0));
        if new {
            (*due, *times) = (now + SOON, 1);
            return Again::Ask;
        }
        if *due > now {
            return Again::No;
        }
        *due = now + if *times == 0 { SOON } else { LATER };
        *times += 1;
        if *times <= 2 { Again::Ask } else { Again::Anew }
    }

    fn next(&self) -> Option<Instant> {
        self.0.values().map(|(due, _)| *due).min()
    }
}

/// Keeps the scene as the room is. Events only say that something changed: they can come in
/// another order than what they tell of happened.
async fn follow(
    room: std::sync::Weak<Room>,
    keyed: Arc<Keyed>,
    mut events: UnboundedReceiver<RoomEvent>,
    scene: watch::Sender<Scene>,
    mut choice: Choice,
) {
    let mut line = Line::Up;
    let mut index = 0;
    let mut again = None::<Instant>;
    let mut asked = Asked::default();
    loop {
        let event = tokio::select! {
            event = events.recv() => match event {
                Some(event) => Some(event),
                None => break,
            },
            () = keyed.keys.changed.notified() => None,
            () = async { tokio::time::sleep_until(again.unwrap().into()).await }, if again.is_some() => None,
        };
        let Some(room) = room.upgrade() else { break };
        let now = keyed.keys.index();
        if now != index {
            index = now;
            keyed.stamp(&room);
        }
        let mut new = None;
        match event {
            Some(RoomEvent::TrackPublished { publication, .. }) => new = Some(publication.sid()),
            Some(RoomEvent::Reconnecting) => line = Line::Down,
            Some(RoomEvent::Reconnected) => {
                line = Line::Up;
                keyed.stamp(&room);
            }
            Some(RoomEvent::Disconnected { reason }) => line = Line::Ended(format!("{reason:?}")),
            Some(RoomEvent::LocalTrackPublished { publication, .. }) => {
                sealed(&room, &publication);
                keyed.stamp(&room);
            }
            Some(RoomEvent::LocalTrackRepublished { publication, .. }) => {
                keyed.stamp(&room);
                // Taken back altogether: turned off and on again it would be sent in the clear.
                if !sealed(&room, &publication)
                    && let Err(e) =
                        room.local_participant().unpublish_track(&publication.sid()).await
                {
                    log::warn!("stopping a track: {e}");
                }
            }
            Some(RoomEvent::E2eeStateChanged { participant, state }) => {
                let who = participant.identity().to_string();
                log::debug!("encryption of {who}: {state:?}");
                let mut known = keyed.keys.known.lock().unwrap();
                match state {
                    EncryptionState::Ok => {
                        known.missing.remove(&who);
                    }
                    EncryptionState::MissingKey => {
                        known.missing.insert(who);
                    }
                    // Also what the server's own silence gives when somebody turns the
                    // microphone off, so it says nothing of the key.
                    _ => {}
                }
            }
            _ => {}
        }
        let mut next = keyed.look(&room, line.clone(), new, &mut asked);
        let others = next.members.iter().map(|m| (m.who.as_str(), m.decodes.as_deref()));
        (next.codecs, again) = choice.look(others, Instant::now());
        again = again.into_iter().chain(asked.next()).min();
        scene.send_if_modified(|scene| {
            let changed = *scene != next;
            *scene = next;
            changed
        });
        if matches!(line, Line::Ended(_)) {
            break;
        }
    }
    scene.send_if_modified(|scene| {
        let open = !matches!(scene.line, Line::Ended(_));
        if open {
            *scene =
                Scene { line: Line::Ended("the call was closed".into()), ..Default::default() };
        }
        open
    });
}

/// Whether something of ours is encrypted. The server's answer decides that in LiveKit, so a
/// server that says "not encrypted" would get it in the clear; it is stopped here instead.
pub(crate) fn sealed(room: &Room, publication: &LocalTrackPublication) -> bool {
    let key = (room.local_participant().identity(), publication.sid());
    let sealed = room.e2ee_manager().frame_cryptors().contains_key(&key);
    // An answer that is late speaks of a track that has already been sent anew.
    let current = room.local_participant().track_publications().contains_key(&key.1);
    if !sealed && current {
        log::error!("the call's server refused encryption: nothing is sent");
        match publication.track() {
            Some(LocalTrack::Audio(track)) => track.disable(),
            Some(LocalTrack::Video(track)) => track.disable(),
            None => {}
        }
    }
    sealed
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    /// A track is sent while the key changes: it had looked which key is the present one before
    /// that, and only now does something about it.
    #[test]
    fn an_old_key_never_comes_back() {
        let me = ParticipantIdentity::from("me".to_string());
        let keys = Keys::new();
        let key = |number: u8| vec![number; 32];
        keys.set("me", 1, key(1));
        keys.set("me", 2, key(2));
        keys.send_under(1);
        let used = Mutex::new(Vec::new());
        let ((inside, is_inside), (go, goes)) = (mpsc::channel(), mpsc::channel::<()>());
        std::thread::scope(|threads| {
            let (keys, me, used) = (&keys, &me, &used);
            threads.spawn(move || {
                keys.present(me, |index| {
                    inside.send(()).unwrap();
                    goes.recv().unwrap();
                    used.lock().unwrap().push(index);
                });
            });
            is_inside.recv().unwrap();
            keys.send_under(2);
            threads.spawn(move || keys.present(me, |index| used.lock().unwrap().push(index)));
            std::thread::sleep(Duration::from_millis(100));
            assert!(used.lock().unwrap().is_empty(), "both at once");
            go.send(()).unwrap();
        });
        assert_eq!(*used.lock().unwrap(), [1, 2]);
        assert_eq!(keys.provider.get_key(&me, 0), Some(key(2)));
    }

    /// The numbers begin again after 255, and key 0 is one like any other then.
    #[test]
    fn key_0_comes_round_again() {
        let me = ParticipantIdentity::from("me".to_string());
        let keys = Keys::new();
        let (old, new) = (vec![255; 32], vec![7; 32]);
        keys.set("me", 255, old.clone());
        keys.send_under(255);
        keys.present(&me, |_| ());
        // The new key is there a moment before it is used, and something is sent just then.
        keys.set("me", 0, new.clone());
        keys.present(&me, |index| assert_eq!(index, 255));
        assert_eq!(keys.provider.get_key(&me, 0), Some(old));
        keys.send_under(0);
        keys.present(&me, |index| assert_eq!(index, 0));
        assert_eq!(keys.provider.get_key(&me, 0), Some(new));
    }

    #[test]
    fn a_track_that_does_not_come_is_asked_for_again() {
        let mut asked = Asked::default();
        let sid = || TrackSid::try_from("TR_one".to_string()).unwrap();
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        assert_eq!(asked.about(sid(), true, at(0)), Again::Ask);
        // Other things happen in between.
        assert_eq!(asked.about(sid(), false, at(1)), Again::No);
        assert_eq!(asked.next(), Some(at(3)));
        assert_eq!(asked.about(sid(), false, at(3)), Again::Ask);
        assert_eq!(asked.about(sid(), false, at(12)), Again::No);
        assert_eq!(asked.about(sid(), false, at(13)), Again::Anew);
        // It was sent anew by whoever has it.
        assert_eq!(asked.about(sid(), true, at(14)), Again::Ask);
        assert_eq!(asked.about(sid(), false, at(15)), Again::No);
    }
}
