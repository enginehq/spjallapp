//! The open chat: its top bar, its lines, and where one writes.

use std::rc::Rc;
use std::sync::Arc;

use rune::{El, LiveRegion, ScrollSpec, col, el, row, spacer};
use rune_kit::Spinner;
use spjalla_model::{Ask, ChatId, Kind, Member, Older, OpenChat, Trust};

use crate::call::{self, CallAsk};
use crate::style::{Look, TOP};
use crate::view::Edges;
use crate::window::Window;
use crate::{composer, icons, line};

pub fn view(
    s: &Window,
    look: &Rc<Look>,
    edges: Edges,
    (width, height): (f32, f32),
    narrow: bool,
) -> El {
    let pane = col().key("chat").role("main").w(width).h_full().min_w(0.0);
    let Some(picked) = &s.picked else {
        return pane
            .child(el().w_full().h(TOP + edges.top).window_drag())
            .child(
                el().w_full()
                    .grow(1.0)
                    .center()
                    .pb(TOP)
                    .child(look.quiet(look.w.choose_chat)),
            );
    };
    let Some(open) = s.open() else {
        let opening = row()
            .gap(10.0)
            .items_center()
            .child(Spinner::new().size(16.0).build(&look.k))
            .child(look.quiet(look.w.opening));
        return pane
            .child(top(s, look, picked, None, edges, narrow))
            .child(el().w_full().grow(1.0).center().pb(TOP).child(opening));
    };

    let mut pane = pane
        .on_drop_files(|s: &mut Window, paths, tx| {
            s.dropping = false;
            s.attach(paths);
            tx.focus("write", false);
        })
        .on_drop_hover(|s: &mut Window, on, _| s.dropping = on)
        .child(top(s, look, picked, Some(open), edges, narrow));
    let here = s.calls.current.as_ref().filter(|call| call.chat == open.id);
    if let Some(call) = here {
        let room = height - TOP - edges.top;
        let room = if s.call_big {
            room - edges.bottom
        } else {
            (room * if room > 600.0 { 0.5 } else { 0.4 }).clamp(170.0, 460.0)
        };
        pane = pane.child(call::panel(
            s,
            look,
            call,
            (width, room),
            if s.call_big { edges.bottom } else { 0.0 },
        ));
        if s.call_big {
            return pane;
        }
    } else {
        pane = pane.children(call_bar(s, look, open));
    }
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
        .child(composer::view(s, look, edges, width));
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
        .h(TOP + edges.top)
        .pt(edges.top)
        .pl(if narrow { 6.0 } else { 18.0 } + edges.left.max(edges.leading))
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
    let mut under = row().gap(4.0).items_center();
    if let Some(open) = open {
        under = under
            .child(
                look.icon(
                    if open.encrypted {
                        &icons::LOCK
                    } else {
                        &icons::LOCK_OPEN
                    },
                    14.0,
                    if open.encrypted {
                        k.c.icon_muted
                    } else {
                        k.c.warning.icon
                    },
                )
                .a11y_hidden(),
            )
            .child(look.small(under_name(look, open)).truncate().shrink());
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
        // The window's buttons and a face leave a narrow window no room for the name.
        .children(
            (!narrow || edges.leading == 0.0).then(|| look.face(s, &name, picture.as_ref(), 34.0)),
        )
        .child(
            col()
                .shrink()
                .min_w(0.0)
                .child(look.strong(&*name).truncate())
                .child(under),
        );
    bar = bar.child(who).child(spacer());
    let Some(open) = open else { return bar };
    if s.calls.current.is_none() && open.call.is_none() {
        for (icon, label, video) in [
            (&icons::PHONE, w.voice_call, false),
            (&icons::CAMERA, w.video_call, true),
        ] {
            let chat = id.clone();
            bar = bar.child(
                look.icon_button(icon, label)
                    .on_press(move |s: &mut Window| {
                        s.ask_call(CallAsk::Start {
                            chat: chat.clone(),
                            video,
                        })
                    })
                    .build(k)
                    .key(if video { "video-call" } else { "call" }),
            );
        }
    }
    bar.child(
        look.icon_button(&icons::INFO, w.details)
            .pressed(s.details)
            .on_press(|s: &mut Window| s.show_details(!s.details))
            .build(k)
            .key("details-button"),
    )
}

fn under_name(look: &Look, open: &OpenChat) -> String {
    if !open.encrypted {
        return look.w.members(open.members.len());
    }
    match open.kind {
        Kind::Private => look.w.encrypted.into(),
        Kind::Group => {
            let there = open.members.iter().filter(|m| !m.invited).count();
            format!("{} · {}", look.w.members(there), look.w.encrypted)
        }
    }
}

/// Somebody is in a call here, or I am in one elsewhere.
fn call_bar(s: &Window, look: &Look, open: &OpenChat) -> Option<El> {
    let (k, w) = (&look.k, look.w);
    let (words, button) = if let Some(call) = &open.call {
        let names: Vec<_> = call.who.iter().map(|p| p.name.clone()).collect();
        let id = open.id.clone();
        let join = look
            .primary(w.join)
            .control_size(rune_kit::ControlSize::Small)
            .on_press(move |s: &mut Window| s.ask_call(CallAsk::Join(id.clone())));
        (w.in_call(&names), join.build(k).key("join"))
    } else {
        let call = s.calls.current.as_ref()?;
        let id = call.chat.clone();
        let back = look
            .primary(w.to_call)
            .control_size(rune_kit::ControlSize::Small)
            .on_press(move |s: &mut Window, tx: &mut rune::Tx| s.pick(&id, tx));
        (call.title.to_string(), back.build(k).key("to-call"))
    };
    Some(
        row()
            .key("call-bar")
            .role("status")
            .w_full()
            .px(20.0)
            .py(8.0)
            .gap(10.0)
            .items_center()
            .fill(look.bubble(true))
            .child(
                look.icon(&icons::PHONE, 20.0, k.c.text_accent)
                    .a11y_hidden(),
            )
            .child(look.strong(words).truncate().grow(1.0).shrink())
            .child(button),
    )
}

/// Somebody is not who they were. Said in the chat itself, where it matters.
fn changed(look: &Look, member: &Member, short: bool) -> El {
    let (k, w) = (&look.k, look.w);
    let (check, accept) = (member.person.id.clone(), member.person.id.clone());
    let small = |label| {
        look.button(label)
            .control_size(rune_kit::ControlSize::Small)
    };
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
    col()
        .key("changed")
        .role("alert")
        .w_full()
        .px(16.0)
        .py(8.0)
        .child(look.note_with(&icons::WARNING, words, false, Some(buttons)))
}

fn lines(s: &Window, look: &Rc<Look>, open: &OpenChat, width: f32, edges: Edges) -> El {
    let sides = (edges.left, edges.right);
    let look2 = look.clone();
    // The line about what came before is a row of its own, so that the rows stay where they are
    // when older ones come in between.
    let rows = col()
        .w_full()
        .role("log")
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
    let mut area = col()
        .key(format!("in {}", open.id))
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(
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
        let unread = s
            .view
            .chats
            .iter()
            .find(|chat| chat.id == open.id)
            .map_or(0, |chat| chat.unread);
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
            .children(open.encrypted.then(|| {
                look.small(w.encrypted_help)
                    .wrap()
                    .align(rune::Align::Center)
            })),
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

fn drop_here(look: &Look) -> El {
    let k = &look.k;
    el().key("drop-here")
        .pin(Some(12.0), Some(TOP + 12.0), Some(12.0), Some(12.0))
        .center()
        .radius(k.radius.xl)
        .fill(k.c.bg_base.alpha(0.92))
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
