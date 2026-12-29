//! The Mac's screen, handed to the encoder as the pixel buffers macOS captured it in. No pixel is
//! copied or touched by the CPU. The camera is as on an iPhone.

use std::ptr::NonNull;
use std::sync::{Arc, mpsc};

use anyhow::{Context, Result, anyhow};
use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, DefinedClass, define_class, msg_send};
use objc2_av_foundation::*;
use objc2_core_graphics::kCGColorSpaceSRGB;
use objc2_core_media::{CMSampleBuffer, CMTime};
use objc2_core_video::{
    kCVImageBufferYCbCrMatrix_ITU_R_709_2, kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
};
use objc2_foundation::{NSArray, NSError, NSNotification, NSNotificationCenter};
use objc2_screen_capture_kit::*;

pub use crate::apple::*;
use crate::publish::{VideoFeed, VideoKind};
use crate::{Ended, Wanted};

define_class!(
    // SAFETY: NSObject may be subclassed freely, and this has no Drop of its own.
    #[unsafe(super(NSObject))]
    #[ivars = (Arc<Sender>, Arc<Tell>)]
    struct Screen;

    // SAFETY: nothing to uphold.
    unsafe impl NSObjectProtocol for Screen {}

    // SAFETY: the method has the signature the protocol gives it.
    unsafe impl SCStreamOutput for Screen {
        #[unsafe(method(stream:didOutputSampleBuffer:ofType:))]
        fn screen(&self, _: &SCStream, sample: &CMSampleBuffer, kind: SCStreamOutputType) {
            if kind == SCStreamOutputType::Screen {
                self.ivars().0.sample(sample);
            }
        }
    }

    // SAFETY: as above.
    unsafe impl SCStreamDelegate for Screen {
        /// Not when we stop it ourselves.
        #[unsafe(method(stream:didStopWithError:))]
        fn stopped(&self, _: &SCStream, error: &NSError) {
            // From the menu bar, or the window that says that the screen is shared.
            let by_user = error.code() == SCStreamErrorCode::UserStopped.0;
            let error = (!by_user).then(|| anyhow!("{}", error.localizedDescription()));
            self.ivars().1.say(error);
        }
    }
);

impl Screen {
    fn new(sender: Arc<Sender>, tell: Arc<Tell>) -> Retained<Self> {
        let this = Self::alloc().set_ivars((sender, tell));
        // SAFETY: NSObject's init.
        unsafe { msg_send![super(this), init] }
    }
}

/// Shares the main display, with the longest side made no longer than `longest`. Blocks until it
/// has begun, or is not `wanted` any more.
pub fn screen(longest: u32, wanted: &Wanted) -> Result<(Arc<VideoFeed>, ScreenCapture, Ended)> {
    let display = Display::find(wanted)
        .context("allow it in System Settings › Privacy & Security › Screen Recording")?;
    let size = display.fit(longest);
    let feed = Arc::new(VideoFeed::new(size.0, size.1, VideoKind::Screen));
    let (capture, ended) = display.start(size, 60, feed.clone(), None, wanted)?;
    Ok((feed, capture, ended))
}

/// The cameras there are, by id and name. The user is not asked anything for that.
pub fn cameras() -> Vec<(String, String)> {
    // SAFETY: constants of AVFoundation, and live objects asked for plain values.
    unsafe {
        let Some(video) = AVMediaTypeVideo else { return Vec::new() };
        let kinds = NSArray::from_slice(&[
            AVCaptureDeviceTypeBuiltInWideAngleCamera,
            AVCaptureDeviceTypeExternal,
            // An iPhone that is near.
            AVCaptureDeviceTypeContinuityCamera,
        ]);
        let found =
            AVCaptureDeviceDiscoverySession::discoverySessionWithDeviceTypes_mediaType_position(
                &kinds,
                Some(video),
                AVCaptureDevicePosition::Unspecified,
            );
        let all = found.devices();
        all.iter()
            .map(|one| (one.uniqueID().to_string(), one.localizedName().to_string()))
            .collect()
    }
}

/// Starts the camera with this id, or the default one when that is not connected. macOS asks the
/// user the first time, and may refuse. Blocks until it runs. When it is not `wanted` any more by
/// the time the user has answered, it does not come on.
pub fn camera(id: Option<&str>, wanted: &Wanted) -> Result<(Arc<VideoFeed>, WatchedCamera, Ended)> {
    let camera = Camera::of(id, CameraOptions::default())?;
    wanted.check()?;
    let feed = Arc::new(VideoFeed::new(camera.width, camera.height, VideoKind::Camera));
    // Before it runs, so that nothing is missed.
    let (watching, ended) = Watching::new(camera.id.clone(), camera.name.clone());
    let capture = camera.prepare(feed.clone(), None)?;
    camera.start(&capture, || wanted.is())?;
    Ok((feed, WatchedCamera { _capture: capture, _watching: watching }, ended))
}

/// The camera being captured. Dropping it stops that.
pub struct WatchedCamera {
    _capture: CameraCapture,
    _watching: Watching,
}

/// Hears when a camera is unplugged, or an iPhone that was one goes away.
struct Watching(AnyThreadBox<Retained<ProtocolObject<dyn NSObjectProtocol>>>);

impl Watching {
    fn new(id: String, name: String) -> (Self, Ended) {
        let (tell, ended) = Tell::new();
        let gone = RcBlock::new(move |news: NonNull<NSNotification>| {
            // SAFETY: a live notification, which is about a device.
            let about = unsafe { news.as_ref() }.object();
            let device = about.and_then(|about| about.downcast::<AVCaptureDevice>().ok());
            // SAFETY: a live object, asked for a plain value.
            if device.is_some_and(|device| unsafe { device.uniqueID() }.to_string() == id) {
                tell.say(Some(anyhow!("{name} was unplugged")));
            }
        });
        // SAFETY: a constant of AVFoundation; the block takes what it is given, on any thread.
        let observer = unsafe {
            NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
                Some(AVCaptureDeviceWasDisconnectedNotification),
                None,
                None,
                &gone,
            )
        };
        (Self(AnyThreadBox(observer)), ended)
    }
}

impl Drop for Watching {
    fn drop(&mut self) {
        // SAFETY: what `addObserver…` returned, and nothing else.
        unsafe { NSNotificationCenter::defaultCenter().removeObserver((*self.0.0).as_ref()) };
    }
}

/// The main display being captured. Dropping it stops that.
pub struct ScreenCapture {
    stream: AnyThreadBox<Retained<SCStream>>,
    _output: AnyThreadBox<Retained<Screen>>,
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
        Self::find(&Wanted::default())
    }

    fn find(wanted: &Wanted) -> Result<Self> {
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
        let display = wanted.wait(&rx, ANSWER)?.context("macOS did not answer")??;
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
    ) -> Result<(ScreenCapture, Ended)> {
        self.start((width, height), fps, feed, preview, &Wanted::default())
    }

    fn start(
        &self,
        (width, height): (u32, u32),
        fps: i32,
        feed: Arc<VideoFeed>,
        preview: Option<Preview>,
        wanted: &Wanted,
    ) -> Result<(ScreenCapture, Ended)> {
        wanted.check()?;
        let (tell, ended) = Tell::new();
        let output = Screen::new(Sender::new(feed, preview, None), tell);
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
                Some(ProtocolObject::from_ref(&*output)),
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
        // Dropped without its having started, it does not start later either.
        let capture = ScreenCapture { stream: AnyThreadBox(stream), _output: AnyThreadBox(output) };
        wanted.wait(&rx, ANSWER)?.context("macOS did not start the capture")??;
        Ok((capture, ended))
    }
}

impl Drop for ScreenCapture {
    fn drop(&mut self) {
        // SAFETY: a live stream; nobody waits for it to have stopped.
        unsafe { self.stream.0.stopCaptureWithCompletionHandler(None) };
    }
}

fn told(error: *mut NSError) -> Result<()> {
    // SAFETY: null or a live error.
    match unsafe { error.as_ref() } {
        Some(e) => Err(anyhow!("{}", e.localizedDescription())),
        None => Ok(()),
    }
}
