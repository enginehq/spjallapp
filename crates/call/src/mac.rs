//! The Mac's screen and camera, handed to the encoder as the pixel buffers macOS captured them in.
//! No pixel is copied or touched by the CPU, but for a camera's in a dark room.

use std::ffi::c_void;
use std::ptr::{self, NonNull};
use std::sync::{Arc, Mutex, Weak, mpsc};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use block2::RcBlock;
use dispatch2::DispatchQueue;
use livekit::webrtc::video_frame::native::NativeBuffer;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, DefinedClass, define_class, msg_send};
use objc2_av_foundation::*;
use objc2_core_foundation::{CFDictionary, CFNumber, CFRetained, CFString, CFType, kCFBooleanTrue};
use objc2_core_graphics::kCGColorSpaceSRGB;
use objc2_core_media::{
    CMClock, CMSampleBuffer, CMTime, CMVideoFormatDescriptionGetDimensions,
};
use objc2_core_video::*;
use objc2_foundation::{NSArray, NSDictionary, NSError, NSNumber, NSString};
use objc2_screen_capture_kit::*;

use crate::low_light::{LowLight, Planes};
use crate::publish::VideoFeed;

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
            for (to, row) in to_chroma.chunks_mut(chroma_stride).zip(chroma.chunks_exact(self.width)) {
                to[..self.width].copy_from_slice(row);
            }
        })
    }

    /// A new picture that `draw` fills: luma, then chroma, each with the bytes from one row to the
    /// next.
    fn draw(&self, draw: impl FnOnce((&mut [u8], usize), (&mut [u8], usize))) -> Result<Picture> {
        let mut raw = ptr::null_mut();
        // SAFETY: a live pool.
        let status =
            unsafe { CVPixelBufferPool::create_pixel_buffer(None, &self.pool, NonNull::from(&mut raw)) };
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

/// What a captured picture is given to, besides the call: the app's own preview.
pub type Preview = Arc<dyn Fn(&Picture) + Send + Sync>;

/// Sends pictures on, and the last one again while nothing changes: macOS gives no new frames of
/// a still screen, and someone who joins then would see nothing.
struct Sender {
    feed: Arc<VideoFeed>,
    preview: Option<Preview>,
    last: Mutex<Option<(Picture, Instant)>>,
    /// Of a camera: what brightens a dark room.
    light: Option<Mutex<(LowLight, PicturePool)>>,
}

const STILL: Duration = Duration::from_millis(250);

impl Sender {
    /// Of a screen, unless there is a pool for a camera's brightened pictures.
    fn new(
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

    fn sample(&self, sample: &CMSampleBuffer) {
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
    #[ivars = Arc<Sender>]
    struct Output;

    // SAFETY: nothing to uphold.
    unsafe impl NSObjectProtocol for Output {}

    // SAFETY: the method has the signature the protocol gives it.
    unsafe impl SCStreamOutput for Output {
        #[unsafe(method(stream:didOutputSampleBuffer:ofType:))]
        fn screen(&self, _: &SCStream, sample: &CMSampleBuffer, kind: SCStreamOutputType) {
            if kind == SCStreamOutputType::Screen {
                self.ivars().sample(sample);
            }
        }
    }

    // SAFETY: the method has the signature the protocol gives it.
    unsafe impl AVCaptureVideoDataOutputSampleBufferDelegate for Output {
        #[unsafe(method(captureOutput:didOutputSampleBuffer:fromConnection:))]
        fn camera(&self, _: &AVCaptureOutput, sample: &CMSampleBuffer, _: &AVCaptureConnection) {
            self.ivars().sample(sample);
        }
    }
);

impl Output {
    fn new(sender: Arc<Sender>) -> Retained<Self> {
        let this = Self::alloc().set_ivars(sender);
        // SAFETY: NSObject's init.
        unsafe { msg_send![super(this), init] }
    }
}

/// Holds an Objective-C object that may be used from any thread.
struct AnyThreadBox<T>(T);
// SAFETY: used only for ScreenCaptureKit's and AVFoundation's objects, which Apple allows to be
// used from any thread, one at a time.
unsafe impl<T> Send for AnyThreadBox<T> {}

fn told(error: *mut NSError) -> Result<()> {
    // SAFETY: null or a live error.
    match unsafe { error.as_ref() } {
        Some(e) => Err(anyhow!("{}", e.localizedDescription())),
        None => Ok(()),
    }
}

const ANSWER: Duration = Duration::from_secs(60);

/// The main display being captured. Dropping it stops that.
pub struct ScreenCapture {
    stream: AnyThreadBox<Retained<SCStream>>,
    _output: AnyThreadBox<Retained<Output>>,
}

/// A display that can be shared, and its size in pixels.
pub struct Display {
    display: AnyThreadBox<Retained<SCDisplay>>,
    pub width: u32,
    pub height: u32,
}

impl Display {
    /// The main display. macOS asks the user the first time, and may refuse. Blocks.
    pub fn main() -> Result<Self> {
        let (tx, rx) = mpsc::channel();
        let block = RcBlock::new(move |content: *mut SCShareableContent, error: *mut NSError| {
            // SAFETY: null or live objects.
            let found = told(error).and_then(|()| unsafe {
                let content = content.as_ref().ok_or_else(|| anyhow!("no displays"))?;
                content.displays().firstObject().ok_or_else(|| anyhow!("no displays"))
            });
            let _ = tx.send(found.map(AnyThreadBox));
        });
        // SAFETY: the block takes what the method gives it.
        unsafe { SCShareableContent::getShareableContentWithCompletionHandler(&block) };
        let display = rx.recv_timeout(ANSWER).map_err(|_| anyhow!("macOS did not answer"))??;
        // SAFETY: live objects, asked for plain values.
        let (width, height) = unsafe {
            let filter = SCContentFilter::initWithDisplay_excludingWindows(
                SCContentFilter::alloc(),
                &display.0,
                &NSArray::new(),
            );
            let (size, scale) = (filter.contentRect().size, f64::from(filter.pointPixelScale()));
            // Encoders want even sizes.
            ((size.width * scale) as u32 & !1, (size.height * scale) as u32 & !1)
        };
        Ok(Self { display, width, height })
    }

    /// The size to send it at: its own, or smaller with the longest side no longer than `longest`.
    pub fn fit(&self, longest: u32) -> (u32, u32) {
        let side = self.width.max(self.height);
        if side <= longest {
            return (self.width, self.height);
        }
        ((self.width * longest / side) & !1, (self.height * longest / side) & !1)
    }

    /// Starts capturing at `size`. Blocks until macOS has started.
    pub fn capture(
        &self,
        (width, height): (u32, u32),
        fps: i32,
        feed: Arc<VideoFeed>,
        preview: Option<Preview>,
    ) -> Result<ScreenCapture> {
        let output = Output::new(Sender::new(feed, preview, None));
        let queue = DispatchQueue::new("spjalla.screen", None);
        // SAFETY: live objects, given what the bindings ask for; the strings are constants.
        let stream = unsafe {
            let filter = SCContentFilter::initWithDisplay_excludingWindows(
                SCContentFilter::alloc(),
                &self.display.0,
                &NSArray::new(),
            );
            let config = SCStreamConfiguration::new();
            config.setWidth(width as usize);
            config.setHeight(height as usize);
            config.setMinimumFrameInterval(CMTime::new(1, fps));
            config.setPixelFormat(kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange);
            // Whatever the display's own colours are; the receiver takes a screen's to be these.
            config.setColorSpaceName(kCGColorSpaceSRGB);
            config.setColorMatrix(kCVImageBufferYCbCrMatrix_ITU_R_709_2);
            config.setShowsCursor(true);
            // The encoder and the preview hold a few pictures at a time.
            config.setQueueDepth(6);
            let stream = SCStream::initWithFilter_configuration_delegate(
                SCStream::alloc(),
                &filter,
                &config,
                None,
            );
            stream
                .addStreamOutput_type_sampleHandlerQueue_error(
                    ProtocolObject::from_ref(&*output),
                    SCStreamOutputType::Screen,
                    Some(&queue),
                )
                .map_err(|e| anyhow!("{}", e.localizedDescription()))?;
            stream
        };
        let (tx, rx) = mpsc::channel();
        let block = RcBlock::new(move |error: *mut NSError| {
            let _ = tx.send(told(error));
        });
        // SAFETY: the block takes what the method gives it.
        unsafe { stream.startCaptureWithCompletionHandler(Some(&block)) };
        rx.recv_timeout(ANSWER).map_err(|_| anyhow!("macOS did not start the capture"))??;
        Ok(ScreenCapture { stream: AnyThreadBox(stream), _output: AnyThreadBox(output) })
    }
}

impl Drop for ScreenCapture {
    fn drop(&mut self) {
        // SAFETY: a live stream; nobody waits for it to have stopped.
        unsafe { self.stream.0.stopCaptureWithCompletionHandler(None) };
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
}

/// The camera being captured. Dropping it stops that.
pub struct CameraCapture {
    session: AnyThreadBox<Retained<AVCaptureSession>>,
    _output: AnyThreadBox<Retained<Output>>,
}

const CAMERA_FPS: i32 = 30;

impl Camera {
    /// The default camera. macOS asks the user the first time, and may refuse. Blocks.
    pub fn main(options: CameraOptions) -> Result<Self> {
        // SAFETY: a constant of AVFoundation.
        let video = unsafe { AVMediaTypeVideo }.ok_or_else(|| anyhow!("no camera support"))?;
        let (tx, rx) = mpsc::channel();
        let block = RcBlock::new(move |yes: objc2::runtime::Bool| {
            let _ = tx.send(yes.as_bool());
        });
        // SAFETY: the block takes what the method gives it.
        unsafe { AVCaptureDevice::requestAccessForMediaType_completionHandler(video, &block) };
        if !rx.recv_timeout(ANSWER).unwrap_or(false) {
            bail!("the camera is not allowed: System Settings › Privacy & Security › Camera");
        }
        // SAFETY: live objects, asked for plain values.
        unsafe {
            let device = AVCaptureDevice::defaultDeviceWithMediaType(video)
                .ok_or_else(|| anyhow!("this Mac has no camera"))?;
            let mut best: Option<(Retained<AVCaptureDeviceFormat>, (i32, i32), f64)> = None;
            for format in device.formats() {
                let size = CMVideoFormatDescriptionGetDimensions(&format.formatDescription());
                let (w, h) = (size.width, size.height);
                let Some(fastest) = frame_rates(&format).map(|r| r.maxFrameRate()) else { continue };
                let fits = match options.size {
                    Some(size) => size == (w as u32, h as u32),
                    None => w * 9 == h * 16 && w <= 1920,
                };
                if !fits || fastest < f64::from(CAMERA_FPS) - 0.1 {
                    continue;
                }
                // Among equals the one made for 30 a second, not for more: it sees better.
                let better = best.as_ref().is_none_or(|(_, (bw, _), bf)| {
                    w > *bw || w == *bw && fastest < *bf
                });
                if better {
                    best = Some((format, (w, h), fastest));
                }
            }
            let name = device.localizedName().to_string();
            let Some((format, (w, h), _)) = best else { bail!("{name} has no picture of that size") };
            Ok(Self {
                options,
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
        let output = {
            let pool = PicturePool::new(self.width as usize, self.height as usize)?;
            Output::new(Sender::new(feed, preview, Some((pool, self.options.brighten))))
        };
        let queue = DispatchQueue::new("spjalla.camera", None);
        let device = &self.device.0;
        // SAFETY: live objects, used from this thread alone until the session runs. The frame
        // durations are within what the format has, as AVFoundation asks.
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
            session.startRunning();
            device.unlockForConfiguration();
            session
        };
        Ok(CameraCapture { session: AnyThreadBox(session), _output: AnyThreadBox(output) })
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
