//! A Mac's screen, or some of its windows, handed to the encoder as the pixel buffers macOS captured
//! it in. No pixel is copied or touched by the CPU. The camera is as on an iPhone.
//!
//! What is shared is chosen in macOS's own picker. The app sees only that, so it needs no leave to
//! record the whole screen, which macOS would ask for again and again.

use std::ptr::NonNull;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchRetained, DispatchTime};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, DefinedClass, Message, define_class, msg_send};
use objc2_av_foundation::*;
use objc2_core_foundation::{CFDictionary, CGRect};
use objc2_core_graphics::{CGRectMakeWithDictionaryRepresentation, kCGColorSpaceSRGB};
use objc2_core_media::{CMSampleBuffer, CMTime};
use objc2_core_video::{
    kCVImageBufferYCbCrMatrix_ITU_R_709_2, kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
};
use objc2_foundation::{
    NSArray, NSDictionary, NSError, NSNotification, NSNotificationCenter, NSNumber, NSString,
};
use objc2_screen_capture_kit::*;

pub use crate::apple::*;
use crate::publish::{VideoFeed, VideoKind};
use crate::{Ended, NothingChosen, Wanted};

/// How long somebody may look for what to share.
const PICK: Duration = Duration::from_secs(600);
const FPS: i32 = 60;

define_class!(
    // SAFETY: NSObject may be subclassed freely, and this has no Drop of its own.
    #[unsafe(super(NSObject))]
    #[ivars = Seeing]
    struct Screen;

    // SAFETY: nothing to uphold.
    unsafe impl NSObjectProtocol for Screen {}

    // SAFETY: the method has the signature the protocol gives it.
    unsafe impl SCStreamOutput for Screen {
        #[unsafe(method(stream:didOutputSampleBuffer:ofType:))]
        fn screen(&self, stream: &SCStream, sample: &CMSampleBuffer, kind: SCStreamOutputType) {
            if kind == SCStreamOutputType::Screen {
                self.ivars().sender.sample(sample);
                if let Some(size) = size_of(sample) {
                    self.ivars().size.is(size, stream);
                }
            }
        }
    }

    // SAFETY: as above.
    unsafe impl SCStreamDelegate for Screen {
        /// Not when we stop it ourselves.
        #[unsafe(method(stream:didStopWithError:))]
        fn stopped(&self, _: &SCStream, error: &NSError) {
            // From the menu bar, or the window that says that the screen is shared; or they closed
            // the window that was shared.
            let by_user = [SCStreamErrorCode::UserStopped.0, SCStreamErrorCode::NoCaptureSource.0]
                .contains(&error.code());
            let error = (!by_user).then(|| anyhow!("{}", error.localizedDescription()));
            self.ivars().tell.say(error);
        }
    }
);

struct Seeing {
    sender: Arc<Sender>,
    tell: Arc<Tell>,
    size: Arc<Size>,
}

impl Screen {
    fn new(seeing: Seeing) -> Retained<Self> {
        let this = Self::alloc().set_ivars(seeing);
        // SAFETY: NSObject's init.
        unsafe { msg_send![super(this), init] }
    }
}

/// How large in pixels what is captured really is, whatever size it is captured at.
fn size_of(sample: &CMSampleBuffer) -> Option<(u32, u32)> {
    // SAFETY: a live sample. Its attachments are an array of dictionaries by strings, and those are
    // the same objects in both of Apple's libraries; the values are of the types that the header
    // gives for the keys.
    unsafe {
        let all = sample.sample_attachments_array(false)?;
        let all = &*std::ptr::from_ref(&*all).cast::<NSArray<NSDictionary<NSString, AnyObject>>>();
        let about = all.firstObject()?;
        let number = |key| Some(about.objectForKey(key)?.downcast::<NSNumber>().ok()?.as_f64());
        let points = number(SCStreamFrameInfoScaleFactor)?;
        let drawn = number(SCStreamFrameInfoContentScale)?;
        let place = about.objectForKey(SCStreamFrameInfoContentRect)?;
        let place = &*Retained::as_ptr(&place).cast::<CFDictionary>();
        let mut rect = CGRect::default();
        if !CGRectMakeWithDictionaryRepresentation(Some(place), &mut rect) || drawn <= 0.0 {
            return None;
        }
        let pixels = |side: f64| (side / drawn * points).round() as u32;
        Some((pixels(rect.size.width), pixels(rect.size.height)))
    }
}

/// Even sizes, as encoders want them, with the longest side no longer than `longest`.
fn fit((width, height): (u32, u32), longest: u32) -> (u32, u32) {
    let side = width.max(height).max(1);
    let to = side.min(longest);
    let fit = |one: u32| ((u64::from(one) * u64::from(to) / u64::from(side)) as u32 & !1).max(2);
    (fit(width), fit(height))
}

/// The size it is captured at. It follows when a window is made larger, or another is chosen: else
/// it would stand between black bars.
struct Size {
    longest: u32,
    fps: i32,
    queue: DispatchRetained<DispatchQueue>,
    is: Mutex<Sizes>,
}

struct Sizes {
    now: (u32, u32),
    newest: (u32, u32),
    /// It is looked at again in a moment. Somebody who pulls at a window's corner is not followed at
    /// every step: each new size begins with a large picture.
    soon: bool,
}

impl Size {
    fn is(self: &Arc<Self>, real: (u32, u32), stream: &SCStream) {
        const SOON: Duration = Duration::from_millis(250);
        let mut is = self.is.lock().unwrap();
        is.newest = fit(real, self.longest);
        if is.soon || !differs(is.now, is.newest) {
            return;
        }
        is.soon = true;
        let (size, stream) = (self.clone(), AnyThreadBox(stream.retain()));
        let then = DispatchTime::NOW.time(SOON.as_nanos() as i64);
        let _ = self.queue.after(then, move || size.follow(stream));
    }

    fn follow(&self, stream: AnyThreadBox<Retained<SCStream>>) {
        let mut is = self.is.lock().unwrap();
        is.soon = false;
        if !differs(is.now, is.newest) {
            return;
        }
        is.now = is.newest;
        let failed = RcBlock::new(|error: *mut NSError| {
            if let Err(error) = told(error) {
                log::warn!("the size of what is shared: {error:#}");
            }
        });
        // SAFETY: live objects; the block takes what the method gives it.
        unsafe {
            let config = config(is.now, self.fps);
            stream.0.updateConfiguration_completionHandler(&config, Some(&failed));
        }
    }
}

/// By more than what rounding does.
fn differs(a: (u32, u32), b: (u32, u32)) -> bool {
    a.0.abs_diff(b.0) > 4 || a.1.abs_diff(b.1) > 4
}

/// What macOS says of its picker.
struct Heard {
    first: mpsc::Sender<Result<AnyThreadBox<Retained<SCContentFilter>>>>,
    /// Once it runs. Something else may be chosen for it then, from the menu bar.
    stream: Mutex<Option<AnyThreadBox<Retained<SCStream>>>>,
}

define_class!(
    // SAFETY: NSObject may be subclassed freely, and this has no Drop of its own.
    #[unsafe(super(NSObject))]
    #[ivars = Heard]
    struct Picks;

    // SAFETY: nothing to uphold.
    unsafe impl NSObjectProtocol for Picks {}

    // SAFETY: the methods have the signatures the protocol gives them.
    unsafe impl SCContentSharingPickerObserver for Picks {
        #[unsafe(method(contentSharingPicker:didCancelForStream:))]
        fn cancelled(&self, _: &SCContentSharingPicker, _: Option<&SCStream>) {
            // Whoever only wanted something else keeps what is shared: nobody waits for this then.
            let _ = self.ivars().first.send(Err(NothingChosen.into()));
        }

        #[unsafe(method(contentSharingPicker:didUpdateWithFilter:forStream:))]
        fn chosen(&self, _: &SCContentSharingPicker, what: &SCContentFilter, _: Option<&SCStream>) {
            let Some(stream) = &*self.ivars().stream.lock().unwrap() else {
                let _ = self.ivars().first.send(Ok(AnyThreadBox(what.retain())));
                return;
            };
            let failed = RcBlock::new(|error: *mut NSError| {
                if let Err(error) = told(error) {
                    log::warn!("something else to share: {error:#}");
                }
            });
            // SAFETY: live objects; the block takes what the method gives it.
            unsafe { stream.0.updateContentFilter_completionHandler(what, Some(&failed)) };
        }

        #[unsafe(method(contentSharingPickerStartDidFailWithError:))]
        fn failed(&self, error: &NSError) {
            let error = anyhow!("{}", error.localizedDescription());
            let _ = self.ivars().first.send(Err(error));
        }
    }
);

/// macOS's picker, which is there for us until this is dropped: also in the menu bar, where what is
/// shared can be changed.
struct Picker(AnyThreadBox<Retained<Picks>>);

impl Picker {
    /// Shows it, and waits until something is chosen.
    fn ask(wanted: &Wanted) -> Result<(Self, Retained<SCContentFilter>)> {
        let (first, chosen) = mpsc::channel();
        let picks = Picks::alloc().set_ivars(Heard { first, stream: Mutex::new(None) });
        // SAFETY: NSObject's init.
        let picks: Retained<Picks> = unsafe { msg_send![super(picks), init] };
        let shown = AnyThreadBox(picks.clone());
        // One after the other: the last one may be on its way out still.
        DispatchQueue::main().exec_async(move || {
            let shown = shown;
            // SAFETY: on the main thread, with a live observer that is taken away again below.
            unsafe {
                let picker = SCContentSharingPicker::sharedPicker();
                picker.addObserver(ProtocolObject::from_ref(&*shown.0));
                picker.setMaximumStreamCount(Some(&NSNumber::new_i32(1)));
                picker.setActive(true);
                picker.present();
            }
        });
        let picker = Self(AnyThreadBox(picks));
        let chosen = wanted.wait(&chosen, PICK)?.unwrap_or_else(|| Err(NothingChosen.into()))?;
        Ok((picker, chosen.0))
    }
}

impl Drop for Picker {
    fn drop(&mut self) {
        *self.0.0.ivars().stream.lock().unwrap() = None;
        let picks = AnyThreadBox(self.0.0.clone());
        DispatchQueue::main().exec_async(move || {
            let picks = picks;
            // SAFETY: on the main thread, with the observer that was added above.
            unsafe {
                let picker = SCContentSharingPicker::sharedPicker();
                picker.removeObserver(ProtocolObject::from_ref(&*picks.0));
                picker.setActive(false);
            }
        });
    }
}

/// Lets the user choose a screen, a window or an app, and shares that, with the longest side made no
/// longer than `longest`. Blocks until it has begun, or is not `wanted` any more. Fails with
/// [`NothingChosen`] when they do not want to after all.
pub fn screen(longest: u32, wanted: &Wanted) -> Result<(Arc<VideoFeed>, ScreenCapture, Ended)> {
    let (picker, chosen) = Picker::ask(wanted)?;
    let size = fit(pixels(&chosen), longest);
    let feed = Arc::new(VideoFeed::new(size.0, size.1, VideoKind::Screen));
    let (mut capture, ended) = start(&chosen, (size, longest), FPS, feed.clone(), None, wanted)?;
    let stream = AnyThreadBox(capture.stream.0.clone());
    *picker.0.0.ivars().stream.lock().unwrap() = Some(stream);
    capture._picker = Some(picker);
    Ok((feed, capture, ended))
}

/// How large what is chosen is.
fn pixels(chosen: &SCContentFilter) -> (u32, u32) {
    // SAFETY: a live object, asked for plain values.
    let (size, scale) = unsafe { (chosen.contentRect().size, f64::from(chosen.pointPixelScale())) };
    let size = ((size.width * scale) as u32, (size.height * scale) as u32);
    // It follows what the pictures say soon enough.
    if size.0 < 2 || size.1 < 2 { (1280, 720) } else { size }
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

/// A screen or a window being captured. Dropping it stops that.
pub struct ScreenCapture {
    stream: AnyThreadBox<Retained<SCStream>>,
    _output: AnyThreadBox<Retained<Screen>>,
    _picker: Option<Picker>,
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
        let display = rx.recv_timeout(ANSWER).context("macOS did not answer")??;
        let (width, height) = fit(pixels(&whole(&display.0)), u32::MAX);
        Ok(Self { display, width, height })
    }

    /// The size to send it at: its own, or smaller with the longest side no longer than `longest`.
    pub fn fit(&self, longest: u32) -> (u32, u32) {
        fit((self.width, self.height), longest)
    }

    /// Starts capturing at `size`. Blocks until macOS has started.
    pub fn capture(
        &self,
        (width, height): (u32, u32),
        fps: i32,
        feed: Arc<VideoFeed>,
        preview: Option<Preview>,
    ) -> Result<(ScreenCapture, Ended)> {
        let size = (width, height);
        let longest = width.max(height);
        start(&whole(&self.display.0), (size, longest), fps, feed, preview, &Wanted::default())
    }
}

/// All that is on this display.
fn whole(display: &SCDisplay) -> Retained<SCContentFilter> {
    // SAFETY: live objects, given what the bindings ask for.
    unsafe {
        SCContentFilter::initWithDisplay_excludingWindows(
            SCContentFilter::alloc(),
            display,
            &NSArray::new(),
        )
    }
}

fn config((width, height): (u32, u32), fps: i32) -> Retained<SCStreamConfiguration> {
    // SAFETY: a new object, given what the bindings ask for; the strings are constants.
    unsafe {
        let config = SCStreamConfiguration::new();
        config.setWidth(width as usize);
        config.setHeight(height as usize);
        config.setMinimumFrameInterval(CMTime::new(1, fps));
        config.setPixelFormat(kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange);
        // Whatever the display's own colours are; the receiver takes a screen's to be these.
        config.setColorSpaceName(kCGColorSpaceSRGB);
        config.setColorMatrix(kCVImageBufferYCbCrMatrix_ITU_R_709_2);
        config.setShowsCursor(true);
        // A window that is made larger than it was is not cut off meanwhile.
        config.setScalesToFit(true);
        // The encoder and the preview hold a few pictures at a time.
        config.setQueueDepth(6);
        config
    }
}

/// Starts capturing `what` at a size, which later follows it up to the longest side. Blocks until
/// macOS has started.
fn start(
    what: &SCContentFilter,
    (size, longest): ((u32, u32), u32),
    fps: i32,
    feed: Arc<VideoFeed>,
    preview: Option<Preview>,
    wanted: &Wanted,
) -> Result<(ScreenCapture, Ended)> {
    wanted.check()?;
    let (tell, ended) = Tell::new();
    let queue = DispatchQueue::new("spjallapp.screen", None);
    let is = Mutex::new(Sizes { now: size, newest: size, soon: false });
    let output = Screen::new(Seeing {
        sender: Sender::new(feed, preview, None),
        tell,
        size: Arc::new(Size { longest, fps, queue: queue.clone(), is }),
    });
    // SAFETY: live objects, given what the bindings ask for.
    let stream = unsafe {
        let stream = SCStream::initWithFilter_configuration_delegate(
            SCStream::alloc(),
            what,
            &config(size, fps),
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
    let capture = ScreenCapture {
        stream: AnyThreadBox(stream),
        _output: AnyThreadBox(output),
        _picker: None,
    };
    wanted.wait(&rx, ANSWER)?.context("macOS did not start the capture")??;
    Ok((capture, ended))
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
