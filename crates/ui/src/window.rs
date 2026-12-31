//! What a window remembers by itself: drafts, what is open, where the chat is scrolled to. What
//! it shows comes from the outside as a [`View`], and what the person wants goes out as [`Ask`]s.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use rune::{
    ClipboardContent, FileDialogOptions, Key, KeyEvent, TextEdit, Tx, WakeKey, Waker, WindowHandle,
};
use rune_kit::{ImageZoom, KitTheme, SelectState};
use spjallapp_model::*;

use crate::album;
use crate::call::{CallAsk, Calls, Current, DeviceKind};
use crate::find;
use crate::full::{Around, Full, Out};
use crate::line::Pull;
use crate::lock::Lock;
use crate::mention;
use crate::newer;
use crate::photos::{For, Photos};
use crate::pictures::Pictures;
use crate::player::Playing;
use crate::reader::Documents;
use crate::sidebar::Sidebar;
use crate::style;
use crate::swipe::Swipe;
use crate::theme::Theme;
use crate::welcome::{AllowAsk, May, Need};
use crate::words::WORDS;

const TYPED: WakeKey = WakeKey::new(1);
const FIND: WakeKey = WakeKey::new(2);
const FLASH: WakeKey = WakeKey::new(3);
const SEARCH: WakeKey = WakeKey::new(4);
const KEEP: WakeKey = WakeKey::new(5);

/// Seconds without a key until the others no longer see "is typing".
const TYPING_STOPS: f64 = 5.0;
const FIND_AFTER: f64 = 0.25;
const KEEP_AFTER: f64 = 1.0;
const FLASH_FOR: f64 = 1.6;

pub struct Window {
    pub(crate) view: View,
    send: Box<dyn Fn(Ask)>,
    send_call: Box<dyn Fn(CallAsk)>,
    send_allow: Box<dyn Fn(AllowAsk)>,
    /// Looks for a new version. Nothing where the app does not bring its own.
    look_for_update: Option<Box<dyn Fn()>>,
    pub(crate) newer: newer::State,
    /// What the system asks about. Nothing where it does not.
    pub(crate) needs: Vec<(Need, May)>,
    /// They are to be shown as soon as there is a moment for it.
    greet: bool,
    /// Whether it was asked by itself that this device be confirmed.
    asked_to_confirm: bool,
    pub(crate) theme: Theme,
    pub(crate) kit: KitTheme,
    pub(crate) on_theme: Box<dyn Fn(Theme)>,
    /// What a notice may say and whether it is heard, on this device.
    pub(crate) notices: Notices,
    on_notices: Box<dyn Fn(Notices) -> bool>,
    /// Whether messages and calls come while the app is closed, where that can be chosen.
    pub(crate) closed: Option<Closed>,
    pub(crate) lock: Lock,
    pub(crate) waker: Option<Waker>,
    pub(crate) on_sound: Box<dyn Fn(bool)>,
    /// A few words about something small that did not go well.
    said: Option<&'static str>,
    /// What this copy of the app is called, on the page about it.
    pub(crate) version: String,
    /// Which part of the settings is shown where they do not all fit.
    pub(crate) part: Part,
    /// For pictures: whatever this is, it looks as it does on a phone.
    pub(crate) as_phone: bool,
    pub(crate) calls: Calls,
    /// The call fills the pane, and the chat under it is hidden.
    pub(crate) call_big: bool,
    /// It hides the chat, asked for or not. Set while drawing.
    pub(crate) call_over: Cell<bool>,
    /// The call fills the window.
    pub(crate) full: Option<Full>,
    /// The videos that have windows of their own.
    pub(crate) out: Vec<Out>,
    pub(crate) on_windows: Box<dyn Fn(Vec<WindowHandle>)>,
    pub(crate) around: Around,
    pub(crate) pictures: Pictures,

    /// The chat the person chose. `view.open` follows a moment later.
    pub(crate) picked: Option<ChatId>,
    /// Set until `view.open` has caught up, so that an older answer does not switch back.
    waiting: bool,
    pub(crate) drafts: HashMap<ChatId, Draft>,
    pub(crate) nothing: Draft,
    pub(crate) filter: TextEdit,
    /// Which of what was found the keys are at.
    pub(crate) found_at: usize,
    /// The list shows the chats that were put away.
    pub(crate) archived: bool,
    pub(crate) details: bool,
    pub(crate) sheet: Option<Sheet>,
    over_settings: bool,
    /// The page that a picture or a video was opened from.
    over_page: Option<Sheet>,
    /// Where every part is a page: `part` is open, and not only the list of them.
    pub(crate) in_part: bool,
    pub(crate) form: Form,
    pub(crate) sign: Sign,
    pub(crate) menu: Option<LineMenu>,
    /// The menu of a chat in the list, and where it was asked for.
    pub(crate) chat_menu: Option<(ChatId, (f32, f32))>,
    pub(crate) member_menu: Option<PersonId>,
    /// What to attach is being chosen, on a phone.
    pub(crate) attaching: bool,
    pub(crate) photos: Photos,
    pub(crate) playing: Option<Playing>,
    /// Which of the pinned messages stands above the lines.
    pub(crate) pin: usize,
    /// Which of the names that are suggested is chosen, and the @ for which none are wanted.
    pub(crate) mention: (usize, Option<usize>),
    /// Who was reported, until the server has it.
    reporting: Option<Person>,
    /// The message that a finger pulls aside, or did last.
    pub(crate) pull: Option<Pull>,
    pub(crate) emoji: Option<EmojiFor>,
    pub(crate) zoom: ImageZoom,
    pub(crate) swipe: Swipe,
    pub(crate) documents: Documents,
    /// The list and the chat take turns. Set while drawing, read by the keyboard.
    pub(crate) narrow: Cell<bool>,
    /// The details stand beside the chat and not over it. Set while drawing too.
    pub(crate) roomy: Cell<bool>,
    /// Fingers and no mouse, as on a phone. Set while drawing too.
    pub(crate) touch: Cell<bool>,

    /// The line that a jump just landed on.
    pub(crate) flash: Option<(LineId, f64)>,
    pub(crate) far_up: bool,
    pub(crate) dropping: bool,
    at_end: bool,
    active: bool,
    seen: Option<LineId>,
    /// Which lines are on the screen.
    lines: Range<usize>,
    /// Which chats of the list are.
    listed: Vec<ChatId>,
    /// The first line there was when older ones were asked for.
    asked_older: Option<LineId>,
    show_new: bool,
    /// The line above which "new" stands.
    pub(crate) new_at: Option<LineId>,
    /// The last line that was read before that. Nothing until the chat has been read to its end:
    /// what it says itself counts then.
    read_to: Option<LineId>,
    /// When something was last typed, and in which chat.
    typed: Option<(f64, ChatId)>,
    find: Option<f64>,
    pub(crate) search: Option<f64>,
    /// When what is being written is to be kept.
    keep: Option<f64>,
    /// What has been kept, or came back, by chat.
    kept: HashMap<ChatId, String>,
    /// A message that is to be shown when its line is there.
    wanted: Option<Arc<str>>,
    pub(crate) leaving: Leaving,
    /// What the sheet about signing out said of the backup when somebody agreed to it.
    told: Backup,
    looking_at: Option<ChatId>,
    on_look: Box<dyn Fn(Option<ChatId>)>,
    reads_link: Box<dyn Fn(&str) -> Option<String>>,
    on_secret: Box<dyn Fn(bool)>,
    /// What was told last.
    secret: bool,
}

#[derive(Default)]
pub struct Draft {
    pub text: TextEdit,
    pub reply: Option<Quote>,
    pub edit: Option<LineId>,
    /// What was being written when an older message was opened for editing.
    aside: Option<String>,
    pub files: Vec<PathBuf>,
    /// Pasted ones, as PNGs.
    pub pictures: Vec<Vec<u8>>,
}

impl Draft {
    /// Something is to be sent beside the words.
    pub fn has_files(&self) -> bool {
        !self.files.is_empty() || !self.pictures.is_empty()
    }
}

/// How far signing out has come.
#[derive(Clone, Copy, Default, PartialEq)]
pub enum Leaving {
    #[default]
    No,
    /// It was asked for. What is not sent or kept yet is waited for.
    Waiting,
    /// Not all of that happened, so it needs another word.
    Behind,
}

/// What stands over the window.
#[derive(Clone, PartialEq)]
pub enum Sheet {
    NewChat {
        group: bool,
    },
    AddPeople,
    Rename,
    Settings,
    /// A new version of the app.
    Newer,
    /// What the system lets us use.
    Welcome,
    /// The ways to say that this device is mine.
    Confirm,
    /// Who they are now has to be accepted before they can be called.
    Changed(Person),
    EnterKey,
    /// With my password: what cannot be done by whoever finds the window open.
    RemoveDevice(MyDevice),
    StartOver,
    ChangePassword,
    /// The password of the computer, for it to lock after that long.
    LockByPassword(std::time::Duration),
    SignOut,
    Leave,
    Remove(Person),
    /// For how long a chat is not to disturb.
    Mute(ChatId),
    /// The calls there were.
    Calls,
    /// The messages I starred, in one chat or in all of them.
    Starred(Option<ChatId>),
    /// To which chats a message goes on.
    Forward(LineId),
    /// The photos, files and links of the open chat.
    Shared,
    /// All the pictures of one message.
    Album(LineId),
    Block(Person),
    Blocked,
    Report {
        who: Person,
        message: Option<Arc<str>>,
    },
    /// The server has it.
    Reported(Person),
    DeleteAccount,
    Delete(LineId),
    /// Calls that anybody can join who has their link.
    CallLink,
    /// Which microphone, speaker and camera calls use.
    CallDevices,
    /// The box where chats and messages are looked for.
    Find,
    /// Whether to come into a chat.
    Invited(ChatId),
    JoinLink {
        address: Arc<str>,
        server: Arc<str>,
    },
    Picture {
        media: MediaId,
        name: Arc<str>,
    },
    /// A file that is read in the app.
    Document {
        media: MediaId,
        name: Arc<str>,
    },
    /// Fills the window with what is playing.
    Video {
        media: MediaId,
        name: Arc<str>,
    },
}

/// What a notice may say, and whether it is heard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Notices {
    pub words: bool,
    pub sound: bool,
}

impl Default for Notices {
    fn default() -> Self {
        Self { words: true, sound: true }
    }
}

/// What the settings are divided into: beside each other in a window that is wide enough, and else a
/// page each.
#[derive(Clone, Copy, Default, PartialEq)]
pub enum Part {
    #[default]
    Account,
    Privacy,
    Notices,
    Chats,
    Calls,
    Devices,
    About,
}

impl Sheet {
    /// It is about the open chat, and means nothing in another one.
    fn of_chat(&self) -> bool {
        matches!(
            self,
            Self::AddPeople
                | Self::Rename
                | Self::Leave
                | Self::Remove(_)
                | Self::Changed(_)
                | Self::Delete(_)
                | Self::Picture { .. }
                | Self::Video { .. }
                | Self::Document { .. }
                | Self::Forward(_)
                | Self::Shared
                | Self::Album(_)
                | Self::Report { .. }
        )
    }
}

/// The fields of the sheets. Only one is open at a time, so they are shared, but for what is in the
/// settings: on a phone they are still there behind what was opened from them.
#[derive(Default)]
pub struct Form {
    pub find: TextEdit,
    pub name: TextEdit,
    /// What I am called.
    pub me: TextEdit,
    pub who: Vec<Person>,
    /// Where a message is to go.
    pub chats: Vec<ChatId>,
    pub about: TextEdit,
    /// Which of the lists on a page is shown.
    pub tab: usize,
    /// The lists of microphones, speakers and cameras.
    pub lists: [SelectState; 3],
}

#[derive(Default)]
pub struct Sign {
    pub create: bool,
    pub server: TextEdit,
    pub name: TextEdit,
    pub password: TextEdit,
    pub invite: TextEdit,
    pub reveal: bool,
}

#[derive(Clone)]
pub struct LineMenu {
    pub line: LineId,
    /// Where it was asked for. Nothing for the button beside the message.
    pub at: Option<(f32, f32)>,
}

/// Where a chosen emoji goes, and where its picker stands.
#[derive(Clone)]
pub enum EmojiFor {
    Draft,
    /// The same as in a [`LineMenu`].
    Line(LineId, Option<(f32, f32)>),
}

/// The faces for the list of members. The last ones of very many have to do without: they are all
/// drawn at once.
fn member_faces(open: &OpenChat) -> impl Iterator<Item = &MediaId> {
    open.members.iter().take(60).filter_map(|member| member.person.picture.as_ref())
}

fn locked(what: &What) -> bool {
    matches!(what, What::Message(message) if matches!(message.body, Body::Locked(_)))
}

fn first_line(open: &OpenChat) -> Option<&LineId> {
    open.lines.first().map(|row| &row.id)
}

/// Whether the app goes on while it is closed.
pub(crate) struct Closed {
    pub now: bool,
    keep: Box<dyn Fn(bool) -> bool>,
}

pub(crate) fn field(words: &str) -> TextEdit {
    let mut edit = TextEdit::new(words);
    select_all(&mut edit);
    edit.focused = true;
    edit
}

fn select_all(edit: &mut TextEdit) {
    (edit.anchor, edit.focus) = (0, edit.text.len());
}

impl Window {
    /// `send` is called on the window's thread and must not wait.
    pub fn new(send: impl Fn(Ask) + 'static) -> Self {
        Self {
            view: View::default(),
            send: Box::new(send),
            send_call: Box::new(|_| ()),
            send_allow: Box::new(|_| ()),
            look_for_update: None,
            newer: newer::State::default(),
            needs: Vec::new(),
            greet: false,
            asked_to_confirm: false,
            theme: Theme::default(),
            kit: style::theme(Theme::default(), false),
            on_theme: Box::new(|_| ()),
            notices: Notices::default(),
            on_notices: Box::new(|_| true),
            closed: None,
            lock: Lock::default(),
            waker: None,
            on_sound: Box::new(|_| ()),
            said: None,
            version: env!("CARGO_PKG_VERSION").into(),
            part: Part::default(),
            as_phone: false,
            calls: Calls::default(),
            call_big: false,
            call_over: Cell::new(false),
            full: None,
            out: Vec::new(),
            on_windows: Box::new(|_| ()),
            around: Around::default(),
            pictures: Pictures::default(),
            picked: None,
            waiting: false,
            drafts: HashMap::new(),
            nothing: Draft::default(),
            filter: TextEdit::default(),
            found_at: 0,
            archived: false,
            details: false,
            sheet: None,
            over_settings: false,
            over_page: None,
            in_part: false,
            form: Form::default(),
            sign: Sign::default(),
            menu: None,
            chat_menu: None,
            member_menu: None,
            attaching: false,
            photos: Photos::default(),
            playing: None,
            pin: 0,
            mention: (0, None),
            reporting: None,
            pull: None,
            emoji: None,
            zoom: ImageZoom::new(),
            swipe: Swipe::default(),
            documents: Documents::default(),
            narrow: Cell::new(false),
            roomy: Cell::new(true),
            touch: Cell::new(false),
            flash: None,
            far_up: false,
            dropping: false,
            at_end: false,
            active: true,
            seen: None,
            lines: 0..0,
            listed: Vec::new(),
            asked_older: None,
            show_new: false,
            new_at: None,
            read_to: None,
            typed: None,
            find: None,
            search: None,
            keep: None,
            kept: HashMap::new(),
            wanted: None,
            leaving: Leaving::No,
            told: Backup::Unknown,
            looking_at: None,
            on_look: Box::new(|_| ()),
            reads_link: Box::new(|_| None),
            on_secret: Box::new(|_| ()),
            secret: false,
        }
    }

    /// Called with the chat whose lines somebody can see now, or nothing. Whatever comes in there
    /// need not be told of.
    pub fn on_look(mut self, look: impl Fn(Option<ChatId>) + 'static) -> Self {
        self.on_look = Box::new(look);
        self
    }

    /// Where what is asked of a call goes. Without this, it goes nowhere.
    pub fn on_call(mut self, send: impl Fn(CallAsk) + 'static) -> Self {
        self.send_call = Box::new(send);
        self
    }

    /// Where what is asked of the system's permissions goes.
    pub fn on_allow(mut self, send: impl Fn(AllowAsk) + 'static) -> Self {
        self.send_allow = Box::new(send);
        self
    }

    /// What looks for a new version, for a copy of the app that brings its own. The settings offer
    /// it only then.
    pub fn on_update(mut self, look: impl Fn() + 'static) -> Self {
        self.look_for_update = Some(Box::new(look));
        self
    }

    pub fn updates_itself(&self) -> bool {
        self.look_for_update.is_some()
    }

    pub fn update(&self) {
        if let Some(look) = &self.look_for_update {
            look();
        }
    }

    /// How the app looks, and what is to be done when that is changed.
    pub fn on_theme(mut self, now: Theme, tell: impl Fn(Theme) + 'static) -> Self {
        self.on_theme = Box::new(tell);
        self.wear(now);
        self
    }

    pub fn theme(&self) -> Theme {
        self.theme
    }

    fn wear(&mut self, theme: Theme) {
        self.theme = theme;
        self.kit = style::theme(theme, self.as_phone);
    }

    /// Kept for the next time, unless it is still being drawn.
    pub(crate) fn set_sidebar(&mut self, sidebar: Sidebar, keep: bool) {
        self.theme.sidebar = sidebar;
        if keep {
            (self.on_theme)(self.theme);
        }
    }

    pub(crate) fn choose_theme(&mut self, theme: Theme) {
        self.wear(theme);
        (self.on_theme)(theme);
    }

    /// What a notice may say and whether it is heard, and what is to be done when that is changed.
    pub fn on_notices(mut self, now: Notices, tell: impl Fn(Notices) -> bool + 'static) -> Self {
        (self.notices, self.on_notices) = (now, Box::new(tell));
        self
    }

    pub(crate) fn choose_notices(&mut self, notices: Notices) {
        if (self.on_notices)(notices) {
            self.notices = notices;
        } else {
            self.note(crate::words::WORDS.not_kept);
        }
    }

    /// For a system that has to be told whether the app goes on while it is closed. `keep` says
    /// whether that went well.
    pub fn on_closed(mut self, now: bool, keep: impl Fn(bool) -> bool + 'static) -> Self {
        self.closed = Some(Closed { now, keep: Box::new(keep) });
        self
    }

    pub(crate) fn go_on_closed(&mut self, on: bool) {
        let Some(closed) = &mut self.closed else { return };
        if (closed.keep)(on) {
            closed.now = on;
        } else {
            self.note(crate::words::WORDS.not_kept);
        }
    }

    pub fn version(mut self, version: &str) -> Self {
        self.version = version.into();
        self
    }

    /// Tells which addresses are links to calls, and on which server. Those are joined here instead
    /// of in a browser.
    pub fn reads_link(mut self, server: impl Fn(&str) -> Option<String> + 'static) -> Self {
        self.reads_link = Box::new(server);
        self
    }

    /// Called when something comes that no picture of the window may show, and when it is gone.
    pub fn on_secret(mut self, tell: impl Fn(bool) + 'static) -> Self {
        self.on_secret = Box::new(tell);
        self
    }

    /// The recovery key is on the screen, or is being typed: whoever has it can read everything.
    pub fn shows_secret(&self) -> bool {
        self.view.safety.new_key.is_some() || matches!(self.sheet, Some(Sheet::EnterKey))
    }

    /// Whenever that may have changed, before the next picture is drawn.
    fn tell_secret(&mut self) {
        let shows = self.shows_secret();
        if shows != self.secret {
            self.secret = shows;
            (self.on_secret)(shows);
        }
    }

    /// Fills in the server on the sign-in screen.
    pub fn at_server(mut self, server: &str) -> Self {
        self.sign.server = TextEdit::new(server);
        self
    }

    /// Look as on a phone, to take pictures of.
    pub fn as_phone(mut self) -> Self {
        self.as_phone = true;
        self.wear(self.theme);
        self
    }

    /// For `AppSpec::setup`: pictures are decoded on other threads, which wake the window.
    pub fn start(&mut self, waker: Waker) {
        self.waker = Some(waker.clone());
        self.photos.start(waker.clone());
        self.pictures.start(waker, &self.view.media);
        self.want_faces();
    }

    pub(crate) fn ask(&self, ask: Ask) {
        (self.send)(ask);
    }

    /// For what is done in the chat on the screen: it happens there or not at all, also when the
    /// other side has opened another one that has not come here yet.
    pub(crate) fn ask_here(&self, ask: Ask) {
        if let Some(open) = self.open() {
            self.ask(Ask::In(open.id.clone(), Box::new(ask)));
        }
    }

    pub fn ask_call(&mut self, ask: CallAsk) {
        use CallAsk::{Answer, Join, JoinLink, Start};
        let enters = matches!(ask, Start { .. } | Join(_) | Answer { .. } | JoinLink(_));
        if enters && self.leaving == Leaving::Waiting {
            return;
        }
        // It would fail without saying why.
        if self.view.safety.device == Device::Unconfirmed
            && matches!(ask, Start { .. } | Join(_) | Answer { .. })
        {
            return self.show(Sheet::Confirm);
        }
        if let Start { chat, .. } = &ask
            && let Some(open) = self.open().filter(|open| open.id == *chat)
            && let Some(who) = open.members.iter().find(|who| who.trust == Trust::Changed)
        {
            let who = who.person.clone();
            return self.show(Sheet::Changed(who));
        }
        (self.send_call)(ask);
    }

    pub(crate) fn ask_allow(&self, ask: AllowAsk) {
        (self.send_allow)(ask);
    }

    /// What the system lets us use now. To `greet` is to show it by itself: the first time, and when
    /// somebody comes back from the system's settings to an app that had to start again.
    pub fn set_needs(&mut self, needs: Vec<(Need, May)>, greet: bool) {
        self.needs = needs;
        self.greet |= greet && !self.needs.is_empty();
        self.greet_now();
    }

    fn greet_now(&mut self) {
        let free = self.sheet.is_none() && self.calls.current.is_none();
        if self.greet && free && matches!(self.view.stage, Stage::Ready { .. }) {
            self.greet = false;
            return self.show(Sheet::Welcome);
        }
        let safety = &self.view.safety;
        let asks = safety.device == Device::Unconfirmed && safety.backup != Backup::Unknown;
        if asks && free && !self.asked_to_confirm && matches!(self.view.stage, Stage::Ready { .. })
        {
            self.asked_to_confirm = true;
            self.show(Sheet::Confirm);
        }
    }

    /// The calls there are now.
    pub fn set_calls(&mut self, calls: Calls) {
        self.call_big &= calls.current.is_some();
        let by_link = |calls: &Calls| {
            let current = calls.current.as_ref().filter(|call| call.link.is_some());
            current.map(|call| call.chat.clone())
        };
        let (was, is) = (by_link(&self.calls), by_link(&calls));
        let before = self.calls.current.is_some();
        self.calls = calls;
        // Nothing is played over a call, or over one that rings.
        if self.calls.busy() {
            self.pause();
        }
        match (before, self.calls.current.is_some()) {
            // The buttons need to know what there is to choose from.
            (false, true) if self.touch.get() => {
                self.ask_call(CallAsk::FindDevices);
                // It may have been answered on the phone's own screen for calls.
                let chat = self.calls.current.as_ref().filter(|call| call.link.is_none());
                let chat = chat.map(|call| call.chat.clone());
                if let Some(chat) = chat.filter(|chat| self.picked.as_ref() != Some(chat)) {
                    self.go_to(&chat);
                }
            }
            // The next call begins with the camera that looks at whoever holds the phone.
            (true, false) if self.touch.get() => self.use_device(DeviceKind::Camera, ""),
            _ => {}
        }
        if was != is {
            if was.is_some() && self.picked == was {
                (self.picked, self.waiting) = (None, false);
            }
            self.show_link_call();
        }
        self.keep_videos();
        self.greet_now();
        self.look_at_lines();
    }

    /// The newest of everything. Drafts, scrolling and what is open stay as they are.
    pub fn set_view(&mut self, view: View) {
        let before = std::mem::replace(&mut self.view, view);
        self.tell_secret();
        let open = self.view.open.clone();
        let (was, is) = (before.open.as_ref().map(|o| &o.id), open.as_ref().map(|o| &o.id));

        if self.waiting && is == self.picked.as_ref() {
            self.waiting = false;
        } else if self.waiting
            && self.view.not_opened != before.not_opened
            && self.view.not_opened.as_ref().map(|(id, _)| id) == self.picked.as_ref()
        {
            // The trouble says why.
            (self.waiting, self.picked, self.wanted) = (false, None, None);
        } else if !self.waiting && was != is {
            self.picked = is.cloned();
        }
        if was != is {
            self.opened();
        } else if let (Some(before), Some(now)) = (&before.open, &open) {
            // When none came, the button asks again: by itself, a server that fails would be asked
            // without end.
            if first_line(before) != first_line(now) {
                self.asked_older = None;
            }
        }
        // A form that has done its work: passwords are not kept.
        if !matches!(self.view.stage, Stage::SignedOut { .. }) {
            self.sign = Sign { server: std::mem::take(&mut self.sign.server), ..Sign::default() };
        }
        if matches!(before.stage, Stage::Ready { .. })
            && !matches!(self.view.stage, Stage::Ready { .. })
        {
            self.forget();
            self.tell_secret();
        }
        if self.view.safety.behind > before.safety.behind {
            self.leaving = Leaving::No;
            self.show(Sheet::SignOut);
            self.leaving = Leaving::Behind;
        }
        // Without the backup that was there when somebody agreed, it is another question.
        if self.leaving == Leaving::Behind
            && self.told == Backup::On
            && self.view.safety.backup != Backup::On
        {
            self.leaving = Leaving::No;
        }
        if self.view.safety.device != Device::Unconfirmed {
            self.asked_to_confirm = false;
            if self.sheet == Some(Sheet::Confirm) {
                self.back();
            }
        } else if self.sheet == Some(Sheet::Confirm)
            && (before.line, self.view.line) != (Line::Online, Line::Online)
            && self.view.line == Line::Online
        {
            self.ask(Ask::MyDevices);
        }
        // It was answered on another device, or taken back.
        if let Some(Sheet::Invited(chat)) = &self.sheet
            && self.invites(chat).is_none()
        {
            self.hide();
        }
        self.greet_now();
        self.name_draft();
        self.pictures.refresh(&self.view.media);
        self.want_faces();
        self.play_when_there();
        if self.view.reported != before.reported
            && let Some(who) = self.reporting.take()
        {
            self.show(Sheet::Reported(who));
        }
        if self.sheet == Some(Sheet::Calls) && self.view.calls.missed > 0 {
            self.ask(Ask::CallsSeen);
        }
        // It was read on another device.
        let waits = |view: &View| {
            let open = view.open.as_ref()?;
            Some(view.chats.iter().find(|chat| chat.id == open.id)?.unread > 0)
        };
        if self.looking_at.is_none() && was == is && waits(&before) == Some(true) {
            let last = self.view.open.as_ref().and_then(|open| open.lines.last());
            if waits(&self.view) == Some(false) {
                self.read_to = last.map(|row| row.id.clone());
            }
        }
        self.look_at_lines();
        self.find_new();
    }

    /// Somebody has signed out: nothing of theirs is for whoever comes next.
    fn forget(&mut self) {
        self.stop_playing();
        self.stop_reading();
        let old = std::mem::replace(self, Self::new(|_| ()));
        self.view = old.view;
        self.send = old.send;
        self.send_call = old.send_call;
        self.send_allow = old.send_allow;
        self.look_for_update = old.look_for_update;
        self.newer = old.newer;
        (self.needs, self.greet) = (old.needs, old.greet);
        self.on_look = old.on_look;
        self.reads_link = old.reads_link;
        self.on_secret = old.on_secret;
        self.secret = old.secret;
        (self.theme, self.kit, self.as_phone) = (old.theme, old.kit, old.as_phone);
        self.on_theme = old.on_theme;
        (self.notices, self.on_notices) = (old.notices, old.on_notices);
        self.closed = old.closed;
        (self.lock, self.version) = (old.lock.signed_out(), old.version);
        (self.waker, self.on_sound) = (old.waker, old.on_sound);
        self.photos = old.photos.empty();
        self.documents = old.documents;
        self.active = old.active;
        self.looking_at = old.looking_at;
        self.sign = old.sign;
        self.pictures = old.pictures;
        self.pictures.shrink();
        self.pictures.keep(&HashSet::new());
    }

    /// What a draft is about was perhaps still on its way when it was begun. By its line it could
    /// not be found again after the chat was closed.
    fn name_draft(&mut self) {
        let draft = self.draft();
        let lines =
            [draft.edit.as_ref(), draft.reply.as_ref().and_then(|reply| reply.line.as_ref())];
        let [edit, reply] = lines.map(|line| Some(self.lasting(line?)));
        let draft = self.draft_mut();
        draft.edit = edit;
        if let Some(about) = &mut draft.reply {
            about.line = reply;
        }
    }

    /// What stands for this message as long as possible.
    fn lasting(&self, line: &LineId) -> LineId {
        let event = self.message(line).and_then(|m| m.event.clone());
        event.map_or_else(|| line.clone(), LineId)
    }

    /// Another chat is on the screen than before.
    fn opened(&mut self) {
        (self.menu, self.emoji, self.flash) = (None, None, None);
        (self.member_menu, self.attaching, self.pull) = (None, false, None);
        (self.pin, self.mention) = (0, (0, None));
        self.stop_playing();
        (self.seen, self.asked_older) = (None, None);
        (self.far_up, self.at_end, self.dropping) = (false, false, false);
        self.lines = 0..0;
        self.show_new = true;
        self.read_to = None;
        self.find_new();
        self.leave_chat_sheet();
        self.keep_drafts();
        if let Some(open) = &self.view.open {
            let draft = self.drafts.entry(open.id.clone()).or_default();
            // From the last time the app was on.
            if !self.kept.contains_key(&open.id) {
                self.kept.insert(open.id.clone(), open.draft.to_string());
                if draft.text.text.is_empty() {
                    draft.text.text = open.draft.to_string();
                    to_end(&mut draft.text);
                }
            }
            // It was never sent as long as the chat was open, so its line is gone. What was written
            // about it stays.
            if draft.edit.as_ref().is_some_and(|line| !line.lasts()) {
                draft.edit = None;
                if let Some(aside) = draft.aside.take().filter(|aside| !aside.is_empty()) {
                    draft.text.text = format!("{aside}\n{}", draft.text.text);
                    to_end(&mut draft.text);
                }
            }
            let line = draft.reply.as_ref().and_then(|reply| reply.line.as_ref());
            if line.is_some_and(|line| !line.lasts()) {
                draft.reply = None;
            }
        }
        let faces = self.faces();
        self.pictures.keep(&faces);
    }

    /// A sheet about a chat that is not on the screen any more goes with it.
    fn leave_chat_sheet(&mut self) {
        if self.sheet.as_ref().is_some_and(Sheet::of_chat) {
            self.sheet = None;
            self.stop_reading();
            self.stop_unseen();
            self.tell_secret();
            self.form = Form::default();
            self.pictures.shrink();
        }
    }

    /// The faces that are on the screen, but for those between the lines and in the details.
    fn faces(&self) -> HashSet<MediaId> {
        let found = self.hits().iter().map(|hit| &hit.chat);
        let shown: HashSet<_> = self.listed.iter().chain(found).collect();
        let chats = self.view.chats.iter().filter(|chat| shown.contains(&chat.id));
        let mut faces: HashSet<_> = chats.filter_map(|chat| chat.picture.clone()).collect();
        if let Stage::Ready { me, .. } = &self.view.stage {
            faces.extend(me.picture.clone());
        }
        if let Some(open) = &self.view.open {
            faces.extend(open.picture.clone());
        }
        faces.extend(self.view.found.people.iter().filter_map(|p| p.picture.clone()));
        // These have the faces of chats that may be far down in the list.
        let calls = self.view.calls.calls.iter().take(40).map(|call| &call.chat);
        let marked = self.view.starred.iter().take(40).map(|hit| &hit.chat);
        let of: HashSet<_> = match &self.sheet {
            Some(Sheet::Calls) => calls.collect(),
            Some(Sheet::Starred(_)) => marked.collect(),
            Some(Sheet::Blocked) => {
                faces.extend(self.view.blocked.iter().filter_map(|p| p.picture.clone()));
                HashSet::new()
            }
            Some(Sheet::Find) => find::chats(self).map(|chat| &chat.id).collect(),
            Some(Sheet::Invited(id)) => HashSet::from([id]),
            Some(Sheet::Forward(_)) => self.view.chats.iter().take(60).map(|c| &c.id).collect(),
            _ => HashSet::new(),
        };
        let chats = self.view.chats.iter().filter(|chat| of.contains(&chat.id));
        faces.extend(chats.filter_map(|chat| chat.picture.clone()));
        let page = self.over_page().or(self.sheet.as_ref());
        if page == Some(&Sheet::Shared) {
            faces.extend(self.shared_pictures().cloned());
        }
        if let Some(Sheet::Album(line)) = page
            && let Some(message) = self.message(line)
        {
            faces.extend(pictures(&message.body, usize::MAX).cloned());
        }
        faces
    }

    fn want_faces(&mut self) {
        for face in self.faces() {
            self.want(&face);
        }
        if self.details {
            self.want_members();
        }
        self.let_go();
    }

    /// These chats of the list are on the screen.
    pub(crate) fn saw_chats(&mut self, chats: Vec<ChatId>) {
        if self.listed != chats {
            self.listed = chats;
            self.want_faces();
        }
    }

    /// Lets go of pictures that are far away, when there are many.
    fn let_go(&mut self) {
        if self.pictures.many() {
            let keep = match self.open().cloned() {
                Some(open) => self.near(&open),
                None => self.faces(),
            };
            self.pictures.keep(&keep);
        }
    }

    fn want_members(&mut self) {
        let Some(open) = self.view.open.clone() else {
            return;
        };
        for picture in member_faces(&open) {
            self.want(picture);
        }
    }

    pub(crate) fn want(&mut self, media: &MediaId) {
        if self.pictures.want(media, &self.view.media) {
            self.ask(Ask::Fetch(media.clone()));
        }
    }

    pub(crate) fn fetch_again(&mut self, media: &MediaId) {
        self.pictures.ask_again(media, &self.view.media);
        self.ask(Ask::FetchAgain(media.clone()));
    }

    // ---- The open chat

    /// The open chat, once it is the one that was chosen.
    pub(crate) fn open(&self) -> Option<&Arc<OpenChat>> {
        self.view.open.as_ref().filter(|open| Some(&open.id) == self.picked.as_ref())
    }

    pub fn pick(&mut self, id: &ChatId, tx: &mut Tx) {
        self.go_to(id);
        // On a phone the keyboard would cover half of what somebody came to read.
        if !self.touch.get() {
            tx.focus_when_shown("write", false);
        }
    }

    pub(crate) fn go_to(&mut self, id: &ChatId) {
        self.wanted = None;
        self.stop_typing();
        self.details = false;
        self.call_big = false;
        self.full = None;
        if self.picked.as_ref() != Some(id) {
            self.leave_chat_sheet();
            self.picked = Some(id.clone());
            self.waiting = self.view.open.as_ref().is_none_or(|open| open.id != *id);
            self.ask(Ask::Open(id.clone()));
        }
        self.look_at_lines();
    }

    /// Goes into a call. What it is steered with is in its chat.
    pub(crate) fn go_in(&mut self, id: &ChatId, ask: CallAsk) {
        self.go_to(id);
        self.ask_call(ask);
    }

    /// Shows the call by link that I am in. It stands where a chat would, and no chat is open.
    pub(crate) fn show_link_call(&mut self) {
        let Some(call) = self.calls.current.as_ref().filter(|call| call.link.is_some()) else {
            return;
        };
        let id = call.chat.clone();
        if self.picked.as_ref() != Some(&id) {
            self.close();
            // No chat ever comes for it, so whichever was still on its way is not shown.
            (self.picked, self.waiting) = (Some(id), true);
            self.look_at_lines();
        }
    }

    /// The call that is on the whole pane, instead of a chat.
    pub(crate) fn link_call(&self) -> Option<&Current> {
        let current = self.calls.current.as_ref();
        current.filter(|call| call.link.is_some() && Some(&call.chat) == self.picked.as_ref())
    }

    /// Something in a message was pressed.
    pub(crate) fn follow(&mut self, to: &str, tx: &mut Tx) {
        if let Some(server) = (self.reads_link)(to) {
            return self.show(Sheet::JoinLink { address: to.into(), server: server.into() });
        }
        // Only what a browser or a mail program opens: a message must not start programs.
        if ["https://", "http://", "mailto:"].iter().any(|kind| to.starts_with(kind)) {
            let _ = tx.open_url(to);
        }
    }

    /// Goes into the call of a link. It is shown when it is there.
    pub(crate) fn join_link(&mut self, address: &Arc<str>) {
        self.hide();
        self.ask_call(CallAsk::JoinLink(address.clone()));
        // Already in it, so nothing new comes.
        let there = self.calls.current.as_ref().and_then(|call| call.link.as_ref());
        if there == Some(address) {
            self.show_link_call();
        }
    }

    pub(crate) fn join_pasted(&mut self) {
        if let Some((address, server)) = self.pasted_link() {
            self.show(Sheet::JoinLink { address, server });
        }
    }

    /// The call link in the field, and its server.
    pub(crate) fn pasted_link(&self) -> Option<(Arc<str>, Arc<str>)> {
        let address = self.form.find.text.trim();
        Some((address.into(), (self.reads_link)(address)?.into()))
    }

    /// An empty id is whatever the system uses.
    pub(crate) fn use_device(&mut self, kind: DeviceKind, id: &str) {
        let devices = Arc::make_mut(&mut self.calls.devices);
        let devices = match kind {
            DeviceKind::Microphone => &mut devices.microphones,
            DeviceKind::Speaker => &mut devices.speakers,
            DeviceKind::Camera => &mut devices.cameras,
        };
        // One that is unplugged is in the list only as the chosen one.
        let device = devices.all.iter().chain(&devices.chosen).find(|d| *d.id == *id).cloned();
        if devices.chosen != device {
            devices.chosen = device.clone();
            self.ask_call(CallAsk::Use(kind, device));
        }
    }

    /// Whether a phone's calls are heard from its loudspeaker. Nothing where there is no choice.
    pub(crate) fn is_loud(&self) -> Option<bool> {
        let speakers = &self.calls.devices.speakers;
        let now = speakers.chosen.as_ref().or(speakers.all.first())?;
        (speakers.all.len() > 1).then_some(&*now.id == "loud")
    }

    /// Goes on with the other of a phone's two.
    pub(crate) fn other_device(&mut self, kind: DeviceKind) {
        let devices = match kind {
            DeviceKind::Speaker => &self.calls.devices.speakers,
            _ => &self.calls.devices.cameras,
        };
        let now = devices.chosen.as_ref().or(devices.all.first());
        if let Some(other) = devices.all.iter().find(|one| Some(*one) != now) {
            self.use_device(kind, &other.id.clone());
        }
    }

    pub(crate) fn enlarge_call(&mut self, on: bool) {
        self.call_big = on;
        self.look_at_lines();
    }

    /// Goes to a message that was looked for.
    pub(crate) fn pick_message(&mut self, hit: &Hit, tx: &mut Tx) {
        self.pick(&hit.chat, tx);
        self.wanted = Some(hit.message.clone());
        self.ask(Ask::Reach { chat: hit.chat.clone(), message: hit.message.clone() });
    }

    /// Asks for a chat that is not in the list yet. It is shown when it comes, whatever was
    /// chosen before.
    pub(crate) fn begin(&mut self, ask: Ask) {
        self.waiting = false;
        self.ask(ask);
        self.hide();
    }

    pub(crate) fn close(&mut self) {
        self.stop_typing();
        self.leave_chat_sheet();
        self.picked = None;
        self.waiting = false;
        self.details = false;
        self.call_big = false;
        self.full = None;
        self.ask(Ask::Close);
    }

    /// Lines came, went, or were scrolled over.
    pub(crate) fn saw_lines(&mut self, lines: Range<usize>) {
        self.lines = lines;
        self.look_at_lines();
    }

    pub(crate) fn reached_end(&mut self, at_end: bool) {
        self.at_end = at_end;
        self.look_at_lines();
    }

    /// Whether somebody looks at the window and nothing else.
    pub fn became_active(&mut self, active: bool) {
        self.active = active;
        if !active {
            self.keep_drafts();
        }
        self.lock.became_active(active);
        self.quiet_if_locked();
        // Perhaps they were in the system's settings.
        self.ask_allow(AllowAsk::Look);
        self.look_at_lines();
    }

    fn quiet_if_locked(&mut self) {
        if self.lock.locked() {
            self.stop_playing();
        }
    }

    /// The chat whose lines are on the screen: no call, no sheet and no details over them, and
    /// nobody works in another window.
    pub(crate) fn looks_at(&self) -> Option<&ChatId> {
        let open = self.open()?;
        let mut calls = self.calls.current.iter();
        let hidden = ((self.call_over.get() || self.full.is_some())
            && calls.any(|call| call.chat == open.id))
            || (self.details && !self.roomy.get())
            || self.sheet.is_some()
            || self.is_locked()
            || self.view.safety.checking.is_some()
            || self.view.safety.other_backup.is_some()
            || self.view.safety.new_key.is_some();
        (self.active && !hidden).then_some(&open.id)
    }

    pub(crate) fn look_at_lines(&mut self) {
        let now = self.looks_at().cloned();
        if self.looking_at != now {
            // What was new is not any more when somebody comes back to it.
            if self.looking_at.is_some() && self.seen.is_some() {
                self.read_to.clone_from(&self.seen);
                self.find_new();
            }
            self.looking_at.clone_from(&now);
            (self.on_look)(now);
        }
        let Some(open) = self.open().cloned() else {
            return;
        };
        if self.lines.is_empty() {
            return;
        }
        // A screenful early, so that the older lines are there before they are needed.
        if self.lines.start < 12
            && open.older == Older::More
            // Locked ones take no room, so that would go on to the beginning of the chat.
            && !open.lines.first().is_some_and(|row| locked(&row.what))
            && let Some(first) = first_line(&open)
            && self.asked_older.as_ref() != Some(first)
        {
            self.asked_older = Some(first.clone());
            self.ask_here(Ask::Older);
        }
        // One more at each end: the picture's size is known before it comes on the screen.
        let from = self.lines.start.saturating_sub(1).min(open.lines.len());
        let to = (self.lines.end + 1).min(open.lines.len());
        for row in &open.lines[from..to] {
            let What::Message(message) = &row.what else {
                continue;
            };
            for picture in pictures(&message.body, album::SHOWN) {
                self.want(picture);
            }
            let faces = message.seen.iter().map(|reader| &reader.who).chain(Some(&message.from));
            for picture in faces.filter_map(|p| p.picture.as_ref()) {
                self.want(picture);
            }
        }
        let last = open.lines.last().map(|row| row.id.clone());
        if self.at_end
            && self.looking_at.is_some()
            && self.seen != last
            && let Some(last) = last
        {
            self.seen = Some(last.clone());
            // What comes while somebody looks is not new to them.
            if self.new_at.is_none() {
                self.read_to = Some(last.clone());
            }
            self.ask_here(Ask::Seen(last));
        }
        self.let_go();
    }

    /// Finds out where "new" stands: above the first message that has not been read, until somebody
    /// answers.
    fn find_new(&mut self) {
        let first = self.open().and_then(|open| {
            let at = |line: &LineId| open.lines.iter().position(|row| row.id == *line);
            let from = match &self.read_to {
                Some(read) => at(read)? + 1,
                None => at(open.unread.as_ref()?)?,
            };
            let mut first = None;
            for row in &open.lines[from..] {
                match &row.what {
                    What::Message(message) if message.mine => first = None,
                    What::Message(_) => first = first.or(Some(&row.id)),
                    _ => {}
                }
            }
            first.cloned()
        });
        self.new_at = first;
    }

    /// The pictures that are on the screen or may soon be.
    fn near(&self, open: &OpenChat) -> HashSet<MediaId> {
        const AROUND: usize = 30;
        let mut near = self.faces();
        if let Some(Sheet::Picture { media, .. }) = &self.sheet {
            near.insert(media.clone());
            let beside = self
                .among(media)
                .into_iter()
                .flat_map(|(all, at)| all.into_iter().skip(at.saturating_sub(1)).take(3));
            near.extend(beside.filter_map(|one| match one {
                Sheet::Picture { media, .. } => Some(media),
                _ => None,
            }));
        }
        if self.details {
            near.extend(member_faces(open).cloned());
        }
        let from = self.lines.start.saturating_sub(AROUND).min(open.lines.len());
        let to = (self.lines.end + AROUND).min(open.lines.len());
        for row in &open.lines[from..to] {
            if let What::Message(message) = &row.what {
                near.extend(pictures(&message.body, album::SHOWN).cloned());
                let faces =
                    message.seen.iter().map(|reader| &reader.who).chain(Some(&message.from));
                near.extend(faces.filter_map(|person| person.picture.clone()));
            }
        }
        near
    }

    pub(crate) fn ask_older(&mut self) {
        self.asked_older = self.open().and_then(|open| first_line(open).cloned());
        self.ask_here(Ask::Older);
    }

    pub(crate) fn message(&self, line: &LineId) -> Option<&Arc<Message>> {
        let row = self.open()?.lines.iter().rev().find(|row| match &row.what {
            What::Message(message) => row.id == *line || message.event.as_ref() == Some(&line.0),
            _ => false,
        })?;
        match &row.what {
            What::Message(message) => Some(message),
            _ => None,
        }
    }

    pub(crate) fn jump(&mut self, line: &LineId, tx: &mut Tx) {
        tx.scroll_center(line.to_string());
        self.flash = Some((line.clone(), tx.clock() + FLASH_FOR));
        tx.wake_after_key(FLASH, std::time::Duration::from_secs_f64(FLASH_FOR));
    }

    pub(crate) fn show_newest(&mut self, tx: &mut Tx) {
        tx.scroll_to_bottom("lines");
    }

    // ---- Writing

    pub(crate) fn draft(&self) -> &Draft {
        self.open().and_then(|open| self.drafts.get(&open.id)).unwrap_or(&self.nothing)
    }

    pub(crate) fn draft_mut(&mut self) -> &mut Draft {
        match self.open().map(|open| open.id.clone()) {
            Some(id) => self.drafts.entry(id).or_default(),
            None => &mut self.nothing,
        }
    }

    pub(crate) fn typed(&mut self, tx: &mut Tx) {
        self.mention.0 = 0;
        // The one that was chosen or sent away may be gone, and another one be written there.
        let at = self.mention.1;
        if at.is_some_and(|at| self.draft().text.text.as_bytes().get(at) != Some(&b'@')) {
            self.mention.1 = None;
        }
        if self.keep.is_none() {
            self.keep = Some(tx.clock() + KEEP_AFTER);
            tx.wake_after_key(KEEP, std::time::Duration::from_secs_f64(KEEP_AFTER));
        }
        if self.draft().text.text.trim().is_empty() {
            return self.stop_typing();
        }
        // Changing something old is nothing to wait for.
        if self.draft().edit.is_some() {
            return;
        }
        let Some(chat) = self.open().map(|open| open.id.clone()) else {
            return;
        };
        if self.typed.replace((tx.clock(), chat)).is_none() {
            self.ask_here(Ask::Typing(true));
            tx.wake_after_key(TYPED, std::time::Duration::from_secs_f64(TYPING_STOPS));
        }
    }

    /// Has what is being written kept, in every chat where that has changed.
    fn keep_drafts(&mut self) {
        self.keep = None;
        for (chat, draft) in &self.drafts {
            // The words of an older message are there anyway.
            let text = match &draft.edit {
                Some(_) => draft.aside.as_deref().unwrap_or_default(),
                None => &*draft.text.text,
            };
            let kept = self.kept.get(chat).map_or("", |kept| kept);
            if text != kept {
                self.kept.insert(chat.clone(), text.to_string());
                (self.send)(Ask::Draft { chat: chat.clone(), text: text.to_string() });
            }
        }
    }

    fn stop_typing(&mut self) {
        if let Some((_, chat)) = self.typed.take() {
            self.ask(Ask::In(chat, Box::new(Ask::Typing(false))));
        }
    }

    pub(crate) fn can_send(&self) -> bool {
        let draft = self.draft();
        let words = !draft.text.text.trim().is_empty();
        words || (draft.edit.is_none() && draft.has_files())
    }

    pub(crate) fn submit(&mut self, tx: &mut Tx) {
        if !self.can_send() || self.draft().text.is_composing() || self.open().is_none() {
            return;
        }
        let draft = self.draft_mut();
        let text = draft.text.text.trim().to_string();
        if let Some(line) = draft.edit.clone() {
            let same =
                self.message(&line).is_some_and(|m| written(&m.body).as_deref() == Some(&*text));
            self.stop_edit();
            if !same {
                self.ask_here(Ask::Edit { line, text });
            }
            return;
        }
        let focused = draft.text.focused;
        draft.text = TextEdit::default();
        draft.text.focused = focused;
        self.mention = (0, None);
        let draft = self.draft_mut();
        let mut reply = draft.reply.take().and_then(|quote| quote.line);
        let files = std::mem::take(&mut draft.files);
        let pictures = std::mem::take(&mut draft.pictures);
        let mut caption = Some(text).filter(|text| !text.is_empty());
        self.stop_typing();
        if !files.is_empty() || !pictures.is_empty() {
            let (caption, reply) = (caption.take(), reply.take());
            self.ask_here(Ask::SendFiles { pictures, paths: files, caption, reply });
        }
        if let Some(text) = caption {
            self.ask_here(Ask::Say { text, reply });
        }
        self.keep_drafts();
        self.show_newest(tx);
    }

    /// Keys in the field where messages are written.
    pub(crate) fn write_key(&mut self, key: &KeyEvent, tx: &mut Tx) -> bool {
        if mention::key(self, key, tx) {
            return true;
        }
        let draft = self.draft();
        let plain = key.mods == rune::Mods::default();
        match key.key {
            Key::Up if plain && draft.text.text.is_empty() && !draft.text.is_composing() => {
                let mine = self.open().and_then(|open| {
                    open.lines.iter().rev().find_map(|row| match &row.what {
                        // One that is still on its way has no name yet that lasts.
                        What::Message(m)
                            if m.mine
                                && m.can_edit
                                && m.sent == Sent::Yes
                                && written(&m.body).is_some() =>
                        {
                            Some(row.id.clone())
                        }
                        _ => None,
                    })
                });
                mine.is_some_and(|line| {
                    self.start_edit(&line);
                    true
                })
            }
            Key::Escape if plain && draft.edit.is_some() => {
                self.stop_edit();
                true
            }
            Key::Escape if plain && draft.reply.is_some() => {
                self.draft_mut().reply = None;
                true
            }
            _ => false,
        }
    }

    pub(crate) fn start_edit(&mut self, line: &LineId) {
        let Some(text) = self.message(line).and_then(|m| written(&m.body)) else {
            return;
        };
        self.stop_typing();
        let line = self.lasting(line);
        let draft = self.draft_mut();
        if draft.edit.replace(line).is_none() {
            draft.aside = Some(std::mem::take(&mut draft.text.text));
        }
        draft.text = TextEdit::new(text);
        draft.text.focused = true;
        to_end(&mut draft.text);
    }

    pub(crate) fn stop_edit(&mut self) {
        let draft = self.draft_mut();
        draft.edit = None;
        let aside = draft.aside.take().unwrap_or_default();
        let focused = draft.text.focused;
        draft.text = TextEdit::new(aside);
        draft.text.focused = focused;
        to_end(&mut draft.text);
    }

    pub(crate) fn start_reply(&mut self, line: &LineId) {
        let Some(quote) = self.quote(line) else {
            return;
        };
        if self.draft().edit.is_some() {
            self.stop_edit();
        }
        let draft = self.draft_mut();
        draft.reply = Some(quote);
        draft.text.focused = true;
    }

    /// The message on this line, for one that answers it.
    fn quote(&self, line: &LineId) -> Option<Quote> {
        let message = self.message(line)?;
        Some(Quote {
            line: Some(self.lasting(line)),
            from: message.from.name.clone(),
            text: excerpt(&message.body).unwrap_or_default(),
        })
    }

    // ---- Files

    pub(crate) fn attach(&mut self, paths: &[PathBuf]) {
        if self.draft().edit.is_some() {
            self.stop_edit();
        }
        let draft = self.draft_mut();
        for path in paths {
            if !draft.files.contains(path) {
                draft.files.push(path.clone());
            }
        }
        draft.text.focused = true;
    }

    /// The same for a chat that may not be open any more.
    pub(crate) fn attach_in(&mut self, chat: &ChatId, path: PathBuf) {
        if self.open().is_some_and(|open| open.id == *chat) {
            // Without the keyboard, which would cover what was chosen.
            let focused = self.draft().text.focused;
            self.attach(&[path]);
            self.draft_mut().text.focused = focused;
        } else {
            self.drafts.entry(chat.clone()).or_default().files.push(path);
        }
    }

    /// Says it until it is put away.
    pub(crate) fn note(&mut self, words: &'static str) {
        self.said = Some(words);
    }

    /// Something went wrong that belongs to no message.
    pub(crate) fn trouble(&self) -> Option<&str> {
        self.said.or(self.view.trouble.as_deref())
    }

    pub(crate) fn dismiss(&mut self) {
        if self.said.take().is_none() {
            self.ask(Ask::Dismiss);
        }
    }

    pub(crate) fn choose_files(&mut self, tx: &mut Tx) {
        // The chat may be another one by the time the dialog closes.
        let chat = self.picked.clone();
        tx.open_files(
            FileDialogOptions::default(),
            move |s: &mut Window, answer, _| match answer {
                Ok(Some(paths)) if s.picked == chat => s.attach(&paths),
                Ok(_) => {}
                Err(_) => s.no_dialog(),
            },
        );
    }

    pub(crate) fn paste(&mut self, content: &ClipboardContent) -> bool {
        if !content.files().is_empty() {
            self.attach(content.files());
            return true;
        }
        // Copied words often bring a picture of themselves; the words are what is wanted.
        let Some(image) = content.image().filter(|_| content.text().trim().is_empty()) else {
            return false;
        };
        if self.draft().edit.is_some() {
            self.stop_edit();
        }
        self.draft_mut().pictures.push(image.png().to_vec());
        true
    }

    pub(crate) fn save_file(&mut self, media: &MediaId, name: &str, tx: &mut Tx) {
        // The name is the sender's: only its last part, so that it cannot choose the folder.
        let name = name.rsplit(['/', '\\']).next().unwrap_or_default().trim_start_matches('.');
        let name = if name.is_empty() { "file" } else { name };
        if self.photos.here {
            return self.hand_over(media, name.into(), tx);
        }
        let options =
            FileDialogOptions { file_name: Some(name.into()), ..FileDialogOptions::default() };
        let media = media.clone();
        tx.save_file(options, move |s: &mut Window, answer, _| match answer {
            Ok(Some(to)) => s.ask(Ask::Save { media, to }),
            Ok(None) => {}
            Err(_) => s.no_dialog(),
        });
    }

    /// Or a press on the button would do nothing, and nobody would know why.
    pub(crate) fn no_dialog(&mut self) {
        self.note(WORDS.no_dialog);
    }

    pub(crate) fn choose_my_picture(&mut self, title: &str, tx: &mut Tx) {
        self.choose_picture(title, For::Me, tx);
    }

    /// For the open chat, also when another one is open by the time it was chosen.
    pub(crate) fn choose_chat_picture(&mut self, title: &str, tx: &mut Tx) {
        if let Some(chat) = self.picked.clone() {
            self.choose_picture(title, For::Chat(chat), tx);
        }
    }

    // ---- What stands over the window

    /// The settings, whatever else is shown. Nothing before somebody has signed in.
    pub fn open_settings(&mut self) {
        if matches!(self.view.stage, Stage::Ready { .. }) && !self.is_locked() {
            // What needs something done comes first.
            let waits = self.waits().is_some();
            self.show_part(if waits { Part::Privacy } else { Part::Account });
            // A list of them says it itself.
            self.in_part = false;
        }
    }

    /// Whom to write to. Nothing before somebody has signed in, as for the settings.
    pub fn new_chat(&mut self) {
        if matches!(self.view.stage, Stage::Ready { .. }) && !self.is_locked() {
            self.show(Sheet::NewChat { group: false });
        }
    }

    /// The calls there were.
    pub fn show_calls(&mut self) {
        if matches!(self.view.stage, Stage::Ready { .. }) && !self.is_locked() {
            self.show(Sheet::Calls);
        }
    }

    /// The picture on show as large as the window lets it be. Nothing when there is none.
    pub fn fit_picture(&mut self, tx: &mut Tx) {
        if matches!(self.sheet, Some(Sheet::Picture { .. })) {
            self.zoom.fit(tx);
        }
    }

    pub(crate) fn show_part(&mut self, part: Part) {
        self.part = part;
        if self.sheet != Some(Sheet::Settings) {
            self.show(Sheet::Settings);
        }
        // Shown already, so nobody has asked yet.
        else if part == Part::Calls {
            self.ask_call(CallAsk::FindDevices);
        }
        self.in_part = true;
    }

    /// From a part to the list of them.
    pub(crate) fn leave_part(&mut self) {
        self.in_part = false;
        // A name that was not saved is not there the next time.
        self.fill_in_me();
    }

    fn fill_in_me(&mut self) {
        if let Stage::Ready { me, .. } = &self.view.stage {
            self.form.me = TextEdit::new(&*me.name);
        }
    }

    /// What is missing for messages to be safe.
    pub(crate) fn waits(&self) -> Option<&'static str> {
        let safety = &self.view.safety;
        if safety.device == Device::Unconfirmed {
            Some(WORDS.not_confirmed)
        } else {
            (safety.backup == Backup::Off).then_some(WORDS.no_key)
        }
    }

    pub(crate) fn show(&mut self, sheet: Sheet) {
        // Nothing is begun any more that the account may be gone for.
        if self.leaving == Leaving::Waiting {
            return;
        }
        (self.menu, self.emoji) = (None, None);
        (self.chat_menu, self.member_menu, self.attaching) = (None, None, false);
        self.form = Form::default();
        self.leave_find();
        self.stop_reading();
        self.leaving = Leaving::No;
        match &sheet {
            Sheet::NewChat { .. } | Sheet::AddPeople => self.form.find = field(""),
            Sheet::Rename => {
                let open = self.open().cloned();
                let (name, about) =
                    open.as_ref().map_or(("", ""), |open| (&*open.name, &*open.about));
                (self.form.name, self.form.about) = (field(name), TextEdit::new(about));
                self.form.name.focused = !self.touch.get();
            }
            Sheet::Forward(_) => {
                self.form.find = field("");
                self.form.find.focused = !self.touch.get();
            }
            Sheet::Find => self.filter = field(""),
            Sheet::Calls => self.ask(Ask::CallsSeen),
            Sheet::Starred(_) => self.ask(Ask::Starred),
            Sheet::Shared => self.ask_here(Ask::Shared { more: false }),
            Sheet::Report { .. } => self.form.about = field(""),
            Sheet::Settings => {
                self.ask(Ask::MyDevices);
                if self.part == Part::Calls && !self.touch.get() {
                    self.ask_call(CallAsk::FindDevices);
                }
            }
            Sheet::Confirm => {
                self.form.name = field("");
                self.ask(Ask::MyDevices);
            }
            Sheet::EnterKey
            | Sheet::RemoveDevice(_)
            | Sheet::StartOver
            | Sheet::ChangePassword
            | Sheet::DeleteAccount => self.form.name = field(""),
            Sheet::LockByPassword(_) => (self.lock.typed, self.lock.wrong) = (field(""), false),
            Sheet::CallDevices => self.ask_call(CallAsk::FindDevices),
            Sheet::Welcome => self.ask_allow(AllowAsk::Look),
            Sheet::Picture { media, .. } => {
                self.zoom = ImageZoom::new();
                if !matches!(self.sheet, Some(Sheet::Picture { .. })) {
                    self.swipe = Swipe::default();
                }
                if self.pictures.enlarge(media, &self.view.media) {
                    self.ask(Ask::Fetch(media.clone()));
                }
            }
            _ => (),
        }
        let settings = self.sheet == Some(Sheet::Settings) || self.over_settings();
        self.over_settings = settings && sheet != Sheet::Settings;
        self.in_part &= settings;
        // The photos of a chat are there again after one of them.
        let of_page =
            matches!(sheet, Sheet::Picture { .. } | Sheet::Video { .. } | Sheet::Document { .. });
        self.over_page = match self.sheet.take() {
            _ if !of_page => None,
            Some(page @ (Sheet::Shared | Sheet::Album(_))) => Some(page),
            Some(_) => self.over_page.take(),
            None => None,
        };
        if settings || sheet == Sheet::Settings {
            self.fill_in_me();
        }
        self.sheet = Some(sheet);
        self.want_beside();
        self.stop_unseen();
        self.tell_secret();
        self.want_faces();
        self.look_at_lines();
    }

    pub(crate) fn over_page(&self) -> Option<&Sheet> {
        self.over_page.as_ref().filter(|_| self.sheet.is_some())
    }

    /// The pictures on the page of the open chat, as many as fit on a few screens.
    fn shared_pictures(&self) -> impl Iterator<Item = &MediaId> {
        let open = self.open().map(|open| &open.id);
        let shared = self.view.shared.iter().filter(move |shared| Some(&shared.chat) == open);
        shared.flat_map(|shared| &shared.pictures).take(120).filter_map(|sent| match &sent.body {
            Body::Picture(file) => Some(&file.media),
            _ => None,
        })
    }

    pub(crate) fn report(&mut self, who: &Person, message: Option<Arc<str>>) {
        let why = self.form.about.text.trim().to_string();
        self.reporting = Some(who.clone());
        self.ask_here(Ask::Report { who: who.id.clone(), message, why });
        self.hide();
    }

    /// They are among those I do not want to hear from.
    pub(crate) fn has_blocked(&self, who: &PersonId) -> bool {
        self.view.blocked.iter().any(|person| person.id == *who)
    }

    /// The other one in a private chat.
    pub(crate) fn other(&self) -> Option<&Person> {
        let open = self.open().filter(|open| open.kind == Kind::Private)?;
        let Stage::Ready { me, .. } = &self.view.stage else { return None };
        let mut others = open.members.iter().filter(|member| member.person.id != me.id);
        others.next().map(|member| &member.person)
    }

    /// Whether the settings are to be there again after what is shown now.
    pub(crate) fn over_settings(&self) -> bool {
        self.over_settings && self.sheet.is_some()
    }

    /// Puts away what is shown, for what it was opened from.
    pub(crate) fn back(&mut self) {
        if let Some(page) = self.over_page().cloned() {
            return self.show(page);
        }
        if !self.over_settings() {
            return self.hide();
        }
        if self.sheet == Some(Sheet::Welcome) {
            self.ask_allow(AllowAsk::Seen);
        }
        self.show(Sheet::Settings);
    }

    /// Everything that was opened from another is put away with it.
    pub(crate) fn over_nothing(&mut self) {
        (self.over_settings, self.over_page) = (false, None);
        self.hide();
    }

    pub(crate) fn hide(&mut self) {
        if self.leaving == Leaving::Waiting {
            return;
        }
        self.leave_find();
        self.stop_reading();
        if self.sheet.take() == Some(Sheet::Welcome) {
            self.ask_allow(AllowAsk::Seen);
        }
        self.tell_secret();
        self.find = None;
        self.form = Form::default();
        self.pictures.shrink();
        // A video goes with its window, and a voice message is heard on.
        self.stop_unseen();
        self.look_at_lines();
    }

    pub(crate) fn sign_out(&mut self, anyway: bool) {
        if self.leaving == Leaving::No {
            self.told = self.view.safety.backup;
        }
        self.leaving = Leaving::Waiting;
        self.ask(Ask::SignOut { anyway, told: self.told });
    }

    /// Ends the comparing that is on the screen, or puts away how it went.
    pub(crate) fn stop_checking(&mut self) {
        if let Some(checking) = &self.view.safety.checking {
            self.ask(Ask::CheckCancel(checking.id.clone()));
        }
    }

    pub(crate) fn show_details(&mut self, on: bool) {
        self.details = on;
        self.look_at_lines();
        if on {
            self.want_members();
        }
    }

    pub(crate) fn find_typed(&mut self, tx: &mut Tx) {
        self.find = Some(tx.clock() + FIND_AFTER);
        tx.wake_after_key(FIND, std::time::Duration::from_secs_f64(FIND_AFTER));
    }

    pub(crate) fn search_typed(&mut self, tx: &mut Tx) {
        self.found_at = 0;
        if self.sheet == Some(Sheet::Find) {
            self.want_faces();
        }
        self.search = Some(tx.clock() + FIND_AFTER);
        tx.wake_after_key(SEARCH, std::time::Duration::from_secs_f64(FIND_AFTER));
    }

    /// What was found for the words in the field. While others are looked for, still the last
    /// ones, or the list would come and go with every letter.
    pub(crate) fn hits(&self) -> &[Hit] {
        if is_search(&self.filter.text) { &self.view.said.messages } else { &[] }
    }

    /// The first message with the words in the field, once it was looked for with just those.
    pub(crate) fn first_hit(&self) -> Option<&Hit> {
        let new = *self.view.said.words == *self.filter.text.trim();
        self.hits().first().filter(|_| new)
    }

    /// The words in the box are not for the list.
    fn leave_find(&mut self) {
        if self.sheet == Some(Sheet::Find) {
            (self.filter, self.search, self.found_at) = (TextEdit::default(), None, 0);
        }
    }

    /// The chat that I am asked into, until I have answered.
    pub(crate) fn invites(&self, id: &ChatId) -> Option<&Chat> {
        let asks = |chat: &&Chat| matches!(chat.standing, Standing::Invited { .. });
        self.view.chats.iter().find(|chat| chat.id == *id).filter(asks)
    }

    /// The words that the people on show were found with are not the ones in the field.
    pub(crate) fn searching(&self) -> bool {
        let words = self.form.find.text.trim();
        !words.is_empty() && *self.view.found.words != *words
    }

    /// Whether they are among those for the new group now.
    pub(crate) fn toggle_person(&mut self, person: &Person) -> bool {
        let at = self.form.who.iter().position(|p| p.id == person.id);
        match at {
            Some(at) => drop(self.form.who.remove(at)),
            None => self.form.who.push(person.clone()),
        }
        at.is_none()
    }

    pub(crate) fn show_archived(&mut self, on: bool) {
        self.archived = on;
        self.filter = TextEdit::default();
        self.search = None;
    }

    pub(crate) fn toggle_chat(&mut self, chat: &ChatId) {
        match self.form.chats.iter().position(|one| one == chat) {
            Some(at) => drop(self.form.chats.remove(at)),
            None => self.form.chats.push(chat.clone()),
        }
    }

    pub(crate) fn put_emoji(&mut self, emoji: &str, tx: &mut Tx) {
        match self.emoji.take() {
            Some(EmojiFor::Line(line, _)) => self.ask_here(Ask::React { line, key: emoji.into() }),
            Some(EmojiFor::Draft) => {
                let draft = self.draft_mut();
                draft.text.insert(emoji);
                draft.text.focused = true;
                self.typed(tx);
            }
            None => (),
        }
    }

    pub(crate) fn sign_in(&mut self) {
        let Sign { create, server, name, password, invite, .. } = &self.sign;
        let word = |edit: &TextEdit| edit.text.trim().to_string();
        let (server, name, invite) = (word(server), word(name), word(invite));
        let password = password.text.clone();
        let missing = server.is_empty() || name.is_empty() || password.is_empty();
        if missing || matches!(self.view.stage, Stage::SignedOut { busy: true, .. }) {
            return;
        }
        self.ask(if *create {
            Ask::SignUp(NewAccount { server, name, password, invite })
        } else {
            Ask::SignIn { server, name, password }
        });
    }

    // ---- The window itself

    /// For `AppSpec::on_key`: what no field or button wanted.
    pub fn key(&mut self, key: &KeyEvent, tx: &mut Tx) -> bool {
        let hidden = self.sheet.is_some() || self.is_locked();
        if !matches!(self.view.stage, Stage::Ready { .. }) || hidden {
            return false;
        }
        if key.is_command('k') {
            if self.narrow.get() && self.picked.is_some() {
                self.close();
            }
            if self.list_is_small() {
                self.show(Sheet::Find);
            } else {
                select_all(&mut self.filter);
                tx.focus_when_shown("find-chat", false);
            }
            true
        } else if key.is_command('n') {
            self.new_chat();
            true
        } else if !cfg!(target_vendor = "apple") && key.is_command('b') {
            self.toggle_sidebar();
            true
        } else if key.is_command(',') {
            self.open_settings();
            true
        } else if key.key == Key::Escape && self.full.is_some() {
            self.set_full(None);
            true
        } else if key.key == Key::Escape && self.details {
            self.show_details(false);
            true
        } else {
            false
        }
    }

    /// For `AppSpec::poll`: what waits for time to pass.
    pub fn poll(&mut self, now: f64, tx: &mut Tx) -> bool {
        let mut changed = false;
        self.tell_around(tx);
        let ready = matches!(self.view.stage, Stage::Ready { .. });
        changed |= self.lock.poll(ready, tx);
        self.quiet_if_locked();
        changed |= self.look_at_player(now, tx) | self.take_photos();
        changed |= self.hand_over_when_there(tx) | self.pictures.came();
        changed |= self.read_when_there() | self.document_grew(tx.scale());
        // A window that was made wider or narrower shows other things.
        if self.looks_at() != self.looking_at.as_ref() {
            self.look_at_lines();
        }
        if let Some((typed, _)) = self.typed {
            let left = typed + TYPING_STOPS - now;
            if left <= 0.0 {
                self.stop_typing();
            } else {
                tx.wake_after_key(TYPED, std::time::Duration::from_secs_f64(left));
            }
        }
        if self.keep.is_some_and(|at| now >= at - 0.001) {
            self.keep_drafts();
        }
        if self.find.is_some_and(|at| now >= at - 0.001) {
            self.find = None;
            let words = self.form.find.text.trim();
            if !words.is_empty() {
                self.ask(Ask::FindPeople(words.into()));
            }
        }
        if self.search.is_some_and(|at| now >= at - 0.001) {
            self.search = None;
            if is_search(&self.filter.text) {
                self.ask(Ask::FindMessages(self.filter.text.trim().into()));
            }
        }
        if let Some(wanted) = &self.wanted
            && let Some((message, line)) = self.open().and_then(|open| open.reached.clone())
            && message == *wanted
        {
            self.wanted = None;
            self.show_new = false;
            self.jump(&line, tx);
            changed = true;
        }
        if self.flash.as_ref().is_some_and(|(_, until)| now >= until - 0.001) {
            self.flash = None;
            changed = true;
        }
        if self.show_new && self.open().is_some() {
            // Begin at what is new, with a little of what came before it. Too few new lines to
            // fill the window end up at the bottom as usual.
            if let Some(line) = &self.new_at {
                tx.scroll_key_to(line.to_string(), 72.0);
            }
            self.show_new = false;
            changed = true;
        }
        self.zoom.poll(now, tx) || changed
    }
}

fn to_end(edit: &mut TextEdit) {
    (edit.anchor, edit.focus) = (edit.text.len(), edit.text.len());
}

/// The words of a message as they were typed, if it is made of words.
pub fn written(body: &Body) -> Option<String> {
    match body {
        Body::Text(text) => Some(text.to_string()),
        Body::Emote(text) => Some(format!("/me {text}")),
        _ => None,
    }
}

/// The first pictures of a message, in the order they are shown in.
fn pictures(body: &Body, most: usize) -> impl Iterator<Item = &MediaId> {
    let shown = body.files().filter(|one| matches!(one, Body::Picture(_) | Body::Video(_)));
    shown.take(most).filter_map(|one| match one {
        Body::Picture(file) => Some(&file.media),
        _ => None,
    })
}

/// A line of a message, for the message that answers it.
pub fn excerpt(body: &Body) -> Option<Arc<str>> {
    match body {
        Body::Text(text) | Body::Emote(text) | Body::Unknown(text) => {
            let line = text.lines().find(|line| !line.trim().is_empty()).unwrap_or_default();
            Some(line.into())
        }
        Body::Picture(file) | Body::Video(file) | Body::Sound(file) | Body::File(file) => {
            Some(file.caption.clone().unwrap_or_else(|| file.name.clone()))
        }
        Body::Album(album) => {
            Some(album.caption.clone().unwrap_or_else(|| WORDS.album(album).into()))
        }
        Body::Deleted | Body::Locked(_) => None,
    }
}

/// One letter is in nearly every message.
fn is_search(words: &str) -> bool {
    words.trim().chars().count() > 1
}
