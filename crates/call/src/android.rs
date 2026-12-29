//! What a call needs of an Android phone. Android does all of it in Java only, so this talks to
//! crates/android/kotlin: may we use the microphone and the camera, where the sound goes, and the
//! cameras' pictures. `iphone.rs` has the same for an iPhone.

use std::ffi::{c_int, c_void};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, mpsc};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use jni::objects::{GlobalRef, JByteBuffer, JClass, JObject, JObjectArray, JString};
use jni::sys::{jint, jlong};
use jni::{JNIEnv, JavaVM};
use livekit::webrtc::video_frame::I420Buffer;

use crate::publish::{VideoFeed, VideoKind};
use crate::{Ended, Ending, May, Use, Wanted};

/// The app's Kotlin. Only the thread that starts the app finds the app's own classes.
struct Phone {
    vm: JavaVM,
    phone: GlobalRef,
    sound: GlobalRef,
    camera: GlobalRef,
}

static PHONE: OnceLock<Phone> = OnceLock::new();

/// Gets WebRTC and this ready. Before anything else of a call, on the thread the app starts on.
///
/// # Safety
///
/// `vm` must be the process's `JavaVM` and `context` a reference to the app's `Context`, and both
/// must stay valid while the app runs.
pub unsafe fn begin(vm: *mut c_void, context: *mut c_void) -> Result<()> {
    // SAFETY: as this function asks.
    let (vm, context) =
        unsafe { (JavaVM::from_raw(vm.cast())?, JObject::from_raw(context.cast())) };
    if !livekit::webrtc::android::initialize_android_context(&vm, &context) {
        bail!("WebRTC did not start");
    }
    let mut env = vm.attach_current_thread_permanently()?;
    let mut class = |name: &str| {
        let found = env.find_class(format!("app/spjall/{name}"));
        let kept = found.and_then(|class| env.new_global_ref(class));
        kept.map_err(|error| {
            // The next question to Java would end the app.
            let _ = env.exception_clear();
            anyhow!(error).context(format!("the app has no {name}"))
        })
    };
    let (phone, sound, camera) = (class("Phone")?, class("Sound")?, class("Camera")?);
    let _ = PHONE.set(Phone { vm, phone, sound, camera });
    Ok(())
}

impl Phone {
    fn get() -> Result<&'static Self> {
        PHONE.get().ok_or_else(|| anyhow!("the app was not started by Android"))
    }

    fn with<R>(
        &self,
        class: &GlobalRef,
        call: impl FnOnce(&mut JNIEnv, &JClass) -> jni::errors::Result<R>,
    ) -> Result<R> {
        let mut env = self.vm.attach_current_thread()?;
        call(&mut env, class.as_obj().into()).map_err(|error| {
            // Nothing more can be asked of Java before this is taken away.
            let _ = env.exception_describe();
            let _ = env.exception_clear();
            anyhow!(error)
        })
    }
}

/// What Kotlin says is wrong, or null.
fn wrong(env: &mut JNIEnv, said: JObject) -> jni::errors::Result<Option<String>> {
    if said.is_null() {
        return Ok(None);
    }
    Ok(Some(env.get_string(&said.into())?.into()))
}

fn strings(env: &mut JNIEnv, all: JObject) -> jni::errors::Result<Vec<String>> {
    let all = JObjectArray::from(all);
    let count = env.get_array_length(&all)?;
    let one = |i| {
        let one = env.get_object_array_element(&all, i)?;
        Ok(env.get_string(&one.into())?.into())
    };
    (0..count).map(one).collect()
}

fn name(what: Use) -> &'static str {
    match what {
        Use::Microphone => "android.permission.RECORD_AUDIO",
        Use::Camera => "android.permission.CAMERA",
    }
}

impl May {
    /// Asks nobody anything. Android does not say whether it would ask when we do.
    pub fn now(what: Use) -> Self {
        let now = Phone::get().and_then(|phone| {
            phone.with(&phone.phone, |env, class| {
                let name = env.new_string(name(what))?;
                env.call_static_method(class, "may", "(Ljava/lang/String;)Z", &[(&name).into()])?
                    .z()
            })
        });
        match now {
            Ok(true) => Self::Yes,
            Ok(false) => Self::Unasked,
            Err(error) => {
                log::warn!("what the phone allows: {error:#}");
                Self::Unasked
            }
        }
    }

    /// Whether we may. The user is asked the first time. Blocks until they have answered.
    pub fn ask(what: Use) -> bool {
        let asked = Phone::get().and_then(|phone| {
            phone.with(&phone.phone, |env, class| {
                let name = env.new_string(name(what))?;
                env.call_static_method(class, "ask", "(Ljava/lang/String;)Z", &[(&name).into()])?
                    .z()
            })
        });
        asked.unwrap_or_else(|error| {
            log::warn!("asking for leave: {error:#}");
            false
        })
    }

    /// Opens the app's own page in the phone's settings.
    pub fn settings(_: Use) -> Result<()> {
        let phone = Phone::get()?;
        phone.with(&phone.phone, |env, class| {
            env.call_static_method(class, "settings", "()V", &[])?.v()
        })
    }
}

/// While it is kept, the phone is in a call: sound goes both ways while it [`is_ours`], and goes on
/// behind other apps.
pub struct InCall {
    /// Why nobody hears us, if they do not. The others can be heard all the same.
    pub missing: Option<anyhow::Error>,
}

/// How many are kept. When the microphone is tried again, the new one is there before the old one
/// goes.
static KEPT: Mutex<usize> = Mutex::new(0);

impl InCall {
    /// Asks for the microphone the first time. Blocks until the user has answered.
    pub fn begin() -> Result<Self> {
        let missing = (!May::ask(Use::Microphone)).then(|| {
            anyhow!("the microphone is not allowed: Settings › Apps › Spjallapp › Permissions")
        });
        let mut kept = KEPT.lock().unwrap();
        if let Err(error) = Self::set(true) {
            if *kept == 0 {
                Self::end();
            }
            return Err(error);
        }
        *kept += 1;
        Ok(Self { missing })
    }

    fn set(on: bool) -> Result<()> {
        let phone = Phone::get()?;
        let wrong = phone.with(&phone.phone, |env, class| {
            let said =
                env.call_static_method(class, "call", "(Z)Ljava/lang/String;", &[on.into()])?;
            wrong(env, said.l()?)
        })?;
        wrong.map_or(Ok(()), |wrong| bail!(wrong))
    }

    fn end() {
        if let Err(error) = Self::set(false) {
            log::warn!("the phone thinks that it is still in a call: {error:#}");
        }
    }
}

impl Drop for InCall {
    fn drop(&mut self) {
        let mut kept = KEPT.lock().unwrap();
        *kept -= 1;
        if *kept == 0 {
            Self::end();
        }
    }
}

/// The ways a call's sound can go, by id, the one that is used now first: "loud" is the
/// loudspeaker, "ear" where the phone is held to an ear, and "worn" is headphones and the like.
/// None while there is no call.
pub fn ways() -> Vec<String> {
    let ways = Phone::get().and_then(|phone| {
        phone.with(&phone.sound, |env, class| {
            let ways = env.call_static_method(class, "ways", "()[Ljava/lang/String;", &[])?.l()?;
            strings(env, ways)
        })
    });
    ways.unwrap_or_else(|error| {
        log::warn!("where the sound goes: {error:#}");
        Vec::new()
    })
}

/// Has the sound of the call that is on go this way, until something else is connected.
pub fn go(way: &str) {
    let gone = Phone::get().and_then(|phone| {
        phone.with(&phone.sound, |env, class| {
            let way = env.new_string(way)?;
            env.call_static_method(class, "choose", "(Ljava/lang/String;)V", &[(&way).into()])?.v()
        })
    });
    if let Err(error) = gone {
        log::warn!("where the sound goes: {error:#}");
    }
}

static MOVED: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

/// Has this called whenever [`ways`] says something else.
pub fn when_moved(call: impl Fn() + Send + Sync + 'static) {
    let _ = MOVED.set(Box::new(call));
}

/// # Safety
///
/// Only for Java to call: `Sound.moved` in Kotlin.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_app_spjall_Sound_moved(_: JNIEnv, _: JClass) {
    if let Some(moved) = MOVED.get() {
        moved();
    }
}

/// Whether the call may play and record now. Not while a phone call or another app has the phone's
/// sound, nor before the app was on the screen since the call began.
pub fn is_ours() -> bool {
    let ours = Phone::get().and_then(|phone| {
        phone.with(&phone.sound, |env, class| {
            env.call_static_method(class, "isOurs", "()Z", &[])?.z()
        })
    });
    ours.unwrap_or_else(|error| {
        log::warn!("whose the phone's sound is: {error:#}");
        false
    })
}

static TURNED: Mutex<Option<Arc<dyn Fn() + Send + Sync>>> = Mutex::new(None);

/// Has this called, and no longer what was given before, whenever [`is_ours`] may say something
/// else. On a thread of its own, as what is done about it takes a while.
pub fn when_turned(call: impl Fn() + Send + Sync + 'static) {
    *TURNED.lock().unwrap() = Some(Arc::new(call));
}

/// # Safety
///
/// Only for Java to call: `Sound.turned` in Kotlin.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_app_spjall_Sound_turned(_: JNIEnv, _: JClass) {
    let turned = TURNED.lock().unwrap_or_else(|broken| broken.into_inner()).clone();
    if let Some(turned) = turned {
        std::thread::spawn(move || turned());
    }
}

/// The camera being captured. Dropping it stops that.
pub struct CameraCapture(i64);

impl Drop for CameraCapture {
    fn drop(&mut self) {
        let mut to = TO.lock().unwrap();
        if to.as_ref().is_some_and(|to| to.number == self.0) {
            *to = None;
        }
        drop(to);
        let stopped = Phone::get().and_then(|phone| {
            phone.with(&phone.camera, |env, class| {
                env.call_static_method(class, "stop", "(J)V", &[self.0.into()])?.v()
            })
        });
        if let Err(error) = stopped {
            log::warn!("the camera did not stop: {error:#}");
        }
    }
}

/// Where the camera's pictures go. There is one at a time.
static TO: Mutex<Option<To>> = Mutex::new(None);

struct To {
    /// Which capture it is: a late word about the one before is not about this one.
    number: i64,
    first: Option<mpsc::Sender<Result<Arc<VideoFeed>>>>,
    /// Once there is a picture: before that nobody knows which way up the phone is held.
    feed: Option<Arc<VideoFeed>>,
    ending: Option<Ending>,
}

/// The cameras there are, by id: "front" looks at whoever holds the phone, "back" away from them.
pub fn cameras() -> Vec<String> {
    let cameras = Phone::get().and_then(|phone| {
        phone.with(&phone.camera, |env, class| {
            let all = env.call_static_method(class, "all", "()[Ljava/lang/String;", &[])?.l()?;
            strings(env, all)
        })
    });
    cameras.unwrap_or_else(|error| {
        log::warn!("the cameras: {error:#}");
        Vec::new()
    })
}

/// Starts the camera with this id, or the one that looks at whoever holds the phone. Asks for it the
/// first time. Blocks until it runs. When it is not `wanted` any more by then, it stays off.
pub fn camera(id: Option<&str>, wanted: &Wanted) -> Result<(Arc<VideoFeed>, CameraCapture, Ended)> {
    static NUMBER: AtomicI64 = AtomicI64::new(1);
    if !May::ask(Use::Camera) {
        bail!("the camera is not allowed: Settings › Apps › Spjallapp › Permissions");
    }
    wanted.check()?;
    let number = NUMBER.fetch_add(1, Ordering::Relaxed);
    let (first, coming) = mpsc::channel();
    let (ending, ended) = tokio::sync::oneshot::channel();
    *TO.lock().unwrap() = Some(To { number, first: Some(first), feed: None, ending: Some(ending) });
    let capture = CameraCapture(number);
    let phone = Phone::get()?;
    let wrong = phone.with(&phone.camera, |env, class| {
        let id = env.new_string(id.unwrap_or("front"))?;
        let args = [number.into(), (&id).into()];
        let sig = "(JLjava/lang/String;)Ljava/lang/String;";
        let said = env.call_static_method(class, "start", sig, &args)?.l()?;
        wrong(env, said)
    })?;
    if let Some(wrong) = wrong {
        bail!(wrong);
    }
    let first = wanted.wait(&coming, Duration::from_secs(10))?;
    let feed = first.context("the camera gives no pictures")??;
    Ok((feed, capture, ended))
}

/// No more pictures come: `Camera.ended` in Kotlin.
///
/// # Safety
///
/// Only for Java to call.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_app_spjall_Camera_ended(
    mut env: JNIEnv,
    _: JClass,
    number: jlong,
    why: JString,
) {
    let why = env.get_string(&why).map(String::from).unwrap_or_default();
    let mut to = TO.lock().unwrap_or_else(|broken| broken.into_inner());
    let Some(to) = to.as_mut().filter(|to| to.number == number) else { return };
    let error = anyhow!("the camera stopped: {why}");
    // Whoever still waits for the first picture hears of it there.
    if let Some(first) = to.first.take() {
        let _ = first.send(Err(error));
    } else if let Some(ending) = to.ending.take() {
        let _ = ending.send(Some(error));
    }
}

// SAFETY: as libyuv's headers have it; WebRTC's library, which LiveKit links, contains it.
unsafe extern "C" {
    /// Turns a picture as Android's cameras give it, by 0, 90, 180 or 270 degrees.
    fn Android420ToI420Rotate(
        y: *const u8,
        y_stride: c_int,
        u: *const u8,
        u_stride: c_int,
        v: *const u8,
        v_stride: c_int,
        uv_step: c_int,
        to_y: *mut u8,
        to_y_stride: c_int,
        to_u: *mut u8,
        to_u_stride: c_int,
        to_v: *mut u8,
        to_v_stride: c_int,
        width: c_int,
        height: c_int,
        turn: c_int,
    ) -> c_int;
}

/// A picture of the camera: `Camera.picture` in Kotlin, which says what the arguments are.
///
/// # Safety
///
/// Only for Java to call. The buffers must hold what they do in an `Image` of `YUV_420_888`, and
/// stay as they are until this returns.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_app_spjall_Camera_picture(
    env: JNIEnv,
    _: JClass,
    number: jlong,
    y: JByteBuffer,
    y_stride: jint,
    u: JByteBuffer,
    v: JByteBuffer,
    uv_stride: jint,
    uv_step: jint,
    width: jint,
    height: jint,
    turn: jint,
) {
    let at = crate::now_us();
    let (Ok(y), Ok(u), Ok(v)) = (
        env.get_direct_buffer_address(&y),
        env.get_direct_buffer_address(&u),
        env.get_direct_buffer_address(&v),
    ) else {
        return;
    };
    let (w, h) = if turn % 180 == 0 { (width, height) } else { (height, width) };
    let mut picture = I420Buffer::new(w as u32, h as u32);
    let (to_y_stride, to_u_stride, to_v_stride) = picture.strides();
    let (to_y, to_u, to_v) = picture.data_mut();
    // SAFETY: the planes are as large as the caller promises, the picture as `I420Buffer` made it.
    let done = unsafe {
        Android420ToI420Rotate(
            y,
            y_stride,
            u,
            uv_stride,
            v,
            uv_stride,
            uv_step,
            to_y.as_mut_ptr(),
            to_y_stride as c_int,
            to_u.as_mut_ptr(),
            to_u_stride as c_int,
            to_v.as_mut_ptr(),
            to_v_stride as c_int,
            width,
            height,
            turn,
        )
    };
    let mut to = TO.lock().unwrap_or_else(|broken| broken.into_inner());
    let Some(to) = to.as_mut().filter(|to| done == 0 && to.number == number) else { return };
    let feed = to
        .feed
        .get_or_insert_with(|| Arc::new(VideoFeed::new(w as u32, h as u32, VideoKind::Camera)));
    if let Some(first) = to.first.take() {
        let _ = first.send(Ok(feed.clone()));
    }
    feed.push(picture, at);
}
