//! WebRTC's Java calls into WebRTC's C++ by name. The linker would drop those names, as nothing
//! here uses them, and the first call would crash.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android") {
        webrtc_sys_build::configure_jni_symbols().expect("the names that WebRTC's Java calls");
        // Without a name of its own the library is given the whole path of where it was built.
        println!("cargo:rustc-cdylib-link-arg=-Wl,-soname=libspjallapp_android.so");
    }
}
