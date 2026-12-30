//! Puts the icon into the Windows app, and what it may do into the one for the iPhone's simulator.
//! The icon is written here, as a Mac has no compiler for resources and the
//! format is small.

use std::path::Path;

const ICON: u16 = 3;
const GROUP_ICON: u16 = 14;
/// What `main.rs` asks for it by; Explorer shows the first there is.
const ID: u16 = 1;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=icon/icon.ico");
    let is = |name: &str, value: &str| std::env::var(name).is_ok_and(|v| v == value);
    if is("CARGO_CFG_TARGET_OS", "windows") && is("CARGO_CFG_TARGET_ENV", "msvc") {
        let icon = std::fs::read("icon/icon.ico").expect("icon/icon.ico");
        let out = Path::new(&std::env::var("OUT_DIR").expect("OUT_DIR")).join("icon.res");
        std::fs::write(&out, resources(&icon)).expect("writing icon.res");
        println!("cargo:rustc-link-arg-bins={}", out.display());
    }
    // For the iPhone's simulator, see scripts/app-ios.sh.
    println!("cargo:rerun-if-env-changed=SPJALLAPP_RIGHTS");
    if is("CARGO_CFG_TARGET_OS", "ios")
        && let Ok(rights) = std::env::var("SPJALLAPP_RIGHTS")
    {
        println!("cargo:rerun-if-changed={rights}");
        println!("cargo:rustc-link-arg-bins=-Wl,-sectcreate,__TEXT,__entitlements,{rights}");
    }
}

/// An .ico file as resources: every picture on its own, and a list of them that is the list at the
/// start of the file, with each picture's number in place of where it begins.
fn resources(ico: &[u8]) -> Vec<u8> {
    let u16_at = |at: usize| u16::from_le_bytes(ico[at..at + 2].try_into().unwrap());
    let u32_at = |at: usize| u32::from_le_bytes(ico[at..at + 4].try_into().unwrap()) as usize;
    // The file begins with an empty resource.
    let mut res = resource(0, 0, 0, &[]);
    let mut list = ico[..6].to_vec();
    for number in 1..=u16_at(4) {
        let entry = 6 + 16 * (usize::from(number) - 1);
        let (size, start) = (u32_at(entry + 8), u32_at(entry + 12));
        res.extend(resource(ICON, number, 0x1010, &ico[start..start + size]));
        list.extend(&ico[entry..entry + 12]);
        list.extend(number.to_le_bytes());
    }
    res.extend(resource(GROUP_ICON, ID, 0x1030, &list));
    res
}

fn resource(kind: u16, id: u16, flags: u16, data: &[u8]) -> Vec<u8> {
    let mut all = Vec::new();
    all.extend((data.len() as u32).to_le_bytes());
    all.extend(32u32.to_le_bytes());
    // A number and not a name.
    for word in [0xffff, kind, 0xffff, id] {
        all.extend(word.to_le_bytes());
    }
    all.extend(0u32.to_le_bytes());
    all.extend(flags.to_le_bytes());
    all.extend([0; 10]);
    all.extend(data);
    all.resize(all.len().next_multiple_of(4), 0);
    all
}
