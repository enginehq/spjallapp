//! A small emoji picker, for reactions and for text.

use rune::{El, ScrollSpec, Tx, col, el, row, text};
use rune_kit::Popover;
use spjallapp_model::{Ask, LineId};

use crate::icons;
use crate::style::Look;
use crate::window::{EmojiFor, Window};

/// What people answer with, first.
const OFTEN: [&str; 8] = ["👍", "❤️", "😂", "🎉", "😮", "😢", "🙏", "✅"];

/// The system's own picker has them all; these are the ones worth having near.
const MORE: &[&str] = &[
    "😀", "😄", "😁", "😅", "🤣", "🙂", "😉", "😊", "😇", "🥰", "😍", "😘", "😋", "😜", "🤪", "🤗",
    "🤔", "🫡", "🤨", "😐", "😏", "🙄", "😬", "😌", "😴", "😎", "🤓", "🥳", "😕", "🙁", "😳", "🥺",
    "😭", "😤", "😡", "🤯", "😱", "🤒", "🤢", "🤡", "👻", "💀", "🤖", "👋", "👌", "🤞", "🤘", "👈",
    "👉", "👆", "👇", "👎", "👏", "🙌", "🤝", "💪", "👀", "🧠", "🧡", "💛", "💚", "💙", "💜", "🖤",
    "🤍", "💔", "🔥", "✨", "⭐", "💯", "💥", "💤", "🐶", "🐱", "🦊", "🐻", "🐑", "🐴", "🐧", "🐟",
    "🐳", "🦋", "🌱", "🌲", "🌸", "🌻", "🌈", "☀️", "🌙", "❄️", "🌧️", "🌋", "🍎", "🍓", "🫐", "🥕",
    "🍞", "🧀", "🍕", "🍔", "🍟", "🍣", "🍦", "🍰", "🎂", "🍫", "☕", "🍵", "🍺", "🍷", "🥂", "⚽",
    "🏀", "🎮", "🎲", "🎸", "🎵", "🎨", "🎁", "🏆", "🚗", "🚲", "✈️", "⛵", "🏠", "⛺", "💡", "🔧",
    "🔨", "💻", "📷", "📚", "✏️", "📌", "📅", "⏰", "🔒", "🔑", "✔️", "❌", "❓", "❗", "➕", "👶",
];

const ACROSS: usize = 8;

/// The button beside a message that opens the picker.
pub fn react_button(line: &LineId) -> String {
    format!("react-{line}")
}

pub fn picker(s: &Window, look: &Look, over: &mut Vec<El>) {
    let Some(target) = &s.emoji else { return };
    let size = if look.touch { 40.0 } else { 34.0 };
    let grid = |all: &[&'static str]| {
        let rows =
            all.chunks(ACROSS).map(|some| row().children(some.iter().map(|e| one(look, e, size))));
        col().children(rows)
    };
    let popover = Popover::new("emoji")
        .label(look.w.emoji)
        .open(true)
        .padding(8.0)
        .width(size * ACROSS as f32 + 16.0)
        .on_close(|s: &mut Window| s.emoji = None)
        .child(col().focus_group().child(grid(&OFTEN)).child(look.line().my(6.0)).child(
            col().key("emoji-all").h(size * 6.0).scroll(ScrollSpec::default()).child(grid(MORE)),
        ));
    let popover = match target {
        EmojiFor::Draft => popover.anchor_key("emoji-button").focus_return_key("write"),
        // On a phone the keyboard would come up after it.
        EmojiFor::Line(_, Some((x, y))) => {
            popover.at(*x, *y).focus_return_key("write").focus_return(!look.touch)
        }
        EmojiFor::Line(line, None) => {
            popover.anchor_key(react_button(line)).focus_return_key("write")
        }
    };
    popover.build_overlay(&look.k, over);
}

/// On top of a message's menu: what people answer with most, and a way to the rest.
pub fn often(look: &Look, line: &LineId, at: Option<(f32, f32)>) -> El {
    let size = if look.touch { 44.0 } else { 34.0 };
    let some = OFTEN.iter().take(6).map(|emoji| {
        let line = line.clone();
        face(look, emoji, size).on_press(move |s: &mut Window| {
            s.menu = None;
            s.ask_here(Ask::React { line: line.clone(), key: (*emoji).into() });
        })
    });
    let line = line.clone();
    let rest = button(look, look.w.react, size)
        .key("menu-react")
        .on_press(move |s: &mut Window| {
            s.menu = None;
            s.emoji = Some(EmojiFor::Line(line.clone(), at));
        })
        .child(look.icon(&icons::PLUS, 20.0, look.k.c.text_muted));
    row().key("often").focus_group().children(some).child(rest)
}

fn one(look: &Look, emoji: &'static str, size: f32) -> El {
    face(look, emoji, size).on_press(move |s: &mut Window, tx: &mut Tx| s.put_emoji(emoji, tx))
}

fn face(look: &Look, emoji: &'static str, size: f32) -> El {
    let emoji_text = text(emoji).font(rune::TextStyle::new(size * 0.6, 400.0));
    button(look, emoji, size).key(emoji).child(emoji_text)
}

fn button(look: &Look, label: &str, size: f32) -> El {
    el().role("button")
        .label(label)
        .focusable(true)
        .press_on_return()
        .size(size, size)
        .center()
        .radius(look.k.radius.sm)
        .hover(look.k.c.hover)
        .press(look.k.c.pressed)
}
