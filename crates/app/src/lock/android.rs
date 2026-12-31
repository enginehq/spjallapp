//! A finger, a face or the phone's own code. The question itself is Rune's.

use rune::UserPresenceError;
use rune::{AppHandle, UserPresenceOptions};
use spjallapp_ui::Window;

/// Whether this phone can tell: only when it has a code of its own.
pub fn is_there() -> bool {
    crate::android::has_code().unwrap_or_else(|error| {
        log::warn!("whether the phone has a code: {error:#}");
        false
    })
}

/// The answer goes to the window.
pub fn ask(handle: &AppHandle<Window>) {
    handle.update(|_, tx| {
        let words = UserPresenceOptions::new("Open your chats");
        tx.request_user_presence(words, |window: &mut Window, said, _| {
            if let Err(error) = &said {
                log::info!("it stays locked: {error:?}");
            }
            // Whoever has taken the code off the phone has opened it.
            window.knows_me(matches!(said, Ok(()) | Err(UserPresenceError::NotEnrolled)));
        });
    });
}
