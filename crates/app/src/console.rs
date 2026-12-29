//! An app with windows has no console on Windows, so what it says would be lost.

use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
use windows::core::{HSTRING, w};

/// Writes to the terminal that the app was started from, when it was.
pub fn join() {
    // SAFETY: it takes no pointers. It fails when there is none, and then there is nothing to do.
    let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
}

/// Says why the app does not start.
pub fn sorry(error: &anyhow::Error) {
    let text = HSTRING::from(format!("{error:#}"));
    // SAFETY: both texts live until it returns, which is when it has been read.
    unsafe { MessageBoxW(None, &text, w!("Spjallapp"), MB_OK | MB_ICONERROR) };
}
