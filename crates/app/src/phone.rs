//! What only an iPhone has: Apple wakes the app for a call, and the phone's own screen for calls
//! shows it, also when it is locked. What is on that screen and what comes of it is for `ringing.rs`
//! to say. This talks to the system, and has our server know where Apple finds the phone.

use std::cell::Cell;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use block2::{Block, DynBlock, RcBlock};
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, AnyProtocol, Bool, Imp, NSObject, Sel};
use objc2::{define_class, ffi, msg_send, sel};
use objc2_foundation::{NSData, NSDate, NSDictionary, NSError, NSSet, NSString, NSUUID};
use rune::credentials::Credentials;
use spjallapp_chat::{Chat, Key, Phone as Address};
use spjallapp_meet::call::iphone;
use spjallapp_model::{ChatId, Millis};
use spjallapp_push::{RING, Ring, SEALED, TAG};
use spjallapp_ui::call::CallAsk;

use crate::calls::Look;
use crate::links::ByLink;
use crate::ringing::{Do, Id, Now, Ringing, Shown};

#[link(name = "PushKit", kind = "framework")]
unsafe extern "C" {
    static PKPushTypeVoIP: &'static NSString;
}
#[link(name = "CallKit", kind = "framework")]
unsafe extern "C" {}

/// `CXCallEndedReasonRemoteEnded`. Nobody sees which it is: calls are not in the phone's list.
const ENDED: isize = 2;
/// `CXErrorCodeIncomingCallErrorCallUUIDAlreadyExists`: we have shown it already.
const KNOWN: isize = 2;
/// How long the app may go on when a call is over, to say so to the others.
const GOODBYE: Duration = Duration::from_secs(10);

/// An object of the system's that may be used from any thread.
struct Any(Retained<AnyObject>);
// SAFETY: only given to what CallKit and PushKit let any thread call.
unsafe impl Send for Any {}
// SAFETY: as above.
unsafe impl Sync for Any {}

pub struct Phone {
    chat: Arc<Chat>,
    by_link: Arc<ByLink>,
    changed: Arc<dyn Fn() + Send + Sync>,
    ringing: Mutex<Ringing>,
    /// What our server seals with. Nothing until the phone was unlocked once since it was turned on.
    key: Option<Key>,
    addresses: Mutex<(Option<String>, Option<String>)>,
    /// A `CXProvider`, and a `CXCallController`.
    screen: Any,
    asks: Any,
    /// The sound is the phone's to turn on and off.
    sound: Mutex<bool>,
}

static PHONE: OnceLock<Phone> = OnceLock::new();

/// Before the app runs, on the main thread: Apple may have started it for a call.
pub fn start(
    account: &str,
    chat: Arc<Chat>,
    by_link: Arc<ByLink>,
    changed: Arc<dyn Fn() + Send + Sync>,
) -> &'static Phone {
    let key = key(account).inspect_err(|error| log::warn!("no key for notices: {error}")).ok();
    let watch = Watch::new();
    // SAFETY: CallKit's classes and methods as its headers have them.
    let (screen, asks) = unsafe {
        let config: Retained<AnyObject> = msg_send![class(c"CXProviderConfiguration"), new];
        let () = msg_send![&*config, setSupportsVideo: true];
        let () = msg_send![&*config, setMaximumCallGroups: 1usize];
        let () = msg_send![&*config, setMaximumCallsPerCallGroup: 1usize];
        let icon = NSData::with_bytes(include_bytes!("../icon/call.png"));
        let () = msg_send![&*config, setIconTemplateImageData: &*icon];
        // That list goes to iCloud.
        let () = msg_send![&*config, setIncludesCallsInRecents: false];
        let screen: Retained<AnyObject> = {
            let new = msg_send![class(c"CXProvider"), alloc];
            let new: *mut AnyObject = new;
            let made: *mut AnyObject = msg_send![new, initWithConfiguration: &*config];
            Retained::from_raw(made).expect("CallKit has it")
        };
        let nowhere: *const AnyObject = std::ptr::null();
        let () = msg_send![&*screen, setDelegate: &*watch, queue: nowhere];
        let asks: Retained<AnyObject> = msg_send![class(c"CXCallController"), new];
        (screen, asks)
    };
    let phone = PHONE.get_or_init(|| Phone {
        chat,
        by_link,
        changed,
        ringing: Mutex::default(),
        key,
        addresses: Mutex::default(),
        screen: Any(screen),
        asks: Any(asks),
        sound: Mutex::default(),
    });
    quiet_in_front();
    // SAFETY: PushKit's class and methods as its headers have them. The registry only has a weak hold
    // of its delegate. Both stay for as long as the app.
    unsafe {
        let new: *mut AnyObject = msg_send![class(c"PKPushRegistry"), alloc];
        let main: *const DispatchQueue = DispatchQueue::main();
        let registry: *mut AnyObject = msg_send![new, initWithQueue: main.cast::<AnyObject>()];
        let () = msg_send![registry, setDelegate: Retained::into_raw(watch)];
        let () = msg_send![registry, setDesiredPushTypes: &*NSSet::from_slice(&[PKPushTypeVoIP])];
    }
    phone
}

fn class(name: &std::ffi::CStr) -> &'static AnyClass {
    AnyClass::get(name).unwrap_or_else(|| panic!("there is no {name:?}"))
}

/// Made once, and then the same for as long as the app is there.
fn key(account: &str) -> Result<Key, String> {
    let name = format!("{account} push");
    let store = Credentials::system();
    let known = store.read_account(crate::ID, &name).map_err(|error| error.to_string())?;
    let known = known.and_then(|known| Key::read(std::str::from_utf8(known.secret()).ok()?));
    if let Some(key) = known {
        return Ok(key);
    }
    let key = Key::new().map_err(|error| error.to_string())?;
    let written = store.write_account(crate::ID, &name, key.write().as_bytes());
    written.map_err(|error| error.to_string())?;
    crate::iphone::stays_here(&name).map_err(|error| error.to_string())?;
    Ok(key)
}

fn now() -> Millis {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_millis() as Millis)
}

fn new() -> Id {
    id_of(&NSUUID::UUID())
}

/// By its text: the bytes are said to be of another type in newer systems than objc2 knows, and it
/// panics about that in builds for trying things.
fn id_of(uuid: &NSUUID) -> Id {
    let text = uuid.UUIDString().to_string().replace('-', "");
    u128::from_str_radix(&text, 16).expect("a UUID is hexadecimal").to_be_bytes()
}

fn uuid(id: Id) -> Retained<NSUUID> {
    let mut text = hex(&id);
    for at in [20, 16, 12, 8] {
        text.insert(at, '-');
    }
    NSUUID::from_string(&NSString::from_str(&text)).expect("that is how a UUID is written")
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

impl Phone {
    /// Where Apple takes notices for this phone.
    pub fn notices_at(&self, token: &[u8]) {
        self.addresses.lock().unwrap().0 = Some(hex(token));
        self.tell();
    }

    fn calls_at(&self, token: &[u8]) {
        self.addresses.lock().unwrap().1 = Some(hex(token));
        self.tell();
    }

    fn tell(&self) {
        let Some(key) = self.key.clone() else { return };
        let (notices, calls) = self.addresses.lock().unwrap().clone();
        self.chat.wake_by(Address {
            app: crate::ID.into(),
            notices,
            calls,
            key,
            // As scripts/app-ios.sh reads it in the profile. Simulators only know the other server.
            trying: cfg!(target_abi = "sim") || option_env!("SPJALLAPP_TRYING").is_some(),
            through: None,
        });
    }

    /// What a chat is called in the notices that Apple brought.
    pub fn tag(&self, chat: &ChatId) -> Option<String> {
        Some(self.key.as_ref()?.tag(&chat.0))
    }

    /// The chat of a notice that Apple brought.
    pub fn chat_of(&self, sealed: &str) -> Option<ChatId> {
        Some(self.key.as_ref()?.open(sealed)?.room.as_str().into())
    }

    /// Whether to look again soon, also when nothing has changed.
    pub fn waits(&self) -> bool {
        self.ringing.lock().unwrap().waits()
    }

    /// Has the phone's screen show what there is, and takes out what the app need not show then.
    pub fn look(&self, look: &mut Look) {
        // Simulators are without the screen for calls, and hang up.
        if cfg!(target_abi = "sim") {
            return;
        }
        let current = look.window.current.as_ref();
        let current = current.filter(|current| current.link.is_none());
        let current = current.map(|now| Now { chat: now.chat.clone(), muted: now.muted });
        let mut ringing = self.ringing.lock().unwrap();
        let all = ringing.look(&look.invited, current.as_ref(), now(), new);
        look.invited.retain(|call| !(call.rings && ringing.shows(&call.chat)));
        if look.window.ringing.as_ref().is_some_and(|ring| ringing.shows(&ring.chat)) {
            look.window.ringing = None;
            if look.tone == crate::calls::Tone::Ringing {
                look.tone = crate::calls::Tone::Quiet;
            }
        }
        look.window.by_phone = ringing.waits();
        let idle = !ringing.waits() && look.window.current.is_none();
        drop(ringing);
        self.go(all);
        if idle {
            self.sound_by_phone(false);
        }
    }

    fn go(&self, all: Vec<Do>) {
        for one in all {
            log::info!("{one:?}");
            match one {
                Do::Show(id, shown) => self.show(id, &shown),
                Do::Over(id) => self.over(id),
                Do::AnswerThere(id) => self.ask(c"CXAnswerCallAction", id, None),
                Do::MuteThere(id, on) => self.ask(c"CXSetMutedCallAction", id, Some(on)),
                Do::Answer(chat, event) => self.by_link.ask(CallAsk::Answer { chat, event }),
                Do::Decline(chat, event) => self.by_link.ask(CallAsk::Decline { chat, event }),
                Do::Leave => self.by_link.ask(CallAsk::Leave),
                Do::Mute(on) => self.by_link.ask(CallAsk::Mute(on)),
            }
        }
    }

    fn show(&self, id: Id, shown: &Shown) {
        stay_awake();
        let from = NSString::from_str(&shown.from);
        let failed = RcBlock::new(move |error: *mut NSError| {
            // SAFETY: null or a live error.
            let Some(error) = (unsafe { error.as_ref() }) else { return };
            if error.code() == KNOWN {
                return;
            }
            log::warn!("the phone does not show a call: {}", error.localizedDescription());
            if let Some(phone) = PHONE.get() {
                phone.ringing.lock().unwrap().refused(id);
                (phone.changed)();
            }
        });
        // SAFETY: CallKit's classes and methods as its headers have them.
        unsafe {
            // `CXHandleTypeGeneric`. The name is only said here, as Apple's own example does: with
            // the same as the caller's name beside it, there was an empty line above it.
            let new: *mut AnyObject = msg_send![class(c"CXHandle"), alloc];
            let who: *mut AnyObject = msg_send![new, initWithType: 1isize, value: &*from];
            let who = Retained::from_raw(who).expect("CallKit makes it");
            let update: Retained<AnyObject> = msg_send![class(c"CXCallUpdate"), new];
            let () = msg_send![&*update, setRemoteHandle: &*who];
            let () = msg_send![&*update, setHasVideo: shown.video];
            let () = msg_send![&*update, setSupportsHolding: false];
            let () = msg_send![&*update, setSupportsGrouping: false];
            let () = msg_send![&*update, setSupportsUngrouping: false];
            let () = msg_send![&*update, setSupportsDTMF: false];
            let () = msg_send![
                &*self.screen.0,
                reportNewIncomingCallWithUUID: &*uuid(id),
                update: &*update,
                completion: &*failed,
            ];
        }
    }

    fn over(&self, id: Id) {
        stay_awake();
        // SAFETY: CallKit's method as its header has it; without a date it is now.
        unsafe {
            let () = msg_send![
                &*self.screen.0,
                reportCallWithUUID: &*uuid(id),
                endedAtDate: None::<&NSDate>,
                reason: ENDED,
            ];
        }
    }

    /// Does what somebody would press there.
    fn ask(&self, what: &std::ffi::CStr, id: Id, on: Option<bool>) {
        let id = uuid(id);
        let done = RcBlock::new(|error: *mut NSError| {
            // SAFETY: null or a live error.
            if let Some(error) = unsafe { error.as_ref() } {
                log::warn!("the phone's screen for calls: {}", error.localizedDescription());
            }
        });
        // SAFETY: CallKit's classes and methods as its headers have them.
        unsafe {
            let new: *mut AnyObject = msg_send![class(what), alloc];
            let action: *mut AnyObject = match on {
                Some(on) => msg_send![new, initWithCallUUID: &*id, muted: on],
                None => msg_send![new, initWithCallUUID: &*id],
            };
            let action = Retained::from_raw(action).expect("CallKit makes it");
            let new: *mut AnyObject = msg_send![class(c"CXTransaction"), alloc];
            let all: *mut AnyObject = msg_send![new, initWithAction: &*action];
            let all = Retained::from_raw(all).expect("CallKit makes it");
            let () = msg_send![&*self.asks.0, requestTransaction: &*all, completion: &*done];
        }
    }

    fn sound_by_phone(&self, yes: bool) {
        let mut sound = self.sound.lock().unwrap();
        if std::mem::replace(&mut *sound, yes) != yes {
            iphone::sound_by_phone(yes);
        }
    }

    /// Apple woke us. The phone has to hear of a call before this returns, or iOS ends the app and
    /// does not wake it any more.
    fn woken(&self, sealed: Option<&str>) {
        log::info!("woken for a call");
        let news = sealed.and_then(|sealed| self.key.as_ref()?.open(sealed));
        let ring = news.filter(|news| news.kind == RING).and_then(|news| {
            let ring: Ring = serde_json::from_value(news.content?).ok()?;
            let from = news.name.or(news.chat).unwrap_or_else(|| "Spjallapp".into());
            Some((ChatId::from(news.room.as_str()), ring, from))
        });
        let Some((chat, ring, from)) = ring else {
            log::warn!("woken for a call that cannot be read");
            let id = new();
            self.show(id, &Shown { from: "Spjallapp".into(), video: false });
            self.over(id);
            if self.key.is_none() {
                // Nobody has unlocked the phone since it was turned on, so nothing of the account
                // could be read. The next time the app starts it can be.
                std::thread::spawn(|| {
                    std::thread::sleep(Duration::from_secs(2));
                    std::process::exit(0);
                });
            }
            return;
        };
        let (id, rings) = self.ringing.lock().unwrap().pushed(chat, ring.until, new(), now());
        self.show(id, &Shown { from, video: ring.video });
        if rings {
            self.chat.hurry();
        } else {
            self.over(id);
        }
        (self.changed)();
    }
}

/// iOS stops an app that nobody looks at. This is what it takes to finish something first.
fn stay_awake() {
    DispatchQueue::main().exec_async(|| {
        // SAFETY: UIKit's methods as its header has them, on the main thread.
        unsafe {
            let app: Retained<AnyObject> = msg_send![class(c"UIApplication"), sharedApplication];
            let task = std::rc::Rc::new(Cell::new(0usize));
            let (it, there) = (task.clone(), app.clone());
            let end = RcBlock::new(move || {
                let id = it.replace(0);
                if id != 0 {
                    let () = msg_send![&*there, endBackgroundTask: id];
                }
            });
            let id: usize = msg_send![&*app, beginBackgroundTaskWithExpirationHandler: &*end];
            task.set(id);
            let _: Retained<AnyObject> = msg_send![
                class(c"NSTimer"),
                scheduledTimerWithTimeInterval: GOODBYE.as_secs_f64(),
                repeats: false,
                block: &*RcBlock::new(move |_: *mut AnyObject| end.call(())),
            ];
        }
    });
}

define_class!(
    // SAFETY: NSObject may be subclassed freely, and this has no Drop of its own. PushKit and CallKit
    // call these on the main thread, with the arguments that their headers have.
    #[unsafe(super(NSObject))]
    struct Watch;

    impl Watch {
        #[unsafe(method(pushRegistry:didUpdatePushCredentials:forType:))]
        fn address(&self, _: &AnyObject, credentials: &AnyObject, _: &NSString) {
            // SAFETY: PushKit's property as its header has it.
            let token: Retained<NSData> = unsafe { msg_send![credentials, token] };
            if let Some(phone) = PHONE.get() {
                phone.calls_at(&token.to_vec());
            }
        }

        #[unsafe(method(pushRegistry:didReceiveIncomingPushWithPayload:forType:withCompletionHandler:))]
        fn woken(&self, _: &AnyObject, payload: &AnyObject, _: &NSString, done: &DynBlock<dyn Fn()>) {
            // SAFETY: PushKit's property as its header has it, with JSON in it.
            let sealed = unsafe {
                let all: Retained<NSDictionary<NSString, AnyObject>> =
                    msg_send![payload, dictionaryPayload];
                let sealed = all.objectForKey(&NSString::from_str(SEALED));
                sealed.and_then(|sealed| sealed.downcast::<NSString>().ok())
            };
            if let Some(phone) = PHONE.get() {
                phone.woken(sealed.map(|sealed| sealed.to_string()).as_deref());
            }
            done.call(());
        }

        #[unsafe(method(providerDidReset:))]
        fn reset(&self, _: &AnyObject) {
            if let Some(phone) = PHONE.get() {
                let leaves = phone.ringing.lock().unwrap().reset();
                phone.go(leaves.into_iter().collect());
            }
        }

        #[unsafe(method(provider:performAnswerCallAction:))]
        fn answer(&self, _: &AnyObject, action: &AnyObject) {
            self.did(action, |phone, id| {
                let (known, next) = phone.ringing.lock().unwrap().answered(id, now());
                if known {
                    phone.sound_by_phone(true);
                }
                (known, next)
            });
        }

        #[unsafe(method(provider:performEndCallAction:))]
        fn end(&self, _: &AnyObject, action: &AnyObject) {
            stay_awake();
            self.did(action, |phone, id| (true, phone.ringing.lock().unwrap().ended(id, now())));
        }

        #[unsafe(method(provider:performSetMutedCallAction:))]
        fn mute(&self, _: &AnyObject, action: &AnyObject) {
            // SAFETY: CallKit's property as its header has it.
            let on: bool = unsafe { msg_send![action, isMuted] };
            self.did(action, |phone, id| (true, phone.ringing.lock().unwrap().muted(id, on)));
        }

        #[unsafe(method(provider:didActivateAudioSession:))]
        fn sound(&self, _: &AnyObject, session: &AnyObject) {
            iphone::sound_is_on(session, true);
        }

        #[unsafe(method(provider:didDeactivateAudioSession:))]
        fn silence(&self, _: &AnyObject, session: &AnyObject) {
            iphone::sound_is_on(session, false);
        }
    }
);

impl Watch {
    fn new() -> Retained<Self> {
        let class = <Self as objc2::ClassType>::class();
        // CallKit takes nothing that does not say it is one, and says nothing about that.
        for name in [c"CXProviderDelegate", c"PKPushRegistryDelegate"] {
            let Some(what) = AnyProtocol::get(name) else { continue };
            // SAFETY: a live class of ours and a live protocol, whose required methods it has. Once
            // is enough: there is one of these.
            unsafe { ffi::class_addProtocol(std::ptr::from_ref(class).cast_mut(), what) };
        }
        // SAFETY: NSObject has it.
        unsafe { msg_send![class, new] }
    }

    /// Tells the phone whether what somebody pressed was done.
    fn did(&self, action: &AnyObject, work: impl FnOnce(&Phone, Id) -> (bool, Option<Do>)) {
        // SAFETY: CallKit's properties and methods as its headers have them.
        unsafe {
            let id: Retained<NSUUID> = msg_send![action, callUUID];
            let Some(phone) = PHONE.get() else { return msg_send![action, fail] };
            let (well, next) = work(phone, id_of(&id));
            phone.go(next.into_iter().collect());
            let () = if well { msg_send![action, fulfill] } else { msg_send![action, fail] };
            (phone.changed)();
        }
    }
}

type Present = unsafe extern "C-unwind" fn(
    *mut AnyObject,
    Sel,
    *mut AnyObject,
    *mut AnyObject,
    &Block<dyn Fn(usize)>,
);

static RUNES: OnceLock<Present> = OnceLock::new();

/// What Apple brings is not shown while somebody uses the app: that tells of it by itself, and knows
/// more. Rune, which looks after notices, shows all of them.
fn quiet_in_front() {
    let name = sel!(userNotificationCenter:willPresentNotification:withCompletionHandler:);
    // Rune's class for it is there once there are notices, see `tell::start`.
    let Some(runes) = AnyClass::get(c"RuneIosNotificationDelegate") else {
        return log::warn!("notices are shown twice while the app is used");
    };
    let Some(method) = runes.instance_method(name) else { return };
    // SAFETY: the method has this signature in Apple's header, and so has ours.
    unsafe {
        let ours: Imp = std::mem::transmute::<Present, Imp>(present);
        let before = ffi::method_setImplementation(std::ptr::from_ref(method).cast_mut(), ours);
        if let Some(before) = before {
            let _ = RUNES.set(std::mem::transmute::<Imp, Present>(before));
        }
    }
}

unsafe extern "C-unwind" fn present(
    this: *mut AnyObject,
    name: Sel,
    center: *mut AnyObject,
    notice: *mut AnyObject,
    done: &Block<dyn Fn(usize)>,
) {
    // SAFETY: a live notice, and its properties as Apple's headers have them.
    let brought = unsafe {
        let request: Retained<AnyObject> = msg_send![notice, request];
        let trigger: Option<Retained<AnyObject>> = msg_send![&*request, trigger];
        let kind = class(c"UNPushNotificationTrigger");
        trigger.is_some_and(|trigger| {
            let is: Bool = msg_send![&*trigger, isKindOfClass: kind];
            is.as_bool()
        })
    };
    match RUNES.get() {
        // SAFETY: what Rune's own method was given.
        Some(runes) if !brought => unsafe { runes(this, name, center, notice, done) },
        _ => done.call((0,)),
    }
}

/// What the app learns from a notice that Apple brought: the chat it is about.
pub fn pressed(click: &rune_notify::Click) -> Option<ChatId> {
    click.get(TAG)?;
    PHONE.get()?.chat_of(click.get(SEALED)?)
}

/// Takes away all notices: whoever comes next is not to read them.
pub fn forget() {
    let gone = || -> Result<()> {
        // SAFETY: the center's documented methods, which any thread may call.
        unsafe {
            let center: Retained<AnyObject> =
                msg_send![class(c"UNUserNotificationCenter")?, currentNotificationCenter];
            let () = msg_send![&*center, removeAllDeliveredNotifications];
            let () = msg_send![&*center, removeAllPendingNotificationRequests];
        }
        Ok(())
    };
    if let Err(error) = gone() {
        log::warn!("old notices stay: {error:#}");
    }
}

/// Takes away the notices of these chats.
pub fn read<'a>(chats: impl Iterator<Item = &'a ChatId>) {
    let Some(phone) = PHONE.get() else { return };
    let tags: Vec<_> = chats.filter_map(|chat| phone.tag(chat)).collect();
    rune_notify::remove(&tags.iter().map(String::as_str).collect::<Vec<_>>());
}
