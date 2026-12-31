//! Spjallapp as Android loads it. `scripts/app-android.sh` puts it into an app.
#![cfg(target_os = "android")]

use anyhow::{Context, Result};
use jni::objects::{JClass, JObject, JString};
use jni::{Env, EnvUnowned, JavaVM, Outcome, jni_sig, jni_str};
use rune::android::{application_context, java_vm};
use spjallapp::{android, waiting};

rune::android_main!(start);

fn start() {
    // What tests say with `am start --esa args one,two`, here one to a line: see
    // kotlin/MainActivity.kt.
    let args = std::env::var("SPJALLAPP_ARGS").unwrap_or_default();
    rune::tooling::set_extra_args(args.lines().map(String::from).collect());
    // Nothing may be asked of a server before this works: that would end the app without a word.
    if let Err(error) = begin().and_then(|()| trust()) {
        return spjallapp::sorry(&error.context("Android does not say which servers to trust"));
    }
    // Each on its own: a phone that cannot make calls can still write.
    for (what, done) in [("calls", calls()), ("the notices' icon", icon())] {
        if let Err(error) = done {
            eprintln!("Android's part of {what}: {error:#}");
        }
    }
    spjallapp::main();
}

fn begin() -> Result<()> {
    with(|env, context| android::begin(env, &context))
}

/// Asks Java something. What it throws is taken away again: the next question would end the app.
fn with(ask: impl FnOnce(&mut Env, JObject) -> jni::errors::Result<()>) -> Result<()> {
    let (vm, context) = java_vm().zip(application_context()).context("no app")?;
    // SAFETY: Rune keeps both for as long as the app runs.
    unsafe {
        JavaVM::from_raw(vm.as_ptr().cast()).attach_current_thread(|env| {
            let context = JObject::from_raw(env, context.as_ptr().cast());
            let done = ask(env, context);
            if done.is_err() {
                env.exception_clear();
            }
            done
        })?;
    }
    Ok(())
}

fn trust() -> Result<()> {
    with(|env, context| rustls_platform_verifier::android::init_with_env(env, context))
}

fn calls() -> Result<()> {
    let (vm, context) = java_vm().zip(application_context()).context("no app")?;
    // SAFETY: as above.
    unsafe { spjallapp_meet::call::android::begin(vm.as_ptr(), context.as_ptr()) }
}

fn icon() -> Result<()> {
    with(|env, context| notice_icon(env, &context))
}

/// The app goes away for good: `MainActivity.bye` in Kotlin.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_spjall_MainActivity_bye(_: EnvUnowned, _: JObject) {
    spjallapp::bye();
}

/// The chats go on without a window: `Waiting.start` in Kotlin. Says whether they do.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_spjall_Waiting_start<'a>(
    mut env: EnvUnowned<'a>,
    _: JClass<'a>,
    context: JObject<'a>,
    files: JString<'a>,
) -> bool {
    let begun = env.with_env(|env| -> Result<(), anyhow::Error> {
        android::begin(env, &context)?;
        rustls_platform_verifier::android::init_with_env(env, context)?;
        waiting::start(files.to_string().as_ref())
    });
    match begun.into_outcome() {
        Outcome::Ok(()) => true,
        Outcome::Err(error) => {
            eprintln!("nothing comes while the app is closed: {error:#}");
            false
        }
        Outcome::Panic(_) => false,
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_spjall_Waiting_stop(_: EnvUnowned, _: JClass) {
    waiting::stop();
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_app_spjall_Waiting_hurry(_: EnvUnowned, _: JClass) {
    android::hurry();
}

/// Something was pressed where the phone shows a call: `Ringing.answer` in Kotlin.
#[unsafe(no_mangle)]
pub extern "system" fn Java_app_spjall_Ringing_answer<'a>(
    mut env: EnvUnowned<'a>,
    _: JClass<'a>,
    chat: JString<'a>,
    event: JString<'a>,
    yes: bool,
) {
    let _ = env.with_env(|_| -> Result<(), anyhow::Error> {
        android::pressed(&chat.to_string(), &event.to_string(), yes);
        Ok(())
    });
}

/// Notices have the bubble alone beside them: Android makes everything of an icon that is not
/// empty white, and of the app's own that leaves a white disc.
fn notice_icon(env: &mut Env, context: &JObject) -> jni::errors::Result<()> {
    let resources = env
        .call_method(
            context,
            jni_str!("getResources"),
            jni_sig!("()Landroid/content/res/Resources;"),
            &[],
        )?
        .l()?;
    let app = env
        .call_method(context, jni_str!("getPackageName"), jni_sig!("()Ljava/lang/String;"), &[])?
        .l()?;
    let name = JString::from_str(env, "in_a_call")?;
    let kind = JString::from_str(env, "drawable")?;
    let id = env
        .call_method(
            &resources,
            jni_str!("getIdentifier"),
            jni_sig!("(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)I"),
            &[(&name).into(), (&kind).into(), (&app).into()],
        )?
        .i()?;
    rune_notify::android::set_small_icon(id);
    Ok(())
}
