//! PAM: what the system itself asks whether a password is somebody's. It is part of nearly every
//! Linux, but not of all, so it is looked for when the app runs.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::Path;

use anyhow::{Context, Result, bail};
use libloading::{Library, Symbol};

const SUCCESS: c_int = 0;
const CONVERSATION: c_int = 19;
const ASKS_UNSEEN: c_int = 1;
const ASKS: c_int = 2;

/// `struct pam_message`.
#[repr(C)]
struct Message {
    kind: c_int,
    text: *const c_char,
}

/// `struct pam_response`. PAM frees both.
#[repr(C)]
struct Response {
    text: *mut c_char,
    unused: c_int,
}

/// `struct pam_conv`.
#[repr(C)]
struct Conversation {
    talk:
        unsafe extern "C" fn(c_int, *mut *const Message, *mut *mut Response, *mut c_void) -> c_int,
    ours: *mut c_void,
}

type Start = unsafe extern "C" fn(
    *const c_char,
    *const c_char,
    *const Conversation,
    *mut *mut c_void,
) -> c_int;
type Authenticate = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;
type End = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;

/// Answers every question for something unseen with the password.
unsafe extern "C" fn talk(
    count: c_int,
    messages: *mut *const Message,
    responses: *mut *mut Response,
    password: *mut c_void,
) -> c_int {
    let Ok(all) = usize::try_from(count) else { return CONVERSATION };
    if all == 0 || all > 32 {
        return CONVERSATION;
    }
    // SAFETY: PAM gives as many messages as it says, and frees what it gets. `password` is ours,
    // from `check`, which waits for this.
    unsafe {
        let made = libc::calloc(all, size_of::<Response>()).cast::<Response>();
        if made.is_null() {
            return CONVERSATION;
        }
        for i in 0..all {
            let kind = (**messages.add(i)).kind;
            if kind == ASKS_UNSEEN {
                (*made.add(i)).text = libc::strdup(password.cast());
            }
            // Something else than the password, which nobody is there to answer.
            if kind == ASKS || kind == ASKS_UNSEEN && (*made.add(i)).text.is_null() {
                for j in 0..i {
                    libc::free((*made.add(j)).text.cast());
                }
                libc::free(made.cast());
                return CONVERSATION;
            }
        }
        *responses = made;
    }
    SUCCESS
}

/// Which of the system's ways of asking is for whoever sits at the computer: Debian and Ubuntu have
/// the first, Fedora and Arch the second.
fn way() -> Option<&'static CStr> {
    let ways = [c"common-auth", c"system-auth", c"login"];
    let folders = ["/etc/pam.d", "/usr/lib/pam.d", "/usr/share/pam.d"];
    ways.into_iter().find(|way| {
        folders
            .iter()
            .any(|folder| way.to_str().is_ok_and(|way| Path::new(folder).join(way).is_file()))
    })
}

fn pam() -> Result<Library> {
    // SAFETY: the system's own, which does nothing when it is loaded.
    unsafe { Library::new("libpam.so.0") }.context("there is no PAM")
}

fn name() -> Result<CString> {
    // SAFETY: nobody else asks this at the same time but us, and it is copied at once.
    unsafe {
        let user = libc::getpwuid(libc::getuid());
        if user.is_null() {
            bail!("the system does not know who this is");
        }
        Ok(CStr::from_ptr((*user).pw_name).to_owned())
    }
}

/// Whether this computer can tell.
pub fn is_there() -> bool {
    way().is_some() && pam().is_ok()
}

/// Whether it is the password of whoever runs the app. `answer` is called from another thread: the
/// system takes its time over a wrong one.
pub fn ask(password: String, answer: impl Fn(bool) + Send + Sync + 'static) {
    let answer = std::sync::Arc::new(answer);
    let to = answer.clone();
    let asked = std::thread::Builder::new().name("lock".into()).spawn(move || {
        to(is_owner(&password).unwrap_or_else(|error| {
            log::warn!("asking for the password: {error:#}");
            false
        }))
    });
    if asked.is_err() {
        answer(false);
    }
}

fn is_owner(password: &str) -> Result<bool> {
    let way = way().context("PAM has no way of asking")?;
    let (pam, name) = (pam()?, name()?);
    // Nobody has one with a zero in it.
    let Ok(password) = CString::new(password) else { return Ok(false) };
    let conversation = Conversation { talk, ours: password.as_ptr() as *mut c_void };
    // SAFETY: the three as in PAM's headers. What they are given lives until the last has returned.
    unsafe {
        let start: Symbol<Start> = pam.get(b"pam_start\0")?;
        let authenticate: Symbol<Authenticate> = pam.get(b"pam_authenticate\0")?;
        let end: Symbol<End> = pam.get(b"pam_end\0")?;
        let mut handle = std::ptr::null_mut();
        let started = start(way.as_ptr(), name.as_ptr(), &conversation, &mut handle);
        if started != SUCCESS {
            bail!("PAM did not start ({started})");
        }
        let said = authenticate(handle, 0);
        end(handle, said);
        if said != SUCCESS {
            log::info!("it stays locked: {said}");
        }
        Ok(said == SUCCESS)
    }
}
