//! The open chat: its top bar, its lines, and where one writes.

use std::rc::Rc;
use std::sync::Arc;

use rune::{El, LiveRegion, ScrollSpec, Tx, col, el, row, spacer};
use rune_kit::{ControlSize, Spinner};
use spjallapp_model::{Ask, ChatId, Device, Kind, Member, Older, OpenChat, Trust};

use crate::call::{self, CallAsk, Current};
use crate::style::Look;
use crate::view::{Edges, connection};
use crate::window::{Sheet, Window};
use crate::{composer, icons, line, marks, mention, report, sidebar};

pub fn view(
    s: &Window,
    look: &Rc<Look>,
    edges: Edges,
    (width, height): (f32, f32),
    narrow: bool,
) -> El {
    let pane = col().key("chat").role("main").w(width).h_full().min_w(0.0).fill(look.ground());
    let Some(picked) = &s.picked else {
        let small = s.list_is_small();
        let top = row()
            .w_full()
            .h(look.top + edges.top)
            .pt(edges.top)
            .pl(6.0 + edges.left.max(edges.leading))
            .items_center()
            .window_drag()
            .children(small.then(|| sidebar::button(s, look)));
        let confirm = || unconfirmed(s, look, edges, 16.0);
        return pane
            .child(top)
            .children(small.then(|| connection(s, look)).flatten())
            .children(small.then(confirm).flatten())
            .children(small.then(|| to_call(s, look)).flatten())
            .child(
                el().w_full().grow(1.0).center().pb(look.top).child(look.quiet(look.w.choose_chat)),
            );
    };
    if let Some(call) = s.link_call() {
        let room = height - look.top - edges.top - edges.bottom;
        let panel = call::panel(s, look, call, (width, room), edges.bottom);
        return pane.child(link_top(s, look, call, edges, narrow)).child(panel);
    }
    // The list has them when both are on the screen.
    let small = s.list_is_small();
    let confirm = || (narrow || small).then(|| unconfirmed(s, look, edges, 16.0)).flatten();
    let connected = || small.then(|| connection(s, look)).flatten();
    let Some(open) = s.open() else {
        let opening = row()
            .gap(10.0)
            .items_center()
            .child(Spinner::new().size(16.0).build(&look.k))
            .child(look.quiet(look.w.opening));
        return pane
            .child(top(s, look, picked, None, edges, narrow))
            .children(connected())
            .children(confirm())
            .children(to_call(s, look))
            .child(el().w_full().grow(1.0).center().pb(look.top).child(opening));
    };

    let mut pane = pane
        .on_drop_files(|s: &mut Window, paths, tx| {
            s.dropping = false;
            s.attach(paths);
            tx.focus("write", false);
        })
        .on_drop_hover(|s: &mut Window, on, _| s.dropping = on)
        .child(top(s, look, picked, Some(open), edges, narrow))
        .children(connected())
        .children(confirm());
    let here = s.calls.current.as_ref().filter(|call| call.chat == open.id);
    if let Some(call) = here {
        let room = height - look.top - edges.top;
        let part = (room * if room > 600.0 { 0.5 } else { 0.4 }).clamp(170.0, 460.0);
        // On a phone that lies on its side nothing would be left for the chat.
        let big = s.call_big || look.touch && room - part < 220.0;
        s.call_over.set(big);
        let room = if big { room - edges.bottom } else { part };
        pane = pane.child(call::panel(
            s,
            look,
            call,
            (width, room),
            if big { edges.bottom } else { 0.0 },
        ));
        if big {
            return pane;
        }
    } else {
        pane = pane.children(to_call(s, look)).children(to_join(look, open));
    }
    pane = pane.children(marks::pinned(s, look, open, edges));
    if let Some(member) = open.members.iter().find(|m| m.trust == Trust::Changed) {
        pane = pane.child(changed(look, member, height < 640.0));
    }
    if !open.encrypted {
        let note = look.note(&icons::LOCK_OPEN, look.w.not_encrypted, false);
        pane = pane.child(el().w_full().px(16.0).pt(8.0).child(note));
    }
    pane = pane
        .child(lines(s, look, open, width, edges))
        .child(typing(look, open))
        .children(unsent(s, look, Some(&open.id), if height < 640.0 { 1 } else { 3 }));
    pane = match s.other().filter(|other| s.has_blocked(&other.id)) {
        Some(other) => pane.child(report::instead(look, other, edges)),
        None => pane
            .children(mention::view(s, look, edges))
            .child(composer::view(s, look, edges, width)),
    };
    if s.dropping {
        pane = pane.child(drop_here(look));
    }
    pane
}

fn top(
    s: &Window,
    look: &Look,
    id: &ChatId,
    open: Option<&Arc<OpenChat>>,
    edges: Edges,
    narrow: bool,
) -> El {
    let (k, w) = (&look.k, look.w);
    let known = s.view.chats.iter().find(|chat| chat.id == *id);
    let (name, picture) = match (open, known) {
        (Some(open), _) => (open.name.clone(), open.picture.clone()),
        (None, Some(chat)) => (chat.name.clone(), chat.picture.clone()),
        (None, None) => ("".into(), None),
    };
    let mut bar = row()
        .key("chat-top")
        .w_full()
        .h(look.top + edges.top)
        .pt(edges.top)
        .pl(if narrow || s.list_is_small() { 6.0 } else { 18.0 } + edges.left.max(edges.leading))
        .pr(10.0 + edges.right + edges.trailing)
        .gap(4.0)
        .items_center()
        .window_drag()
        .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_muted);
    if narrow {
        bar = bar.child(
            look.icon_button(&icons::BACK, w.back)
                .on_press(|s: &mut Window| s.close())
                .build(k)
                .key("back"),
        );
    }
    bar = bar.children(s.list_is_small().then(|| sidebar::button(s, look)));
    // A call would be refused in a chat that is not encrypted.
    let calls = |open: &OpenChat| {
        let blocked = s.is_blocked_chat(&open.id);
        open.encrypted && !blocked && s.calls.current.is_none() && open.call.is_none()
    };
    // The buttons leave a phone little room beside them.
    let short = look.touch && narrow && (look.big() || open.is_some_and(|open| calls(open)));
    let mut under = row().gap(4.0).items_center();
    if let Some(open) = open {
        under = under
            .child(
                look.icon(
                    if open.encrypted { &icons::LOCK } else { &icons::LOCK_OPEN },
                    14.0,
                    if open.encrypted { k.c.icon_muted } else { k.c.warning.icon },
                )
                .a11y_hidden(),
            )
            .child(look.small(under_name(look, open, short)).truncate().shrink());
    }
    let who = row()
        .key("who")
        .role("button")
        .label(format!("{name}. {}", w.details))
        .focusable(open.is_some())
        .press_on_return()
        .shrink()
        .min_w(0.0)
        .px(6.0)
        .py(5.0)
        .gap(10.0)
        .items_center()
        .radius(k.radius.md)
        .hover(k.c.hover)
        .press(k.c.pressed)
        .on_press(|s: &mut Window| s.show_details(!s.details && s.open().is_some()))
        // The window's buttons, or large letters, and a face leave a narrow window no room for the
        // name.
        .children(
            (!narrow || edges.leading == 0.0 && !look.big())
                .then(|| look.face(s, &name, picture.as_ref(), 34.0)),
        )
        .child(col().shrink().min_w(0.0).child(look.strong(&*name).truncate()).child(under));
    bar = bar.child(who).child(spacer());
    let Some(open) = open else { return bar };
    if calls(open) {
        for (icon, label, video) in
            [(&icons::PHONE, w.voice_call, false), (&icons::CAMERA, w.video_call, true)]
        {
            let chat = id.clone();
            bar = bar.child(
                look.icon_button(icon, label)
                    .on_press(move |s: &mut Window| {
                        s.ask_call(CallAsk::Start { chat: chat.clone(), video })
                    })
                    .build(k)
                    .key(if video { "video-call" } else { "call" }),
            );
        }
    }
    if look.phone {
        // The name leads there, and has the room.
        return bar;
    }
    bar.child(
        look.icon_button(&icons::INFO, w.details)
            .pressed(s.details)
            .on_press(|s: &mut Window| s.show_details(!s.details))
            .build(k)
            .key("details-button"),
    )
}

fn under_name(look: &Look, open: &OpenChat, short: bool) -> String {
    if !open.encrypted {
        return look.w.members(open.members.len());
    }
    let encrypted = if short { look.w.encrypted_short } else { look.w.encrypted };
    match open.kind {
        Kind::Private => encrypted.into(),
        Kind::Group => {
            let there = open.members.iter().filter(|m| !m.invited).count();
            let members = look.w.members(there);
            // The lock beside it says the other.
            if short { members } else { format!("{members} · {encrypted}") }
        }
    }
}

/// Somebody is in a call here.
fn to_join(look: &Look, open: &OpenChat) -> Option<El> {
    let (k, w) = (&look.k, look.w);
    // The ringing offers the same, and more plainly.
    let call = open.call.as_ref().filter(|call| !call.ringing)?;
    let (words, button) = {
        let names: Vec<_> = call.who.iter().map(|p| p.name.clone()).collect();
        let id = open.id.clone();
        let join = look
            .primary(w.join)
            .control_size(rune_kit::ControlSize::Small)
            .on_press(move |s: &mut Window| s.go_in(&id, CallAsk::Join(id.clone())));
        (w.in_call(&names), join.build(k).key("join"))
    };
    Some(bar(look, &words, button).key("join-bar"))
}

/// The way back to the call I am in, wherever that is not on the screen.
pub(crate) fn to_call(s: &Window, look: &Look) -> Option<El> {
    let call = s.calls.current.as_ref()?;
    let (id, by_link) = (call.chat.clone(), call.link.is_some());
    let back = look.primary(look.w.to_call).control_size(rune_kit::ControlSize::Small).on_press(
        move |s: &mut Window, tx: &mut rune::Tx| {
            if by_link {
                s.show_link_call();
            } else {
                s.pick(&id, tx);
            }
        },
    );
    Some(bar(look, &call.title, back.build(&look.k).key("to-call")))
}

/// Nothing can be sent from this device yet, and what to do about it.
pub(crate) fn unconfirmed(s: &Window, look: &Look, edges: Edges, side: f32) -> Option<El> {
    if s.view.safety.device != Device::Unconfirmed {
        return None;
    }
    let confirm = look
        .primary(look.w.confirm)
        .control_size(ControlSize::Small)
        .on_press(|s: &mut Window| s.show(Sheet::Confirm))
        .build(&look.k)
        .key("confirm");
    let c = &look.k.c.warning;
    let note = row()
        .w_full()
        .px(12.0)
        .py(10.0)
        .gap(10.0)
        .items_center()
        .radius(look.k.radius.md)
        .fill(c.bg)
        .child(look.icon(&icons::SHIELD, look.k.text_size(20.0), c.icon).a11y_hidden())
        .child(look.body(look.w.confirm_first).color(c.fg).wrap().grow(1.0).shrink().min_w(0.0))
        .child(confirm);
    let place = el().key("unconfirmed").role("status").live_region(LiveRegion::Polite).w_full();
    Some(place.pl(side + edges.left).pr(side + edges.right).py(8.0).child(note))
}

fn bar(look: &Look, words: &str, button: El) -> El {
    row()
        .key("call-bar")
        .role("status")
        .w_full()
        .px(20.0)
        .py(8.0)
        .gap(10.0)
        .items_center()
        .fill(look.picked())
        .child(look.icon(&icons::PHONE, 20.0, look.k.c.text_accent).a11y_hidden())
        .child(look.strong(words).truncate().grow(1.0).shrink())
        .child(button)
}

/// Above a call by link.
fn link_top(s: &Window, look: &Look, call: &Current, edges: Edges, narrow: bool) -> El {
    let (k, w) = (&look.k, look.w);
    let bar = row()
        .key("chat-top")
        .w_full()
        .h(look.top + edges.top)
        .pt(edges.top)
        .pl(if narrow || s.list_is_small() { 6.0 } else { 24.0 } + edges.left.max(edges.leading))
        .pr(10.0 + edges.right + edges.trailing)
        .gap(8.0)
        .items_center()
        .window_drag()
        .border_sides([0.0, 0.0, 1.0, 0.0], k.c.border_muted)
        .children(narrow.then(|| {
            look.icon_button(&icons::BACK, w.back)
                .on_press(|s: &mut Window| s.close())
                .build(k)
                .key("back")
        }))
        .children(s.list_is_small().then(|| sidebar::button(s, look)))
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .child(look.strong(&*call.title).truncate())
                .child(look.small(w.link_open).truncate()),
        );
    let address = call.link.clone().unwrap_or_default();
    bar.child(
        look.icon_button(&icons::COPY, w.copy_link)
            .on_press(move |_: &mut Window, tx: &mut rune::Tx| tx.copy(address.to_string()))
            .build(k)
            .key("copy-link"),
    )
}

/// Somebody is not who they were. Said in the chat itself, where it matters.
fn changed(look: &Look, member: &Member, short: bool) -> El {
    let (k, w) = (&look.k, look.w);
    let (check, accept) = (member.person.id.clone(), member.person.id.clone());
    let small = |label| look.button(label).control_size(rune_kit::ControlSize::Small);
    // A small window needs its room for the chat.
    let help = if short { "" } else { w.changed_help };
    let words = format!("{}: {}. {help}", member.person.name, w.changed);
    let buttons = row()
        .flex_wrap()
        .gap(8.0)
        .child(
            small(w.check)
                .on_press(move |s: &mut Window| s.ask(Ask::CheckPerson(check.clone())))
                .build(k)
                .key("changed-check"),
        )
        .child(
            small(w.accept_change)
                .on_press(move |s: &mut Window| s.ask(Ask::AcceptChange(accept.clone())))
                .build(k)
                .key("changed-accept"),
        );
    col().key("changed").role("alert").w_full().px(16.0).py(8.0).child(look.note_with(
        &icons::WARNING,
        words,
        false,
        Some(buttons),
    ))
}

fn lines(s: &Window, look: &Rc<Look>, open: &OpenChat, width: f32, edges: Edges) -> El {
    let sides = (edges.left, edges.right);
    let look2 = look.clone();
    // The line about what came before is a row of its own, so that the rows stay where they are
    // when older ones come in between.
    let rows = col()
        .w_full()
        // VoiceOver would read a log on an iPhone as one thing, without the messages in it.
        .role(if cfg!(target_os = "ios") { "feed" } else { "log" })
        .label(look.w.messages)
        .virtual_rows(
            open.lines.len() + 1,
            58.0,
            |s: &Window, i| match (i, &s.view.open) {
                (1.., Some(open)) => (&*open.lines[i - 1].id.0).into(),
                _ => "top".into(),
            },
            move |s: &Window, i| match (i, &s.view.open) {
                (1.., Some(open)) => line::view(s, &look2, open, i - 1, width, sides),
                (_, Some(open)) => older(&look2, open),
                _ => el(),
            },
        )
        .on_visible_rows(|s: &mut Window, rows| {
            s.saw_lines(rows.start.saturating_sub(1)..rows.end.saturating_sub(1));
            false
        });
    // The outer key is the chat's: another chat is another scroll, which starts at its end.
    let mut area = col().key(format!("in {}", open.id)).w_full().grow(1.0).min_h(0.0).child(
        col()
            .key("lines")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec::stick_bottom())
            .on_at_bottom(|s: &mut Window, on| s.reached_end(on))
            .on_far_from_bottom(120.0, |s: &mut Window, on| s.far_up = on)
            // Few lines stand at the bottom, near where one writes.
            .child(spacer())
            .child(rows)
            .child(el().w_full().h(8.0)),
    );
    if s.far_up {
        let unread =
            s.view.chats.iter().find(|chat| chat.id == open.id).map_or(0, |chat| chat.unread);
        area = area.child(to_newest(look, unread, edges));
    }
    area
}

fn older(look: &Look, open: &OpenChat) -> El {
    let (k, w) = (&look.k, look.w);
    let place = row().w_full().h(56.0).center().gap(8.0).no_scroll_anchor();
    match open.older {
        Older::Loading => place
            .role("status")
            .child(Spinner::new().size(14.0).build(k))
            .child(look.small(w.loading_older)),
        Older::More => place.child(
            look.button(w.load_older)
                .variant(rune_kit::ButtonVariant::GhostMuted)
                .on_press(|s: &mut Window| s.ask_older())
                .build(k)
                .key("load-older"),
        ),
        Older::Beginning => col()
            .w_full()
            .px(24.0)
            .pt(28.0)
            .pb(12.0)
            .gap(3.0)
            .items_center()
            .no_scroll_anchor()
            .child(look.strong(w.beginning))
            .children(
                open.encrypted
                    .then(|| look.small(w.encrypted_help).wrap().align(rune::Align::Center)),
            ),
    }
}

fn to_newest(look: &Look, unread: u32, edges: Edges) -> El {
    let k = &look.k;
    let size = if look.touch { 44.0 } else { 36.0 };
    let mut button = row()
        .key("to-newest")
        .role("button")
        .label(look.w.to_newest)
        .help(look.w.to_newest)
        .focusable(true)
        .press_on_return()
        .pin(None, None, Some(16.0 + edges.right), Some(10.0))
        .h(size)
        .min_w(size)
        .px(8.0)
        .gap(6.0)
        .center()
        .radius(size / 2.0)
        .fill(k.c.layer_01)
        .hover(k.c.hover)
        .border(1.0, k.c.border_base)
        .shadow(3.0, 12.0, rune::Color::BLACK.alpha(0.16))
        .on_press(|s: &mut Window, tx: &mut rune::Tx| s.show_newest(tx))
        .child(look.icon(&icons::DOWN, 20.0, k.c.icon_base));
    if unread > 0 {
        button = button.child(look.strong(unread.to_string()).pr(4.0));
    }
    button
}

/// Always there, empty or not, so that nothing moves when somebody starts writing.
fn typing(look: &Look, open: &OpenChat) -> El {
    row()
        .key("typing")
        .live_region(LiveRegion::Polite)
        .w_full()
        .h(20.0)
        .px(20.0)
        .items_center()
        .child(look.small(look.w.typing(&open.typing)).truncate().shrink())
}

/// What did not even get a line, the first ones of it. The rest follows when those are dealt with.
/// Without a chat it is what was written in chats that I am no longer in.
pub fn unsent(s: &Window, look: &Look, chat: Option<&ChatId>, most: usize) -> Option<El> {
    let (k, w) = (&look.k, look.w);
    let here = s.view.unsent.iter().filter(|(_, what)| match chat {
        Some(chat) => what.chat == *chat,
        None => !s.view.chats.iter().any(|chat| chat.id == what.chat),
    });
    let notes: Vec<_> = here
        .take(most)
        .map(|(number, what)| {
            let number = *number;
            let title = match (chat, &what.edit) {
                (None, _) => w.chat_gone_not_sent,
                (_, Some(_)) => w.change_not_sent,
                _ => w.not_sent,
            };
            let names = what.files.iter().map(|path| path.file_name().unwrap_or_default());
            let names = names.map(|name| name.to_string_lossy().into_owned());
            let pasted = what.pictures.iter().map(|it| it.name.clone());
            let text = what.text.as_ref().map(|text| text.chars().take(160).collect());
            let about: Vec<String> = text.into_iter().chain(pasted).chain(names).collect();
            let small = |key: &'static str, label: &str| {
                look.button(label).control_size(ControlSize::Small).build(k).key(key)
            };
            let buttons = row()
                .flex_wrap()
                .gap(8.0)
                .pt(6.0)
                .children(chat.is_some().then(|| {
                    small("resend", w.again)
                        .on_press(move |s: &mut Window| s.ask(Ask::Resend(number)))
                }))
                .children(what.text.clone().map(|text| {
                    small("copy-unsent", w.copy_text)
                        .on_press(move |_: &mut Window, tx: &mut Tx| tx.copy(text.clone()))
                }))
                .child(
                    small("let-be", w.let_be)
                        .on_press(move |s: &mut Window| s.ask(Ask::Drop(number))),
                );
            let words = format!("{title}: {}", about.join(", "));
            look.note_with(&icons::WARNING, words, true, Some(buttons))
                .key(format!("unsent {number}"))
        })
        .collect();
    (!notes.is_empty()).then(|| {
        col()
            .key("unsent")
            .role("status")
            .live_region(LiveRegion::Polite)
            .w_full()
            .px(12.0)
            .pb(8.0)
            .gap(6.0)
            .children(notes)
    })
}

fn drop_here(look: &Look) -> El {
    let k = &look.k;
    el().key("drop-here")
        .pin(Some(12.0), Some(look.top + 12.0), Some(12.0), Some(12.0))
        .center()
        .radius(k.radius.xl)
        .fill(look.ground().alpha(0.92))
        .border(2.0, k.c.bg_accent)
        .border_dash(8.0, 6.0)
        .child(
            row()
                .gap(10.0)
                .items_center()
                .child(look.icon(&icons::CLIP, 24.0, k.c.text_accent))
                .child(look.title(look.w.drop_here)),
        )
}
