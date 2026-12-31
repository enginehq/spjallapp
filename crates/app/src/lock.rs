//! Finding out whether it is whoever the device belongs to: the system asks for a face, a finger or
//! the device's own code, and tells only yes or no. Linux asks nobody, so there we ask for the
//! password, and the system says whether it is that.

use std::path::PathBuf;
use std::time::Duration;

#[cfg_attr(any(target_os = "ios", target_os = "macos"), path = "lock/apple.rs")]
#[cfg_attr(windows, path = "lock/windows.rs")]
#[cfg_attr(target_os = "linux", path = "lock/linux.rs")]
#[cfg_attr(target_os = "android", path = "lock/android.rs")]
mod system;

pub use system::*;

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
