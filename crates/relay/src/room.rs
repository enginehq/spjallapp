//! A call. One task has everybody in it with their connections, so nothing here is shared.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

use str0m::bwe::Bitrate;
use str0m::format::{Codec, PayloadParams};
use str0m::media::Mid;
use str0m::rtp::{RtpPacket, Ssrc};
use tokio::sync::{mpsc, oneshot};

use crate::Shared;
use crate::limits::{PEOPLE, TRACKS_EACH};
use crate::net::{Arrived, PeerId};
use crate::peer::{Happened, Peer, Signal, Want};
use crate::proto::{
    self, AUDIO, Action, AddTrackRequest, CodecInfo, JoinRequest, JoinResponse, LIMIT_EXCEEDED,
    LeaveRequest, NOT_ALLOWED, ParticipantInfo, ParticipantUpdate, Pong, Reason, ReconnectResponse,
    Request, RequestResponse, Response, ServerInfo, SpeakerInfo, SpeakersChanged, State,
    SubscribedCodec, SubscribedQuality, SubscribedQualityUpdate, TrackInfo, TrackPublishedResponse,
    TrackSubscribed, UpdateSubscription, UpdateTrackSettings, VideoLayer,
};
use crate::sdp;
use crate::token::{self, Claims};

/// How often things are looked at that nobody asks for.
const TICK: Duration = Duration::from_millis(100);
/// Who is heard of no more is gone. A phone that changes networks takes a few seconds.
const GONE: Duration = Duration::from_secs(20);
/// Somebody who never got a connection for voice and video.
const NO_CONNECTION: Duration = Duration::from_secs(30);
/// A client is told of this and closes a web connection that is quiet for longer.
const PING_EVERY: i32 = 5;
const PING_PATIENCE: i32 = 15;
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
/// How loud somebody has to be to count as speaking, in dB below the loudest there is.
const LOUD: i8 = -35;

/// By the people in it, and those who want to be.
pub enum Ask {
    Join(Box<Join>),
    Signal {
        peer: PeerId,
        signal: u64,
        request: Request,
    },
    /// A web connection ended.
    Hung {
        peer: PeerId,
        signal: u64,
    },
}

/// By our other servers. These come first.
pub enum Order {
    People(oneshot::Sender<Vec<ParticipantInfo>>),
    Remove { who: String, done: oneshot::Sender<bool> },
    Close(oneshot::Sender<()>),
    Most(u32),
}

pub struct Join {
    pub claims: Claims,
    pub request: JoinRequest,
    pub signal: Signal,
    pub done: oneshot::Sender<Result<PeerId, Refused>>,
}

pub enum Refused {
    Full,
    PutOut,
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
    /// What the client calls it.
    cid: String,
    info: TrackInfo,
    mid: Option<Mid>,
    codec: Option<PayloadParams>,
    layers: Vec<Layer>,
    /// Who gets it.
    to: BTreeSet<PeerId>,
    /// The best that its owner was told that anybody wants: 0 to 2, or nothing.
    told: Option<Option<i32>>,
    less_since: Option<Instant>,
    heard: Heard,
}

/// One size of a video, or the only one, or a sound.
struct Layer {
    ssrc: Ssrc,
    quality: i32,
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
    /// The sizes that can be chosen: what nothing comes of cannot, unless nothing comes of any.
    fn sizes(&self, now: Instant) -> impl Iterator<Item = &Layer> {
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
    tracks: HashMap<String, Track>,
    packets: mpsc::Sender<Arrived>,
    shared: Arc<Shared>,
    /// Who may have something to send.
    busy: BTreeSet<PeerId>,
    empty_since: Option<Instant>,
    had_somebody: bool,
    ticks: u64,
    fresh_tokens: Instant,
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
        tracks: HashMap::new(),
        packets,
        shared: shared.clone(),
        busy: BTreeSet::new(),
        empty_since: Some(now),
        had_somebody: false,
        ticks: 0,
        fresh_tokens: now,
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
            self.leaves(id, Reason::RoomDeleted, Some(Action::Disconnect));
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
                    self.leaves(id, Reason::ConnectionTimeout, Some(Action::Reconnect));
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
            Ask::Signal { peer, signal, request } => {
                let theirs = self.peers.get(&peer).and_then(|peer| peer.signal.as_ref());
                if theirs.is_some_and(|theirs| theirs.id == signal) {
                    self.request(peer, request);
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
                let _ = done.send(self.peers.keys().map(|id| self.info(*id)).collect());
            }
            Order::Remove { who, done } => {
                let there = self.peers.values().find(|peer| peer.claims.sub == who);
                let there = there.map(|peer| peer.id);
                if let Some(id) = there {
                    // They were given newer permissions while they were here.
                    self.shared.put_out(&self.name, &who, token::now());
                    self.leaves(id, Reason::ParticipantRemoved, Some(Action::Disconnect));
                }
                let _ = done.send(there.is_some());
            }
            Order::Close(done) => {
                for id in self.peers.keys().copied().collect::<Vec<_>>() {
                    self.leaves(id, Reason::RoomDeleted, Some(Action::Disconnect));
                }
                let _ = done.send(());
            }
            Order::Most(most) => self.most = most,
        }
    }

    fn join(&mut self, join: Join) {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let Join { claims, request, signal, done } = join;
        // Again, as they may have been put out while they waited to get in.
        if self.shared.is_put_out(&claims) {
            let _ = done.send(Err(Refused::PutOut));
            return;
        }
        let same = self.peers.values().find(|peer| peer.claims.sub == claims.sub);
        let same = same.map(|peer| (peer.id, peer.sid.clone()));
        if request.reconnect {
            let Some((id, _)) = same.filter(|(_, sid)| *sid == request.participant_sid) else {
                // Not known here any more. They start again from the beginning.
                let leave = LeaveRequest {
                    reason: Reason::StateMismatch as i32,
                    action: Action::Reconnect as i32,
                };
                let message = proto::SignalResponse { message: Some(Response::Leave(leave)) };
                signal.say(prost::Message::encode_to_vec(&message));
                let _ = done.send(Ok(0));
                return;
            };
            let _ = done.send(Ok(id));
            self.came_back(id, signal);
            return;
        }
        if let Some((id, _)) = same {
            self.leaves(id, Reason::DuplicateIdentity, Some(Action::Disconnect));
        }
        let most = if self.most == 0 { PEOPLE } else { PEOPLE.min(self.most as usize) };
        if self.peers.len() >= most {
            let _ = done.send(Err(Refused::Full));
            return;
        }
        let id = NEXT.fetch_add(1, Relaxed);
        let wants_all =
            request.connection_settings.as_ref().is_some_and(|settings| settings.auto_subscribe);
        let peer = Peer::new(
            id,
            random_id("PA_"),
            claims,
            wants_all,
            signal,
            self.shared.net.clone(),
            self.packets.clone(),
            Instant::now(),
        );
        if done.send(Ok(id)).is_err() {
            return;
        }
        let others = self.peers.keys().map(|id| self.info(*id)).collect();
        self.peers.insert(id, peer);
        self.empty_since = None;
        self.had_somebody = true;
        let info = self.info(id);
        let room = proto::Room {
            sid: self.sid.clone(),
            name: self.name.clone(),
            max_participants: self.most,
            creation_time: self.created as i64,
            num_participants: self.peers.len() as u32,
        };
        self.tell(
            id,
            Response::Join(JoinResponse {
                room: Some(room),
                participant: Some(info),
                other_participants: others,
                server_version: VERSION.into(),
                ping_timeout: PING_PATIENCE,
                ping_interval: PING_EVERY,
                server_info: Some(server_info()),
                fast_publish: true,
            }),
        );
        self.fresh_token(id);
        self.tell_others(id);
        for track in request.add_track_requests {
            self.add_track(id, track);
        }
        if let Some(offer) = request.publisher_offer {
            self.offer(id, &offer);
        }
        if wants_all {
            self.want_all_of(id, None);
        }
        self.busy.insert(id);
    }

    fn came_back(&mut self, id: PeerId, signal: Signal) {
        let Some(peer) = self.peers.get_mut(&id) else { return };
        peer.came_back(signal);
        // Nothing else may come before this.
        peer.tell(Response::Reconnect(ReconnectResponse { server_info: Some(server_info()) }));
        let participants = self.peers.keys().map(|id| self.info(*id)).collect();
        self.tell(id, Response::Update(ParticipantUpdate { participants }));
        self.fresh_token(id);
        for track in self.tracks.values_mut().filter(|track| track.owner == id) {
            track.told = None;
        }
        self.wanted_changed(Instant::now());
        if let Some(peer) = self.peers.get_mut(&id) {
            peer.ask();
        }
        self.busy.insert(id);
    }

    fn request(&mut self, id: PeerId, request: Request) {
        match request {
            Request::Offer(offer) => self.offer(id, &offer),
            // Everybody calls this server, so it does not have to know where they are.
            Request::Trickle(_) => {}
            Request::AddTrack(track) => self.add_track(id, track),
            Request::Mute(mute) => {
                if let Some(track) = self.tracks.get_mut(&mute.sid)
                    && track.owner == id
                    && track.info.muted != mute.muted
                {
                    track.info.muted = mute.muted;
                    self.tell_others(id);
                }
            }
            Request::Subscription(change) => self.subscription(id, change),
            Request::TrackSetting(setting) => self.setting(id, &setting),
            Request::Leave(_) => self.leaves(id, Reason::ClientInitiated, None),
            Request::Ping(at) => self.tell(id, Response::Pong(at)),
            Request::PingReq(ping) => {
                let timestamp = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |time| time.as_millis() as i64);
                let pong = Pong { last_ping_timestamp: ping.timestamp, timestamp };
                self.tell(id, Response::PongResp(pong));
            }
        }
    }

    // What somebody sends.

    fn add_track(&mut self, id: PeerId, asked: AddTrackRequest) {
        let Some(peer) = self.peers.get(&id) else { return };
        let again = self.tracks.values().find(|one| one.owner == id && one.cid == asked.cid);
        if let Some(track) = again {
            let track = TrackPublishedResponse { cid: asked.cid, track: Some(track.info.clone()) };
            return self.tell(id, Response::TrackPublished(track));
        }
        let many = self.tracks.values().filter(|track| track.owner == id).count() >= TRACKS_EACH;
        if many || !peer.may_send(asked.source) || asked.cid.is_empty() {
            log::debug!("somebody may not send that");
            let reason = if many { LIMIT_EXCEEDED } else { NOT_ALLOWED };
            let refused = RequestResponse { reason, add_track: Some(asked) };
            return self.tell(id, Response::Refused(refused));
        }
        let audio = asked.kind == AUDIO;
        let codec = asked.simulcast_codecs.first().map(|one| one.codec.to_lowercase());
        let codec = codec.filter(|codec| !codec.is_empty());
        let mime_type = match (audio, codec) {
            (true, _) => "audio/opus".to_owned(),
            (false, Some(codec)) if codec.starts_with("video/") => codec,
            (false, Some(codec)) => format!("video/{codec}"),
            (false, None) => "video/vp8".to_owned(),
        };
        let sid = random_id(match (audio, asked.source) {
            (true, _) => "TR_A",
            (false, 1) => "TR_VC",
            (false, 3) => "TR_VS",
            (false, _) => "TR_V",
        });
        let info = TrackInfo {
            sid: sid.clone(),
            kind: asked.kind,
            name: asked.name,
            muted: asked.muted,
            width: asked.width,
            height: asked.height,
            simulcast: asked.layers.len() > 1,
            disable_dtx: asked.disable_dtx,
            source: asked.source,
            layers: asked.layers.clone(),
            codecs: vec![CodecInfo {
                mime_type: mime_type.clone(),
                mid: String::new(),
                cid: asked.cid.clone(),
                layers: asked.layers,
            }],
            mime_type,
            mid: String::new(),
            stereo: asked.stereo,
            disable_red: true,
            encryption: asked.encryption,
            // It gets into what others are answered, where anything else would mean something.
            stream: if is_plain(&asked.stream) { asked.stream } else { String::new() },
            audio_features: asked.audio_features,
            backup_codec_policy: asked.backup_codec_policy,
            packet_trailer_features: asked.packet_trailer_features,
        };
        let track = Track {
            owner: id,
            cid: asked.cid.clone(),
            info: info.clone(),
            mid: None,
            codec: None,
            layers: Vec::new(),
            to: BTreeSet::new(),
            told: None,
            less_since: None,
            heard: Heard::default(),
        };
        self.tracks.insert(sid, track);
        let answer = TrackPublishedResponse { cid: asked.cid, track: Some(info) };
        self.tell(id, Response::TrackPublished(answer));
    }

    fn offer(&mut self, id: PeerId, offer: &proto::SessionDescription) {
        let sections = match sdp::sections(&offer.sdp) {
            Ok(sections) => sections,
            Err(error) => {
                log::warn!("somebody offers too much: {error:#}");
                return self.leaves(id, Reason::JoinFailure, Some(Action::Reconnect));
            }
        };
        let (mut new, mut gone) = (Vec::new(), Vec::new());
        for (sid, track) in self.tracks.iter_mut().filter(|(_, track)| track.owner == id) {
            let called = |section: &&sdp::Section| {
                section.sends && section.track.as_deref() == Some(track.cid.as_str())
            };
            let place = match track.mid {
                None => sections.iter().find(called),
                Some(mid) => {
                    sections.iter().find(|one| one.sends && Mid::from(one.mid.as_str()) == mid)
                }
            };
            match (place, track.mid) {
                (Some(place), None) => {
                    let mid = Mid::from(place.mid.as_str());
                    track.mid = Some(mid);
                    track.info.mid = mid.to_string();
                    track.info.codecs.iter_mut().for_each(|one| one.mid = mid.to_string());
                    new.push(sid.clone());
                }
                (None, Some(_)) => gone.push(sid.clone()),
                _ => {}
            }
        }
        for sid in &gone {
            self.end_track(sid);
        }
        let Some(peer) = self.peers.get_mut(&id) else { return };
        if let Err(error) = peer.answer(offer, &sections) {
            log::warn!("somebody cannot be answered: {error:#}");
            return self.leaves(id, Reason::JoinFailure, Some(Action::Reconnect));
        }
        peer.ask();
        self.aim(id);
        if !new.is_empty() || !gone.is_empty() {
            self.tell_others(id);
        }
        let all: Vec<_> = self.peers.values().filter(|one| one.wants_all && one.id != id).collect();
        let all: Vec<_> = all.iter().map(|one| one.id).collect();
        for other in all {
            for sid in &new {
                self.want(other, sid);
            }
        }
    }

    fn end_track(&mut self, sid: &str) {
        let Some(track) = self.tracks.remove(sid) else { return };
        for other in track.to {
            if let Some(peer) = self.peers.get_mut(&other) {
                peer.unwant(sid);
                peer.ask();
                self.busy.insert(other);
            }
        }
        if let Some(owner) = self.peers.get_mut(&track.owner) {
            owner.streams.retain(|_, theirs| theirs != sid);
        }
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
                .find(|(_, track)| track.owner == id && track.mid == Some(stream.0));
            let Some((sid, track)) = place else { return };
            // Of the names that everybody uses. The only one is the first one.
            let quality = match stream.1.as_deref() {
                Some("f") => 2,
                Some("h") => 1,
                _ => 0,
            };
            // A sender that starts again does it with another number.
            track.layers.retain(|layer| layer.quality != quality);
            // It begins with a whole picture, so nobody has to ask for one.
            track.layers.push(Layer {
                ssrc,
                quality,
                bytes: 0,
                rate: 0,
                last: now,
                asked: now,
                again: false,
            });
            track.layers.sort_by_key(|layer| layer.quality);
            let sid = sid.clone();
            peer.streams.retain(|old, theirs| {
                *theirs != sid || track.layers.iter().any(|layer| layer.ssrc == *old)
            });
            peer.streams.insert(ssrc, sid.clone());
            for other in track.to.clone() {
                self.aim(other);
            }
            return self.media(id, packet, now);
        }
        let sid = &peer.streams[&ssrc];
        let Some(track) = self.tracks.get_mut(sid) else { return };
        let sort = packet.header.payload_type;
        if track.codec.is_none_or(|codec| codec.pt() != sort) {
            let codec = peer.rtc.codec_config().find(|codec| codec.pt() == sort).copied();
            let Some(codec) = codec else { return };
            track.codec = Some(codec);
            let mime_type = mime_type(codec.spec().codec);
            if !track.info.mime_type.eq_ignore_ascii_case(mime_type) {
                track.info.mime_type = mime_type.into();
                track.info.codecs.iter_mut().for_each(|one| one.mime_type = mime_type.into());
                let sid = sid.clone();
                self.tell_others(id);
                return self.pass(&sid, id, packet, now);
            }
        }
        let sid = sid.clone();
        self.pass(&sid, id, packet, now);
    }

    fn pass(&mut self, sid: &str, id: PeerId, packet: &RtpPacket, now: Instant) {
        let Some(track) = self.tracks.get_mut(sid) else { return };
        let Some(codec) = track.codec else { return };
        let ssrc = packet.header.ssrc;
        if let Some(layer) = track.layers.iter_mut().find(|layer| layer.ssrc == ssrc) {
            layer.bytes += packet.payload.len() as u64 + 40;
            layer.last = now;
        }
        if track.info.kind == AUDIO && !track.info.muted {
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
                peer.pass(sid, packet, &codec, at);
                self.busy.insert(*other);
            }
        }
    }

    /// Somebody lost too much to go on with a video.
    fn whole_picture(&mut self, id: PeerId, mid: Mid) {
        let Some(peer) = self.peers.get(&id) else { return };
        let Some(sid) = peer.wanted_in(mid) else { return };
        let of = peer.wants.get(sid).and_then(|want| want.forward.current());
        let sid = sid.to_owned();
        if let Some(of) = of
            && !self.ask_whole_picture(&sid, of)
            && let Some(track) = self.tracks.get_mut(&sid)
        {
            // They may not say it again. Who waits for another size is seen to anyway.
            track.layers.iter_mut().filter(|one| one.ssrc == of).for_each(|one| one.again = true);
        }
    }

    /// Not when it is too early for that.
    fn ask_whole_picture(&mut self, sid: &str, of: Ssrc) -> bool {
        let now = Instant::now();
        let Some(track) = self.tracks.get_mut(sid) else { return true };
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

    fn subscription(&mut self, id: PeerId, change: UpdateSubscription) {
        let of_people = change.participant_tracks.into_iter().flat_map(|one| one.track_sids);
        for sid in change.track_sids.into_iter().chain(of_people) {
            if change.subscribe {
                self.want(id, &sid);
            } else {
                self.unwant(id, &sid);
            }
        }
        self.wanted_changed(Instant::now());
    }

    fn want_all_of(&mut self, id: PeerId, of: Option<PeerId>) {
        let theirs = self.tracks.iter().filter(|(_, track)| {
            track.owner != id && track.mid.is_some() && of.is_none_or(|of| of == track.owner)
        });
        for sid in theirs.map(|(sid, _)| sid.clone()).collect::<Vec<_>>() {
            self.want(id, &sid);
        }
    }

    fn want(&mut self, id: PeerId, sid: &str) {
        let Some(track) = self.tracks.get(sid) else { return };
        if track.owner == id || track.to.contains(&id) {
            return;
        }
        let Some(of) = self.peers.get(&track.owner).map(|owner| owner.sid.clone()) else { return };
        let Some(peer) = self.peers.get_mut(&id).filter(|peer| peer.may_receive()) else { return };
        let want = Want::new(track.info.kind == AUDIO, &of, &track.info.stream);
        peer.wants.insert(sid.into(), want);
        peer.ask();
        self.busy.insert(id);
        let Some(track) = self.tracks.get_mut(sid) else { return };
        let first = track.to.is_empty();
        track.to.insert(id);
        let owner = track.owner;
        if first {
            self.tell(owner, Response::TrackSubscribed(TrackSubscribed { track_sid: sid.into() }));
        }
        self.aim(id);
        self.wanted_changed(Instant::now());
    }

    fn unwant(&mut self, id: PeerId, sid: &str) {
        if let Some(track) = self.tracks.get_mut(sid) {
            track.to.remove(&id);
        }
        if let Some(peer) = self.peers.get_mut(&id)
            && peer.unwant(sid).is_some()
        {
            peer.ask();
            self.busy.insert(id);
        }
    }

    fn setting(&mut self, id: PeerId, setting: &UpdateTrackSettings) {
        let Some(peer) = self.peers.get_mut(&id) else { return };
        for sid in &setting.track_sids {
            if let Some(want) = peer.wants.get_mut(sid) {
                want.hidden = setting.disabled;
                want.quality = setting.quality.clamp(0, 2);
                want.size = (setting.width, setting.height);
            }
        }
        self.aim(id);
        self.wanted_changed(Instant::now());
    }

    /// Chooses which size of each video somebody gets: what they want, or less when their line
    /// does not carry it.
    fn aim(&mut self, id: PeerId) {
        let Some(peer) = self.peers.get_mut(&id) else { return };
        let mut left = peer.estimate.map(|estimate| estimate as f64 * 0.95);
        let now = Instant::now();
        let mut videos = Vec::new();
        for (sid, want) in &mut peer.wants {
            let Some(track) = self.tracks.get(sid) else { continue };
            if want.hidden || want.audio || want.mid.is_none() {
                let only = track.layers.first().filter(|_| want.audio && !want.hidden);
                want.forward.aim(only.map(|layer| layer.ssrc));
                left = left.map(|left| left - if want.audio { 40_000.0 } else { 0.0 });
                continue;
            }
            let layers: Vec<_> = track
                .sizes(now)
                .map(|layer| (layer.ssrc, layer.quality, layer.rate as f64))
                .collect();
            let best = wanted_quality(want, &track.info);
            let most = layers.iter().rposition(|layer| layer.1 <= best).unwrap_or(0);
            if !layers.is_empty() {
                videos.push((track.info.source != 3, sid.clone(), layers, most, 0));
            }
        }
        // Everybody small first, then larger ones as long as there is room; screens before faces.
        videos.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
        for (_, _, layers, _, _) in &videos {
            left = left.map(|left| left - layers[0].2);
        }
        for (_, sid, layers, most, chosen) in &mut videos {
            let Some(want) = peer.wants.get_mut(sid) else { continue };
            let current = want.forward.waits_for().or(want.forward.current());
            let current = layers.iter().position(|layer| Some(layer.0) == current);
            let rates: Vec<_> = layers[..=*most].iter().map(|layer| layer.2).collect();
            (*chosen, left) = fitting(&rates, current, left, &mut want.short_since, now);
        }
        let mut waits = Vec::new();
        for (_, sid, layers, _, chosen) in videos {
            let Some(want) = peer.wants.get_mut(&sid) else { continue };
            let now = want.forward.current();
            if want.forward.waits_for().or(now) != Some(layers[chosen].0) {
                log::debug!("size {chosen} of {layers:?}, the line carries {:?}", peer.estimate);
            }
            want.forward.aim(Some(layers[chosen].0));
            waits.extend(want.forward.waits_for().map(|of| (sid, of)));
        }
        for (sid, of) in waits {
            self.ask_whole_picture(&sid, of);
        }
    }

    /// Tells everybody who sends a video how large anybody wants it, so that nobody makes pictures
    /// for no one.
    fn wanted_changed(&mut self, now: Instant) {
        let mut tell = Vec::new();
        for (sid, track) in self.tracks.iter_mut().filter(|(_, track)| track.info.kind != AUDIO) {
            let wanted = track
                .to
                .iter()
                .filter_map(|id| self.peers.get(id)?.wants.get(sid))
                .filter(|want| !want.hidden)
                .map(|want| wanted_quality(want, &track.info))
                .max();
            let told = track.told.unwrap_or(Some(2));
            if track.told.is_some() && wanted == told {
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
            let qualities: Vec<_> = (0..3)
                .map(|quality| SubscribedQuality {
                    quality,
                    enabled: wanted.is_some_and(|wanted| quality <= wanted),
                })
                .collect();
            let codec = track.info.mime_type.trim_start_matches("video/").to_lowercase();
            tell.push((
                track.owner,
                SubscribedQualityUpdate {
                    track_sid: sid.clone(),
                    qualities: qualities.clone(),
                    codecs: vec![SubscribedCodec { codec, qualities }],
                },
            ));
        }
        for (owner, update) in tell {
            self.tell(owner, Response::SubscribedQuality(update));
        }
    }

    // What happens by itself.

    fn tick(&mut self, now: Instant) {
        self.ticks += 1;
        for (id, reason) in self.lost(now) {
            self.leaves(id, reason, Some(Action::Reconnect));
        }
        let again = self.tracks.iter().flat_map(|(sid, track)| {
            let again = track.layers.iter().filter(|layer| layer.again);
            again.map(|layer| (sid.clone(), layer.ssrc))
        });
        for (sid, of) in again.collect::<Vec<_>>() {
            self.ask_whole_picture(&sid, of);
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
        for (sid, want) in peer.wants.iter().filter(|(_, want)| !want.hidden && want.mid.is_some())
        {
            let Some(track) = self.tracks.get(sid) else { continue };
            let best = wanted_quality(want, &track.info);
            let sizes = track.sizes(now).filter(|layer| want.audio || layer.quality <= best);
            let Some(most) = sizes.max_by_key(|layer| layer.quality) else { continue };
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

    fn lost(&self, now: Instant) -> Vec<(PeerId, Reason)> {
        let lost = |peer: &Peer| {
            let quiet = now.saturating_duration_since(peer.heard);
            match peer.state {
                State::Active if quiet > GONE => Some(Reason::ConnectionTimeout),
                State::Active => None,
                _ if quiet > NO_CONNECTION => Some(Reason::JoinFailure),
                _ => peer
                    .silent
                    .is_some_and(|since| now - since > GONE)
                    .then_some(Reason::SignalClose),
            }
        };
        self.peers.values().filter_map(|peer| Some((peer.id, lost(peer)?))).collect()
    }

    fn speakers(&mut self) {
        // Somebody may send several sounds, or have ended the one that they spoke in.
        let mut loud: HashMap<PeerId, i8> = HashMap::new();
        for track in self.tracks.values_mut().filter(|track| track.info.kind == AUDIO) {
            let heard = std::mem::take(&mut track.heard);
            if heard.loud > 0 && heard.loud * 5 >= heard.packets * 2 {
                let loudest = loud.entry(track.owner).or_insert(heard.loudest);
                *loudest = heard.loudest.max(*loudest);
            }
        }
        let mut changed = Vec::new();
        for peer in self.peers.values_mut() {
            let loudest = loud.get(&peer.id);
            if std::mem::replace(&mut peer.speaking, loudest.is_some()) != loudest.is_some() {
                let level = loudest.map_or(0.0, |loudest| 10_f32.powf(f32::from(*loudest) / 20.0));
                changed.push(SpeakerInfo { sid: peer.sid.clone(), level, active: peer.speaking });
            }
        }
        if !changed.is_empty() {
            for peer in self.peers.values_mut() {
                peer.tell(Response::SpeakersChanged(SpeakersChanged { speakers: changed.clone() }));
            }
        }
    }

    fn connected(&mut self, id: PeerId) {
        let Some(peer) = self.peers.get_mut(&id) else { return };
        if peer.state == State::Active {
            return;
        }
        peer.state = State::Active;
        self.shared.happened(&self.name, &peer.claims.sub, "participant_joined");
        self.tell_others(id);
    }

    /// Somebody is gone. They are told so when there is something they can do.
    fn leaves(&mut self, id: PeerId, reason: Reason, action: Option<Action>) {
        if let Some(action) = action {
            let leave = LeaveRequest { reason: reason as i32, action: action as i32 };
            self.tell(id, Response::Leave(leave));
        }
        let theirs = self.tracks.iter().filter(|(_, track)| track.owner == id);
        for sid in theirs.map(|(sid, _)| sid.clone()).collect::<Vec<_>>() {
            self.end_track(&sid);
        }
        let Some(mut peer) = self.peers.remove(&id) else { return };
        for track in self.tracks.values_mut() {
            track.to.remove(&id);
        }
        peer.forget();
        let what = match peer.state {
            State::Active => "participant_left",
            _ => "participant_connection_aborted",
        };
        self.shared.happened(&self.name, &peer.claims.sub, what);
        peer.state = State::Disconnected;
        peer.version += 1;
        let info = ParticipantInfo { disconnect_reason: reason as i32, ..peer.info() };
        for other in self.peers.values_mut() {
            let update = ParticipantUpdate { participants: vec![info.clone()] };
            other.tell(Response::Update(update));
        }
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

    fn info(&self, id: PeerId) -> ParticipantInfo {
        let Some(peer) = self.peers.get(&id) else { return ParticipantInfo::default() };
        let theirs = self.tracks.values().filter(|track| track.owner == id && track.mid.is_some());
        let tracks: Vec<_> = theirs.map(|track| track.info.clone()).collect();
        ParticipantInfo { is_publisher: !tracks.is_empty(), tracks, ..peer.info() }
    }

    fn tell(&mut self, id: PeerId, message: Response) {
        if let Some(peer) = self.peers.get_mut(&id) {
            peer.tell(message);
        }
    }

    /// Everybody, and the one it is about, hears how somebody is now.
    fn tell_others(&mut self, id: PeerId) {
        let Some(peer) = self.peers.get_mut(&id) else { return };
        peer.version += 1;
        let info = self.info(id);
        for peer in self.peers.values_mut() {
            peer.tell(Response::Update(ParticipantUpdate { participants: vec![info.clone()] }));
        }
    }

    /// With which somebody can come back when their connection is lost, long after the first one
    /// was good.
    fn fresh_token(&mut self, id: PeerId) {
        let Some(peer) = self.peers.get_mut(&id) else { return };
        let token = self.shared.key.sign(&peer.claims, FRESH_TOKEN_LASTS);
        peer.tell(Response::RefreshToken(token));
    }
}

pub const VERSION: &str = "1.14.1";

fn server_info() -> ServerInfo {
    // With 18 a client expects its data channels to be there already. Nobody uses them here.
    ServerInfo { version: VERSION.into(), protocol: 17 }
}

/// Of the sizes that a video comes in, the one that is good enough.
fn wanted_quality(want: &Want, info: &TrackInfo) -> i32 {
    let (width, height) = want.size;
    if width == 0 && height == 0 {
        return want.quality;
    }
    let enough = |layer: &&VideoLayer| layer.width >= width || layer.height >= height;
    let mut layers: Vec<_> = info.layers.iter().filter(|layer| layer.width > 0).collect();
    layers.sort_by_key(|layer| layer.width);
    layers.into_iter().find(enough).map_or(2, |layer| layer.quality)
}

fn is_plain(name: &str) -> bool {
    name.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte))
}

fn mime_type(codec: Codec) -> &'static str {
    match codec {
        Codec::Opus => "audio/opus",
        Codec::H264 => "video/h264",
        Codec::H265 => "video/h265",
        Codec::Vp9 => "video/vp9",
        Codec::Av1 => "video/av1",
        _ => "video/vp8",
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
