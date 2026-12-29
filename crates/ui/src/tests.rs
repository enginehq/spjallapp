//! The things that break easily, pressed and typed as a person would.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use rune::{Env, Ime, Key, KeyEvent, Mods, Runtime};
use spjalla_model::*;

use crate::call::CallAsk;
use crate::window::{Sheet, Window};
use crate::{Lang, scenes};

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
            .on_call(move |ask| to_calls.borrow_mut().push(ask))
            .speak(Lang::En);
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

    fn at(&self, key: &str) -> (f32, f32) {
        self.rt
            .find(key)
            .unwrap_or_else(|| panic!("nothing is called {key}"))
    }

    fn press(&mut self, key: &str) {
        let (x, y) = self.at(key);
        self.rt.pointer_move(x, y);
        self.rt.pointer_down(x, y);
        self.rt.pointer_up(x, y);
        self.wait(0.4);
    }

    fn key(&mut self, key: Key) {
        self.rt.key(KeyEvent::from(key));
        self.wait(0.05);
    }

    /// The app hands these to the window when nothing else wanted them.
    fn command(&mut self, letter: char) {
        let event = KeyEvent {
            key: Key::Command(letter),
            mods: Mods {
                cmd: true,
                ..Mods::default()
            },
        };
        self.rt.update(|s, tx| assert!(s.key(&event, tx)));
        self.wait(0.4);
    }

    fn write(&mut self, words: &str) {
        self.rt.ime(Ime::Commit(words.into()));
        self.wait(0.05);
    }

    fn text(&self) -> &str {
        &self.rt.state.draft().text.text
    }

    /// What was asked for since the last time, without what the window does by itself.
    fn asked(&mut self) -> Vec<Ask> {
        let quiet =
            |ask: &Ask| matches!(ask, Ask::Fetch(_) | Ask::Seen | Ask::Typing(_) | Ask::Older);
        self.asks
            .take()
            .into_iter()
            .filter(|ask| !quiet(ask))
            .collect()
    }

    fn count(&self, kind: &str) -> usize {
        self.asks
            .borrow()
            .iter()
            .filter(|ask| format!("{ask:?}") == kind)
            .count()
    }
}

fn say(text: &str) -> Ask {
    Ask::Say {
        text: text.into(),
        reply: None,
    }
}

#[test]
fn enter_sends_once_and_shift_enter_does_not() {
    let mut app = App::wide();
    app.press("write");
    app.key(Key::Enter);
    assert_eq!(app.asked(), [], "nothing to send");
    app.write("  one ");
    let mut enter = KeyEvent::from(Key::Enter);
    enter.mods = Mods {
        shift: true,
        ..Mods::default()
    };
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
    app.rt
        .ime(Ime::Preedit("にほ".into(), Some((6, 6)), Vec::new()));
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
fn an_edit_puts_the_draft_aside() {
    let mut app = App::wide();
    app.press("write");
    app.key(Key::Up);
    // The newest of mine that can be edited: m14.
    assert_eq!(app.text(), "I will bring lunch");
    app.write(" and cake");
    app.key(Key::Enter);
    let line = LineId::from("m14");
    assert_eq!(
        app.asked(),
        [Ask::Edit {
            line: line.clone(),
            text: "I will bring lunch and cake".into()
        }]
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
        [
            Ask::Say {
                text: "yes".into(),
                reply: Some("m12".into())
            },
            say("more")
        ]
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
    app.rt
        .drop_files(vec!["/tmp/a.png".into(), "/tmp/b.pdf".into()], Some((x, y)));
    app.wait(0.3);
    assert_eq!(app.asked(), []);
    app.press("write");
    app.write("look");
    app.key(Key::Enter);
    let paths = vec!["/tmp/a.png".into(), "/tmp/b.pdf".into()];
    assert_eq!(
        app.asked(),
        [Ask::SendFiles {
            paths,
            caption: Some("look".into()),
            reply: None
        }]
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
    assert!(
        (top_of(&app, "l5") - before).abs() < 1.5,
        "{} was {before}",
        top_of(&app, "l5")
    );
}

#[test]
fn a_quote_leads_to_its_line() {
    let mut app = App::new(scenes::long(400), (1080.0, 760.0));
    app.rt.update(|s, tx| s.jump(&"l40".into(), tx));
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
    assert_eq!(
        app.asked(),
        [Ask::Close, Ask::Open("!choir:example.org".into())]
    );
}

#[test]
fn seen_when_the_end_is_on_the_screen_and_the_window_is_in_front() {
    let mut app = App::new(scenes::long(200), (1080.0, 760.0));
    assert_eq!(app.count("Seen"), 1);
    app.rt.window_focus(false);
    app.wait(0.2);
    let add = |view: &mut View, id: &str| {
        let open = Arc::make_mut(view.open.as_mut().unwrap());
        let mut row = open.lines[0].clone();
        row.id = id.into();
        Arc::make_mut(&mut open.lines).push(row);
    };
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
                if let Ask::Typing(on) = a {
                    Some(*on)
                } else {
                    None
                }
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
        view.found = Arc::new(Found {
            words: "dor".into(),
            people: vec![dora.clone()],
        })
    });
    app.press(&dora.id.0);
    assert_eq!(app.asked(), [Ask::StartPrivate(dora.id)]);
    assert!(app.rt.state.sheet.is_none());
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
        let r = all
            .iter()
            .find(|e| e.key.as_deref() == Some("m12"))
            .unwrap()
            .rect;
        (r[0] + 90.0, r[1] + 20.0)
    };
    app.rt.secondary_down(x, y);
    app.rt.secondary_up(x, y);
    app.wait(0.4);
    assert_eq!(
        app.rt.state.menu.as_ref().map(|m| m.line.clone()),
        Some("m12".into())
    );
    app.press("menu-reply");
    assert!(app.rt.state.menu.is_none());
    assert_eq!(
        app.rt.state.draft().reply.as_ref().unwrap().line,
        Some("m12".into())
    );
    app.write("ok");
    assert_eq!(app.text(), "ok", "the keyboard is in the field");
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
            title: "Bjorn".into(),
            from,
            video: false,
        };
        s.set_calls(crate::call::Calls {
            current: None,
            ringing: Some(ringing),
        });
    });
    app.wait(0.3);
    app.key(Key::Enter);
    assert_eq!(app.asked(), [say("hello")]);
    assert!(app.calls.borrow().is_empty());
    app.press("answer");
    assert_eq!(
        app.calls.take(),
        [CallAsk::Answer("!bjorn:example.org".into())]
    );
}

#[test]
fn signing_in_needs_everything_and_forgets_the_password() {
    let out = View {
        stage: Stage::SignedOut {
            busy: false,
            why: None,
        },
        ..View::default()
    };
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
        let mut window = Window::new(|_| ()).speak(Lang::Is);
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
    for key in [
        "back",
        "call",
        "details-button",
        "attach",
        "emoji-button",
        "send",
    ] {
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
    let sheet = Sheet::Picture {
        media: "house".into(),
        name: "house.jpg".into(),
    };
    app.rt.update(|s, _| s.show(sheet));
    app.wait(0.4);
    app.key(Key::Escape);
    app.wait(0.4);
    assert!(app.rt.state.sheet.is_none());
}
