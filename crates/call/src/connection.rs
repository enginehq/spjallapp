//! One connection for voice and video with the call's server: what we send in it, sealed, and the
//! sections in which something of the others comes.
//!
//! Nothing can be sent or played in it that is not encrypted: whatever sends and whatever receives
//! has what encrypts it before any offer speaks of it, and keeps it.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use libwebrtc::MediaType;
use libwebrtc::media_stream_track::MediaStreamTrack;
use libwebrtc::native::frame_cryptor::{EncryptionAlgorithm, FrameCryptor};
use libwebrtc::native::packet_trailer::{self, PacketTrailerHandler};
use libwebrtc::peer_connection::{
    BitrateSettings, OfferOptions, PeerConnection, PeerConnectionState,
};
use libwebrtc::peer_connection_factory::RtcConfiguration;
use libwebrtc::rtp_parameters::{RtpCodecCapability, RtpEncodingParameters};
use libwebrtc::rtp_receiver::RtpReceiver;
use libwebrtc::rtp_sender::RtpSender;
use libwebrtc::rtp_transceiver::{RtpTransceiver, RtpTransceiverDirection, RtpTransceiverInit};
use libwebrtc::session_description::{SdpType, SessionDescription};
use libwebrtc::video_codec::VideoCodec;
use spjallapp_wire::{Ask, Kind, Offer, Sends, Shown};
use tokio::sync::mpsc::UnboundedSender;
use tokio::time::Instant;

use crate::engine::{Engine, mime};
use crate::keys::Keys;
use crate::publish::{self, Track, VOICE, VideoKind};

/// Receiving sections of each sort that are there from the beginning. With them the first who come
/// need no larger offer than the one before.
const AHEAD: usize = 3;
const AGAIN: Duration = Duration::from_millis(200);

pub(crate) struct Connection {
    /// The first of this call is 1.
    pub number: u64,
    engine: Arc<Engine>,
    pc: PeerConnection,
    keys: Keys,
    /// Our name in the call.
    me: String,
    /// Only a test has a connection that is not.
    sealed: bool,
    sends: Vec<Sending>,
    /// The sections of videos that are not sent any more, which the server was not told yet.
    stopped: Vec<String>,
    sections: Vec<Section>,
    /// Voices and videos that were asked for and not given: they were gone. Until the server tells
    /// something new of who is there, there is no use in asking again.
    gone: HashSet<u64>,
    /// The number of the last offer, and whether its answer has yet to come.
    offers: u32,
    in_flight: bool,
    /// Something is to be offered.
    due: bool,
    /// And with it another way through the network is looked for.
    restart: bool,
    /// As it is with the one whose answer has yet to come.
    restarting: bool,
    /// How long it took to find a way at all. A line that is slow at that is not fast at more.
    pub took: Option<Duration>,
    /// It was told with how many bits a second to begin.
    begun: bool,
    /// When that is said once more: see [`Connection::begin_again`].
    again: Option<(Instant, u64)>,
}

struct Sending {
    track: Track,
    transceiver: RtpTransceiver,
    /// The section, as soon as it was offered.
    mid: Option<String>,
    cryptor: Option<FrameCryptor>,
    index: u8,
    /// The server has it.
    sent: bool,
    /// And does not take it.
    refused: bool,
    said_silent: bool,
    /// How many of its sizes anybody wants.
    wanted: usize,
}

struct Section {
    kind: MediaType,
    transceiver: RtpTransceiver,
    track: MediaStreamTrack,
    /// What a frame said of itself is read by this and found by whoever shows the track.
    trailer: Option<PacketTrailerHandler>,
    cryptor: Option<FrameCryptor>,
    mid: Option<String>,
    has: Has,
}

enum Has {
    Nothing,
    Something {
        who: String,
        shown: Shown,
        /// The first offer that asked for it.
        asked: Option<u32>,
        /// It comes.
        comes: bool,
    },
    /// Until an offer without it was answered, the server may still send in it what was there
    /// before. The number is that offer's, once it was made.
    Before(Option<u32>),
}

/// Something of ours that the call's server has.
#[derive(Clone)]
pub struct Sent {
    pub track: Track,
    pub sender: RtpSender,
    cryptor: Option<FrameCryptor>,
}

impl Sent {
    pub fn kind(&self) -> Kind {
        self.track.kind()
    }

    pub fn is_encrypted(&self) -> bool {
        self.cryptor.as_ref().is_some_and(FrameCryptor::enabled)
    }

    /// The number of the key that it is encrypted with.
    pub fn key_index(&self) -> Option<i32> {
        self.cryptor.as_ref().map(FrameCryptor::key_index)
    }
}

/// Something of somebody else that comes.
pub(crate) struct Coming<'a> {
    pub who: &'a str,
    pub shown: Shown,
    pub track: &'a MediaStreamTrack,
    pub receiver: RtpReceiver,
}

impl Connection {
    pub fn new(
        number: u64,
        engine: Arc<Engine>,
        keys: Keys,
        me: String,
        sealed: bool,
        sends: &[Track],
        states: UnboundedSender<(u64, PeerConnectionState)>,
    ) -> Result<Self> {
        let pc = engine
            .factory
            .create_peer_connection(RtcConfiguration::default())
            .context("starting a connection")?;
        pc.on_connection_state_change(Some(Box::new(move |state| {
            let _ = states.send((number, state));
        })));
        let mut new = Self {
            number,
            engine,
            pc,
            keys,
            me,
            sealed,
            sends: Vec::new(),
            stopped: Vec::new(),
            sections: Vec::new(),
            gone: HashSet::new(),
            offers: 0,
            in_flight: false,
            due: true,
            restart: false,
            restarting: false,
            took: None,
            begun: false,
            again: None,
        };
        for _ in 0..AHEAD {
            new.add_section(MediaType::Audio)?;
            new.add_section(MediaType::Video)?;
        }
        // Before the line is tried out, as that begins with what is said here.
        let videos = sends.iter().filter_map(Track::as_video);
        if let Some(bits) = videos.map(|video| begins_with(video.most(), video.kind, None)).max() {
            new.begin_with(bits);
        }
        Ok(new)
    }

    fn begin_with(&mut self, bits: u64) {
        self.begun = true;
        let settings = BitrateSettings { start_bitrate_bps: Some(bits), ..Default::default() };
        if let Err(error) = self.pc.set_bitrate(settings) {
            log::warn!("what to begin with: {error}");
        }
    }

    /// WebRTC wanted to try the line when it was found, with a tenth of what a screen needs, and
    /// does so only when there is something to send. It takes what it finds then for all that the
    /// line carries, and would need many seconds to get from there to a sharp picture.
    pub fn begin_again(&mut self) {
        if let Some((_, bits)) = self.again.take_if(|(at, _)| *at <= Instant::now()) {
            self.begin_with(bits);
        }
    }

    /// When to call that.
    pub fn begins_again(&self) -> Option<Instant> {
        self.again.map(|(at, _)| at)
    }

    pub fn state(&self) -> PeerConnectionState {
        self.pc.connection_state()
    }

    // What we send.

    /// Sends these and nothing else.
    pub fn send(&mut self, tracks: &[Track]) {
        let pc = &self.pc;
        self.sends.retain(|sending| {
            let stays = tracks.contains(&sending.track);
            if !stays && !sending.refused {
                self.due = true;
                self.stopped
                    .extend(sending.mid.clone().filter(|_| sending.track.as_video().is_some()));
                stop(pc, sending);
            }
            stays
        });
        for track in tracks {
            let there = self.sends.iter().any(|sending| sending.track == *track);
            if there || track.trouble().is_some() {
                continue;
            }
            match self.add(track) {
                Ok(()) => self.due = true,
                Err(error) => {
                    // What there is of it stays in no offer.
                    log::warn!("sending the {:?}: {error:#}", track.kind());
                    track.set_trouble(Some(format!("{error:#}")));
                }
            }
        }
    }

    /// Nothing of it can be negotiated before it is as it should be: that is all in one step.
    fn add(&mut self, track: &Track) -> Result<()> {
        let video = track.as_video();
        let send_encodings = match &video {
            Some(video) => publish::encodings(&video.layers),
            None => {
                vec![RtpEncodingParameters { max_bitrate: Some(VOICE), ..Default::default() }]
            }
        };
        let wanted = send_encodings.len();
        let init = RtpTransceiverInit {
            direction: RtpTransceiverDirection::SendOnly,
            stream_ids: Vec::new(),
            send_encodings,
        };
        let transceiver = self.pc.add_transceiver(track.rtc().clone(), init)?;
        let sender = transceiver.sender();
        let prepared = (|| {
            let mut trailer = None;
            if let Some(video) = &video {
                sender.set_video_encoder_backend(video.profile.encoder());
                transceiver.set_codec_preferences(self.sends_as(video.profile.codec()))?;
                let mut parameters = sender.parameters();
                parameters.set_degradation_preference(video.profile.keeps(video.kind));
                sender.set_parameters(parameters)?;
                let handler = packet_trailer::create_sender_handler(&self.engine.factory, &sender);
                handler.set_enabled(true);
                video.source.set_packet_trailer_handler(handler.clone());
                trailer = Some(handler);
            }
            let index = self.keys.index();
            let cryptor = self.sealed.then(|| {
                let cryptor = self.seal_sent(sender.clone());
                if let Some(trailer) = &trailer {
                    cryptor.set_packet_trailer_handler(trailer);
                }
                cryptor
            });
            anyhow::Ok((cryptor, index))
        })();
        let (cryptor, index) = match prepared {
            Ok(prepared) => prepared,
            Err(error) => {
                if let Err(error) = self.pc.remove_track(sender) {
                    log::warn!("taking a track back: {error}");
                }
                return Err(error);
            }
        };
        if let Some(video) = video.as_ref().filter(|_| !self.begun) {
            let bits = begins_with(video.most(), video.kind, self.took);
            self.begin_with(bits);
            if video.kind == VideoKind::Screen {
                self.again = Some((Instant::now() + AGAIN, bits));
            }
        }
        self.sends.push(Sending {
            track: track.clone(),
            transceiver,
            mid: None,
            cryptor,
            index,
            sent: false,
            refused: false,
            said_silent: false,
            wanted,
        });
        Ok(())
    }

    /// Everything that goes out there is encrypted with our present key.
    fn seal_sent(&self, sender: RtpSender) -> FrameCryptor {
        let cryptor = FrameCryptor::new_for_rtp_sender(
            &self.engine.factory,
            self.me.clone(),
            EncryptionAlgorithm::AesGcm,
            self.keys.provider.clone(),
            sender,
        );
        cryptor.set_key_index(self.keys.index().into());
        cryptor.set_enabled(true);
        cryptor
    }

    /// `codec`, and what repairs it.
    fn sends_as(&self, codec: VideoCodec) -> Vec<RtpCodecCapability> {
        let there = self.engine.factory.get_rtp_sender_capabilities(MediaType::Video).codecs;
        let is = |one: &RtpCodecCapability, mime: &str| one.mime_type.eq_ignore_ascii_case(mime);
        let of = |mime: &str| -> Vec<_> {
            let mut of: Vec<_> = there.iter().filter(|one| is(one, mime)).cloned().collect();
            // The kind of H.264 that everybody has goes first.
            of.sort_by_key(|one| {
                let line = one.sdp_fmtp_line.as_deref().unwrap_or_default();
                !line.contains("profile-level-id=42e01f")
            });
            of
        };
        let mut all = of(&mime(codec));
        if all.is_empty() {
            log::warn!("nothing here makes {}: sending VP8", codec.as_str());
            all = of(&mime(VideoCodec::VP8));
        }
        all.extend(of("video/rtx"));
        all
    }

    /// Has everything we send encrypted with the present key.
    pub fn stamp(&mut self) {
        let index = self.keys.index();
        for sending in &mut self.sends {
            if let Some(cryptor) = sending.cryptor.as_ref().filter(|_| sending.index != index) {
                cryptor.set_key_index(index.into());
                sending.index = index;
            }
        }
    }

    /// What is to be said of what was silenced, or not any more, since it was offered.
    pub fn silenced(&mut self) -> Vec<Ask> {
        // The offer without it may have to wait for the answer to the last one, and until then
        // everybody would be shown a video that nothing comes of.
        let stopped = self.stopped.drain(..);
        let mut all: Vec<_> = stopped.map(|mid| Ask::Mute { mid, muted: true }).collect();
        if self.in_flight {
            return all;
        }
        for sending in self.sends.iter_mut().filter(|sending| sending.sent) {
            let muted = sending.track.is_silent();
            if let Some(mid) = sending.mid.clone().filter(|_| sending.said_silent != muted) {
                sending.said_silent = muted;
                all.push(Ask::Mute { mid, muted });
            }
        }
        all
    }

    /// Makes no more sizes of a video than anybody wants.
    pub fn wanted(&mut self, mid: &str, sizes: usize) {
        let ours = |sending: &&mut Sending| sending.mid.as_deref() == Some(mid);
        if let Some(sending) = self.sends.iter_mut().find(ours) {
            sending.wanted = sizes;
            only_wanted(sending);
        }
    }

    pub fn sent(&self) -> Vec<Sent> {
        let sent = self.sends.iter().filter(|sending| sending.sent);
        sent.map(|sending| Sent {
            track: sending.track.clone(),
            sender: sending.transceiver.sender(),
            cryptor: sending.cryptor.clone(),
        })
        .collect()
    }

    // What comes.

    fn add_section(&mut self, kind: MediaType) -> Result<usize> {
        let init = RtpTransceiverInit {
            direction: RtpTransceiverDirection::RecvOnly,
            stream_ids: Vec::new(),
            send_encodings: Vec::new(),
        };
        let transceiver = self.pc.add_transceiver_for_media(kind, init)?;
        let receiver = transceiver.receiver();
        let track = receiver.track().context("a section without a track")?;
        track.set_enabled(false);
        let mut trailer = None;
        if let MediaStreamTrack::Video(track) = &track {
            // The server has none of what repairs others.
            let there = self.engine.factory.get_rtp_receiver_capabilities(MediaType::Video).codecs;
            let of_use = |one: &RtpCodecCapability| !one.mime_type.contains("flexfec");
            transceiver.set_codec_preferences(there.into_iter().filter(of_use).collect())?;
            let handler = packet_trailer::create_receiver_handler(&self.engine.factory, &receiver);
            handler.set_enabled(true);
            track.set_packet_trailer_handler(handler.clone());
            trailer = Some(handler);
        }
        self.sections.push(Section {
            kind,
            transceiver,
            track,
            trailer,
            cryptor: None,
            mid: None,
            has: Has::Nothing,
        });
        self.seal(self.sections.len() - 1, "");
        Ok(self.sections.len() - 1)
    }

    /// From now on only what `who` sends can be played in it, and of nobody nothing.
    fn seal(&mut self, index: usize, who: &str) {
        if !self.sealed {
            return;
        }
        let section = &mut self.sections[index];
        let cryptor = FrameCryptor::new_for_rtp_receiver(
            &self.engine.factory,
            who.to_owned(),
            EncryptionAlgorithm::AesGcm,
            self.keys.provider.clone(),
            section.transceiver.receiver(),
        );
        if let Some(trailer) = &section.trailer {
            cryptor.set_packet_trailer_handler(trailer);
        }
        if !who.is_empty() {
            let keys = self.keys.clone();
            cryptor.on_state_change(Some(Box::new(move |who, state| keys.heard(&who, state))));
        }
        cryptor.set_enabled(true);
        if let Some(before) = section.cryptor.replace(cryptor) {
            before.on_state_change(None);
        }
    }

    /// The server said who is there: what it did not give may be there again.
    pub fn look_again(&mut self) {
        self.gone.clear();
    }

    /// Asks for these and nothing else.
    pub fn get(&mut self, all: &[(&str, Shown)]) {
        for index in 0..self.sections.len() {
            let Has::Something { who, shown, .. } = &mut self.sections[index].has else { continue };
            let now = all.iter().find(|(whose, now)| *whose == who && now.number == shown.number);
            if let Some((_, now)) = now {
                *shown = *now;
                continue;
            }
            // At once, and not only when the server has read that.
            let section = &mut self.sections[index];
            section.track.set_enabled(false);
            section.has = Has::Before(None);
            self.seal(index, "");
            self.due = true;
        }
        for (who, shown) in all {
            let has = |section: &Section| matches!(&section.has, Has::Something { shown: one, .. } if one.number == shown.number);
            if self.gone.contains(&shown.number) || self.sections.iter().any(has) {
                continue;
            }
            let kind = if shown.kind.is_sound() { MediaType::Audio } else { MediaType::Video };
            let free =
                |section: &Section| section.kind == kind && matches!(section.has, Has::Nothing);
            let index = match self.sections.iter().position(free) {
                Some(index) => index,
                None => match self.add_section(kind) {
                    Ok(index) => index,
                    Err(error) => {
                        log::error!("no room for the {:?} of {who}: {error:#}", shown.kind);
                        self.gone.insert(shown.number);
                        continue;
                    }
                },
            };
            self.seal(index, who);
            self.sections[index].has =
                Has::Something { who: (*who).to_owned(), shown: *shown, asked: None, comes: false };
            self.due = true;
        }
    }

    pub fn coming(&self) -> impl Iterator<Item = Coming<'_>> {
        self.sections.iter().filter_map(|section| match &section.has {
            Has::Something { who, shown, comes: true, .. } => Some(Coming {
                who,
                shown: *shown,
                track: &section.track,
                receiver: section.transceiver.receiver(),
            }),
            _ => None,
        })
    }

    // Offers.

    /// Looks for another way through the network with the next offer.
    pub fn restart(&mut self) {
        (self.restart, self.due) = (true, true);
    }

    /// The web socket is another one: what was offered on the last may not have come, nor its
    /// answer.
    pub fn say_again(&mut self) {
        self.stopped.clear();
        self.in_flight = false;
        self.due = true;
        self.restart |= std::mem::take(&mut self.restarting);
        for section in &mut self.sections {
            if let Has::Before(left_out) = &mut section.has {
                *left_out = None;
            }
        }
    }

    /// What to offer now, if anything. One is answered before the next is made.
    pub async fn offer(&mut self) -> Result<Option<Offer>> {
        if self.in_flight || !self.due {
            return Ok(None);
        }
        let options = OfferOptions {
            ice_restart: self.restart,
            // As the sections say it.
            offer_to_receive_audio: None,
            offer_to_receive_video: None,
        };
        let made = self.pc.create_offer(options).await.context("making an offer")?;
        let offer = SessionDescription::parse(&with_repeats(&made.to_string()), SdpType::Offer)
            .context("reading an offer of ours")?;
        let sdp = offer.to_string();
        self.pc.set_local_description(offer).await.context("beginning with an offer")?;

        self.offers += 1;
        (self.in_flight, self.due) = (true, false);
        self.restarting = std::mem::take(&mut self.restart);
        let mut sends = BTreeMap::new();
        for sending in &mut self.sends {
            sending.mid = sending.transceiver.mid();
            let Some(mid) = sending.mid.clone().filter(|_| !sending.refused) else { continue };
            sending.said_silent = sending.track.is_silent();
            let video = sending.track.as_video();
            let sizes = video.map(|video| video.layers.iter().map(|layer| layer.size).collect());
            let sizes = sizes.unwrap_or_default();
            let kind = sending.track.kind();
            sends.insert(mid, Sends { kind, muted: sending.said_silent, sizes });
        }
        let mut gets = BTreeMap::new();
        for section in &mut self.sections {
            section.mid = section.transceiver.mid();
            match (&mut section.has, &section.mid) {
                (Has::Something { shown, asked, .. }, Some(mid)) => {
                    asked.get_or_insert(self.offers);
                    gets.insert(mid.clone(), shown.number);
                }
                (Has::Before(left_out), _) => *left_out = Some(self.offers),
                _ => {}
            }
        }
        Ok(Some(Offer { number: self.offers, sdp, sends, gets }))
    }

    pub async fn answered(
        &mut self,
        number: u32,
        sdp: &str,
        gets: &[String],
        refused: &[String],
    ) -> Result<()> {
        if !self.in_flight || number != self.offers {
            return Ok(());
        }
        let answer =
            SessionDescription::parse(sdp, SdpType::Answer).context("reading an answer")?;
        self.pc.set_remote_description(answer).await.context("taking an answer")?;
        (self.in_flight, self.restarting) = (false, false);

        let is_in = |mid: &Option<String>, all: &[String]| {
            mid.as_ref().is_some_and(|mid| all.iter().any(|one| one == mid))
        };
        for sending in &mut self.sends {
            // One that came after the offer was made.
            if sending.mid.is_none() || sending.refused {
                continue;
            }
            if is_in(&sending.mid, refused) {
                (sending.sent, sending.refused) = (false, true);
                stop(&self.pc, sending);
                self.due = true;
                let what =
                    format!("the call's server does not take our {:?}", sending.track.kind());
                sending.track.set_trouble(Some(what.to_lowercase()));
                continue;
            }
            sending.sent = true;
            only_wanted(sending);
        }
        for section in &mut self.sections {
            let given = is_in(&section.mid, gets);
            match &mut section.has {
                Has::Something { comes, .. } if given => {
                    *comes = true;
                    section.track.set_enabled(true);
                }
                // One that was chosen after the offer was made.
                Has::Something { asked: None, .. } => {}
                Has::Something { shown, .. } => {
                    self.gone.insert(shown.number);
                    section.track.set_enabled(false);
                    section.has = Has::Before(None);
                    self.due = true;
                }
                Has::Before(Some(left_out)) if *left_out <= number => section.has = Has::Nothing,
                _ => {}
            }
        }
        Ok(())
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.pc.on_connection_state_change(None);
        for section in &self.sections {
            section.track.set_enabled(false);
        }
        self.pc.close();
    }
}

fn stop(pc: &PeerConnection, sending: &Sending) {
    if let Err(error) = pc.remove_track(sending.transceiver.sender()) {
        log::warn!("stopping a track: {error}");
    }
}

fn only_wanted(sending: &Sending) {
    let sender = sending.transceiver.sender();
    let mut parameters = sender.parameters();
    let mut changed = false;
    for (index, encoding) in parameters.encodings.iter_mut().enumerate() {
        let active = index < sending.wanted;
        changed |= std::mem::replace(&mut encoding.active, active) != active;
    }
    if changed && let Err(error) = sender.set_parameters(parameters) {
        log::warn!("which sizes are wanted: {error}");
    }
}

/// How many bits a second are sent at first, of a video that takes `most`. A screen needs them at
/// once to be readable. A camera does not, and less the longer the line took to find a way, as one
/// that is too slow for it only gets worse.
fn begins_with(most: u64, kind: VideoKind, took: Option<Duration>) -> u64 {
    let begin = most * 9 / 10;
    if kind == VideoKind::Screen {
        return begin;
    }
    let (fast, slow) = (1.5, 3.5);
    let slowness = took.map_or(0.0, |took| (took.as_secs_f64() - fast) / (slow - fast));
    begin.min((1e6 - slowness.clamp(0.0, 1.0) * 7e5) as u64)
}

/// The offer, and in it that voices that were lost are sent once more when somebody asks for them.
/// WebRTC does it, and does not offer it by itself.
fn with_repeats(offer: &str) -> String {
    let mut out = String::with_capacity(offer.len() + 256);
    for line in offer.lines() {
        out += line;
        out += "\r\n";
        if let Some(rest) = line.strip_prefix("a=rtpmap:")
            && let Some((number, "opus/48000/2")) = rest.split_once(' ')
        {
            out += &format!("a=rtcp-fb:{number} nack\r\n");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lost_voices_are_sent_once_more() {
        let offer = "v=0\r\nm=audio 9 X 111 63\r\na=rtpmap:111 opus/48000/2\r\n\
            a=rtcp-fb:111 transport-cc\r\na=rtpmap:63 red/48000/2\r\n";
        assert_eq!(
            with_repeats(offer),
            "v=0\r\nm=audio 9 X 111 63\r\na=rtpmap:111 opus/48000/2\r\na=rtcp-fb:111 nack\r\n\
            a=rtcp-fb:111 transport-cc\r\na=rtpmap:63 red/48000/2\r\n"
        );
    }

    #[test]
    fn a_slow_line_begins_with_less() {
        let camera =
            |millis| begins_with(5_000_000, VideoKind::Camera, Some(Duration::from_millis(millis)));
        assert_eq!([camera(100), camera(2500), camera(9000)], [1_000_000, 650_000, 300_000]);
        assert_eq!(begins_with(5_000_000, VideoKind::Camera, None), 1_000_000);
        assert_eq!(begins_with(200_000, VideoKind::Camera, None), 180_000);
        assert_eq!(begins_with(12_000_000, VideoKind::Screen, None), 10_800_000);
    }
}
