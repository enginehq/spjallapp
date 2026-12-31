//! Windows Hello: a face, a finger or the PIN.

use windows::Security::Credentials::UI::{
    UserConsentVerificationResult, UserConsentVerifier, UserConsentVerifierAvailability,
};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::WinRT::IUserConsentVerifierInterop;
use windows::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;
use windows::core::{HSTRING, Result, factory};
use windows_future::IAsyncOperation;

fn now() -> Result<UserConsentVerifierAvailability> {
    UserConsentVerifier::CheckAvailabilityAsync()?.join()
}

/// Windows answers on a thread that waits for nothing else.
fn apart<R: Send + 'static>(what: impl FnOnce() -> R + Send + 'static) -> Option<R> {
    std::thread::Builder::new().name("lock".into()).spawn(what).ok()?.join().ok()
}

/// Whether this computer can tell. Not when no PIN was ever chosen.
pub fn is_there() -> bool {
    let now = apart(|| now().inspect_err(|error| log::warn!("Windows Hello: {error}")));
    matches!(now, Some(Ok(now)) if now == UserConsentVerifierAvailability::Available)
}

/// `answer` is called from another thread.
pub fn ask(answer: impl Fn(bool) + Send + Sync + 'static) {
    // The question belongs to our window, or it would come up behind it.
    // SAFETY: asks nothing of us. It is the window of this thread, or none.
    let window = unsafe { GetActiveWindow() }.0 as isize;
    let answer = std::sync::Arc::new(answer);
    let to = answer.clone();
    let asked = std::thread::Builder::new().name("lock".into()).spawn(move || {
        to(is_owner(window).unwrap_or_else(|error| {
            log::warn!("Windows Hello: {error}");
            false
        }))
    });
    if asked.is_err() {
        answer(false);
    }
}

fn is_owner(window: isize) -> Result<bool> {
    let now = now()?;
    // Whoever has turned Windows Hello off has said there who they are.
    if [
        UserConsentVerifierAvailability::NotConfiguredForUser,
        UserConsentVerifierAvailability::DisabledByPolicy,
    ]
    .contains(&now)
    {
        return Ok(true);
    }
    let words = HSTRING::from("Open your chats");
    let asked = if window == 0 {
        UserConsentVerifier::RequestVerificationAsync(&words)?
    } else {
        let asks = factory::<UserConsentVerifier, IUserConsentVerifierInterop>()?;
        // SAFETY: the window is ours, and this is what the call gives back.
        unsafe {
            asks.RequestVerificationForWindowAsync::<IAsyncOperation<UserConsentVerificationResult>>(
                HWND(window as *mut _),
                &words,
            )?
        }
    };
    let said = asked.join()?;
    if said != UserConsentVerificationResult::Verified {
        log::info!("it stays locked: {}", said.0);
    }
    Ok(said == UserConsentVerificationResult::Verified)
}
