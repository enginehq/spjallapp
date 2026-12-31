//! What a call needs of an iPhone: may we use the microphone, where the sound goes, and its two
//! cameras. `android.rs` has the same for Android. How a camera is captured is in `apple.rs`.

use std::ptr::{self, NonNull};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchRetained};
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, NSObjectProtocol, ProtocolObject};
use objc2_av_foundation::*;
use objc2_foundation::{NSArray, NSError, NSNotification, NSNotificationCenter, NSString};

use crate::apple::{AnyThreadBox, Camera, CameraCapture, CameraOptions, Preview, Tell};
use crate::publish::{VideoFeed, VideoKind};
use crate::{Ended, May, Use, Wanted};

/// While it is kept, the phone is in a call.
pub struct InCall {
    /// Why nobody hears us, if they do not. The others can be heard all the same.
    pub missing: Option<anyhow::Error>,
    _moved: Watch,
    _used: BothWays,
}

impl InCall {
    /// Asks for the microphone the first time. Blocks until the user has answered.
    pub fn begin() -> Result<Self> {
        let missing = (!May::ask(Use::Microphone)).then(|| {
            anyhow!("the microphone is not allowed: Settings › Privacy & Security › Microphone")
        });
        let used = BothWays::begin()?;
        prefer_loud(true)?;
        // Its value is its name.
        let moved = NSString::from_str("AVAudioSessionRouteChangeNotification");
        let moved = Watch::new(&moved, None, |_| {
            if let Some(moved) = MOVED.get() {
                moved();
            }
        });
        Ok(Self { missing, _moved: moved, _used: used })
    }
}

/// What the phone has to know of sound that goes both ways, by its names in AVFAudio, whose values
/// are the names themselves.
const BOTH_WAYS: (&str, &str) =
    ("AVAudioSessionCategoryPlayAndRecord", "AVAudioSessionModeVoiceChat");
/// What an app is that has said nothing: it can only play, and is silent when the phone's switch
/// says so. A call that rings obeys that.
const AS_BEFORE: (&str, &str) = ("AVAudioSessionCategorySoloAmbient", "AVAudioSessionModeDefault");

const WATCHES: (&str, &str) = ("AVAudioSessionCategoryPlayback", "AVAudioSessionModeDefault");

/// Who uses the sound.
struct Used {
    /// When the microphone is tried again, the new one is there before the old one goes.
    calls: usize,
    /// The phone has been told of a call, which is about to begin or has just ended.
    by_phone: bool,
    /// A video is open.
    video: bool,
}

static USED: Mutex<Used> = Mutex::new(Used { calls: 0, by_phone: false, video: false });

impl Used {
    /// A call has the sound for itself. After it, it is as a video needs it that was open before.
    fn without_call(&self) {
        if self.calls > 0 || self.by_phone {
            return;
        }
        if let Err(error) = sound_is(if self.video { WATCHES } else { AS_BEFORE }, 0) {
            log::warn!("the sound while there is no call: {error:#}");
        }
    }
}

/// While it is kept, the app's sound goes both ways.
struct BothWays;

impl BothWays {
    fn begin() -> Result<Self> {
        let mut used = USED.lock().unwrap();
        sound_is(BOTH_WAYS, SPEAKER | WIRELESS).context("the sound of a call")?;
        used.calls += 1;
        Ok(Self)
    }
}

impl Drop for BothWays {
    fn drop(&mut self) {
        let mut used = USED.lock().unwrap();
        used.calls -= 1;
        used.without_call();
    }
}

/// A video is open, or not any more. It is watched, so it is heard also when the phone's switch says
/// that it is not to ring.
pub fn plays(video: bool) {
    let mut used = USED.lock().unwrap();
    used.video = video;
    used.without_call();
}

fn sound_is((category, mode): (&str, &str), options: usize) -> Result<()> {
    let (category, mode) = (NSString::from_str(category), NSString::from_str(mode));
    let mut error: *mut NSError = ptr::null_mut();
    // SAFETY: AVFAudio's methods as its header has them; the error is null or a live object.
    unsafe {
        let session: Retained<AnyObject> = msg_send![class(c"AVAudioSession")?, sharedInstance];
        let done: bool = msg_send![
            &*session,
            setCategory: &*category,
            mode: &*mode,
            options: options,
            error: &mut error,
        ];
        if !done {
            let why = error.as_ref().map(|error| error.localizedDescription().to_string());
            bail!(why.unwrap_or_default());
        }
    }
    Ok(())
}

fn class(name: &std::ffi::CStr) -> Result<&'static AnyClass> {
    AnyClass::get(name).with_context(|| format!("there is no {name:?}"))
}

/// `AVAudioSessionCategoryOptionDefaultToSpeaker`.
const SPEAKER: usize = 8;
/// `AVAudioSessionCategoryOptionAllowBluetoothHFP`: headphones that can be spoken into.
const WIRELESS: usize = 4;

/// Whether calls are heard from the loudspeaker when nothing is plugged in or connected. WebRTC turns
/// the sound on and off with what it is told here. It has to be told all of it: by itself this build
/// of it takes whatever the app had when it first looked, and an app that has said nothing yet can
/// only play. Everybody would hold the phone to an ear as well, also while they look at each other.
fn prefer_loud(yes: bool) -> Result<Retained<AnyObject>> {
    let class = class(c"RTCAudioSessionConfiguration")?;
    let (category, mode) = BOTH_WAYS;
    let (category, mode) = (NSString::from_str(category), NSString::from_str(mode));
    let options = if yes { SPEAKER | WIRELESS } else { WIRELESS };
    // SAFETY: the class is WebRTC's own, and these are its methods as its header has them. The
    // configuration is one object for the whole app, which it reads when a call's sound begins.
    unsafe {
        let ours: Retained<AnyObject> = msg_send![class, webRTCConfiguration];
        let () = msg_send![&*ours, setCategory: &*category];
        let () = msg_send![&*ours, setMode: &*mode];
        let () = msg_send![&*ours, setCategoryOptions: options];
        let () = msg_send![class, setWebRTCConfiguration: &*ours];
        Ok(ours)
    }
}

/// The ways a call's sound can go, by id, the one that is used now first: "loud" is the
/// loudspeaker, "ear" where the phone is held to an ear, and "worn" is headphones and the like.
pub fn ways() -> Vec<String> {
    let found = || -> Result<Vec<String>> {
        // SAFETY: methods of AVFAudio and UIKit as their headers have them, asked for plain values.
        let (now, others, phone) = unsafe {
            let session: Retained<AnyObject> = msg_send![class(c"AVAudioSession")?, sharedInstance];
            let route: Retained<AnyObject> = msg_send![&*session, currentRoute];
            let outputs: Retained<NSArray<AnyObject>> = msg_send![&*route, outputs];
            let inputs: Option<Retained<NSArray<AnyObject>>> =
                msg_send![&*session, availableInputs];
            let kind = |port: Retained<AnyObject>| -> String {
                let kind: Retained<NSString> = msg_send![&*port, portType];
                kind.to_string()
            };
            let device: Retained<AnyObject> = msg_send![class(c"UIDevice")?, currentDevice];
            let model: Retained<NSString> = msg_send![&*device, model];
            (
                outputs.iter().next().map(kind),
                inputs.iter().flat_map(|all| all.iter()).map(kind).collect::<Vec<_>>(),
                model.to_string().starts_with("iPhone"),
            )
        };
        let now = match now.as_deref() {
            Some("Speaker") => "loud",
            Some("Receiver") => "ear",
            Some(_) => "worn",
            None => bail!("the sound goes nowhere"),
        };
        let worn = now == "worn" || others.iter().any(|kind| kind != "MicrophoneBuiltIn");
        // With something plugged in, an iPhone gives nothing to the ear. An iPad never does.
        let quiet = if worn { Some("worn") } else { phone.then_some("ear") };
        let mut ways: Vec<_> = [Some("loud"), quiet].into_iter().flatten().collect();
        ways.sort_by_key(|way| *way != now);
        Ok(ways.into_iter().map(String::from).collect())
    };
    found().unwrap_or_else(|error| {
        log::warn!("where the sound goes: {error:#}");
        Vec::new()
    })
}

/// Has the sound of the call that is on go this way, until something else is connected.
pub fn go(way: &str) {
    /// `AVAudioSessionPortOverrideSpeaker`, "spkr".
    const TO_SPEAKER: usize = 0x7370_6b72;
    let loud = way == "loud";
    let gone = || -> Result<()> {
        let ours = prefer_loud(loud)?;
        let mut error: *mut NSError = ptr::null_mut();
        // SAFETY: WebRTC's own class and methods as its header has them; it is locked while it is
        // changed, as that asks, and the errors are null or live objects.
        unsafe {
            let session: Retained<AnyObject> =
                msg_send![class(c"RTCAudioSession")?, sharedInstance];
            let () = msg_send![&*session, lockForConfiguration];
            let mut done: bool = msg_send![&*session, setConfiguration: &*ours, error: &mut error];
            if done {
                let port = if loud { TO_SPEAKER } else { 0 };
                done = msg_send![&*session, overrideOutputAudioPort: port, error: &mut error];
            }
            let () = msg_send![&*session, unlockForConfiguration];
            if !done {
                let why = error.as_ref().map(|error| error.localizedDescription().to_string());
                bail!(why.unwrap_or_default());
            }
        }
        Ok(())
    };
    if let Err(error) = gone() {
        log::warn!("the sound does not go to {way}: {error:#}");
    }
}

/// Says who turns the sound of calls on: the phone, as for a call on its own screen for them, or
/// WebRTC as soon as it needs it. With the phone it has to be what a call needs before that, and until
/// [`sound_is_on`] there is none.
pub fn sound_by_phone(yes: bool) {
    let mut used = USED.lock().unwrap();
    used.by_phone = yes;
    let done = || -> Result<()> {
        if yes {
            sound_is(BOTH_WAYS, SPEAKER | WIRELESS)?;
        }
        // SAFETY: WebRTC's own class and properties as its header has them.
        unsafe {
            let session: Retained<AnyObject> =
                msg_send![class(c"RTCAudioSession")?, sharedInstance];
            let () = msg_send![&*session, setIsAudioEnabled: false];
            let () = msg_send![&*session, setUseManualAudio: yes];
        }
        Ok(())
    };
    if let Err(error) = done() {
        log::warn!("the sound of a call: {error:#}");
    }
    used.without_call();
}

/// The phone has turned the sound of calls on or off. `session` is what it says that of.
pub fn sound_is_on(session: &AnyObject, on: bool) {
    let Ok(class) = class(c"RTCAudioSession") else { return };
    // SAFETY: WebRTC's own class and methods as its header has them, with what CallKit gave us.
    unsafe {
        let ours: Retained<AnyObject> = msg_send![class, sharedInstance];
        if on {
            let () = msg_send![&*ours, audioSessionDidActivate: session];
        } else {
            let () = msg_send![&*ours, audioSessionDidDeactivate: session];
        }
        let () = msg_send![&*ours, setIsAudioEnabled: on];
    }
}

/// Whether the call may play and record now. During a phone call WebRTC itself stops both.
pub fn is_ours() -> bool {
    true
}

/// It never does: see [`is_ours`].
pub fn when_turned(_: impl Fn() + Send + Sync + 'static) {}

static MOVED: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

/// Has this called whenever [`ways`] says something else, during a call.
pub fn when_moved(call: impl Fn() + Send + Sync + 'static) {
    let _ = MOVED.set(Box::new(call));
}

/// Hears of something until it is dropped.
struct Watch(AnyThreadBox<Retained<ProtocolObject<dyn NSObjectProtocol>>>);

impl Watch {
    fn new(
        news: &NSString,
        of: Option<&AnyObject>,
        heard: impl Fn(&NSNotification) + Send + Sync + 'static,
    ) -> Self {
        let heard = RcBlock::new(move |news: NonNull<NSNotification>| {
            // SAFETY: a live notification.
            heard(unsafe { news.as_ref() });
        });
        // SAFETY: the block takes what it is given, and may be called on any thread.
        Self(AnyThreadBox(unsafe {
            NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
                Some(news),
                of,
                None,
                &heard,
            )
        }))
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        // SAFETY: what `addObserver…` returned, and nothing else.
        unsafe { NSNotificationCenter::defaultCenter().removeObserver((*self.0.0).as_ref()) };
    }
}

/// The cameras there are, by id: "front" looks at whoever holds the phone, "back" away from them.
pub fn cameras() -> Vec<String> {
    let there = |id: &&str| device(id).is_some();
    ["front", "back"].iter().filter(|id| there(id)).map(|id| id.to_string()).collect()
}

/// What AVFoundation calls it.
fn device(id: &str) -> Option<String> {
    let back = id == "back";
    let place = if back { AVCaptureDevicePosition::Back } else { AVCaptureDevicePosition::Front };
    // SAFETY: constants of AVFoundation, and a live object asked for a plain value.
    unsafe {
        let device = AVCaptureDevice::defaultDeviceWithDeviceType_mediaType_position(
            AVCaptureDeviceTypeBuiltInWideAngleCamera,
            Some(AVMediaTypeVideo?),
            place,
        );
        Some(device?.uniqueID().to_string())
    }
}

/// The camera being captured. Dropping it stops that.
pub struct WatchedCamera {
    _watches: [Watch; 3],
    running: Running,
}

impl Drop for WatchedCamera {
    fn drop(&mut self) {
        self.running.stop();
    }
}

/// `AVErrorMediaServicesWereReset`.
const RESET: isize = -11819;

/// Starts and stops a camera. Both take a while, so a queue of its own does them, one at a time.
#[derive(Clone)]
struct Running {
    queue: DispatchRetained<DispatchQueue>,
    /// Nothing once it has stopped.
    camera: Arc<Mutex<Option<(Camera, CameraCapture)>>>,
    /// Not any more when whoever opened it has changed their mind, also while it waits for its turn.
    wanted: Wanted,
    /// The same once it runs: it is not started again after that.
    goes_on: Wanted,
}

impl Running {
    fn new(camera: Camera, capture: CameraCapture, wanted: Wanted) -> Self {
        let queue = DispatchQueue::new("spjallapp.camera.runs", None);
        let camera = Arc::new(Mutex::new(Some((camera, capture))));
        Self { queue, camera, wanted, goes_on: Wanted::default() }
    }

    /// Also goes on with a camera that the phone has stopped.
    fn start(&self, failed: impl FnOnce(anyhow::Error) + Send + 'static) {
        let camera = self.camera.clone();
        let (wanted, goes_on) = (self.wanted.clone(), self.goes_on.clone());
        self.queue.exec_async(move || {
            let may = || wanted.is() && goes_on.is();
            let camera = camera.lock().unwrap();
            let Some((camera, capture)) = &*camera else { return };
            // SAFETY: a live session, asked for a plain value.
            if !may() || unsafe { capture.session.0.isRunning() } {
                return;
            }
            if let Err(error) = camera.start(capture, may) {
                failed(error);
            }
        });
    }

    /// Waits for nothing. A start that is under way is finished first.
    fn stop(&self) {
        self.goes_on.no_more();
        let camera = self.camera.clone();
        self.queue.exec_async(move || drop(camera.lock().unwrap().take()));
    }
}

/// Starts the camera with this id, or the one that looks at whoever holds the phone. Asks for it the
/// first time. Blocks until there is a picture. When it is not `wanted` any more by then, it stays
/// off.
pub fn camera(id: Option<&str>, wanted: &Wanted) -> Result<(Arc<VideoFeed>, WatchedCamera, Ended)> {
    let known = device(id.unwrap_or("front"));
    let camera = Camera::of(known.as_deref(), CameraOptions::default())?;
    wanted.check()?;
    let feed = Arc::new(VideoFeed::new(camera.width, camera.height, VideoKind::Camera));
    let (first, coming) = mpsc::channel::<Result<()>>();
    let first = Arc::new(Mutex::new(Some(first)));
    let preview: Preview = Arc::new({
        let first = first.clone();
        move |_| {
            if let Some(first) = first.lock().unwrap().take() {
                let _ = first.send(Ok(()));
            }
        }
    });
    let capture = camera.prepare(feed.clone(), Some(preview))?;
    let session = capture.session.0.clone();
    let running = Running::new(camera, capture, wanted.clone());
    let (tell, ended) = Tell::new();
    let stopped = Arc::new(move |why: String| {
        let error = anyhow!("the camera stopped: {why}");
        // Whoever still waits for the first picture hears of it there.
        match first.lock().unwrap().take() {
            Some(first) => drop(first.send(Err(error))),
            None => tell.say(Some(error)),
        }
    });
    let start = {
        let (running, stopped) = (running.clone(), stopped.clone());
        move || {
            let stopped = stopped.clone();
            running.start(move |error| stopped(format!("{error:#}")));
        }
    };
    let failed = {
        let start = start.clone();
        move |news: &NSNotification| {
            let error = error_of(news);
            // Then all of the phone's sound and pictures began anew.
            if error.as_ref().is_some_and(|error| error.code() == RESET) {
                return start();
            }
            let why = error.map(|error| error.localizedDescription().to_string());
            stopped(why.unwrap_or_default());
        }
    };
    // A phone call, another app that films, or this one behind another. All of that ends some time.
    let interrupted = |_: &NSNotification| log::info!("the phone has stopped the camera for now");
    let free = {
        let start = start.clone();
        move |_: &NSNotification| start()
    };
    let of = Some::<&AnyObject>(&session);
    // SAFETY: constants of AVFoundation.
    let watches = unsafe {
        [
            Watch::new(AVCaptureSessionRuntimeErrorNotification, of, failed),
            Watch::new(AVCaptureSessionWasInterruptedNotification, of, interrupted),
            Watch::new(AVCaptureSessionInterruptionEndedNotification, of, free),
        ]
    };
    let watched = WatchedCamera { _watches: watches, running };
    // Whatever goes wrong from here on is heard, and all of it has these seconds.
    start();
    let first = wanted.wait(&coming, Duration::from_secs(10))?;
    first.context("the camera gives no pictures")??;
    Ok((feed, watched, ended))
}

fn error_of(news: &NSNotification) -> Option<Retained<NSError>> {
    // SAFETY: a constant of AVFoundation.
    let error = news.userInfo()?.objectForKey(unsafe { AVCaptureSessionErrorKey })?;
    error.downcast::<NSError>().ok()
}
