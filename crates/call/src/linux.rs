//! Linux' screen and camera. The screen comes through WebRTC, which knows both kinds of desktops:
//! on Wayland it asks through the desktop's own portal, where the user picks a screen, and gets the
//! pictures from PipeWire; on X11 it takes them. The camera is read as every Linux has it, through
//! V4L2.

use std::io::ErrorKind;
use std::os::fd::AsRawFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use linuxvideo::format::{FrameIntervals, FrameSizes, PixFormat, PixelFormat};
use linuxvideo::stream::ReadStream;
use linuxvideo::{BufType, CapabilityFlags, Device, Fract, VideoCaptureDevice};
use livekit::webrtc::desktop_capturer::{
    CaptureError, DesktopCaptureSourceType, DesktopCapturer, DesktopCapturerOptions, DesktopFrame,
};
use livekit::webrtc::video_frame::NV12Buffer;
use tokio::sync::oneshot;

use crate::frames::{self, Layout, Pace, Patience, Shape};
use crate::low_light::LowLight;
use crate::publish::{VideoFeed, VideoKind};
use crate::raw::{Colours, Watch, from_camera};
use crate::{Ended, Ending, Wanted};

/// How long somebody may take to pick a screen.
const PICK: Duration = Duration::from_secs(60);
const ANSWER: Duration = Duration::from_secs(15);
/// A screen or a camera that gives no picture for so long gives none any more.
const SILENCE: Duration = Duration::from_secs(8);
/// How often whoever waits for a picture looks whether it is still wanted.
const LOOK: i32 = 100;
/// Someone who joins while the screen stands still would see nothing otherwise.
const STILL: Duration = Duration::from_millis(250);
const FPS: u32 = 60;
const CAMERA_FPS: u32 = 30;

/// The main display being captured. Dropping it stops that.
pub struct ScreenCapture(Arc<AtomicBool>);

impl Drop for ScreenCapture {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Relaxed);
    }
}

/// As WebRTC decides it.
fn on_wayland() -> bool {
    std::env::var("XDG_SESSION_TYPE").is_ok_and(|kind| kind.starts_with("wayland"))
        && std::env::var_os("WAYLAND_DISPLAY").is_some()
}

fn no_screen() -> &'static str {
    if on_wayland() {
        "no screen is shared: pick one when the desktop asks. If it does not ask, install \
         xdg-desktop-portal with the part for your desktop, and PipeWire"
    } else {
        "the screen cannot be shared: Spjallapp has to run in a graphical session, X11 or Wayland"
    }
}

/// Shares a display, with the longest side made no longer than `longest`: the one that the user
/// picks on Wayland, the main one on X11. Blocks until it has begun, or is not `wanted` any more.
pub fn screen(longest: u32, wanted: &Wanted) -> Result<(Arc<VideoFeed>, ScreenCapture, Ended)> {
    wanted.check()?;
    let (told, first) = mpsc::channel();
    let (end, ended) = oneshot::channel();
    let running = Arc::new(AtomicBool::new(true));
    let capture = ScreenCapture(running.clone());
    // WebRTC's capturers stay on the thread they were made on.
    thread::Builder::new().name("spjallapp screen".into()).spawn(move || {
        let mut options = DesktopCapturerOptions::new(DesktopCaptureSourceType::Screen);
        options.set_include_cursor(true);
        let Some(mut capturer) = DesktopCapturer::new(options) else {
            let _ = told.send(Err(anyhow!(no_screen())));
            return;
        };
        // On Wayland the user picks it. X11 has the main one first, and gives all of them in one
        // picture when it is not told which.
        let source =
            if on_wayland() { None } else { capturer.get_source_list().into_iter().next() };
        let over = Arc::new(AtomicBool::new(false));
        let mut screen = Screen {
            longest,
            told,
            feed: None,
            watch: Watch::default(),
            sent: Instant::now(),
            came: Instant::now(),
            over: over.clone(),
            end: Some(end),
        };
        // It is called on this thread, in `capture_frame`.
        capturer.start_capture(source, move |frame| screen.look(frame));
        let mut pace = Pace::new(FPS);
        while running.load(Ordering::Relaxed) && !over.load(Ordering::Relaxed) {
            thread::sleep(pace.wait(Instant::now()));
            capturer.capture_frame();
        }
    })?;
    // Letting go of the capture stops it, also while the desktop still asks which.
    match wanted.wait(&first, PICK)? {
        Some(feed) => Ok((feed?, capture, ended)),
        None => bail!(no_screen()),
    }
}

/// What is done with every picture of the screen.
struct Screen {
    longest: u32,
    told: mpsc::Sender<Result<Arc<VideoFeed>>>,
    /// Once there is a picture: before that nobody knows how large they are.
    feed: Option<Arc<VideoFeed>>,
    watch: Watch,
    sent: Instant,
    /// When the desktop gave a picture last, a new one or the same.
    came: Instant,
    over: Arc<AtomicBool>,
    end: Option<Ending>,
}

impl Screen {
    /// `why` is nothing when the user did it.
    fn ends(&mut self, why: Option<anyhow::Error>) {
        if self.feed.is_none() {
            let _ = self.told.send(Err(anyhow!(no_screen())));
        } else if let Some(end) = self.end.take() {
            let _ = end.send(why);
        }
        self.over.store(true, Ordering::Relaxed);
    }

    fn look(&mut self, frame: Result<DesktopFrame, CaptureError>) {
        let frame = match frame {
            Ok(frame) => frame,
            // Nothing yet: the user is still picking.
            Err(CaptureError::Temporary)
                if self.feed.is_none() || self.came.elapsed() < SILENCE =>
            {
                return;
            }
            Err(CaptureError::Temporary) => {
                return self
                    .ends(Some(anyhow!("the desktop gives no pictures of the screen any more")));
            }
            // On Wayland that is the desktop's own button to stop sharing.
            Err(CaptureError::Permanent) if on_wayland() => return self.ends(None),
            Err(CaptureError::Permanent) => return self.ends(Some(anyhow!("the screen is gone"))),
        };
        let at = crate::now_us();
        let size = (frame.width().max(0) as u32 & !1, frame.height().max(0) as u32 & !1);
        if size.0 == 0 || size.1 == 0 {
            return;
        }
        let (data, stride) = (frame.data(), frame.stride() as usize);
        // The same picture comes 60 times a second as long as nothing happens.
        let changed = self.watch.changed(data, stride, size.0 as usize * 4);
        if !changed && self.sent.elapsed() < STILL {
            self.came = Instant::now();
            return;
        }
        let Some(mut picture) = frames::from_bgra(data, stride, size) else { return };
        self.came = Instant::now();
        let to = frames::fit(size, self.longest);
        if to != size {
            picture = picture.scale(to.0 as i32, to.1 as i32);
        }
        let feed = self.feed.get_or_insert_with(|| {
            let feed = Arc::new(VideoFeed::new(to.0, to.1, VideoKind::Screen));
            let _ = self.told.send(Ok(feed.clone()));
            feed
        });
        feed.push(picture, at);
        self.sent = Instant::now();
    }
}

/// The camera being captured. Dropping it stops that.
pub struct CameraCapture(Arc<AtomicBool>);

impl Drop for CameraCapture {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Relaxed);
    }
}

/// The cameras there are, by id and name. None of them is turned on for that.
pub fn cameras() -> Vec<(String, String)> {
    all().map_or_else(
        |_| Vec::new(),
        |(all, _)| all.into_iter().map(|one| (one.id, one.name)).collect(),
    )
}

/// Starts the camera with this id, or the first one when that is not connected. Blocks until it
/// gives pictures. When it is not `wanted` any more before that, it does not come on.
pub fn camera(id: Option<&str>, wanted: &Wanted) -> Result<(Arc<VideoFeed>, CameraCapture, Ended)> {
    wanted.check()?;
    let (told, first) = mpsc::channel();
    let (end, ended) = oneshot::channel();
    let running = Arc::new(AtomicBool::new(true));
    let capture = CameraCapture(running.clone());
    let (id, still) = (id.map(str::to_owned), wanted.clone());
    thread::Builder::new().name("spjallapp camera".into()).spawn(move || {
        let opened = Camera::open(id.as_deref(), &still).and_then(|mut camera| {
            // Not every camera that opens gives pictures.
            let picture = camera.picture(&running)?;
            Ok((camera, Some(picture.context("the camera was turned off while it was opened")?)))
        });
        let (mut camera, picture) = match opened {
            Ok(opened) => opened,
            Err(error) => {
                let _ = told.send(Err(error));
                return;
            }
        };
        let feed = Arc::new(VideoFeed::new(camera.size.0, camera.size.1, VideoKind::Camera));
        if told.send(Ok(feed.clone())).is_err() {
            return;
        }
        let mut eye = LowLight::default();
        let mut next = picture;
        while running.load(Ordering::Relaxed) {
            if let Some(picture) = next.take() {
                feed.push(frames::brighten(picture, &mut eye), crate::now_us());
            }
            next = match camera.picture(&running) {
                // Only when it is over: see above.
                Ok(picture) => picture,
                Err(error) => {
                    let _ = end.send(Some(error));
                    return;
                }
            };
        }
    })?;
    // Whoever gives up here lets go of the capture, and with it of the camera.
    let feed = wanted.wait(&first, ANSWER)?.context("the camera did not answer")??;
    Ok((feed, capture, ended))
}

/// A camera that is not on.
struct Found {
    id: String,
    name: String,
    device: Device,
    shapes: Vec<Shape>,
}

/// All that give pictures we can use, and what is wrong with the first of the others: a camera
/// often has a second device that only tells about the pictures.
fn all() -> Result<(Vec<Found>, Option<anyhow::Error>)> {
    let (mut all, mut failed) = (Vec::<Found>::new(), None);
    let mut devices = Vec::new();
    for device in linuxvideo::list().context("no cameras can be looked for")? {
        match device {
            Ok(device) => devices.push((device.path().unwrap_or_default(), device)),
            Err(error) => {
                failed.get_or_insert(refused(error, "the camera"));
            }
        }
    }
    // They come in any order, and the tenth should not come before the second.
    devices.sort_by_key(|(path, _)| (path.as_os_str().len(), path.clone()));
    for (path, device) in devices {
        let (name, place) = match device.capabilities() {
            Ok(can) if can.device_capabilities().contains(CapabilityFlags::VIDEO_CAPTURE) => {
                (can.card().to_owned(), can.bus_info().to_owned())
            }
            _ => continue,
        };
        let shapes = shapes(&device);
        if frames::best(&shapes).is_none() {
            continue;
        }
        // Its own, wherever it is plugged in; not every system and every camera has that.
        let links = std::fs::read_dir("/dev/v4l/by-id").into_iter().flatten().flatten();
        let mut links = links.filter(|link| link.path().canonicalize().is_ok_and(|to| to == path));
        let id = links.next().map(|link| link.file_name().to_string_lossy().into_owned());
        let id = id.unwrap_or_else(|| format!("{name} {place}"));
        let same =
            all.iter().filter(|one| one.id == id || one.id.starts_with(&format!("{id} ("))).count();
        let id = if same == 0 { id } else { format!("{id} ({})", same + 1) };
        all.push(Found { id, name, device, shapes });
    }
    Ok((all, failed))
}

struct Camera {
    stream: ReadStream,
    layout: Layout,
    colours: Colours,
    stride: usize,
    size: (u32, u32),
    name: String,
}

const LAYOUTS: [(PixelFormat, Layout); 3] = [
    (PixelFormat::from_fourcc(*b"NV12"), Layout::Nv12),
    (PixelFormat::YUYV, Layout::Yuyv),
    (PixelFormat::MJPG, Layout::Jpeg),
];

/// What to do about it, for what cameras fail with.
fn refused(error: std::io::Error, name: &str) -> anyhow::Error {
    let help = match error.kind() {
        ErrorKind::PermissionDenied => format!(
            "{name} is not allowed: add yourself to the group that has the cameras, on most \
             systems with `sudo usermod -aG video $USER`, and sign in again"
        ),
        ErrorKind::ResourceBusy => format!("{name} is used by another app: close that one first"),
        _ if error.raw_os_error() == Some(libc::ENODEV) => format!("{name} was unplugged"),
        ErrorKind::NotFound => format!("{name} was unplugged"),
        _ => format!("{name} cannot be used now"),
    };
    anyhow!(error).context(help)
}

/// What the kernel answers when a camera is gone.
fn unplugged() -> std::io::Error {
    std::io::Error::from_raw_os_error(libc::ENODEV)
}

impl Camera {
    /// The one with this id; else the first that works.
    fn open(id: Option<&str>, wanted: &Wanted) -> Result<Self> {
        let (mut all, mut failed) = all()?;
        if let Some(chosen) = id.and_then(|id| all.iter().position(|one| one.id == id)) {
            all = vec![all.swap_remove(chosen)];
        }
        for Found { name, device, shapes, .. } in all {
            let Some(best) = frames::best(&shapes) else { continue };
            wanted.check()?;
            match Self::start(device, shapes[best], &name) {
                Ok(camera) => {
                    log::info!("{name} gives {:?} in {:?}", shapes[best], camera.colours);
                    return Ok(camera);
                }
                Err(error) => {
                    failed.get_or_insert(refused(error, &name));
                }
            }
        }
        Err(failed.unwrap_or_else(|| anyhow!("no camera was found: connect one")))
    }

    fn start(device: Device, shape: Shape, name: &str) -> std::io::Result<Self> {
        let known = LAYOUTS.iter().find(|(_, layout)| *layout == shape.layout);
        let (format, layout) = *known.ok_or(ErrorKind::Unsupported)?;
        let capture = device.video_capture(PixFormat::new(shape.width, shape.height, format))?;
        // Not all can be told, and then they have a rate of their own.
        if let Err(error) = capture.set_frame_interval(Fract::new(1, CAMERA_FPS)) {
            log::debug!("the camera's rate stays as it is: {error}");
        }
        // The driver may have chosen something near to it.
        let got = capture.format();
        if got.pixel_format() != format {
            return Err(ErrorKind::Unsupported.into());
        }
        let (size, stride) = ((got.width(), got.height()), got.bytes_per_line() as usize);
        let least = got.width() as usize * if layout == Layout::Yuyv { 2 } else { 1 };
        let colours = colours(&capture, layout);
        let (stream, stride) = (capture.into_stream()?, stride.max(least));
        Ok(Self { stream, layout, colours, stride, size, name: name.to_owned() })
    }

    /// The next picture, or nothing when it is not `wanted` any more. Damaged ones, as USB gives
    /// now and then, are none: a camera that gives nothing else is as good as gone.
    fn picture(&mut self, wanted: &AtomicBool) -> Result<Option<NV12Buffer>> {
        let mut patience = Patience::new(SILENCE);
        patience.starts(Instant::now());
        loop {
            if !self.wait(wanted, &patience)? {
                return Ok(None);
            }
            let (layout, stride, size, colours) =
                (self.layout, self.stride, self.size, self.colours);
            let picture = self.stream.dequeue(|data| {
                let whole = !data.is_error();
                Ok(whole.then(|| from_camera(&data, layout, stride, size, colours)).flatten())
            });
            if let Some(picture) = picture.map_err(|error| refused(error, &self.name))? {
                return Ok(Some(picture));
            }
        }
    }

    /// Waits until the camera has something. False when it is not `wanted` any more.
    fn wait(&self, wanted: &AtomicBool, patience: &Patience) -> Result<bool> {
        loop {
            if !wanted.load(Ordering::Relaxed) {
                return Ok(false);
            }
            if patience.is_over(Instant::now()) {
                bail!("{} gives no pictures", self.name);
            }
            // Asked for a picture straight away, the kernel would wait for one for ever.
            let mut look =
                libc::pollfd { fd: self.stream.as_raw_fd(), events: libc::POLLIN, revents: 0 };
            // SAFETY: one description of a file that is open.
            let came = unsafe { libc::poll(&mut look, 1, LOOK) };
            if came < 0 {
                let error = std::io::Error::last_os_error();
                if error.kind() != ErrorKind::Interrupted {
                    return Err(refused(error, &self.name));
                }
            } else if look.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
                return Err(refused(unplugged(), &self.name));
            } else if look.revents & libc::POLLIN != 0 {
                return Ok(true);
            }
        }
    }
}

/// `struct v4l2_format` for a picture, on 64 bits.
#[repr(C, align(8))]
struct Format([u32; 52]);

/// What the driver says of the colours it gives.
fn colours(capture: &VideoCaptureDevice, layout: Layout) -> Colours {
    /// `_IOWR('V', 4, struct v4l2_format)`.
    const VIDIOC_G_FMT: u32 = 0xc0d0_5604;
    const _: () = assert!(size_of::<Format>() == 0xd0);
    let mut format = Format([0; 52]);
    // Pictures that are captured, in one plane.
    format.0[0] = 1;
    // SAFETY: the number says how large the place is that is written to.
    let told = unsafe { libc::ioctl(capture.as_raw_fd(), VIDIOC_G_FMT as _, &raw mut format) } == 0;
    let [.., space, magic, _flags, matrix, range] = format.0[..13] else { unreachable!() };
    // Drivers from before there was more to say than the space have something else there.
    let more = magic == 0xfeed_cafe;
    match told {
        true => {
            Colours::of(space, if more { matrix } else { 0 }, if more { range } else { 0 }, layout)
        }
        false => Colours::of(0, 0, 0, layout),
    }
}

/// All the ways a camera can be used that we can use too.
fn shapes(device: &Device) -> Vec<Shape> {
    let mut shapes = Vec::new();
    for format in device.formats(BufType::VIDEO_CAPTURE).flatten() {
        let format = format.pixel_format();
        let Some((_, layout)) = LAYOUTS.iter().find(|(known, _)| *known == format) else {
            continue;
        };
        let sizes: Vec<(u32, u32)> = match device.frame_sizes(format) {
            Ok(FrameSizes::Discrete(all)) => all.iter().map(|s| (s.width(), s.height())).collect(),
            // Any size: the usual ones that it can do.
            Ok(FrameSizes::Stepwise(any) | FrameSizes::Continuous(any)) => {
                let all =
                    [(1920, 1080), (1280, 720), (640, 480), (any.max_width(), any.max_height())];
                let fits = |(w, h): &(u32, u32)| {
                    (any.min_width()..=any.max_width()).contains(w)
                        && (any.min_height()..=any.max_height()).contains(h)
                };
                all.into_iter().filter(fits).collect()
            }
            Err(_) => continue,
        };
        for (width, height) in sizes {
            // The shortest time between two pictures.
            let fps = match device.frame_intervals(format, width, height) {
                Ok(times @ FrameIntervals::Discrete(_)) => rate(times.min()),
                Ok(FrameIntervals::Stepwise(any) | FrameIntervals::Continuous(any)) => {
                    rate(*any.min())
                }
                // It does not say, so it is taken to be like most.
                Err(_) => f64::from(CAMERA_FPS),
            };
            shapes.push(Shape { width, height, fps, layout: *layout });
        }
    }
    shapes
}

fn rate(time: Fract) -> f64 {
    f64::from(time.denominator()) / f64::from(time.numerator().max(1))
}
