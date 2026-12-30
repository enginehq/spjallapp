//! What the app itself needs of an iPhone.

use std::path::{Path, PathBuf};

use anyhow::{Result, anyhow, bail};
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject};
use objc2_core_foundation::{CFDictionary, CFString, CFType, CGRect};
use objc2_foundation::{
    NSArray, NSFileManager, NSNumber, NSSet, NSString, NSURL, NSURLIsExcludedFromBackupKey,
};
use objc2_security::*;

/// Has the Keychain keep what Rune wrote there on this phone only: in a backup it would be on the
/// next phone as well, and both would be the same device to everybody else. It can be read while
/// the phone is locked, once somebody has unlocked it since it was turned on: iOS starts apps ahead
/// of time, also then, and a call goes on when the phone is locked.
pub fn stays_here(account: &str) -> Result<()> {
    let (service, account) = (CFString::from_str(crate::ID), CFString::from_str(account));
    // SAFETY: constants of Security, and dictionaries of the types it asks for.
    let status = unsafe {
        let item = CFDictionary::<CFString, CFType>::from_slices(
            &[kSecClass, kSecAttrService, kSecAttrAccount],
            &[kSecClassGenericPassword, &service, &account],
        );
        let to = CFDictionary::<CFString, CFType>::from_slices(
            &[kSecAttrAccessible],
            &[kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly],
        );
        SecItemUpdate(item.as_opaque(), to.as_opaque())
    };
    if status != errSecSuccess {
        bail!("the Keychain does not keep it on this phone only ({status})");
    }
    Ok(())
}

/// Keeps a folder, and all that is ever put in it, out of backups.
pub fn not_in_backups(folder: &Path) -> Result<()> {
    let folder = NSString::from_str(&folder.to_string_lossy());
    let folder = NSURL::fileURLWithPath_isDirectory(&folder, true);
    let yes = NSNumber::new_bool(true);
    // SAFETY: a constant of Foundation, and the value is of the type that belongs to it.
    let done =
        unsafe { folder.setResourceValue_forKey_error(Some(&yes), NSURLIsExcludedFromBackupKey) };
    done.map_err(|error| anyhow!("{}", error.localizedDescription()))
}

/// Where the part of the app that writes notices looks for a copy of the keys. Nothing when Apple
/// does not know that the two belong together, as in a build for trying things.
pub fn spare(account: &str) -> Option<PathBuf> {
    let shared = NSString::from_str(spjallapp_push::SHARED);
    let shared = NSFileManager::defaultManager()
        .containerURLForSecurityApplicationGroupIdentifier(&shared)
        .and_then(|shared| shared.path());
    let Some(shared) = shared else {
        log::warn!("notices will not say what a message says");
        return None;
    };
    let all = PathBuf::from(shared.to_string()).join(spjallapp_push::SPARE);
    let made =
        std::fs::create_dir_all(&all).map_err(Into::into).and_then(|()| not_in_backups(&all));
    if let Err(error) = made {
        log::error!("no copy of the keys, as it would go into backups: {error:#}");
        return None;
    }
    Some(all.join(account))
}

/// Puts something plain over the whole window, or takes it away. iOS makes a picture of the app when
/// it is left, for the switcher, and keeps it on the disk.
pub fn cover(on: bool) {
    /// Only this view has it.
    const TAG: isize = 0x5370_616c;
    // SAFETY: called where Rune calls the app, which is the main thread, with the methods as UIKit's
    // headers have them.
    unsafe {
        let (Some(view), Some(color)) = (AnyClass::get(c"UIView"), AnyClass::get(c"UIColor"))
        else {
            return;
        };
        for window in windows() {
            let old: Option<Retained<AnyObject>> = msg_send![&*window, viewWithTag: TAG];
            if let Some(old) = old {
                let () = msg_send![&*old, removeFromSuperview];
            }
            if on {
                let all: CGRect = msg_send![&*window, bounds];
                let new: Retained<AnyObject> = msg_send![view, new];
                let color: Retained<AnyObject> = msg_send![color, systemBackgroundColor];
                let () = msg_send![&*new, setFrame: all];
                let () = msg_send![&*new, setBackgroundColor: &*color];
                let () = msg_send![&*new, setTag: TAG];
                let () = msg_send![&*window, addSubview: &*new];
            }
        }
    }
}

/// Light, dark or as the system is. Rune sees it as what the system says, and so do the clock above
/// the app and the keyboard.
pub fn look(scheme: rune::ColorScheme) {
    // `UIUserInterfaceStyle`.
    let style: isize = match scheme {
        rune::ColorScheme::System => 0,
        rune::ColorScheme::Light => 1,
        rune::ColorScheme::Dark => 2,
    };
    // SAFETY: as in `cover`.
    unsafe {
        for window in windows() {
            let now: isize = msg_send![&*window, overrideUserInterfaceStyle];
            if now != style {
                let () = msg_send![&*window, setOverrideUserInterfaceStyle: style];
            }
        }
    }
}

/// The app's own.
///
/// # Safety
///
/// Only on the main thread.
unsafe fn windows() -> Vec<Retained<AnyObject>> {
    let Some(app) = AnyClass::get(c"UIApplication") else { return Vec::new() };
    let mut all = Vec::new();
    // SAFETY: documented methods with the types they are documented with.
    unsafe {
        // Nothing before the app runs.
        let app: Option<Retained<AnyObject>> = msg_send![app, sharedApplication];
        let Some(app) = app else { return all };
        let scenes: Retained<NSSet<AnyObject>> = msg_send![&*app, connectedScenes];
        for scene in scenes.iter() {
            let windows: Retained<NSArray<AnyObject>> = msg_send![&*scene, windows];
            all.extend(windows.iter());
        }
    }
    all
}
