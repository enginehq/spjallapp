//! What the app itself needs of an iPhone.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, NSObject};
use objc2::{AnyThread, DefinedClass, define_class, msg_send};
use objc2_core_foundation::{CFDictionary, CFString, CFType, CGRect};
use objc2_foundation::{
    NSArray, NSData, NSDictionary, NSFileManager, NSNumber, NSSet, NSString, NSURL,
    NSURLIsExcludedFromBackupKey,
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

/// The folder that the part of the app that writes notices sees too.
pub fn shared() -> Option<PathBuf> {
    let shared = NSString::from_str(spjallapp_push::SHARED);
    let shared = NSFileManager::defaultManager()
        .containerURLForSecurityApplicationGroupIdentifier(&shared)?;
    Some(PathBuf::from(shared.path()?.to_string()))
}

/// Where the part of the app that writes notices looks for a copy of the keys. Nothing when Apple
/// does not know that the two belong together, as in a build for trying things.
pub fn spare(account: &str) -> Option<PathBuf> {
    let Some(shared) = shared() else {
        log::warn!("notices will not say what a message says");
        return None;
    };
    let all = shared.join(spjallapp_push::SPARE);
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

// What the system's camera gives, and where it goes.
#[link(name = "UIKit", kind = "framework")]
unsafe extern "C-unwind" {
    fn UIImageJPEGRepresentation(image: &AnyObject, quality: f64) -> *mut NSData;
}

define_class!(
    // SAFETY: `NSObject` can be subclassed, and this has no Drop of its own.
    #[unsafe(super(NSObject))]
    #[name = "SpjallappCamera"]
    #[ivars = Box<dyn Fn(PathBuf)>]
    struct Taken;

    impl Taken {
        #[unsafe(method(imagePickerController:didFinishPickingMediaWithInfo:))]
        fn took(&self, camera: &AnyObject, info: &NSDictionary<NSString, AnyObject>) {
            put_away(camera);
            match keep_taken(info) {
                Ok(path) => (self.ivars())(path),
                Err(error) => log::error!("what the camera took is lost: {error:#}"),
            }
        }

        #[unsafe(method(imagePickerControllerDidCancel:))]
        fn gave_up(&self, camera: &AnyObject) {
            put_away(camera);
        }
    }
);

fn put_away(camera: &AnyObject) {
    let none: Option<&AnyObject> = None;
    // SAFETY: a view controller, on the main thread, where UIKit calls its delegates.
    unsafe {
        let () = msg_send![camera, dismissViewControllerAnimated: true, completion: none];
    }
}

fn keep_taken(info: &NSDictionary<NSString, AnyObject>) -> Result<PathBuf> {
    // These names are the values of UIKit's constants.
    let part = |name| info.objectForKey(&NSString::from_str(name));
    if let Some(film) = part("UIImagePickerControllerMediaURL") {
        let film = film.downcast::<NSURL>().map_err(|_| anyhow!("it is nowhere"))?;
        let film = film.path().context("it is nowhere")?.to_string();
        let path = spjallapp_ui::place_for_photo("video.mov")?;
        std::fs::copy(&film, &path)?;
        let _ = std::fs::remove_file(&film);
        return Ok(path);
    }
    let photo = part("UIImagePickerControllerOriginalImage").context("there is no picture")?;
    // SAFETY: that is a `UIImage`, and what comes back is null or alive until the pool drains.
    let photo = unsafe { Retained::retain(UIImageJPEGRepresentation(&photo, 0.9)) };
    let path = spjallapp_ui::place_for_photo("photo.jpg")?;
    std::fs::write(&path, photo.context("it could not be packed")?.to_vec())?;
    Ok(path)
}

/// `UIImagePickerControllerSourceTypeCamera`.
const CAMERA: isize = 1;

/// Opens the system's own camera, for a photo or a video. Nothing where there is none.
pub fn camera(took: impl Fn(PathBuf) + 'static) -> Option<Box<dyn Fn()>> {
    let class = AnyClass::get(c"UIImagePickerController")?;
    // SAFETY: UIKit's methods as in its headers, on the main thread.
    let there: bool = unsafe { msg_send![class, isSourceTypeAvailable: CAMERA] };
    if !there {
        return None;
    }
    let taken = Taken::alloc().set_ivars(Box::new(took) as Box<dyn Fn(PathBuf)>);
    // SAFETY: `-[NSObject init]`.
    let taken: Retained<Taken> = unsafe { msg_send![super(taken), init] };
    Some(Box::new(move || {
        let kinds = ["public.image", "public.movie"].map(NSString::from_str);
        // SAFETY: as above. The camera does not keep its delegate alive, which is kept here.
        unsafe {
            let camera: Retained<AnyObject> = msg_send![class, new];
            let () = msg_send![&*camera, setSourceType: CAMERA];
            let () = msg_send![&*camera, setMediaTypes: &*NSArray::from_retained_slice(&kinds)];
            // `UIImagePickerControllerQualityTypeHigh`.
            let () = msg_send![&*camera, setVideoQuality: 0isize];
            let () = msg_send![&*camera, setDelegate: &*taken];
            let Some(top) = top() else { return log::error!("no window for the camera") };
            let none: Option<&AnyObject> = None;
            let () = msg_send![
                &*top,
                presentViewController: &*camera,
                animated: true,
                completion: none,
            ];
        }
    }))
}

/// What is in front in the app's window.
///
/// # Safety
///
/// Only on the main thread.
unsafe fn top() -> Option<Retained<AnyObject>> {
    // SAFETY: documented properties of `UIWindow` and `UIViewController`.
    unsafe {
        let key = |window: &Retained<AnyObject>| -> bool { msg_send![&**window, isKeyWindow] };
        let window = windows().into_iter().find(key)?;
        let mut top: Option<Retained<AnyObject>> = msg_send![&*window, rootViewController];
        while let Some(next) =
            top.as_ref().and_then(|top| msg_send![&**top, presentedViewController])
        {
            top = Some(next);
        }
        top
    }
}
