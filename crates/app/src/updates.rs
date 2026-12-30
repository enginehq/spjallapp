//! New versions of the Mac app that is downloaded from spjall.app. Sparkle fetches them, checks who
//! made them and puts them in place; `scripts/distribute-mac.sh` packs it into the app. A copy that
//! is built at home comes without it and has nothing to look with.

use std::cell::RefCell;
use std::path::PathBuf;

use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyClass, AnyObject};
use objc2::{class, msg_send};
use objc2_foundation::NSString;

thread_local!(static UPDATER: RefCell<Option<Retained<AnyObject>>> = const { RefCell::new(None) });

fn sparkle() -> Option<PathBuf> {
    let app = std::env::current_exe().ok()?;
    let framework = app.parent()?.parent()?.join("Frameworks/Sparkle.framework");
    framework.is_dir().then_some(framework)
}

/// Whether this copy brings its own new versions.
pub fn here() -> bool {
    sparkle().is_some()
}

/// Looks for new versions now and then from here on, if this copy can. On the main thread, once the
/// app is there.
pub fn start() {
    let Some(framework) = sparkle() else { return };
    let path = NSString::from_str(&framework.to_string_lossy());
    // SAFETY: documented calls with the types they are documented with, on the main thread:
    // `-[NSBundle load]`, and Sparkle's `SPUStandardUpdaterController`, whose delegates may be nil.
    let updater = unsafe {
        let bundle: Option<Retained<AnyObject>> =
            msg_send![class!(NSBundle), bundleWithPath: &*path];
        let loaded = bundle.is_some_and(|b| msg_send![&*b, load]);
        let Some(class) = AnyClass::get(c"SPUStandardUpdaterController").filter(|_| loaded) else {
            log::error!("Sparkle did not load, so there will be no new versions");
            return;
        };
        let new: Allocated<AnyObject> = msg_send![class, alloc];
        let none: Option<&AnyObject> = None;
        let updater: Option<Retained<AnyObject>> = msg_send![
            new,
            initWithStartingUpdater: true,
            updaterDelegate: none,
            userDriverDelegate: none
        ];
        updater
    };
    UPDATER.set(updater);
}

/// Looks now, and shows what it finds.
pub fn check() {
    let Some(updater) = UPDATER.with_borrow(Clone::clone) else { return };
    // SAFETY: the action of Sparkle's own menu item, which takes any sender or none.
    unsafe {
        let none: Option<&AnyObject> = None;
        let _: () = msg_send![&*updater, checkForUpdates: none];
    }
}
