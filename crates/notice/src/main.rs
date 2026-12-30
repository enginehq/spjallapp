//! The part of the app that an iPhone starts for a notice, before it is shown. The app itself may be
//! closed. It writes in who the notice is from and what it says, see `peek` in the chats. It has half
//! a minute and 24 MB, and the phone shows what Apple brought if nothing comes.

#![cfg_attr(target_os = "ios", no_main)]

#[cfg(target_os = "ios")]
mod notice;

#[cfg(not(target_os = "ios"))]
fn main() {
    eprintln!("only for iPhones: scripts/app-ios.sh puts it into the app");
}
