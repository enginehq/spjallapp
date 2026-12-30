//! The camera of a Mac or an iPhone, handed to the encoder as the pixel buffers it was captured in.
//! No pixel is copied or touched by the CPU, but for those of a dark room.

use std::ffi::c_void;
use std::ptr::{self, NonNull};
use std::sync::{Arc, Mutex, Weak, mpsc};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail, ensure};
use block2::RcBlock;
use dispatch2::DispatchQueue;
use livekit::webrtc::video_frame::native::NativeBuffer;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, DefinedClass, define_class, msg_send};
use objc2_av_foundation::*;
use objc2_core_foundation::{CFDictionary, CFNumber, CFRetained, CFString, CFType, kCFBooleanTrue};
use objc2_core_media::{CMClock, CMSampleBuffer, CMTime, CMVideoFormatDescriptionGetDimensions};
use objc2_core_video::*;
use objc2_foundation::{NSDictionary, NSNumber, NSString};

use crate::low_light::{LowLight, Planes};
use crate::publish::VideoFeed;
use crate::{Ended, Ending, May, Use};

/// A captured or decoded picture. It is never written to once made.
#[derive(Clone)]
pub struct Picture(CFRetained<CVPixelBuffer>);

// SAFETY: CoreVideo's retain and release are thread-safe, and nothing writes to the pixels.
unsafe impl Send for Picture {}
// SAFETY: as above.
unsafe impl Sync for Picture {}

impl Picture {
    /// The `CVPixelBufferRef`, which lives as long as this does.
    pub fn as_raw(&self) -> *mut c_void {
        CFRetained::as_ptr(&self.0).as_ptr().cast()
    }

    /// The picture a decoded frame is in, unless it was decoded in software.
    pub fn of(buffer: &NativeBuffer) -> Option<Self> {
        let raw = NonNull::new(buffer.get_cv_pixel_buffer().cast::<CVPixelBuffer>())?;
        // SAFETY: a live CVPixelBufferRef while `buffer` is; this takes a reference of its own.
        Some(Self(unsafe { CFRetained::retain(raw) }))
    }

    pub fn size(&self) -> (usize, usize) {
        (CVPixelBufferGetWidth(&self.0), CVPixelBufferGetHeight(&self.0))
    }

    /// Whether black is 0 and white 255, not 16 and 235. The hardware decoder answers with these
    /// whatever was sent; the format says which, so what draws the picture gets it right.
    pub fn is_full_range(&self) -> bool {
        CVPixelBufferGetPixelFormatType(&self.0) == kCVPixelFormatType_420YpCbCr8BiPlanarFullRange
    }

    /// For WebRTC to encode.
    pub fn to_native(&self) -> NativeBuffer {
        let owned = CFRetained::into_raw(self.0.clone());
        // SAFETY: a valid pixel buffer, and the one reference it takes over is `owned`.
        unsafe { NativeBuffer::from_cv_pixel_buffer(owned.as_ptr().cast()) }
    }

    /// Reads the luma rows and the bytes from one to the next.
    pub fn with_luma<R>(&self, read: impl FnOnce(&[u8], usize) -> R) -> Option<R> {
        self.with_planes(|p| read(p.luma, p.luma_stride))
    }

    pub fn with_planes<R>(&self, read: impl FnOnce(&Planes) -> R) -> Option<R> {
        let lock = CVPixelBufferLockFlags::ReadOnly;
        // SAFETY: unlocked below, with the same flags.
        if unsafe { CVPixelBufferLockBaseAddress(&self.0, lock) } != 0 {
            return None;
        }
        let (width, height) = self.size();
        let plane = |i: usize| {
            let start = CVPixelBufferGetBaseAddressOfPlane(&self.0, i).cast::<u8>();
            let stride = CVPixelBufferGetBytesPerRowOfPlane(&self.0, i);
            let rows = CVPixelBufferGetHeightOfPlane(&self.0, i);
            // SAFETY: the plane is `stride` × `rows` bytes, and locked while it is read.
            (!start.is_null())
                .then(|| (unsafe { std::slice::from_raw_parts(start, stride * rows) }, stride))
        };
        let out = plane(0).zip(plane(1)).map(|((luma, luma_stride), (chroma, chroma_stride))| {
            read(&Planes { width, height, luma, luma_stride, chroma, chroma_stride })
        });
        // SAFETY: locked above.
        unsafe { CVPixelBufferUnlockBaseAddress(&self.0, lock) };
        out
    }
}

/// Makes pictures from bytes.
pub struct PicturePool {
    pool: CFRetained<CVPixelBufferPool>,
    width: usize,
    height: usize,
}

// SAFETY: CoreVideo's pools may be used from any thread.
unsafe impl Send for PicturePool {}

impl PicturePool {
    pub fn new(width: usize, height: usize) -> Result<Self> {
        let format = CFNumber::new_i32(kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange as i32);
        let (w, h) = (CFNumber::new_i32(width as i32), CFNumber::new_i32(height as i32));
        let surface = CFDictionary::<CFString, CFType>::empty();
        // SAFETY: constants of CoreVideo and CoreFoundation.
        let (keys, yes) = unsafe {
            (
                [
                    kCVPixelBufferPixelFormatTypeKey,
                    kCVPixelBufferWidthKey,
                    kCVPixelBufferHeightKey,
                    kCVPixelBufferIOSurfacePropertiesKey,
                    kCVPixelBufferMetalCompatibilityKey,
                ],
                kCFBooleanTrue.ok_or_else(|| anyhow!("no kCFBooleanTrue"))?,
            )
        };
        let values: [&CFType; 5] = [&format, &w, &h, &surface, yes];
        let attributes = CFDictionary::<CFString, CFType>::from_slices(&keys, &values);
        let mut pool = ptr::null_mut();
        // SAFETY: the attributes are the types CoreVideo asks for.
        let status = unsafe {
            CVPixelBufferPool::create(
                None,
                None,
                Some(attributes.as_opaque()),
                NonNull::from(&mut pool),
            )
        };
        let Some(pool) = NonNull::new(pool) else { bail!("CVPixelBufferPoolCreate: {status}") };
        // SAFETY: made by a Create function, so the reference is ours.
        Ok(Self { pool: unsafe { CFRetained::from_raw(pool) }, width, height })
    }

    /// NV12: rows of luma, then rows of interleaved chroma, without padding.
    pub fn picture(&self, luma: &[u8], chroma: &[u8]) -> Result<Picture> {
        self.draw(|(to, stride), (to_chroma, chroma_stride)| {
            for (to, row) in to.chunks_mut(stride).zip(luma.chunks_exact(self.width)) {
                to[..self.width].copy_from_slice(row);
            }
            for (to, row) in
                to_chroma.chunks_mut(chroma_stride).zip(chroma.chunks_exact(self.width))
            {
                to[..self.width].copy_from_slice(row);
            }
        })
    }

    /// A new picture that `draw` fills: luma, then chroma, each with the bytes from one row to the
    /// next.
    fn draw(&self, draw: impl FnOnce((&mut [u8], usize), (&mut [u8], usize))) -> Result<Picture> {
        let mut raw = ptr::null_mut();
        // SAFETY: a live pool.
        let status = unsafe {
            CVPixelBufferPool::create_pixel_buffer(None, &self.pool, NonNull::from(&mut raw))
        };
        let Some(raw) = NonNull::new(raw) else { bail!("no pixel buffer: {status}") };
        // SAFETY: made by a Create function, so the reference is ours.
        let buffer = unsafe { CFRetained::from_raw(raw) };
        let lock = CVPixelBufferLockFlags(0);
        // SAFETY: nobody else has this buffer yet; each plane has `rows` rows of `stride` bytes,
        // and it is unlocked when they are written. The attachments are CoreVideo's own strings.
        unsafe {
            if CVPixelBufferLockBaseAddress(&buffer, lock) != 0 {
                bail!("a pixel buffer cannot be written to");
            }
            let plane = |i: usize, rows: usize| {
                let stride = CVPixelBufferGetBytesPerRowOfPlane(&buffer, i);
                let start = CVPixelBufferGetBaseAddressOfPlane(&buffer, i).cast::<u8>();
                (std::slice::from_raw_parts_mut(start, stride * rows), stride)
            };
            draw(plane(0, self.height), plane(1, self.height / 2));
            CVPixelBufferUnlockBaseAddress(&buffer, lock);
            for (key, value) in [
                (kCVImageBufferYCbCrMatrixKey, kCVImageBufferYCbCrMatrix_ITU_R_709_2),
                (kCVImageBufferColorPrimariesKey, kCVImageBufferColorPrimaries_ITU_R_709_2),
                (kCVImageBufferTransferFunctionKey, kCVImageBufferTransferFunction_ITU_R_709_2),
            ] {
                buffer.set_attachment(key, value, CVAttachmentMode::ShouldPropagate);
            }
        }
        Ok(Picture(buffer))
    }
}

/// Says once that something ended, from whichever thread hears of it first.
pub(crate) struct Tell(Mutex<Option<Ending>>);

impl Tell {
    pub(crate) fn new() -> (Arc<Self>, Ended) {
        let (tell, ended) = tokio::sync::oneshot::channel();
        (Arc::new(Self(Mutex::new(Some(tell)))), ended)
    }

    pub(crate) fn say(&self, how: Option<anyhow::Error>) {
        if let Some(tell) = self.0.lock().unwrap().take() {
            let _ = tell.send(how);
        }
    }
}

/// What a captured picture is given to, besides the call: the app's own preview.
pub type Preview = Arc<dyn Fn(&Picture) + Send + Sync>;

/// Sends pictures on, and the last one again while nothing changes: macOS gives no new frames of
/// a still screen, and someone who joins then would see nothing.
pub(crate) struct Sender {
    feed: Arc<VideoFeed>,
    preview: Option<Preview>,
    last: Mutex<Option<(Picture, Instant)>>,
    /// Of a camera: what brightens a dark room.
    light: Option<Mutex<(LowLight, PicturePool)>>,
}

const STILL: Duration = Duration::from_millis(250);

impl Sender {
    /// Of a screen, unless there is a pool for a camera's brightened pictures.
    pub(crate) fn new(
        feed: Arc<VideoFeed>,
        preview: Option<Preview>,
        camera: Option<(PicturePool, bool)>,
    ) -> Arc<Self> {
        let screen = camera.is_none();
        let light = camera
            .filter(|(_, brighten)| *brighten)
            .map(|(pool, _)| Mutex::new((LowLight::default(), pool)));
        let sender = Arc::new(Self { feed, preview, last: Mutex::new(None), light });
        if screen {
            let weak = Arc::downgrade(&sender);
            std::thread::spawn(move || Self::repeat(&weak));
        }
        sender
    }

    fn repeat(sender: &Weak<Self>) {
        while let Some(sender) = sender.upgrade() {
            let mut last = sender.last.lock().unwrap();
            if let Some((picture, at)) = last.as_mut()
                && at.elapsed() >= STILL
            {
                *at = Instant::now();
                sender.feed.push(picture.to_native(), crate::now_us());
            }
            drop(last);
            drop(sender);
            std::thread::sleep(STILL / 5);
        }
    }

    pub(crate) fn sample(&self, sample: &CMSampleBuffer) {
        // SAFETY: a live sample buffer. One that says only "nothing new" has no picture.
        let Some(image) = (unsafe { sample.image_buffer() }) else { return };
        let mut picture = Picture(image);
        if let Some(light) = &self.light {
            let (eye, pool) = &mut *light.lock().unwrap();
            if let Some(brighter) = brighten(&picture, eye, pool) {
                picture = brighter;
            }
        }
        if let Some(preview) = &self.preview {
            preview(&picture);
        }
        let mut last = self.last.lock().unwrap();
        self.feed.push(picture.to_native(), captured_us(sample));
        *last = Some((picture, Instant::now()));
    }
}

/// A brighter picture, if this one is dark.
fn brighten(picture: &Picture, eye: &mut LowLight, pool: &PicturePool) -> Option<Picture> {
    if picture.size() != (pool.width, pool.height) || picture.is_full_range() {
        return None;
    }
    let brighter = picture.with_planes(|from| {
        let curve = eye.look(from)?;
        Some(pool.draw(|luma, chroma| curve.draw(from, luma, chroma)))
    })??;
    brighter.inspect_err(|e| log::error!("brightening: {e:#}")).ok()
}

/// When a sample was captured, in wall-clock time: it is stamped with the Mac's own clock.
fn captured_us(sample: &CMSampleBuffer) -> u64 {
    // SAFETY: a live sample buffer, and the clock always exists.
    let ago = unsafe {
        let now = CMClock::host_time_clock().time();
        now.subtract(sample.presentation_time_stamp()).seconds()
    };
    let ago = if (0.0..1.0).contains(&ago) { ago } else { 0.0 };
    crate::now_us() - (ago * 1e6) as u64
}

define_class!(
    // SAFETY: NSObject may be subclassed freely, and this has no Drop of its own.
    #[unsafe(super(NSObject))]
    #[ivars = Seeing]
    struct Seen;

    // SAFETY: nothing to uphold.
    unsafe impl NSObjectProtocol for Seen {}

    // SAFETY: the method has the signature the protocol gives it.
    unsafe impl AVCaptureVideoDataOutputSampleBufferDelegate for Seen {
        #[unsafe(method(captureOutput:didOutputSampleBuffer:fromConnection:))]
        fn camera(&self, _: &AVCaptureOutput, sample: &CMSampleBuffer, from: &AVCaptureConnection) {
            self.ivars().sender.sample(sample);
            #[cfg(target_os = "ios")]
            self.ivars().held.upright(from);
            #[cfg(not(target_os = "ios"))]
            let _ = from;
        }
    }
);

struct Seeing {
    sender: Arc<Sender>,
    #[cfg(target_os = "ios")]
    held: Held,
}

impl Seen {
    fn new(seeing: Seeing) -> Retained<Self> {
        let this = Self::alloc().set_ivars(seeing);
        // SAFETY: NSObject's init.
        unsafe { msg_send![super(this), init] }
    }
}

/// Holds an Objective-C object that may be used from any thread.
pub(crate) struct AnyThreadBox<T>(pub T);
// SAFETY: used only for ScreenCaptureKit's and AVFoundation's objects, which Apple allows to be
// used from any thread, one at a time.
unsafe impl<T> Send for AnyThreadBox<T> {}

#[cfg(target_os = "macos")]
const SETTINGS: &str = "System Settings";
#[cfg(not(target_os = "macos"))]
const SETTINGS: &str = "Settings";

pub(crate) const ANSWER: Duration = Duration::from_secs(60);

impl Use {
    fn media(self) -> Option<&'static AVMediaType> {
        // SAFETY: constants of AVFoundation.
        unsafe {
            match self {
                Self::Microphone => AVMediaTypeAudio,
                Self::Camera => AVMediaTypeVideo,
            }
        }
    }
}

impl May {
    /// Asks nobody anything.
    pub fn now(what: Use) -> Self {
        let Some(media) = what.media() else { return Self::No };
        // SAFETY: asked for a plain value.
        match unsafe { AVCaptureDevice::authorizationStatusForMediaType(media) } {
            AVAuthorizationStatus::Authorized => Self::Yes,
            AVAuthorizationStatus::NotDetermined => Self::Unasked,
            _ => Self::No,
        }
    }

    /// Whether we may. The user is asked the first time. Blocks until they have answered.
    pub fn ask(what: Use) -> bool {
        let Some(media) = what.media() else { return false };
        let (tx, rx) = mpsc::channel();
        let block = RcBlock::new(move |yes: objc2::runtime::Bool| {
            let _ = tx.send(yes.as_bool());
        });
        // SAFETY: the block takes what the method gives it.
        unsafe { AVCaptureDevice::requestAccessForMediaType_completionHandler(media, &block) };
        rx.recv_timeout(ANSWER).unwrap_or(false)
    }

    /// Opens the system's settings where the user can change it.
    #[cfg(target_os = "macos")]
    pub fn settings(what: Use) -> Result<()> {
        let place = match what {
            Use::Microphone => "Privacy_Microphone",
            Use::Camera => "Privacy_Camera",
        };
        let page = "x-apple.systempreferences:com.apple.settings.PrivacySecurity.extension";
        let done =
            std::process::Command::new("/usr/bin/open").arg(format!("{page}?{place}")).status();
        ensure!(done?.success(), "macOS does not open them");
        Ok(())
    }

    /// Opens the app's own page in the phone's settings.
    #[cfg(target_os = "ios")]
    pub fn settings(_: Use) -> Result<()> {
        DispatchQueue::main().exec_async(|| {
            // SAFETY: on the main thread, with the methods as UIKit's headers have them.
            unsafe {
                let Some(app) = objc2::runtime::AnyClass::get(c"UIApplication") else { return };
                let app: Retained<AnyObject> = msg_send![app, sharedApplication];
                // `UIApplicationOpenSettingsURLString`.
                let page =
                    objc2_foundation::NSURL::URLWithString(&NSString::from_str("app-settings:"));
                let with = NSDictionary::<NSString, AnyObject>::new();
                let nothing: Option<&block2::DynBlock<dyn Fn(objc2::runtime::Bool)>> = None;
                let () = msg_send![
                    &*app,
                    openURL: page.as_deref(),
                    options: &*with,
                    completionHandler: nothing,
                ];
            }
        });
        Ok(())
    }
}

/// How to use a camera.
#[derive(Clone, Copy, Debug)]
pub struct CameraOptions {
    /// Exactly this size, or the largest 16:9 up to 1920×1080.
    pub size: Option<(u32, u32)>,
    /// How few pictures a second it may give in the dark. Fewer are brighter, and sharper too: a
    /// MacBook's camera wipes detail away with the noise when it has only 1/30 s of light.
    pub slowest: i32,
    /// Whether to brighten what is still dark.
    pub brighten: bool,
}

impl Default for CameraOptions {
    fn default() -> Self {
        Self { size: None, slowest: 15, brighten: true }
    }
}

/// A camera, the picture it gives, and what macOS calls it.
pub struct Camera {
    options: CameraOptions,
    device: AnyThreadBox<Retained<AVCaptureDevice>>,
    format: AnyThreadBox<Retained<AVCaptureDeviceFormat>>,
    pub width: u32,
    pub height: u32,
    pub name: String,
    /// What macOS knows it by, also after a restart.
    pub id: String,
}

/// The camera being captured. Dropping it stops that.
pub struct CameraCapture {
    pub(crate) session: AnyThreadBox<Retained<AVCaptureSession>>,
    _output: AnyThreadBox<Retained<Seen>>,
}

const CAMERA_FPS: i32 = 30;
/// A phone's camera lies on its side while the phone is held upright.
const UPRIGHT: bool = cfg!(target_os = "ios");
const QUARTER_TURN: f64 = 90.0;

/// How somebody holds the phone.
#[cfg(target_os = "ios")]
struct Held(Retained<AVCaptureDeviceRotationCoordinator>);

#[cfg(target_os = "ios")]
impl Held {
    fn new(camera: &AVCaptureDevice) -> Self {
        let no_layer: Option<&AnyObject> = None;
        // SAFETY: the initialiser as Apple's header has it. The layer is for a preview of theirs.
        Self(unsafe {
            msg_send![
                AVCaptureDeviceRotationCoordinator::alloc(),
                initWithDevice: camera,
                previewLayer: no_layer,
            ]
        })
    }

    /// Has the next pictures stand upright, if the phone has been turned.
    fn upright(&self, connection: &AVCaptureConnection) {
        // SAFETY: plain values of live objects; the connection takes only angles it supports.
        unsafe {
            let angle = self.0.videoRotationAngleForHorizonLevelCapture();
            if angle != connection.videoRotationAngle()
                && connection.isVideoRotationAngleSupported(angle)
            {
                connection.setVideoRotationAngle(angle);
            }
        }
    }
}

impl Camera {
    /// The default camera. macOS asks the user the first time, and may refuse. Blocks.
    pub fn main(options: CameraOptions) -> Result<Self> {
        Self::of(None, options)
    }

    /// The camera with this [`Camera::id`], or the default one when that is not connected.
    pub fn of(id: Option<&str>, options: CameraOptions) -> Result<Self> {
        // SAFETY: a constant of AVFoundation.
        let video = unsafe { AVMediaTypeVideo }.ok_or_else(|| anyhow!("no camera support"))?;
        if !May::ask(Use::Camera) {
            bail!("the camera is not allowed: {SETTINGS} › Privacy & Security › Camera");
        }
        // SAFETY: live objects, asked for plain values.
        unsafe {
            #[cfg(target_os = "macos")]
            let device = AVCaptureDevice::defaultDeviceWithMediaType(video);
            // The one that looks at whoever holds the phone.
            #[cfg(not(target_os = "macos"))]
            let device = AVCaptureDevice::defaultDeviceWithDeviceType_mediaType_position(
                AVCaptureDeviceTypeBuiltInWideAngleCamera,
                Some(video),
                AVCaptureDevicePosition::Front,
            );
            let chosen =
                id.and_then(|id| AVCaptureDevice::deviceWithUniqueID(&NSString::from_str(id)));
            let device = chosen.or(device).ok_or_else(|| anyhow!("there is no camera"))?;
            let mut best: Option<(Retained<AVCaptureDeviceFormat>, (i32, i32), f64)> = None;
            for format in device.formats() {
                let size = CMVideoFormatDescriptionGetDimensions(&format.formatDescription());
                let (w, h) = (size.width, size.height);
                let Some(fastest) = frame_rates(&format).map(|r| r.maxFrameRate()) else {
                    continue;
                };
                let fits = match options.size {
                    Some(size) => size == (w as u32, h as u32),
                    None => w * 9 == h * 16 && w <= 1920,
                };
                if !fits || fastest < f64::from(CAMERA_FPS) - 0.1 {
                    continue;
                }
                // Among equals the one made for 30 a second, not for more: it sees better.
                let better = best
                    .as_ref()
                    .is_none_or(|(_, (bw, _), bf)| w > *bw || w == *bw && fastest < *bf);
                if better {
                    best = Some((format, (w, h), fastest));
                }
            }
            let name = device.localizedName().to_string();
            let Some((format, (w, h), _)) = best else {
                bail!("{name} has no picture of that size")
            };
            // Below, a phone's pictures are turned.
            let (w, h) = if UPRIGHT { (h, w) } else { (w, h) };
            Ok(Self {
                options,
                id: device.uniqueID().to_string(),
                device: AnyThreadBox(device),
                format: AnyThreadBox(format),
                width: w as u32,
                height: h as u32,
                name,
            })
        }
    }

    /// Starts capturing. Blocks until the camera runs.
    pub fn capture(&self, feed: Arc<VideoFeed>, preview: Option<Preview>) -> Result<CameraCapture> {
        let capture = self.prepare(feed, preview)?;
        self.start(&capture, || true)?;
        Ok(capture)
    }

    /// All of it but [`Camera::start`], so that somebody can listen for what goes wrong there.
    pub(crate) fn prepare(
        &self,
        feed: Arc<VideoFeed>,
        preview: Option<Preview>,
    ) -> Result<CameraCapture> {
        let output = {
            let pool = PicturePool::new(self.width as usize, self.height as usize)?;
            Seen::new(Seeing {
                sender: Sender::new(feed, preview, Some((pool, self.options.brighten))),
                #[cfg(target_os = "ios")]
                held: Held::new(&self.device.0),
            })
        };
        let queue = DispatchQueue::new("spjallapp.camera", None);
        let device = &self.device.0;
        // SAFETY: live objects, used from this thread alone until the session runs.
        let session = unsafe {
            let input = AVCaptureDeviceInput::deviceInputWithDevice_error(device)
                .map_err(|e| anyhow!("{}", e.localizedDescription()))?;
            let data = AVCaptureVideoDataOutput::new();
            let format = NSNumber::new_u32(kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange);
            // CFString and NSString are the same object.
            let key = &*ptr::from_ref(kCVPixelBufferPixelFormatTypeKey).cast::<NSString>();
            let settings = NSDictionary::<NSString, AnyObject>::from_slices(&[key], &[&*format]);
            data.setVideoSettings(Some(&settings));
            data.setAlwaysDiscardsLateVideoFrames(true);
            data.setSampleBufferDelegate_queue(
                Some(ProtocolObject::from_ref(&*output)),
                Some(&queue),
            );
            let session = AVCaptureSession::new();
            if !session.canAddInput(&input) || !session.canAddOutput(&data) {
                bail!("{} cannot be used now", self.name);
            }
            session.addInput(&input);
            session.addOutput(&data);
            if UPRIGHT
                && let Some(video) = AVMediaTypeVideo
                && let Some(connection) = data.connectionWithMediaType(video)
                && connection.isVideoRotationAngleSupported(QUARTER_TURN)
            {
                connection.setVideoRotationAngle(QUARTER_TURN);
            }
            session
        };
        Ok(CameraCapture { session: AnyThreadBox(session), _output: AnyThreadBox(output) })
    }

    /// Blocks until the camera runs. It stays off when it `may` not by then.
    pub(crate) fn start(&self, capture: &CameraCapture, may: impl Fn() -> bool) -> Result<()> {
        let device = &self.device.0;
        // SAFETY: live objects. The frame durations are within what the format has, as AVFoundation
        // asks.
        unsafe {
            // A session sets the camera up its own way when it starts, unless it is locked then.
            device.lockForConfiguration().map_err(|e| anyhow!("{}", e.localizedDescription()))?;
            device.setActiveFormat(&self.format.0);
            if let Some(rates) = frame_rates(&self.format.0) {
                device.setActiveVideoMinFrameDuration(
                    match rates.maxFrameRate() > f64::from(CAMERA_FPS) {
                        true => CMTime::new(1, CAMERA_FPS),
                        false => rates.minFrameDuration(),
                    },
                );
                device.setActiveVideoMaxFrameDuration(
                    match rates.minFrameRate() < f64::from(self.options.slowest) {
                        true => CMTime::new(1, self.options.slowest),
                        false => rates.maxFrameDuration(),
                    },
                );
            }
            let on = may();
            if on {
                capture.session.0.startRunning();
            }
            device.unlockForConfiguration();
            ensure!(on, "it was turned off while it was opened");
        }
        Ok(())
    }
}

/// The fastest of a format's ranges of frame rates.
///
/// # Safety
///
/// `format` must be of a camera that this process may use.
unsafe fn frame_rates(format: &AVCaptureDeviceFormat) -> Option<Retained<AVFrameRateRange>> {
    // SAFETY: plain values of live objects.
    unsafe {
        let ranges = format.videoSupportedFrameRateRanges();
        ranges.iter().max_by(|a, b| a.maxFrameRate().total_cmp(&b.maxFrameRate()))
    }
}

impl Drop for CameraCapture {
    fn drop(&mut self) {
        // SAFETY: a live session.
        unsafe { self.session.0.stopRunning() };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dark_picture_comes_out_brighter_and_quickly() {
        let (w, h) = (1920, 1080);
        let pool = PicturePool::new(w, h).unwrap();
        let mut eye = LowLight::default();
        let dark = pool.picture(&vec![40; w * h], &vec![120; w * h / 2]).unwrap();
        let start = Instant::now();
        let mut brighter = None;
        for _ in 0..30 {
            brighter = brighten(&dark, &mut eye, &pool);
        }
        let each = start.elapsed() / 30;
        let luma = brighter.unwrap().with_luma(|luma, stride| luma[500 * stride + 900]).unwrap();
        assert!(luma > 80, "{luma}");
        println!("{each:?} a picture");
        assert!(cfg!(debug_assertions) || each < Duration::from_millis(12), "{each:?}");

        let lit = pool.picture(&vec![130; w * h], &vec![120; w * h / 2]).unwrap();
        assert!(brighten(&lit, &mut LowLight::default(), &pool).is_none());
    }
}
