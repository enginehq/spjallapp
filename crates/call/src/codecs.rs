//! Which codec to send video with: one that everybody in the call can decode.
//!
//! H.265 is the best that there is hardware for, and is what Macs send each other. There is no
//! decoder for it on Windows, on Linux only with an NVIDIA card, and not every browser has one. So
//! everybody says what they can decode, and as long as somebody cannot decode H.265 it is VP9, in
//! software: everybody has that, and it keeps small letters much sharper than H.264. AV1 would be
//! sharper still, but nothing of it arrives when it is encrypted. A phone may have nothing to make
//! VP9 with, although it can decode it: then it is VP8, which everybody has as well.

use libwebrtc::rtp_sender::VideoEncoderBackend;
use libwebrtc::video_codec::VideoCodec;

use crate::engine::Engine;
use crate::publish::VideoKind;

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

/// What they said they can decode. Of what is not known here nothing is said.
pub(crate) fn understood(can: &[String]) -> Vec<VideoCodec> {
    can.iter().filter_map(|codec| codec.parse().ok()).collect()
}

/// Keeps what is sent something that everybody can decode.
pub(crate) struct Choice {
    /// What this machine has hardware to encode.
    hardware: Vec<VideoCodec>,
    /// Whether it can encode VP9 at all.
    vp9: bool,
}

impl Choice {
    pub fn new(engine: &Engine) -> Self {
        let mut hardware = engine.encodes(VideoEncoderBackend::Hardware);
        // A simulated iPhone says that it has the hardware and has none. What encodes H.265 in its
        // place can leave out what a decoder needs first, and then nobody ever sees a picture.
        if cfg!(all(target_os = "ios", target_abi = "sim")) {
            hardware.retain(|codec| *codec != VideoCodec::H265);
        }
        let vp9 = engine.encodes(VideoEncoderBackend::Auto).contains(&VideoCodec::VP9);
        Self { hardware, vp9 }
    }

    /// `others` is what everybody else in the call can decode.
    pub fn best(&self, others: &[Vec<VideoCodec>]) -> Codecs {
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

fn everybody(others: &[Vec<VideoCodec>], codec: VideoCodec) -> bool {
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

    fn with(hardware: Vec<VideoCodec>, vp9: bool) -> Choice {
        Choice { hardware, vp9 }
    }

    #[test]
    fn what_is_said_is_understood() {
        let said = ["vp8", "H265", "something new"].map(String::from);
        assert_eq!(understood(&said), [VP8, H265]);
        let mine = Engine::get().decodes();
        assert!(mine.contains(&VP8) && mine.contains(&VP9), "{mine:?}");
        assert_eq!(mine.contains(&H265), cfg!(target_os = "macos"), "{mine:?}");
    }

    #[test]
    fn macs_send_h265_until_somebody_cannot_decode_it() {
        let mac = with(vec![H264, H265], true);
        assert_eq!(mac.best(&[]), all(H265));
        assert_eq!(mac.best(&[MAC.into()]), all(H265));
        let mixed = Codecs { camera: H264, screen: VP9 };
        assert_eq!(mac.best(&[MAC.into(), WINDOWS.into()]), mixed);
        assert_eq!(mac.best(&[MAC.into(), vec![]]), all(VP9), "everybody has that");
    }

    #[test]
    fn what_cannot_be_encoded_is_never_chosen() {
        // Phones without VP9, some of them with hardware for H.264 or for more.
        let plain = with(vec![], false);
        let some = with(vec![H264], false);
        let more = with(vec![H264, H265], false);
        let [mac, windows, other]: [Vec<VideoCodec>; 3] = [MAC.into(), WINDOWS.into(), vec![]];
        for others in [&mac, &windows, &other] {
            assert_eq!(plain.best(&[others.clone()]), all(VP8));
        }
        assert_eq!(some.best(&[windows.clone()]), all(H264));
        assert_eq!(some.best(&[other.clone()]), all(VP8), "everybody has it");
        assert_eq!(more.best(&[mac]), all(H265));
        assert_eq!(more.best(&[windows]), all(H264));
        assert_eq!(more.best(&[other]), all(VP8));
    }

    /// Whatever is chosen, nothing else is sent in its place.
    #[test]
    fn this_machine_can_encode_what_it_chooses() {
        let engine = Engine::get();
        let there = engine.encodes(VideoEncoderBackend::Auto);
        let choice = Choice::new(&engine);
        for others in [vec![], vec![WINDOWS.to_vec()], vec![vec![]]] {
            let codecs = choice.best(&others);
            for codec in [codecs.camera, codecs.screen] {
                assert!(there.contains(&codec), "{codec:?} is not among {there:?}");
            }
        }
    }

    #[test]
    fn without_hardware_it_is_always_vp9() {
        let windows = with(vec![], true);
        for others in [vec![], vec![MAC.to_vec()], vec![vec![]]] {
            assert_eq!(windows.best(&others), all(VP9));
        }
    }
}
