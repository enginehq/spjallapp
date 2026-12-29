//! The call, on threads of its own. The window sends it wishes and reads what it says.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use livekit::options::VideoCodec;
use livekit::prelude::{LocalTrackPublication, PlatformAudio};
use livekit::webrtc::prelude::*;
use livekit::webrtc::video_stream::native::NativeVideoStream;
use rune::native_surface::{ByteFrame, ColorInfo, Format, Transfer, macos::PixelBuffer};
use rune::{NativeSurface, Waker};
use spjalla_call::mac::{
    Camera, CameraCapture, CameraOptions, Display, Picture, PicturePool, Preview, ScreenCapture,
};
use spjalla_call::test_screen::Screen;
use spjalla_call::{Call, CallEvent, Join, Profile, RemoteVideo, VideoFeed, VideoKind};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use crate::Args;

/// The longest side a screen is sent at. Letters at a Retina screen's own size cost four times
/// the bits of this and look the same in a window.
const LONGEST: u32 = 2560;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Wish {
    Microphone(bool),
    Camera(bool),
    Screen(bool),
    Leave,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Status {
    Joining,
    In,
    Ended(String),
}

/// One video in the window.
#[derive(Clone)]
pub struct Tile {
    pub who: String,
    pub kind: VideoKind,
    pub mine: bool,
    /// Which camera it is, of one's own.
    pub device: Option<String>,
    pub surface: NativeSurface,
    pub figures: Arc<Mutex<Figures>>,
}

/// What the call says to the window.
#[derive(Clone)]
pub struct Said {
    pub status: Status,
    pub people: Vec<String>,
    pub tiles: Vec<Tile>,
    /// Whose video arrives but cannot be decrypted.
    pub locked: Vec<String>,
    pub microphone: bool,
    pub camera: bool,
    pub screen: bool,
    pub problem: Option<String>,
}

#[derive(Clone)]
pub struct Shared {
    said: Arc<Mutex<Said>>,
    waker: Waker,
}

impl Shared {
    pub fn read(&self) -> Said {
        self.said.lock().unwrap().clone()
    }

    fn change(&self, f: impl FnOnce(&mut Said)) {
        f(&mut self.said.lock().unwrap());
        (self.waker)();
    }
}

impl Shared {
    fn lock(&self, who: &str, locked: bool) {
        self.change(|s| {
            s.locked.retain(|p| p != who);
            if locked {
                s.locked.push(who.into());
            }
        });
    }
}

/// How a video does, over the last second.
#[derive(Default)]
pub struct Figures {
    size: (u32, u32),
    /// When each frame still to be drawn was captured.
    waiting: VecDeque<(u64, u64)>,
    drawn: VecDeque<(Instant, f64)>,
}

impl Figures {
    fn came(&mut self, id: u64, captured_us: u64, size: (u32, u32)) {
        self.size = size;
        self.waiting.push_back((id, captured_us));
        if self.waiting.len() > 120 {
            self.waiting.pop_front();
        }
    }

    fn drew(&mut self, id: u64) {
        // A frame may be drawn again when something else in the window changes.
        while let Some((at, captured_us)) = self.waiting.front().copied()
            && at <= id
        {
            self.waiting.pop_front();
            if at == id {
                let late = spjalla_call::now_us().saturating_sub(captured_us) as f64 / 1000.0;
                self.drawn.push_back((Instant::now(), late));
            }
        }
        while self.drawn.front().is_some_and(|(at, _)| at.elapsed() > Duration::from_secs(1)) {
            self.drawn.pop_front();
        }
    }

    /// Pictures drawn in the last second, and how long after their capture, in ms: the median and
    /// the worst.
    pub fn read(&self) -> (usize, f64, f64) {
        let mut late: Vec<f64> = self
            .drawn
            .iter()
            .filter(|(at, _)| at.elapsed() <= Duration::from_secs(1))
            .map(|(_, late)| *late)
            .collect();
        late.sort_by(f64::total_cmp);
        let of = |i: usize| late.get(i).copied().unwrap_or(0.0);
        (late.len(), of(late.len() / 2), of(late.len().saturating_sub(1)))
    }

    pub fn words(&self) -> String {
        let (fps, late, _) = self.read();
        let (w, h) = self.size;
        format!("{w}×{h} · {fps} fps · {late:.0} ms")
    }
}

/// The encoder does not send along which colours a picture is in. Screens are captured in sRGB,
/// cameras give BT.709, and taking one for the other makes the shadows too light or too dark.
fn colors(kind: VideoKind) -> ColorInfo {
    let transfer = match kind {
        VideoKind::Screen => Transfer::Srgb,
        VideoKind::Camera => Transfer::Bt709,
    };
    ColorInfo { transfer, ..ColorInfo::default() }
}

impl Tile {
    fn new(who: String, kind: VideoKind, mine: bool, waker: &Waker) -> Self {
        let (surface, figures) = (NativeSurface::new(), Arc::new(Mutex::new(Figures::default())));
        surface.set_waker(waker.clone());
        // People expect themselves as in a mirror.
        surface.set_mirrored(mine && kind == VideoKind::Camera);
        let drawn = figures.clone();
        surface.set_observer(Arc::new(move |timing| {
            if timing.completed_at.is_some() {
                drawn.lock().unwrap().drew(timing.frame_id);
            }
        }));
        Self { who, kind, mine, device: None, surface, figures }
    }

    fn show(&self, picture: &Picture, id: u64, captured_us: u64) {
        let (w, h) = picture.size();
        self.figures.lock().unwrap().came(id, captured_us, (w as u32, h as u32));
        // SAFETY: `picture` holds a live CVPixelBuffer that nothing writes to any more.
        let pushed = unsafe { PixelBuffer::from_raw(picture.as_raw()) }.and_then(|buffer| {
            let buffer = buffer.with_color(colors(self.kind));
            self.surface.push(buffer, id)
        });
        if let Err(e) = pushed {
            log::error!("drawing: {e}");
        }
    }

    /// The app's own picture, before it is sent.
    fn preview(&self) -> Preview {
        let (tile, next) = (self.clone(), std::sync::atomic::AtomicU64::new(1));
        Arc::new(move |picture| {
            tile.show(picture, next.fetch_add(1, Ordering::Relaxed), spjalla_call::now_us());
        })
    }
}

pub fn start(args: Args, key: String, waker: Waker) -> (Shared, UnboundedSender<Wish>) {
    let said = Said {
        status: Status::Joining,
        people: Vec::new(),
        tiles: Vec::new(),
        locked: Vec::new(),
        microphone: false,
        camera: false,
        screen: false,
        problem: None,
    };
    let shared = Shared { said: Arc::new(Mutex::new(said)), waker };
    let (tx, wishes) = unbounded_channel();
    let theirs = shared.clone();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Runtime::new().expect("threads for the call");
        let ended = match runtime.block_on(run(args, key, &theirs, wishes)) {
            Ok(why) => why,
            Err(e) => format!("{e:#}"),
        };
        theirs.change(|s| {
            s.tiles.clear();
            s.people.clear();
            s.status = Status::Ended(ended);
        });
    });
    (shared, tx)
}

/// Something of ours that is being sent.
struct Sending {
    publication: LocalTrackPublication,
    /// Stops the capture when dropped.
    _capture: Capture,
}

enum Capture {
    Microphone(#[allow(dead_code)] PlatformAudio),
    Camera(#[allow(dead_code)] CameraCapture),
    Screen(#[allow(dead_code)] ScreenCapture),
    MadeUp(Arc<AtomicBool>),
}

impl Drop for Capture {
    fn drop(&mut self) {
        if let Self::MadeUp(running) = self {
            running.store(false, Ordering::Relaxed);
        }
    }
}

async fn run(
    args: Args,
    key: String,
    shared: &Shared,
    mut wishes: UnboundedReceiver<Wish>,
) -> Result<String> {
    livekit::webrtc::enable_zero_playout_delay()?;
    // Before joining, so that the others are heard: this is the speaker as well.
    let audio = PlatformAudio::new().context("the sound devices")?;
    let (call, mut events) = Call::join(Join {
        url: args.url.clone(),
        room: args.room.clone(),
        name: args.name.clone(),
        key,
        api_key: args.api_key.clone(),
        api_secret: args.api_secret.clone(),
    })
    .await?;
    shared.change(|s| s.status = Status::In);

    let mut me = Me { call, audio, args, shared: shared.clone(), sending: HashMap::new() };
    if me.args.made_up {
        me.wish(Wish::Screen(true)).await;
    }
    let mut second = tokio::time::interval(Duration::from_secs(1));
    loop {
        tokio::select! {
            wish = wishes.recv() => match wish {
                Some(Wish::Leave) | None => {
                    me.sending.clear();
                    me.call.leave().await;
                    return Ok("You left the call.".into());
                }
                Some(wish) => me.wish(wish).await,
            },
            event = events.recv() => match event {
                Some(CallEvent::Ended(why)) => return Ok(format!("The call ended ({why}).")),
                None => return Ok("The call ended.".into()),
                Some(event) => me.heard(event),
            },
            _ = second.tick() => {
                if me.args.figures {
                    me.print_figures();
                }
                // The figures under the videos.
                (shared.waker)();
            }
        }
    }
}

struct Me {
    call: Call,
    audio: PlatformAudio,
    args: Args,
    shared: Shared,
    sending: HashMap<&'static str, Sending>,
}

impl Me {
    async fn wish(&mut self, wish: Wish) {
        let (what, on) = match wish {
            Wish::Microphone(on) => ("microphone", on),
            Wish::Camera(on) => ("camera", on),
            Wish::Screen(on) => ("screen", on),
            Wish::Leave => return,
        };
        let mut problem = None;
        if !on {
            if let Some(sending) = self.sending.remove(what) {
                self.call.stop_sending(&sending.publication).await;
            }
        } else if !self.sending.contains_key(what) {
            let started = match what {
                "microphone" => self.send_microphone().await,
                "camera" => self.send_camera().await,
                _ => self.send_screen().await,
            };
            match started {
                Ok(sending) => {
                    self.sending.insert(what, sending);
                }
                Err(e) => {
                    log::error!("{what}: {e:#}");
                    problem = Some(format!("Your {what} could not be shared: {e:#}"));
                }
            }
        }
        let on = |what| self.sending.contains_key(what);
        self.shared.change(|s| {
            (s.microphone, s.camera, s.screen) = (on("microphone"), on("camera"), on("screen"));
            s.problem = problem;
            s.tiles.retain(|t| {
                !t.mine || if t.kind == VideoKind::Screen { s.screen } else { s.camera }
            });
        });
    }

    async fn send_microphone(&self) -> Result<Sending> {
        let publication = self.call.send_microphone(&self.audio).await?;
        Ok(Sending { publication, _capture: Capture::Microphone(self.audio.clone()) })
    }

    async fn send_camera(&self) -> Result<Sending> {
        let mut tile = self.my_tile(VideoKind::Camera);
        let (feed, camera, name) = {
            let preview = tile.preview();
            tokio::task::spawn_blocking(move || -> Result<_> {
                let camera = Camera::main(CameraOptions::default())?;
                let feed = VideoFeed::new(camera.width, camera.height, VideoKind::Camera);
                let feed = Arc::new(feed);
                let capture = camera.capture(feed.clone(), Some(preview))?;
                Ok((feed, capture, camera.name))
            })
            .await??
        };
        tile.device = Some(name);
        let publication = self.send(&feed, VideoKind::Camera, VideoCodec::H265).await?;
        self.shared.change(|s| s.tiles.push(tile));
        Ok(Sending { publication, _capture: Capture::Camera(camera) })
    }

    async fn send_screen(&self) -> Result<Sending> {
        let tile = self.my_tile(VideoKind::Screen);
        let (feed, capture) = if self.args.made_up {
            let screen = Screen::new(1920, 1080);
            let feed = Arc::new(VideoFeed::new(1920, 1080, VideoKind::Screen));
            let running = Arc::new(AtomicBool::new(true));
            let (to, on, mine) = (feed.clone(), running.clone(), tile.clone());
            std::thread::spawn(move || {
                let pool = PicturePool::new(1920, 1080).expect("a pool of pictures");
                screen.play(60, &on, |id, luma, chroma| {
                    let picture = pool.picture(luma, chroma).expect("a picture");
                    to.push(picture.to_native(), spjalla_call::now_us());
                    mine.show(&picture, id.into(), spjalla_call::now_us());
                });
            });
            (feed, Capture::MadeUp(running))
        } else {
            let preview = tile.preview();
            tokio::task::spawn_blocking(move || -> Result<_> {
                let display = Display::main().context(
                    "allow it in System Settings › Privacy & Security › Screen Recording",
                )?;
                let size = display.fit(LONGEST);
                let feed = Arc::new(VideoFeed::new(size.0, size.1, VideoKind::Screen));
                let (capture, _) = display.capture(size, 60, feed.clone(), Some(preview))?;
                Ok((feed, Capture::Screen(capture)))
            })
            .await??
        };
        let publication = self.send(&feed, VideoKind::Screen, VideoCodec::H265).await?;
        self.shared.change(|s| s.tiles.push(tile));
        Ok(Sending { publication, _capture: capture })
    }

    async fn send(
        &self,
        feed: &VideoFeed,
        kind: VideoKind,
        codec: VideoCodec,
    ) -> Result<LocalTrackPublication> {
        self.call.send_video(feed, kind, Profile::Tuned(codec)).await
    }

    fn my_tile(&self, kind: VideoKind) -> Tile {
        Tile::new(self.args.name.clone(), kind, true, &self.shared.waker)
    }

    fn heard(&mut self, event: CallEvent) {
        match event {
            CallEvent::Joined(who) => self.shared.change(|s| s.people.push(who)),
            CallEvent::Left(who) => self.shared.change(|s| {
                s.people.retain(|p| *p != who);
                s.tiles.retain(|t| t.mine || t.who != who);
                s.locked.retain(|p| *p != who);
            }),
            CallEvent::Video(video) => {
                let tile = Tile::new(video.who.clone(), video.kind, false, &self.shared.waker);
                self.shared.change(|s| s.tiles.push(tile.clone()));
                tokio::spawn(watch(video, tile, self.shared.clone()));
            }
            CallEvent::VideoEnded { who, kind } => {
                self.shared.change(|s| s.tiles.retain(|t| t.mine || t.who != who || t.kind != kind))
            }
            CallEvent::Encryption { who, ok } => self.shared.lock(&who, !ok),
            CallEvent::Ended(_) => {}
        }
    }

    fn print_figures(&self) {
        let said = self.shared.read();
        if !said.locked.is_empty() {
            println!("cannot be decrypted: {:?}", said.locked);
        }
        for tile in &said.tiles {
            let figures = tile.figures.lock().unwrap();
            let (fps, late, worst) = figures.read();
            let whose = if tile.mine { "mine" } else { "theirs" };
            println!(
                "{whose} {:?} {:?}: drawn {fps} a second, late p50 {late:.0} max {worst:.0} ms",
                tile.kind, figures.size
            );
        }
    }
}

/// Long enough for the first picture on a slow line.
const LOCKED_AFTER: Duration = Duration::from_secs(4);
/// More than the sound of silence, less than one picture of a screen.
const LOCKED_BYTES: u64 = 30_000;

/// Draws someone's video until it ends.
async fn watch(video: RemoteVideo, tile: Tile, shared: Shared) {
    use futures_util::StreamExt;
    let mut frames = NativeVideoStream::new(video.track.rtc_track());
    let mut count = 0;
    loop {
        let next = tokio::time::timeout(LOCKED_AFTER, frames.next()).await;
        let Ok(next) = next else {
            // LiveKit does not tell when a key is wrong; data without pictures does.
            if count == 0 && video.bytes().await > LOCKED_BYTES {
                shared.lock(&video.who, true);
            }
            continue;
        };
        let Some(frame) = next else { return };
        if count == 0 {
            shared.lock(&video.who, false);
        }
        count += 1;
        let captured = frame
            .frame_metadata
            .as_ref()
            .and_then(|m| m.user_timestamp)
            .unwrap_or_else(spjalla_call::now_us);
        if let Some(picture) = frame.buffer.as_native().and_then(Picture::of) {
            tile.show(&picture, count, captured);
            continue;
        }
        // Decoded in software: the planes go up to the GPU from here.
        let nv12 = frame.buffer.to_i420();
        let (w, h) = (nv12.width() & !1, nv12.height() & !1);
        let (y, u, v) = nv12.data();
        let (sy, su, sv) = nv12.strides();
        let rows = |plane: &[u8], stride: u32, width: u32, rows: u32| -> Vec<u8> {
            plane
                .chunks(stride as usize)
                .take(rows as usize)
                .flat_map(|r| &r[..width as usize])
                .copied()
                .collect()
        };
        let (cb, cr) = (rows(u, su, w / 2, h / 2), rows(v, sv, w / 2, h / 2));
        let chroma = cb.into_iter().zip(cr).flat_map(|(b, r)| [b, r]).collect();
        let planes = [rows(y, sy, w, h), chroma];
        tile.figures.lock().unwrap().came(count, captured, (w, h));
        let bytes = ByteFrame::new(w, h, Format::Nv12Video, colors(tile.kind), planes);
        if let Err(e) = tile.surface.push_bytes(bytes, count) {
            log::error!("drawing: {e}");
        }
    }
}
