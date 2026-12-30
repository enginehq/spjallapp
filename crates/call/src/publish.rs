//! What is sent, and the settings it is sent with.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use libwebrtc::audio_source::RtcAudioSource;
use libwebrtc::media_stream_track::MediaStreamTrack;
use libwebrtc::peer_connection_factory::native::PeerConnectionFactoryExt;
use libwebrtc::rtp_parameters::{DegradationPreference, RtpEncodingParameters};
use libwebrtc::rtp_sender::VideoEncoderBackend;
use libwebrtc::video_codec::VideoCodec;
use libwebrtc::video_frame::{FrameMetadata, VideoBuffer, VideoFrame, VideoRotation};
use libwebrtc::video_source::VideoResolution;
use libwebrtc::video_source::native::NativeVideoSource;
use libwebrtc::video_track::RtcVideoTrack;
use spjallapp_wire::{Kind, SIZES, Size};
use tokio::runtime::{Handle, Runtime};
use tokio::sync::Notify;

use crate::engine::Engine;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum VideoKind {
    Camera,
    Screen,
}

impl From<VideoKind> for Kind {
    fn from(kind: VideoKind) -> Self {
        match kind {
            VideoKind::Camera => Self::Camera,
            VideoKind::Screen => Self::Screen,
        }
    }
}

/// How video is encoded.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Profile {
    /// The hardware encoder if there is one for this codec, one size, 60 frames a second and more
    /// bits.
    Tuned(VideoCodec),
    /// VP8, for calls that browsers are in as well: every one of them can decode it, also when it
    /// is encrypted. Of H.264 Chrome drops whole pictures when a number it looks for lies in what
    /// is encrypted, as it does in those of a Mac's encoder.
    Browsers,
}

impl Profile {
    pub(crate) fn codec(self) -> VideoCodec {
        match self {
            Self::Tuned(codec) => codec,
            Self::Browsers => VideoCodec::VP8,
        }
    }

    pub(crate) fn encoder(self) -> VideoEncoderBackend {
        match self {
            Self::Tuned(_) => VideoEncoderBackend::Hardware,
            Self::Browsers => VideoEncoderBackend::Auto,
        }
    }

    /// What to give up first when the line or the computer is too slow.
    pub(crate) fn keeps(self, kind: VideoKind) -> DegradationPreference {
        match (self, kind) {
            // Text that is late can be read; text that is blurred cannot.
            (_, VideoKind::Screen) => DegradationPreference::MaintainResolution,
            (Self::Tuned(_), VideoKind::Camera) => DegradationPreference::MaintainFramerate,
            (Self::Browsers, VideoKind::Camera) => DegradationPreference::Balanced,
        }
    }

    /// The sizes that a video of `size` is sent in, from the smallest.
    pub(crate) fn layers(self, kind: VideoKind, size: Size) -> Vec<Layer> {
        let one = |bits, frames| vec![Layer { size, smaller: 1.0, bits, frames }];
        match (self, kind) {
            (Self::Tuned(_), VideoKind::Screen) => one(12_000_000, 60),
            (Self::Tuned(_), VideoKind::Camera) => one(5_000_000, 30),
            // A smaller size as well would only be something to read badly.
            (Self::Browsers, VideoKind::Screen) => one(6_000_000, 30),
            (Self::Browsers, VideoKind::Camera) => {
                let short = size[0].min(size[1]);
                let smaller = |short_side: u32, bits, frames| {
                    let smaller = (f64::from(short) / f64::from(short_side)).max(1.0);
                    let side = |side| (f64::from(side) / smaller).round() as u32;
                    Layer { size: size.map(side), smaller, bits, frames }
                };
                let (bits, frames) = match short {
                    0..=216 => (180_000, 15),
                    217..=360 => (450_000, 20),
                    361..=540 => (800_000, 25),
                    541..=720 => (1_700_000, 30),
                    _ => (3_000_000, 30),
                };
                let top = Layer { size, smaller: 1.0, bits, frames };
                match size[0].max(size[1]) {
                    0..480 => vec![top],
                    480..960 => vec![smaller(180, 160_000, 15), top],
                    _ => vec![smaller(180, 160_000, 15), smaller(360, 450_000, 20), top],
                }
            }
        }
    }
}

/// One of the sizes that a video is sent in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Layer {
    pub size: Size,
    /// How many times smaller than the video it is.
    pub smaller: f64,
    /// A second, at most.
    pub bits: u64,
    pub frames: u32,
}

/// `layers` as WebRTC is told of them. A stream only has a name when there are more.
pub(crate) fn encodings(layers: &[Layer]) -> Vec<RtpEncodingParameters> {
    let encoding = |(index, layer): (usize, &Layer)| RtpEncodingParameters {
        rid: if layers.len() > 1 { SIZES[index].into() } else { String::new() },
        max_bitrate: Some(layer.bits),
        max_framerate: Some(layer.frames.into()),
        scale_resolution_down_by: Some(layer.smaller),
        ..Default::default()
    };
    layers.iter().enumerate().map(encoding).collect()
}

/// What a voice is sent with, in bits a second.
pub(crate) const VOICE: u64 = 48_000;

/// Where captured frames go to be sent.
pub struct VideoFeed {
    source: NativeVideoSource,
    size: Size,
    next_id: AtomicU32,
}

/// The library starts a task for every source of pictures, and those are made on threads of the
/// system that no runtime knows of. Such a task gets this one then.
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
            size: [width, height],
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
/// whatever happens to it: when it is sent only afterwards, nothing of it is heard or seen. Copies
/// are the same one.
#[derive(Clone)]
pub struct Track(Arc<Inner>);

struct Inner {
    id: u64,
    media: Media,
    rtc: MediaStreamTrack,
    state: Mutex<State>,
    /// It is one of its tracks.
    _engine: Arc<Engine>,
}

enum Media {
    Sound,
    Video { kind: VideoKind, profile: Profile, source: NativeVideoSource, size: Size },
}

/// A video of ours, as it is to be sent.
pub(crate) struct Video<'a> {
    pub kind: VideoKind,
    pub profile: Profile,
    pub source: &'a NativeVideoSource,
    pub layers: Vec<Layer>,
}

impl Video<'_> {
    /// All sizes together, in bits a second.
    pub fn most(&self) -> u64 {
        self.layers.iter().map(|layer| layer.bits).sum()
    }
}

#[derive(Default)]
struct State {
    silent: bool,
    trouble: Option<String>,
    /// The call that sends it, which says to the others whether it is silent.
    call: Option<Arc<Notify>>,
}

impl PartialEq for Track {
    fn eq(&self, other: &Self) -> bool {
        self.id() == other.id()
    }
}

impl std::fmt::Debug for Track {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?} {}", self.kind(), self.id())
    }
}

impl Track {
    pub fn video(feed: &VideoFeed, kind: VideoKind, profile: Profile) -> Self {
        let source = feed.source.clone();
        let media = Media::Video { kind, profile, source: source.clone(), size: feed.size };
        Self::new(media, |engine, name| {
            MediaStreamTrack::Video(engine.factory.create_video_track(name, source))
        })
    }

    pub fn microphone(sound: RtcAudioSource) -> Self {
        Self::new(Media::Sound, |engine, name| {
            MediaStreamTrack::Audio(match sound {
                RtcAudioSource::Native(source) => engine.factory.create_audio_track(name, source),
                // The one of the system.
                _ => engine.factory.create_device_audio_track(name),
            })
        })
    }

    fn new(media: Media, make: impl FnOnce(&Engine, &str) -> MediaStreamTrack) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let engine = Engine::get();
        // The call's server reads the name.
        let rtc = make(&engine, &id.to_string());
        Self(Arc::new(Inner { id, media, rtc, state: Mutex::default(), _engine: engine }))
    }

    /// No other track of this app has the same.
    pub fn id(&self) -> u64 {
        self.0.id
    }

    pub fn kind(&self) -> Kind {
        match self.0.media {
            Media::Sound => Kind::Microphone,
            Media::Video { kind, .. } => kind.into(),
        }
    }

    /// Stops what comes from it, or lets it through again.
    pub fn silence(&self, on: bool) {
        let mut state = self.0.state.lock().unwrap();
        state.silent = on;
        // Under the lock: two that disagree must not leave it on when it is said to be silent.
        self.0.rtc.set_enabled(!on);
        if let Some(call) = &state.call {
            call.notify_one();
        }
    }

    pub fn is_silent(&self) -> bool {
        self.0.state.lock().unwrap().silent
    }

    /// Why it is not sent, although it should be.
    pub fn trouble(&self) -> Option<String> {
        self.0.state.lock().unwrap().trouble.clone()
    }

    pub(crate) fn set_trouble(&self, trouble: Option<String>) {
        self.0.state.lock().unwrap().trouble = trouble;
    }

    pub(crate) fn sent_by(&self, call: &Arc<Notify>) {
        self.0.state.lock().unwrap().call = Some(call.clone());
    }

    pub(crate) fn rtc(&self) -> &MediaStreamTrack {
        &self.0.rtc
    }

    /// To show it to whoever sends it.
    pub fn picture(&self) -> Option<RtcVideoTrack> {
        match &self.0.rtc {
            MediaStreamTrack::Video(track) => Some(track.clone()),
            MediaStreamTrack::Audio(_) => None,
        }
    }

    pub(crate) fn as_video(&self) -> Option<Video<'_>> {
        match &self.0.media {
            Media::Sound => None,
            Media::Video { kind, profile, source, size } => Some(Video {
                kind: *kind,
                profile: *profile,
                source,
                layers: profile.layers(*kind, *size),
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use libwebrtc::audio_source::AudioSourceOptions;
    use libwebrtc::audio_source::native::NativeAudioSource;
    use libwebrtc::video_frame::I420Buffer;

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

    #[test]
    fn browsers_get_a_camera_in_sizes() {
        let sizes = |kind, size| -> Vec<Size> {
            Profile::Browsers.layers(kind, size).iter().map(|layer| layer.size).collect()
        };
        let camera = |width, height| sizes(VideoKind::Camera, [width, height]);
        assert_eq!(camera(1280, 720), [[320, 180], [640, 360], [1280, 720]]);
        assert_eq!(camera(720, 1280), [[180, 320], [360, 640], [720, 1280]]);
        assert_eq!(camera(640, 480), [[240, 180], [640, 480]]);
        assert_eq!(camera(320, 180), [[320, 180]]);
        assert_eq!(sizes(VideoKind::Screen, [1920, 1080]), [[1920, 1080]]);
        let names = |width, height| -> Vec<String> {
            let layers = Profile::Browsers.layers(VideoKind::Camera, [width, height]);
            encodings(&layers).into_iter().map(|one| one.rid).collect()
        };
        assert_eq!(names(1280, 720), ["q", "h", "f"]);
        assert_eq!(names(320, 180), [""]);
    }

    #[tokio::test]
    async fn muting_wins_over_whoever_switches_it_on() {
        let source = NativeAudioSource::new(AudioSourceOptions::default(), 48_000, 1, 100);
        let track = Track::microphone(RtcAudioSource::Native(source));
        assert!(!track.is_silent() && track.rtc().enabled());
        std::thread::scope(|threads| {
            for on in [true, false] {
                let track = &track;
                threads.spawn(move || (0..2000).for_each(|_| track.silence(on)));
            }
        });
        assert_eq!(track.is_silent(), !track.rtc().enabled());
        track.silence(true);
        assert!(track.is_silent() && !track.rtc().enabled());
    }
}
