//! One person in a call: their connection, what they are sent, and what it is sent in.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result};
use prost::Message;
use str0m::bwe::{Bitrate, BweKind};
use str0m::change::SdpOffer;
use str0m::format::PayloadParams;
use str0m::media::{KeyframeRequestKind, Mid, Pt, Rid};
use str0m::net::{Protocol, Receive};
use str0m::rtp::{Extension, ExtensionMap, ExtensionValues, RtpPacket, RtpWrite, Ssrc};
use str0m::{Event, Input, Output, Rtc};
use tokio::sync::mpsc;

use crate::forward::{Forward, Packet};
use crate::limits::Pace;
use crate::net::{self, Arrived, Net, Path, PeerId};
use crate::proto::{
    MediaSectionsRequirement, ParticipantInfo, Permission, Response, SessionDescription,
    SignalResponse, Source, State,
};
use crate::sdp::{self, Filled, Named, Section};
use crate::token::Claims;

/// Most lines carry this, and it is soon known better.
const FIRST_GUESS: Bitrate = Bitrate::mbps(5);

/// A web connection. Somebody whose connection breaks comes back with another one.
pub struct Signal {
    pub id: u64,
    to: mpsc::Sender<Vec<u8>>,
    /// Bytes.
    waiting: Arc<AtomicUsize>,
}

/// The other end of it.
pub struct Messages {
    from: mpsc::Receiver<Vec<u8>>,
    waiting: Arc<AtomicUsize>,
    last: usize,
}

/// Messages that wait for somebody whose line is slow, and all of them together.
const MESSAGES: usize = 512;
const BYTES: usize = 2 << 20;

impl Signal {
    pub fn new(id: u64) -> (Self, Messages) {
        let (to, from) = mpsc::channel(MESSAGES);
        let waiting = Arc::new(AtomicUsize::new(0));
        (Self { id, to, waiting: waiting.clone() }, Messages { from, waiting, last: 0 })
    }

    /// Whether they are there and not too far behind.
    pub fn say(&self, message: Vec<u8>) -> bool {
        let length = message.len();
        let before = self.waiting.load(Relaxed);
        // One that is large by itself is not their fault.
        if before > 0 && before + length > BYTES {
            return false;
        }
        self.waiting.fetch_add(length, Relaxed);
        self.to.try_send(message).is_ok()
    }
}

impl Messages {
    /// The one before counts until it is sent, which is when somebody wants the next.
    pub async fn next(&mut self) -> Option<Vec<u8>> {
        self.waiting.fetch_sub(std::mem::take(&mut self.last), Relaxed);
        let message = self.from.recv().await?;
        self.last = message.len();
        Some(message)
    }
}

/// New addresses that somebody may turn up from at once, how often from then on, and how many until
/// their client begins anew with finding a way. A computer has a few networks, a phone changes
/// between two. Every one is looked at with each packet, and all of them are kept.
const PLACES: (u32, Duration) = (32, Duration::from_secs(1));
const PLACES_IN_ALL: usize = 128;
/// When a client begins anew, a place that nothing came from for that long is forgotten.
const PLACE_LASTS: Duration = Duration::from_secs(10);

pub struct Peer {
    pub id: PeerId,
    pub sid: String,
    pub claims: Claims,
    pub state: State,
    pub joined: u64,
    /// Goes up with everything that others are told about them.
    pub version: u32,
    pub wants_all: bool,
    pub signal: Option<Signal>,
    /// The last time that anything of theirs came over the network, or when they joined.
    pub heard: Instant,
    /// When their web connection broke.
    pub silent: Option<Instant>,
    /// Which stream has which track in it.
    pub streams: HashMap<Ssrc, String>,
    pub wants: BTreeMap<String, Want>,
    slots: Vec<Slot>,
    /// They were asked for an offer, which has not come yet.
    asked: bool,
    /// The sections of the last offer.
    sending: Vec<Section>,
    /// How much gets through to them, in bits per second.
    pub estimate: Option<u64>,
    /// Everybody was told that they speak.
    pub speaking: bool,
    /// Since when they get less than they want.
    pub less_since: Option<Instant>,
    /// How much later it is here than on their clock when their packets come, in seconds.
    clock: Option<f64>,
    pub rtc: Rtc,
    /// When it has something to do by itself.
    pub wake: Instant,
    /// What their packets say who they are for.
    name: Option<String>,
    /// Where they were seen, and when last.
    paths: HashMap<Path, Instant>,
    places: Pace,
    net: Arc<Net>,
    packets: mpsc::Sender<Arrived>,
}

/// Something of somebody else that they want to see or hear.
pub struct Want {
    pub audio: bool,
    /// Whose it is.
    pub of: String,
    pub stream: String,
    /// In what it is sent, once there is a place for it.
    pub mid: Option<Mid>,
    /// Their client knows of it.
    told: bool,
    /// They do not look at it now.
    pub hidden: bool,
    /// 0 to 2.
    pub quality: i32,
    pub size: (u32, u32),
    pub forward: Forward,
    /// Since when their line has too little room for the size that they get.
    pub short_since: Option<Instant>,
    /// What a kind of video is called by the sender, and what by them.
    codec: Option<(Pt, Option<Pt>)>,
}

impl Want {
    pub fn new(audio: bool, of: &str, stream: &str) -> Self {
        Self {
            audio,
            of: of.into(),
            stream: stream.into(),
            mid: None,
            told: false,
            hidden: false,
            quality: 2,
            size: (0, 0),
            forward: Forward::default(),
            short_since: None,
            codec: None,
        }
    }
}

/// A section of the connection that they receive in.
struct Slot {
    mid: Mid,
    audio: bool,
    used: Used,
    /// Something was in it once, whose numbers must not go on.
    before: bool,
}

#[derive(PartialEq)]
enum Used {
    Free,
    By(String),
    /// Until their client knows that nothing comes any more. Only then something else can.
    Leaving,
}

/// Makes room for something else in a section: with the next answer it gets another stream, with
/// numbers of its own. str0m could also give the old one another number, but then what the client
/// says about it, such as what it lost, is looked for under the old number and never found.
fn forget_sent(rtc: &mut Rtc, mid: Mid) {
    let mut direct = rtc.direct_api();
    if let Some(ssrc) = direct.stream_tx_by_mid(mid, None).map(|stream| stream.ssrc()) {
        direct.remove_stream_tx(ssrc);
    }
}

/// What came of polling.
pub enum Happened {
    Connected,
    Media(Box<RtpPacket>),
    /// They cannot go on without a whole picture of what is in this section.
    WholePicture(Mid),
    Closed,
}

impl Peer {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: PeerId,
        sid: String,
        claims: Claims,
        wants_all: bool,
        signal: Signal,
        net: Arc<Net>,
        packets: mpsc::Sender<Arrived>,
        now: Instant,
    ) -> Self {
        let mut extensions = ExtensionMap::empty();
        extensions.set(1, Extension::AudioLevel);
        extensions.set(3, Extension::TransportSequenceNumber);
        extensions.set(4, Extension::RtpMid);
        extensions.set(8, Extension::ColorSpace);
        extensions.set(10, Extension::RtpStreamId);
        extensions.set(11, Extension::RepairedRtpStreamId);
        extensions.set(13, Extension::VideoOrientation);
        let mut rtc = Rtc::builder()
            .clear_codecs()
            .enable_opus(true, false)
            .enable_vp8(true)
            .enable_h264(true)
            .enable_h265(true)
            .enable_vp9(true)
            .enable_av1(true)
            .set_extension_map(extensions)
            .set_ice_lite(true)
            .set_rtp_mode(true)
            .enable_bwe(Some(FIRST_GUESS))
            .build(now);
        for candidate in net.candidates() {
            rtc.add_local_candidate(candidate);
        }
        Self {
            id,
            sid,
            claims,
            state: State::Joined,
            joined: crate::token::now(),
            version: 1,
            wants_all,
            signal: Some(signal),
            heard: now,
            silent: None,
            streams: HashMap::new(),
            wants: BTreeMap::new(),
            slots: Vec::new(),
            asked: false,
            sending: Vec::new(),
            estimate: None,
            speaking: false,
            less_since: None,
            clock: None,
            rtc,
            wake: now,
            name: None,
            paths: HashMap::new(),
            places: Pace::new(PLACES.0, PLACES.1, now),
            net,
            packets,
        }
    }

    pub fn may_send(&self, source: i32) -> bool {
        let grant = &self.claims.video;
        let name = match Source::try_from(source) {
            Ok(Source::Camera) => "camera",
            Ok(Source::Microphone) => "microphone",
            Ok(Source::ScreenShare) => "screen_share",
            Ok(Source::ScreenShareAudio) => "screen_share_audio",
            _ => "unknown",
        };
        let sources = &grant.can_publish_sources;
        grant.can_publish.unwrap_or(true)
            && (sources.is_empty() || sources.iter().any(|one| one.eq_ignore_ascii_case(name)))
    }

    pub fn may_receive(&self) -> bool {
        self.claims.video.can_subscribe.unwrap_or(true)
    }

    /// What everybody is told of them, but for what they send.
    pub fn info(&self) -> ParticipantInfo {
        let grant = &self.claims.video;
        let sources = [
            (Source::Camera, "camera"),
            (Source::Microphone, "microphone"),
            (Source::ScreenShare, "screen_share"),
            (Source::ScreenShareAudio, "screen_share_audio"),
        ];
        ParticipantInfo {
            sid: self.sid.clone(),
            identity: self.claims.sub.clone(),
            state: self.state as i32,
            metadata: self.claims.metadata.clone(),
            joined_at: self.joined as i64,
            name: self.claims.name.clone(),
            version: self.version,
            permission: Some(Permission {
                can_subscribe: self.may_receive(),
                can_publish: grant.can_publish.unwrap_or(true),
                can_publish_data: false,
                can_publish_sources: sources
                    .iter()
                    .filter(|(_, name)| {
                        grant.can_publish_sources.iter().any(|one| one.eq_ignore_ascii_case(name))
                    })
                    .map(|(source, _)| *source as i32)
                    .collect(),
            }),
            attributes: self.claims.attributes.clone(),
            ..ParticipantInfo::default()
        }
    }

    pub fn tell(&mut self, message: Response) {
        let Some(signal) = &self.signal else { return };
        if !signal.say(SignalResponse { message: Some(message) }.encode_to_vec()) {
            // Far behind, or gone. They can come back and are told everything again.
            self.signal = None;
            self.silent = Some(Instant::now());
        }
    }

    // What they are offered.

    /// Takes what their client offers, and answers. `mine` says which of their tracks is in which
    /// section, for the log only.
    pub fn answer(&mut self, offer: &SessionDescription, sections: &[Section]) -> Result<()> {
        self.asked = false;
        for section in sections.iter().filter(|section| section.receives && !section.sends) {
            let mid = Mid::from(section.mid.as_str());
            if !self.slots.iter().any(|slot| slot.mid == mid) {
                let audio = section.audio;
                self.slots.push(Slot { mid, audio, used: Used::Free, before: false });
            }
        }
        self.slots.retain(|slot| {
            sections.iter().any(|one| Mid::from(one.mid.as_str()) == slot.mid && !one.sends)
        });
        for (sid, want) in &mut self.wants {
            if want.mid.is_some_and(|mid| !self.slots.iter().any(|slot| slot.mid == mid)) {
                want.mid = None;
            }
            if want.mid.is_some() {
                continue;
            }
            let free = self
                .slots
                .iter_mut()
                .find(|slot| slot.audio == want.audio && slot.used == Used::Free);
            let Some(slot) = free else { continue };
            slot.used = Used::By(sid.clone());
            want.mid = Some(slot.mid);
            want.told = false;
            if std::mem::replace(&mut slot.before, true) {
                forget_sent(&mut self.rtc, slot.mid);
            }
        }

        self.forget_stopped(sections);
        let theirs =
            SdpOffer::from_sdp_string(&sdp::readable(&offer.sdp)).context("reading an offer")?;
        let answer = self.rtc.sdp_api().accept_offer(theirs).context("an offer")?;
        let name = self.rtc.direct_api().local_ice_credentials().ufrag;
        if self.name.as_ref() != Some(&name) {
            self.net.name(&name, &self.packets, self.id);
            // Their client begins anew. What still comes by the old name is not accepted any more,
            // but voices and pictures come the old way until there is a new one.
            if let Some(old) = self.name.replace(name) {
                self.net.forget_name(&old);
            }
            self.forget_paths(PLACE_LASTS);
        }

        let filled: Vec<_> = self
            .slots
            .iter()
            .map(|slot| Filled {
                mid: slot.mid.to_string(),
                with: match &slot.used {
                    Used::By(sid) => self.wants.get(sid).map(|want| {
                        let group = if want.stream.is_empty() { sid } else { &want.stream };
                        Named { who: want.of.clone(), group: group.clone(), track: sid.clone() }
                    }),
                    _ => None,
                },
            })
            .collect();
        let mid_to_track_id = filled
            .iter()
            .filter_map(|one| Some((one.mid.clone(), one.with.as_ref()?.track.clone())))
            .collect();
        let sdp = sdp::fill(&answer.to_sdp_string(), &filled);
        self.tell(Response::Answer(SessionDescription {
            kind: "answer".into(),
            sdp,
            id: offer.id,
            mid_to_track_id,
        }));
        for want in self.wants.values_mut() {
            want.told = want.mid.is_some();
        }
        for slot in &mut self.slots {
            if slot.used == Used::Leaving {
                slot.used = Used::Free;
            }
        }
        Ok(())
    }

    /// Forgets the streams that a section no longer has. str0m keeps them, and may go on to report
    /// on what arrives as if it was for one of them, which the client then does not read.
    fn forget_stopped(&mut self, sections: &[Section]) {
        for old in std::mem::replace(&mut self.sending, sections.to_vec()) {
            let same = |new: &Section| new.mid == old.mid && new.sends && new.ssrcs == old.ssrcs;
            if !old.sends || sections.iter().any(same) {
                continue;
            }
            let mid = Mid::from(old.mid.as_str());
            let mut direct = self.rtc.direct_api();
            let rids = old.rids.iter().map(|rid| Some(Rid::from(rid.as_str())));
            for rid in rids.chain([None]) {
                while let Some(ssrc) = direct.stream_rx_by_mid(mid, rid).map(|one| one.ssrc()) {
                    direct.remove_stream_rx(ssrc);
                }
            }
        }
    }

    /// Asks their client for an offer, when something has to change. This side cannot make one.
    pub fn ask(&mut self) {
        let leaving = self.slots.iter().any(|slot| slot.used == Used::Leaving);
        if self.asked || !(leaving || self.wants.values().any(|want| !want.told)) {
            return;
        }
        let missing = |audio: bool| {
            let waiting =
                self.wants.values().filter(|want| want.audio == audio && want.mid.is_none());
            let free = self
                .slots
                .iter()
                .filter(|slot| slot.audio == audio && !matches!(slot.used, Used::By(_)));
            waiting.count().saturating_sub(free.count()) as u32
        };
        let message =
            MediaSectionsRequirement { num_audios: missing(true), num_videos: missing(false) };
        self.tell(Response::MediaSections(message));
        self.asked = self.signal.is_some();
    }

    /// Their client is new to this server's messages again, and may have missed some.
    pub fn came_back(&mut self, signal: Signal) {
        self.signal = Some(signal);
        self.silent = None;
        self.asked = false;
        for want in self.wants.values_mut() {
            want.told = false;
        }
    }

    pub fn unwant(&mut self, sid: &str) -> Option<Want> {
        let want = self.wants.remove(sid)?;
        for slot in &mut self.slots {
            if slot.used == Used::By(sid.into()) {
                slot.used = Used::Leaving;
            }
        }
        Some(want)
    }

    pub fn wanted_in(&self, mid: Mid) -> Option<&str> {
        self.wants.iter().find(|(_, want)| want.mid == Some(mid)).map(|(sid, _)| sid.as_str())
    }

    // The network.

    /// Whether there may be something to do now.
    pub fn arrived(&mut self, packet: &Arrived) -> bool {
        let proto = if packet.path.tcp { Protocol::Tcp } else { Protocol::Udp };
        let ours = self.net.ours(packet.path);
        let Ok(received) = Receive::new(proto, packet.path.address, ours, &packet.data) else {
            return false;
        };
        let input = Input::Receive(packet.at, received);
        if !self.rtc.accepts(&input) {
            return false;
        }
        // Its signature was right, or it would not have been accepted.
        if !self.paths.contains_key(&packet.path)
            && (self.paths.len() >= PLACES_IN_ALL || !self.places.takes(packet.at))
        {
            return false;
        }
        self.paths.insert(packet.path, packet.at);
        // Every time, as somebody else may have said that they are there.
        if net::is_stun(&packet.data) {
            self.net.path(packet.path, &self.packets, self.id);
        }
        self.heard = packet.at;
        if self.rtc.handle_input(input).is_err() {
            self.rtc.disconnect();
        }
        true
    }

    /// Sends what there is to send, until it has to wait for something.
    pub fn poll(&mut self, now: Instant, happened: &mut Vec<Happened>) {
        loop {
            if !self.rtc.is_alive() {
                happened.push(Happened::Closed);
                self.wake = now + Duration::from_secs(3600);
                return;
            }
            match self.rtc.poll_output() {
                Ok(Output::Timeout(at)) if at <= now => {
                    if self.rtc.handle_input(Input::Timeout(now)).is_err() {
                        self.rtc.disconnect();
                    }
                }
                Ok(Output::Timeout(at)) => {
                    self.wake = at;
                    return;
                }
                Ok(Output::Transmit(packet)) => {
                    let tcp = packet.proto != Protocol::Udp;
                    self.net.send(Path { tcp, address: packet.destination }, &packet.contents);
                }
                Ok(Output::Event(event)) => match event {
                    Event::Connected => happened.push(Happened::Connected),
                    Event::RtpPacket(packet) => happened.push(Happened::Media(Box::new(packet))),
                    Event::KeyframeRequest(ask) => happened.push(Happened::WholePicture(ask.mid)),
                    Event::EgressBitrateEstimate(BweKind::Twcc { estimate, .. }) => {
                        // A guess says nothing yet about what they can get.
                        if self.estimate.is_some() || estimate != FIRST_GUESS {
                            self.estimate = Some(estimate.as_u64());
                        }
                    }
                    _ => {}
                },
                Err(error) => {
                    log::warn!("a connection ended: {error}");
                    self.rtc.disconnect();
                }
            }
        }
    }

    /// Passes on a packet of somebody else.
    pub fn pass(&mut self, sid: &str, packet: &RtpPacket, codec: &PayloadParams, at: Instant) {
        let Some(want) = self.wants.get_mut(sid) else { return };
        let Some(mid) = want.mid.filter(|_| want.told && !want.hidden) else { return };
        let spec = codec.spec();
        let theirs = match want.codec {
            Some((from, to)) if from == codec.pt() => to,
            _ => {
                let to = self.rtc.codec_config().match_params(*codec).map(|found| found.pt());
                want.codec = Some((codec.pt(), to));
                to
            }
        };
        let Some(theirs) = theirs else { return };
        let incoming = Packet {
            from: packet.header.ssrc,
            number: *packet.seq_no,
            time: packet.header.timestamp,
            at,
            vp8: spec.codec == str0m::format::Codec::Vp8,
            payload: &packet.payload,
        };
        let Some(out) = want.forward.pass(&incoming, spec.clock_rate.get()) else { return };
        let mut direct = self.rtc.direct_api();
        let Some(stream) = direct.stream_tx_by_mid(mid, None) else { return };
        // What is waiting here is late there. It was sent evenly already, by who sent it first.
        stream.set_unpaced(true);
        let values = &packet.header.ext_vals;
        let mut write =
            RtpWrite::new(theirs, out.number.into(), out.time, at, packet.payload.clone())
                .marker(packet.header.marker)
                .nackable(!want.audio)
                .ext_vals(ExtensionValues {
                    audio_level: values.audio_level,
                    voice_activity: values.voice_activity,
                    video_orientation: values.video_orientation,
                    color_space: values.color_space,
                    ..ExtensionValues::default()
                });
        if let Some(patch) = out.patch {
            write = write.vp8_patch(patch);
        }
        stream.write_rtp(write);
    }

    /// When a packet of theirs was recorded, on the clock of this server. What one person sends in
    /// two streams is played in step by this.
    pub fn recorded(&mut self, packet: &RtpPacket) -> Instant {
        let arrived = packet.timestamp;
        let Some(said) = &packet.last_sender_info else { return arrived };
        let since = packet.time.as_seconds() - said.rtp_time.as_seconds();
        let before = match SystemTime::now().duration_since(said.ntp_time) {
            Ok(before) => before.as_secs_f64(),
            Err(ahead) => -ahead.duration().as_secs_f64(),
        };
        if since.abs() > 60.0 {
            return arrived;
        }
        // The packet that was fastest shows best how much the clocks differ.
        let late = before - arrived.elapsed().as_secs_f64() - since;
        let known = self.clock.map_or(late, |known| late.min(known + 0.000_01));
        self.clock = Some(known);
        let ago = Duration::from_secs_f64((late - known).clamp(0.0, 2.0));
        arrived.checked_sub(ago).unwrap_or(arrived)
    }

    pub fn ask_whole_picture(&mut self, of: Ssrc) {
        if let Some(stream) = self.rtc.direct_api().stream_rx(&of) {
            log::debug!("a whole picture is asked for");
            stream.request_keyframe(KeyframeRequestKind::Pli);
        }
    }

    /// Everything that finds them, so that nothing does.
    pub fn forget(&mut self) {
        if let Some(name) = self.name.take() {
            self.net.forget_name(&name);
        }
        self.forget_paths(Duration::ZERO);
    }

    /// Those that nothing came from for so long.
    fn forget_paths(&mut self, quiet: Duration) {
        let now = Instant::now();
        self.paths.retain(|path, last| {
            let stays = now.saturating_duration_since(*last) < quiet;
            if !stays {
                self.net.forget_path(*path, self.id);
            }
            stays
        });
    }
}

impl Drop for Peer {
    fn drop(&mut self) {
        self.forget();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use str0m::media::{Direction, MediaKind};

    #[tokio::test]
    async fn whoever_does_not_listen_is_let_go() {
        let (signal, mut messages) = Signal::new(1);
        let say = |length| signal.say(vec![0; length]);
        assert!(say(BYTES + 1), "one that is large by itself");
        assert!(!say(1));
        assert_eq!(messages.next().await.map(|message| message.len()), Some(BYTES + 1));
        assert!(!say(1), "it counts until it is sent");
        // They want the next one, which is not there yet.
        assert!(tokio::time::timeout(Duration::ZERO, messages.next()).await.is_err());
        assert!(say(BYTES / 2) && say(BYTES / 2) && !say(1));
    }

    #[test]
    fn something_else_in_a_section_is_a_stream_that_is_found() {
        let now = Instant::now();
        let make = || Rtc::builder().set_rtp_mode(true).build(now);
        let (mut client, mut server) = (make(), make());
        let mut round = |server: &mut Rtc, add: bool| {
            let mut change = client.sdp_api();
            // Something has to change, or there is no offer.
            let kind = if add { MediaKind::Video } else { MediaKind::Audio };
            let mid = change.add_media(kind, Direction::RecvOnly, None, None, None);
            let (offer, pending) = change.apply().unwrap();
            let answer = server.sdp_api().accept_offer(offer).unwrap();
            client.sdp_api().accept_answer(pending, answer).unwrap();
            mid
        };
        let mid = round(&mut server, true);
        let ssrcs = |server: &mut Rtc| {
            let mut direct = server.direct_api();
            let stream = direct.stream_tx_by_mid(mid, None).expect("there is a stream");
            (stream.ssrc(), stream.rtx().expect("lost packets can be sent again"))
        };
        let old = ssrcs(&mut server);
        forget_sent(&mut server, mid);
        round(&mut server, false);
        let new = ssrcs(&mut server);
        assert!(old.0 != new.0 && old.1 != new.1);
        assert!(server.direct_api().stream_tx(&old.0).is_none());
        assert_eq!(server.direct_api().stream_tx(&new.0).map(|one| one.ssrc()), Some(new.0));
    }
}
