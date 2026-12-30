//! Google's WebRTC, which there is one of in the app for as long as somebody uses it.

use std::sync::{Arc, Mutex, Weak};

use libwebrtc::MediaType;
use libwebrtc::peer_connection_factory::PeerConnectionFactory;
use libwebrtc::rtp_sender::VideoEncoderBackend;
use libwebrtc::video_codec::VideoCodec;

const ALL: [VideoCodec; 5] =
    [VideoCodec::VP8, VideoCodec::VP9, VideoCodec::H264, VideoCodec::H265, VideoCodec::AV1];

pub(crate) struct Engine {
    pub factory: PeerConnectionFactory,
}

impl Engine {
    pub fn get() -> Arc<Self> {
        static ENGINE: Mutex<Weak<Engine>> = Mutex::new(Weak::new());
        let mut engine = ENGINE.lock().unwrap();
        if let Some(there) = engine.upgrade() {
            return there;
        }
        // Pictures are shown as they come and not held back to be even. What else is asked for is
        // that the first packets for finding a way are also those for agreeing on keys.
        let made = Arc::new(Self { factory: PeerConnectionFactory::with_options(true, true) });
        *engine = Arc::downgrade(&made);
        made
    }

    /// The kinds of video that this machine can show.
    pub fn decodes(&self) -> Vec<VideoCodec> {
        let there = self.factory.get_rtp_receiver_capabilities(MediaType::Video).codecs;
        let is = |codec: &VideoCodec, there: &str| there.eq_ignore_ascii_case(&mime(*codec));
        let has = |codec: &VideoCodec| there.iter().any(|there| is(codec, &there.mime_type));
        ALL.into_iter().filter(has).collect()
    }

    /// And those that it can make.
    pub fn encodes(&self, with: VideoEncoderBackend) -> Vec<VideoCodec> {
        let there = self.factory.video_encoder_codecs(with);
        ALL.into_iter().filter(|codec| there.contains(codec)).collect()
    }
}

pub(crate) fn mime(codec: VideoCodec) -> String {
    format!("video/{}", codec.as_str())
}
