//! What Apple calls, and what this needs of the phone.

use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, Ordering};

use anyhow::{Context, Result, bail};
use block2::{DynBlock, RcBlock};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject};
use objc2::{ClassType, define_class, extern_class, msg_send};
use objc2_core_foundation::{CFData, CFDictionary, CFRetained, CFString, CFType, kCFBooleanTrue};
use objc2_foundation::{NSDictionary, NSFileManager, NSString};
use objc2_security::*;
use spjallapp_chat::{Key, Said, Secrets, peek};
use spjallapp_push::{SEALED, SHARED, SPARE, TELLING, Telling};

/// As in the app.
const ID: &str = "app.spjall";
const ACCOUNT: &str = "main";

#[link(name = "UserNotifications", kind = "framework")]
unsafe extern "C" {}

extern_class!(
    #[unsafe(super(NSObject))]
    #[name = "UNNotificationServiceExtension"]
    struct Service;
);

define_class!(
    // SAFETY: Apple made that class to be subclassed, and this has no Drop of its own.
    #[unsafe(super(Service))]
    #[name = "SpjallappNotice"]
    struct Notice;

    impl Notice {
        #[unsafe(method(didReceiveNotificationRequest:withContentHandler:))]
        fn brought(&self, request: &AnyObject, show: &DynBlock<dyn Fn(*mut AnyObject)>) {
            // SAFETY: the properties and methods are as in Apple's headers.
            let (content, sealed) = unsafe {
                let content: Retained<AnyObject> = msg_send![request, content];
                let content: Retained<AnyObject> = msg_send![&*content, mutableCopy];
                let all: Retained<NSDictionary<NSString, AnyObject>> = msg_send![&*content, userInfo];
                (content, all.objectForKey(&NSString::from_str(SEALED)))
            };
            let sealed = sealed.and_then(|sealed| sealed.downcast::<NSString>().ok());
            let answer = Answer { show: show.copy(), content };
            let telling = telling();
            if !telling.sound {
                answer.is_quiet();
            }
            let Some(sealed) = sealed.map(|sealed| sealed.to_string()) else { return };
            // Whatever goes wrong, the answer is given when it is dropped.
            std::thread::spawn(move || {
                let mut answer = answer;
                match said(&sealed, telling.words) {
                    Ok(said) => answer.says(&said),
                    Err(error) => eprintln!("a notice stays as it came: {error:#}"),
                }
            });
        }
    }
);

/// Apple only finds a class that is there already, and nobody else would make it.
#[used]
#[unsafe(link_section = "__DATA,__mod_init_func")]
static BEGIN: extern "C" fn() = {
    extern "C" fn begin() {
        let _ = Notice::class();
    }
    begin
};

/// Shows the notice when it goes, once.
struct Answer {
    show: RcBlock<dyn Fn(*mut AnyObject)>,
    content: Retained<AnyObject>,
}

// SAFETY: Apple lets any thread give the answer, and nobody else has the content.
unsafe impl Send for Answer {}

impl Answer {
    fn is_quiet(&self) {
        let none: Option<&AnyObject> = None;
        // SAFETY: as in `says`. The sound may be nothing.
        unsafe {
            let () = msg_send![&*self.content, setSound: none];
        }
    }

    fn says(&mut self, said: &Said) {
        let (title, text) = (NSString::from_str(&said.title), NSString::from_str(&said.text));
        // SAFETY: a `UNMutableNotificationContent`, whose properties these are.
        unsafe {
            let () = msg_send![&*self.content, setTitle: &*title];
            let () = msg_send![&*self.content, setBody: &*text];
        }
    }
}

impl Drop for Answer {
    fn drop(&mut self) {
        self.show.call((Retained::as_ptr(&self.content).cast_mut(),));
    }
}

/// The folder that the app shares with this.
fn shared() -> Option<PathBuf> {
    let shared = NSFileManager::defaultManager()
        .containerURLForSecurityApplicationGroupIdentifier(&NSString::from_str(SHARED))?;
    Some(PathBuf::from(shared.path()?.to_string()))
}

/// What somebody chose in the app's settings.
fn telling() -> Telling {
    let chosen = shared().and_then(|shared| std::fs::read_to_string(shared.join(TELLING)).ok());
    chosen.map_or(Telling::default(), |chosen| Telling::read(&chosen))
}

fn said(sealed: &str, words: bool) -> Result<Said> {
    let key = Item(format!("{ACCOUNT} push")).read()?.context("there is no key for notices")?;
    let key = Key::read(std::str::from_utf8(&key)?).context("the key for notices is damaged")?;
    let news = key.open(sealed).context("it is not from our server")?;
    let shared = shared().context("there is no folder to share with the app")?;
    let spare = shared.join(SPARE).join(ACCOUNT);
    let desk = desk();
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let said = runtime.block_on(peek(&news, words, &Item(ACCOUNT.into()), &spare, &desk));
    // It closes what it has open there.
    drop(runtime);
    let _ = std::fs::remove_dir_all(&desk);
    Ok(said)
}

/// An empty place for one notice. Several may come at once.
fn desk() -> PathBuf {
    static ALL: OnceLock<PathBuf> = OnceLock::new();
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let all = ALL.get_or_init(|| {
        let all = std::env::temp_dir().join("desk");
        // From one that was stopped halfway.
        let _ = std::fs::remove_dir_all(&all);
        all
    });
    all.join(NEXT.fetch_add(1, Ordering::Relaxed).to_string())
}

/// What the app has put into the Keychain under this name. It is only read here.
struct Item(String);

impl Secrets for Item {
    fn read(&self) -> Result<Option<Vec<u8>>> {
        let (service, account) = (CFString::from_str(ID), CFString::from_str(&self.0));
        let mut found: *const CFType = std::ptr::null();
        // SAFETY: constants of Security, and dictionaries of the types it asks for. What it gives is
        // data, as asked, and ours to release.
        unsafe {
            let yes = kCFBooleanTrue.context("there is no true")?;
            let item = CFDictionary::<CFString, CFType>::from_slices(
                &[kSecClass, kSecAttrService, kSecAttrAccount, kSecReturnData],
                &[kSecClassGenericPassword, &service, &account, yes],
            );
            match SecItemCopyMatching(item.as_opaque(), &mut found) {
                status if status == errSecSuccess => {}
                status if status == errSecItemNotFound => return Ok(None),
                status => bail!("the Keychain does not open ({status})"),
            }
            let found = std::ptr::NonNull::new(found.cast_mut()).context("nothing in it")?;
            let found = CFRetained::from_raw(found);
            let found = found.downcast::<CFData>().ok().context("not data")?;
            Ok(Some(found.to_vec()))
        }
    }

    fn write(&self, _: &[u8]) -> Result<()> {
        bail!("only the app does that")
    }

    fn remove(&self) -> Result<()> {
        bail!("only the app does that")
    }
}
