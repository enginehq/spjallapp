//! An end-to-end encrypted call: joining, publishing and receiving. It has no UI, and nothing
//! outside this crate needs to know how WebRTC is set up.

#[cfg(target_os = "android")]
pub mod android;
#[cfg(any(target_os = "macos", target_os = "ios"))]
pub mod apple;
mod call;
pub mod codecs;
mod connection;
mod engine;
#[cfg(any(windows, target_os = "linux", test))]
mod frames;
#[cfg(windows)]
mod hdr;
#[cfg(target_os = "ios")]
pub mod iphone;
mod keys;
#[cfg(target_os = "linux")]
pub mod linux;
pub mod low_light;
#[cfg(target_os = "macos")]
pub mod mac;
pub mod publish;
#[cfg(any(target_os = "linux", test))]
mod raw;
pub mod sound;
pub mod test_screen;
#[cfg(windows)]
pub mod windows;

#[cfg(target_os = "android")]
pub use android as phone;
pub use call::{Call, Line, Member, RemoteVideo, RemoteVoice, Scene, Seat};
pub use codecs::Codecs;
pub use connection::Sent;
#[cfg(target_os = "ios")]
pub use iphone as phone;
pub use keys::Keys;
/// What makes and shows pictures, for whoever does that.
pub use libwebrtc as webrtc;
pub use publish::{Profile, Track, VideoFeed, VideoKind};
pub use spjallapp_wire::{Kind, Why};

/// Told once when pictures stop coming before their capture was dropped: with what went wrong, or
/// with nothing when somebody stopped them in a window of the system.
pub type Ending = tokio::sync::oneshot::Sender<Option<anyhow::Error>>;
pub type Ended = tokio::sync::oneshot::Receiver<Option<anyhow::Error>>;

/// Whether what is being opened is still wanted. Opening a camera or a screen can take as long as
/// the system asks the user about it, and in the meantime they may have turned it off again: then
/// it must not come on for a moment after all. Copies say the same.
#[derive(Clone, Debug)]
pub struct Wanted(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl Default for Wanted {
    fn default() -> Self {
        Self(std::sync::Arc::new(true.into()))
    }
}

impl Wanted {
    /// For good.
    pub fn no_more(&self) {
        self.0.store(false, std::sync::atomic::Ordering::SeqCst);
    }

    pub fn is(&self) -> bool {
        self.0.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Fails when it is not wanted any more, for whoever is opening it.
    pub fn check(&self) -> anyhow::Result<()> {
        anyhow::ensure!(self.is(), "it was turned off while it was opened");
        Ok(())
    }

    /// Waits for an answer, `longest` at most and only while it is wanted. Nothing when none came.
    pub fn wait<T>(
        &self,
        answer: &std::sync::mpsc::Receiver<T>,
        longest: std::time::Duration,
    ) -> anyhow::Result<Option<T>> {
        use std::sync::mpsc::RecvTimeoutError;
        const LOOK: std::time::Duration = std::time::Duration::from_millis(50);
        let until = std::time::Instant::now() + longest;
        loop {
            self.check()?;
            let left = until.saturating_duration_since(std::time::Instant::now());
            match answer.recv_timeout(left.min(LOOK)) {
                Ok(answer) => return Ok(Some(answer)),
                Err(RecvTimeoutError::Disconnected) => return Ok(None),
                Err(RecvTimeoutError::Timeout) if left.is_zero() => return Ok(None),
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }
}

/// What the system lets an app use only when the user agrees.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Use {
    Microphone,
    Camera,
}

/// Whether the user lets us.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum May {
    Yes,
    /// They have not been asked yet.
    Unasked,
    /// The system does not ask again: they have to go to its settings.
    No,
}

/// Whoever was asked what to share chose nothing. That is no trouble worth telling them of.
#[derive(Clone, Copy, Debug)]
pub struct NothingChosen;

impl std::fmt::Display for NothingChosen {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("nothing was chosen")
    }
}

impl std::error::Error for NothingChosen {}

/// Wall-clock microseconds, as frames are stamped with when they are captured.
pub fn now_us() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_micros() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    #[test]
    fn nobody_waits_for_what_is_not_wanted_any_more() {
        let wanted = Wanted::default();
        let (say, answer) = mpsc::channel();
        say.send(1).unwrap();
        assert_eq!(wanted.wait(&answer, Duration::from_secs(60)).unwrap(), Some(1));
        assert_eq!(wanted.wait(&answer, Duration::from_millis(60)).unwrap(), None);
        let start = Instant::now();
        std::thread::scope(|threads| {
            threads.spawn(|| {
                std::thread::sleep(Duration::from_millis(100));
                wanted.clone().no_more();
            });
            assert!(wanted.wait(&answer, Duration::from_secs(60)).is_err());
        });
        assert!(start.elapsed() < Duration::from_secs(5));
        say.send(2).unwrap();
        assert!(wanted.wait(&answer, Duration::from_secs(60)).is_err(), "also when it comes now");
    }
}
