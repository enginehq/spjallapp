//! Looking for a chat or a message in a box over the window, where the list of chats has no field for
//! it. The list stays as it is.

use rune::{El, Key, KeyEvent, ScrollSpec, Tx, col, el, row, spacer};
use rune_kit::{TextInput, headless};
use spjallapp_model::{Chat, ChatId, Hit, Standing};

use crate::icons;
use crate::list::{badge, matching, message};
use crate::style::Look;
use crate::window::{Sheet, Window};

/// More chats than anybody looks through at once.
const MOST: usize = 50;

/// The chats in the box.
pub fn chats(s: &Window) -> impl Iterator<Item = &Chat> {
    let found = matching(s, &s.filter.text, false).into_iter().take(MOST);
    found.filter_map(|i| s.view.chats.get(i))
}

enum Found {
    Chat(ChatId),
    Message(Hit),
}

fn all(s: &Window) -> Vec<Found> {
    let messages = s.hits().iter().cloned().map(Found::Message);
    chats(s).map(|chat| Found::Chat(chat.id.clone())).chain(messages).collect()
}

/// The name of one of them for the scrolling.
fn place(i: usize) -> String {
    format!("found-{i}")
}

fn go(s: &mut Window, to: Found, tx: &mut Tx) {
    match to {
        Found::Message(hit) => {
            s.hide();
            s.pick_message(&hit, tx);
        }
        Found::Chat(id) if s.invites(&id).is_some() => s.show(Sheet::Invited(id)),
        Found::Chat(id) => {
            s.hide();
            s.pick(&id, tx);
        }
    }
}

/// The keys that go through what was found. Whether this was one of them.
fn key(s: &mut Window, key: &KeyEvent, tx: &mut Tx) -> bool {
    if key.mods != rune::Mods::default() || s.filter.is_composing() {
        return false;
    }
    if !matches!(key.key, Key::Up | Key::Down | Key::Enter) {
        return false;
    }
    let mut all = all(s);
    if all.is_empty() {
        return true;
    }
    let now = s.found_at.min(all.len() - 1);
    match key.key {
        Key::Up => s.found_at = (now + all.len() - 1) % all.len(),
        Key::Down => s.found_at = (now + 1) % all.len(),
        _ => {
            let to = all.swap_remove(now);
            // Those still on show may belong to words that are not in the field any more.
            if !matches!(to, Found::Message(_)) || s.first_hit().is_some() {
                go(s, to, tx);
            }
            return true;
        }
    }
    tx.scroll_into_view(place(s.found_at));
    true
}

pub fn view(s: &Window, look: &Look, (wide, height): (f32, f32), over: &mut Vec<El>) {
    let (k, w, c) = (&look.k, look.w, &look.k.c);
    let field = TextInput::new(&s.filter)
        .label(w.find_chat)
        .placeholder(w.find_chat)
        .leading_icon(&icons::SEARCH)
        .leading_icon_size(18.0)
        .on_edit(|s: &mut Window| &mut s.filter)
        .on_change(|s: &mut Window, tx| s.search_typed(tx))
        .on_key_preview(|s: &mut Window, event, tx| key(s, event, tx))
        .build(k)
        .key("find-words")
        .w_full();

    let hits = s.hits();
    let chats: Vec<_> = chats(s).collect();
    let count = chats.len();
    let now = s.found_at.min((count + hits.len()).saturating_sub(1));
    // A finger points at what it wants.
    let mark =
        |i: usize, line: El| if i == now && !look.touch { line.fill(look.picked()) } else { line };
    let rows = chats.into_iter().enumerate().map(|(i, chat)| {
        let id = chat.id.clone();
        let line = one(s, look, chat).a11y_selected(i == now);
        let line =
            line.on_press(move |s: &mut Window, tx: &mut Tx| go(s, Found::Chat(id.clone()), tx));
        el().key(place(i)).w_full().child(mark(i, line))
    });
    let mut found = col().w_full().px(8.0).pb(8.0);
    if count + hits.len() == 0 {
        let words = if s.view.chats.is_empty() { w.no_chats } else { w.nothing_found };
        found = found.items_center().py(20.0).child(look.quiet(words));
    }
    if count > 0 {
        found = found.child(col().w_full().role("listbox").label(w.chats).children(rows));
    }
    if !hits.is_empty() {
        let title = look.section(w.messages).role("heading").level(2);
        let rows = hits.iter().enumerate().map(|(i, hit)| {
            let (i, to) = (count + i, hit.clone());
            let line = message(s, look, hit, &s.view.said.words).a11y_selected(i == now);
            let line = line
                .on_press(move |s: &mut Window, tx: &mut Tx| go(s, Found::Message(to.clone()), tx));
            el().key(place(i)).w_full().child(mark(i, line))
        });
        found = found
            .child(el().px(10.0).pt(12.0).pb(4.0).child(title))
            .child(col().w_full().role("listbox").label(w.messages).children(rows));
    }

    // It stays where it is while more or less is found.
    let top = (height * 0.14).max(look.high + 16.0);
    let room = (height - top - look.low - 24.0).clamp(160.0, 520.0);
    let panel = col()
        .w_full()
        .max_w(wide.min(520.0))
        .max_h(room)
        .radius(k.radius.xl)
        .fill(c.layer_01)
        .border(1.0, c.border_base)
        .token_motion(k.motion.overlay)
        .child(el().w_full().padding(12.0).child(field))
        .child(
            col()
                .key("found")
                .w_full()
                .min_h(0.0)
                .shrink()
                .scroll(ScrollSpec::default())
                .child(found),
        );
    headless::Dialog::new("find-sheet")
        .open(true)
        .label(w.find_chat)
        .scrim(el().fill(c.scrim).token_motion(k.motion.overlay))
        .layer_box(col().items_center().px(12.0).pt(top))
        .content(k.elevate(panel, &k.elevation.overlay))
        .on_close(Window::hide)
        .build(over);
}

fn one(s: &Window, look: &Look, chat: &Chat) -> El {
    let (k, w, c) = (&look.k, look.w, &look.k.c);
    let invited = matches!(chat.standing, Standing::Invited { .. });
    let mut label = chat.name.to_string();
    if invited {
        label += &format!(". {}", w.invitation);
    }
    if chat.unread > 0 {
        label += &format!(". {}", w.unread(chat.unread));
    }
    if chat.archived {
        label += &format!(". {}", w.archived);
    }
    row()
        .role("option")
        .label(label)
        .focusable(true)
        .press_on_return()
        .w_full()
        .h(48.0)
        .px(10.0)
        .gap(12.0)
        .items_center()
        .radius(k.radius.md)
        .hover(c.hover)
        .press(c.pressed)
        .child(look.face(s, &chat.name, chat.picture.as_ref(), 32.0))
        .child(look.body(&*chat.name).truncate().shrink())
        .child(spacer())
        .children(invited.then(|| look.small(w.invitation).color(c.text_accent)))
        .children(chat.archived.then(|| look.icon(&icons::ARCHIVE, 16.0, c.icon_faint)))
        .children((chat.unread > 0).then(|| badge(look, chat)))
}
