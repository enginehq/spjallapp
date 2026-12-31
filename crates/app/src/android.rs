//! What the app itself needs of an Android phone. What only Java can do is in crates/android/kotlin.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use jni::objects::{JByteArray, JClass, JObject, JString};
use jni::refs::Global;
use jni::{Env, JavaVM, jni_sig, jni_str};
use spjallapp_chat::Chat;
use spjallapp_model::{ChatId, Stage, View};
use spjallapp_ui::call::CallAsk;
use tokio::sync::Notify;

use crate::calls::Look;
use crate::notices::{About, Told};
use crate::{PassOn, words};

/// The app's Kotlin, and its context. Only a thread that Java began finds the app's own classes.
struct Kotlin {
    context: Global<JObject<'static>>,
    taking: Global<JClass<'static>>,
    waiting: Global<JClass<'static>>,
    ringing: Global<JClass<'static>>,
    keys: Global<JClass<'static>>,
    newer: Global<JClass<'static>>,
    lock: Global<JClass<'static>>,
}

static KOTLIN: OnceLock<Kotlin> = OnceLock::new();

/// Before the others, on the thread the app starts on.
pub fn begin(env: &mut Env, context: &JObject) -> jni::errors::Result<()> {
    let kotlin = Kotlin {
        context: env.new_global_ref(context)?,
        taking: class(env, jni_str!("app/spjall/Taking"))?,
        waiting: class(env, jni_str!("app/spjall/Waiting"))?,
        ringing: class(env, jni_str!("app/spjall/Ringing"))?,
        keys: class(env, jni_str!("app/spjall/Keys"))?,
        newer: class(env, jni_str!("app/spjall/Newer"))?,
        lock: class(env, jni_str!("app/spjall/Lock"))?,
    };
    // It may have begun while the app was closed.
    let _ = KOTLIN.set(kotlin);
    Ok(())
}

fn class(
    env: &mut Env,
    name: &jni::strings::JNIStr,
) -> jni::errors::Result<Global<JClass<'static>>> {
    let class = env.find_class(name)?;
    env.new_global_ref(class)
}

/// Asks Java something. What it throws is taken away again: the next question would end the app.
fn with<R>(ask: impl FnOnce(&mut Env, &'static Kotlin) -> jni::errors::Result<R>) -> Result<R> {
    let kotlin = KOTLIN.get().context("the app's Kotlin was not found")?;
    let vm = rune::android::java_vm().context("no app")?;
    // SAFETY: the process's own, which stays.
    let vm = unsafe { JavaVM::from_raw(vm.as_ptr().cast()) };
    Ok(vm.attach_current_thread(|env| {
        let done = ask(env, kotlin);
        if done.is_err() {
            env.exception_clear();
        }
        done
    })?)
}

/// Whether the phone has a code, a pattern or a password that opens it.
pub fn has_code() -> Result<bool> {
    with(|env, kotlin| {
        let keyguard = env.new_string("keyguard")?;
        let keyguard = env
            .call_method(
                &kotlin.context,
                jni_str!("getSystemService"),
                jni_sig!("(Ljava/lang/String;)Ljava/lang/Object;"),
                &[(&keyguard).into()],
            )?
            .l()?;
        env.call_method(keyguard, jni_str!("isDeviceSecure"), jni_sig!("()Z"), &[])?.z()
    })
}

/// An older Android only hides all of the app, whatever takes a picture of it.
static HIDES_ALL: AtomicBool = AtomicBool::new(false);

pub fn hides_all() -> bool {
    HIDES_ALL.load(Ordering::Relaxed)
}

/// Android makes a picture of the app when it is left, for the switcher between apps. `on` while
/// that is to show nothing.
pub fn hide(on: bool) {
    let done = with(|env, kotlin| {
        let (sig, how) = (jni_sig!("(Z)Z"), [on.into()]);
        env.call_static_method(&kotlin.lock, jni_str!("hide"), sig, &how)?.z()
    });
    let done = done.unwrap_or_else(|error| {
        log::warn!("the switcher between apps: {error:#}");
        false
    });
    HIDES_ALL.store(on && !done, Ordering::Relaxed);
}

/// Opens the phone's own camera for a photo, or for a video.
pub fn camera(film: bool, took: impl Fn(PathBuf) + Clone + Send + 'static) -> Box<dyn Fn()> {
    Box::new(move || {
        let took = took.clone();
        // They may take their time.
        std::thread::spawn(move || match take(film) {
            Ok(Some(path)) => took(path),
            Ok(None) => {}
            Err(error) => log::error!("what the camera took is lost: {error:#}"),
        });
    })
}

/// Nothing when they gave up.
fn take(film: bool) -> Result<Option<PathBuf>> {
    let name = if film { "video.mp4" } else { "photo.jpg" };
    let path = spjallapp_ui::place_for_photo(name)?;
    let there = opens_for(film, &path)?;
    if !there && let Some(place) = path.parent() {
        let _ = std::fs::remove_dir_all(place);
    }
    Ok(there.then_some(path))
}

fn opens_for(film: bool, path: &Path) -> Result<bool> {
    with(|env, kotlin| {
        let path = JString::from_str(env, path.to_string_lossy())?;
        let sig = jni_sig!("(ZLjava/lang/String;)Z");
        let how = [film.into(), (&path).into()];
        env.call_static_method(&kotlin.taking, jni_str!("take"), sig, &how)?.z()
    })
}

/// Hands a new version of the app to Android, which asks whether to take it.
pub fn install(file: &Path) -> Result<()> {
    with(|env, kotlin| {
        let file = JString::from_str(env, file.to_string_lossy())?;
        let sig = jni_sig!("(Landroid/content/Context;Ljava/lang/String;)V");
        let how = [(&kotlin.context).into(), (&file).into()];
        env.call_static_method(&kotlin.newer, jni_str!("install"), sig, &how)?.v()
    })
}

/// Rune only finds the phone's store for secrets when there is a window, and while the app is closed
/// there is none.
static CLOSED: AtomicBool = AtomicBool::new(false);

pub fn is_closed(on: bool) {
    CLOSED.store(on, Ordering::Relaxed);
}

/// What Rune keeps for this account, as it does it. Nothing when Rune can be asked itself.
pub fn secret(account: &str) -> Option<Result<Option<Vec<u8>>>> {
    CLOSED.load(Ordering::Relaxed).then(|| {
        use rune::credentials::android::{build_aad, encode_storage_key};
        let name = |error| anyhow!("{error}");
        let key = encode_storage_key(crate::ID, account).map_err(name)?;
        let bound = build_aad(crate::ID, account).map_err(name)?;
        with(|env, kotlin| {
            let (key, bound) = (JString::from_str(env, key)?, env.byte_array_from_slice(&bound)?);
            let sig = jni_sig!("(Landroid/content/Context;Ljava/lang/String;[B)[B");
            let how = [(&kotlin.context).into(), (&key).into(), (&bound).into()];
            let said = env.call_static_method(&kotlin.keys, jni_str!("read"), sig, &how)?.l()?;
            if said.is_null() {
                return Ok(None);
            }
            let said = env.cast_local::<JByteArray>(said)?;
            env.convert_byte_array(&said).map(Some)
        })
    })
}

/// Whether Android lets the app use the network while the phone sleeps.
pub fn may_wait() -> bool {
    let may = with(|env, kotlin| {
        let sig = jni_sig!("(Landroid/content/Context;)Z");
        let how = [(&kotlin.context).into()];
        env.call_static_method(&kotlin.waiting, jni_str!("may"), sig, &how)?.z()
    });
    may.unwrap_or_else(|error| {
        log::warn!("whether it may wait: {error:#}");
        false
    })
}

/// Has Android ask for that. Blocks until they have answered.
pub fn ask_to_wait() -> bool {
    let sig = jni_sig!("()Z");
    let said =
        with(|env, kotlin| env.call_static_method(&kotlin.waiting, jni_str!("ask"), sig, &[])?.z());
    said.unwrap_or_else(|error| {
        log::warn!("asking to wait: {error:#}");
        false
    })
}

fn wait(on: bool) {
    let done = with(|env, kotlin| {
        let sig = jni_sig!("(Landroid/content/Context;Z)V");
        let how = [(&kotlin.context).into(), on.into()];
        env.call_static_method(&kotlin.waiting, jni_str!("want"), sig, &how)?.v()
    });
    if let Err(error) = done {
        log::warn!("what comes while the app is closed: {error:#}");
    }
}

/// Whether messages and calls are to come while the app is closed: what somebody chose, on this
/// phone. It does unless they turned it off.
#[derive(Clone)]
pub struct Waits(PathBuf);

static WAITS: AtomicBool = AtomicBool::new(true);

impl Waits {
    pub fn new(file: PathBuf) -> Self {
        WAITS.store(!file.exists(), Ordering::Relaxed);
        Self(file)
    }

    pub fn now(&self) -> bool {
        WAITS.load(Ordering::Relaxed)
    }

    /// Whether it could be kept.
    pub fn keep(&self, on: bool) -> bool {
        let kept = match on {
            false => std::fs::write(&self.0, ""),
            true => match std::fs::remove_file(&self.0) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
                done => done,
            },
        };
        if let Err(error) = &kept {
            log::error!("whether to wait is not kept: {error}");
            return false;
        }
        WAITS.store(on, Ordering::Relaxed);
        true
    }
}

static HURRY: Mutex<Option<(Weak<Chat>, Weak<Notify>)>> = Mutex::new(None);

/// Whose connection [`hurry`] makes anew, and who hears of what was pressed.
pub fn hurries(chat: &Arc<Chat>, changed: &Arc<Notify>) {
    *HURRY.lock().unwrap() = Some((Arc::downgrade(chat), Arc::downgrade(changed)));
}

/// The phone woke up, or has another network.
pub fn hurry() {
    let chat = HURRY.lock().unwrap().as_ref().and_then(|(chat, _)| chat.upgrade());
    if let Some(chat) = chat {
        chat.hurry();
    }
}

/// Something was pressed where the phone shows a call.
struct Pressed {
    chat: ChatId,
    event: Arc<str>,
    yes: bool,
    at: Instant,
}

static PRESSED: Mutex<Vec<Pressed>> = Mutex::new(Vec::new());

/// How long the chats may take to know a call that was answered. The app may have to start first.
const COMES: Duration = Duration::from_secs(45);

pub fn pressed(chat: &str, event: &str, yes: bool) {
    let (chat, event) = (chat.into(), event.into());
    PRESSED.lock().unwrap().push(Pressed { chat, event, yes, at: Instant::now() });
    let changed = HURRY.lock().unwrap().as_ref().and_then(|(_, changed)| changed.upgrade());
    if let Some(changed) = changed {
        changed.notify_one();
    }
}

/// Calls for which the phone itself rings, as nobody looks at the app.
#[derive(Default)]
pub struct Outside {
    /// The invitation, for each chat.
    rung: HashMap<ChatId, Arc<str>>,
    /// They have said what they want with these.
    settled: Vec<Arc<str>>,
    waits: Option<bool>,
}

impl Outside {
    /// Nothing is to be heard from the app.
    pub fn is_quiet(&self) -> bool {
        !self.rung.is_empty() || !self.settled.is_empty()
    }

    pub(crate) fn look(
        &mut self,
        on: &PassOn,
        view: &View,
        look: &Look,
        focused: bool,
        told: &mut Told,
    ) {
        self.wait(on, view);
        self.settle(on, look);
        let here = focused || look.window.current.is_some();
        let calls = look.invited.iter().filter(|call| call.rings && !call.muted);
        let calls: HashMap<_, _> = calls.map(|call| (&call.chat, call)).collect();
        self.rung.retain(|chat, event| {
            let stays = !here && calls.get(chat).is_some_and(|call| call.event == *event);
            if !stays {
                over(chat);
            }
            stays
        });
        if here {
            return;
        }
        for (chat, call) in calls {
            if self.settled.contains(&call.event) || self.rung.contains_key(chat) {
                continue;
            }
            // One thing is enough on the screen.
            told.new.retain(|notice| notice.about != About::Call(chat.clone()));
            self.rung.insert(chat.clone(), call.event.clone());
            ring(chat, &call.event, &call.from.name, words::calling(call.video));
        }
    }

    /// The service that waits is there while somebody is signed in and wants it.
    fn wait(&mut self, on: &PassOn, view: &View) {
        let waits = match &view.stage {
            Stage::Ready { .. } => WAITS.load(Ordering::Relaxed),
            Stage::SignedOut { .. } => false,
            _ => return,
        };
        // While the app is closed the service is what this runs in.
        let before = self.waits.replace(waits).or(on.window.is_none().then_some(true));
        if before != Some(waits) {
            wait(waits);
        }
    }

    fn settle(&mut self, on: &PassOn, look: &Look) {
        let known = |event: &Arc<str>| look.invited.iter().any(|call| call.event == *event);
        self.settled.retain(known);
        PRESSED.lock().unwrap().retain(|pressed| {
            let Pressed { chat, event, yes, at } = pressed;
            if !known(event) {
                return at.elapsed() < COMES;
            }
            self.settled.push(event.clone());
            let (chat, event) = (chat.clone(), event.clone());
            if !yes {
                on.by_link.ask(CallAsk::Decline { chat, event });
                return false;
            }
            on.by_link.ask(CallAsk::Answer { chat: chat.clone(), event });
            if let Some(window) = &on.window {
                window.update(move |window, tx| window.pick(&chat, tx));
            }
            false
        });
    }
}

fn ring(chat: &ChatId, event: &str, name: &str, words: &str) {
    let done = with(|env, kotlin| {
        let mut java = |words: &str| JString::from_str(env, words);
        let (chat, event) = (java(&chat.to_string())?, java(event)?);
        let (name, words) = (java(name)?, java(words)?);
        let sig = jni_sig!(
            "(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)V"
        );
        let how = [
            (&kotlin.context).into(),
            (&chat).into(),
            (&event).into(),
            (&name).into(),
            (&words).into(),
        ];
        env.call_static_method(&kotlin.ringing, jni_str!("show"), sig, &how)?.v()
    });
    if let Err(error) = done {
        log::error!("a call rings, but nobody hears it: {error:#}");
    }
}

fn over(chat: &ChatId) {
    let done = with(|env, kotlin| {
        let chat = JString::from_str(env, chat.to_string())?;
        let sig = jni_sig!("(Landroid/content/Context;Ljava/lang/String;)V");
        let how = [(&kotlin.context).into(), (&chat).into()];
        env.call_static_method(&kotlin.ringing, jni_str!("over"), sig, &how)?.v()
    });
    if let Err(error) = done {
        log::warn!("a call that is over still rings: {error:#}");
    }
}
