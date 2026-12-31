//! The things that break easily, pressed and typed as a person would.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use rune::{Env, Ime, Key, KeyEvent, Mods, Runtime, TouchPhase};
use spjallapp_model::*;

use crate::call::{AllDevices, CallAsk, Calls, Device, DeviceKind, Devices};
use crate::scenes;
use crate::welcome::{AllowAsk, May, Need};
use crate::window::{Part, Sheet, Window};

struct App {
    rt: Runtime<Window>,
    asks: Rc<RefCell<Vec<Ask>>>,
    calls: Rc<RefCell<Vec<CallAsk>>>,
}

impl App {
    fn new(view: View, size: (f32, f32)) -> Self {
        let (asks, calls) = (Rc::new(RefCell::new(vec![])), Rc::new(RefCell::new(vec![])));
        let (to, to_calls) = (asks.clone(), calls.clone());
        let mut window = Window::new(move |ask| to.borrow_mut().push(ask))
            .on_call(move |ask| to_calls.borrow_mut().push(ask));
        window.set_view(view);
        let rt = Runtime::new(window, crate::view, size, Env::new(false, 1.0));
        let mut app = Self { rt, asks, calls };
        app.wait(0.5);
        app
    }

    fn wide() -> Self {
        Self::new(scenes::view(), (1080.0, 760.0))
    }

    /// Lets time pass, as the window's loop does.
    fn wait(&mut self, seconds: f64) {
        for _ in 0..(seconds * 60.0).ceil() as usize {
            self.rt.update(|s, tx| {
                let now = tx.clock();
                s.poll(now, tx);
            });
            self.rt.frame(1.0 / 60.0);
        }
    }

    fn show(&mut self, view: View) {
        self.rt.update(|s, _| s.set_view(view));
        self.wait(0.2);
    }

    fn change(&mut self, f: impl FnOnce(&mut View)) {
        let mut view = self.rt.state.view.clone();
        f(&mut view);
        self.show(view);
    }

    /// The newest of what I said has reached the server.
    fn all_sent(&mut self) {
        self.change(|view| {
            let open = Arc::make_mut(view.open.as_mut().unwrap());
            for row in Arc::make_mut(&mut open.lines) {
                if let What::Message(message) = &mut row.what {
                    Arc::make_mut(message).sent = Sent::Yes;
                }
            }
        });
    }

    fn calls_are(&mut self, calls: Calls) {
        self.rt.update(|s, _| s.set_calls(calls));
        self.wait(0.4);
    }

    fn at(&self, key: &str) -> (f32, f32) {
        self.rt.find(key).unwrap_or_else(|| panic!("nothing is called {key}"))
    }

    fn press(&mut self, key: &str) {
        let (x, y) = self.at(key);
        self.rt.pointer_move(x, y);
        self.rt.pointer_down(x, y);
        self.rt.pointer_up(x, y);
        self.wait(0.4);
    }

    /// As a finger does. A press as from a mouse makes a desktop of a phone.
    fn tap(&mut self, key: &str) {
        self.press(key);
        self.rt.set_touch_controls(true);
        self.wait(0.4);
    }

    fn touch(&mut self, key: &str) {
        let at = self.at(key);
        self.finger(at, at, 0.05);
    }

    /// A finger that comes down at one place and is lifted at another.
    fn finger(&mut self, from: (f32, f32), to: (f32, f32), seconds: f64) {
        self.rt.touch(1, TouchPhase::Started, from.0, from.1, 0.0);
        for step in 1..=10 {
            self.wait(seconds / 10.0);
            let part = step as f32 / 10.0;
            let (x, y) = (from.0 + (to.0 - from.0) * part, from.1 + (to.1 - from.1) * part);
            self.rt.touch(1, TouchPhase::Moved, x, y, seconds * part as f64);
        }
        self.rt.touch(1, TouchPhase::Ended, to.0, to.1, seconds);
        self.wait(0.4);
    }

    fn key(&mut self, key: Key) {
        self.rt.key(KeyEvent::from(key));
        self.wait(0.05);
    }

    /// The app hands these to the window when nothing else wanted them.
    fn command(&mut self, letter: char) {
        let event =
            KeyEvent { key: Key::Command(letter), mods: Mods { cmd: true, ..Mods::default() } };
        self.rt.update(|s, tx| assert!(s.key(&event, tx)));
        self.wait(0.4);
    }

    /// Everything in the field, to write over it.
    fn command_a(&mut self) {
        self.rt
            .key(KeyEvent { key: Key::Command('a'), mods: Mods { cmd: true, ..Mods::default() } });
        self.wait(0.05);
    }

    fn write(&mut self, words: &str) {
        self.rt.ime(Ime::Commit(words.into()));
        self.wait(0.05);
    }

    fn press_menu(&mut self, line: &str, key: &str) {
        menu_of(self, line);
        self.press(key);
    }

    fn text(&self) -> &str {
        &self.rt.state.draft().text.text
    }

    /// What was asked for since the last time, without what the window does by itself. What belongs
    /// in a chat was asked for in the one that is chosen.
    fn asked(&mut self) -> Vec<Ask> {
        let picked = self.rt.state.picked.clone();
        let asks = self.asked_in().into_iter().map(|ask| match ask {
            Ask::In(chat, ask) => {
                assert_eq!(Some(chat), picked);
                *ask
            }
            ask => ask,
        });
        asks.collect()
    }

    /// The same with the chat that each was asked in.
    fn asked_in(&mut self) -> Vec<Ask> {
        let quiet = |ask: &Ask| {
            matches!(ask, Ask::Fetch(_) | Ask::Draft { .. })
                || matches!(ask, Ask::In(_, ask) if matches!(**ask, Ask::Seen(_) | Ask::Typing(_) | Ask::Older))
        };
        self.asks.take().into_iter().filter(|ask| !quiet(ask)).collect()
    }

    fn count(&self, kind: &str) -> usize {
        self.asks
            .borrow()
            .iter()
            .filter(|ask| format!("{ask:?}").starts_with(&format!("In({kind}")))
            .count()
    }
}

fn say(text: &str) -> Ask {
    Ask::Say { text: text.into(), reply: None }
}

#[test]
fn enter_sends_once_and_shift_enter_does_not() {
    let mut app = App::wide();
    app.press("write");
    app.key(Key::Enter);
    assert_eq!(app.asked(), [], "nothing to send");
    app.write("  one ");
    let mut enter = KeyEvent::from(Key::Enter);
    enter.mods = Mods { shift: true, ..Mods::default() };
    app.rt.key(enter);
    app.write("two");
    assert_eq!(app.text(), "  one \ntwo");
    app.key(Key::Enter);
    app.key(Key::Enter);
    assert_eq!(app.asked(), [say("one \ntwo")]);
    assert_eq!(app.text(), "");
    // The field still has the keyboard.
    app.write("three");
    app.press("send");
    assert_eq!(app.asked(), [say("three")]);
}

#[test]
fn enter_while_composing_does_not_send() {
    let mut app = App::wide();
    app.press("write");
    app.rt.ime(Ime::Preedit("にほ".into(), Some((6, 6)), Vec::new()));
    app.key(Key::Enter);
    assert_eq!(app.asked(), []);
    app.write("日本");
    assert_eq!(app.asked(), []);
    app.key(Key::Enter);
    assert_eq!(app.asked(), [say("日本")]);
}

#[test]
fn every_chat_has_its_own_draft() {
    let mut app = App::wide();
    app.press("write");
    app.write("for the house");
    let first = app.rt.state.view.clone();
    let mut second = first.clone();
    let open = Arc::make_mut(second.open.as_mut().unwrap());
    open.id = "!dora:example.org".into();
    open.lines = Arc::new(open.lines[..3].to_vec());

    app.press("!dora:example.org");
    assert_eq!(app.asked(), [Ask::Open("!dora:example.org".into())]);
    // An answer from before the choice does not switch back.
    app.show(first.clone());
    assert_eq!(app.rt.state.picked, Some("!dora:example.org".into()));
    app.show(second);
    assert_eq!(app.text(), "");
    app.press("write");
    app.write("for Dora");
    app.show(first);
    assert_eq!(app.text(), "for the house");
}

#[test]
fn a_draft_is_there_the_next_time_the_app_starts() {
    let mut app = App::wide();
    let chat = app.rt.state.picked.clone().unwrap();
    let kept = |app: &App| {
        let asks = app.asks.take().into_iter();
        let kept = asks.filter_map(|ask| match ask {
            Ask::Draft { chat, text } => Some((chat, text)),
            _ => None,
        });
        kept.collect::<Vec<_>>()
    };
    app.press("write");
    app.write("I will ");
    app.write("think");
    assert_eq!(kept(&app), []);
    app.wait(1.1);
    assert_eq!(kept(&app), [(chat.clone(), "I will think".into())]);
    app.wait(1.1);
    assert_eq!(kept(&app), [], "nothing new");
    // Going elsewhere does not wait.
    app.write(" about it");
    app.press("!dora:example.org");
    let mut elsewhere = scenes::view();
    let dora = Arc::make_mut(elsewhere.open.as_mut().unwrap());
    (dora.id, dora.draft) = ("!dora:example.org".into(), "Hi Do".into());
    app.show(elsewhere);
    assert_eq!(kept(&app), [(chat, "I will think about it".into())]);
    assert_eq!(app.text(), "Hi Do");
    // What is sent is no draft any more.
    app.press("send");
    assert_eq!(kept(&app), [("!dora:example.org".into(), "".into())]);
    // It does not come back when the chat is opened once more.
    let mut again = scenes::view();
    app.show(again.clone());
    assert_eq!(app.text(), "I will think about it");
    let dora = Arc::make_mut(again.open.as_mut().unwrap());
    (dora.id, dora.draft) = ("!dora:example.org".into(), "Hi Do".into());
    app.show(again);
    assert_eq!(app.text(), "");
}

#[test]
fn an_edit_puts_the_draft_aside() {
    let mut app = App::wide();
    app.press("write");
    // What is on its way has no name yet that lasts, so it cannot be changed.
    app.key(Key::Up);
    assert_eq!(app.text(), "Then red it is 🎨");
    app.key(Key::Escape);
    app.all_sent();
    app.key(Key::Up);
    // The newest of mine that can be edited: m14.
    assert_eq!(app.text(), "I will bring lunch");
    app.write(" and cake");
    app.key(Key::Enter);
    let line = LineId::from("m14");
    assert_eq!(
        app.asked(),
        [Ask::Edit { line: line.clone(), text: "I will bring lunch and cake".into() }]
    );
    assert_eq!(app.text(), "");

    app.write("half a thought");
    app.key(Key::Up);
    assert_eq!(app.text(), "half a thought", "only in an empty field");
    app.rt.update(|s, _| s.start_edit(&line));
    app.wait(0.1);
    assert_eq!(app.text(), "I will bring lunch");
    app.key(Key::Escape);
    assert_eq!(app.text(), "half a thought");
    assert!(app.rt.state.draft().edit.is_none());
    assert_eq!(app.asked(), []);
}

#[test]
fn a_reply_goes_with_the_next_message_only() {
    let mut app = App::wide();
    app.rt.update(|s, tx| {
        s.start_reply(&"m12".into());
        tx.focus("write", false);
    });
    app.wait(0.3);
    app.write("yes");
    app.key(Key::Enter);
    app.write("more");
    app.key(Key::Enter);
    assert_eq!(
        app.asked(),
        [Ask::Say { text: "yes".into(), reply: Some("m12".into()) }, say("more")]
    );
    app.rt.update(|s, _| s.start_reply(&"m12".into()));
    app.wait(0.2);
    app.press("about-stop");
    assert!(app.rt.state.draft().reply.is_none());
}

#[test]
fn files_wait_for_their_caption() {
    let mut app = App::wide();
    let (x, y) = app.at("lines");
    app.rt.drop_files(vec!["/tmp/a.png".into(), "/tmp/b.pdf".into()], Some((x, y)));
    app.wait(0.3);
    assert_eq!(app.asked(), []);
    app.press("write");
    app.write("look");
    app.key(Key::Enter);
    let paths = vec!["/tmp/a.png".into(), "/tmp/b.pdf".into()];
    assert_eq!(
        app.asked(),
        [Ask::SendFiles { pictures: vec![], paths, caption: Some("look".into()), reply: None }]
    );
}

/// Where a line stands on the screen.
fn top_of(app: &App, line: &str) -> f32 {
    let all = app.rt.elements();
    all.iter()
        .find(|e| e.key.as_deref() == Some(line))
        .unwrap_or_else(|| panic!("{line} is not there"))
        .rect[1]
}

#[test]
fn older_lines_do_not_move_what_is_read() {
    let mut app = App::new(scenes::long(300), (1080.0, 760.0));
    app.asks.take();
    assert_eq!(app.count("Older"), 0);
    let (x, y) = app.at("lines");
    for _ in 0..400 {
        app.rt.wheel(x, y, 120.0);
        app.rt.frame(1.0 / 60.0);
        if app.rt.state.view.open.as_ref().unwrap().lines[0].id == LineId::from("l0")
            && app.count("Older") > 0
        {
            break;
        }
    }
    app.wait(1.0);
    assert_eq!(app.count("Older"), 1, "asked for once");
    let before = top_of(&app, "l5");
    app.change(|view| {
        let open = Arc::make_mut(view.open.as_mut().unwrap());
        let mut lines: Vec<_> = scenes::long(80).open.unwrap().lines.to_vec();
        for (i, row) in lines.iter_mut().enumerate() {
            row.id = format!("older{i}").as_str().into();
        }
        lines.extend(open.lines.iter().cloned());
        open.lines = Arc::new(lines);
    });
    app.wait(0.5);
    assert!((top_of(&app, "l5") - before).abs() < 1.5, "{} was {before}", top_of(&app, "l5"));
}

#[test]
fn a_quote_leads_to_its_line() {
    let mut app = App::new(scenes::long(400), (1080.0, 760.0));
    app.change(|view| {
        let open = Arc::make_mut(view.open.as_mut().unwrap());
        let last = Arc::make_mut(&mut open.lines).last_mut().unwrap();
        let What::Message(message) = &mut last.what else { unreachable!() };
        Arc::make_mut(message).reply =
            Some(Quote { line: Some("l40".into()), from: "Dora".into(), text: "Long ago".into() });
    });
    app.wait(0.3);
    let all = app.rt.elements();
    // The lowest one.
    let quotes = all.iter().filter(|e| e.key.as_deref() == Some("quote"));
    let [x, y, w, h] = quotes.map(|e| e.rect).max_by(|a, b| a[1].total_cmp(&b[1])).unwrap();
    let (x, y) = (x + w / 2.0, y + h / 2.0);
    app.rt.pointer_move(x, y);
    app.rt.pointer_down(x, y);
    app.rt.pointer_up(x, y);
    app.wait(1.0);
    let (lines, line) = (app.at("lines"), top_of(&app, "l40"));
    assert!((line - lines.1).abs() < 330.0, "{line} in {lines:?}");
    assert!(app.rt.state.far_up);
    app.wait(1.5);
    assert!(app.rt.state.flash.is_none());
    app.press("to-newest");
    app.wait(1.5);
    assert!(!app.rt.state.far_up);
    top_of(&app, "l399");
}

#[test]
fn a_narrow_window_shows_one_thing_at_a_time() {
    let mut app = App::new(scenes::view(), (390.0, 780.0));
    assert!(app.rt.find("list").is_none());
    app.press("back");
    assert_eq!(app.asked(), [Ask::Close]);
    app.change(|view| view.open = None);
    assert!(app.rt.find("chat").is_none());
    app.press("!summer house:example.org");
    assert_eq!(app.asked(), [Ask::Open("!summer house:example.org".into())]);
    assert!(app.rt.find("list").is_none() && app.rt.find("chat").is_some());
    app.show(scenes::view());
    app.press("details-button");
    assert!(app.rt.find("lines").is_none());
    app.press("details-close");
    assert!(app.rt.find("lines").is_some());
    app.command('k');
    app.write("cho");
    app.key(Key::Enter);
    assert_eq!(app.asked(), [Ask::Close, Ask::Open("!choir:example.org".into())]);
}

#[test]
fn seen_when_the_end_is_on_the_screen_and_the_window_is_in_front() {
    let mut app = App::new(scenes::long(200), (1080.0, 760.0));
    assert_eq!(app.count("Seen"), 1);
    app.rt.window_focus(false);
    app.wait(0.2);
    app.change(|view| add(view, "x1"));
    assert_eq!(app.count("Seen"), 1);
    app.rt.window_focus(true);
    app.wait(0.2);
    assert_eq!(app.count("Seen"), 2);
    app.change(|view| add(view, "x2"));
    app.wait(0.5);
    assert_eq!(app.count("Seen"), 3, "sticks to the end");
    app.rt.update(|s, tx| s.jump(&"l20".into(), tx));
    app.wait(1.0);
    app.change(|view| add(view, "x3"));
    assert_eq!(app.count("Seen"), 3);
}

#[test]
fn typing_is_told_once_and_ends_by_itself() {
    let mut app = App::wide();
    app.press("write");
    app.write("a");
    app.write("b");
    app.wait(3.0);
    app.write("c");
    app.wait(3.0);
    let typing = |app: &App| {
        app.asks
            .borrow()
            .iter()
            .filter_map(|a| {
                let Ask::In(_, a) = a else { return None };
                let Ask::Typing(on) = **a else { return None };
                Some(on)
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(typing(&app), [true]);
    app.wait(2.5);
    assert_eq!(typing(&app), [true, false]);
    app.write("d");
    app.key(Key::Enter);
    assert_eq!(typing(&app), [true, false, true, false]);
}

#[test]
fn people_are_looked_for_when_the_typing_rests() {
    let mut app = App::wide();
    app.command('n');
    for c in ["d", "o", "r"] {
        app.write(c);
    }
    assert_eq!(app.asked(), []);
    app.wait(0.5);
    assert_eq!(app.asked(), [Ask::FindPeople("dor".into())]);
    let dora = scenes::view().open.unwrap().members[2].person.clone();
    app.change(|view| {
        view.found = Arc::new(Found { words: "dor".into(), people: vec![dora.clone()] })
    });
    app.press(&dora.id.0);
    assert_eq!(app.asked(), [Ask::StartPrivate(dora.id)]);
    assert!(app.rt.state.sheet.is_none());
}

#[test]
fn an_old_message_is_looked_for_and_shown() {
    let mut app = App::wide();
    let (chat, line) = {
        let open = scenes::view().open.unwrap();
        (open.id.clone(), open.lines[3].id.clone())
    };
    app.press("find-chat");
    for c in ["h", "i", "k"] {
        app.write(c);
    }
    assert_eq!(app.asked(), []);
    app.wait(0.5);
    assert_eq!(app.asked(), [Ask::FindMessages("hik".into())]);
    let hit = Hit {
        chat: chat.clone(),
        message: "$old".into(),
        from: "Dora".into(),
        mine: false,
        at: 0,
        text: "Hike or swim?".into(),
    };
    app.change(|view| view.said = Arc::new(Said { words: "hik".into(), messages: vec![hit] }));
    // What was found belongs to other words than those in the field by now.
    app.write("x");
    app.key(Key::Enter);
    app.wait(0.5);
    assert_eq!(app.asked(), [Ask::FindMessages("hikx".into())]);
    app.key(Key::Backspace);
    app.wait(0.5);
    app.asked();
    app.press("$old");
    assert_eq!(app.asked(), [Ask::Reach { chat, message: "$old".into() }]);
    assert!(app.rt.state.flash.is_none());
    // Another one, from before, is not it.
    let reach = |app: &mut App, message: &str| {
        let line = line.clone();
        app.change(|view| {
            Arc::make_mut(view.open.as_mut().unwrap()).reached = Some((message.into(), line))
        });
    };
    reach(&mut app, "$other");
    assert!(app.rt.state.flash.is_none());
    reach(&mut app, "$old");
    assert_eq!(app.rt.state.flash.as_ref().map(|(at, _)| at), Some(&line));
}

#[test]
fn people_for_a_group_are_picked_one_after_the_other() {
    let mut app = App::wide();
    app.change(|_| {});
    app.rt.state.sheet = Some(Sheet::NewChat { group: true });
    app.rt.state.form.name = rune::TextEdit::new("Family");
    app.wait(0.5);
    let members = scenes::view().open.unwrap().members.clone();
    let mut who = vec![];
    app.rt.state.form.find = rune::TextEdit::new("");
    app.press("find-people");
    for member in &members[1..3] {
        let person = member.person.clone();
        // The field is empty again and has the keyboard.
        app.write("x");
        app.change(|view| {
            view.found = Arc::new(Found { words: "x".into(), people: vec![person.clone()] })
        });
        app.press(&person.id.0);
        assert_eq!(app.rt.state.form.find.text, "");
        who.push(person.id);
    }
    app.press("create-group");
    let asked = app.asked();
    assert_eq!(asked.last(), Some(&Ask::StartGroup { name: "Family".into(), who }));
}

#[test]
fn deleting_is_asked_about_and_escape_means_no() {
    let mut app = App::wide();
    app.rt.update(|s, _| s.show(Sheet::Delete("m10".into())));
    app.wait(0.4);
    app.key(Key::Escape);
    app.wait(0.4);
    assert_eq!(app.asked(), []);
    assert!(app.rt.state.sheet.is_none());
    app.rt.update(|s, _| s.show(Sheet::Delete("m10".into())));
    app.wait(0.4);
    app.press("yes");
    assert_eq!(app.asked(), [Ask::Delete("m10".into())]);
}

#[test]
fn a_right_click_opens_the_menu_of_that_message() {
    let mut app = App::wide();
    let (x, y) = {
        let all = app.rt.elements();
        let r = all.iter().find(|e| e.key.as_deref() == Some("m12")).unwrap().rect;
        (r[0] + 90.0, r[1] + 20.0)
    };
    app.rt.secondary_down(x, y);
    app.rt.secondary_up(x, y);
    app.wait(0.4);
    assert_eq!(app.rt.state.menu.as_ref().map(|m| m.line.clone()), Some("m12".into()));
    app.press("menu-reply");
    assert!(app.rt.state.menu.is_none());
    assert_eq!(app.rt.state.draft().reply.as_ref().unwrap().line, Some("m12".into()));
    app.write("ok");
    assert_eq!(app.text(), "ok", "the keyboard is in the field");
}

/// On a phone, and where the words of a message are.
fn on_phone(line: &str) -> (App, (f32, f32)) {
    let mut app = App::new(scenes::view(), (402.0, 874.0));
    app.rt.set_touch_controls(true);
    app.wait(0.5);
    let [_, top, _, h] = rect(&app, line);
    let at = app
        .rt
        .elements()
        .iter()
        .filter(|e| e.key.as_deref() == Some("words"))
        .map(|e| (e.rect[0] + 20.0, e.rect[1] + 10.0))
        .find(|(_, y)| (top..top + h).contains(y))
        .expect("words in it");
    (app, at)
}

fn answers(app: &App) -> Option<LineId> {
    app.rt.state.draft().reply.as_ref()?.line.clone()
}

#[test]
fn what_i_wrote_and_its_ticks_stay_in_the_bubble() {
    for (size, touch) in
        [((1080.0, 1000.0), false), ((560.0, 900.0), false), ((402.0, 874.0), true)]
    {
        let mut app = App::new(scenes::mine(), size);
        app.rt.set_touch_controls(touch);
        app.wait(0.5);
        let all = app.rt.elements();
        let of = |key: &str| {
            all.iter().filter(|e| e.key.as_deref() == Some(key)).map(|e| e.rect).collect::<Vec<_>>()
        };
        let (bubbles, ticks) = (of("bubble"), of("tick"));
        assert!(ticks.len() > 4);
        for [x, _, w, _] in &bubbles {
            assert!(*x >= 0.0 && x + w <= size.0, "{x} and {w} of {size:?}");
        }
        for [x, y, w, h] in ticks {
            let inside = |[left, top, wide, high]: &[f32; 4]| {
                x >= *left && x + w <= left + wide && y >= *top && y + h <= top + high + 0.5
            };
            assert!(bubbles.iter().any(inside), "a tick at {x}, {y} of {size:?}");
        }
    }
}

#[test]
fn the_ticks_grow_with_the_words() {
    let wide = |scale: f32| {
        let mut app = App::new(scenes::mine(), (402.0, 874.0));
        app.rt.set_touch_controls(true);
        app.rt.set_system_text_scale(scale);
        app.wait(0.5);
        let all = app.rt.elements();
        let [left, top, w, h] = all.iter().find(|e| e.key.as_deref() == Some("tick")).unwrap().rect;
        // What is drawn, and not only the room for it.
        let drawn = all.iter().map(|e| e.rect).filter(|[x, y, wide, high]| {
            wide == high
                && *wide > h
                && *x >= left - 1.0
                && x + wide <= left + w + 1.0
                && *y < top
                && y + high > top + h
        });
        drawn.map(|[_, _, wide, _]| wide).fold(0.0, f32::max)
    };
    let (normal, large) = (wide(1.0), wide(1.65));
    assert!(normal >= 24.0 && large > normal * 1.2, "{normal} and {large}");
}

#[test]
fn a_finger_that_stays_on_a_message_opens_its_menu() {
    for line in ["m12", "m10"] {
        for choose in [&["menu-reply"][..], &["👍"], &["menu-react", "🥳"]] {
            let (mut app, at) = on_phone(line);
            app.asked();
            app.finger(at, at, 1.0);
            let menu = app.rt.state.menu.as_ref().map(|m| m.line.clone());
            assert_eq!(menu, Some(line.into()));
            for key in choose {
                app.touch(key);
            }
            assert!(app.rt.state.menu.is_none() && app.rt.state.emoji.is_none());
            let key = choose.last().unwrap();
            if *key == "menu-reply" {
                assert_eq!(answers(&app), Some(line.into()));
            } else {
                assert_eq!(app.asked(), [Ask::React { line: line.into(), key: (*key).into() }]);
                assert!(!app.rt.state.draft().text.focused, "no keyboard comes up");
            }
        }
    }
}

#[test]
fn a_message_is_answered_by_pulling_it() {
    for line in ["m12", "m10"] {
        for (by, answered) in [((90.0, 6.0), true), ((30.0, 2.0), false), ((-90.0, 6.0), false)] {
            let (mut app, at) = on_phone(line);
            app.finger(at, (at.0 + by.0, at.1 + by.1), 0.25);
            assert_eq!(answers(&app), answered.then(|| line.into()), "{line} by {by:?}");
            assert!(app.rt.state.menu.is_none());
        }
        let (mut app, at) = on_phone(line);
        let before = rect(&app, line)[1];
        app.finger(at, (at.0 + 20.0, at.1 + 120.0), 0.25);
        assert_eq!(answers(&app), None, "that is scrolling");
        assert!(rect(&app, line)[1] > before + 50.0);
    }
}

#[test]
fn what_a_button_opens_is_beside_it() {
    for by_key in [false, true] {
        for (button, opens) in [("react-m12", "emoji-all"), ("more-m12-trigger", "menu-reply")] {
            let mut app = App::wide();
            let [x, y, _, _] = rect(&app, button);
            if by_key {
                app.rt.update(|_, tx| tx.focus(button, true));
                app.wait(0.1);
                app.key(Key::Enter);
                app.wait(0.4);
            } else {
                app.press(button);
            }
            let [left, top, w, h] = rect(&app, opens);
            assert!(left - 30.0 < x && x < left + w + 30.0, "{button}: {x}, and {left} {w}");
            let near = (top - y).abs().min((top + h - y).abs());
            assert!(near < 130.0, "{button}: {y}, and {top} {h}");
        }
    }
}

/// Above which line "new" stands.
fn new_at(app: &App) -> Option<&str> {
    app.rt.state.new_at.as_ref().map(|line| &*line.0)
}

fn mine(view: &mut View, id: &str) {
    add(view, id);
    let open = Arc::make_mut(view.open.as_mut().unwrap());
    if let What::Message(message) = &mut Arc::make_mut(&mut open.lines).last_mut().unwrap().what {
        Arc::make_mut(message).mine = true;
    }
}

#[test]
fn what_was_new_is_not_when_i_answer_or_come_back() {
    let mut app = App::new(scenes::read(), (1080.0, 760.0));
    assert_eq!(new_at(&app), Some("m11"));
    // It stays while I read, and goes when I answer.
    app.change(|view| add(view, "x1"));
    assert_eq!(new_at(&app), Some("m11"));
    app.change(|view| mine(view, "y1"));
    assert_eq!(new_at(&app), None);
    // What comes while I look is not new.
    app.change(|view| add(view, "x2"));
    app.change(|view| add(view, "x3"));
    assert_eq!(new_at(&app), None);
    // What comes while I am away is, from the first.
    app.rt.window_focus(false);
    app.wait(0.2);
    app.change(|view| add(view, "x4"));
    app.change(|view| add(view, "x5"));
    assert_eq!(new_at(&app), Some("x4"));
    app.rt.window_focus(true);
    app.wait(0.3);
    assert_eq!(new_at(&app), Some("x4"));
    // I have seen it, so the next time it is only what came since.
    app.rt.window_focus(false);
    app.wait(0.2);
    assert_eq!(new_at(&app), None);
    app.change(|view| add(view, "x6"));
    assert_eq!(new_at(&app), Some("x6"));
    // I answered from my phone, and they did again.
    app.change(|view| mine(view, "y2"));
    assert_eq!(new_at(&app), None);
    app.change(|view| add(view, "x7"));
    assert_eq!(new_at(&app), Some("x7"));
}

#[test]
fn what_was_read_on_another_device_is_not_new() {
    let count = |view: &mut View, n| {
        let id = view.open.as_ref().unwrap().id.clone();
        let chats = Arc::make_mut(&mut view.chats);
        chats.iter_mut().find(|chat| chat.id == id).unwrap().unread = n;
    };
    let mut app = App::wide();
    app.rt.window_focus(false);
    app.wait(0.2);
    app.change(|view| {
        add(view, "x1");
        count(view, 1);
    });
    assert_eq!(new_at(&app), Some("x1"));
    app.change(|view| count(view, 0));
    assert_eq!(new_at(&app), None);
}

#[test]
fn a_message_says_whether_it_was_read() {
    let app = App::new(scenes::private(), (1080.0, 760.0));
    let ticks = |app: &App| {
        let all = app.rt.elements();
        let ticks = all.iter().filter(|e| e.key.as_deref() == Some("tick"));
        ticks.map(|e| e.label.clone().unwrap_or_default().to_string()).collect::<Vec<_>>()
    };
    let all = ticks(&app);
    assert_eq!(all.last().map(|tick| &**tick), Some("Sent"));
    assert!(all.len() > 2 && all[..all.len() - 1].iter().all(|tick| tick == "Read"), "{all:?}");
    // It has arrived, and is not read.
    let mut view = scenes::private();
    let open = Arc::make_mut(view.open.as_mut().unwrap());
    let bjorn = open.members[1].person.clone();
    if let What::Message(last) = &mut Arc::make_mut(&mut open.lines).last_mut().unwrap().what {
        Arc::make_mut(last).received = Arc::new(vec![bjorn]);
    }
    let all = ticks(&App::new(view, (1080.0, 760.0)));
    assert_eq!(all.last().map(|tick| &**tick), Some("Received"));
    // In a group it is read when everybody has.
    let mut view = scenes::read();
    view.open = view.open.map(|mut open| {
        Arc::make_mut(&mut open).members.truncate(3);
        open
    });
    assert!(ticks(&App::new(view, (1080.0, 1400.0))).contains(&"Read".into()));
    assert!(!ticks(&App::new(scenes::read(), (1080.0, 760.0))).contains(&"Read".into()));
}

#[test]
fn others_are_not_told_what_is_read_when_i_say_so() {
    let mut app = App::wide();
    app.command(',');
    app.press("part-privacy");
    app.press("show-read");
    assert!(app.asks.borrow().contains(&Ask::ReadQuietly(true)));
    app.change(|view| view.reads_quietly = true);
    app.press("show-read");
    assert!(app.asks.borrow().contains(&Ask::ReadQuietly(false)));
}

#[test]
fn how_it_looks_is_chosen_in_the_settings() {
    use rune::ColorScheme::{Dark, Light};
    let mut app = App::wide();
    let told = Rc::new(RefCell::new(vec![]));
    let to = told.clone();
    app.rt.update(|s, _| {
        let first = crate::Theme { scheme: Dark, ..Default::default() };
        *s = std::mem::replace(s, Window::new(|_| ()))
            .on_theme(first, move |theme| to.borrow_mut().push(theme.written()));
        s.show_part(Part::Chats);
    });
    app.wait(0.6);
    // The system is light, and everything is drawn dark all the same.
    let dark = |app: &App| app.rt.state.kit.kit(&rune_kit::KitEnv::new(false)).dark;
    assert!(dark(&app));
    app.press("theme-light");
    assert!(!dark(&app));
    app.press("moss");
    app.press("ground-sky");
    let last = "light moss sky 304";
    assert_eq!(*told.borrow(), ["light bilberry plain 304", "light moss plain 304", last]);
    // Whoever signs in next finds it so too.
    app.change(|view| view.stage = Stage::SignedOut { busy: false, why: None });
    assert_eq!(app.rt.state.theme().written(), last);
    assert!(app.rt.state.theme().scheme == Light);
}

#[test]
fn the_words_looked_for_are_taken_out_with_a_press() {
    let mut app = App::wide();
    app.press("find-chat");
    app.write("anna");
    app.press("find-chat/action");
    assert_eq!(app.rt.state.filter.text, "");
    // And others can be written at once.
    app.write("b");
    assert_eq!(app.rt.state.filter.text, "b");
}

#[test]
fn ringing_does_not_take_the_keyboard() {
    let mut app = App::wide();
    app.press("write");
    app.write("hello");
    app.rt.update(|s, _| {
        let from = s.view.open.as_ref().unwrap().members[1].person.clone();
        let ringing = crate::call::Ringing {
            chat: "!bjorn:example.org".into(),
            event: "$second".into(),
            title: "Bjorn".into(),
            from,
            video: false,
        };
        s.set_calls(crate::call::Calls {
            current: None,
            ringing: Some(ringing),
            ..Default::default()
        });
    });
    app.wait(0.3);
    app.key(Key::Enter);
    assert_eq!(app.asked(), [say("hello")]);
    assert!(app.calls.borrow().is_empty());
    app.press("answer");
    let bjorn = ChatId::from("!bjorn:example.org");
    let answer = CallAsk::Answer { chat: bjorn.clone(), event: "$second".into() };
    assert_eq!(app.calls.take(), [answer]);
    // What the call is steered with is in its chat.
    assert_eq!(app.asked(), [Ask::Open(bjorn.clone())]);
    app.change(|view| Arc::make_mut(view.open.as_mut().unwrap()).id = bjorn.clone());
    app.rt.update(|s, _| s.set_calls(in_call(&bjorn)));
    app.wait(0.3);
    app.press("leave-call");
    assert_eq!(app.calls.take(), [CallAsk::Leave]);
}

#[test]
fn answered_on_the_phones_own_screen_it_is_there_when_the_app_opens() {
    let bjorn = ChatId::from("!bjorn:example.org");
    let mut app = App::wide();
    app.rt.update(|s, _| s.set_calls(in_call(&bjorn)));
    assert_eq!(app.asked(), [], "on a computer somebody is doing something else");
    app.rt.update(|s, _| s.set_calls(Default::default()));
    app.rt.set_touch_controls(true);
    app.wait(0.4);
    app.rt.update(|s, _| s.set_calls(in_call(&bjorn)));
    assert_eq!(app.asked(), [Ask::Open(bjorn)]);
}

fn in_call(chat: &ChatId) -> crate::call::Calls {
    let current = crate::call::Current {
        chat: chat.clone(),
        title: "The call".into(),
        tiles: vec![],
        muted: false,
        camera: false,
        sharing: false,
        note: None,
        link: None,
    };
    crate::call::Calls { current: Some(current), ..Default::default() }
}

#[test]
fn another_microphone_is_chosen() {
    let mut app = App::wide();
    let device = |id: &str| Device { id: id.into(), name: format!("The {id}").into() };
    let microphones =
        Devices { all: vec![device("desk"), device("lap")], chosen: Some(device("gone")) };
    let calls = Calls {
        devices: Arc::new(AllDevices { microphones, ..Default::default() }),
        ..in_call(&app.rt.state.view.open.as_ref().unwrap().id.clone())
    };
    app.rt.update(|s, _| s.set_calls(calls));
    app.wait(0.2);
    app.press("call-devices");
    assert_eq!(app.calls.take(), [CallAsk::FindDevices]);
    app.press("microphones-trigger");
    // The one that is unplugged is still in the list, and is what is used now.
    app.press("microphones-option-gone");
    assert_eq!(app.calls.take(), []);
    for id in ["lap", ""] {
        app.press("microphones-trigger");
        app.press(&format!("microphones-option-{id}"));
        let chosen = (!id.is_empty()).then(|| device(id));
        assert_eq!(app.calls.take(), [CallAsk::Use(DeviceKind::Microphone, chosen)]);
    }
    // Escape closes the list first, and the sheet after that.
    app.press("microphones-trigger");
    app.key(Key::Escape);
    app.wait(0.4);
    assert!(app.rt.state.sheet == Some(Sheet::CallDevices));
    app.key(Key::Escape);
    assert!(app.rt.state.sheet.is_none());
}

/// Another message comes in the open chat.
#[test]
fn a_call_by_link_is_shown_instead_of_a_chat() {
    let mut app = App::wide();
    let chat = app.rt.state.view.open.as_ref().unwrap().id.clone();
    app.press("write");
    app.write("half a thought");
    app.rt.update(|s, _| s.set_calls(scenes::by_link()));
    // It is shown at once, and the chat closes behind it.
    assert_eq!(app.asked(), [Ask::Close]);
    app.change(|view| view.open = None);
    app.press("microphone");
    assert_eq!(app.calls.take(), [CallAsk::Mute(true)]);
    assert!(app.rt.find("call-size").is_none(), "there is no chat behind it");

    // A chat can be read meanwhile, and leads back.
    app.rt.update(|s, tx| s.pick(&chat, tx));
    app.show(scenes::view());
    assert_eq!(app.asked(), [Ask::Open(chat.clone())]);
    assert_eq!(app.text(), "half a thought");
    // It is still there when somebody is in a call here, and beside what there is to know.
    app.change(|view| {
        let open = Arc::make_mut(view.open.as_mut().unwrap());
        open.call = Some(Call { who: vec![], since: 0, ringing: false });
    });
    assert!(app.rt.find("join").is_some() && app.rt.find("to-call").is_some());
    app.rt.update(|s, _| s.show_details(true));
    app.wait(0.4);
    app.press("to-call");
    app.change(|view| view.open = None);
    app.press("leave-call");
    assert_eq!(app.calls.take(), [CallAsk::Leave]);
    app.rt.update(|s, _| s.set_calls(Default::default()));
    app.wait(0.2);
    assert_eq!(app.rt.state.picked, None);
    assert!(app.rt.find("leave-call").is_none());
    // And whatever is opened then is shown.
    app.show(scenes::view());
    assert_eq!(app.rt.state.picked, Some(chat));
}

#[test]
fn a_call_link_is_asked_about_before_it_is_joined() {
    let mut app = App::wide();
    app.rt.update(|s, _| {
        let new = std::mem::replace(s, Window::new(|_| ()));
        *s = new.reads_link(|to| Some(to.strip_prefix("https://calls/")?.into()));
    });
    app.rt.update(|s, tx| s.follow("https://calls/one", tx));
    app.wait(0.4);
    assert_eq!(app.calls.take(), []);
    app.press("yes");
    assert_eq!(app.calls.take(), [CallAsk::JoinLink("https://calls/one".into())]);
    assert!(app.rt.state.sheet.is_none());

    app.press("calls");
    app.press("call-link");
    app.press("make-link");
    assert_eq!(app.calls.take(), [CallAsk::MakeLink]);
    app.press("paste-link");
    app.write("https://elsewhere/two");
    app.key(Key::Enter);
    assert!(app.rt.state.sheet == Some(Sheet::CallLink), "it is no call link");
    app.command_a();
    app.write(" https://calls/two ");
    app.key(Key::Enter);
    app.wait(0.4);
    app.press("yes");
    assert_eq!(app.calls.take(), [CallAsk::JoinLink("https://calls/two".into())]);
}

fn add(view: &mut View, id: &str) {
    let open = Arc::make_mut(view.open.as_mut().unwrap());
    let said = |row: &&Row| matches!(row.what, What::Message(_));
    let mut row = open.lines.iter().find(said).unwrap().clone();
    row.id = id.into();
    Arc::make_mut(&mut open.lines).push(row);
}

#[test]
fn lines_behind_something_else_are_not_seen() {
    let mut app = App::new(scenes::long(50), (760.0, 700.0));
    let chat = app.rt.state.picked.clone().unwrap();
    let seen = Rc::new(RefCell::new(vec![]));
    let to = seen.clone();
    app.rt.update(|s, _| {
        let window = std::mem::replace(s, Window::new(|_| ()));
        *s = window.on_look(move |chat| to.borrow_mut().push(chat));
        s.set_calls(in_call(&chat));
    });
    app.wait(0.2);
    app.asks.take();
    let covers: [(fn(&mut Window), fn(&mut Window)); 5] = [
        (|s| s.show(Sheet::Settings), |s| s.hide()),
        (
            |s| {
                let mut view = s.view.clone();
                view.safety.new_key = Some("EsTc 5rr7".into());
                s.set_view(view);
            },
            |s| {
                let mut view = s.view.clone();
                view.safety.new_key = None;
                s.set_view(view);
            },
        ),
        (|s| s.enlarge_call(true), |s| s.enlarge_call(false)),
        // This window is too small for both.
        (|s| s.show_details(true), |s| s.show_details(false)),
        (
            |s| s.show(Sheet::Picture { media: "house".into(), name: "house.jpg".into() }),
            |s| s.hide(),
        ),
    ];
    for (i, (cover, uncover)) in covers.into_iter().enumerate() {
        app.rt.update(|s, _| cover(s));
        app.wait(0.3);
        assert_eq!(seen.take(), [None], "{i}");
        app.change(|view| add(view, &format!("x{i}")));
        assert_eq!(app.count("Seen"), 0, "{i}");
        app.rt.update(|s, _| uncover(s));
        app.wait(0.6);
        assert_eq!(seen.take(), [Some(chat.clone())], "{i}");
        assert_eq!(app.count("Seen"), 1, "{i}");
        app.asks.take();
    }
}

#[test]
fn a_chat_that_does_not_open_is_not_waited_for() {
    let mut app = App::wide();
    let dora = ChatId::from("!dora:example.org");
    for turn in 0..2 {
        app.press("!dora:example.org");
        app.change(|view| view.open = None);
        assert_eq!(app.rt.state.picked, Some(dora.clone()), "still on its way");
        app.change(|view| view.not_opened = Some((dora.clone(), turn)));
        assert_eq!(app.rt.state.picked, None);
    }
    app.show(scenes::view());
    assert!(app.rt.find("write").is_some());
}

#[test]
fn what_could_not_be_sent_can_be_sent_again() {
    let mut app = App::wide();
    let chat = app.rt.state.picked.clone().unwrap();
    app.press("write");
    app.write("and");
    let unsent = |chat: &ChatId, text: &str| Unsent {
        chat: chat.clone(),
        text: Some(text.into()),
        reply: None,
        edit: None,
        files: vec!["/tmp/a.png".into()],
        pictures: vec![],
    };
    let all = [
        (4, unsent(&chat, "first")),
        (5, unsent(&"!dora:example.org".into(), "elsewhere")),
        (7, unsent(&chat, "third")),
    ];
    app.change(|view| view.unsent = Arc::new(all.to_vec()));
    // What is being written has nothing to do with it.
    assert_eq!(app.text(), "and");
    assert!(app.rt.find("unsent 4").is_some() && app.rt.find("unsent 7").is_some());
    assert!(app.rt.find("unsent 5").is_none());
    app.asks.take();
    app.press("resend");
    app.change(|view| view.unsent = Arc::new(all[1..].to_vec()));
    app.press("let-be");
    assert_eq!(app.asked_in(), [Ask::Resend(4), Ask::Drop(7)]);
    app.change(|view| view.unsent = Arc::new(all[1..2].to_vec()));
    assert!(app.rt.find("unsent").is_none());
}

#[test]
fn a_question_about_a_chat_goes_when_the_chat_does() {
    let mut app = App::wide();
    let chat = app.rt.state.picked.clone().unwrap();
    app.rt.update(|s, _| s.show(Sheet::Delete("m10".into())));
    app.wait(0.4);
    app.asked_in();
    app.press("yes");
    let delete = Ask::In(chat, Box::new(Ask::Delete("m10".into())));
    assert_eq!(app.asked_in(), [delete]);
    app.rt.update(|s, _| s.show(Sheet::Leave));
    app.rt.update(|s, _| s.go_to(&"!dora:example.org".into()));
    app.wait(0.4);
    assert!(app.rt.state.sheet.is_none());
    assert!(app.rt.find("yes").is_none());
    // One that is about nothing in particular stays.
    app.rt.update(|s, _| s.show(Sheet::Settings));
    app.rt.update(|s, _| s.close());
    assert!(app.rt.state.sheet == Some(Sheet::Settings));
}

#[test]
fn a_backup_of_another_device_is_not_replaced_without_asking() {
    let mut app = App::wide();
    let question = |app: &mut App, there| {
        app.change(|view| view.safety.other_backup = there);
        app.wait(0.4);
        app.asked_in();
    };
    question(&mut app, Some("7".into()));
    app.press("keep-backup");
    assert_eq!(app.asked_in(), [Ask::KeepBackup]);
    app.key(Key::Escape);
    assert_eq!(app.asked_in(), [Ask::KeepBackup]);
    app.press("replace");
    assert_eq!(app.asked_in(), [Ask::ReplaceBackup("7".into())]);
    question(&mut app, None);
    assert!(app.rt.find("replace").is_none());
}

#[test]
fn signing_out_asks_again_when_something_would_be_lost() {
    let mut app = App::wide();
    let out = |anyway, told| Ask::SignOut { anyway, told };
    app.change(|view| view.safety.backup = Backup::On);
    app.rt.update(|s, _| s.show(Sheet::SignOut));
    app.wait(0.4);
    app.asked_in();
    app.press("yes");
    assert_eq!(app.asked_in(), [out(false, Backup::On)]);
    assert!(app.rt.find("yes").is_none() && app.rt.find("anyway").is_none());
    for behind in 1..3 {
        app.change(|view| view.safety.behind = behind);
        app.wait(0.4);
        app.press("wait-again");
        assert_eq!(app.asked_in(), [out(false, Backup::On)]);
    }
    // It cannot be put away while it waits, nor is anything else begun.
    app.key(Key::Escape);
    app.rt.update(|s, _| s.show(Sheet::Settings));
    app.wait(0.4);
    assert!(app.rt.state.sheet == Some(Sheet::SignOut));
    app.change(|view| {
        view.safety.new_key = Some("EsTc Key1".into());
        view.safety.checking = Some(Checking {
            id: "1".into(),
            with: scenes::people()[1].clone(),
            own: false,
            step: CheckStep::Asked,
        });
    });
    app.calls_are(scenes::ringing());
    app.calls.take();
    assert!(app.rt.find("answer").is_none() && app.rt.find("check-start").is_none());
    app.rt.update(|s, _| s.ask_call(CallAsk::Join("!bjorn:example.org".into())));
    assert_eq!(app.calls.take(), []);
    app.asked_in();
    // It did not happen, so they are there again.
    app.change(|view| view.safety.behind = 3);
    app.wait(0.4);
    assert!(app.rt.find("answer").is_some());
    app.change(|view| (view.safety.new_key, view.safety.checking) = (None, None));
    app.calls_are(Calls::default());
    app.wait(0.4);
    app.press("anyway");
    assert_eq!(app.asked_in(), [out(true, Backup::On)]);

    // Without the backup that there was, it is another question. Also when that is only heard of
    // while the sheet is there.
    app.change(|view| view.safety.behind = 4);
    app.wait(0.4);
    assert!(app.rt.find("anyway").is_some());
    app.change(|view| view.safety.backup = Backup::Off);
    app.wait(0.4);
    assert!(app.rt.find("anyway").is_none());
    assert!(app.rt.find("wait-again").is_none());
    app.press("yes");
    assert_eq!(app.asked_in(), [out(false, Backup::Off)]);
}

#[test]
fn what_was_written_in_a_chat_that_is_gone_can_still_be_read() {
    let mut app = App::wide();
    let what = |chat: &str| Unsent {
        chat: chat.into(),
        text: Some("Wait for me".into()),
        reply: None,
        edit: None,
        files: vec![],
        pictures: vec![],
    };
    app.change(|view| view.unsent = Arc::new(vec![(1, what("!dora:example.org"))]));
    assert!(app.rt.find("unsent").is_none());
    app.change(|view| view.unsent = Arc::new(vec![(2, what("!gone:example.org"))]));
    assert!(app.rt.find("resend").is_none() && app.rt.find("copy-unsent").is_some());
    app.asked_in();
    app.press("let-be");
    assert_eq!(app.asked_in(), [Ask::Drop(2)]);
    // Before the list has come, every chat would seem to be gone.
    app.change(|view| (view.chats, view.line) = (Arc::default(), Line::Connecting));
    assert!(app.rt.find("unsent").is_none());
}

#[test]
fn only_faces_on_the_screen_are_fetched() {
    let mut view = scenes::view();
    let one = view.chats[1].clone();
    let many = (0..500).map(|i| Chat {
        id: format!("!{i}:example.org").as_str().into(),
        picture: Some(format!("face-{i}").as_str().into()),
        ..one.clone()
    });
    view.chats = Arc::new(many.collect());
    let mut app = App::new(view, (1080.0, 760.0));
    let faces = |app: &App| {
        let asks = app.asks.borrow();
        let faces =
            asks.iter().filter(|ask| matches!(ask, Ask::Fetch(id) if id.0.starts_with("face-")));
        faces.count()
    };
    let first = faces(&app);
    assert!((5..30).contains(&first), "{first}");
    app.rt.wheel(100.0, 400.0, -3000.0);
    app.wait(0.5);
    assert!((first + 5..60).contains(&faces(&app)), "{}", faces(&app));
}

#[test]
fn an_edit_outlives_its_line() {
    let mut app = App::wide();
    app.all_sent();
    let named = |view: &mut View, id: &str| {
        let open = Arc::make_mut(view.open.as_mut().unwrap());
        for row in Arc::make_mut(&mut open.lines) {
            if row.id == LineId::from("m14") {
                row.id = id.into();
                let What::Message(message) = &mut row.what else { unreachable!() };
                Arc::make_mut(message).event = Some("$lunch".into());
            }
        }
    };
    app.press("write");
    app.key(Key::Up);
    app.write(" and cake");
    // It was on its way when that was begun, and has a name now.
    app.change(|view| named(view, "m14"));
    let mut elsewhere = app.rt.state.view.clone();
    Arc::make_mut(elsewhere.open.as_mut().unwrap()).id = "!dora:example.org".into();
    let mut back = scenes::view();
    named(&mut back, "again-14");
    app.press("!dora:example.org");
    app.show(elsewhere);
    app.press("!summer house:example.org");
    app.show(back);
    app.asked();
    app.press("write");
    app.key(Key::Enter);
    let edit = Ask::Edit { line: "$lunch".into(), text: "I will bring lunch and cake".into() };
    assert_eq!(app.asked(), [edit]);
}

#[test]
fn whoever_signs_in_next_finds_nothing_of_the_last_one() {
    let mut app = App::wide();
    app.press("write");
    app.write("a secret");
    app.press("find-chat");
    app.write("choir");
    app.rt.update(|s, _| s.show_details(true));
    app.wait(0.2);
    let out = View { stage: Stage::SignedOut { busy: false, why: None }, ..View::default() };
    app.show(out);
    app.show(scenes::view());
    let s = &app.rt.state;
    assert_eq!((app.text(), &*s.filter.text), ("", ""));
    assert!(!s.details);
    app.asked();
    app.press("write");
    app.write("hello");
    app.key(Key::Enter);
    assert_eq!(app.asked(), [say("hello")]);
}

#[test]
fn a_tall_sheet_can_be_scrolled() {
    let mut app = App::new(scenes::view(), (360.0, 320.0));
    app.rt.update(|s, _| s.show_part(Part::Account));
    app.wait(0.4);
    let last = |app: &App| {
        let all = app.rt.elements();
        let button = all.iter().find(|e| e.key.as_deref() == Some("sign-out"));
        button.map(|e| e.rect[1] + e.rect[3])
    };
    assert!(last(&app).is_none_or(|bottom| bottom > 320.0));
    for _ in 0..40 {
        app.rt.wheel(180.0, 160.0, -120.0);
        app.wait(0.02);
    }
    app.wait(0.5);
    assert!(last(&app).unwrap() <= 320.0);
    app.press("sign-out");
    assert!(app.rt.state.sheet == Some(Sheet::SignOut));
}

#[test]
fn signing_in_needs_everything_and_forgets_the_password() {
    let out = View { stage: Stage::SignedOut { busy: false, why: None }, ..View::default() };
    let mut app = App::new(out, (900.0, 700.0));
    for (field, words) in [("server", "example.org"), ("name", "anna")] {
        app.press(field);
        app.write(words);
    }
    app.key(Key::Enter);
    assert_eq!(app.asked(), []);
    app.press("password");
    // Input methods are kept out of a password field: it takes plain keys.
    app.key(Key::Text("correct horse".into()));
    app.key(Key::Enter);
    let ask = Ask::SignIn {
        server: "example.org".into(),
        name: "anna".into(),
        password: "correct horse".into(),
    };
    assert!(app.asked() == [ask]);
    app.show(scenes::view());
    assert_eq!(app.rt.state.sign.password.text, "");
}

#[test]
fn ten_thousand_lines_draw_as_fast_as_ten() {
    let mut app = App::new(scenes::long(10_000), (1080.0, 760.0));
    assert!(app.rt.elements().len() < 1500, "only what is on the screen");
    let (x, y) = app.at("lines");
    let start = std::time::Instant::now();
    for _ in 0..120 {
        app.rt.wheel(x, y, 90.0);
        app.rt.frame(1.0 / 60.0);
    }
    let each = start.elapsed().as_secs_f64() * 1000.0 / 120.0;
    println!("{each:.2} ms a frame");
    // Far above what it takes, for slow and busy machines without optimization.
    assert!(each < 60.0, "{each} ms a frame");
}

fn draw_every_scene(size: (f32, f32)) {
    for (name, scene) in scenes::ALL {
        let mut window = Window::new(|_| ());
        scene(&mut window);
        let mut rt = Runtime::new(window, crate::view, size, Env::new(true, 1.0));
        for _ in 0..3 {
            rt.frame(1.0 / 60.0);
        }
        assert!(rt.elements().len() > 3, "{name}");
    }
}

#[test]
fn every_scene_draws_in_a_wide_window() {
    draw_every_scene((1080.0, 760.0));
}

#[test]
fn every_scene_draws_in_a_narrow_window() {
    draw_every_scene((360.0, 520.0));
}

#[test]
fn a_phone_keeps_clear_of_its_edges_and_has_room_for_fingers() {
    let mut app = App::new(scenes::view(), (390.0, 844.0));
    app.rt.set_touch_controls(true);
    app.rt.set_safe_area([59.0, 0.0, 34.0, 0.0]);
    app.wait(0.3);
    let rect = |app: &App, key: &str| {
        app.rt
            .elements()
            .iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("no {key}"))
            .rect
    };
    for key in ["back", "call", "video-call", "attach-trigger", "emoji-button", "send"] {
        let [_, y, w, h] = rect(&app, key);
        assert!(w > 43.5 && h > 43.5, "{key} is {w} by {h}");
        assert!(y >= 59.0 && y + h <= 844.0 - 34.0, "{key} is at {y}");
    }
    app.rt.set_keyboard_inset(300.0);
    app.wait(0.5);
    let [_, y, _, h] = rect(&app, "send");
    assert!(y + h <= 544.0, "over the keyboard");
}

#[test]
fn escape_closes_a_picture_that_has_not_come() {
    let mut app = App::wide();
    let sheet = Sheet::Picture { media: "house".into(), name: "house.jpg".into() };
    app.rt.update(|s, _| s.show(sheet));
    app.wait(0.4);
    app.key(Key::Escape);
    app.wait(0.4);
    assert!(app.rt.state.sheet.is_none());
}

#[test]
fn a_spoilt_picture_is_fetched_once_more() {
    let house = scenes::view().media[&MediaId::from("house")].clone();
    let with = |media: Media| {
        let mut view = scenes::view();
        view.media = Arc::new([(MediaId::from("house"), media)].into());
        view
    };
    let spoilt = with(Media::Ready(vec![1, 2, 3].into()));
    let mut app = App::new(spoilt.clone(), (1080.0, 760.0));
    let shown = |app: &App| app.rt.state.pictures.shown(&"house".into()).is_some();
    // It is decoded beside everything else.
    let wait = |app: &mut App, what: &dyn Fn(&App) -> bool| {
        for _ in 0..100 {
            app.wait(0.05);
            if what(app) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("it does not happen");
    };
    app.rt.update(|s, _| {
        s.pictures.start(Arc::new(|| {}), &s.view.media);
        s.want(&"house".into());
    });
    wait(&mut app, &|app| app.rt.state.pictures.broken(&"house".into()));
    app.asks.take();
    app.rt.update(|s, _| s.fetch_again(&"house".into()));
    assert_eq!(app.asks.take(), [Ask::FetchAgain("house".into())]);
    // The same is not tried again.
    app.show(spoilt);
    assert!(!shown(&app));
    // It can be asked for also when the file itself has been let go of.
    app.change(|view| view.media = Arc::default());
    assert!(app.rt.state.pictures.broken(&"house".into()));
    app.wait(0.4);
    app.asks.take();
    app.rt.wheel(574.0, 400.0, 600.0);
    app.wait(0.4);
    app.press("fetch");
    assert_eq!(app.asks.take(), [Ask::FetchAgain("house".into())]);
    app.show(with(house));
    wait(&mut app, &shown);
}

#[test]
fn a_device_is_removed_only_with_the_password() {
    let mut app = App::wide();
    app.command(',');
    app.press("part-devices");
    app.press("remove-device-1");
    app.press("yes");
    assert!(!app.asks.borrow().iter().any(|ask| matches!(ask, Ask::RemoveDevice { .. })));
    app.press("password");
    app.key(Key::Text(" secret ".into()));
    app.press("yes");
    let asked =
        app.asks.borrow().iter().any(|ask| {
            *ask == Ask::RemoveDevice { device: "B".into(), password: " secret ".into() }
        });
    assert!(asked);
    // It is not left in any field.
    let form = &app.rt.state.form;
    assert!(![&form.name.text, &form.find.text].iter().any(|text| text.contains("secret")));
}

fn phone(size: (f32, f32), edges: [f32; 4]) -> App {
    let mut app = App::new(scenes::view(), size);
    app.rt.set_touch_controls(true);
    app.rt.set_safe_area(edges);
    app.wait(0.3);
    app
}

fn rect(app: &App, key: &str) -> [f32; 4] {
    let found = app.rt.elements().into_iter().find(|e| e.key.as_deref() == Some(key));
    found.unwrap_or_else(|| panic!("no {key}")).rect
}

#[test]
fn a_chat_opens_on_a_phone_without_its_keyboard() {
    let open = |app: &mut App| {
        let id = app.rt.state.picked.clone().unwrap();
        app.rt.update(|s, tx| s.pick(&id, tx));
        app.wait(0.3);
        app.write("Hi");
        app.text() == "Hi"
    };
    assert!(open(&mut App::wide()));
    assert!(!open(&mut phone((390.0, 844.0), [59.0, 0.0, 34.0, 0.0])));
}

#[test]
fn a_phones_top_bar_holds_large_letters() {
    let mut app = phone((390.0, 844.0), [59.0, 0.0, 34.0, 0.0]);
    let before = rect(&app, "chat-top")[3];
    app.rt.set_system_text_scale(2.0);
    app.wait(0.3);
    let (bar, who) = (rect(&app, "chat-top"), rect(&app, "who"));
    assert!(bar[3] > before);
    assert!(who[1] >= 59.0 && who[1] + who[3] <= bar[1] + bar[3], "{who:?} in {bar:?}");
}

#[test]
fn the_list_keeps_clear_of_a_phones_camera() {
    let app = phone((844.0, 390.0), [0.0, 62.0, 21.0, 62.0]);
    for key in ["row", "me", "find-chat"] {
        let [x, _, w, _] = rect(&app, key);
        assert!(x >= 62.0 && x + w <= 62.0 + 304.0, "{key} is at {x}, {w} wide");
    }
}

#[test]
fn a_phone_has_its_own_ways_to_choose_in_a_call() {
    let mut app = phone((390.0, 844.0), [59.0, 0.0, 34.0, 0.0]);
    let id = app.rt.state.picked.clone().unwrap();
    app.calls_are(in_call(&id));
    assert_eq!(app.calls.take(), [CallAsk::FindDevices]);
    assert!(app.rt.find("loud").is_none() && app.rt.find("camera-turn").is_none());

    let two = |a: &str, b: &str| Devices {
        all: [a, b].map(|id| Device { id: id.into(), name: id.into() }).to_vec(),
        chosen: None,
    };
    let mut calls = in_call(&id);
    calls.current.as_mut().unwrap().camera = true;
    calls.devices = Arc::new(AllDevices {
        speakers: two("loud", "ear"),
        cameras: two("front", "back"),
        ..Default::default()
    });
    app.calls_are(calls.clone());
    for button in ["loud", "loud", "camera-turn"] {
        app.tap(button);
    }
    let used = |asked: Vec<CallAsk>| -> Vec<_> {
        let id = |ask| match ask {
            CallAsk::Use(kind, device) => (kind, device.map(|device| device.id.to_string())),
            ask => panic!("{ask:?}"),
        };
        asked.into_iter().map(id).collect()
    };
    let to = |id: &str| Some(id.to_string());
    assert_eq!(
        used(app.calls.take()),
        [
            (DeviceKind::Speaker, to("ear")),
            (DeviceKind::Speaker, to("loud")),
            (DeviceKind::Camera, to("back")),
        ]
    );
    // The next call does not begin with what is behind the phone.
    app.calls_are(Calls { current: None, ..app.rt.state.calls.clone() });
    assert_eq!(used(app.calls.take()), [(DeviceKind::Camera, None)]);
}

#[test]
fn what_stands_over_a_phone_keeps_clear_of_its_edges() {
    let edges = [59.0, 0.0, 34.0, 0.0];
    let mut app = phone((390.0, 700.0), edges);
    app.rt.set_system_text_scale(1.65);
    app.rt.update(|s, _| s.show(Sheet::Settings));
    app.wait(0.6);
    let [x, y, w, h] = rect(&app, "settings-dialog");
    assert!(x == 0.0 && y.abs() < 0.5 && (w, h) == (390.0, 700.0), "{y} {w} {h}");
    assert!(rect(&app, "sheet-close")[1] >= 59.0);
    // The question is under the thumb, as wide as the screen, and over the keyboard.
    app.rt.update(|s, _| s.show(Sheet::ChangePassword));
    for keyboard in [0.0, 300.0] {
        app.rt.set_keyboard_inset(keyboard);
        app.wait(0.6);
        let [x, y, w, h] = rect(&app, "password-sheet-dialog");
        assert!(x == 0.0 && w == 390.0 && y >= 59.0, "{x} {y} {w} {h}");
        assert!((y + h - 700.0).abs() < 0.5, "{y} {h}");
        let [_, y, _, h] = rect(&app, "body");
        assert!(y + h <= 700.5);
        if keyboard == 0.0 {
            let [x, y, w, h] = rect(&app, "cancel");
            assert!(x == 16.0 && w == 390.0 - 32.0, "{x} {w}");
            assert!(y + h <= 700.0 - 34.0, "{y} {h}");
        }
    }
}

#[test]
fn what_is_opened_from_the_settings_leads_back_to_them() {
    for mut app in [App::wide(), phone((390.0, 844.0), [59.0, 0.0, 34.0, 0.0])] {
        app.rt.update(|s, _| s.show(Sheet::Settings));
        app.rt.update(|s, _| s.show(Sheet::ChangePassword));
        app.wait(0.6);
        app.rt.update(|s, _| s.form.name = rune::TextEdit::new("secret"));
        app.press("cancel");
        assert!(app.rt.state.sheet == Some(Sheet::Settings));
        assert!(app.rt.state.form.name.text != "secret");
        app.press("sheet-close");
        assert!(app.rt.state.sheet.is_none());
        // By itself it leads nowhere.
        app.rt.update(|s, _| s.show(Sheet::ChangePassword));
        app.wait(0.6);
        app.press("cancel");
        assert!(app.rt.state.sheet.is_none());
    }
}

#[test]
fn what_makes_a_group_is_over_a_phones_keyboard() {
    let (height, keyboard) = (874.0, 328.0);
    let mut app = phone((402.0, height), [62.0, 0.0, 34.0, 0.0]);
    app.rt.update(|s, _| s.show(Sheet::NewChat { group: true }));
    for people in [0, 1, 7] {
        app.rt.update(|s, _| {
            let all = scenes::people();
            s.form.who = all.into_iter().take(people).collect();
        });
        for low in [34.0, keyboard] {
            app.rt.set_keyboard_inset(if low == keyboard { keyboard } else { 0.0 });
            app.wait(0.6);
            let [_, y, _, h] = rect(&app, "create-group");
            assert!(y + h <= height - low && y + h > height - low - 30.0, "{people}: {y} {h}");
            let [_, top, _, tall] = rect(&app, "body");
            assert!(top + tall <= y && tall > 150.0, "{people}: {top} {tall}");
        }
    }
}

#[test]
fn every_part_of_the_settings_is_a_page_where_there_is_no_room() {
    let narrow = App::new(scenes::view(), (560.0, 700.0));
    for (mut app, touch) in [(narrow, false), (phone((402.0, 874.0), [62.0, 0.0, 34.0, 0.0]), true)]
    {
        app.change(|view| {
            view.safety.device = spjallapp_model::Device::Trusted;
            view.safety.backup = Backup::Off;
        });
        app.rt.update(|s, _| s.set_needs(scenes::needs([May::Yes; 3]), false));
        app.rt.update(|s, _| s.open_settings());
        app.wait(0.6);
        let go = |app: &mut App, key: &str| if touch { app.touch(key) } else { app.press(key) };
        let parts = [
            ("part-account", "sign-out"),
            ("part-chats", "theme"),
            ("part-notices", "notice-words"),
            ("part-about", "version"),
            ("part-privacy", "make-key"),
            ("part-devices", "remove-device-1"),
            ("part-calls", "permissions"),
        ];
        for (part, inside) in parts {
            if touch && part == "part-calls" {
                assert!(app.rt.find(part).is_none() && app.rt.find("permissions").is_some());
                continue;
            }
            assert!(app.rt.find(inside).is_none(), "{inside}");
            go(&mut app, part);
            app.wait(0.6);
            assert!(app.rt.find(inside).is_some(), "{inside}");
            if part == "part-chats" {
                app.key(Key::Escape);
            } else {
                go(&mut app, "page-back");
            }
            app.wait(0.6);
            assert!(app.rt.state.sheet == Some(Sheet::Settings));
        }
        // What was opened from a part leads back to it.
        go(&mut app, "part-account");
        app.wait(0.6);
        go(&mut app, "change-password");
        app.wait(0.6);
        go(&mut app, "cancel");
        app.wait(0.6);
        assert!(app.rt.state.in_part && app.rt.find("sign-out").is_some());
        go(&mut app, "page-back");
        go(&mut app, "sheet-close");
        app.wait(0.6);
        assert!(app.rt.state.sheet.is_none());
        // The next time it begins with the list.
        app.rt.update(|s, _| s.open_settings());
        assert!(!app.rt.state.in_part);
    }
}

#[test]
fn no_keyboard_comes_with_the_settings_on_a_phone() {
    let mut app = phone((402.0, 874.0), [62.0, 0.0, 34.0, 0.0]);
    let writes = |app: &App| {
        let all = app.rt.elements();
        all.into_iter().any(|e| e.focused && e.role == "textbox")
    };
    app.rt.update(|s, _| s.show_part(Part::Account));
    app.wait(0.6);
    for back in ["cancel", "yes"] {
        app.touch("change-password");
        app.rt.set_keyboard_inset(328.0);
        app.wait(0.6);
        assert!(writes(&app));
        app.key(Key::Text("old".into()));
        if back == "yes" {
            app.touch("new-password");
            app.key(Key::Text("new".into()));
        }
        // What is behind does not show it.
        let behind = &app.rt.state.form.me.text;
        assert!(!behind.is_empty() && !behind.contains("old"), "{behind}");
        app.touch(back);
        app.wait(0.6);
        assert!(app.rt.state.sheet == Some(Sheet::Settings));
        assert!(!writes(&app), "{back}");
        app.rt.set_keyboard_inset(0.0);
        app.wait(0.6);
    }
}

#[test]
fn only_a_copy_that_updates_itself_offers_to_look() {
    let mut app = App::wide();
    app.rt.update(|s, _| s.show_part(Part::About));
    assert!(!app.rt.state.updates_itself());
    app.wait(0.6);
    assert!(app.rt.find("check-updates").is_none());
    let looked = Rc::new(RefCell::new(0));
    let to = looked.clone();
    app.rt.update(|s, _| {
        *s = std::mem::replace(s, Window::new(|_| ())).on_update(move || *to.borrow_mut() += 1);
    });
    app.wait(0.6);
    app.press("check-updates");
    assert_eq!(*looked.borrow(), 1);
}

#[test]
fn the_recovery_key_is_told_of_before_it_is_drawn() {
    let told = Rc::new(RefCell::new(vec![]));
    let to = told.clone();
    let mut window = Window::new(|_| ()).on_secret(move |shown| to.borrow_mut().push(shown));
    let mut view = scenes::view();
    window.set_view(view.clone());
    view.safety.new_key = Some("EsTc 5rr7".into());
    window.set_view(view.clone());
    window.set_view(view.clone());
    // Also when somebody signs out while it is shown.
    view.stage = Stage::SignedOut { busy: false, why: None };
    view.safety.new_key = None;
    window.set_view(view);
    assert_eq!(told.take(), [true, false]);
    // One that is typed is worth as much.
    window.set_view(scenes::view());
    window.show(Sheet::EnterKey);
    window.hide();
    assert_eq!(told.take(), [true, false]);
}

#[test]
fn what_the_system_asks_about_is_shown_once_and_can_be_skipped() {
    let asks = Rc::new(RefCell::new(vec![]));
    let mut app = App::wide();
    let to = asks.clone();
    app.rt.update(|s, _| {
        let window = std::mem::replace(s, Window::new(|_| ()));
        *s = window.on_allow(move |ask| to.borrow_mut().push(ask));
    });
    let some = scenes::needs([May::Unasked, May::Yes, May::No]);
    // Not over the sign-in: the person has other things to do there.
    let ready = app.rt.state.view.clone();
    app.show(View::default());
    app.rt.update(|s, _| s.set_needs(some.clone(), true));
    app.wait(0.3);
    assert!(app.rt.find("go-on").is_none());
    app.show(ready);
    app.press("need-microphone-allow");
    app.press("need-notices-settings");
    assert!(app.rt.find("need-camera-allow").is_none() && app.rt.find("need-camera").is_some());
    let asked = asks.take();
    assert!(asked.contains(&AllowAsk::Allow(Need::Microphone)), "{asked:?}");
    assert!(asked.contains(&AllowAsk::Settings(Need::Notices)), "{asked:?}");
    app.press("go-on");
    assert!(app.rt.find("go-on").is_none());
    assert_eq!(asks.take(), [AllowAsk::Seen]);
    // What is new later does not open it again.
    app.rt.update(|s, _| s.set_needs(some, false));
    app.wait(0.3);
    assert!(app.rt.find("go-on").is_none());
    app.rt.update(|s, _| s.show_part(Part::Calls));
    app.wait(0.5);
    app.press("permissions");
    assert!(app.rt.find("need-microphone-allow").is_some());
}

#[test]
fn it_waits_until_a_call_is_over() {
    let mut app = App::wide();
    app.calls_are(scenes::by_link());
    app.rt.update(|s, _| s.set_needs(scenes::needs([May::Yes; 3]), true));
    app.wait(0.3);
    assert!(app.rt.find("go-on").is_none());
    app.calls_are(Calls::default());
    assert!(app.rt.find("go-on").is_some());
}

#[test]
fn a_call_on_a_phone_takes_the_whole_screen_and_then_only_the_picture() {
    let mut app = phone((874.0, 402.0), [0.0, 62.0, 20.0, 62.0]);
    app.calls_are(scenes::call(true));
    assert!(app.rt.find("list").is_some());
    app.tap("call-full-screen");
    for gone in ["list", "chat-top"] {
        assert!(app.rt.find(gone).is_none(), "{gone}");
    }
    // Clear of the camera and the corners, with everything there is.
    let [x, _, w, _] = rect(&app, "call-panel");
    assert!(x >= 62.0 && x + w <= 874.0 - 62.0);
    assert!(app.rt.find("microphone").is_some() && app.rt.state.looks_at().is_none());
    app.tap("tile screen");
    assert_eq!(rect(&app, "call-bare"), [0.0, 0.0, 874.0, 402.0]);
    assert!(app.rt.find("microphone").is_none());
    app.tap("call-bare");
    assert!(app.rt.find("microphone").is_some());
    // Somebody else, large.
    let id = app.rt.state.calls.current.as_ref().unwrap().tiles[0].id.clone();
    let key = format!("tile {id}");
    let small = rect(&app, &key)[2];
    app.tap(&key);
    assert!(rect(&app, &key)[2] > small * 2.0 && app.rt.find("microphone").is_some());
    app.tap("call-full-screen");
    // There is no room for the chat beside it.
    assert!(app.rt.find("list").is_some() && app.rt.find("write").is_none());
    assert!(app.rt.state.looks_at().is_none());
    // Pressed outside of it, a picture becomes large.
    app.tap("tile screen");
    assert!(app.rt.find("list").is_none() && app.rt.find("microphone").is_some());
    app.calls_are(Calls::default());
    assert!(app.rt.find("list").is_some() && app.rt.state.full.is_none());
}

#[test]
fn escape_leaves_the_full_screen() {
    let mut app = App::wide();
    app.calls_are(scenes::call(true));
    app.press("full screen");
    assert!(app.rt.find("list").is_none());
    app.rt.update(|s, tx| assert!(s.key(&KeyEvent::from(Key::Escape), tx)));
    app.wait(0.3);
    assert!(app.rt.find("list").is_some());
}

#[test]
fn a_video_goes_into_a_window_of_its_own_and_comes_back() {
    let mut app = App::wide();
    let windows = Rc::new(RefCell::new(0));
    let there = windows.clone();
    app.rt.update(|s, _| s.on_windows = Box::new(move |all| *there.borrow_mut() = all.len()));
    app.calls_are(scenes::call(true));
    app.press("call-size");
    let large = rect(&app, "tile screen")[2];
    app.press("own-window screen");
    assert!(app.rt.state.is_out("screen") && *windows.borrow() == 1);
    // The others get the room.
    assert!(rect(&app, "tile screen")[2] < large);
    assert!(app.rt.find("own-window screen").is_none());
    app.press("take-in screen");
    assert!(!app.rt.state.is_out("screen") && *windows.borrow() == 0);
    app.press("own-window screen");
    // No longer shared.
    app.calls_are(scenes::call(false));
    assert!(app.rt.state.out.is_empty() && *windows.borrow() == 0);
}

#[test]
fn a_window_of_its_own_shows_the_video() {
    let mut window = Window::new(|_| ());
    window.set_view(scenes::view());
    window.set_calls(scenes::call(true));
    let view = crate::full::video_window;
    let mut rt = Runtime::new(window, view, (320.0, 200.0), Env::new(false, 1.0));
    rt.set_window_key(Some("video screen"));
    rt.update(|_, _| ());
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.surfaces().len(), 1);
}

#[test]
fn a_new_device_is_asked_about_once_and_calls_ask_again() {
    let mut app = App::new(scenes::unconfirmed(false), (402.0, 874.0));
    assert!(app.rt.state.sheet == Some(Sheet::Confirm));
    assert!(app.asked().contains(&Ask::MyDevices));
    // The ways that there are.
    for key in ["by-key", "by-device", "by-password"] {
        app.at(key);
    }
    app.press("sheet-close");
    app.change(|view| view.trouble = Some("Something else".into()));
    assert!(app.rt.state.sheet.is_none());

    let bjorn = ChatId::from("!bjorn:example.org");
    for ask in [
        CallAsk::Start { chat: bjorn.clone(), video: true },
        CallAsk::Join(bjorn.clone()),
        CallAsk::Answer { chat: bjorn.clone(), event: "$call".into() },
    ] {
        app.rt.update(|s, _| s.ask_call(ask));
        assert!(app.rt.state.sheet == Some(Sheet::Confirm));
        app.rt.update(|s, _| s.hide());
    }
    assert!(app.calls.borrow().is_empty());

    app.press("confirm");
    app.press("by-device");
    assert!(app.asked().contains(&Ask::CheckMyDevice));
    app.press("confirm");
    app.press("by-key");
    assert!(app.rt.state.sheet == Some(Sheet::EnterKey));
    app.press("cancel");

    // What was done elsewhere needs nothing here.
    app.press("confirm");
    app.change(|view| view.safety.device = spjallapp_model::Device::Trusted);
    assert!(app.rt.state.sheet.is_none());
    assert!(app.rt.find("unconfirmed").is_none());
    app.rt.update(|s, _| s.ask_call(CallAsk::Join(bjorn.clone())));
    assert_eq!(app.calls.take(), [CallAsk::Join(bjorn)]);
}

#[test]
fn an_only_device_is_confirmed_with_the_password() {
    let mut app = App::new(scenes::unconfirmed(true), (402.0, 874.0));
    app.press("yes");
    assert!(app.rt.state.sheet == Some(Sheet::Confirm));
    app.press("password");
    app.key(Key::Text("secret".into()));
    app.press("yes");
    assert!(app.asked().contains(&Ask::StartOver { password: "secret".into() }));
    assert!(app.rt.state.sheet.is_none() && app.rt.state.form.name.text.is_empty());

    // Until the devices are known, nobody is led to starting over.
    let mut view = scenes::unconfirmed(true);
    view.safety.devices = Arc::default();
    let app = App::new(view, (402.0, 874.0));
    assert!(app.rt.find("password").is_none() && app.rt.find("by-password").is_none());
}

#[test]
fn whoever_has_changed_is_accepted_before_they_are_called() {
    let mut app = App::wide();
    app.change(|view| {
        let open = Arc::make_mut(view.open.as_mut().unwrap());
        open.members[1].trust = Trust::Changed;
    });
    let open = app.rt.state.view.open.clone().unwrap();
    app.rt.update(|s, _| s.ask_call(CallAsk::Start { chat: open.id.clone(), video: false }));
    app.wait(0.4);
    assert!(app.calls.borrow().is_empty());
    app.press("yes");
    assert!(app.asked().contains(&Ask::AcceptChange(open.members[1].person.id.clone())));
}

#[test]
fn locked_messages_that_say_the_same_are_one_line() {
    let mut view = scenes::long(200);
    let open = Arc::make_mut(view.open.as_mut().unwrap());
    for row in &mut Arc::make_mut(&mut open.lines)[..199] {
        if let What::Message(message) = &mut row.what {
            Arc::make_mut(message).body = Body::Locked("No key".into());
        }
    }
    let mut app = App::new(view, (1080.0, 760.0));
    app.wait(0.5);
    app.at("locked");
    app.at("bubble");
    // They take no room, and that is no reason to fetch all there is.
    assert!(
        !app.asks.borrow().iter().any(|ask| matches!(ask, Ask::In(_, ask) if **ask == Ask::Older))
    );
}

#[test]
fn chats_at_the_top_come_first_and_archived_ones_are_elsewhere() {
    let mut app = App::new(scenes::everything(), (1080.0, 760.0));
    let row = |app: &App, id: &str| app.rt.find(id).map(|(_, y)| y);
    let chats = app.rt.state.view.chats.clone();
    let (first, pinned, archived) = (&*chats[1].id.0, &*chats[4].id.0, &*chats[5].id.0);
    assert!(row(&app, pinned).unwrap() < row(&app, first).unwrap());
    assert!(row(&app, archived).is_none());
    app.press("archived");
    assert!(row(&app, archived).is_some() && row(&app, first).is_none());
    app.press("archived-back");
    assert!(row(&app, archived).is_none());
    // Whoever looks for it finds it.
    app.press("find-chat");
    app.write(&chats[5].name);
    app.wait(0.4);
    assert!(row(&app, archived).is_some());
}

#[test]
fn a_chat_is_pinned_archived_and_muted_from_its_menu() {
    let mut app = App::new(scenes::everything(), (1080.0, 760.0));
    let chat = app.rt.state.view.chats[1].id.clone();
    let (x, y) = app.at(&chat.0);
    for (key, ask) in [
        ("chat-pin", Ask::Pin(chat.clone(), true)),
        ("chat-archive", Ask::Archive(chat.clone(), true)),
    ] {
        app.rt.secondary_down(x, y);
        app.rt.secondary_up(x, y);
        app.wait(0.4);
        app.asks.take();
        app.press(key);
        assert_eq!(app.asks.take(), [ask]);
        assert!(app.rt.state.chat_menu.is_none());
    }
    app.rt.secondary_down(x, y);
    app.rt.secondary_up(x, y);
    app.wait(0.4);
    app.press("chat-mute");
    app.press("mute-hour");
    let asks = app.asks.take();
    let until = asks.iter().find_map(|ask| match ask {
        Ask::Mute(id, Mute::Until(at)) if *id == chat => Some(*at),
        _ => None,
    });
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap();
    let left = until.expect("it is quiet for a while") as i64 - now.as_millis() as i64;
    assert!((3_590_000..=3_600_000).contains(&left), "{left}");
    assert!(app.rt.state.sheet.is_none());
}

fn menu_of(app: &mut App, line: &str) {
    app.rt.update(|s, _| s.menu = Some(crate::window::LineMenu { line: line.into(), at: None }));
    app.wait(0.4);
}

#[test]
fn a_message_goes_on_to_the_chats_that_were_chosen() {
    let mut app = App::new(scenes::everything(), (1080.0, 760.0));
    menu_of(&mut app, "m11");
    app.press("menu-forward");
    app.press("yes");
    assert!(app.rt.state.sheet.is_some(), "nowhere to send it yet");
    let to = app.rt.state.view.chats[2].id.clone();
    app.press(&format!("to {to}"));
    app.press("yes");
    assert!(app.asked().contains(&Ask::Forward { line: "m11".into(), to: vec![to] }));
    assert!(app.rt.state.sheet.is_none());
}

#[test]
fn a_message_is_starred_pinned_and_reported() {
    let mut app = App::new(scenes::everything(), (1080.0, 760.0));
    let chat = app.rt.state.view.open.as_ref().unwrap().id.clone();
    menu_of(&mut app, "m11");
    app.press("menu-star");
    app.press_menu("m11", "menu-pin");
    let asks = app.asked();
    assert!(asks.contains(&Ask::Star { chat, message: "$m11".into(), on: false }));
    assert!(asks.contains(&Ask::PinMessage { message: "$m11".into(), on: true }));
    app.press_menu("m11", "menu-report");
    app.press("why");
    app.write("He asks for money");
    app.press("yes");
    let who = scenes::people()[1].clone();
    let report = Ask::Report {
        who: who.id.clone(),
        message: Some("$m11".into()),
        why: "He asks for money".into(),
    };
    assert!(app.asked().contains(&report));
    assert!(app.rt.state.sheet.is_none());
    // Only once the server has it.
    app.change(|view| view.reported += 1);
    app.press("block");
    app.press("yes");
    assert!(app.asked().contains(&Ask::Block(who.id, true)));
}

#[test]
fn nobody_writes_to_somebody_who_is_blocked() {
    let mut view = scenes::private();
    let bjorn = scenes::people()[1].clone();
    view.blocked = Arc::new(vec![bjorn.clone()]);
    let mut app = App::new(view, (1080.0, 760.0));
    assert!(app.rt.find("write").is_none());
    app.press("unblock");
    assert!(app.asked().contains(&Ask::Block(bjorn.id, false)));
    app.change(|view| view.blocked = Arc::default());
    assert!(app.rt.find("write").is_some());
}

#[test]
fn a_name_is_chosen_after_an_at() {
    let mut app = App::new(scenes::everything(), (1080.0, 760.0));
    app.press("write");
    app.write("Hi @d");
    app.wait(0.2);
    assert!(app.rt.find("mentions").is_some());
    app.key(Key::Enter);
    assert_eq!(app.text(), "Hi @Dora ");
    assert!(app.rt.find("mentions").is_none());
    assert!(!app.asked().iter().any(|ask| matches!(ask, Ask::Say { .. })), "it was not sent");
    app.write("@");
    app.wait(0.2);
    app.key(Key::Escape);
    app.wait(0.2);
    assert!(app.rt.find("mentions").is_none());
    app.key(Key::Enter);
    assert!(app.asked().iter().any(|ask| matches!(ask, Ask::Say { .. })));
}

#[test]
fn missed_calls_are_counted_until_they_are_looked_at() {
    let mut view = scenes::everything();
    for member in &mut Arc::make_mut(view.open.as_mut().unwrap()).members {
        member.trust = Trust::Checked;
    }
    let mut app = App::new(view, (1080.0, 760.0));
    app.press("calls");
    assert!(app.asked().contains(&Ask::CallsSeen));
    app.press("call-again");
    assert!(matches!(app.calls.take()[..], [CallAsk::Start { video: false, .. }]));
    assert!(app.rt.state.sheet.is_none());
}

#[test]
fn a_group_is_changed_by_whoever_may() {
    let mut app = App::new(scenes::everything(), (1280.0, 760.0));
    app.press("details-button");
    app.press("rename");
    app.press("new-about");
    app.command_a();
    app.write("Red it is");
    app.press("yes");
    let asks = app.asked();
    assert!(asks.contains(&Ask::Describe("Red it is".into())));
    assert!(!asks.iter().any(|ask| matches!(ask, Ask::Rename(_))), "the name is the same");
    let dora = scenes::people()[2].id.clone();
    app.press(&format!("member-{dora}-trigger"));
    app.press("member-admin");
    let admin = app.asked().into_iter().find(|ask| matches!(ask, Ask::Admin(..)));
    assert_eq!(admin, Some(Ask::Admin(dora, true)));
    // Whoever may do nothing of it has no button for it.
    app.change(|view| Arc::make_mut(view.open.as_mut().unwrap()).may = Default::default());
    assert!(app.rt.find("rename").is_none());
}

#[test]
fn a_photo_of_a_chat_leads_back_to_all_of_them() {
    let mut app = App::new(scenes::everything(), (1080.0, 760.0));
    app.rt.update(|s, _| s.show(Sheet::Shared));
    app.wait(0.4);
    app.press("house");
    assert!(matches!(app.rt.state.sheet, Some(Sheet::Picture { .. })));
    app.key(Key::Escape);
    app.wait(0.4);
    assert!(app.rt.state.sheet == Some(Sheet::Shared));
    app.press("tab-links");
    app.press("show");
    assert!(app.rt.state.sheet.is_none());
    assert!(app.asked().iter().any(|ask| matches!(ask, Ask::Reach { .. })));
}

#[test]
fn an_account_is_deleted_only_with_the_password() {
    let mut app = App::wide();
    app.rt.update(|s, _| s.show_part(Part::Account));
    app.wait(0.6);
    app.press("delete-account");
    app.press("yes");
    assert!(!app.asked().iter().any(|ask| matches!(ask, Ask::DeleteAccount { .. })));
    app.press("password");
    app.key(Key::Text("secret".into()));
    app.press("yes");
    assert!(app.asked().contains(&Ask::DeleteAccount { password: "secret".into() }));
}

#[test]
fn a_locked_app_shows_and_says_nothing() {
    let asked = Rc::new(RefCell::new(0));
    let mut app = App::wide();
    let to = asked.clone();
    app.rt.update(|s, _| {
        *s = std::mem::replace(s, Window::new(|_| ())).on_lock(
            Some(std::time::Duration::from_secs(60)),
            |_| true,
            move || *to.borrow_mut() += 1,
        );
    });
    app.wait(0.4);
    assert_eq!(*asked.borrow(), 1);
    assert!(app.rt.find("list").is_none() && app.rt.find("chat").is_none());
    assert!(app.rt.state.looks_at().is_none());
    let comma = KeyEvent { key: Key::Command(','), mods: Mods { cmd: true, ..Mods::default() } };
    app.rt.update(|s, tx| assert!(!s.key(&comma, tx)));
    app.rt.update(|s, _| s.knows_me(false));
    app.wait(0.4);
    assert!(app.rt.find("list").is_none());
    app.press("unlock");
    assert_eq!(*asked.borrow(), 2);
    app.rt.update(|s, _| s.knows_me(true));
    app.wait(0.4);
    assert!(app.rt.find("list").is_some());
}

#[test]
fn a_computer_that_asks_nobody_opens_with_its_password() {
    let typed = Rc::new(RefCell::new(vec![]));
    let kept = Rc::new(RefCell::new(None));
    let mut app = App::wide();
    let (to, keeps) = (typed.clone(), kept.clone());
    let after = Some(std::time::Duration::from_secs(60));
    app.rt.update(|s, _| {
        *s = std::mem::replace(s, Window::new(|_| ())).on_lock_by_password(
            None,
            move |after| {
                *keeps.borrow_mut() = after;
                true
            },
            move |password| to.borrow_mut().push(password),
        );
        s.set_view(scenes::view());
        s.show(Sheet::Settings);
        s.lock_after(after);
    });
    app.wait(0.4);
    // Nobody turns it on who cannot open it again.
    app.press("lock-password");
    app.key(Key::Text("wrong".into()));
    app.press("yes");
    app.rt.update(|s, _| s.knows_me(false));
    app.wait(0.4);
    assert!(app.rt.find("lock-wrong").is_some() && kept.borrow().is_none());
    app.key(Key::Text(" right ".into()));
    app.press("yes");
    app.rt.update(|s, _| s.knows_me(true));
    app.wait(0.4);
    assert_eq!(*typed.borrow(), ["wrong", " right "]);
    assert_eq!(*kept.borrow(), after);
    assert!(app.rt.state.sheet == Some(Sheet::Settings));

    app.rt.update(|s, _| {
        s.lock_after(Some(std::time::Duration::ZERO));
        s.became_active(false);
        s.became_active(true);
    });
    app.wait(0.4);
    assert!(app.rt.find("list").is_none());
    // It waits for what is typed, also without a press in the field.
    app.key(Key::Text("right".into()));
    app.press("unlock");
    assert_eq!(typed.borrow().last().unwrap(), "right");
    app.rt.update(|s, _| s.knows_me(true));
    app.wait(0.4);
    assert!(app.rt.find("list").is_some());
}

#[test]
fn a_new_version_comes_up_by_itself_but_over_nothing() {
    use crate::Newer;
    let there = || Newer::There { name: "2.0.0 (20)".into(), notes: "Better.".into() };
    let put = Rc::new(RefCell::new(0));
    let to = put.clone();
    let mut app = App::wide();
    app.rt.update(|s, _| {
        *s = std::mem::replace(s, Window::new(|_| ())).on_newer(move || *to.borrow_mut() += 1);
        s.show(Sheet::Settings);
        s.newer_is(there());
        assert!(s.sheet == Some(Sheet::Settings));
        s.hide();
        s.newer_is(there());
        assert!(s.sheet == Some(Sheet::Newer));
    });
    app.wait(0.4);
    app.press("yes");
    assert_eq!(*put.borrow(), 1);
    app.rt.update(|s, _| s.newer_is(Newer::Coming(40)));
    app.wait(0.2);
    assert!(says(&mut app).iter().any(|words| words.contains("40 %")));
    app.rt.update(|s, _| assert!(s.newer_is_there() && s.sheet.is_none()));
    // Who went on with something else is not cut short.
    app.rt.update(|s, _| assert!(!s.newer_is_there()));
    // Nor does it come up behind the lock, but when that is open.
    app.rt.update(|s, _| {
        let lock = Some(std::time::Duration::ZERO);
        *s = std::mem::replace(s, Window::new(|_| ())).on_lock(lock, |_| true, || ());
        assert!(s.is_locked());
        s.newer_is(there());
        assert!(s.sheet.is_none());
        s.unlock();
        s.knows_me(false);
        assert!(s.sheet.is_none());
        s.unlock();
        s.knows_me(true);
        assert!(s.sheet == Some(Sheet::Newer));
    });
}

#[test]
fn a_phone_is_asked_where_the_photo_is() {
    let mut app = phone((402.0, 874.0), [62.0, 0.0, 34.0, 0.0]);
    let opened = Rc::new(RefCell::new(0));
    let to = opened.clone();
    app.rt.update(|s, _| {
        *s = std::mem::replace(s, Window::new(|_| ()))
            .with_photos(Some(Box::new(move || *to.borrow_mut() += 1)));
        s.set_view(scenes::view());
    });
    app.wait(0.6);
    app.touch("attach-trigger");
    app.touch("attach-camera");
    assert_eq!(*opened.borrow(), 1);
    app.rt.update(|s, _| s.took("/tmp/photo.jpg".into()));
    app.wait(0.2);
    assert_eq!(app.rt.state.draft().files, [std::path::PathBuf::from("/tmp/photo.jpg")]);
}

#[test]
fn what_a_notice_may_say_is_chosen() {
    use crate::window::Notices;
    let told = Rc::new(RefCell::new(vec![]));
    let to = told.clone();
    let mut app = App::wide();
    app.rt.update(|s, _| {
        *s = std::mem::replace(s, Window::new(|_| ())).on_notices(Notices::default(), move |now| {
            to.borrow_mut().push(now);
            true
        });
        s.show_part(Part::Notices);
    });
    app.wait(0.6);
    app.press("notice-words");
    app.press("notice-sound");
    let quiet = Notices { words: false, sound: true };
    assert_eq!(*told.borrow(), [quiet, Notices { words: false, sound: false }]);
}

#[test]
fn several_pictures_are_shown_together() {
    let mut app = App::new(scenes::albums(), (1080.0, 2000.0));
    assert!(app.rt.find("album-0").is_some());
    let shown = |app: &App| match &app.rt.state.sheet {
        Some(Sheet::Picture { media, .. }) => media.0.to_string(),
        _ => panic!("no picture is shown"),
    };
    // The last of six leads to all of them, and those lead back to it.
    app.press("album-all");
    assert!(app.rt.state.sheet == Some(Sheet::Album("a3".into())));
    app.press("one-4");
    assert_eq!(shown(&app), "p10");
    assert!(app.rt.find("previous").is_some());
    app.key(Key::Right);
    app.wait(0.4);
    assert_eq!(shown(&app), "p11");
    assert!(app.rt.find("next").is_none());
    app.key(Key::Right);
    assert_eq!(shown(&app), "p11");
    app.press("previous");
    assert_eq!(shown(&app), "p10");
    app.press("previous");
    assert_eq!(shown(&app), "p9");
    app.key(Key::Escape);
    app.wait(0.4);
    assert!(app.rt.state.sheet == Some(Sheet::Album("a3".into())));
    app.key(Key::Escape);
    app.wait(0.4);
    assert!(app.rt.state.sheet.is_none());
    // One that was opened in the chat leads back to the chat.
    app.rt.update(|s, _| s.show(Sheet::Picture { media: "p0".into(), name: "0.jpg".into() }));
    app.wait(0.4);
    app.press("next");
    assert_eq!(shown(&app), "p1");
    app.key(Key::Escape);
    assert!(app.rt.state.sheet.is_none());
}

#[test]
fn pasted_and_chosen_pictures_go_together() {
    let mut app = App::wide();
    let path = std::path::PathBuf::from("/tmp/a.jpg");
    app.rt.update(|s, _| {
        s.attach(std::slice::from_ref(&path));
        s.draft_mut().pictures = vec![vec![1], vec![2]];
    });
    app.press("write");
    app.key(Key::Enter);
    let pictures = vec![vec![1], vec![2]];
    let sent = Ask::SendFiles { pictures, paths: vec![path], caption: None, reply: None };
    assert!(app.asked().contains(&sent));
}

#[test]
fn files_are_chosen_in_the_systems_window() {
    let mut app = App::wide();
    app.press("attach-trigger");
    assert!(app.rt.file_dialog().is_some());
    let path = std::path::PathBuf::from("/tmp/a.jpg");
    app.rt.resolve_file_dialog(Some(path.clone())).unwrap();
    app.wait(0.2);
    assert_eq!(app.rt.state.draft().files, [path]);
}

#[test]
fn many_chosen_files_leave_room_for_the_chat() {
    let mut app = App::wide();
    let many: Vec<_> = (0..30).map(|i| std::path::PathBuf::from(format!("/tmp/{i}.jpg"))).collect();
    app.rt.update(|s, _| s.attach(&many));
    app.wait(0.2);
    assert!(rect(&app, "attached")[3] < 200.0);
}

#[test]
fn a_decoded_picture_is_drawn_without_a_touch() {
    let mut app = App::wide();
    let house = scenes::view().media[&MediaId::from("house")].clone();
    app.rt.update(|s, _| {
        s.pictures = Default::default();
        s.pictures.start(Arc::new(|| {}), &[(MediaId::from("house"), house)].into());
        s.pictures.want(&"house".into(), &s.view.media);
    });
    let came = (0..200).any(|_| {
        std::thread::sleep(std::time::Duration::from_millis(5));
        let mut came = false;
        app.rt.update(|s, tx| came = s.poll(tx.clock(), tx));
        came && app.rt.state.pictures.shown(&"house".into()).is_some()
    });
    assert!(came);
    app.rt.update(|s, _| assert!(!s.pictures.came()));
}

#[test]
fn the_list_can_be_hidden_and_drawn_narrower() {
    let mut app = App::wide();
    let kept = Rc::new(RefCell::new(crate::Theme::default()));
    let told = kept.clone();
    app.rt.update(|s, _| s.on_theme = Box::new(move |theme| *told.borrow_mut() = theme));
    let wide = |app: &App| rect(app, "list")[2];
    let usual = wide(&app);
    let chat = rect(&app, "chat")[2];
    app.press("sidebar");
    app.wait(1.0);
    assert!(app.rt.find("list").is_none());
    assert!(kept.borrow().sidebar.hidden);
    assert_eq!(rect(&app, "chat")[2], chat + usual);
    // The same button is there without it.
    app.press("sidebar");
    app.wait(1.0);
    assert_eq!(wide(&app), usual);

    app.wait(1.0);
    let draw = |app: &mut App, to: f32| {
        let (x, y) = app.at("sidebar-edge");
        app.rt.pointer_move(x, y);
        app.rt.pointer_down(x, y);
        for step in 1..=4 {
            app.rt.pointer_move(x + (to - x) * step as f32 / 4.0, y);
            app.wait(0.02);
        }
        app.rt.pointer_up(to, y);
        app.wait(1.0);
    };
    draw(&mut app, 380.0);
    assert_eq!((wide(&app), kept.borrow().sidebar.wide), (380.0, 380));
    draw(&mut app, 90.0);
    assert_eq!(kept.borrow().sidebar.wide, 380);
    assert_eq!(wide(&app), crate::sidebar::FACES);
    assert!(kept.borrow().sidebar.faces);
    // It goes, and comes back as it was.
    app.press("sidebar");
    app.wait(1.0);
    assert!(app.rt.find("list").is_none());
    app.press("sidebar");
    app.wait(1.0);
    assert_eq!(wide(&app), crate::sidebar::FACES);
    // Twice on the edge does what drawing does.
    app.press("sidebar-edge");
    app.press("sidebar-edge");
    app.wait(1.0);
    assert_eq!(wide(&app), 380.0);
    app.press("sidebar-edge");
    app.press("sidebar-edge");
    app.wait(1.0);
    assert_eq!(wide(&app), crate::sidebar::FACES);
    draw(&mut app, 300.0);
    assert_eq!(wide(&app), 300.0);
}

#[test]
fn a_hidden_list_still_says_that_something_waits() {
    let mut app = App::wide();
    app.press("sidebar");
    app.wait(1.0);
    app.change(|view| {
        for chat in Arc::make_mut(&mut view.chats) {
            (chat.unread, chat.named) = (0, false);
        }
        Arc::make_mut(&mut view.calls).missed = 0;
        view.unsent = Default::default();
    });
    assert!(app.rt.find("sidebar-new").is_none());
    app.change(|view| Arc::make_mut(&mut view.chats)[1].unread = 1);
    assert!(app.rt.find("sidebar-new").is_some());
    // The details stand where the chat was, and the way back to the list with them.
    let mut app = App::new(scenes::view(), (680.0, 700.0));
    app.press("sidebar");
    app.wait(1.0);
    app.press("details-button");
    app.wait(1.0);
    assert!(app.rt.find("chat").is_none());
    app.press("sidebar");
    app.wait(1.0);
    assert!(app.rt.find("list").is_some());
}

/// With only faces for a list.
fn with_faces(view: View) -> App {
    let mut app = App::new(view, (1080.0, 760.0));
    app.rt.update(|s, _| s.choose_theme(crate::Theme::read("light bilberry plain 304 faces")));
    app.wait(1.0);
    app
}

#[test]
fn beside_faces_a_box_is_there_to_look_for_something() {
    let mut app = with_faces(scenes::view());
    let chats = app.rt.state.view.chats.clone();
    let before = rect(&app, "chat");
    app.press("find");
    let box_at = rect(&app, "find-sheet-dialog");
    app.write(&chats[2].name);
    app.wait(0.4);
    // Nothing behind it has moved, and the faces are all there.
    assert_eq!(rect(&app, "chat"), before);
    assert!(app.rt.find(&chats[1].id.0).is_some());
    assert_eq!(rect(&app, "find-sheet-dialog")[1], box_at[1]);
    app.asked();
    app.key(Key::Enter);
    app.wait(0.5);
    assert_eq!(app.asked(), [Ask::Open(chats[2].id.clone())]);
    assert!(app.rt.state.sheet.is_none());
    assert_eq!(app.rt.state.filter.text, "");
    // What is written next is for that chat.
    assert_eq!(rect(&app, "list")[2], crate::sidebar::FACES);
}

#[test]
fn the_keys_go_through_what_the_box_found() {
    let mut app = App::wide();
    app.press("sidebar");
    app.wait(1.0);
    app.command('k');
    assert!(app.rt.find("find-words").is_some());
    assert!(app.rt.find("list").is_none());
    let at = |app: &App| app.rt.state.found_at;
    app.key(Key::Up);
    assert!(at(&app) > 0);
    app.key(Key::Down);
    app.key(Key::Down);
    assert_eq!(at(&app), 1);
    // Other words begin at the first again.
    app.write("hik");
    assert_eq!(at(&app), 0);
    app.wait(0.5);
    assert_eq!(app.asked(), [Ask::FindMessages("hik".into())]);
    let chat = app.rt.state.view.chats[1].id.clone();
    let hit = Hit {
        chat: chat.clone(),
        message: "$old".into(),
        from: "Dora".into(),
        mine: false,
        at: 0,
        text: "Hike or swim?".into(),
    };
    app.change(|view| view.said = Arc::new(Said { words: "hik".into(), messages: vec![hit] }));
    app.key(Key::Enter);
    app.wait(0.5);
    let asked = app.asked();
    assert!(asked.contains(&Ask::Reach { chat, message: "$old".into() }), "{asked:?}");
    assert!(app.rt.state.sheet.is_none());
    // Left without choosing anything, it leaves nothing behind.
    app.command('k');
    app.write("anna");
    app.key(Key::Escape);
    app.wait(0.5);
    assert!(app.rt.state.sheet.is_none());
    assert_eq!(app.rt.state.filter.text, "");
    assert_eq!(app.asked(), []);
}

#[test]
fn faces_stay_faces_for_archived_chats_and_invitations() {
    let mut app = with_faces(scenes::everything());
    let chats = app.rt.state.view.chats.clone();
    let away = chats.iter().find(|chat| chat.archived).unwrap().id.clone();
    let wide = |app: &App| rect(app, "list")[2];
    app.press("archived");
    app.wait(0.5);
    assert!(app.rt.find(&away.0).is_some());
    assert_eq!(wide(&app), crate::sidebar::FACES);
    app.press("archived-back");
    app.wait(0.5);
    assert!(app.rt.find(&away.0).is_none());

    let mut app = with_faces(scenes::view());
    let chats = app.rt.state.view.chats.clone();
    let invited = |chat: &&Chat| matches!(chat.standing, Standing::Invited { .. });
    let id = chats.iter().find(invited).unwrap().id.clone();
    app.press(&id.0);
    assert_eq!(wide(&app), crate::sidebar::FACES);
    app.press("accept");
    assert_eq!(app.asked(), [Ask::Accept(id.clone())]);
    assert!(app.rt.state.sheet.is_none());
    // Answered somewhere else, there is nothing left to ask.
    app.press(&id.0);
    assert!(app.rt.state.sheet.is_some());
    app.change(|view| {
        let chat = Arc::make_mut(&mut view.chats).iter_mut().find(|chat| chat.id == id).unwrap();
        chat.standing = Standing::In;
    });
    assert!(app.rt.state.sheet.is_none());
}

/// A phone with a picture open, of an album in the chat.
fn phone_with_picture(id: &str) -> App {
    let mut app = App::new(scenes::albums(), (390.0, 844.0));
    app.rt.set_touch_controls(true);
    let sheet = Sheet::Picture { media: id.into(), name: "a.jpg".into() };
    app.rt.update(|s, _| s.show(sheet));
    app.wait(0.5);
    app
}

fn picture_shown(app: &App) -> Option<String> {
    match &app.rt.state.sheet {
        Some(Sheet::Picture { media, .. }) => Some(media.0.to_string()),
        _ => None,
    }
}

#[test]
fn a_finger_goes_from_picture_to_picture() {
    let mut app = phone_with_picture("p0");
    let shown = picture_shown;
    // Nothing is before the first in the chat, and a little is not far enough.
    app.finger((100.0, 400.0), (330.0, 410.0), 0.3);
    assert_eq!(shown(&app).unwrap(), "p0");
    app.finger((300.0, 400.0), (260.0, 400.0), 0.6);
    assert_eq!(shown(&app).unwrap(), "p0");
    app.finger((300.0, 400.0), (90.0, 380.0), 0.3);
    assert_eq!(shown(&app).unwrap(), "p1");
    // Past the end of the album come the other pictures in the chat.
    let mut seen = vec![];
    for _ in 0..40 {
        app.finger((300.0, 400.0), (90.0, 400.0), 0.2);
        let now = shown(&app).unwrap();
        if seen.last() == Some(&now) {
            break;
        }
        seen.push(now);
    }
    assert_eq!(seen.last().unwrap(), "p11", "{seen:?}");
    app.finger((90.0, 400.0), (300.0, 400.0), 0.2);
    assert_eq!(shown(&app).unwrap(), "p10");
}

#[test]
fn a_finger_puts_a_picture_away() {
    for to in [180.0, 700.0] {
        let mut app = phone_with_picture("p1");
        app.finger((200.0, 440.0), (205.0, 440.0 + (to - 440.0) * 0.1), 0.6);
        assert_eq!(picture_shown(&app).unwrap(), "p1");
        app.finger((200.0, 440.0), (220.0, to), 0.3);
        assert!(app.rt.state.sheet.is_none());
    }
}

#[test]
fn a_finger_moves_about_in_a_large_picture() {
    let mut app = phone_with_picture("p1");
    app.rt.update(|s, tx| s.zoom.zoom_in(tx));
    app.wait(0.5);
    assert!(app.rt.state.zoom.zoomed());
    app.finger((300.0, 400.0), (90.0, 400.0), 0.3);
    app.finger((200.0, 600.0), (200.0, 200.0), 0.3);
    assert_eq!(picture_shown(&app).unwrap(), "p1");
}

/// Reads what ends with "pdf", and says what is done with it.
struct Reads(Rc<RefCell<Vec<String>>>);

use crate::Opens;

impl crate::Reader for Reads {
    fn reads(&self, name: &str) -> bool {
        name.ends_with("pdf")
    }

    fn open(&mut self, name: &str, bytes: &Arc<[u8]>, _: &rune::NativeView) -> Opens {
        self.0.borrow_mut().push(format!("{name} {}", bytes.len()));
        if bytes.starts_with(b"%PDF") { Opens::Shows } else { Opens::Cannot }
    }

    fn close(&mut self) {
        self.0.borrow_mut().push("closed".into());
    }
}

/// The open chat with a file in it, and what was read of it and chosen.
fn with_document(name: &str) -> (App, Rc<RefCell<Vec<String>>>) {
    let did = Rc::new(RefCell::new(vec![]));
    let mut app = App::wide();
    let (reads, kept) = (Reads(did.clone()), did.clone());
    app.rt.update(|s, _| {
        let window = std::mem::replace(s, Window::new(|_| ()));
        *s = window.with_reader(reads, true, move |on| kept.borrow_mut().push(format!("{on}")));
    });
    let file = File {
        media: "paper".into(),
        name: name.into(),
        caption: None,
        bytes: Some(2000),
        size: None,
        millis: None,
    };
    app.change(|view| {
        let open = Arc::make_mut(view.open.as_mut().unwrap());
        let lines = Arc::make_mut(&mut open.lines);
        let last = lines.iter_mut().rev().find_map(|row| match &mut row.what {
            What::Message(message) => Some(message),
            _ => None,
        });
        let last = Arc::make_mut(last.unwrap());
        (last.body, last.sent) = (Body::File(file), Sent::Yes);
    });
    app.wait(0.5);
    app.asked();
    (app, did)
}

#[test]
fn a_document_is_read_in_the_app() {
    let (mut app, did) = with_document("plan.pdf");
    app.asks.borrow_mut().clear();
    app.press("read paper");
    assert!(app.asks.borrow().contains(&Ask::Fetch("paper".into())));
    assert!(app.rt.find("document-sheet-dialog").is_some());
    assert!(app.rt.native_views().is_empty());
    let came = |view: &mut View, bytes: &[u8]| {
        Arc::make_mut(&mut view.media).insert("paper".into(), Media::Ready(bytes.into()));
    };
    app.change(|view| came(view, b"%PDF-1.7"));
    assert_eq!(app.rt.native_views().len(), 1);
    // The way to a copy is on the page too.
    assert!(app.rt.find("save-document").is_some());
    app.key(Key::Escape);
    app.wait(0.4);
    assert!(app.rt.native_views().is_empty());
    assert_eq!(*did.borrow(), ["plan.pdf 8", "closed"]);
    // One that is something else is not shown, and can still be saved.
    app.change(|view| came(view, b"<html>"));
    app.press("read paper");
    assert!(app.rt.native_views().is_empty());
    assert!(app.rt.find("save-document").is_some());
}

/// Takes documents apart, which takes a while.
struct Apart;

impl crate::Reader for Apart {
    fn reads(&self, _: &str) -> bool {
        true
    }

    fn open(&mut self, _: &str, _: &Arc<[u8]>, _: &rune::NativeView) -> Opens {
        Opens::Later
    }

    fn close(&mut self) {}
}

/// This document is on the screen, drawn by ourselves.
fn reading(mut app: App, name: &str, document: spjallapp_read::Document) -> App {
    app.rt.update(|s, _| {
        let window = std::mem::replace(s, Window::new(|_| ()));
        *s = window.with_reader(Apart, true, |_| ());
    });
    let (media, name) = ("paper".into(), name.into());
    app.change(|view| {
        Arc::make_mut(&mut view.media).insert("paper".into(), Media::Ready(b"any"[..].into()));
    });
    let file = File { media, name, caption: None, bytes: None, size: None, millis: None };
    app.rt.update(|s, _| s.read(&file));
    app.wait(0.4);
    assert!(app.rt.find("document-sheet-dialog").is_some());
    app.rt.update(|s, _| s.document_came(Some(document)));
    app.wait(0.4);
    app
}

fn says(app: &mut App) -> Vec<String> {
    app.rt.elements().iter().filter_map(|one| one.text.clone()).collect()
}

#[test]
fn a_document_is_drawn_by_ourselves() {
    use spjallapp_read::{Block, Cell, Document, Style, Words};
    let mut words = Words::from("Look ");
    words.push("there", &Style { link: Some("https://example.org/".into()), ..Style::default() });
    let cell =
        |words: &str| Cell { blocks: vec![Block::words(words.into())], across: 1, head: false };
    let table = (0..500).map(|n| vec![cell(&format!("row {n}")), cell("x")]).collect();
    let blocks = vec![
        Block::Heading(1, "Offer".into(), spjallapp_read::Side::Start),
        Block::words(words),
        Block::Table(table),
        Block::words("the end".into()),
    ];
    for app in [App::wide(), App::new(scenes::view(), (402.0, 874.0))] {
        let mut app = reading(app, "a.docx", Document::Text(blocks.clone()));
        let all = says(&mut app);
        let has = |words: &str| all.iter().any(|one| one == words);
        assert!(has("Offer") && has("Look there") && has("row 0"), "{all:?}");
        // What is far down is not drawn yet.
        assert!(!has("row 300") && !has("the end"));
        app.key(Key::Escape);
        app.wait(0.4);
        assert!(app.rt.find("document-sheet-dialog").is_none());
        // One that comes when nobody waits for it any more is not shown.
        app.rt.update(|s, _| s.document_came(Some(Document::Text(vec![]))));
        app.wait(0.2);
        assert!(app.rt.state.documents.open().is_none());
    }
}

#[test]
fn a_sheet_has_only_the_columns_on_the_screen() {
    use spjallapp_read::{Document, Field, Sheet};
    let row = |n: usize| {
        let field = |at: usize| Field { words: format!("{n}:{at}"), number: true };
        (0..300).map(field).collect::<Vec<_>>()
    };
    let sheet = |name: &str| Sheet { name: name.into(), rows: (0..1000).map(row).collect() };
    let sheets = vec![sheet("First"), Sheet { name: "Other".into(), rows: vec![] }];
    let mut app = reading(App::wide(), "a.xlsx", Document::Sheets(sheets));
    let all = says(&mut app);
    let has = |words: &str| all.iter().any(|one| one == words);
    assert!(has("A") && has("0:0") && has("12:5"));
    assert!(!has("0:200") && !has("900:0"));
    app.rt.update(|_, tx| tx.scroll_to_instant("sheet 0", 14_000.0, 9000.0));
    app.wait(0.5);
    let all = says(&mut app);
    let has = |words: &str| all.iter().any(|one| one == words);
    assert!(has("309:190") && !has("0:0") && !has("309:100"));
    // Its letters stay above it, and its numbers beside it.
    assert!(has("GI") && has("310"));
}

#[test]
fn pages_are_asked_for_as_they_are_looked_at() {
    use spjallapp_read::{Document, Drawn, Leads, Pages, Wanted};
    let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
    let to = asked.clone();
    let ask = move |wanted: Wanted| {
        to.lock().unwrap().push((wanted.pages.clone(), wanted.wide));
        for page in wanted.pages {
            let dots = vec![0; wanted.wide as usize * 4];
            (wanted.done)(page, Some(Drawn { wide: wanted.wide, high: 1, dots }));
        }
    };
    let mut leads = vec![Vec::new(); 50];
    leads[0].push(Leads { place: [0.1, 0.1, 0.2, 0.1], to: "https://example.org/".into() });
    let pages = Pages { sizes: vec![[600.0, 800.0]; 50], leads, ask: Box::new(ask) };
    let mut app = reading(App::wide(), "a.pdf", Document::Pages(pages));
    let before = asked.lock().unwrap().clone();
    let [(first, wide)] = before.as_slice() else { panic!("{before:?}") };
    assert_eq!((first[0], first.len() < 4, *wide > 500), (0, true, true), "{first:?}");
    // Far down, only what is there. The first ones are let go of.
    app.rt.update(|_, tx| tx.scroll_to_instant("document-pages", 0.0, 20_000.0));
    app.wait(0.5);
    let (then, _) = asked.lock().unwrap().last().unwrap().clone();
    assert!(then.iter().all(|page| *page > 10) && then.len() < 5, "{then:?}");
    let kept = |app: &App| app.rt.state.documents.open().unwrap().kept();
    assert!(kept(&app).iter().all(|page| *page > 10), "{:?}", kept(&app));
    // Larger ones are drawn anew, and the same page stays on the screen.
    app.press("Zoom in");
    let (now, larger) = asked.lock().unwrap().last().unwrap().clone();
    assert_eq!(larger, (*wide as f32 * 1.25).round() as u32);
    assert!(now.iter().any(|page| then.contains(page)), "{now:?} {then:?}");
    assert_eq!(kept(&app).len(), now.len());
}

#[test]
fn whoever_does_not_want_documents_here_saves_them() {
    let (mut app, did) = with_document("plan.pdf");
    let saves = |app: &mut App| {
        let all = app.rt.elements();
        all.iter().filter(|e| e.key.as_deref() == Some("save")).count()
    };
    let before = saves(&mut app);
    app.rt.update(|s, _| s.show_part(Part::Chats));
    app.wait(0.4);
    app.press("read-here");
    assert_eq!(*did.borrow(), ["false"]);
    app.key(Key::Escape);
    app.wait(0.4);
    assert!(app.rt.find("read paper").is_none());
    // Of this one, and of another that is in the chat.
    assert_eq!(saves(&mut app), before + 2);
    // What cannot be read is saved in any case.
    let (mut app, _) = with_document("plan.zip");
    assert!(app.rt.find("read paper").is_none());
    assert_eq!(saves(&mut app), before + 1);
}
