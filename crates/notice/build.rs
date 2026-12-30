//! An extension has no `main`: Apple's own function starts it, and looks up the class that its
//! Info.plist names.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=SPJALLAPP_NOTICE_RIGHTS");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("ios") {
        return;
    }
    for arg in ["-Wl,-e,_NSExtensionMain", "-Wl,-application_extension"] {
        println!("cargo:rustc-link-arg-bins={arg}");
    }
    // For the simulator, see scripts/app-ios.sh.
    if let Ok(rights) = std::env::var("SPJALLAPP_NOTICE_RIGHTS") {
        println!("cargo:rerun-if-changed={rights}");
        println!("cargo:rustc-link-arg-bins=-Wl,-sectcreate,__TEXT,__entitlements,{rights}");
    }
}
