//! Documents in a view of Apple's. They come from somebody else, so a view for web pages shows them
//! that runs nothing in them, fetches nothing and keeps nothing: a page could otherwise tell whoever
//! sent it that it was opened, and from where. A phone's also shows Word and the like, but only from
//! a file. A Mac's does not. Those are shown there by what the Finder shows files with, which only
//! gets files that are what they say.

use std::cell::{Cell, RefCell};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
#[cfg(target_os = "macos")]
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::Arc;
use std::time::SystemTime;

use anyhow::Result;
use block2::{DynBlock, RcBlock};
use objc2::rc::Retained;
#[cfg(target_os = "macos")]
use objc2::runtime::{AnyClass, Bool};
use objc2::runtime::{AnyObject, NSObject};
use objc2::{AnyThread, DefinedClass, class, define_class, msg_send};
use objc2_foundation::{NSData, NSDictionary, NSError, NSPoint, NSRect, NSSize, NSString, NSURL};
use rune::NativeView;
use rune::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use spjallapp_read::{Kind, kind};
use spjallapp_ui::{Opens, Reader};

use crate::documents::{page_of, says};

#[link(name = "WebKit", kind = "framework")]
unsafe extern "C" {}

/// Where a document seems to be from. Nothing is there.
const PLACE: &str = "spjallapp-document://file/";

/// What a page may use: only what is in it.
const ONLY_ITSELF: &str = "default-src 'none'; img-src data:; media-src data:; font-src data:; \
                           style-src 'unsafe-inline' data:";

/// What a phone makes of Word and the like has parts under this.
const PARTS: &str = "x-apple-ql-id";

/// Nothing is fetched, whatever asks for it. The last one is the copy that is read, which has a
/// folder of its own.
const NOWHERE: &str = r#"[
    {"trigger": {"url-filter": "^http"}, "action": {"type": "block"}},
    {"trigger": {"url-filter": "^ws"}, "action": {"type": "block"}},
    {"trigger": {"url-filter": "^ftp"}, "action": {"type": "block"}},
    {"trigger": {"url-filter": "^file"}, "action": {"type": "block"}},
    {"trigger": {"url-filter": "^file://.*/spjallapp-documents/[0-9]+/document\\.[a-z]+$"},
     "action": {"type": "ignore-previous-rules"}}
]"#;

/// `WKNavigationTypeLinkActivated`: somebody pressed it.
const PRESSED: isize = 0;
/// `NSURLErrorCancelled`, and WebKit's own for what we did not let it load.
const STOPPED: [isize; 2] = [-999, 102];

pub enum Said {
    /// Somebody pressed a link to this.
    Follow(String),
    Failed,
    /// Somebody pressed Escape in it.
    #[cfg(target_os = "macos")]
    Leave,
}

type Tell = Rc<dyn Fn(Said)>;

struct Shown {
    view: Retained<AnyObject>,
    /// The view does not keep it alive.
    guard: Option<Retained<Guard>>,
    /// What is only shown from a file is read from this copy.
    copy: Option<PathBuf>,
}

pub struct System {
    tell: Tell,
    shown: Rc<RefCell<Option<Shown>>>,
    /// What sees Escape before the document does.
    #[cfg(target_os = "macos")]
    keys: Option<Retained<AnyObject>>,
    /// Counts what was opened and closed: a view may be ready only after that.
    turn: Rc<Cell<u32>>,
}

/// Copies wait here for as long as they are read.
fn folder() -> PathBuf {
    std::env::temp_dir().join("spjallapp-documents")
}

/// Nobody else on this device may see the folder that this one is in.
fn copy(name: &str, bytes: &[u8]) -> Result<PathBuf> {
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default();
    let place = folder().join(now.as_nanos().to_string());
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&place)?;
    // Only the end of the name is needed, and the rest is the sender's.
    let end = name.rsplit('.').next().unwrap_or_default().to_lowercase();
    let copy = place.join(format!("document.{end}"));
    std::fs::write(&copy, bytes)?;
    Ok(copy)
}

fn forget(copy: &Path) {
    let gone = copy.parent().map_or(Ok(()), std::fs::remove_dir_all);
    if let Err(error) = gone {
        log::error!("a copy of a document stays: {error}");
    }
}

impl System {
    pub fn new(tell: impl Fn(Said) + 'static) -> Self {
        // From when the app came to an end before it could take them away.
        let _ = std::fs::remove_dir_all(folder());
        Self {
            tell: Rc::new(tell),
            shown: Rc::default(),
            #[cfg(target_os = "macos")]
            keys: None,
            turn: Rc::default(),
        }
    }
}

impl Reader for System {
    fn reads(&self, name: &str) -> bool {
        kind(name).is_some()
    }

    fn open(&mut self, name: &str, bytes: &Arc<[u8]>, place: &NativeView) -> Opens {
        self.close();
        let Some(kind) = kind(name).filter(|kind| kind.is(bytes)) else { return Opens::Cannot };
        #[cfg(target_os = "macos")]
        {
            self.keys = escape(self.shown.clone(), self.tell.clone());
        }
        let copy = if matches!(kind, Kind::Office(_)) {
            let copy = copy(name, bytes).inspect_err(|error| log::error!("{error:#}"));
            let Ok(copy) = copy else { return Opens::Cannot };
            Some(copy)
        } else {
            None
        };
        #[cfg(target_os = "macos")]
        if let Some(copy) = copy {
            let Some(view) = finder(&copy) else {
                forget(&copy);
                return Opens::Cannot;
            };
            put(&view, place);
            self.shown.replace(Some(Shown { view, guard: None, copy: Some(copy) }));
            return Opens::Shows;
        }
        let (bytes, place) = (bytes.clone(), place.clone());
        let (tell, shown) = (self.tell.clone(), self.shown.clone());
        let (turn, now) = (self.turn.clone(), self.turn.get());
        with_rules(move |rules| {
            // Without them it would not be safe.
            let rules = rules.filter(|_| turn.get() == now);
            let Some(rules) = rules else {
                if let Some(copy) = &copy {
                    forget(copy);
                }
                if turn.get() == now {
                    tell(Said::Failed);
                }
                return;
            };
            let new = page(kind, &bytes, copy, rules, tell.clone());
            put(&new.view, &place);
            shown.replace(Some(new));
        });
        Opens::Shows
    }

    fn close(&mut self) {
        self.turn.set(self.turn.get().wrapping_add(1));
        #[cfg(target_os = "macos")]
        if let Some(keys) = self.keys.take() {
            // SAFETY: what `escape` got, once.
            let () = unsafe { msg_send![class!(NSEvent), removeMonitor: &*keys] };
        }
        let Some(shown) = self.shown.take() else { return };
        // SAFETY: a view of ours, on the main thread, where Rune calls the app.
        unsafe {
            if shown.guard.is_some() {
                let () = msg_send![&*shown.view, stopLoading];
            } else {
                // It lets go of the file. Its own `close` ends the app when it is in no window any
                // more.
                let () = msg_send![&*shown.view, setPreviewItem: None::<&AnyObject>];
            }
            let () = msg_send![&*shown.view, removeFromSuperview];
        }
        if let Some(copy) = &shown.copy {
            forget(copy);
        }
    }
}

impl Drop for System {
    fn drop(&mut self) {
        self.close();
    }
}

/// Rune makes it as large as the place is.
fn put(view: &AnyObject, place: &NativeView) {
    let host = match place.window_handle().map(|handle| handle.as_raw()) {
        Ok(RawWindowHandle::AppKit(handle)) => handle.ns_view,
        Ok(RawWindowHandle::UiKit(handle)) => handle.ui_view,
        _ => return log::error!("there is no place for a document"),
    };
    // SAFETY: a live view of Rune's, on the main thread.
    unsafe {
        let host = host.cast::<AnyObject>().as_ref();
        let () = msg_send![host, addSubview: view];
    }
}

fn nothing() -> NSRect {
    NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(320.0, 320.0))
}

/// The rules in the form that WebKit wants them in, which it makes once.
fn with_rules(then: impl FnOnce(Option<&AnyObject>) + 'static) {
    thread_local!(static RULES: RefCell<Option<Retained<AnyObject>>> = const { RefCell::new(None) });
    if let Some(rules) = RULES.with_borrow(Clone::clone) {
        return then(Some(&rules));
    }
    let then = Cell::new(Some(then));
    let done = RcBlock::new(move |rules: *mut AnyObject, error: *mut NSError| {
        // SAFETY: each is null or alive.
        let (rules, error) = unsafe { (Retained::retain(rules), error.as_ref()) };
        if let Some(error) = error {
            log::error!("the rules for documents: {}", error.localizedDescription());
        }
        RULES.set(rules.clone());
        if let Some(then) = then.take() {
            then(rules.as_deref());
        }
    });
    // SAFETY: `WKContentRuleListStore` as in its header. It answers on the main thread.
    unsafe {
        let store: Retained<AnyObject> = msg_send![class!(WKContentRuleListStore), defaultStore];
        let () = msg_send![
            &*store,
            compileContentRuleListForIdentifier: &*NSString::from_str("nowhere"),
            encodedContentRuleList: &*NSString::from_str(NOWHERE),
            completionHandler: &*done,
        ];
    }
}

/// With a copy, that is what it shows.
fn page(kind: Kind, bytes: &[u8], copy: Option<PathBuf>, rules: &AnyObject, tell: Tell) -> Shown {
    let bytes = match kind {
        Kind::Text { even } => page_of(bytes, even).into_bytes(),
        Kind::Rows(_) => page_of(bytes, true).into_bytes(),
        _ => bytes.to_vec(),
    };
    let mut says = vec![
        ("Content-Type", says(kind, &bytes)),
        ("X-DNS-Prefetch-Control", "off"),
        ("Referrer-Policy", "no-referrer"),
    ];
    // What the system makes of the others has parts of its own.
    if matches!(kind, Kind::Page | Kind::Text { .. } | Kind::Rows(_)) {
        says.push(("Content-Security-Policy", ONLY_ITSELF));
    }
    let names: Vec<_> = says.iter().map(|(name, _)| NSString::from_str(name)).collect();
    let names: Vec<_> = names.iter().map(|name| &**name).collect();
    let said: Vec<_> = says.iter().map(|(_, said)| NSString::from_str(said)).collect();
    let says = NSDictionary::from_retained_objects(&names, &said);
    let guard = Guard::alloc().set_ivars((Cell::new(true), tell));
    let url = NSURL::URLWithString(&NSString::from_str(PLACE)).expect("it is an address");
    // SAFETY: WebKit's classes and methods as its headers have them, on the main thread.
    unsafe {
        let guard: Retained<Guard> = msg_send![super(guard), init];
        let how: Retained<AnyObject> = msg_send![class!(WKWebViewConfiguration), new];
        let store: Retained<AnyObject> =
            msg_send![class!(WKWebsiteDataStore), nonPersistentDataStore];
        let () = msg_send![&*how, setWebsiteDataStore: &*store];
        let wishes: Retained<AnyObject> = msg_send![&*how, defaultWebpagePreferences];
        let () = msg_send![&*wishes, setAllowsContentJavaScript: false];
        let content: Retained<AnyObject> = msg_send![&*how, userContentController];
        let () = msg_send![&*content, addContentRuleList: rules];

        let view: *mut AnyObject = msg_send![class!(WKWebView), alloc];
        let view: *mut AnyObject = msg_send![view, initWithFrame: nothing(), configuration: &*how];
        let view = Retained::from_raw(view).expect("WebKit makes it");
        let () = msg_send![&*view, setNavigationDelegate: &*guard];
        // Holding a link would fetch what it leads to.
        let () = msg_send![&*view, setAllowsLinkPreview: false];

        if let Some(copy) = &copy {
            let url = NSURL::fileURLWithPath(&NSString::from_str(&copy.to_string_lossy()));
            let _: Option<Retained<AnyObject>> =
                msg_send![&*view, loadFileURL: &*url, allowingReadAccessToURL: &*url];
            return Shown { view, guard: Some(guard), copy: Some(copy.clone()) };
        }
        let request: Retained<AnyObject> = msg_send![class!(NSURLRequest), requestWithURL: &*url];
        let answer: *mut AnyObject = msg_send![class!(NSHTTPURLResponse), alloc];
        let answer: *mut AnyObject = msg_send![
            answer,
            initWithURL: &*url,
            statusCode: 200isize,
            HTTPVersion: &*NSString::from_str("HTTP/1.1"),
            headerFields: &*says,
        ];
        let answer = Retained::from_raw(answer).expect("Foundation makes it");
        let _: Option<Retained<AnyObject>> = msg_send![
            &*view,
            loadSimulatedRequest: &*request,
            response: &*answer,
            responseData: &*NSData::from_vec(bytes),
        ];
        Shown { view, guard: Some(guard), copy: None }
    }
}

define_class!(
    // SAFETY: `NSObject` can be subclassed, and this has no Drop of its own.
    #[unsafe(super(NSObject))]
    #[name = "SpjallappDocumentGuard"]
    #[ivars = (Cell<bool>, Tell)]
    struct Guard;

    /// Of `WKNavigationDelegate`, on the main thread.
    impl Guard {
        /// Only the document itself is loaded, and it leads nowhere.
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn goes(&self, _view: &AnyObject, action: &AnyObject, decide: &DynBlock<dyn Fn(isize)>) {
            let (first, tell) = self.ivars();
            // SAFETY: properties of `WKNavigationAction` as in its header.
            let (to, why) = unsafe {
                let request: Retained<AnyObject> = msg_send![action, request];
                let to: Option<Retained<NSURL>> = msg_send![&*request, URL];
                let why: isize = msg_send![action, navigationType];
                (to.and_then(|to| to.absoluteString()).map(|to| to.to_string()), why)
            };
            let to = to.unwrap_or_default();
            // Another part of it.
            let within = to.strip_prefix(PLACE).is_some_and(|part| part.starts_with('#'))
                || to.starts_with(PARTS);
            let may = first.replace(false) || within;
            decide.call((may as isize,));
            if !may && why == PRESSED {
                tell(Said::Follow(to));
            }
        }

        #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
        fn did_not_begin(&self, _view: &AnyObject, _what: Option<&AnyObject>, error: &NSError) {
            self.failed(error);
        }

        #[unsafe(method(webView:didFailNavigation:withError:))]
        fn did_not_end(&self, _view: &AnyObject, _what: Option<&AnyObject>, error: &NSError) {
            self.failed(error);
        }

        #[unsafe(method(webViewWebContentProcessDidTerminate:))]
        fn is_gone(&self, _view: &AnyObject) {
            (self.ivars().1)(Said::Failed);
        }
    }
);

impl Guard {
    fn failed(&self, error: &NSError) {
        if !STOPPED.contains(&error.code()) {
            log::warn!("a document is not shown: {}", error.localizedDescription());
            (self.ivars().1)(Said::Failed);
        }
    }
}

/// The app's own keys do not reach it while a view of Apple's has the keyboard.
#[cfg(target_os = "macos")]
fn escape(shown: Rc<RefCell<Option<Shown>>>, tell: Tell) -> Option<Retained<AnyObject>> {
    const KEY_DOWN: u64 = 1 << 10;
    const ESCAPE: u16 = 53;
    let seen = RcBlock::new(move |event: NonNull<AnyObject>| -> *mut AnyObject {
        // SAFETY: an `NSEvent` of a key, on the main thread. What has the keyboard is a responder,
        // and only a view is asked whether it is in another.
        let ours = unsafe {
            let event = event.as_ref();
            let key: u16 = msg_send![event, keyCode];
            let window: Option<Retained<AnyObject>> = msg_send![event, window];
            let has: Option<Retained<AnyObject>> =
                window.and_then(|window| msg_send![&*window, firstResponder]);
            let shown = shown.borrow();
            key == ESCAPE
                && has.zip(shown.as_ref()).is_some_and(|(has, shown)| {
                    let view: bool = msg_send![&*has, isKindOfClass: class!(NSView)];
                    view && msg_send![&*has, isDescendantOf: &*shown.view]
                })
        };
        if ours {
            tell(Said::Leave);
            return std::ptr::null_mut();
        }
        event.as_ptr()
    });
    // SAFETY: as in the header of `NSEvent`.
    unsafe {
        msg_send![
            class!(NSEvent),
            addLocalMonitorForEventsMatchingMask: KEY_DOWN,
            handler: &*seen,
        ]
    }
}

/// What the Finder shows files with.
#[cfg(target_os = "macos")]
fn finder(copy: &Path) -> Option<Retained<AnyObject>> {
    const NAME: &std::ffi::CStr = c"QLPreviewView";
    let url = NSURL::fileURLWithPath(&NSString::from_str(&copy.to_string_lossy()));
    // SAFETY: `-[NSBundle load]` of a framework of the system's, and `QLPreviewView` as in its
    // header, on the main thread. An `NSURL` is one of the things it shows, and
    // `QLPreviewViewStyleNormal` is 0.
    unsafe {
        if AnyClass::get(NAME).is_none() {
            let path = NSString::from_str("/System/Library/Frameworks/Quartz.framework");
            let bundle: Option<Retained<AnyObject>> =
                msg_send![class!(NSBundle), bundleWithPath: &*path];
            let _: Option<Bool> = bundle.map(|bundle| msg_send![&*bundle, load]);
        }
        let view: *mut AnyObject = msg_send![AnyClass::get(NAME)?, alloc];
        let view: *mut AnyObject = msg_send![view, initWithFrame: nothing(), style: 0usize];
        let view = Retained::from_raw(view)?;
        let () = msg_send![&*view, setPreviewItem: &*url];
        Some(view)
    }
}
