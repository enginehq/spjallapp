//! An end-to-end encrypted call: joining, publishing and receiving. It has no UI, and nothing
//! outside this crate needs to know how LiveKit is set up.

pub mod low_light;
#[cfg(target_os = "macos")]
pub mod mac;
pub mod publish;
pub mod room;
pub mod test_screen;

pub use publish::{Profile, VideoFeed, VideoKind};
pub use room::{Call, CallEvent, Join, RemoteVideo};

/// Wall-clock microseconds, as frames are stamped with when they are captured.
pub fn now_us() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_micros() as u64)
}
