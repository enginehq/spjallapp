//! Windows' screen and camera. The screen comes from Windows.Graphics.Capture, the system's own
//! way, which also draws the yellow border around what is shared; the graphics card makes it
//! smaller and turns it into NV12, so that only what is sent is ever copied out of it. The camera
//! comes from Media Foundation.

use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use livekit::webrtc::video_frame::NV12Buffer;
use tokio::sync::oneshot;
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{
    Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::{E_ACCESSDENIED, HMODULE, POINT, RECT};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP,
};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoIncrementMTAUsage, CoTaskMemFree};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::core::{GUID, HRESULT, Interface, PWSTR, Ref, factory, implement};

use crate::frames::{self, Layout, Pace, Patience, Shape};
use crate::hdr::{Light, Tone};
use crate::low_light::LowLight;
use crate::publish::{VideoFeed, VideoKind};
use crate::{Ended, Ending, Wanted};

/// How long to wait for a system that should answer at once.
const ANSWER: Duration = Duration::from_secs(20);
/// Windows gives no new pictures of a still screen, and someone who joins then would see nothing.
const STILL: Duration = Duration::from_millis(250);
const FPS: u32 = 60;
/// How long sharing the screen may stay broken before it is over: a new driver takes some seconds.
const PATIENCE: Duration = Duration::from_secs(60);
/// Windows gives a picture as soon as sharing begins, also of a still screen.
const FIRST: Duration = Duration::from_secs(10);
/// How often it is looked whether the display was put into HDR.
const LOOK: Duration = Duration::from_secs(2);

/// Has the calls below work on any thread. It is never undone: it costs nothing.
fn ready() -> Result<()> {
    static DONE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    // SAFETY: may be called from anywhere.
    let done = DONE.get_or_init(|| unsafe { CoIncrementMTAUsage() }.is_ok());
    if *done { Ok(()) } else { Err(anyhow!("Windows' COM did not start")) }
}

enum News {
    /// The screen looks different.
    Picture,
    /// The display is gone.
    Closed,
    Stop,
}

/// Why sending the screen came to an end that is no error.
#[derive(PartialEq)]
enum Over {
    Stopped,
    /// The display is not as it was, so sharing starts anew.
    Changed,
}

/// The main display being captured. Dropping it stops that.
pub struct ScreenCapture(mpsc::Sender<News>);

impl Drop for ScreenCapture {
    fn drop(&mut self) {
        let _ = self.0.send(News::Stop);
    }
}

/// Shares the main display, with the longest side made no longer than `longest`. Blocks until it
/// has begun, or is not `wanted` any more.
pub fn screen(longest: u32, wanted: &Wanted) -> Result<(Arc<VideoFeed>, ScreenCapture, Ended)> {
    wanted.check()?;
    ready()?;
    if !GraphicsCaptureSession::IsSupported().unwrap_or(false) {
        bail!("this Windows cannot share its screen: it takes Windows 10 version 1903 or newer");
    }
    let (told, first) = mpsc::channel();
    let (news, heard) = mpsc::channel();
    let (end, ended) = oneshot::channel();
    let capture = ScreenCapture(news.clone());
    // Everything of Direct3D stays on this one thread.
    thread::Builder::new().name("spjallapp screen".into()).spawn(move || {
        let shared = match Shared::start(longest, &news) {
            Ok(shared) => shared,
            Err(error) => {
                let _ = told.send(Err(error));
                return;
            }
        };
        let (width, height) = shared.to;
        let feed = Arc::new(VideoFeed::new(width, height, VideoKind::Screen));
        if told.send(Ok(feed.clone())).is_err() {
            return;
        }
        // A new driver, a card that is gone, the screen that is locked, another display: it can
        // break at any time, and works again soon after. What starts again and breaks before
        // there is a picture has not worked, so only a picture ends the time that it may take.
        let mut patience = Patience::new(PATIENCE);
        let mut shared = Some(shared);
        loop {
            let mut wait = Duration::from_secs(1);
            let mut why = anyhow!("the display changes all the time");
            patience.starts(Instant::now());
            let tried = match shared.take() {
                Some(shared) => Ok(shared),
                None => Shared::start(longest, &news),
            };
            // What is not shared any more must not be on when the next begins, so it goes here.
            match tried.and_then(|mut shared| shared.run(&feed, &heard, &mut patience)) {
                Ok(Over::Stopped) => return,
                Ok(Over::Changed) => wait = Duration::ZERO,
                Err(error) => {
                    log::warn!("sharing the screen: {error:#}");
                    why = error;
                }
            }
            patience.starts(Instant::now());
            if patience.is_over(Instant::now()) {
                let _ = end.send(Some(why));
                return;
            }
            if is_stopped(&heard, wait) {
                return;
            }
        }
    })?;
    let feed = wanted.wait(&first, ANSWER)?.context("Windows did not answer")??;
    Ok((feed, capture, ended))
}

/// Waits for so long, or until it is told to stop.
fn is_stopped(heard: &mpsc::Receiver<News>, wait: Duration) -> bool {
    let until = Instant::now() + wait;
    loop {
        match heard.recv_timeout(until.saturating_duration_since(Instant::now())) {
            Ok(News::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => return true,
            Ok(News::Picture | News::Closed) => {}
            Err(mpsc::RecvTimeoutError::Timeout) => return false,
        }
    }
}

/// What a share is made of.
struct Shared {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    /// The same device as Windows.Graphics.Capture knows it.
    winrt: IDirect3DDevice,
    /// What is shared. It only says that it is gone for as long as it is kept.
    _item: GraphicsCaptureItem,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    longest: u32,
    from: SizeInt32,
    to: (u32, u32),
    light: Light,
    /// For a display in HDR.
    tone: Option<Tone>,
    /// Without one the processor does the work, on a copy of the whole screen.
    shrink: Option<Shrink>,
    whole: Option<ID3D11Texture2D>,
    last: Option<NV12Buffer>,
}

impl Drop for Shared {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

const POOL: i32 = 2;

impl Shared {
    fn start(longest: u32, news: &mpsc::Sender<News>) -> Result<Self> {
        let (device, context) = device()?;
        // SAFETY: live objects; the main display always has a handle.
        let (winrt, item, light) = unsafe {
            let dxgi: IDXGIDevice = device.cast()?;
            let winrt: IDirect3DDevice = CreateDirect3D11DeviceFromDXGIDevice(&dxgi)?.cast()?;
            let display = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
            let items = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
            let item: GraphicsCaptureItem = items.CreateForMonitor(display).context(
                "Windows does not let the screen be shared: look in Settings › Privacy & security",
            )?;
            (winrt, item, Light::of(display)?)
        };
        let from = item.Size()?;
        let pixels = pixels(&light);
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&winrt, pixels, POOL, from)?;
        let session = pool.CreateCaptureSession(&item)?;
        let (new, gone) = (news.clone(), news.clone());
        pool.FrameArrived(&TypedEventHandler::new(move |_, _| {
            let _ = new.send(News::Picture);
            Ok(())
        }))?;
        item.Closed(&TypedEventHandler::new(move |_, _| {
            let _ = gone.send(News::Closed);
            Ok(())
        }))?;
        let to = size(from, longest);
        let shrink = Shrink::new(&device, &context, from, to);
        let tone = tone(&device, &context, &light, from)?;
        let shared = Self {
            device,
            context,
            winrt,
            _item: item,
            pool,
            session,
            longest,
            from,
            to,
            light,
            tone,
            shrink: shrink
                .inspect_err(|e| log::warn!("the processor turns the screen into video: {e:#}"))
                .ok(),
            whole: None,
            last: None,
        };
        shared.session.StartCapture().context("Windows did not start sharing the screen")?;
        Ok(shared)
    }

    /// Sends the screen until it is told to stop. `patience` ends with the first picture.
    fn run(
        &mut self,
        feed: &VideoFeed,
        heard: &mpsc::Receiver<News>,
        patience: &mut Patience,
    ) -> Result<Over> {
        const GONE: &str = "the display is gone";
        let started = Instant::now();
        let mut pace = Pace::new(FPS);
        let mut looked = Instant::now();
        loop {
            if self.last.is_none() && started.elapsed() > FIRST {
                bail!("Windows gives no pictures of the screen");
            }
            if looked.elapsed() > LOOK {
                looked = Instant::now();
                if self.light.has_changed() {
                    return Ok(Over::Changed);
                }
            }
            match heard.recv_timeout(STILL) {
                Ok(News::Picture) => {}
                Ok(News::Closed) => bail!(GONE),
                Ok(News::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Ok(Over::Stopped);
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    // A screen that stands still, and not a graphics card that is gone.
                    // SAFETY: a live object.
                    unsafe { self.device.GetDeviceRemovedReason()? };
                    if let Some(last) = &self.last {
                        feed.push(last, crate::now_us());
                    }
                    continue;
                }
            }
            // A screen can be faster than what is sent. Waiting here and taking the newest one
            // then never leaves the others with an old picture.
            thread::sleep(pace.wait(Instant::now()));
            while let Ok(news) = heard.try_recv() {
                match news {
                    News::Stop => return Ok(Over::Stopped),
                    News::Closed => bail!(GONE),
                    News::Picture => {}
                }
            }
            let mut newest = None;
            loop {
                match self.pool.TryGetNextFrame() {
                    Ok(frame) => newest = Some(frame),
                    // There is no other, which is no failure.
                    Err(none) if none.code().is_ok() => break,
                    Err(error) => return Err(error.into()),
                }
            }
            let Some(frame) = newest else { continue };
            let at = captured_us(&frame);
            let size = frame.ContentSize()?;
            if size != self.from {
                drop(frame);
                self.resize(size)?;
                continue;
            }
            let picture = self.picture(&frame)?;
            // Windows needs it back for the next one.
            let _ = frame.Close();
            feed.push(&picture, at);
            patience.rewarded();
            self.last = Some(picture);
        }
    }

    /// Somebody turned the display or chose another resolution.
    fn resize(&mut self, from: SizeInt32) -> Result<()> {
        if from.Width < 2 || from.Height < 2 {
            return Ok(());
        }
        (self.from, self.to) = (from, size(from, self.longest));
        self.pool.Recreate(&self.winrt, pixels(&self.light), POOL, from)?;
        self.tone = tone(&self.device, &self.context, &self.light, from)?;
        self.shrink = Shrink::new(&self.device, &self.context, from, self.to).ok();
        self.whole = None;
        Ok(())
    }

    fn picture(&mut self, frame: &Direct3D11CaptureFrame) -> Result<NV12Buffer> {
        let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
        // SAFETY: what a frame of the pool is made of.
        let mut texture: ID3D11Texture2D = unsafe { access.GetInterface()? };
        if let Some(tone) = &self.tone {
            texture = tone.picture(&texture)?;
        }
        if let Some(shrink) = &self.shrink {
            match shrink.picture(&texture) {
                Ok(picture) => return Ok(picture),
                Err(error) => log::warn!("the processor turns the screen into video: {error:#}"),
            }
            self.shrink = None;
        }
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: a live texture.
        unsafe { texture.GetDesc(&mut desc) };
        if self.whole.is_none() {
            let size = (desc.Width, desc.Height);
            self.whole = Some(readable(&self.device, size, DXGI_FORMAT_B8G8R8A8_UNORM)?);
        }
        let copy = self.whole.as_ref().context("no texture")?;
        // SAFETY: two textures of one device, size and format.
        unsafe { self.context.CopyResource(copy, &texture) };
        let (width, height) = (self.from.Width as u32 & !1, self.from.Height as u32 & !1);
        let mut picture = mapped(&self.context, copy, desc.Height as usize, |data, stride| {
            frames::from_bgra(data, stride, (width, height)).context("a picture that is too short")
        })?;
        if (width, height) != self.to {
            picture = picture.scale(self.to.0 as i32, self.to.1 as i32);
        }
        Ok(picture)
    }
}

fn pixels(light: &Light) -> DirectXPixelFormat {
    match light.white {
        Some(_) => DirectXPixelFormat::R16G16B16A16Float,
        None => DirectXPixelFormat::B8G8R8A8UIntNormalized,
    }
}

fn tone(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    light: &Light,
    from: SizeInt32,
) -> Result<Option<Tone>> {
    let Some(white) = light.white else { return Ok(None) };
    log::info!("the display is in HDR, with white at {white}");
    Tone::new(device, context, white, (from.Width as u32, from.Height as u32)).map(Some)
}

fn size(from: SizeInt32, longest: u32) -> (u32, u32) {
    frames::fit((from.Width.max(2) as u32, from.Height.max(2) as u32), longest)
}

fn device() -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    let tries: [(D3D_DRIVER_TYPE, D3D11_CREATE_DEVICE_FLAG); 3] = [
        (D3D_DRIVER_TYPE_HARDWARE, D3D11_CREATE_DEVICE_VIDEO_SUPPORT),
        (D3D_DRIVER_TYPE_HARDWARE, D3D11_CREATE_DEVICE_FLAG(0)),
        // In software, for a machine without a graphics driver.
        (D3D_DRIVER_TYPE_WARP, D3D11_CREATE_DEVICE_FLAG(0)),
    ];
    let mut failed = None;
    for (kind, flags) in tries {
        let (mut device, mut context) = (None, None);
        // SAFETY: the places are there for as long as the call.
        let made = unsafe {
            D3D11CreateDevice(
                None,
                kind,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | flags,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        };
        match (made, device, context) {
            (Ok(()), Some(device), Some(context)) => {
                // Windows.Graphics.Capture uses it from threads of its own.
                if let Ok(threads) = context.cast::<ID3D11Multithread>() {
                    // SAFETY: a live object.
                    let _ = unsafe { threads.SetMultithreadProtected(true) };
                }
                return Ok((device, context));
            }
            (made, ..) => failed = made.err(),
        }
    }
    Err(failed.map_or_else(|| anyhow!("no Direct3D 11"), Into::into))
}

/// A texture that the processor can read.
fn readable(
    device: &ID3D11Device,
    size: (u32, u32),
    format: DXGI_FORMAT,
) -> Result<ID3D11Texture2D> {
    texture(device, size, format, D3D11_USAGE_STAGING, 0, D3D11_CPU_ACCESS_READ.0 as u32)
}

pub(crate) fn texture(
    device: &ID3D11Device,
    (width, height): (u32, u32),
    format: DXGI_FORMAT,
    usage: D3D11_USAGE,
    bind: u32,
    access: u32,
) -> Result<ID3D11Texture2D> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: usage,
        BindFlags: bind,
        CPUAccessFlags: access,
        MiscFlags: 0,
    };
    let mut texture = None;
    // SAFETY: the place is there for as long as the call.
    unsafe { device.CreateTexture2D(&desc, None, Some(&mut texture))? };
    texture.context("no texture")
}

/// Reads a texture of `rows` rows, waiting for the graphics card to be done with it.
fn mapped<R>(
    context: &ID3D11DeviceContext,
    texture: &ID3D11Texture2D,
    rows: usize,
    read: impl FnOnce(&[u8], usize) -> Result<R>,
) -> Result<R> {
    let mut there = D3D11_MAPPED_SUBRESOURCE::default();
    // SAFETY: a texture that may be read; it has `rows` rows of `RowPitch` bytes, and is unmapped
    // when they have been.
    unsafe {
        context.Map(texture, 0, D3D11_MAP_READ, 0, Some(&mut there))?;
        let stride = there.RowPitch as usize;
        let read = read(std::slice::from_raw_parts(there.pData.cast(), stride * rows), stride);
        context.Unmap(texture, 0);
        read
    }
}

/// The part of a graphics card that is made for video: it changes the size and the colours in one
/// go, and what is read back is an eighth of a 4K screen.
struct Shrink {
    device: ID3D11VideoDevice,
    context: ID3D11VideoContext1,
    copying: ID3D11DeviceContext,
    kinds: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
    made: ID3D11Texture2D,
    view: ID3D11VideoProcessorOutputView,
    copy: ID3D11Texture2D,
    to: (u32, u32),
}

impl Shrink {
    fn new(
        device: &ID3D11Device,
        copying: &ID3D11DeviceContext,
        from: SizeInt32,
        to: (u32, u32),
    ) -> Result<Self> {
        let second = DXGI_RATIONAL { Numerator: FPS, Denominator: 1 };
        let content = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: second,
            InputWidth: from.Width as u32,
            InputHeight: from.Height as u32,
            OutputFrameRate: second,
            OutputWidth: to.0,
            OutputHeight: to.1,
            Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
        };
        let made = texture(
            device,
            to,
            DXGI_FORMAT_NV12,
            D3D11_USAGE_DEFAULT,
            D3D11_BIND_RENDER_TARGET.0 as u32,
            0,
        )?;
        let copy = readable(device, to, DXGI_FORMAT_NV12)?;
        let (device, context): (ID3D11VideoDevice, ID3D11VideoContext1) =
            (device.cast()?, copying.cast()?);
        // SAFETY: live objects of one device, and descriptions that are there for as long as the
        // calls.
        unsafe {
            let kinds = device.CreateVideoProcessorEnumerator(&content)?;
            let processor = device.CreateVideoProcessor(&kinds, 0)?;
            let desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                ..Default::default()
            };
            let mut view = None;
            device.CreateVideoProcessorOutputView(&made, &kinds, &desc, Some(&mut view))?;
            // Drivers like to make films prettier, which letters do not survive.
            context.VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
            context.VideoProcessorSetStreamColorSpace1(
                &processor,
                0,
                DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709,
            );
            context.VideoProcessorSetOutputColorSpace1(
                &processor,
                DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709,
            );
            let whole = RECT { left: 0, top: 0, right: from.Width, bottom: from.Height };
            context.VideoProcessorSetStreamSourceRect(&processor, 0, true, Some(&whole));
            let view = view.context("no view")?;
            let copying = copying.clone();
            Ok(Self { device, context, copying, kinds, processor, made, view, copy, to })
        }
    }

    fn picture(&self, from: &ID3D11Texture2D) -> Result<NV12Buffer> {
        let desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
            ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        let mut view = None;
        // SAFETY: live objects of one device; the view is let go of when it was used.
        unsafe {
            self.device.CreateVideoProcessorInputView(from, &self.kinds, &desc, Some(&mut view))?;
            let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
                Enable: true.into(),
                pInputSurface: ManuallyDrop::new(view),
                ..Default::default()
            };
            let done = self.context.VideoProcessorBlt(
                &self.processor,
                &self.view,
                0,
                std::slice::from_ref(&stream),
            );
            ManuallyDrop::drop(&mut stream.pInputSurface);
            done?;
            self.copying.CopyResource(&self.copy, &self.made);
        }
        let rows = self.to.1 as usize;
        // The chroma comes right after the luma, in rows as long.
        mapped(&self.copying, &self.copy, rows * 3 / 2, |data, stride| {
            let (luma, chroma) = data.split_at(stride * rows);
            frames::nv12((luma, stride), (chroma, stride), self.to)
                .context("a picture that is too short")
        })
    }
}

/// When a picture was on the screen, in wall-clock time: it is stamped with the machine's own
/// clock, in tenths of a microsecond.
fn captured_us(frame: &Direct3D11CaptureFrame) -> u64 {
    let (mut now, mut second) = (0, 0);
    // SAFETY: the places are there for as long as the calls.
    let told = unsafe {
        QueryPerformanceCounter(&mut now).and_then(|()| QueryPerformanceFrequency(&mut second))
    };
    let ago = match (told, frame.SystemRelativeTime()) {
        (Ok(()), Ok(at)) if second > 0 => now as f64 / second as f64 - at.Duration as f64 / 1e7,
        _ => 0.0,
    };
    let ago = if (0.0..1.0).contains(&ago) { ago } else { 0.0 };
    crate::now_us() - (ago * 1e6) as u64
}

/// What a camera's thread is told.
enum Came {
    /// What Windows says of it, and the picture if there is one.
    Picture(HRESULT, u32, Option<Sample>),
    Stop,
}

struct Sample(IMFSample);

// SAFETY: Media Foundation gives them out on threads of its own, for use on any.
unsafe impl Send for Sample {}

/// Hands on what the camera gives. Asked and waited for in one call instead, a camera that gives
/// nothing could never be stopped.
#[implement(IMFSourceReaderCallback)]
struct Hears(mpsc::Sender<Came>);

impl IMFSourceReaderCallback_Impl for Hears_Impl {
    fn OnReadSample(
        &self,
        done: HRESULT,
        _stream: u32,
        flags: u32,
        _at: i64,
        sample: Ref<IMFSample>,
    ) -> windows::core::Result<()> {
        let _ = self.0.send(Came::Picture(done, flags, sample.cloned().map(Sample)));
        Ok(())
    }

    fn OnFlush(&self, _stream: u32) -> windows::core::Result<()> {
        Ok(())
    }

    fn OnEvent(&self, _stream: u32, _event: Ref<IMFMediaEvent>) -> windows::core::Result<()> {
        Ok(())
    }
}

/// The camera being captured. Dropping it stops that.
pub struct CameraCapture(mpsc::Sender<Came>);

impl Drop for CameraCapture {
    fn drop(&mut self) {
        let _ = self.0.send(Came::Stop);
    }
}

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
/// A camera that gives no picture for so long gives none any more.
const SILENCE: Duration = Duration::from_secs(8);

/// Media Foundation, for as long as this is there.
struct Media;

impl Media {
    fn start() -> Result<Self> {
        ready()?;
        // SAFETY: paired with the end below.
        unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL) }.context(
            "Windows' Media Foundation is missing: add the Media Feature Pack in \
             Settings › Apps › Optional features",
        )?;
        Ok(Self)
    }
}

impl Drop for Media {
    fn drop(&mut self) {
        // SAFETY: started above.
        let _ = unsafe { MFShutdown() };
    }
}

/// The cameras there are, by id and name. None of them is turned on for that.
pub fn cameras() -> Vec<(String, String)> {
    let all = || {
        let _media = Media::start()?;
        // SAFETY: Media Foundation has been started, and nothing of it is kept.
        unsafe { all() }.map(|all| all.into_iter().map(|one| (one.id, one.name)).collect())
    };
    all().unwrap_or_else(|error: anyhow::Error| {
        log::warn!("no cameras can be looked for: {error:#}");
        Vec::new()
    })
}

/// Starts the camera with this id, or the first one when that is not connected. Blocks until it
/// gives pictures. When it is not `wanted` any more before that, it does not come on.
pub fn camera(id: Option<&str>, wanted: &Wanted) -> Result<(Arc<VideoFeed>, CameraCapture, Ended)> {
    wanted.check()?;
    let (told, first) = mpsc::channel();
    let (tell, came) = mpsc::channel();
    let (end, ended) = oneshot::channel::<Option<anyhow::Error>>();
    let end: Ending = end;
    let capture = CameraCapture(tell.clone());
    let (id, still) = (id.map(str::to_owned), wanted.clone());
    thread::Builder::new().name("spjallapp camera".into()).spawn(move || {
        let opened = Media::start()
            .and_then(|media| Ok((Camera::open(id.as_deref(), &still, tell, came)?, media)));
        // In this order they are let go of: the camera first.
        let (mut camera, _media) = match opened {
            Ok((camera, media)) => (camera, media),
            Err(error) => {
                let _ = told.send(Err(error));
                return;
            }
        };
        let (width, height) = camera.lies.size;
        let feed = Arc::new(VideoFeed::new(width, height, VideoKind::Camera));
        if told.send(Ok(feed.clone())).is_ok()
            && let Err(error) = camera.run(&feed)
        {
            let _ = end.send(Some(error));
        }
        drop(camera);
    })?;
    // Whoever gives up here lets go of the capture, and with it of the camera.
    let feed = wanted.wait(&first, ANSWER)?.context("the camera did not answer")??;
    Ok((feed, capture, ended))
}

struct Camera {
    source: IMFMediaSource,
    reader: IMFSourceReader,
    came: mpsc::Receiver<Came>,
    lies: Lies,
    name: String,
    /// The one that showed that it works.
    first: Option<NV12Buffer>,
}

/// How a picture lies in memory. It can change at any time.
#[derive(Clone, Copy, Debug)]
struct Lies {
    /// What is to be seen of it.
    size: (u32, u32),
    /// How many rows of luma there are, which may be more.
    rows: u32,
    /// From one row to the next, unless the memory itself says otherwise.
    pitch: i32,
}

impl Lies {
    /// As Media Foundation has settled it now, which need not be what was asked for.
    fn of(kind: &IMFMediaType) -> Result<Self> {
        // SAFETY: a live object, asked for plain values; the area is as large as is said.
        unsafe {
            if kind.GetGUID(&MF_MT_SUBTYPE)? != MFVideoFormat_NV12 {
                bail!("the camera gives something else than was asked for");
            }
            let (width, rows) = halves(kind.GetUINT64(&MF_MT_FRAME_SIZE)?);
            let pitch = kind.GetUINT32(&MF_MT_DEFAULT_STRIDE).map_or(width as i32, |x| x as i32);
            // Some decoders give a few rows more than the picture has, and say so here.
            let mut area = MFVideoArea::default();
            let place = std::slice::from_raw_parts_mut(
                (&raw mut area).cast::<u8>(),
                size_of::<MFVideoArea>(),
            );
            let told = kind.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, place, None).is_ok();
            let (shown, x, y) = (area.Area, area.OffsetX.value, area.OffsetY.value);
            let shown = (shown.cx.max(0) as u32 & !1, shown.cy.max(0) as u32 & !1);
            let fits = (2..=width).contains(&shown.0) && (2..=rows).contains(&shown.1);
            let size = if told && fits && (x, y) == (0, 0) { shown } else { (width, rows) };
            Ok(Self { size, rows, pitch })
        }
    }
}

impl Drop for Camera {
    fn drop(&mut self) {
        // Its light goes out now, and not when Windows gets to it.
        // SAFETY: a live object.
        let _ = unsafe { self.source.Shutdown() };
    }
}

/// What to do about it, for what cameras fail with.
fn refused(error: windows::core::Error, name: &str) -> anyhow::Error {
    let help = match error.code() {
        E_ACCESSDENIED => format!(
            "{name} is not allowed: Settings › Privacy & security › Camera, also for desktop apps"
        ),
        MF_E_HW_MFT_FAILED_START_STREAMING | MF_E_VIDEO_RECORDING_DEVICE_PREEMPTED => {
            format!("{name} is used by another app: close that one first")
        }
        MF_E_VIDEO_RECORDING_DEVICE_INVALIDATED => format!("{name} was unplugged"),
        _ => format!("{name} cannot be used now"),
    };
    anyhow!(error).context(help)
}

impl Camera {
    /// The one with this id, or the first. Media Foundation must have been started.
    fn open(
        id: Option<&str>,
        wanted: &Wanted,
        tell: mpsc::Sender<Came>,
        came: mpsc::Receiver<Came>,
    ) -> Result<Self> {
        // SAFETY: as said above.
        let mut all = unsafe { all()? };
        let chosen = id.and_then(|id| all.iter().position(|one| one.id == id)).unwrap_or(0);
        if all.is_empty() {
            bail!(
                "no camera was found: connect one, or allow it in Settings › Privacy & security › Camera"
            );
        }
        let Found { activate, name, .. } = all.swap_remove(chosen);
        wanted.check()?;
        // SAFETY: live objects, asked for what they have.
        unsafe {
            let source: IMFMediaSource =
                activate.ActivateObject().map_err(|error| refused(error, &name))?;
            // Whatever fails from here on, the camera must not stay on.
            let opened = Self::read(source.clone(), name.clone(), tell, came);
            opened.inspect_err(|_| _ = source.Shutdown()).map_err(|error| match error
                .downcast::<windows::core::Error>(
            ) {
                Ok(error) => refused(error, &name),
                Err(error) => error,
            })
        }
    }

    /// # Safety
    ///
    /// Media Foundation must have been started.
    unsafe fn read(
        source: IMFMediaSource,
        name: String,
        tell: mpsc::Sender<Came>,
        came: mpsc::Receiver<Came>,
    ) -> Result<Self> {
        // SAFETY: live objects; the values are of the kinds that Media Foundation asks for.
        unsafe {
            let mut settings = None;
            MFCreateAttributes(&mut settings, 3)?;
            let settings = settings.context("no settings")?;
            settings.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
            // Has it turn whatever the camera gives into what is asked for.
            settings.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
            let hears: IMFSourceReaderCallback = Hears(tell).into();
            settings.SetUnknown(&MF_SOURCE_READER_ASYNC_CALLBACK, &hears)?;
            let reader = MFCreateSourceReaderFromMediaSource(&source, &settings)?;

            let (mut shapes, mut kinds) = (Vec::new(), Vec::new());
            for at in 0.. {
                let kind = match reader.GetNativeMediaType(VIDEO, at) {
                    Ok(kind) => kind,
                    Err(error) if error.code() == MF_E_NO_MORE_TYPES => break,
                    Err(error) => return Err(error.into()),
                };
                if let Some(shape) = shape(&kind) {
                    shapes.push(shape);
                    kinds.push(kind);
                }
            }
            let best = frames::best(&shapes)
                .with_context(|| format!("{name} has no pictures that can be sent"))?;
            let shape = shapes[best];
            log::info!("the camera gives {shape:?}");
            reader.SetCurrentMediaType(VIDEO, None, &kinds[best])?;

            let wanted = MFCreateMediaType()?;
            wanted.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            wanted.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
            wanted.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            wanted.SetUINT64(&MF_MT_FRAME_SIZE, both(shape.width, shape.height))?;
            // The colours the others take it to have.
            wanted.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32)?;
            wanted.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
            if reader.SetCurrentMediaType(VIDEO, None, &wanted).is_err() {
                // Colours that are a little off are better than no picture.
                wanted.DeleteItem(&MF_MT_YUV_MATRIX)?;
                wanted.DeleteItem(&MF_MT_VIDEO_NOMINAL_RANGE)?;
                reader.SetCurrentMediaType(VIDEO, None, &wanted)?;
            }
            let lies = Lies::of(&reader.GetCurrentMediaType(VIDEO)?)?;
            let mut camera = Self { source, reader, came, lies, name, first: None };
            // Another app that has the camera is only noticed now, and not every camera that
            // opens gives pictures.
            camera.first = camera.next()?;
            if camera.first.is_none() {
                bail!("{} is not wanted any more", camera.name);
            }
            Ok(camera)
        }
    }

    /// The next picture that can be used, or nothing when it is told to stop.
    fn next(&mut self) -> Result<Option<NV12Buffer>> {
        let mut patience = Patience::new(SILENCE);
        patience.starts(Instant::now());
        loop {
            match self.sample(patience.left(Instant::now()))? {
                Next::Picture(sample) => match self.picture(&sample)? {
                    Some(picture) => return Ok(Some(picture)),
                    None => log::debug!("{} gave a picture that is none", self.name),
                },
                Next::Nothing => {}
                Next::Stop => return Ok(None),
            }
        }
    }

    /// What the camera says next, within `longest`. Now and then that is no picture.
    fn sample(&mut self, longest: Duration) -> Result<Next> {
        if longest.is_zero() {
            bail!("{} gives no pictures", self.name);
        }
        // SAFETY: a live object; the answer comes to `Hears`.
        unsafe { self.reader.ReadSample(VIDEO, 0, None, None, None, None)? };
        match self.came.recv_timeout(longest) {
            Ok(Came::Picture(done, flags, sample)) => {
                done.ok()?;
                let over = MF_SOURCE_READERF_ENDOFSTREAM.0 | MF_SOURCE_READERF_ERROR.0;
                if flags & over as u32 != 0 {
                    let gone = windows::core::Error::from(MF_E_VIDEO_RECORDING_DEVICE_INVALIDATED);
                    return Err(gone.into());
                }
                // The picture that comes with this is the first of its kind.
                if flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0 {
                    // SAFETY: a live object.
                    self.lies = Lies::of(&unsafe { self.reader.GetCurrentMediaType(VIDEO)? })?;
                    log::info!("the camera's pictures are {:?} now", self.lies);
                }
                Ok(sample.map_or(Next::Nothing, |sample| Next::Picture(sample.0)))
            }
            Ok(Came::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => Ok(Next::Stop),
            Err(mpsc::RecvTimeoutError::Timeout) => bail!("{} gives no pictures", self.name),
        }
    }

    fn run(&mut self, feed: &VideoFeed) -> Result<()> {
        let mut eye = LowLight::default();
        let mut next = self.first.take();
        loop {
            if let Some(picture) = next {
                feed.push(frames::brighten(picture, &mut eye), crate::now_us());
            }
            next = self.next().map_err(|error| match error.downcast::<windows::core::Error>() {
                Ok(error) => refused(error, &self.name),
                Err(error) => error,
            })?;
            if next.is_none() {
                return Ok(());
            }
        }
    }

    /// Nothing when it is not what the camera said it would be.
    fn picture(&self, sample: &IMFSample) -> Result<Option<NV12Buffer>> {
        let Lies { size, rows, pitch } = self.lies;
        // SAFETY: the memory is locked while it is read, and only as much of it as is said to be
        // there.
        unsafe {
            let buffer = match sample.GetBufferCount()? {
                1 => sample.GetBufferByIndex(0)?,
                _ => sample.ConvertToContiguousBuffer()?,
            };
            // What comes from a graphics card has room between its rows, and only this tells how
            // much.
            if let Ok(plane) = buffer.cast::<IMF2DBuffer2>() {
                let (mut first, mut pitch) = (std::ptr::null_mut(), 0);
                let (mut start, mut len) = (std::ptr::null_mut(), 0);
                let read = MF2DBuffer_LockFlags_Read;
                plane.Lock2DSize(read, &mut first, &mut pitch, &mut start, &mut len)?;
                // The first row need not be the first in memory.
                let skipped = (first as usize).checked_sub(start as usize);
                let left = skipped.and_then(|skipped| (len as usize).checked_sub(skipped));
                let picture = left.and_then(|left| {
                    let data = std::slice::from_raw_parts(first.cast_const(), left);
                    frames::nv12_in_one(data, pitch, rows, size)
                });
                plane.Unlock2D()?;
                return Ok(picture);
            }
            let (mut start, mut len) = (std::ptr::null_mut(), 0);
            buffer.Lock(&mut start, None, Some(&mut len))?;
            let data = std::slice::from_raw_parts(start.cast_const(), len as usize);
            let picture = frames::nv12_in_one(data, pitch, rows, size);
            buffer.Unlock()?;
            Ok(picture)
        }
    }
}

enum Next {
    Picture(IMFSample),
    Nothing,
    Stop,
}

/// A camera that is not on.
struct Found {
    /// Windows' path to it, which it has again when it is plugged in at the same place.
    id: String,
    name: String,
    activate: IMFActivate,
}

/// All the cameras, in Windows' order.
///
/// # Safety
///
/// Media Foundation must have been started.
unsafe fn all() -> Result<Vec<Found>> {
    // SAFETY: the list is Media Foundation's, and is given back when read.
    unsafe {
        let mut wanted = None;
        MFCreateAttributes(&mut wanted, 1)?;
        let wanted = wanted.context("no settings")?;
        wanted.SetGUID(
            &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
            &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
        )?;
        let (mut list, mut count) = (std::ptr::null_mut::<Option<IMFActivate>>(), 0);
        MFEnumDeviceSources(&wanted, &mut list, &mut count)?;
        let mut all = Vec::new();
        if !list.is_null() {
            all.extend((0..count as usize).filter_map(|at| list.add(at).read()));
            CoTaskMemFree(Some(list.cast::<c_void>()));
        }
        let found = all.into_iter().map(|activate| Found {
            id: text(&activate, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK)
                .unwrap_or_default(),
            name: text(&activate, &MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME)
                .unwrap_or_else(|| "the camera".into()),
            activate,
        });
        Ok(found.collect())
    }
}

/// Something a camera says of itself in words.
fn text(of: &IMFActivate, what: &GUID) -> Option<String> {
    let (mut text, mut len) = (PWSTR::null(), 0);
    // SAFETY: a live object; the text is Media Foundation's, and is given back when read.
    unsafe {
        of.GetAllocatedString(what, &mut text, &mut len).ok()?;
        let read = text.to_string().ok();
        CoTaskMemFree(Some(text.0.cast::<c_void>().cast_const()));
        read.filter(|read| !read.is_empty())
    }
}

fn shape(kind: &IMFMediaType) -> Option<Shape> {
    // SAFETY: a live object, asked for plain values.
    let (size, rate, layout) = unsafe {
        (
            kind.GetUINT64(&MF_MT_FRAME_SIZE).ok()?,
            kind.GetUINT64(&MF_MT_FRAME_RATE).ok()?,
            kind.GetGUID(&MF_MT_SUBTYPE).ok()?,
        )
    };
    let ((width, height), (over, under)) = (halves(size), halves(rate));
    Some(Shape {
        width,
        height,
        fps: f64::from(over) / f64::from(under.max(1)),
        layout: layout_of(layout)?,
    })
}

/// Only what Media Foundation surely turns into NV12.
fn layout_of(kind: GUID) -> Option<Layout> {
    [
        (MFVideoFormat_NV12, Layout::Nv12),
        (MFVideoFormat_YUY2, Layout::Yuyv),
        (MFVideoFormat_MJPG, Layout::Jpeg),
    ]
    .into_iter()
    .find_map(|(known, layout)| (known == kind).then_some(layout))
}

/// Media Foundation keeps two numbers in one.
fn halves(both: u64) -> (u32, u32) {
    ((both >> 32) as u32, both as u32)
}

fn both(first: u32, second: u32) -> u64 {
    u64::from(first) << 32 | u64::from(second)
}
