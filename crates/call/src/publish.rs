//! Sending video, and the settings it is sent with.

use std::sync::atomic::{AtomicU32, Ordering};

use anyhow::{Context, Result};
use livekit::options::{
    DegradationPreference, FrameMetadataFeatures, TrackPublishOptions, VideoCodec,
    VideoEncoderBackend, VideoEncoding,
};
use livekit::prelude::*;
use livekit::webrtc::video_frame::{FrameMetadata, VideoBuffer, VideoFrame, VideoRotation};
use livekit::webrtc::video_source::{RtcVideoSource, VideoResolution, native::NativeVideoSource};

use crate::room::Call;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum VideoKind {
    Camera,
    Screen,
}

impl VideoKind {
    pub(crate) fn of(source: TrackSource) -> Self {
        if source == TrackSource::Screenshare { Self::Screen } else { Self::Camera }
    }
}

/// How video is encoded.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Profile {
    /// What LiveKit does when it is told nothing: VP8 in software, two sizes, 30 frames a second.
    Stock,
    /// The hardware encoder, one size, 60 frames a second and more bits.
    Tuned(VideoCodec),
}

impl Profile {
    fn options(self, kind: VideoKind) -> TrackPublishOptions {
        let source = match kind {
            VideoKind::Camera => TrackSource::Camera,
            VideoKind::Screen => TrackSource::Screenshare,
        };
        // What a frame says of itself: when it was captured, and its number.
        let mut frame_metadata_features = FrameMetadataFeatures::default();
        frame_metadata_features.user_timestamp = true;
        frame_metadata_features.frame_id = true;
        let stock =
            TrackPublishOptions { source, frame_metadata_features, ..Default::default() };
        let Self::Tuned(video_codec) = self else { return stock };
        TrackPublishOptions {
            video_codec,
            video_encoder: VideoEncoderBackend::Hardware,
            simulcast: false,
            video_encoding: Some(match kind {
                VideoKind::Screen => VideoEncoding { max_bitrate: 12_000_000, max_framerate: 60.0 },
                VideoKind::Camera => VideoEncoding { max_bitrate: 5_000_000, max_framerate: 30.0 },
            }),
            degradation_preference: Some(match kind {
                // Text that is late can be read; text that is blurred cannot.
                VideoKind::Screen => DegradationPreference::MaintainResolution,
                VideoKind::Camera => DegradationPreference::MaintainFramerate,
            }),
            ..stock
        }
    }
}

/// Where captured frames go to be sent.
pub struct VideoFeed {
    source: NativeVideoSource,
    next_id: AtomicU32,
}

impl VideoFeed {
    pub fn new(width: u32, height: u32, kind: VideoKind) -> Self {
        let resolution = VideoResolution { width, height };
        Self {
            source: NativeVideoSource::new(resolution, kind == VideoKind::Screen),
            next_id: AtomicU32::new(1),
        }
    }

    /// Sends one frame, stamped with when it was captured. Its number is returned.
    pub fn push<T: AsRef<dyn VideoBuffer>>(&self, buffer: T, captured_us: u64) -> u32 {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        self.push_as(buffer, captured_us, id);
        id
    }

    pub fn push_as<T: AsRef<dyn VideoBuffer>>(&self, buffer: T, captured_us: u64, id: u32) {
        self.source.capture_frame(&VideoFrame {
            rotation: VideoRotation::VideoRotation0,
            timestamp_us: captured_us as i64,
            frame_metadata: Some(FrameMetadata {
                user_timestamp: Some(captured_us),
                frame_id: Some(id),
                user_data: None,
            }),
            buffer,
        });
    }
}

impl Call {
    pub async fn send_video(
        &self,
        feed: &VideoFeed,
        kind: VideoKind,
        profile: Profile,
    ) -> Result<LocalTrackPublication> {
        let name = if kind == VideoKind::Screen { "screen" } else { "camera" };
        let track =
            LocalVideoTrack::create_video_track(name, RtcVideoSource::Native(feed.source.clone()));
        self.local()
            .publish_track(LocalTrack::Video(track), profile.options(kind))
            .await
            .with_context(|| format!("sending the {name}"))
    }

    pub async fn send_microphone(&self, audio: &PlatformAudio) -> Result<LocalTrackPublication> {
        let track = LocalAudioTrack::create_audio_track("microphone", audio.rtc_source());
        let options = TrackPublishOptions { source: TrackSource::Microphone, ..Default::default() };
        self.local()
            .publish_track(LocalTrack::Audio(track), options)
            .await
            .context("sending the microphone")
    }

    pub async fn stop_sending(&self, publication: &LocalTrackPublication) {
        if let Err(e) = self.local().unpublish_track(&publication.sid()).await {
            log::warn!("stopping a track: {e}");
        }
    }
}
