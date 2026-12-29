//! Which codec to send video with: one that everybody in the call can decode.
//!
//! H.265 is the best that there is hardware for, and is what Macs send each other. LiveKit has no
//! decoder for it on Windows, on Linux only with an NVIDIA card, and not every browser has one. So
//! everybody says what they can decode, and as long as somebody cannot decode H.265 it is VP9, in
//! software: everybody has that, and it keeps small letters much sharper than H.264. AV1 would be
//! sharper still, but nothing of it arrives when it is encrypted. A phone may have nothing to make
//! VP9 with, although it can decode it: then it is VP8, which everybody has as well.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use livekit::options::{VideoCodec, VideoEncoderBackend};
use livekit::rtc_engine::lk_runtime::LkRuntime;
use livekit::webrtc::MediaType;

use crate::publish::VideoKind;

const ALL: [VideoCodec; 5] =
    [VideoCodec::VP8, VideoCodec::VP9, VideoCodec::H264, VideoCodec::H265, VideoCodec::AV1];

/// How long somebody who sends nothing yet has to say what they can decode. Then they are taken to
/// have only what everybody has, as other apps are, which never say it.
const PATIENCE: Duration = Duration::from_secs(5);

/// What each of our videos is to be sent with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Codecs {
    pub camera: VideoCodec,
    pub screen: VideoCodec,
}

impl Default for Codecs {
    fn default() -> Self {
        Self { camera: VideoCodec::VP9, screen: VideoCodec::VP9 }
    }
}

impl Codecs {
    pub fn of(self, kind: VideoKind) -> VideoCodec {
        match kind {
            VideoKind::Camera => self.camera,
            VideoKind::Screen => self.screen,
        }
    }
}

/// A track's name with what we can decode after it. The names are the one thing that reaches
/// everybody, also those who come later, on every server and before any key does.
pub(crate) fn name(track: &str) -> String {
    let factory = LkRuntime::instance();
    let there = factory.pc_factory().get_rtp_receiver_capabilities(MediaType::Video).codecs;
    let has = |codec: &VideoCodec| {
        let name = format!("video/{}", codec.as_str());
        there.iter().any(|there| there.mime_type.eq_ignore_ascii_case(&name))
    };
    let mut name = track.to_owned();
    for codec in ALL.iter().filter(|codec| has(codec)) {
        name.push(' ');
        name.push_str(codec.as_str());
    }
    name
}

/// What somebody said they can decode in the name of a track, if they said it.
pub(crate) fn said(name: &str) -> Option<Vec<VideoCodec>> {
    let mut words = name.split(' ').skip(1).peekable();
    words.peek()?;
    words.map(|word| ALL.into_iter().find(|codec| codec.as_str() == word)).collect()
}

/// Keeps what is sent something that everybody can decode.
pub(crate) struct Choice {
    /// What this machine has hardware to encode.
    hardware: Vec<VideoCodec>,
    /// Whether it can encode VP9 at all. LiveKit would send something else in its place without
    /// saying so.
    vp9: bool,
    /// When the others came.
    came: HashMap<String, Instant>,
    now: Codecs,
}

impl Choice {
    pub fn new() -> Self {
        let there = LkRuntime::instance();
        let encodes = |with| -> Vec<VideoCodec> {
            let there = there.pc_factory().video_encoder_codecs(with);
            ALL.into_iter().filter(|codec| there.contains(&(*codec).into())).collect()
        };
        let any = encodes(VideoEncoderBackend::Auto);
        let mut hardware = encodes(VideoEncoderBackend::Hardware);
        // A simulated iPhone says that it has the hardware and has none. What encodes H.265 in its
        // place can leave out what a decoder needs first, and then nobody ever sees a picture.
        if cfg!(all(target_os = "ios", target_abi = "sim")) {
            hardware.retain(|codec| *codec != VideoCodec::H265);
        }
        Self::with(hardware, any.contains(&VideoCodec::VP9))
    }

    fn with(hardware: Vec<VideoCodec>, vp9: bool) -> Self {
        let mut choice = Self { hardware, vp9, came: HashMap::new(), now: Codecs::default() };
        choice.now = choice.best(&[]);
        choice
    }

    /// `others` are the names of everybody else in the call, and what they said they can decode.
    /// Also gives when to ask again even if nothing happens.
    pub fn look<'a>(
        &mut self,
        others: impl Iterator<Item = (&'a str, Option<&'a [VideoCodec]>)>,
        at: Instant,
    ) -> (Codecs, Option<Instant>) {
        let mut came = HashMap::new();
        let mut can: Vec<&[VideoCodec]> = Vec::new();
        let mut again = None::<Instant>;
        for (who, said) in others {
            let since = *self.came.get(who).unwrap_or(&at);
            came.insert(who.to_owned(), since);
            match said {
                Some(said) => can.push(said),
                None if at >= since + PATIENCE => can.push(&[]),
                None => again = Some(again.map_or(since + PATIENCE, |t| t.min(since + PATIENCE))),
            }
        }
        self.came = came;
        // A better one can wait until everybody has said something: a video stops for a moment
        // when it changes.
        if again.is_none() || !self.fine(&can) {
            self.now = self.best(&can);
        }
        (self.now, again)
    }

    fn fine(&self, others: &[&[VideoCodec]]) -> bool {
        [self.now.camera, self.now.screen].iter().all(|codec| everybody(others, *codec))
    }

    fn best(&self, others: &[&[VideoCodec]]) -> Codecs {
        let can = |codec| self.hardware.contains(&codec) && everybody(others, codec);
        if can(VideoCodec::H265) {
            return Codecs { camera: VideoCodec::H265, screen: VideoCodec::H265 };
        }
        let software = if self.vp9 { VideoCodec::VP9 } else { VideoCodec::VP8 };
        // A camera's picture has no letters to lose, and is worth the processor's rest.
        let camera = if can(VideoCodec::H264) { VideoCodec::H264 } else { software };
        // Without VP9, hardware does not make letters worse than what is left.
        Codecs { camera, screen: if self.vp9 { software } else { camera } }
    }
}

fn everybody(others: &[&[VideoCodec]], codec: VideoCodec) -> bool {
    matches!(codec, VideoCodec::VP8 | VideoCodec::VP9)
        || others.iter().all(|other| other.contains(&codec))
}

#[cfg(test)]
mod tests {
    use super::*;
    use VideoCodec::*;

    const MAC: &[VideoCodec] = &[VP8, VP9, H264, H265, AV1];
    const WINDOWS: &[VideoCodec] = &[VP8, VP9, H264, AV1];

    fn all(codec: VideoCodec) -> Codecs {
        Codecs { camera: codec, screen: codec }
    }

    #[test]
    fn what_is_said_is_understood() {
        let name = name("microphone");
        let mine = said(&name).unwrap();
        assert!(name.starts_with("microphone ") && mine.contains(&VP9), "{name}");
        assert_eq!(mine.contains(&H265), cfg!(target_os = "macos"), "{name}");
        assert_eq!(said("microphone"), None);
        assert_eq!(said("Anna's microphone"), None);
        assert_eq!(said("camera vp9 h264"), Some(vec![VP9, H264]));
    }

    #[test]
    fn macs_send_h265_until_somebody_cannot_decode_it() {
        let start = Instant::now();
        let mut mac = Choice::with(vec![H264, H265], true);
        assert_eq!(mac.look([].into_iter(), start), (all(H265), None));
        assert_eq!(mac.look([("bjorn", Some(MAC))].into_iter(), start).0, all(H265));
        let both = [("bjorn", Some(MAC)), ("carl", Some(WINDOWS))];
        let mixed = Codecs { camera: H264, screen: VP9 };
        assert_eq!(mac.look(both.into_iter(), start), (mixed, None));
        assert_eq!(mac.look([("bjorn", Some(MAC))].into_iter(), start).0, all(H265));
    }

    #[test]
    fn somebody_who_says_nothing_gets_what_everybody_has() {
        let start = Instant::now();
        let mut mac = Choice::with(vec![H264, H265], true);
        let silent = || [("guest", None)].into_iter();
        let (codecs, again) = mac.look(silent(), start);
        assert_eq!((codecs, again), (all(H265), Some(start + PATIENCE)), "not at once");
        let other_app = [("guest", Some(&[][..]))].into_iter();
        let another = Choice::with(vec![H265], true).look(other_app, start);
        assert_eq!(another, (all(VP9), None), "it will never say it");
        assert_eq!(mac.look(silent(), start + PATIENCE), (all(VP9), None));
        // Whoever comes now does not make it better before saying so.
        let more = [("guest", Some(WINDOWS)), ("new", None)].into_iter();
        assert_eq!(mac.look(more, start + PATIENCE).0, all(VP9));
        // Whoever comes back has the time again.
        mac.look([].into_iter(), start + PATIENCE);
        assert_eq!(mac.look(silent(), start + PATIENCE * 2).0, all(H265));
    }

    #[test]
    fn what_cannot_be_encoded_is_never_chosen() {
        let start = Instant::now();
        // Phones without VP9, some of them with hardware for H.264 or for more.
        let mut plain = Choice::with(vec![], false);
        let mut some = Choice::with(vec![H264], false);
        let mut more = Choice::with(vec![H264, H265], false);
        let mac = || [("anna", Some(MAC))].into_iter();
        let windows = || [("bjorn", Some(WINDOWS))].into_iter();
        let other_app = || [("guest", Some(&[][..]))].into_iter();
        for others in [mac(), windows(), other_app()] {
            assert_eq!(plain.look(others, start).0, all(VP8));
        }
        assert_eq!(some.look(windows(), start).0, all(H264));
        assert_eq!(some.look(other_app(), start).0, all(VP8), "everybody has it");
        assert_eq!(more.look(mac(), start).0, all(H265));
        assert_eq!(more.look(windows(), start).0, all(H264));
        assert_eq!(more.look(other_app(), start).0, all(VP8));
    }

    /// Whatever is chosen, LiveKit does not put something else in its place.
    #[test]
    fn this_machine_can_encode_what_it_chooses() {
        let there = LkRuntime::instance();
        let there = there.pc_factory().video_encoder_codecs(VideoEncoderBackend::Auto);
        let mut choice = Choice::new();
        for others in [vec![], vec![("anna", Some(WINDOWS))], vec![("guest", Some(&[][..]))]] {
            let codecs = choice.look(others.into_iter(), Instant::now()).0;
            for codec in [codecs.camera, codecs.screen] {
                assert!(there.contains(&codec.into()), "{codec:?} is not among {there:?}");
            }
        }
    }

    #[test]
    fn without_hardware_it_is_always_vp9() {
        let mut windows = Choice::with(vec![], true);
        for others in [vec![], vec![("anna", Some(MAC))], vec![("anna", None)]] {
            assert_eq!(windows.look(others.into_iter(), Instant::now()).0, all(VP9));
        }
    }
}
