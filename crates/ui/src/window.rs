//! What a window remembers by itself: drafts, what is open, where the chat is scrolled to. What
//! it shows comes from the outside as a [`View`], and what the person wants goes out as [`Ask`]s.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use rune::{ClipboardContent, FileDialogOptions, Key, KeyEvent, TextEdit, Tx, WakeKey, Waker};
use rune_kit::{ImageZoom, KitTheme};
use spjalla_model::*;

use crate::call::{CallAsk, Calls};
use crate::pictures::Pictures;
use crate::style;
use crate::words::Lang;

const TYPED: WakeKey = WakeKey::new(1);
const FIND: WakeKey = WakeKey::new(2);
const FLASH: WakeKey = WakeKey::new(3);

/// Seconds without a key until the others no longer see "is typing".
const TYPING_STOPS: f64 = 5.0;
const FIND_AFTER: f64 = 0.25;
const FLASH_FOR: f64 = 1.6;

pub struct Window {
    pub(crate) view: View,
    send: Box<dyn Fn(Ask)>,
    send_call: Box<dyn Fn(CallAsk)>,
    pub(crate) theme: KitTheme,
    lang: Option<Lang>,
    pub(crate) calls: Calls,
    /// The call fills the pane, and the chat under it is hidden.
    pub(crate) call_big: bool,
    pub(crate) pictures: Pictures,

    /// The chat the person chose. `view.open` follows a moment later.
    pub(crate) picked: Option<ChatId>,
    /// Set until `view.open` has caught up, so that an older answer does not switch back.
    waiting: bool,
    pub(crate) drafts: HashMap<ChatId, Draft>,
    pub(crate) nothing: Draft,
    pub(crate) filter: TextEdit,
    pub(crate) details: bool,
    pub(crate) sheet: Option<Sheet>,
    pub(crate) form: Form,
    pub(crate) sign: Sign,
    pub(crate) menu: Option<LineMenu>,
    pub(crate) emoji: Option<EmojiFor>,
    pub(crate) zoom: ImageZoom,
    /// The list and the chat take turns. Set while drawing, read by the keyboard.
    pub(crate) narrow: Cell<bool>,

    /// The line that a jump just landed on.
    pub(crate) flash: Option<(LineId, f64)>,
    pub(crate) far_up: bool,
    pub(crate) dropping: bool,
    at_end: bool,
    active: bool,
    seen: Option<LineId>,
    /// Which lines are on the screen.
    lines: Range<usize>,
    /// The first line there was when older ones were asked for.
    asked_older: Option<LineId>,
    show_new: bool,
    typed: Option<f64>,
    find: Option<f64>,
}

#[derive(Default)]
pub struct Draft {
    pub text: TextEdit,
    pub reply: Option<Quote>,
    pub edit: Option<LineId>,
    /// What was being written when an older message was opened for editing.
    aside: Option<String>,
    pub files: Vec<PathBuf>,
    /// A pasted one, as a PNG.
    pub picture: Option<Vec<u8>>,
}

/// What stands over the window.
#[derive(Clone, PartialEq)]
pub enum Sheet {
    NewChat { group: bool },
    AddPeople,
    Rename,
    Settings,
    EnterKey,
    SignOut,
    Leave,
    Remove(Person),
    Delete(LineId),
    Picture { media: MediaId, name: Arc<str> },
}

/// The fields of the sheets. Only one is open at a time, so they are shared.
#[derive(Default)]
pub struct Form {
    pub find: TextEdit,
    pub name: TextEdit,
    pub who: Vec<Person>,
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
    pub at: (f32, f32),
}

/// Where a chosen emoji goes, and where its picker stands.
#[derive(Clone)]
pub enum EmojiFor {
    Draft,
    Line(LineId, (f32, f32)),
}

fn first_line(open: &OpenChat) -> Option<&LineId> {
    open.lines.first().map(|row| &row.id)
}

fn field(words: &str) -> TextEdit {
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
            theme: style::theme(),
            lang: None,
            calls: Calls::default(),
            call_big: false,
            pictures: Pictures::default(),
            picked: None,
            waiting: false,
            drafts: HashMap::new(),
            nothing: Draft::default(),
            filter: TextEdit::default(),
            details: false,
            sheet: None,
            form: Form::default(),
            sign: Sign::default(),
            menu: None,
            emoji: None,
            zoom: ImageZoom::new(),
            narrow: Cell::new(false),
            flash: None,
            far_up: false,
            dropping: false,
            at_end: false,
            active: true,
            seen: None,
            lines: 0..0,
            asked_older: None,
            show_new: false,
            typed: None,
            find: None,
        }
    }

    /// Where what is asked of a call goes. Without this, it goes nowhere.
    pub fn on_call(mut self, send: impl Fn(CallAsk) + 'static) -> Self {
        self.send_call = Box::new(send);
        self
    }

    /// Fills in the server on the sign-in screen.
    pub fn at_server(mut self, server: &str) -> Self {
        self.sign.server = TextEdit::new(server);
        self
    }

    /// Speak this language instead of the system's.
    pub fn speak(mut self, lang: Lang) -> Self {
        self.lang = Some(lang);
        self
    }

    pub(crate) fn lang(&self, system: &[String]) -> Lang {
        self.lang.unwrap_or_else(|| Lang::from_system(system))
    }

    /// For `AppSpec::setup`: pictures are decoded on other threads, which wake the window.
    pub fn start(&mut self, waker: Waker) {
        self.pictures.start(waker, &self.view.media);
        self.want_faces();
    }

    pub(crate) fn ask(&self, ask: Ask) {
        (self.send)(ask);
    }

    pub fn ask_call(&mut self, ask: CallAsk) {
        (self.send_call)(ask);
    }

    /// The calls there are now.
    pub fn set_calls(&mut self, calls: Calls) {
        self.call_big &= calls.current.is_some();
        self.calls = calls;
    }

    /// The newest of everything. Drafts, scrolling and what is open stay as they are.
    pub fn set_view(&mut self, view: View) {
        let before = std::mem::replace(&mut self.view, view);
        let open = self.view.open.clone();
        let (was, is) = (
            before.open.as_ref().map(|o| &o.id),
            open.as_ref().map(|o| &o.id),
        );

        if self.waiting && is == self.picked.as_ref() {
            self.waiting = false;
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
            self.sign = Sign {
                server: std::mem::take(&mut self.sign.server),
                ..Sign::default()
            };
        }
        if !matches!(self.view.stage, Stage::Ready { .. }) {
            self.sheet = None;
            self.drafts.clear();
        }
        self.pictures.refresh(&self.view.media);
        self.want_faces();
        self.look_at_lines();
    }

    /// Another chat is on the screen than before.
    fn opened(&mut self) {
        (self.menu, self.emoji, self.flash) = (None, None, None);
        (self.seen, self.asked_older) = (None, None);
        (self.far_up, self.at_end, self.dropping) = (false, false, false);
        self.lines = 0..0;
        self.show_new = true;
        if let Some(sheet) = &self.sheet
            && !matches!(sheet, Sheet::Settings | Sheet::EnterKey | Sheet::SignOut)
        {
            self.sheet = None;
        }
        if let Some(open) = &self.view.open {
            self.drafts.entry(open.id.clone()).or_default();
        }
        let faces = self.faces();
        self.pictures.keep(&faces);
    }

    fn faces(&self) -> HashSet<MediaId> {
        let mut faces: HashSet<_> = self
            .view
            .chats
            .iter()
            .filter_map(|chat| chat.picture.clone())
            .collect();
        if let Stage::Ready { me, .. } = &self.view.stage {
            faces.extend(me.picture.clone());
        }
        if let Some(open) = &self.view.open {
            faces.extend(open.picture.clone());
        }
        faces.extend(
            self.view
                .found
                .people
                .iter()
                .filter_map(|p| p.picture.clone()),
        );
        faces
    }

    fn want_faces(&mut self) {
        for face in self.faces() {
            self.want(&face);
        }
        if self.details {
            self.want_members();
        }
    }

    fn want_members(&mut self) {
        let Some(open) = self.view.open.clone() else {
            return;
        };
        for picture in open
            .members
            .iter()
            .filter_map(|m| m.person.picture.as_ref())
        {
            self.want(picture);
        }
    }

    fn want(&mut self, media: &MediaId) {
        if self.pictures.want(media, &self.view.media) {
            self.ask(Ask::Fetch(media.clone()));
        }
    }

    pub(crate) fn fetch_again(&mut self, media: &MediaId) {
        self.pictures.ask_again(media);
        self.ask(Ask::Fetch(media.clone()));
    }

    // ---- The open chat

    /// The open chat, once it is the one that was chosen.
    pub(crate) fn open(&self) -> Option<&Arc<OpenChat>> {
        self.view
            .open
            .as_ref()
            .filter(|open| Some(&open.id) == self.picked.as_ref())
    }

    pub(crate) fn pick(&mut self, id: &ChatId, tx: &mut Tx) {
        self.stop_typing();
        self.details = false;
        self.call_big = false;
        if self.picked.as_ref() != Some(id) {
            self.picked = Some(id.clone());
            self.waiting = self.view.open.as_ref().is_none_or(|open| open.id != *id);
            self.ask(Ask::Open(id.clone()));
        }
        tx.focus_when_shown("write", false);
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
        self.picked = None;
        self.waiting = false;
        self.details = false;
        self.call_big = false;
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

    pub(crate) fn became_active(&mut self, active: bool) {
        self.active = active;
        self.look_at_lines();
    }

    fn look_at_lines(&mut self) {
        let Some(open) = self.open().cloned() else {
            return;
        };
        if self.lines.is_empty() {
            return;
        }
        // A screenful early, so that the older lines are there before they are needed.
        if self.lines.start < 12
            && open.older == Older::More
            && let Some(first) = first_line(&open)
            && self.asked_older.as_ref() != Some(first)
        {
            self.asked_older = Some(first.clone());
            self.ask(Ask::Older);
        }
        // One more at each end: the picture's size is known before it comes on the screen.
        let from = self.lines.start.saturating_sub(1).min(open.lines.len());
        let to = (self.lines.end + 1).min(open.lines.len());
        for row in &open.lines[from..to] {
            let What::Message(message) = &row.what else {
                continue;
            };
            if let Body::Picture(file) = &message.body {
                self.want(&file.media);
            }
            let faces = message.seen.iter().chain(Some(&message.from));
            for picture in faces.filter_map(|p| p.picture.as_ref()) {
                self.want(picture);
            }
        }
        let last = open.lines.last().map(|row| row.id.clone());
        if self.at_end && self.active && last.is_some() && self.seen != last {
            self.seen = last;
            self.ask(Ask::Seen);
        }
    }

    pub(crate) fn ask_older(&mut self) {
        self.asked_older = self.open().and_then(|open| first_line(open).cloned());
        self.ask(Ask::Older);
    }

    pub(crate) fn message(&self, line: &LineId) -> Option<&Arc<Message>> {
        let row = self
            .open()?
            .lines
            .iter()
            .rev()
            .find(|row| row.id == *line)?;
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
        self.open()
            .and_then(|open| self.drafts.get(&open.id))
            .unwrap_or(&self.nothing)
    }

    pub(crate) fn draft_mut(&mut self) -> &mut Draft {
        match self.open().map(|open| open.id.clone()) {
            Some(id) => self.drafts.entry(id).or_default(),
            None => &mut self.nothing,
        }
    }

    pub(crate) fn typed(&mut self, tx: &mut Tx) {
        if self.draft().text.text.trim().is_empty() {
            return self.stop_typing();
        }
        // Changing something old is nothing to wait for.
        if self.draft().edit.is_some() {
            return;
        }
        if self.typed.replace(tx.clock()).is_none() {
            self.ask(Ask::Typing(true));
            tx.wake_after_key(TYPED, std::time::Duration::from_secs_f64(TYPING_STOPS));
        }
    }

    fn stop_typing(&mut self) {
        if self.typed.take().is_some() {
            self.ask(Ask::Typing(false));
        }
    }

    pub(crate) fn can_send(&self) -> bool {
        let draft = self.draft();
        let words = !draft.text.text.trim().is_empty();
        words || (draft.edit.is_none() && (!draft.files.is_empty() || draft.picture.is_some()))
    }

    pub(crate) fn submit(&mut self, tx: &mut Tx) {
        if !self.can_send() || self.draft().text.is_composing() || self.open().is_none() {
            return;
        }
        let draft = self.draft_mut();
        let text = draft.text.text.trim().to_string();
        if let Some(line) = draft.edit.clone() {
            let same = self
                .message(&line)
                .is_some_and(|m| written(&m.body).as_deref() == Some(&*text));
            self.stop_edit();
            if !same {
                self.ask(Ask::Edit { line, text });
            }
            return;
        }
        let focused = draft.text.focused;
        draft.text = TextEdit::default();
        draft.text.focused = focused;
        let mut reply = draft.reply.take().and_then(|quote| quote.line);
        let files = std::mem::take(&mut draft.files);
        let picture = draft.picture.take();
        let mut caption = Some(text).filter(|text| !text.is_empty());
        self.stop_typing();
        if let Some(png) = picture {
            let (caption, reply) = (caption.take(), reply.take());
            self.ask(Ask::SendPicture {
                png,
                name: "picture.png".into(),
                caption,
                reply,
            });
        }
        if !files.is_empty() {
            let (caption, reply) = (caption.take(), reply.take());
            self.ask(Ask::SendFiles {
                paths: files,
                caption,
                reply,
            });
        }
        if let Some(text) = caption {
            self.ask(Ask::Say { text, reply });
        }
        self.show_newest(tx);
    }

    /// Keys in the field where messages are written.
    pub(crate) fn write_key(&mut self, key: &KeyEvent, _: &mut Tx) -> bool {
        let draft = self.draft();
        let plain = key.mods == rune::Mods::default();
        match key.key {
            Key::Up if plain && draft.text.text.is_empty() && !draft.text.is_composing() => {
                let mine = self.open().and_then(|open| {
                    open.lines.iter().rev().find_map(|row| match &row.what {
                        What::Message(m) if m.mine && m.can_edit && written(&m.body).is_some() => {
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
        let draft = self.draft_mut();
        if draft.edit.replace(line.clone()).is_none() {
            draft.aside = Some(std::mem::take(&mut draft.text.text));
        }
        let end = text.len();
        draft.text = TextEdit::new(text);
        (draft.text.anchor, draft.text.focus, draft.text.focused) = (end, end, true);
    }

    pub(crate) fn stop_edit(&mut self) {
        let draft = self.draft_mut();
        draft.edit = None;
        let aside = draft.aside.take().unwrap_or_default();
        let (end, focused) = (aside.len(), draft.text.focused);
        draft.text = TextEdit::new(aside);
        (draft.text.anchor, draft.text.focus, draft.text.focused) = (end, end, focused);
    }

    pub(crate) fn start_reply(&mut self, line: &LineId) {
        let Some(message) = self.message(line) else {
            return;
        };
        let quote = Quote {
            line: Some(line.clone()),
            from: message.from.name.clone(),
            text: excerpt(&message.body).unwrap_or_default(),
        };
        if self.draft().edit.is_some() {
            self.stop_edit();
        }
        let draft = self.draft_mut();
        draft.reply = Some(quote);
        draft.text.focused = true;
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

    pub(crate) fn choose_files(&mut self, tx: &mut Tx) {
        // The chat may be another one by the time the dialog closes.
        let chat = self.picked.clone();
        tx.open_files(
            FileDialogOptions::default(),
            move |s: &mut Window, answer, _| {
                if let Ok(Some(paths)) = answer
                    && s.picked == chat
                {
                    s.attach(&paths);
                }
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
        self.draft_mut().picture = Some(image.png().to_vec());
        true
    }

    pub(crate) fn save_file(&mut self, media: &MediaId, name: &str, tx: &mut Tx) {
        // The name is the sender's: only its last part, so that it cannot choose the folder.
        let name = name
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or_default()
            .trim_start_matches('.');
        let options = FileDialogOptions {
            file_name: Some(if name.is_empty() {
                "file".into()
            } else {
                name.into()
            }),
            ..FileDialogOptions::default()
        };
        let media = media.clone();
        tx.save_file(options, move |s: &mut Window, answer, _| {
            if let Ok(Some(to)) = answer {
                s.ask(Ask::Save { media, to });
            }
        });
    }

    pub(crate) fn choose_my_picture(&mut self, title: &str, tx: &mut Tx) {
        let kinds = ["png", "jpg", "jpeg"].map(String::from).to_vec();
        let options = FileDialogOptions {
            filters: vec![(title.into(), kinds)],
            ..FileDialogOptions::default()
        };
        tx.open_file(options, |s: &mut Window, answer, _| {
            if let Ok(Some(path)) = answer {
                s.ask(Ask::MyPicture(path));
            }
        });
    }

    // ---- What stands over the window

    pub(crate) fn show(&mut self, sheet: Sheet) {
        self.menu = None;
        self.emoji = None;
        self.form = Form::default();
        match &sheet {
            Sheet::NewChat { .. } | Sheet::AddPeople => self.form.find = field(""),
            Sheet::Rename => {
                self.form.name = field(self.open().map_or("", |open| &open.name));
            }
            Sheet::Settings => {
                if let Stage::Ready { me, .. } = &self.view.stage {
                    self.form.name = TextEdit::new(&*me.name);
                }
            }
            Sheet::EnterKey => self.form.name = field(""),
            Sheet::Picture { media, .. } => {
                self.zoom = ImageZoom::new();
                self.want(media);
                self.pictures.enlarge(media, &self.view.media);
            }
            _ => (),
        }
        self.sheet = Some(sheet);
    }

    pub(crate) fn hide(&mut self) {
        self.sheet = None;
        self.find = None;
        self.form = Form::default();
        self.pictures.shrink();
    }

    pub(crate) fn show_details(&mut self, on: bool) {
        self.details = on;
        if on {
            self.want_members();
        }
    }

    pub(crate) fn find_typed(&mut self, tx: &mut Tx) {
        self.find = Some(tx.clock() + FIND_AFTER);
        tx.wake_after_key(FIND, std::time::Duration::from_secs_f64(FIND_AFTER));
    }

    /// The words that the people on show were found with are not the ones in the field.
    pub(crate) fn searching(&self) -> bool {
        let words = self.form.find.text.trim();
        !words.is_empty() && *self.view.found.words != *words
    }

    pub(crate) fn toggle_person(&mut self, person: &Person) {
        match self.form.who.iter().position(|p| p.id == person.id) {
            Some(at) => drop(self.form.who.remove(at)),
            None => self.form.who.push(person.clone()),
        }
    }

    pub(crate) fn put_emoji(&mut self, emoji: &str, tx: &mut Tx) {
        match self.emoji.take() {
            Some(EmojiFor::Line(line, _)) => self.ask(Ask::React {
                line,
                key: emoji.into(),
            }),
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
        let Sign {
            create,
            server,
            name,
            password,
            invite,
            ..
        } = &self.sign;
        let word = |edit: &TextEdit| edit.text.trim().to_string();
        let (server, name, invite) = (word(server), word(name), word(invite));
        let password = password.text.clone();
        let missing = server.is_empty() || name.is_empty() || password.is_empty();
        if missing || matches!(self.view.stage, Stage::SignedOut { busy: true, .. }) {
            return;
        }
        self.ask(if *create {
            Ask::SignUp(NewAccount {
                server,
                name,
                password,
                invite,
            })
        } else {
            Ask::SignIn {
                server,
                name,
                password,
            }
        });
    }

    // ---- The window itself

    /// For `AppSpec::on_key`: what no field or button wanted.
    pub fn key(&mut self, key: &KeyEvent, tx: &mut Tx) -> bool {
        if !matches!(self.view.stage, Stage::Ready { .. }) || self.sheet.is_some() {
            return false;
        }
        if key.is_command('k') {
            if self.narrow.get() && self.picked.is_some() {
                self.close();
            }
            select_all(&mut self.filter);
            tx.focus_when_shown("find-chat", false);
            true
        } else if key.is_command('n') {
            self.show(Sheet::NewChat { group: false });
            true
        } else if key.key == Key::Escape && self.details {
            self.details = false;
            true
        } else {
            false
        }
    }

    /// For `AppSpec::poll`: what waits for time to pass.
    pub fn poll(&mut self, now: f64, tx: &mut Tx) -> bool {
        let mut changed = false;
        if let Some(typed) = self.typed {
            let left = typed + TYPING_STOPS - now;
            if left <= 0.0 {
                self.stop_typing();
            } else {
                tx.wake_after_key(TYPED, std::time::Duration::from_secs_f64(left));
            }
        }
        if self.find.is_some_and(|at| now >= at - 0.001) {
            self.find = None;
            let words = self.form.find.text.trim();
            if !words.is_empty() {
                self.ask(Ask::FindPeople(words.into()));
            }
        }
        if self
            .flash
            .as_ref()
            .is_some_and(|(_, until)| now >= until - 0.001)
        {
            self.flash = None;
            changed = true;
        }
        if self.show_new
            && let Some(open) = self.open()
        {
            // Begin at what is new, with a little of what came before it. Too few new lines to
            // fill the window end up at the bottom as usual.
            let new = open
                .lines
                .iter()
                .find(|row| row.what == What::New)
                .map(|row| row.id.clone());
            if let Some(line) = new {
                tx.scroll_key_to(line.to_string(), 72.0);
            }
            self.show_new = false;
            changed = true;
        }
        self.zoom.poll(now, tx) || changed
    }
}

/// The words of a message as they were typed, if it is made of words.
pub fn written(body: &Body) -> Option<String> {
    match body {
        Body::Text(text) => Some(text.to_string()),
        Body::Emote(text) => Some(format!("/me {text}")),
        _ => None,
    }
}

/// A line of a message, for the message that answers it.
pub fn excerpt(body: &Body) -> Option<Arc<str>> {
    match body {
        Body::Text(text) | Body::Emote(text) | Body::Unknown(text) => {
            let line = text
                .lines()
                .find(|line| !line.trim().is_empty())
                .unwrap_or_default();
            Some(line.into())
        }
        Body::Picture(file) | Body::Video(file) | Body::Sound(file) | Body::File(file) => {
            Some(file.caption.clone().unwrap_or_else(|| file.name.clone()))
        }
        Body::Deleted | Body::Locked(_) => None,
    }
}
