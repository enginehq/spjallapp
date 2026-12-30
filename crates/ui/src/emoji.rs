//! A small emoji picker, for reactions and for text.

use rune::{El, ScrollSpec, Tx, col, el, row, text};
use rune_kit::Popover;
use spjallapp_model::LineId;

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
        EmojiFor::Line(_, Some((x, y))) => popover.at(*x, *y).focus_return_key("write"),
        EmojiFor::Line(line, None) => {
            popover.anchor_key(react_button(line)).focus_return_key("write")
        }
    };
    popover.build_overlay(&look.k, over);
}

fn one(look: &Look, emoji: &'static str, size: f32) -> El {
    el().key(emoji)
        .role("button")
        .label(emoji)
        .focusable(true)
        .press_on_return()
        .size(size, size)
        .center()
        .radius(look.k.radius.sm)
        .hover(look.k.c.hover)
        .press(look.k.c.pressed)
        .on_press(move |s: &mut Window, tx: &mut Tx| s.put_emoji(emoji, tx))
        .child(text(emoji).font(rune::TextStyle::new(size * 0.6, 400.0)))
}
