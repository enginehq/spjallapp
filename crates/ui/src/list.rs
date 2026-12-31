//! The list of chats.

use std::rc::Rc;

use rune::{
    El, Haptic, ImpactStrength, PointerEvent, PointerKind, PointerPress, ScrollSpec, Tx, col, el,
    row, spacer,
};
use rune_kit::{Menu, MenuItem, TextInput};
use spjallapp_model::{Ask, Chat, Hit, Kind, Line, Person, Standing};

use crate::chat::{to_call, unconfirmed, unsent};
use crate::style::Look;
use crate::view::{Edges, connection};
use crate::window::{Sheet, Window};
use crate::{icons, past, sidebar};

pub fn view(s: &Window, look: &Rc<Look>, me: &Person, edges: Edges, width: f32) -> El {
    let (k, w) = (&look.k, look.w);
    let narrow = s.narrow.get();
    let faces = !narrow && s.theme().sidebar.faces;
    let top = row()
        .key("list-top")
        .w_full()
        .h(look.top + edges.top)
        .pt(edges.top)
        .pl(if s.archived || !narrow { 6.0 } else { 18.0 } + edges.left.max(edges.leading))
        .pr(10.0 + edges.right + edges.trailing)
        .gap(if s.archived { 4.0 } else { 0.0 })
        .items_center()
        .window_drag()
        .children(s.archived.then(|| {
            look.icon_button(&icons::BACK, w.back)
                .on_press(|s: &mut Window| s.show_archived(false))
                .build(k)
                .key("archived-back")
        }))
        // Beside a chat it needs no name.
        .children((s.archived || narrow).then(|| {
            look.title(if s.archived { w.archived } else { w.chats }).role("heading").level(1)
        }))
        .children((!s.archived && !narrow).then(|| sidebar::button(s, look)))
        .child(spacer())
        .child(past::button(s, look))
        .child(
            look.icon_button(&icons::COMPOSE, w.new_chat)
                .shortcut(if cfg!(target_vendor = "apple") { "⌘N" } else { "Ctrl+N" })
                .on_press(|s: &mut Window| s.show(Sheet::NewChat { group: false }))
                .build(k)
                .key("new-chat"),
        );
    let top = if faces {
        // The window's own buttons take it on a Mac.
        el().key("list-top").w_full().h(look.top + edges.top).window_drag()
    } else {
        top
    };
    let find = TextInput::new(&s.filter)
        .label(w.find_chat)
        .placeholder(w.find_chat)
        .leading_icon(&icons::SEARCH)
        .leading_icon_size(18.0)
        .clear_button()
        .clear_button_label(w.clear)
        .on_edit(|s: &mut Window| &mut s.filter)
        .on_change(|s: &mut Window, tx| s.search_typed(tx))
        // The kit draws the button, and leaves what it does to us.
        .on_action(|s: &mut Window, tx| {
            s.filter = Default::default();
            s.search = None;
            tx.focus("find-chat", false);
        })
        .on_submit(|s: &mut Window, tx| {
            if let Some(chat) =
                matching(s, &s.filter.text, s.archived).first().map(|i| s.view.chats[*i].clone())
                && chat.standing == Standing::In
            {
                s.filter = Default::default();
                s.pick(&chat.id, tx);
            } else if let Some(hit) = s.first_hit().cloned() {
                s.pick_message(&hit, tx);
            }
        })
        .build(k)
        .key("find-chat");

    // Faces are not looked through, nor is a list with the box for that over it.
    let words = if faces || s.sheet == Some(Sheet::Find) { "" } else { s.filter.text.trim() };
    let shown = Rc::new(matching(s, words, s.archived));
    let known = !s.view.chats.is_empty() || s.view.line == Line::Online;
    let hits = if words.is_empty() { &[] } else { s.hits() };
    let away = put_away(s, look, words, edges, faces);
    let body = if faces && shown.is_empty() && away.is_none() {
        el().key("chats").w_full().grow(1.0)
    } else if shown.is_empty() && hits.is_empty() && away.is_none() {
        let (title, help) = if s.view.chats.is_empty() {
            (w.no_chats, w.no_chats_help)
        } else if s.archived && words.is_empty() {
            (w.no_archived, "")
        } else {
            (w.nothing_found, "")
        };
        col()
            .w_full()
            .grow(1.0)
            .pl(24.0 + edges.left)
            .pr(24.0 + edges.right)
            .pt(48.0)
            .gap(4.0)
            .items_center()
            .child(look.strong(title))
            .child(look.quiet(help).wrap().align(rune::Align::Center))
    } else {
        let (keys, build, look) = (shown.clone(), shown.clone(), look.clone());
        // Clear of what the system has at the sides: a phone's camera, when it lies on its side.
        let sides = (edges.left, edges.right);
        let (labels, seen) = (shown.clone(), shown.clone());
        let found = (!hits.is_empty()).then(|| messages(s, &look, hits, sides));
        col()
            .key("chats")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec::default())
            .children(away)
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
                        move |s: &Window, i| {
                            chat(s, &look, &s.view.chats[build[i]], width, sides, faces)
                        },
                    )
                    .on_visible_rows(move |s: &mut Window, rows| {
                        let all = seen.get(rows).unwrap_or_default().iter();
                        let chats = all.filter_map(|i| Some(s.view.chats.get(*i)?.id.clone()));
                        let chats = chats.collect();
                        s.saw_chats(chats);
                        false
                    })
                    .virtual_row_labels(move |s: &Window, i| {
                        (&*s.view.chats[labels[i]].name).into()
                    }),
            )
            .children(found)
    };

    let list = col()
        .key("list")
        .role("navigation")
        .label(w.chats)
        .w(width)
        .h_full()
        .fill(k.c.bg_deep)
        .child(top);
    if faces {
        return list
            .child(tools(s, look).pl(edges.left))
            .child(body)
            .child(own(s, look, me, edges, true));
    }
    list.children(connection(s, look))
        .children(unconfirmed(s, look, edges, 12.0))
        // In a chat, it is above the lines.
        .children(s.picked.is_none().then(|| to_call(s, look)).flatten())
        .child(
            el().key("find-place")
                .w_full()
                .px(12.0)
                .pb(8.0)
                .pl(12.0 + edges.left)
                .pr(12.0 + edges.right)
                .child(find.w_full()),
        )
        .child(body)
        // Until the server is there or the first chat is, no chat is known to be gone.
        .children(known.then(|| unsent(s, look, None, 1)).flatten())
        .child(own(s, look, me, edges, false))
}

/// What is above the faces, when there are only those.
fn tools(s: &Window, look: &Look) -> El {
    let (k, w) = (&look.k, look.w);
    let find = look
        .icon_button(&icons::SEARCH, w.find_chat)
        .shortcut(if cfg!(target_vendor = "apple") { "⌘K" } else { "Ctrl+K" })
        .on_press(|s: &mut Window| s.show(Sheet::Find))
        .build(k)
        .key("find");
    if s.archived {
        let back = look.icon_button(&icons::BACK, w.back);
        let back = back.on_press(|s: &mut Window| s.show_archived(false)).build(k);
        return col().key("tools").w_full().items_center().pb(8.0).child(back.key("archived-back"));
    }
    let new = look
        .icon_button(&icons::COMPOSE, w.new_chat)
        .on_press(|s: &mut Window| s.new_chat())
        .build(k)
        .key("new-chat");
    let all = [find, past::button(s, look), new];
    col().key("tools").w_full().items_center().gap(2.0).pb(8.0).children(all)
}

/// Messages with the words in the field.
fn messages(s: &Window, look: &Look, hits: &[Hit], (left, right): (f32, f32)) -> El {
    let title = el()
        .pl(18.0)
        .pt(14.0)
        .pb(4.0)
        .child(look.section(look.w.messages).role("heading").level(2));
    let hits = hits.iter().map(|hit| {
        let to = hit.clone();
        message(s, look, hit, &s.view.said.words)
            .on_press(move |s: &mut Window, tx: &mut rune::Tx| s.pick_message(&to, tx))
    });
    let hits = hits.map(padded);
    col()
        .key("messages")
        .w_full()
        .pl(left)
        .pr(right)
        .pb(8.0)
        .child(title)
        .child(col().w_full().role("listbox").label(look.w.messages).focus_group().children(hits))
}

fn padded(row: El) -> El {
    el().w_full().px(8.0).py(1.0).child(row)
}

/// A message in a list of them, from the first of the `words` in it on. Whoever draws it says where a
/// press leads.
pub fn message(s: &Window, look: &Look, hit: &Hit, words: &str) -> El {
    let (k, w) = (&look.k, look.w);
    let chat = s.view.chats.iter().find(|chat| chat.id == hit.chat);
    let (name, picture) = chat.map_or(("", None), |chat| (&*chat.name, chat.picture.as_ref()));
    // In a private chat its name says who it was.
    let from = match chat.map(|chat| chat.kind) {
        _ if hit.mine => format!("{}: ", w.you),
        Some(Kind::Private) => String::new(),
        _ => format!("{}: ", hit.from),
    };
    let text = around(&hit.text, words);
    let first = row()
        .w_full()
        .gap(6.0)
        .items_center()
        .child(look.body(name).truncate().shrink())
        .child(spacer())
        .child(look.small(look.now.short(hit.at, w)));
    row()
        .key(hit.message.to_string())
        .role("option")
        .label(format!("{name}. {from}{}", hit.text))
        .focusable(true)
        .press_on_return()
        .w_full()
        .px(10.0)
        .py(8.0)
        .gap(12.0)
        .items_center()
        .radius(k.radius.md)
        .hover(k.c.hover)
        .press(k.c.pressed)
        .child(look.face(s, name, picture, 42.0))
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(1.0)
                .child(first)
                .child(look.small(format!("{from}{text}")).truncate()),
        )
}

/// The part of a long message where the first of the words is.
fn around(text: &str, words: &str) -> String {
    const BEFORE: usize = 12;
    let Some(word) = words.split_whitespace().next() else {
        return text.into();
    };
    let small: Vec<_> = text.chars().flat_map(char::to_lowercase).collect();
    let word: Vec<_> = word.chars().flat_map(char::to_lowercase).collect();
    let at = small.windows(word.len()).position(|part| *part == *word);
    match at {
        // As many letters as there were, or the place is not the same in both.
        Some(at) if at > BEFORE + 8 && small.len() == text.chars().count() => {
            let part: String = text.chars().skip(at - BEFORE).collect();
            // From the beginning of a word.
            let part = part.split_once(' ').map_or(&*part, |(_, rest)| rest);
            format!("…{part}")
        }
        _ => text.into(),
    }
}

/// Which chats the words stand for. Without words, those that are not put away, or only
/// those that are.
pub fn matching(s: &Window, words: &str, archived: bool) -> Vec<usize> {
    let words = words.trim().to_lowercase();
    let chats = s.view.chats.iter().enumerate();
    let mut chats: Vec<_> = chats
        .filter(|(_, chat)| match words.is_empty() {
            true => chat.archived == archived,
            false => chat.name.to_lowercase().contains(&words),
        })
        .collect();
    // Within each half they stay in the order they came in.
    chats.sort_by_key(|(_, chat)| !chat.pinned);
    chats.into_iter().map(|(i, _)| i).collect()
}

/// The way to the chats that are put away, on top of the others.
fn put_away(s: &Window, look: &Look, words: &str, edges: Edges, faces: bool) -> Option<El> {
    let away = s.view.chats.iter().filter(|chat| chat.archived);
    let (count, waiting) =
        away.fold((0, 0), |(all, new), chat| (all + 1, new + (chat.unread > 0) as usize));
    if count == 0 || s.archived || !words.is_empty() {
        return None;
    }
    let (k, w, c) = (&look.k, look.w, &look.k.c);
    let label = format!(
        "{}. {}",
        w.archived,
        if waiting > 0 { w.unread(waiting as u32) } else { count.to_string() }
    );
    if faces {
        let button = look.icon_button(&icons::ARCHIVE, &label);
        let button = button.on_press(|s: &mut Window| s.show_archived(true));
        let button = button.build(k).key("archived");
        return Some(el().w_full().pl(edges.left).justify_center().pb(2.0).child(button));
    }
    // How many of them have something new, or how many there are.
    let (number, ink) = match waiting {
        0 => (count, c.text_muted),
        new => (new, c.text_accent),
    };
    let row = row()
        .key("archived")
        .role("button")
        .label(label)
        .focusable(true)
        .press_on_return()
        .w_full()
        .h(if look.touch { 48.0 } else { 38.0 })
        .px(10.0)
        .gap(12.0)
        .items_center()
        .radius(k.radius.lg)
        .hover(c.hover)
        .press(c.pressed)
        .on_press(|s: &mut Window| s.show_archived(true))
        .child(el().w(42.0).justify_center().child(look.icon(&icons::ARCHIVE, 20.0, c.icon_muted)))
        .child(look.body(w.archived).color(c.text_muted).grow(1.0))
        .child(look.small(number.to_string()).font(k.ty.small_medium).color(ink));
    Some(el().w_full().pl(8.0 + edges.left).pr(8.0 + edges.right).py(1.0).child(row))
}

/// What can be done with a chat in the list, where it was pressed.
pub fn menu(s: &Window, look: &Look, over: &mut Vec<El>) {
    let Some((id, (x, y))) = &s.chat_menu else { return };
    let Some(chat) = s.view.chats.iter().find(|chat| chat.id == *id) else { return };
    let w = look.w;
    let ask = |label: &str, icon, key: &str, ask: Ask| {
        MenuItem::new(label).icon(icon).key(key).on_select(move |s: &mut Window| {
            s.chat_menu = None;
            s.ask(ask.clone());
        })
    };
    let (pinned, archived) = (chat.pinned, chat.archived);
    let quiet = {
        let id = id.clone();
        let icon = if chat.muted { &icons::BELL_OFF } else { &icons::BELL };
        MenuItem::new(w.notifications)
            .icon(icon)
            .key("chat-mute")
            .on_select(move |s: &mut Window| s.show(Sheet::Mute(id.clone())))
    };
    Menu::new("chat-menu")
        .label(&*chat.name)
        .open(true)
        .at(*x, *y)
        .min_width(190.0)
        .on_close(|s: &mut Window| s.chat_menu = None)
        .item(ask(
            if pinned { w.unpin } else { w.pin_chat },
            &icons::PIN,
            "chat-pin",
            Ask::Pin(id.clone(), !pinned),
        ))
        .item(ask(
            if archived { w.unarchive } else { w.archive },
            &icons::ARCHIVE,
            "chat-archive",
            Ask::Archive(id.clone(), !archived),
        ))
        .item(quiet)
        .build_overlay(&look.k, over);
}

/// How long a chat is quiet, in a few words.
pub fn how_quiet(look: &Look, chat: &Chat) -> String {
    match (chat.muted, chat.muted_until) {
        (false, _) => look.w.on.into(),
        (true, Some(until)) => look.w.off_until(&look.now.until(until, look.w)),
        (true, None) => look.w.off.into(),
    }
}

/// Me, at the bottom, where the settings are.
fn own(s: &Window, look: &Look, me: &Person, edges: Edges, faces: bool) -> El {
    let waits = s.waits();
    let c = &look.k.c;
    // Quiet, but there until it is seen to.
    let waiting = waits.map(|words| {
        row()
            .gap(4.0)
            .items_center()
            .child(look.icon(&icons::WARNING, look.k.text_size(14.0), c.warning.icon).a11y_hidden())
            .child(look.small(words).color(c.warning.fg).truncate().shrink())
    });
    let label: String =
        waits.map_or(look.w.settings.into(), |words| format!("{}: {words}", look.w.settings));
    let row = row()
        .key("me")
        .role("button")
        .label(label.clone())
        .focusable(true)
        .press_on_return()
        .ml(8.0 + edges.left)
        .mr(8.0 + edges.right)
        .mt(6.0)
        .mb(8.0 + edges.bottom)
        .px(10.0)
        .h(if look.touch { 56.0 } else { 48.0 })
        .gap(10.0)
        .items_center()
        .radius(look.k.radius.md)
        .hover(look.k.c.hover)
        .press(look.k.c.pressed)
        .on_press(|s: &mut Window| s.open_settings());
    if faces {
        let mark = waits.map(|_| on_face(sign(look, &icons::WARNING, c.warning.icon)));
        let face = el().child(look.person(s, me, 30.0)).children(mark);
        return row.justify_center().help(label).child(face);
    }
    row.child(look.person(s, me, 30.0))
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .child(look.strong(&*me.name).truncate())
                .children(waiting),
        )
        .child(look.icon(&icons::SETTINGS, 20.0, c.icon_muted).a11y_hidden())
}

/// An icon for [`on_face`], which is not seen on every face.
fn sign(look: &Look, icon: &'static rune::Icon, color: rune::Color) -> El {
    let round = el().size(20.0, 20.0).radius(10.0).fill(look.k.c.layer_01).center();
    round.child(look.icon(icon, 14.0, color))
}

/// Something small at the corner of a face.
fn on_face(mark: El) -> El {
    el().a11y_hidden().pin(None, Some(-4.0), Some(-6.0), None).child(mark)
}

fn chat(
    s: &Window,
    look: &Look,
    chat: &Chat,
    width: f32,
    (left, right): (f32, f32),
    faces: bool,
) -> El {
    let (k, w) = (&look.k, look.w);
    let c = &k.c;
    let open = s.picked.as_ref() == Some(&chat.id);
    let invited = matches!(chat.standing, Standing::Invited { .. });
    let loud = chat.unread > 0 && !chat.muted;

    let mut first = row().w_full().gap(6.0).items_center().child(
        if loud || invited { look.strong(&*chat.name) } else { look.body(&*chat.name) }
            .truncate()
            .shrink(),
    );
    if chat.pinned {
        first = first.child(look.icon(&icons::PIN, 15.0, c.icon_faint));
    }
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
    let unsent = s.view.unsent.iter().any(|(_, what)| what.chat == chat.id);
    // Without a second line the name stands beside the middle of the face.
    let more = unsent || chat.call || !words.is_empty() || chat.unread > 0;
    let mut second = row().w_full().h(20.0).gap(6.0).items_center();
    if unsent {
        second = second
            .child(look.icon(&icons::WARNING, 16.0, c.danger.icon))
            .child(look.small(w.not_sent).color(c.danger.fg).truncate().shrink());
    } else if chat.call {
        second = second
            .child(look.icon(&icons::PHONE, 16.0, c.text_accent))
            .child(look.small(w.in_call).color(c.text_accent).truncate().shrink());
    } else {
        second = second.child(look.small(words.replace('\n', " ")).truncate().shrink());
    }
    second = second.child(spacer());
    if chat.unread > 0 {
        second = second.child(badge(look, chat));
    }

    let id = chat.id.clone();
    let mut label = chat.name.to_string();
    if !words.is_empty() {
        label += &format!(". {words}");
    }
    if chat.unread > 0 {
        label += &format!(". {}", w.unread(chat.unread));
    }
    if chat.named {
        label += &format!(". {}", w.names_you);
    }
    if unsent {
        label += &format!(". {}", w.not_sent);
    }
    if chat.call {
        label += &format!(". {}", w.in_call);
    }
    if chat.muted {
        label += &format!(". {}", w.muted);
    }
    if chat.pinned {
        label += &format!(". {}", w.pinned);
    }
    let row = row()
        .key("row")
        .role("option")
        .label(label.clone())
        .a11y_selected(open)
        .focus_selected(open)
        .focusable(true)
        .w(width - 16.0 - left - right)
        .px(10.0)
        .py(9.0)
        .gap(12.0)
        .items_center()
        .radius(k.radius.lg);
    let face = look.face(s, &chat.name, chat.picture.as_ref(), 42.0);
    let row = if faces {
        let mark = if unsent {
            Some(sign(look, &icons::WARNING, c.danger.icon))
        } else if chat.unread > 0 {
            Some(badge(look, chat))
        } else if chat.call {
            Some(sign(look, &icons::PHONE, c.text_accent))
        } else {
            invited.then(|| sign(look, &icons::PLUS, c.text_accent))
        };
        row.justify_center().help(label).child(el().child(face).children(mark.map(on_face)))
    } else {
        let words = col().grow(1.0).shrink().min_w(0.0).gap(1.0);
        row.child(face).child(words.child(first).children(more.then_some(second)))
    };
    if invited && faces {
        // It is answered where there is room for the words.
        let row = row.hover(c.hover).press_on_return();
        let row = row.on_press(move |s: &mut Window| s.show(Sheet::Invited(id.clone())));
        return el().pl(8.0 + left).pr(8.0 + right).py(1.0).child(row);
    }
    if !invited {
        let row = if open { row.fill(c.pressed) } else { row.hover(c.hover) };
        let (menu, held) = (id.clone(), id.clone());
        let row = row
            .on_secondary_press(move |s: &mut Window, at: PointerPress, _: &mut Tx| {
                s.chat_menu = Some((menu.clone(), (at.x, at.y)));
            })
            .long_press_pointer_kinds([PointerKind::Touch])
            .on_long_press(move |s: &mut Window, at: PointerEvent, tx: &mut Tx| {
                s.chat_menu = Some((held.clone(), (at.window_x, at.window_y)));
                tx.haptic(Haptic::Impact(ImpactStrength::Medium));
            });
        return el().pl(8.0 + left).pr(8.0 + right).py(1.0).child(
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
    col().pl(8.0 + left).pr(8.0 + right).pb(8.0).child(row).child(answer.pl(64.0))
}

fn row_of_two(a: El, b: El) -> El {
    row().gap(8.0).child(a).child(b)
}

pub fn badge(look: &Look, chat: &Chat) -> El {
    let c = &look.k.c;
    // A chat that is not to disturb keeps its number, without the colour.
    let (fill, ink) = if chat.muted && !chat.named {
        (c.bg_button_neutral, c.text_muted)
    } else {
        (c.bg_accent, c.text_contrast)
    };
    let number = if chat.unread > 99 { "99+".into() } else { chat.unread.to_string() };
    let number = if chat.named { format!("@{number}") } else { number };
    // As large as the letters are.
    let size = look.k.text_size(18.0);
    el().h(size)
        .min_w(size)
        .px(6.0)
        .center()
        .radius(size / 2.0)
        .fill(fill)
        .child(look.small(number).font(look.k.ty.small_medium).color(ink))
}
