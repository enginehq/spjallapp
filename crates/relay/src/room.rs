//! A call. One task has everybody in it with their connections, so nothing here is shared.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

use spjallapp_wire::{Kind, Offer, Person, SIZES, Sends, Shown, Size, Tell, Why};
use str0m::bwe::Bitrate;
use str0m::format::PayloadParams;
use str0m::media::Mid;
use str0m::rtp::{RtpPacket, Ssrc};
use tokio::sync::{mpsc, oneshot};

use crate::Shared;
use crate::limits::{PEOPLE, TRACKS_EACH};
use crate::net::{Arrived, PeerId};
use crate::peer::{Happened, Peer, Signal, Want};
use crate::sdp;
use crate::token::{self, Claims};

/// How often things are looked at that nobody asks for.
const TICK: Duration = Duration::from_millis(100);
/// Who is heard of no more is gone. A phone that changes networks takes a few seconds.
const GONE: Duration = Duration::from_secs(20);
/// Somebody who never got a connection for voice and video.
const NO_CONNECTION: Duration = Duration::from_secs(30);
/// A whole picture is large: nobody is asked for one more often. Who still waits then asks again.
const PICTURE_EVERY: Duration = Duration::from_millis(500);
/// A size that nothing comes of any more is given up. An encoder that has too little room leaves out
/// pictures, and whoever then turns to another size makes it worse: that begins with a whole one.
const GONE_AFTER: Duration = Duration::from_secs(3);
/// How long there has to be too little room for a size before somebody gets a smaller one. How much
/// comes of a screen changes all the time, and turning to another size costs a whole picture.
const SHORT_FOR: Duration = Duration::from_millis(1500);
/// For how long a line is filled to see what it carries, and how often.
const FILL_FOR: Duration = Duration::from_secs(5);
const FILL_EVERY: Duration = Duration::from_secs(15);
/// Somebody who turns away may look back soon.
const STOP_AFTER: Duration = Duration::from_secs(3);
const FRESH_TOKEN_EVERY: Duration = Duration::from_secs(5 * 60);
const FRESH_TOKEN_LASTS: u64 = 10 * 60;
/// Questions that wait. Whoever asks more waits with the next one until it is their turn, so nobody
/// can push in before the others.
const ASKS: usize = 64;
/// Packets that are seen to between two questions.
const AT_ONCE: usize = 64;
/// Everybody is told about everybody else at most this often.
const TELL_EVERY: Duration = Duration::from_millis(50);
/// How loud somebody has to be to count as speaking, in dB below the loudest there is.
const LOUD: i8 = -35;

/// By the people in it, and those who want to be.
pub enum Ask {
    Join(Box<Join>),
    Signal {
        peer: PeerId,
        signal: u64,
        ask: spjallapp_wire::Ask,
    },
    /// A web connection ended.
    Hung {
        peer: PeerId,
        signal: u64,
    },
}

/// By our other servers. These come first.
pub enum Order {
    People(oneshot::Sender<Vec<Present>>),
    Remove { who: String, done: oneshot::Sender<bool> },
    Close(oneshot::Sender<()>),
    Most(u32),
}

pub struct Join {
    pub claims: Claims,
    pub can: Vec<String>,
    /// Of a connection that they had before.
    pub session: Option<String>,
    pub signal: Signal,
    pub done: oneshot::Sender<Result<PeerId, Why>>,
}

/// Somebody in the call, for our other servers.
pub struct Present {
    pub id: PeerId,
    pub who: String,
    pub name: String,
    pub connected: bool,
    pub joined: u64,
}

#[derive(Clone)]
pub struct RoomHandle {
    pub sid: String,
    pub created: u64,
    pub ask: mpsc::Sender<Ask>,
    pub order: mpsc::UnboundedSender<Order>,
}

struct Track {
    owner: PeerId,
    mid: Mid,
    kind: Kind,
    muted: bool,
    /// From the smallest.
    sizes: Vec<Size>,
    codec: Option<PayloadParams>,
    layers: Vec<Layer>,
    /// Who gets it.
    to: BTreeSet<PeerId>,
    /// How many sizes its owner was told that anybody wants.
    told: Option<usize>,
    less_since: Option<Instant>,
    heard: Heard,
}

/// One size of a video, or the only one, or a sound.
struct Layer {
    ssrc: Ssrc,
    /// Its place in [`SIZES`], and the first one when there is only one.
    size: usize,
    bytes: u64,
    /// In bits per second, as of late.
    rate: u64,
    /// When the last packet came.
    last: Instant,
    /// When a whole picture was asked for, or came by itself.
    asked: Instant,
    /// Somebody lost too much, too early to ask again.
    again: bool,
}

impl Track {
    /// Of the sizes that this video comes in, the one that is good enough for that.
    fn enough(&self, look: Option<Size>) -> usize {
        let last = if self.sizes.is_empty() { SIZES.len() } else { self.sizes.len() } - 1;
        let Some([width, height]) = look else { return last };
        let enough = |size: &Size| size[0] >= width || size[1] >= height;
        self.sizes.iter().position(enough).unwrap_or(last)
    }

    /// The sizes that can be chosen: what nothing comes of cannot, unless nothing comes of any.
    fn coming(&self, now: Instant) -> impl Iterator<Item = &Layer> {
        let comes = move |layer: &Layer| now.saturating_duration_since(layer.last) < GONE_AFTER;
        let live = self.layers.iter().any(comes);
        self.layers.iter().filter(move |layer| comes(layer) || !live)
    }
}

#[derive(Default)]
struct Heard {
    packets: u32,
    loud: u32,
    loudest: i8,
}

struct Room {
    name: String,
    sid: String,
    created: u64,
    most: u32,
    peers: BTreeMap<PeerId, Peer>,
    tracks: BTreeMap<u64, Track>,
    packets: mpsc::Sender<Arrived>,
    shared: Arc<Shared>,
    /// Who may have something to send.
    busy: BTreeSet<PeerId>,
    empty_since: Option<Instant>,
    had_somebody: bool,
    ticks: u64,
    fresh_tokens: Instant,
    /// Something is different about somebody, which the others were not told yet.
    news: bool,
    told: Instant,
    speaking: BTreeSet<PeerId>,
}

/// Makes a room, which runs until it was empty for a while.
pub fn open(name: &str, most: u32, shared: &Arc<Shared>) -> RoomHandle {
    let (ask, asked) = mpsc::channel(ASKS);
    let (order, ordered) = mpsc::unbounded_channel();
    let (packets, arrived) = mpsc::channel(4096);
    let now = Instant::now();
    let room = Room {
        name: name.into(),
        sid: random_id("RM_"),
        created: token::now(),
        most,
        peers: BTreeMap::new(),
        tracks: BTreeMap::new(),
        packets,
        shared: shared.clone(),
        busy: BTreeSet::new(),
        empty_since: Some(now),
        had_somebody: false,
        ticks: 0,
        fresh_tokens: now,
        news: false,
        told: now,
        speaking: BTreeSet::new(),
    };
    let handle = RoomHandle { sid: room.sid.clone(), created: room.created, ask, order };
    tokio::spawn(room.run(asked, ordered, arrived));
    handle
}

pub fn random_id(kind: &str) -> String {
    const LETTERS: &[u8; 32] = b"abcdefghijkmnpqrstuvwxyz23456789";
    let mut bytes = [0; 12];
    getrandom::fill(&mut bytes).expect("the system has randomness");
    let letters = bytes.iter().map(|byte| LETTERS[*byte as usize % 32] as char);
    kind.chars().chain(letters).collect()
}

impl Room {
    async fn run(
        mut self,
        mut asked: mpsc::Receiver<Ask>,
        mut ordered: mpsc::UnboundedReceiver<Order>,
        mut arrived: mpsc::Receiver<Arrived>,
    ) {
        let mut tick = Instant::now() + TICK;
        let mut before = Instant::now();
        let mut some = Vec::with_capacity(AT_ONCE);
        loop {
            let wake = self.peers.values().map(|peer| peer.wake).min().unwrap_or(tick).min(tick);
            tokio::select! {
                biased;
                Some(order) = ordered.recv() => self.ordered(order),
                ask = asked.recv() => match ask {
                    Some(ask) => self.asked(ask),
                    None => break,
                },
                _ = arrived.recv_many(&mut some, AT_ONCE) => {}
                () = tokio::time::sleep_until(wake.into()) => {}
            }
            // However much is asked, voices and pictures go on.
            while some.len() < AT_ONCE
                && let Ok(packet) = arrived.try_recv()
            {
                some.push(packet);
            }
            let now = Instant::now();
            if self.news && now - self.told > TELL_EVERY {
                self.tell_everybody(now);
            }
            if now - before > Duration::from_secs(2) {
                // This program stood still, not everybody else.
                for peer in self.peers.values_mut() {
                    peer.heard += now - before;
                    peer.silent = peer.silent.map(|since| since + (now - before));
                }
            }
            before = now;
            for packet in some.drain(..) {
                if let Some(peer) = self.peers.get_mut(&packet.peer) {
                    // What came of it has to be taken before the next one, or it is lost.
                    if peer.arrived(&packet) {
                        self.poll_one(packet.peer, now);
                    }
                }
            }
            let due = self.peers.iter().filter(|(_, peer)| peer.wake <= now).map(|(id, _)| *id);
            self.busy.extend(due);
            self.poll(now);
            if now >= tick {
                tick = now + TICK;
                self.tick(now);
                self.poll(now);
                if self.is_over(now)
                    && self.shared.end(&self.name, &self.sid, &mut asked, &mut ordered)
                {
                    break;
                }
            }
        }
        for id in self.peers.keys().copied().collect::<Vec<_>>() {
            self.leaves(id, Some(Why::Closed));
        }
    }

    fn poll(&mut self, now: Instant) {
        while let Some(id) = self.busy.pop_first() {
            self.poll_one(id, now);
        }
    }

    fn poll_one(&mut self, id: PeerId, now: Instant) {
        let Some(peer) = self.peers.get_mut(&id) else { return };
        let mut happened = Vec::new();
        peer.poll(now, &mut happened);
        for one in happened {
            match one {
                Happened::Media(packet) => self.media(id, &packet, now),
                Happened::WholePicture(mid) => self.whole_picture(id, mid),
                Happened::Connected => self.connected(id),
                Happened::Closed => {
                    self.leaves(id, Some(Why::Lost));
                }
            }
        }
    }

    fn is_over(&self, now: Instant) -> bool {
        let patience =
            if self.had_somebody { self.shared.after_last } else { self.shared.before_first };
        self.empty_since.is_some_and(|since| now - since > patience)
    }

    // What is asked over the web.

    fn asked(&mut self, ask: Ask) {
        match ask {
            Ask::Join(join) => self.join(*join),
            Ask::Signal { peer, signal, ask } => {
                let theirs = self.peers.get(&peer).and_then(|peer| peer.signal.as_ref());
                if theirs.is_some_and(|theirs| theirs.id == signal) {
                    self.signalled(peer, ask);
                    self.busy.insert(peer);
                }
            }
            Ask::Hung { peer, signal } => {
                if let Some(peer) = self.peers.get_mut(&peer)
                    && peer.signal.as_ref().is_some_and(|theirs| theirs.id == signal)
                {
                    peer.signal = None;
                    peer.silent = Some(Instant::now());
                }
            }
        }
    }

    fn ordered(&mut self, order: Order) {
        match order {
            Order::People(done) => {
                let _ = done.send(self.peers.values().map(present).collect());
            }
            Order::Remove { who, done } => {
                let there = self.peers.values().find(|peer| peer.claims.sub == who);
                let there = there.map(|peer| peer.id);
                if let Some(id) = there {
                    // They were given newer permissions while they were here.
                    self.shared.put_out(&self.name, &who, token::now());
                    self.leaves(id, Some(Why::Removed));
                }
                let _ = done.send(there.is_some());
            }
            Order::Close(done) => {
                for id in self.peers.keys().copied().collect::<Vec<_>>() {
                    self.leaves(id, Some(Why::Closed));
                }
                let _ = done.send(());
            }
            Order::Most(most) => self.most = most,
        }
    }

    fn join(&mut self, join: Join) {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let Join { claims, can, session, signal, done } = join;
        // Again, as they may have been put out while they waited to get in.
        if self.shared.is_put_out(&claims) {
            let _ = done.send(Err(Why::Refused));
            return;
        }
        let same = self.peers.values_mut().find(|peer| peer.claims.sub == claims.sub);
        if let Some(peer) = same {
            let id = peer.id;
            if session.is_some_and(|session| session == peer.session) {
                peer.came_back(signal);
                let _ = done.send(Ok(id));
                return self.welcome(id, true);
            }
            self.leaves(id, Some(Why::Elsewhere));
        }
        let most = if self.most == 0 { PEOPLE } else { PEOPLE.min(self.most as usize) };
        if self.peers.len() >= most {
            let _ = done.send(Err(Why::Full));
            return;
        }
        let id = NEXT.fetch_add(1, Relaxed);
        if done.send(Ok(id)).is_err() {
            return;
        }
        let (net, packets) = (self.shared.net.clone(), self.packets.clone());
        let session = random_id("");
        let peer = Peer::new(id, session, claims, can, signal, net, packets, Instant::now());
        self.peers.insert(id, peer);
        self.empty_since = None;
        self.had_somebody = true;
        self.welcome(id, false);
        self.news = true;
    }

    /// Tells them everything that they would know if they had been here all the time.
    fn welcome(&mut self, id: PeerId, back: bool) {
        let Some(peer) = self.peers.get(&id) else { return };
        let (who, session) = (peer.claims.sub.clone(), peer.session.clone());
        self.tell(id, &Tell::Welcome { who, session, back });
        let people = self.people().into_iter().filter(|(one, _)| *one != id);
        self.tell(id, &Tell::People { people: people.map(|(_, person)| person).collect() });
        self.tell(id, &self.who_speaks());
        self.fresh_token(id);
        for track in self.tracks.values_mut().filter(|track| track.owner == id) {
            track.told = None;
        }
        self.wanted_changed(Instant::now());
        self.busy.insert(id);
    }

    fn signalled(&mut self, id: PeerId, ask: spjallapp_wire::Ask) {
        use spjallapp_wire::Ask;
        match ask {
            Ask::Offer(offer) => self.offer(id, offer),
            Ask::Look { sizes } => {
                if let Some(peer) = self.peers.get_mut(&id) {
                    peer.look = sizes;
                }
                self.aim(id);
                self.wanted_changed(Instant::now());
            }
            Ask::Mute { mid, muted } => {
                let mid = Mid::from(mid.as_str());
                let track = self.tracks.values_mut().find(|one| one.owner == id && one.mid == mid);
                if let Some(track) = track.filter(|track| track.muted != muted) {
                    track.muted = muted;
                    self.news = true;
                }
            }
            Ask::Ping => self.tell(id, &Tell::Pong),
            Ask::Leave => self.leaves(id, None),
            // They are in already.
            Ask::Join { .. } => self.leaves(id, Some(Why::Nonsense)),
        }
    }

    /// Everything that somebody sends and wants, and in which sections.
    fn offer(&mut self, id: PeerId, offer: Offer) {
        let sections = match sdp::sections(&offer.sdp) {
            Ok(sections) => sections,
            Err(error) => {
                log::warn!("somebody offers too much: {error:#}");
                return self.leaves(id, Some(Why::Nonsense));
            }
        };
        // What they get next is to be known to them as it is now.
        if self.news {
            let others = self.people().into_iter().filter(|(other, _)| *other != id);
            let people = others.map(|(_, person)| person).collect();
            self.tell(id, &Tell::People { people });
        }
        let refused = self.sends(id, offer.sends, &sections);
        self.gets(id, &offer.gets, &sections);
        let Some(peer) = self.peers.get_mut(&id) else { return };
        match peer.answer(offer.number, &offer.sdp, &sections) {
            Ok(Tell::Answer { number, sdp, gets, .. }) => {
                peer.tell(&Tell::Answer { number, sdp, gets, refused });
            }
            Ok(_) => {}
            Err(error) => {
                log::warn!("somebody cannot be answered: {error:#}");
                return self.leaves(id, Some(Why::Nonsense));
            }
        }
        self.aim(id);
        self.wanted_changed(Instant::now());
    }

    // What somebody sends.

    /// Returns the sections with what they may not.
    fn sends(
        &mut self,
        id: PeerId,
        mut sends: BTreeMap<String, Sends>,
        sections: &[sdp::Section],
    ) -> Vec<String> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        sends.retain(|mid, one| {
            sections.iter().any(|section| {
                section.mid == *mid && section.sends && section.audio == one.kind.is_sound()
            })
        });
        let theirs = self.tracks.iter().filter(|(_, track)| track.owner == id);
        let gone = theirs.filter(|(_, track)| {
            sends.get(&*track.mid).is_none_or(|sends| sends.kind != track.kind)
        });
        for number in gone.map(|(number, _)| *number).collect::<Vec<_>>() {
            self.end_track(number);
        }
        let mut refused = Vec::new();
        for (name, Sends { kind, muted, sizes }) in sends {
            let mid = Mid::from(name.as_str());
            let theirs = self.tracks.values_mut().filter(|track| track.owner == id);
            let (mut many, mut there) = (0, None);
            for track in theirs {
                many += 1;
                there = there.or((track.mid == mid).then_some(track));
            }
            if let Some(track) = there {
                self.news |= track.muted != muted;
                (track.muted, track.sizes) = (muted, sizes);
                continue;
            }
            if many >= TRACKS_EACH || !self.peers.get(&id).is_some_and(|peer| peer.may_send(kind)) {
                log::debug!("somebody may not send that");
                refused.push(name);
                continue;
            }
            let track = Track {
                owner: id,
                mid,
                kind,
                muted,
                sizes,
                codec: None,
                layers: Vec::new(),
                to: BTreeSet::new(),
                told: None,
                less_since: None,
                heard: Heard::default(),
            };
            self.tracks.insert(NEXT.fetch_add(1, Relaxed), track);
            self.news = true;
        }
        refused
    }

    fn end_track(&mut self, number: u64) {
        let Some(track) = self.tracks.remove(&number) else { return };
        for other in track.to {
            if let Some(peer) = self.peers.get_mut(&other) {
                peer.wants.remove(&number);
            }
        }
        if let Some(owner) = self.peers.get_mut(&track.owner) {
            owner.streams.retain(|_, theirs| *theirs != number);
        }
        self.news = true;
    }

    fn media(&mut self, id: PeerId, packet: &RtpPacket, now: Instant) {
        let ssrc = packet.header.ssrc;
        let Some(peer) = self.peers.get_mut(&id) else { return };
        if !peer.streams.contains_key(&ssrc) {
            let Some(stream) =
                peer.rtc.direct_api().stream_rx(&ssrc).map(|one| (one.mid(), one.rid()))
            else {
                return;
            };
            let place = self
                .tracks
                .iter_mut()
                .find(|(_, track)| track.owner == id && track.mid == stream.0);
            let Some((&number, track)) = place else { return };
            let size = SIZES.iter().position(|name| stream.1.as_deref() == Some(*name));
            let size = size.unwrap_or(0);
            // A sender that starts again does it with another number.
            track.layers.retain(|layer| layer.size != size);
            // It begins with a whole picture, so nobody has to ask for one.
            track.layers.push(Layer {
                ssrc,
                size,
                bytes: 0,
                rate: 0,
                last: now,
                asked: now,
                again: false,
            });
            track.layers.sort_by_key(|layer| layer.size);
            peer.streams.retain(|old, theirs| {
                *theirs != number || track.layers.iter().any(|layer| layer.ssrc == *old)
            });
            peer.streams.insert(ssrc, number);
            for other in track.to.clone() {
                self.aim(other);
            }
            return self.media(id, packet, now);
        }
        let number = peer.streams[&ssrc];
        let Some(track) = self.tracks.get_mut(&number) else { return };
        let sort = packet.header.payload_type;
        if track.codec.is_none_or(|codec| codec.pt() != sort) {
            let codec = peer.rtc.codec_config().find(|codec| codec.pt() == sort).copied();
            if codec.is_none() {
                return;
            }
            track.codec = codec;
        }
        self.pass(number, id, packet, now);
    }

    fn pass(&mut self, number: u64, id: PeerId, packet: &RtpPacket, now: Instant) {
        let Some(track) = self.tracks.get_mut(&number) else { return };
        let Some(codec) = track.codec else { return };
        let ssrc = packet.header.ssrc;
        if let Some(layer) = track.layers.iter_mut().find(|layer| layer.ssrc == ssrc) {
            layer.bytes += packet.payload.len() as u64 + 40;
            layer.last = now;
        }
        if track.kind.is_sound() && !track.muted {
            track.heard.packets += 1;
            if let Some(level) = packet.header.ext_vals.audio_level
                && level > LOUD
            {
                track.heard.loud += 1;
                let loudest = if track.heard.loud == 1 { level } else { track.heard.loudest };
                track.heard.loudest = loudest.max(level);
            }
        }
        if track.to.is_empty() {
            return;
        }
        let Some(at) = self.peers.get_mut(&id).map(|peer| peer.recorded(packet)) else { return };
        for other in &track.to {
            if let Some(peer) = self.peers.get_mut(other) {
                peer.pass(number, packet, &codec, at);
                self.busy.insert(*other);
            }
        }
    }

    /// Somebody lost too much to go on with a video.
    fn whole_picture(&mut self, id: PeerId, mid: Mid) {
        let Some(peer) = self.peers.get(&id) else { return };
        let Some(number) = peer.wanted_in(mid) else { return };
        let of = peer.wants.get(&number).and_then(|want| want.forward.current());
        if let Some(of) = of
            && !self.ask_whole_picture(number, of)
            && let Some(track) = self.tracks.get_mut(&number)
        {
            // They may not say it again. Who waits for another size is seen to anyway.
            track.layers.iter_mut().filter(|one| one.ssrc == of).for_each(|one| one.again = true);
        }
    }

    /// Not when it is too early for that.
    fn ask_whole_picture(&mut self, number: u64, of: Ssrc) -> bool {
        let now = Instant::now();
        let Some(track) = self.tracks.get_mut(&number) else { return true };
        let Some(layer) = track.layers.iter_mut().find(|layer| layer.ssrc == of) else {
            return true;
        };
        if now.saturating_duration_since(layer.asked) < PICTURE_EVERY {
            return false;
        }
        (layer.asked, layer.again) = (now, false);
        if let Some(owner) = self.peers.get_mut(&track.owner) {
            owner.ask_whole_picture(of);
            self.busy.insert(track.owner);
        }
        true
    }

    // What somebody wants to get.

    fn gets(&mut self, id: PeerId, gets: &BTreeMap<String, u64>, sections: &[sdp::Section]) {
        let Some(peer) = self.peers.get_mut(&id) else { return };
        let had: Vec<_> = peer.wants.iter().map(|(number, want)| (*number, want.mid)).collect();
        for (number, mid) in &had {
            if gets.get(&**mid) != Some(number) {
                peer.wants.remove(number);
                if let Some(track) = self.tracks.get_mut(number) {
                    track.to.remove(&id);
                }
            }
        }
        for section in sections.iter().filter(|section| section.receives && !section.sends) {
            let Some(number) = gets.get(&section.mid) else { continue };
            let mid = Mid::from(section.mid.as_str());
            // Something else can only be in it once their client knows that what was there ended.
            let free = !had.iter().any(|(_, before)| *before == mid);
            let Some(track) = self.tracks.get_mut(number) else { continue };
            if !free
                || track.owner == id
                || track.to.contains(&id)
                || track.kind.is_sound() != section.audio
                || !peer.may_receive()
            {
                continue;
            }
            // A voice and a face are played in step. A screen is not held up by either.
            let group = match track.kind {
                Kind::Screen => format!("{}-screen", track.owner),
                Kind::Microphone | Kind::Camera => track.owner.to_string(),
            };
            peer.want(*number, Want::new(section.audio, mid, group));
            peer.look.remove(&section.mid);
            track.to.insert(id);
        }
    }

    /// Chooses which size of each video somebody gets: what they want, or less when their line
    /// does not carry it.
    fn aim(&mut self, id: PeerId) {
        let Some(peer) = self.peers.get_mut(&id) else { return };
        let mut left = peer.estimate.map(|estimate| estimate as f64 * 0.95);
        let now = Instant::now();
        let mut videos = Vec::new();
        for (number, want) in &mut peer.wants {
            let Some(track) = self.tracks.get(number) else { continue };
            let look = peer.look.get(&*want.mid).copied();
            if want.audio || look == Some([0, 0]) {
                let only = track.layers.first().filter(|_| want.audio);
                want.forward.aim(only.map(|layer| layer.ssrc));
                left = left.map(|left| left - if want.audio { 40_000.0 } else { 0.0 });
                continue;
            }
            let layers: Vec<_> = track
                .coming(now)
                .map(|layer| (layer.ssrc, layer.size, layer.rate as f64))
                .collect();
            let best = track.enough(look);
            let most = layers.iter().rposition(|layer| layer.1 <= best).unwrap_or(0);
            if !layers.is_empty() {
                videos.push((track.kind != Kind::Screen, *number, layers, most, 0));
            }
        }
        // Everybody small first, then larger ones as long as there is room; screens before faces.
        videos.sort_by_key(|video| (video.0, video.1));
        for (_, _, layers, _, _) in &videos {
            left = left.map(|left| left - layers[0].2);
        }
        for (_, number, layers, most, chosen) in &mut videos {
            let Some(want) = peer.wants.get_mut(number) else { continue };
            let current = want.forward.waits_for().or(want.forward.current());
            let current = layers.iter().position(|layer| Some(layer.0) == current);
            let rates: Vec<_> = layers[..=*most].iter().map(|layer| layer.2).collect();
            (*chosen, left) = fitting(&rates, current, left, &mut want.short_since, now);
        }
        let mut waits = Vec::new();
        for (_, number, layers, _, chosen) in videos {
            let Some(want) = peer.wants.get_mut(&number) else { continue };
            let now = want.forward.current();
            if want.forward.waits_for().or(now) != Some(layers[chosen].0) {
                log::debug!("size {chosen} of {layers:?}, the line carries {:?}", peer.estimate);
            }
            want.forward.aim(Some(layers[chosen].0));
            waits.extend(want.forward.waits_for().map(|of| (number, of)));
        }
        for (number, of) in waits {
            self.ask_whole_picture(number, of);
        }
    }

    /// Tells everybody who sends a video how large anybody wants it, so that nobody makes pictures
    /// for no one.
    fn wanted_changed(&mut self, now: Instant) {
        let mut tell = Vec::new();
        for (number, track) in self.tracks.iter_mut().filter(|(_, track)| !track.kind.is_sound()) {
            let wanted = track.to.iter().filter_map(|id| {
                let peer = self.peers.get(id)?;
                let want = peer.wants.get(number)?;
                (!peer.is_hidden(want)).then(|| track.enough(peer.look(want.mid)) + 1)
            });
            let wanted = wanted.max().unwrap_or(0);
            let told = track.told.unwrap_or(SIZES.len());
            if track.told == Some(wanted) {
                track.less_since = None;
                continue;
            }
            if wanted < told {
                let since = *track.less_since.get_or_insert(now);
                if now - since < STOP_AFTER {
                    continue;
                }
            }
            track.less_since = None;
            track.told = Some(wanted);
            tell.push((track.owner, Tell::Wanted { mid: track.mid.to_string(), sizes: wanted }));
        }
        for (owner, wanted) in tell {
            self.tell(owner, &wanted);
        }
    }

    // What happens by itself.

    fn tick(&mut self, now: Instant) {
        self.ticks += 1;
        for id in self.lost(now) {
            self.leaves(id, Some(Why::Lost));
        }
        let again = self.tracks.iter().flat_map(|(number, track)| {
            let again = track.layers.iter().filter(|layer| layer.again);
            again.map(|layer| (*number, layer.ssrc))
        });
        for (number, of) in again.collect::<Vec<_>>() {
            self.ask_whole_picture(number, of);
        }
        if self.ticks.is_multiple_of(4) {
            self.speakers();
        }
        if self.ticks.is_multiple_of(5) {
            for layer in self.tracks.values_mut().flat_map(|track| &mut track.layers) {
                let rate = std::mem::take(&mut layer.bytes) * 8 * 2;
                layer.rate = if layer.rate == 0 { rate } else { (layer.rate * 3 + rate) / 4 };
            }
            for id in self.peers.keys().copied().collect::<Vec<_>>() {
                self.aim(id);
                self.reach_for(id);
                self.busy.insert(id);
            }
            self.wanted_changed(now);
        }
        if now - self.fresh_tokens > FRESH_TOKEN_EVERY {
            self.fresh_tokens = now;
            for id in self.peers.keys().copied().collect::<Vec<_>>() {
                self.fresh_token(id);
            }
        }
    }

    /// Lets the estimate of somebody's line grow up to what they could get. Of a line that carries
    /// little nobody can tell how much more it would, so it gets filled for a while now and then when
    /// they get less than they want.
    fn reach_for(&mut self, id: PeerId) {
        let Some(peer) = self.peers.get_mut(&id) else { return };
        let now = Instant::now();
        let (mut all, mut less) = (0, false);
        for (number, want) in peer.wants.iter().filter(|(_, want)| !peer.is_hidden(want)) {
            let Some(track) = self.tracks.get(number) else { continue };
            let best = track.enough(peer.look(want.mid));
            let sizes = track.coming(now).filter(|layer| want.audio || layer.size <= best);
            let Some(most) = sizes.max_by_key(|layer| layer.size) else { continue };
            all += most.rate;
            less |= !want.audio && want.forward.current() != Some(most.ssrc);
        }
        let desired = Bitrate::bps(all * 13 / 10 + 300_000);
        peer.less_since = less.then(|| peer.less_since.unwrap_or(now));
        let fill = peer.less_since.is_some_and(|since| {
            (now - since).as_millis() % FILL_EVERY.as_millis() < FILL_FOR.as_millis()
        });
        peer.rtc.bwe().set_bitrate(if fill { desired } else { Bitrate::ZERO }, desired);
    }

    fn lost(&self, now: Instant) -> Vec<PeerId> {
        let lost = |peer: &&Peer| {
            let quiet = now.saturating_duration_since(peer.heard);
            if peer.connected {
                return quiet > GONE;
            }
            quiet > NO_CONNECTION || peer.silent.is_some_and(|since| now - since > GONE)
        };
        self.peers.values().filter(lost).map(|peer| peer.id).collect()
    }

    fn speakers(&mut self) {
        // Somebody may send several sounds, or have ended the one that they spoke in.
        let mut speaking = BTreeSet::new();
        for track in self.tracks.values_mut().filter(|track| track.kind.is_sound()) {
            let heard = std::mem::take(&mut track.heard);
            if heard.loud > 0 && heard.loud * 5 >= heard.packets * 2 {
                speaking.insert(track.owner);
            }
        }
        if speaking != self.speaking {
            self.speaking = speaking;
            let speaking = self.who_speaks();
            self.peers.values_mut().for_each(|peer| peer.tell(&speaking));
        }
    }

    fn who_speaks(&self) -> Tell {
        let who =
            self.speaking.iter().filter_map(|id| Some(self.peers.get(id)?.claims.sub.clone()));
        Tell::Speaking { who: who.collect() }
    }

    fn connected(&mut self, id: PeerId) {
        let Some(peer) = self.peers.get_mut(&id) else { return };
        if !std::mem::replace(&mut peer.connected, true) {
            self.shared.happened(&self.name, &peer.claims.sub, "participant_joined");
        }
    }

    /// Somebody is gone. They are told why, unless they said so themselves.
    fn leaves(&mut self, id: PeerId, why: Option<Why>) {
        if let Some(why) = why {
            self.tell(id, &Tell::Over { why });
        }
        let theirs = self.tracks.iter().filter(|(_, track)| track.owner == id);
        for number in theirs.map(|(number, _)| *number).collect::<Vec<_>>() {
            self.end_track(number);
        }
        let Some(mut peer) = self.peers.remove(&id) else { return };
        for track in self.tracks.values_mut() {
            track.to.remove(&id);
        }
        peer.forget();
        let what =
            if peer.connected { "participant_left" } else { "participant_connection_aborted" };
        self.shared.happened(&self.name, &peer.claims.sub, what);
        self.news = true;
        // It says goodbye to them, if they are still there.
        if peer.rtc.close().is_ok() {
            let now = Instant::now();
            peer.poll(now, &mut Vec::new());
        }
        if self.peers.is_empty() {
            self.empty_since = Some(Instant::now());
        }
    }

    // Telling people things.

    fn people(&self) -> Vec<(PeerId, Person)> {
        let mut sends: HashMap<PeerId, Vec<Shown>> = HashMap::new();
        for (&number, &Track { owner, kind, muted, .. }) in &self.tracks {
            sends.entry(owner).or_default().push(Shown { number, kind, muted });
        }
        let mut person = |peer: &Peer| Person {
            who: peer.claims.sub.clone(),
            name: peer.claims.name.clone(),
            can: peer.can.clone(),
            sends: sends.remove(&peer.id).unwrap_or_default(),
        };
        self.peers.values().map(|peer| (peer.id, person(peer))).collect()
    }

    fn tell_everybody(&mut self, now: Instant) {
        (self.news, self.told) = (false, now);
        let all = self.people();
        for peer in self.peers.values_mut() {
            let others = all.iter().filter(|(id, _)| *id != peer.id);
            peer.tell(&Tell::People { people: others.map(|(_, person)| person.clone()).collect() });
        }
    }

    fn tell(&mut self, id: PeerId, message: &Tell) {
        if let Some(peer) = self.peers.get_mut(&id) {
            peer.tell(message);
        }
    }

    /// With which somebody can come back when their connection is lost, long after the first one
    /// was good.
    fn fresh_token(&mut self, id: PeerId) {
        let Some(peer) = self.peers.get_mut(&id) else { return };
        let token = self.shared.key.sign(&peer.claims, FRESH_TOKEN_LASTS);
        peer.tell(&Tell::Token { token });
    }
}

fn present(peer: &Peer) -> Present {
    Present {
        id: peer.id,
        who: peer.claims.sub.clone(),
        name: peer.claims.name.clone(),
        connected: peer.connected,
        joined: peer.joined,
    }
}

/// Which of the sizes somebody gets, by how much comes of each, and what is `left` for others then.
/// The smallest is already paid for. `None` is when nobody knows yet what their line carries.
fn fitting(
    rates: &[f64],
    current: Option<usize>,
    left: Option<f64>,
    short_since: &mut Option<Instant>,
    now: Instant,
) -> (usize, Option<f64>) {
    let most = rates.len() - 1;
    let Some(mut left) = left else {
        *short_since = None;
        return (most, None);
    };
    let current = current.map(|current| current.min(most));
    let mut fits = 0;
    while fits < most {
        let more = rates[fits + 1] - rates[fits];
        // Going up needs some room to spare, or it would go up and down all the time.
        let has = current.is_some_and(|current| current > fits);
        if left < if has { more } else { more * 1.2 } {
            break;
        }
        left -= more;
        fits += 1;
    }
    let Some(current) = current.filter(|current| *current > fits) else {
        *short_since = None;
        return (fits, Some(left));
    };
    let more = rates[current] - rates[fits];
    let since = *short_since.get_or_insert(now);
    if left < more / 3.0 || now.saturating_duration_since(since) > SHORT_FOR {
        *short_since = None;
        return (fits, Some(left));
    }
    (current, Some(left - more))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_size_is_large_enough_when_one_side_is() {
        let mut track = Track {
            owner: 1,
            mid: Mid::from("0"),
            kind: Kind::Camera,
            muted: false,
            sizes: vec![[320, 180], [640, 360], [1280, 720]],
            codec: None,
            layers: Vec::new(),
            to: BTreeSet::new(),
            told: None,
            less_since: None,
            heard: Heard::default(),
        };
        let looks = [Some([300, 400]), Some([321, 181]), Some([2000, 2000]), None];
        assert_eq!(looks.map(|look| track.enough(look)), [0, 1, 2, 2]);
        track.sizes.truncate(1);
        assert_eq!(looks.map(|look| track.enough(look)), [0; 4]);
        track.sizes.clear();
        assert_eq!(looks.map(|look| track.enough(look)), [2; 4]);
    }

    #[test]
    fn a_line_that_is_too_small_gets_a_smaller_size_after_a_while() {
        let rates = [100.0, 300.0, 900.0];
        let start = Instant::now();
        let mut since = None;
        let mut at = |current, left: f64, ms| {
            let now = start + Duration::from_millis(ms);
            fitting(&rates, current, Some(left - rates[0]), &mut since, now).0
        };
        assert_eq!(at(Some(2), 600.0, 0), 2, "it may be over soon");
        assert_eq!(at(Some(2), 600.0, 1000), 2);
        assert_eq!(at(Some(2), 600.0, 1600), 1);
        assert_eq!(at(Some(1), 600.0, 2000), 1);
        // It was over in between, and counts from the beginning.
        assert_eq!(at(Some(2), 600.0, 3000), 2);
        assert_eq!(at(Some(2), 1000.0, 4000), 2);
        assert_eq!(at(Some(2), 600.0, 5000), 2);
        // Far too small.
        assert_eq!(at(Some(2), 350.0, 5100), 1);
        assert_eq!(at(Some(2), 110.0, 5200), 0);
        // Up only with room to spare.
        assert_eq!(at(Some(1), 950.0, 6000), 1);
        assert_eq!(at(Some(1), 1100.0, 6500), 2);
    }

    #[test]
    fn what_nobody_knows_yet_is_no_reason_for_less() {
        let mut since = Some(Instant::now());
        assert_eq!(fitting(&[1.0, 2.0], None, None, &mut since, Instant::now()), (1, None));
        assert_eq!(since, None);
        assert_eq!(fitting(&[5.0], Some(2), Some(-3.0), &mut since, Instant::now()).0, 0);
    }
}
