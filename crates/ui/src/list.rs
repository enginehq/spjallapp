//! The list of chats.

use std::rc::Rc;

use rune::{El, ScrollSpec, col, el, row, spacer};
use rune_kit::TextInput;
use spjalla_model::{Ask, Chat, Kind, Person, Standing};

use crate::icons;
use crate::style::{Look, TOP};
use crate::view::{Edges, connection};
use crate::window::{Sheet, Window};

pub fn view(s: &Window, look: &Rc<Look>, me: &Person, edges: Edges, width: f32) -> El {
    let (k, w) = (&look.k, look.w);
    let top = row()
        .key("list-top")
        .w_full()
        .h(TOP + edges.top)
        .pt(edges.top)
        .pl(18.0 + edges.left.max(edges.leading))
        .pr(10.0 + edges.right + edges.trailing)
        .items_center()
        .window_drag()
        .child(look.title(w.chats).role("heading").level(1))
        .child(spacer())
        .child(
            look.icon_button(&icons::COMPOSE, w.new_chat)
                .shortcut(if cfg!(target_vendor = "apple") {
                    "⌘N"
                } else {
                    "Ctrl+N"
                })
                .on_press(|s: &mut Window| s.show(Sheet::NewChat { group: false }))
                .build(k)
                .key("new-chat"),
        );
    let find = TextInput::new(&s.filter)
        .label(w.find_chat)
        .placeholder(w.find_chat)
        .leading_icon(&icons::SEARCH)
        .leading_icon_size(18.0)
        .clear_button()
        .clear_button_label(w.cancel)
        .on_edit(|s: &mut Window| &mut s.filter)
        .on_submit(|s: &mut Window, tx| {
            if let Some(chat) = matching(s).first().map(|i| s.view.chats[*i].clone())
                && chat.standing == Standing::In
            {
                s.filter = Default::default();
                s.pick(&chat.id, tx);
            }
        })
        .build(k)
        .key("find-chat");

    let shown = Rc::new(matching(s));
    let body = if shown.is_empty() {
        let (title, help) = if s.view.chats.is_empty() {
            (w.no_chats, w.no_chats_help)
        } else {
            (w.nothing_found, "")
        };
        col()
            .w_full()
            .grow(1.0)
            .px(24.0)
            .pt(48.0)
            .gap(4.0)
            .items_center()
            .child(look.strong(title))
            .child(look.quiet(help).wrap().align(rune::Align::Center))
    } else {
        let (keys, build, look) = (shown.clone(), shown.clone(), look.clone());
        let labels = shown.clone();
        col()
            .key("chats")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec::default())
            .child(
                col()
                    .w_full()
                    .role("listbox")
                    .label(w.chats)
                    .focus_group()
                    .virtual_rows(
                        shown.len(),
                        66.0,
                        move |s: &Window, i| (&*s.view.chats[keys[i]].id.0).into(),
                        move |s: &Window, i| chat(s, &look, &s.view.chats[build[i]], width),
                    )
                    .virtual_row_labels(move |s: &Window, i| {
                        (&*s.view.chats[labels[i]].name).into()
                    }),
            )
    };

    col()
        .key("list")
        .role("navigation")
        .label(w.chats)
        .w(width)
        .h_full()
        .fill(k.c.bg_deep)
        .child(top)
        .children(connection(s, look))
        .child(
            el().w_full()
                .px(12.0)
                .pb(8.0)
                .pl(12.0 + edges.left)
                .child(find.w_full()),
        )
        .child(body)
        .child(own(s, look, me, edges))
}

/// Which chats the words in the field stand for.
fn matching(s: &Window) -> Vec<usize> {
    let words = s.filter.text.trim().to_lowercase();
    let chats = s.view.chats.iter().enumerate();
    chats
        .filter(|(_, chat)| chat.name.to_lowercase().contains(&words))
        .map(|(i, _)| i)
        .collect()
}

/// Me, at the bottom, where the settings are.
fn own(s: &Window, look: &Look, me: &Person, edges: Edges) -> El {
    let safe = s.view.safety.backup != spjalla_model::Backup::Off
        && s.view.safety.device != spjalla_model::Device::Unconfirmed;
    let mut row = row()
        .key("me")
        .role("button")
        .label(look.w.settings)
        .focusable(true)
        .press_on_return()
        .mx(8.0)
        .mt(6.0)
        .mb(8.0 + edges.bottom)
        .px(10.0)
        .h(if look.touch { 56.0 } else { 48.0 })
        .gap(10.0)
        .items_center()
        .radius(look.k.radius.md)
        .hover(look.k.c.hover)
        .press(look.k.c.pressed)
        .on_press(|s: &mut Window| s.show(Sheet::Settings))
        .child(look.person(s, me, 30.0))
        .child(look.strong(&*me.name).truncate().grow(1.0).shrink());
    if !safe {
        // Quiet, but there until it is seen to.
        row = row.child(
            look.icon(&icons::SHIELD, 20.0, look.k.c.warning.icon)
                .a11y_hidden(),
        );
    }
    row.child(
        look.icon(&icons::SETTINGS, 20.0, look.k.c.icon_muted)
            .a11y_hidden(),
    )
}

fn chat(s: &Window, look: &Look, chat: &Chat, width: f32) -> El {
    let (k, w) = (&look.k, look.w);
    let c = &k.c;
    let open = s.picked.as_ref() == Some(&chat.id);
    let invited = matches!(chat.standing, Standing::Invited { .. });
    let loud = chat.unread > 0 && !chat.muted;

    let mut first = row().w_full().gap(6.0).items_center().child(
        if loud || invited {
            look.strong(&*chat.name)
        } else {
            look.body(&*chat.name)
        }
        .truncate()
        .shrink(),
    );
    if chat.muted {
        first = first.child(look.icon(&icons::BELL_OFF, 16.0, c.icon_faint));
    }
    first = first.child(spacer());
    if let Some(last) = &chat.last {
        first = first.child(look.small(look.now.short(last.at, w)));
    }

    let words = match &chat.standing {
        Standing::Invited { by } => w.invites_you(by.as_ref().map(|p| &*p.name)),
        Standing::In => match &chat.last {
            Some(last) => {
                let from = if last.mine {
                    Some(w.you)
                } else {
                    last.from.as_deref().filter(|_| chat.kind == Kind::Group)
                };
                from.map(|from| format!("{from}: ")).unwrap_or_default() + &last.text
            }
            None => String::new(),
        },
    };
    let mut second = row().w_full().h(20.0).gap(6.0).items_center();
    if chat.call {
        second = second
            .child(look.icon(&icons::PHONE, 16.0, c.text_accent))
            .child(
                look.small(w.in_call)
                    .color(c.text_accent)
                    .truncate()
                    .shrink(),
            );
    } else {
        second = second.child(look.small(words.replace('\n', " ")).truncate().shrink());
    }
    second = second.child(spacer());
    if chat.unread > 0 {
        second = second.child(badge(look, chat));
    }

    let id = chat.id.clone();
    let mut label = format!("{}. {}", chat.name, words);
    if chat.unread > 0 {
        label += &format!(". {}", w.unread(chat.unread));
    }
    if chat.named {
        label += &format!(". {}", w.names_you);
    }
    if chat.call {
        label += &format!(". {}", w.in_call);
    }
    if chat.muted {
        label += &format!(". {}", w.muted);
    }
    let row = row()
        .key("row")
        .role("option")
        .label(label)
        .a11y_selected(open)
        .focus_selected(open)
        .focusable(true)
        .w(width - 16.0)
        .px(10.0)
        .py(9.0)
        .gap(12.0)
        .items_center()
        .radius(k.radius.lg)
        .child(look.face(s, &chat.name, chat.picture.as_ref(), 42.0))
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(1.0)
                .child(first)
                .child(second),
        );
    if !invited {
        let row = if open {
            row.fill(c.pressed)
        } else {
            row.hover(c.hover)
        };
        return el().px(8.0).py(1.0).child(
            row.press_on_return()
                .on_press(move |s: &mut Window, tx: &mut rune::Tx| s.pick(&id, tx)),
        );
    }
    let (yes, no) = (id.clone(), id);
    let answer = row_of_two(
        look.primary(w.accept)
            .control_size(rune_kit::ControlSize::Small)
            .on_press(move |s: &mut Window| s.ask(Ask::Accept(yes.clone())))
            .build(k)
            .key("accept"),
        look.button(w.decline)
            .control_size(rune_kit::ControlSize::Small)
            .on_press(move |s: &mut Window| s.ask(Ask::Decline(no.clone())))
            .build(k)
            .key("decline"),
    );
    // Lined up with the name above it.
    col().px(8.0).pb(8.0).child(row).child(answer.pl(64.0))
}

fn row_of_two(a: El, b: El) -> El {
    row().gap(8.0).child(a).child(b)
}

fn badge(look: &Look, chat: &Chat) -> El {
    let c = &look.k.c;
    // A chat that is not to disturb keeps its number, without the colour.
    let (fill, ink) = if chat.muted && !chat.named {
        (c.bg_button_neutral, c.text_muted)
    } else {
        (c.bg_accent, c.text_contrast)
    };
    let number = if chat.unread > 99 {
        "99+".into()
    } else {
        chat.unread.to_string()
    };
    let number = if chat.named {
        format!("@{number}")
    } else {
        number
    };
    el().h(18.0)
        .min_w(18.0)
        .px(6.0)
        .center()
        .radius(9.0)
        .fill(fill)
        .child(look.small(number).font(look.k.ty.small_medium).color(ink))
}
