//! Spjalla as Android loads it. `scripts/app-android.sh` puts it into an app.
#![cfg(target_os = "android")]

use anyhow::{Context, Result};
use jni::objects::{JObject, JString};
use jni::{Env, JavaVM};
use jni::{jni_sig, jni_str};
use rune::android::{application_context, java_vm};

rune::android_main!(start);

fn start() {
    // What tests say with `am start --esa args one,two`, here one to a line: see
    // kotlin/MainActivity.kt.
    let args = std::env::var("SPJALLA_ARGS").unwrap_or_default();
    rune::tooling::set_extra_args(args.lines().map(String::from).collect());
    // Nothing may be asked of a server before this works: that would end the app without a word.
    if let Err(error) = trust() {
        return spjalla_app::sorry(&error.context("Android does not say which servers to trust"));
    }
    // Each on its own: a phone that cannot make calls can still write.
    for (what, done) in [("calls", calls()), ("the notices' icon", icon())] {
        if let Err(error) = done {
            eprintln!("Android's part of {what}: {error:#}");
        }
    }
    spjalla_app::main();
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
    with(rustls_platform_verifier::android::init_with_env)
}

fn calls() -> Result<()> {
    let (vm, context) = java_vm().zip(application_context()).context("no app")?;
    // SAFETY: as above.
    unsafe { spjalla_meet::call::android::begin(vm.as_ptr(), context.as_ptr()) }
}

fn icon() -> Result<()> {
    with(|env, context| notice_icon(env, &context))
}

/// The app goes away for good: `MainActivity.bye` in Kotlin.
///
/// # Safety
///
/// Only for Java to call.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_is_spjalla_app_MainActivity_bye(
    _: *mut std::ffi::c_void,
    _: *mut std::ffi::c_void,
) {
    spjalla_app::bye();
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
