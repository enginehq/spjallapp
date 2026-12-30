//! The calls there were: a page of all of them, and the line of one in its chat.

use rune::{El, Tx, col, row};
use rune_kit::ControlSize;
use spjallapp_model::{Kind, PastCall, Standing, Went};

use crate::call::CallAsk;
use crate::icons;
use crate::style::Look;
use crate::time;
use crate::window::{Sheet, Window};

/// What became of it, in a few words.
fn how(look: &Look, call: &PastCall, group: bool) -> String {
    let w = look.w;
    let from = || match group {
        true if call.mine => format!("{}, ", w.you),
        true => format!("{}, ", call.from),
        false => String::new(),
    };
    match call.how {
        Went::Rings => w.call_rings.into(),
        Went::Talked(Some(long)) => format!("{}{}", from(), time::spoken(long, w)),
        Went::Talked(None) | Went::Others if call.mine => format!("{}{}", from(), w.call_out),
        Went::Talked(None) | Went::Others => format!("{}{}", from(), w.call_in),
        Went::Missed => format!("{}{}", from(), w.call_missed),
        Went::Declined => format!("{}{}", from(), w.call_declined),
        Went::Unanswered => w.call_unanswered.into(),
    }
}

/// Whether somebody can be called there now.
fn may_call(s: &Window, call: &PastCall) -> bool {
    let chat = s.view.chats.iter().find(|chat| chat.id == call.chat);
    s.calls.current.is_none()
        && chat.is_some_and(|chat| chat.standing == Standing::In && !chat.call)
        && !s.is_blocked_chat(&call.chat)
}

pub fn view(s: &Window, look: &Look, wide: f32, over: &mut Vec<El>) {
    let (k, w) = (&look.k, look.w);
    let link =
        look.leads(&icons::LINK, w.call_link, false, |s| s.show(Sheet::CallLink)).key("call-link");
    let body = col().w_full().gap(16.0).child(look.group([link]));
    let calls = &s.view.calls.calls;
    let body = if calls.is_empty() {
        body.child(col().w_full().items_center().py(28.0).child(look.quiet(w.no_calls)))
    } else {
        // More than anybody looks through at once.
        let rows = calls.iter().take(200).map(|call| one(s, look, call));
        body.child(col().w_full().role("list").label(w.calls).children(rows))
    };
    look.sheet("calls-sheet", w.calls, wide.min(460.0), Some(Window::hide))
        .page()
        .child(body)
        .build(k, over);
}

fn one(s: &Window, look: &Look, call: &PastCall) -> El {
    let (k, w, c) = (&look.k, look.w, &look.k.c);
    let chat = s.view.chats.iter().find(|chat| chat.id == call.chat);
    let name = chat.map_or(&*call.from, |chat| &*chat.name);
    let group = chat.is_some_and(|chat| chat.kind == Kind::Group);
    let missed = call.how == Went::Missed;
    let words = how(look, call, group);
    let when = look.now.at(call.at, w);
    let ink = if missed { c.danger.fg } else { c.text_muted };
    let icon = if call.mine { &icons::CALL_OUT } else { &icons::CALL_IN };
    let (to, again) = (call.chat.clone(), call.chat.clone());
    let row = row()
        .key(call.event.to_string())
        .role("listitem")
        .label(format!("{name}. {words}. {when}"))
        .focusable(chat.is_some())
        .press_on_return()
        .w_full()
        .px(8.0)
        .py(8.0)
        .gap(12.0)
        .items_center()
        .radius(k.radius.md)
        .hover(c.hover)
        .press(c.pressed)
        .child(look.face(s, name, chat.and_then(|chat| chat.picture.as_ref()), 42.0))
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(1.0)
                .child(
                    look.body(name)
                        .color(if missed { c.danger.fg } else { c.text_base })
                        .truncate(),
                )
                .child(
                    row_of(look.icon(icon, k.text_size(14.0), ink).a11y_hidden())
                        .child(look.small(format!("{words} · {when}")).truncate().shrink()),
                ),
        );
    let row = match chat.is_some() {
        true => row.on_press(move |s: &mut Window, tx: &mut Tx| {
            s.hide();
            s.pick(&to, tx);
        }),
        false => row,
    };
    if !may_call(s, call) {
        return row;
    }
    row.child(
        look.icon_button(&icons::PHONE, w.call_again)
            .on_press(move |s: &mut Window| {
                s.hide();
                s.go_in(&again, CallAsk::Start { chat: again.clone(), video: false });
            })
            .build(k)
            .key("call-again"),
    )
}

fn row_of(first: El) -> El {
    row().gap(5.0).items_center().child(first)
}

/// Where it was in the chat. Pressing it calls again.
pub fn line(s: &Window, look: &Look, call: &PastCall, group: bool) -> El {
    let c = &look.k.c;
    let missed = call.how == Went::Missed;
    let ink = if missed { c.danger.fg } else { c.text_muted };
    let words = how(look, call, group);
    let when = look.now.clock(call.at);
    let icon = if call.mine { &icons::CALL_OUT } else { &icons::CALL_IN };
    let pill = row()
        .key("past-call")
        .label(format!("{words}, {when}"))
        .shrink()
        .min_w(0.0)
        .px(12.0)
        .py(6.0)
        .gap(7.0)
        .items_center()
        .radius(look.k.radius.lg)
        .fill(look.bubble(false))
        .child(look.icon(icon, look.k.text_size(16.0), ink).a11y_hidden())
        .child(look.small(words).color(ink).truncate().shrink())
        .child(look.small(when));
    let pill = if may_call(s, call) {
        let chat = call.chat.clone();
        pill.role("button")
            .help(look.w.call_again)
            .focusable(true)
            .press_on_return()
            .hover(c.hover)
            .press(c.pressed)
            .on_press(move |s: &mut Window| {
                s.ask_call(CallAsk::Start { chat: chat.clone(), video: false })
            })
    } else {
        pill
    };
    row().w_full().px(24.0).py(6.0).justify_center().child(pill)
}

/// How many were missed, on the button that leads to them.
pub fn button(s: &Window, look: &Look) -> El {
    let w = look.w;
    let missed = s.view.calls.missed;
    let label = match missed {
        0 => w.calls.to_string(),
        n => format!("{}. {}", w.calls, w.missed(n)),
    };
    let button = look
        .icon_button(&icons::PHONE, &label)
        .control_size(ControlSize::Regular)
        .on_press(|s: &mut Window| s.show(Sheet::Calls))
        .build(&look.k)
        .key("calls");
    if missed == 0 {
        return button;
    }
    let size = look.k.text_size(16.0);
    let count = look
        .small(if missed > 9 { "9+".to_string() } else { missed.to_string() })
        .font(look.k.ty.small_medium)
        .color(rune::Color::WHITE);
    let badge = row()
        .a11y_hidden()
        .pin(None, Some(2.0), Some(2.0), None)
        .h(size)
        .min_w(size)
        .px(4.0)
        .center()
        .radius(size / 2.0)
        .fill(rune::Color::srgb(0xC23A22))
        .child(count);
    rune::el().child(button).child(badge)
}
