//! Finding out whether it is whoever the device belongs to: the system asks for a face, a finger or
//! the device's own code, and tells only yes or no.

use std::path::PathBuf;
use std::time::Duration;

use block2::RcBlock;
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool};
use objc2_foundation::{NSError, NSString};

#[link(name = "LocalAuthentication", kind = "framework")]
unsafe extern "C" {}

/// `LAPolicyDeviceOwnerAuthentication`: the code will do where a face or a finger does not.
const OWNER: isize = 2;
/// `LAErrorPasscodeNotSet`.
const NO_CODE: isize = -5;

/// Why it cannot be asked, as Apple numbers it. Nothing when it can.
fn cannot(context: &AnyObject) -> Option<isize> {
    let mut error: *mut NSError = std::ptr::null_mut();
    // SAFETY: `-[LAContext canEvaluatePolicy:error:]` as in its header; the error is null or alive.
    unsafe {
        let can: bool = msg_send![context, canEvaluatePolicy: OWNER, error: &mut error];
        (!can).then(|| error.as_ref().map_or(0, NSError::code))
    }
}

fn context() -> Option<Retained<AnyObject>> {
    let class = AnyClass::get(c"LAContext")?;
    // SAFETY: `+[NSObject new]`.
    unsafe { msg_send![class, new] }
}

/// Whether this device can tell.
pub fn is_there() -> bool {
    context().is_some_and(|context| cannot(&context).is_none())
}

/// `answer` is called from another thread, or at once.
pub fn ask(answer: impl Fn(bool) + 'static) {
    let Some(context) = context() else { return answer(false) };
    if let Some(why) = cannot(&context) {
        // Whoever has taken the code off the device has opened it.
        return answer(why == NO_CODE);
    }
    // On a Mac "Spjallapp is trying to" stands before it.
    let reason = if cfg!(target_os = "macos") { "open your chats" } else { "Open your chats" };
    let alive = context.clone();
    let answer = RcBlock::new(move |yes: Bool, error: *mut NSError| {
        let _ = &alive;
        // SAFETY: null, or alive as long as this runs.
        if let Some(error) = unsafe { error.as_ref() } {
            log::info!("it stays locked: {}", error.localizedDescription());
        }
        answer(yes.as_bool());
    });
    // SAFETY: `-[LAContext evaluatePolicy:localizedReason:reply:]` as in its header.
    unsafe {
        let () = msg_send![
            &*context,
            evaluatePolicy: OWNER,
            localizedReason: &*NSString::from_str(reason),
            reply: &*answer,
        ];
    }
}

/// After how long the app locks, on this device.
#[derive(Clone)]
pub struct Kept(pub PathBuf);

impl Kept {
    pub fn now(&self) -> Option<Duration> {
        let kept = match std::fs::read_to_string(&self.0) {
            Ok(kept) => kept,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
            // It is there, so somebody wanted it to lock.
            Err(_) => String::new(),
        };
        Some(Duration::from_secs(kept.trim().parse().unwrap_or(0)))
    }

    /// Whether it could be kept.
    pub fn keep(&self, after: Option<Duration>) -> bool {
        let kept = match after {
            Some(after) => crate::telling::write(&self.0, &after.as_secs().to_string()),
            None => match std::fs::remove_file(&self.0) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
                done => done,
            },
        };
        if let Err(error) = &kept {
            log::error!("when to lock is not kept: {error}");
        }
        kept.is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_locks_the_next_time_as_well() {
        let home = tempfile::tempdir().unwrap();
        let kept = Kept(home.path().join("lock"));
        assert_eq!(kept.now(), None);
        for after in [Some(Duration::ZERO), Some(Duration::from_secs(900)), None, None] {
            assert!(kept.keep(after));
            assert_eq!(kept.now(), after);
        }
        std::fs::write(&kept.0, "?").unwrap();
        assert_eq!(kept.now(), Some(Duration::ZERO));
        let nowhere = Kept(home.path().join("none").join("lock"));
        assert!(!nowhere.keep(Some(Duration::ZERO)));
    }
}
