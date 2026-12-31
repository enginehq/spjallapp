//! A new version of the app, where the app itself fetches it and puts it in place. On a Mac Sparkle
//! has windows of its own for that.

use rune::{El, col};
use spjallapp_model::Stage;

use crate::sheets::dialog;
use crate::style::Look;
use crate::window::{Sheet, Window};

#[derive(Clone, Debug, PartialEq)]
pub enum Newer {
    /// Somebody asked, and the answer is on its way.
    Looking,
    /// This is the newest.
    Nothing,
    There {
        name: String,
        /// What has changed.
        notes: String,
    },
    /// How much of it is here, in percent.
    Coming(u8),
    Failed,
}

#[derive(Default)]
pub struct State {
    pub(crate) now: Option<Newer>,
    /// Found while the app was locked, and to come up afterwards.
    waits: bool,
    put: Option<Box<dyn Fn()>>,
}

impl State {
    /// The app itself puts it in place, and says so here.
    pub(crate) fn is_ours(&self) -> bool {
        self.put.is_some()
    }
}

impl Window {
    /// `put` fetches what was found and puts it in place.
    pub fn on_newer(mut self, put: impl Fn() + 'static) -> Self {
        self.newer.put = Some(Box::new(put));
        self
    }

    /// One that was found comes up by itself, but never over something else.
    pub fn newer_is(&mut self, newer: Newer) {
        let found = matches!(newer, Newer::There { .. });
        let shown = self.sheet == Some(Sheet::Newer);
        self.newer.now = Some(newer);
        self.newer.waits = found && !shown && self.is_locked();
        if found && !shown && !self.newer.waits {
            self.newer_comes_up();
        }
    }

    fn newer_comes_up(&mut self) {
        let ready = matches!(self.view.stage, Stage::Ready { .. });
        if ready && self.sheet.is_none() && self.calls.current.is_none() {
            self.show(Sheet::Newer);
        }
    }

    /// Somebody has opened the lock.
    pub(crate) fn newer_waited(&mut self) {
        if !self.is_locked() && std::mem::take(&mut self.newer.waits) {
            self.newer_comes_up();
        }
    }

    /// It is in place. Whether the app may begin anew for it now: not under a call, and not when they
    /// went on with something else meanwhile. Then it is there the next time.
    pub fn newer_is_there(&mut self) -> bool {
        self.newer.now = None;
        let waited = self.sheet == Some(Sheet::Newer);
        if waited {
            self.back();
        }
        waited && self.calls.current.is_none()
    }

    fn put_newer(&mut self) {
        if let Some(put) = self.newer.put.as_ref().filter(|_| self.calls.current.is_none()) {
            put();
        }
    }
}

pub fn view(s: &Window, look: &Look, wide: f32, over: &mut Vec<El>) {
    let (k, w) = (&look.k, look.w);
    let close = |words| look.button(words).on_press(Window::back).build(k).key("cancel");
    let mut all = col().w_full().gap(12.0);
    let mut buttons = vec![];
    match s.newer.now.as_ref().unwrap_or(&Newer::Looking) {
        Newer::Looking => all = all.child(look.quiet(w.looking_for_newer)),
        Newer::Nothing => {
            all = all.child(look.quiet(format!("{} {}", w.is_newest, s.version)).wrap());
            buttons.push(close(w.done));
        }
        Newer::Failed => {
            all = all.child(look.quiet(w.newer_failed).wrap());
            buttons.push(close(w.done));
        }
        Newer::Coming(part) => {
            let words = format!("{} {part} %", w.newer_comes);
            all = all.child(look.quiet(words).key("newer-comes").role("status"));
        }
        Newer::There { name, notes } => {
            all = all.child(look.strong(format!("Spjallapp {name}")));
            if !notes.is_empty() {
                all = all.child(look.body(notes.clone()).wrap());
            }
            // It would end the call.
            let calls = s.calls.current.is_some();
            if calls {
                all = all.child(look.quiet(w.newer_after_call).wrap());
            }
            let put = look.primary(w.update_now).disabled(calls);
            buttons.push(close(w.later));
            buttons.push(put.on_press(|s: &mut Window| s.put_newer()).build(k).key("yes"));
        }
    }
    dialog("newer-sheet", w.newer, wide, look).child(all).buttons(buttons).build(k, over);
}
