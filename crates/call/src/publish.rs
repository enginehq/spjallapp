//! Sending video, and the settings it is sent with.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};

use anyhow::{Context, Result, bail};
use livekit::options::{
    DegradationPreference, FrameMetadataFeatures, TrackPublishOptions, VideoCodec,
    VideoEncoderBackend, VideoEncoding,
};
use livekit::prelude::*;
use livekit::webrtc::audio_source::RtcAudioSource;
use livekit::webrtc::video_frame::{FrameMetadata, VideoBuffer, VideoFrame, VideoRotation};
use livekit::webrtc::video_source::{RtcVideoSource, VideoResolution, native::NativeVideoSource};
use livekit::webrtc::video_track::RtcVideoTrack;
use tokio::runtime::{Handle, Runtime};

use crate::codecs;
use crate::keyed::sealed;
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
    /// The hardware encoder if there is one for this codec, one size, 60 frames a second and more
    /// bits.
    Tuned(VideoCodec),
    /// VP8, for calls that browsers are in as well: every one of them can decode it, also when it
    /// is encrypted. Of H.264 livekit-client's source says that Chrome drops whole pictures when a
    /// number it looks for lies in what is encrypted, as it does in those of a Mac's encoder.
    Browsers,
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
        let stock = TrackPublishOptions { source, frame_metadata_features, ..Default::default() };
        let video_codec = match self {
            Self::Tuned(codec) => codec,
            Self::Browsers if kind == VideoKind::Screen => {
                return TrackPublishOptions {
                    // A smaller size as well would only be something to read badly.
                    simulcast: false,
                    video_encoding: Some(VideoEncoding {
                        max_bitrate: 6_000_000,
                        max_framerate: 30.0,
                    }),
                    ..stock
                };
            }
            Self::Browsers | Self::Stock => return stock,
        };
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

/// LiveKit starts a task for every source of pictures, and those are made on threads of the system
/// that no runtime knows of. Such a task gets this one then.
fn somewhere() -> Handle {
    static OWN: OnceLock<Runtime> = OnceLock::new();
    Handle::try_current().unwrap_or_else(|_| {
        let own = OWN.get_or_init(|| {
            let mut own = tokio::runtime::Builder::new_multi_thread();
            own.worker_threads(1).thread_name("spjallapp feeds").enable_time();
            own.build().expect("a thread can be started")
        });
        own.handle().clone()
    })
}

impl VideoFeed {
    /// May be called on any thread.
    pub fn new(width: u32, height: u32, kind: VideoKind) -> Self {
        let runtime = somewhere();
        let _in = runtime.enter();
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

/// Something of ours to send, on its way or not. It can be silenced at any time, and stays so
/// whatever happens to it: when it is sent only afterwards, nothing of it is heard or seen.
#[derive(Clone)]
pub struct Track {
    track: LocalTrack,
    options: TrackPublishOptions,
}

impl Track {
    pub fn video(feed: &VideoFeed, kind: VideoKind, profile: Profile) -> Self {
        let name = if kind == VideoKind::Screen { "screen" } else { "camera" };
        let source = RtcVideoSource::Native(feed.source.clone());
        let track = LocalVideoTrack::create_video_track(&codecs::name(name), source);
        Self { track: LocalTrack::Video(track), options: profile.options(kind) }
    }

    pub fn microphone(sound: RtcAudioSource) -> Self {
        let track = LocalAudioTrack::create_audio_track(&codecs::name("microphone"), sound);
        let options = TrackPublishOptions { source: TrackSource::Microphone, ..Default::default() };
        Self { track: LocalTrack::Audio(track), options }
    }

    /// Stops what comes from it, or lets it through again.
    pub fn silence(&self, on: bool) {
        silence(&self.track, on);
    }

    pub fn is_silent(&self) -> bool {
        self.track.is_muted()
    }
}

fn silence(track: &LocalTrack, on: bool) {
    if on { track.mute() } else { track.unmute() }
}

/// A track of ours that is sent. When the connection to the call's server had to be made from
/// scratch, LiveKit sends the same track again, and the server has another name for it.
#[derive(Clone)]
pub struct Sent {
    pub publication: LocalTrackPublication,
    track: LocalTrack,
}

impl Sent {
    /// Stops what comes from it, or lets it through again. That goes for the track, and so also
    /// while it is being sent again, when no publication has it.
    pub fn silence(&self, on: bool) {
        silence(&self.track, on);
    }

    pub fn video(&self) -> Option<RtcVideoTrack> {
        match &self.track {
            LocalTrack::Video(track) => Some(track.rtc_track()),
            LocalTrack::Audio(_) => None,
        }
    }
}

impl Call {
    /// False while the connection to the call's server is being made again. What we send is then
    /// on its way from one connection to the next, and must be left alone.
    pub fn is_settled(&self) -> bool {
        self.room.connection_state() == ConnectionState::Connected
    }

    /// What is sent of `source` now, whatever happened to the connection since. `before` is what
    /// was sent when this was last asked, and holds until the connection is settled.
    pub fn sent(&self, source: TrackSource, before: Option<Sent>) -> Option<Sent> {
        let settled = self.is_settled();
        let now = self.local().track_publications().into_values().find_map(|publication| {
            let track = publication.track().filter(|_| publication.source() == source)?;
            Some(Sent { publication, track })
        });
        if settled { now } else { now.or(before) }
    }

    pub async fn send_video(
        &self,
        feed: &VideoFeed,
        kind: VideoKind,
        profile: Profile,
    ) -> Result<LocalTrackPublication> {
        self.send(&Track::video(feed, kind, profile)).await
    }

    pub async fn send_microphone(&self, audio: &PlatformAudio) -> Result<LocalTrackPublication> {
        self.send(&Track::microphone(audio.rtc_source())).await
    }

    pub async fn send(&self, track: &Track) -> Result<LocalTrackPublication> {
        let Track { track, options } = track;
        let publication = (self.local().publish_track(track.clone(), options.clone()).await)
            .with_context(|| format!("sending the {}", what(options.source)))?;
        self.stamp();
        if !sealed(&self.room, &publication) {
            self.stop_sending(&publication).await;
            bail!("the call's server refused encryption");
        }
        Ok(publication)
    }

    pub async fn stop_sending(&self, publication: &LocalTrackPublication) {
        if let Err(e) = self.local().unpublish_track(&publication.sid()).await {
            log::warn!("stopping a track: {e}");
        }
    }
}

fn what(source: TrackSource) -> &'static str {
    match source {
        TrackSource::Screenshare => "screen",
        TrackSource::Camera => "camera",
        _ => "microphone",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use livekit::webrtc::audio_source::AudioSourceOptions;
    use livekit::webrtc::audio_source::native::NativeAudioSource;
    use livekit::webrtc::video_frame::I420Buffer;

    /// As the screen and the camera of Windows and Linux do it, and a phone's.
    #[test]
    fn a_feed_can_be_made_on_any_thread() {
        let made = std::thread::spawn(|| {
            assert!(Handle::try_current().is_err());
            let feed = VideoFeed::new(64, 64, VideoKind::Camera);
            assert_eq!(feed.push(I420Buffer::new(64, 64), 1), 1);
            assert_eq!(feed.push(I420Buffer::new(64, 64), 2), 2);
        });
        made.join().expect("a feed on a thread of its own");
    }

    fn microphone() -> LocalAudioTrack {
        let source = NativeAudioSource::new(AudioSourceOptions::default(), 48_000, 1, 100);
        LocalAudioTrack::create_audio_track("microphone", RtcAudioSource::Native(source))
    }

    /// LiveKit switches a track on when it has sent it, also anew, and does not know then whether
    /// it was muted in the meantime.
    #[tokio::test]
    async fn what_is_muted_cannot_be_switched_on() {
        let track = microphone();
        track.mute();
        track.enable();
        assert!(track.is_muted() && !track.is_enabled());
        track.unmute();
        assert!(!track.is_muted() && track.is_enabled());
        // It is switched off as well when it is not encrypted. That is nothing to unmute.
        track.disable();
        track.unmute();
        assert!(!track.is_enabled());
    }

    #[tokio::test]
    async fn muting_wins_over_whoever_switches_it_on() {
        let track = microphone();
        std::thread::scope(|threads| {
            for _ in 0..2 {
                threads.spawn(|| (0..2000).for_each(|_| track.enable()));
            }
            threads.spawn(|| {
                for _ in 0..500 {
                    track.unmute();
                    track.mute();
                    assert!(!track.is_enabled(), "muted, and the microphone is on");
                }
            });
        });
        assert!(track.is_muted() && !track.is_enabled());
    }
}
