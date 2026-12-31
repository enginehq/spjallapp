//! The app locks itself when somebody has left it, and opens for whoever the device belongs to. This
//! says when. Who it is, the system finds out, with a face, a finger or the device's code.

use std::time::{Duration, SystemTime};

use rune::{El, LiveRegion, TextEdit, Tx, WakeKey, col, el, row};
use spjallapp_model::Stage;

use crate::sheets::secret;
use crate::style::Look;
use crate::view::Edges;
use crate::window::{Sheet, Window, field};
use crate::{call, icons};

const LOCK: WakeKey = WakeKey::new(7);

#[derive(Default)]
pub struct Lock {
    pub(crate) system: Option<System>,
    /// How long somebody may be away. Nothing when it does not lock.
    pub(crate) after: Option<Duration>,
    locked: bool,
    /// The system is asking. Its own window takes the keyboard, which is not to leave the app.
    asking: Option<Asking>,
    /// It is to ask as soon as somebody looks.
    due: bool,
    away: bool,
    left: Option<SystemTime>,
    /// When the system answered while its window was still in front. The app comes back after that, and
    /// nobody has been away.
    answered: Option<SystemTime>,
    /// Where we ask for the password ourselves.
    pub(crate) typed: TextEdit,
    /// The last one was not it.
    pub(crate) wrong: bool,
}

const GOING: Duration = Duration::from_secs(2);

pub(crate) struct System {
    /// Whether that went well.
    keep: Box<dyn Fn(Option<Duration>) -> bool>,
    ask: Way,
}

/// How to find out who it is. The answer comes with [`Window::knows_me`].
enum Way {
    /// The system asks, in a window of its own.
    System(Box<dyn Fn()>),
    /// We ask for the password of the computer, and the system says whether it is that.
    Password(Box<dyn Fn(String)>),
}

#[derive(Clone, Copy, PartialEq)]
enum Asking {
    Unlock,
    /// To lock from now on: nobody is to lock a device for somebody else.
    TurnOn(Duration),
}

impl Lock {
    pub fn locked(&self) -> bool {
        // Nobody may have looked since its time came.
        self.locked || self.away && self.is_time()
    }

    /// Nothing of the app is to be on the picture that the switcher between apps shows.
    fn hides(&self) -> bool {
        self.after.is_some()
    }

    /// The next account begins without.
    pub fn signed_out(mut self) -> Self {
        if let Some(system) = self.system.as_ref().filter(|_| self.after.is_some()) {
            (system.keep)(None);
        }
        (self.after, self.locked, self.asking, self.due) = (None, false, None, false);
        self
    }

    fn is_time(&self) -> bool {
        let (Some(after), Some(left)) = (self.after, self.left) else { return false };
        if self.answered.is_some_and(|at| at.elapsed().is_ok_and(|since| since < GOING)) {
            return false;
        }
        // A clock that was set back does not open it.
        left.elapsed().map_or(true, |away| away >= after)
    }

    pub fn became_active(&mut self, active: bool) {
        self.away = !active;
        if self.asking.is_some() {
            return;
        }
        if !active {
            self.left.get_or_insert_with(SystemTime::now);
        } else {
            if self.is_time() {
                self.lock();
            }
            (self.left, self.answered) = (None, None);
        }
    }

    fn lock(&mut self) {
        (self.locked, self.due) = (true, true);
        (self.typed, self.wrong) = (field(""), false);
    }

    /// Whether the password is typed in here.
    pub(crate) fn by_password(&self) -> bool {
        matches!(&self.system, Some(System { ask: Way::Password(_), .. }))
    }

    /// The system is finding out.
    pub(crate) fn is_asking(&self) -> bool {
        self.asking.is_some()
    }

    /// Whether something changed.
    pub fn poll(&mut self, ready: bool, tx: &mut Tx) -> bool {
        if !self.locked && self.away && self.after.is_some() {
            if self.is_time() {
                self.lock();
                return true;
            }
            let gone = self.left.and_then(|left| left.elapsed().ok()).unwrap_or_default();
            let left = self.after.unwrap_or_default().saturating_sub(gone);
            tx.wake_after_key(LOCK, left.max(Duration::from_millis(500)));
        }
        if self.locked && self.due && !self.away && ready {
            self.ask(Asking::Unlock);
        }
        false
    }

    fn ask(&mut self, why: Asking) {
        self.due = false;
        let Some(system) = self.system.as_ref().filter(|_| self.asking.is_none()) else { return };
        match &system.ask {
            Way::System(ask) => ask(),
            // It is asked when there is one.
            Way::Password(_) if self.typed.text.is_empty() => return,
            Way::Password(ask) => {
                self.wrong = false;
                ask(std::mem::replace(&mut self.typed, field("")).text.to_string());
            }
        }
        self.asking = Some(why);
    }

    /// Whether what was wanted could be done.
    fn answered(&mut self, yes: bool) -> bool {
        // Also after a no: it is not to ask again until somebody wants it to.
        self.answered = self.away.then(SystemTime::now);
        self.left = self.away.then(SystemTime::now);
        self.wrong = !yes && self.by_password();
        match self.asking.take() {
            Some(Asking::Unlock) if yes => self.locked = false,
            Some(Asking::TurnOn(after)) if yes => return self.choose(Some(after)),
            _ => {}
        }
        true
    }

    /// Whether it is kept. If not, it stays as it was: nobody is to believe that it locks.
    fn choose(&mut self, after: Option<Duration>) -> bool {
        let kept = self.system.as_ref().is_none_or(|system| (system.keep)(after));
        if kept {
            self.after = after;
        }
        kept
    }
}

impl Window {
    /// For a device that can tell who it is. `after` is what `keep` was given the last time, and
    /// `ask` has the system find out, which answers with [`Window::knows_me`].
    pub fn on_lock(
        self,
        after: Option<Duration>,
        keep: impl Fn(Option<Duration>) -> bool + 'static,
        ask: impl Fn() + 'static,
    ) -> Self {
        self.locks(after, System { keep: Box::new(keep), ask: Way::System(Box::new(ask)) })
    }

    /// Like [`Window::on_lock`], for a system that asks nobody itself. `check` gets what was typed.
    pub fn on_lock_by_password(
        self,
        after: Option<Duration>,
        keep: impl Fn(Option<Duration>) -> bool + 'static,
        check: impl Fn(String) + 'static,
    ) -> Self {
        self.locks(after, System { keep: Box::new(keep), ask: Way::Password(Box::new(check)) })
    }

    fn locks(mut self, after: Option<Duration>, system: System) -> Self {
        (self.lock.system, self.lock.after) = (Some(system), after);
        if after.is_some() {
            self.lock.lock();
        }
        self
    }

    /// The system knows now whether it is whoever this device belongs to.
    pub fn knows_me(&mut self, yes: bool) {
        if !self.lock.answered(yes) {
            self.note(crate::words::WORDS.not_kept);
        }
        if yes && matches!(self.sheet, Some(Sheet::LockByPassword(_))) {
            self.back();
        }
        self.newer_waited();
        self.look_at_lines();
    }

    /// Nothing of the app is to be on a picture of it while somebody is elsewhere.
    pub fn hides(&self) -> bool {
        self.lock.hides()
    }

    /// The chats are behind the lock.
    pub(crate) fn is_locked(&self) -> bool {
        self.lock.locked() && matches!(self.view.stage, Stage::Ready { .. })
    }

    pub(crate) fn unlock(&mut self) {
        self.lock.ask(Asking::Unlock);
    }

    /// With the password that was typed.
    pub(crate) fn turn_lock_on(&mut self, after: Duration) {
        self.lock.ask(Asking::TurnOn(after));
    }

    pub(crate) fn lock_after(&mut self, after: Option<Duration>) {
        match after {
            Some(after) if self.lock.after.is_none() && self.lock.by_password() => {
                self.show(Sheet::LockByPassword(after));
            }
            Some(after) if self.lock.after.is_none() => self.lock.ask(Asking::TurnOn(after)),
            after => {
                if !self.lock.choose(after) {
                    self.note(crate::words::WORDS.not_kept);
                }
            }
        }
    }
}

/// Instead of the chats. A call goes on in front of it, as on a phone that is locked.
pub fn view(s: &Window, look: &Look, edges: Edges, (width, height): (f32, f32)) -> El {
    let (k, w) = (&look.k, look.w);
    let by_password = s.lock.by_password();
    let unlock = look
        .primary(if s.lock.is_asking() && by_password { w.checking_password } else { w.unlock })
        .disabled(by_password && (s.lock.is_asking() || s.lock.typed.text.is_empty()))
        .on_press(|s: &mut Window| s.unlock())
        .build(k)
        .key("unlock");
    let password =
        by_password.then(|| col().w(260.0).max_w_full().child(password(s, look, |s| s.unlock())));
    if let Some(call) = &s.calls.current {
        let top = row()
            .key("locked-top")
            .w_full()
            .h(look.top + edges.top)
            .pt(edges.top)
            .pl(18.0 + edges.left.max(edges.leading))
            .pr(10.0 + edges.right + edges.trailing)
            .gap(10.0)
            .items_center()
            .window_drag()
            .child(look.strong(&*call.title).truncate().grow(1.0).shrink())
            .children(password)
            .child(unlock);
        let room = height - look.top - edges.top;
        return col().key("locked").w_full().h_full().child(top).child(call::panel(
            s,
            look,
            call,
            (width, room),
            edges.bottom,
        ));
    }
    col()
        .key("locked")
        .w_full()
        .h_full()
        .child(el().w_full().h(look.top + edges.top).window_drag())
        .child(
            col()
                .w_full()
                .grow(1.0)
                .center()
                .gap(18.0)
                .pb(look.top + edges.bottom)
                .child(look.icon(&icons::LOCK, 44.0, k.c.text_accent).a11y_hidden())
                .child(look.title(w.app_locked).role("heading").level(1))
                .children(password)
                .child(unlock),
        )
}

/// Where the password of the computer is typed in, and that the last one was not it.
pub(crate) fn password(s: &Window, look: &Look, go: impl Fn(&mut Window) + 'static) -> El {
    let w = look.w;
    let field = secret(w.computer_password, &s.lock.typed, |s| &mut s.lock.typed)
        .autofill(rune::Autofill::Off)
        .on_submit(move |s: &mut Window, _| go(s))
        .build(&look.k)
        .key("lock-password");
    let wrong = s.lock.wrong.then(|| {
        look.note(&icons::WARNING, w.not_that_password, true)
            .key("lock-wrong")
            .role("alert")
            .live_region(LiveRegion::Assertive)
    });
    col().w_full().gap(8.0).child(field).children(wrong)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lock(after: u64) -> Lock {
        let system = System { keep: Box::new(|_| true), ask: Way::System(Box::new(|| ())) };
        Lock { system: Some(system), after: Some(Duration::from_secs(after)), ..Lock::default() }
    }

    #[test]
    fn it_locks_after_a_while_and_not_before() {
        let mut lock = lock(60);
        lock.became_active(false);
        lock.became_active(true);
        assert!(!lock.locked());
        lock.became_active(false);
        lock.left = Some(SystemTime::now() - Duration::from_secs(61));
        lock.became_active(true);
        assert!(lock.locked() && lock.due);
    }

    #[test]
    fn the_systems_own_question_does_not_lock_it_again() {
        let mut lock = lock(0);
        lock.became_active(false);
        lock.became_active(true);
        assert!(lock.locked());
        lock.ask(Asking::Unlock);
        // Its window comes and goes, and the answer may come before the app is back in front.
        lock.became_active(false);
        lock.answered(true);
        assert!(!lock.locked());
        lock.became_active(true);
        assert!(!lock.locked());
        // And then it locks as before, also right away.
        lock.became_active(false);
        lock.became_active(true);
        assert!(lock.locked());
    }

    #[test]
    fn a_clock_that_was_set_back_does_not_open_it() {
        let mut lock = lock(3600);
        lock.became_active(false);
        lock.left = Some(SystemTime::now() + Duration::from_secs(600));
        lock.became_active(true);
        assert!(lock.locked());
    }

    #[test]
    fn what_is_not_kept_is_not_said_to_be_so() {
        let mut lock = lock(0);
        (lock.after, lock.system.as_mut().unwrap().keep) = (None, Box::new(|_| false));
        lock.ask(Asking::TurnOn(Duration::ZERO));
        assert!(!lock.answered(true));
        assert_eq!(lock.after, None);
    }

    #[test]
    fn a_no_leaves_it_locked_and_turns_nothing_on() {
        let mut lock = lock(0);
        lock.lock();
        lock.ask(Asking::Unlock);
        lock.became_active(false);
        lock.answered(false);
        lock.became_active(true);
        assert!(lock.locked() && !lock.due);
        // Whoever comes back is asked again.
        lock.became_active(false);
        lock.became_active(true);
        assert!(lock.locked() && lock.due);
        lock.locked = false;
        lock.after = None;
        lock.ask(Asking::TurnOn(Duration::ZERO));
        lock.answered(false);
        assert_eq!(lock.after, None);
        lock.ask(Asking::TurnOn(Duration::ZERO));
        lock.answered(true);
        assert_eq!(lock.after, Some(Duration::ZERO));
    }
}
