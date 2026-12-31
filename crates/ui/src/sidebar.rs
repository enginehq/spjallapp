//! How the list of chats stands beside a chat: as wide as somebody drew it, as faces only, or not
//! at all.

use rune::{Cursor, Drag, El, Phase, Tx, el};

use crate::icons;
use crate::style::Look;
use crate::window::Window;

/// The buttons of a Mac's window stand over it, with as much room after them as before them.
pub const FACES: f32 = 92.0;
const USUAL: u16 = 304;
const LEAST: f32 = 220.0;
const MOST: f32 = 440.0;
/// Drawn narrower than this, only faces are left.
const TOO_NARROW: f32 = 150.0;
/// What a chat needs.
const CHAT: f32 = 336.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Sidebar {
    /// How wide it is when it shows more than faces.
    pub wide: u16,
    pub faces: bool,
    pub hidden: bool,
}

impl Default for Sidebar {
    fn default() -> Self {
        Self { wide: USUAL, faces: false, hidden: false }
    }
}

impl Sidebar {
    /// Reads what [`Self::written`] wrote.
    pub(crate) fn read<'a>(words: impl Iterator<Item = &'a str>) -> Self {
        let mut it = Self::default();
        for word in words {
            match word {
                "faces" => it.faces = true,
                "hidden" => it.hidden = true,
                _ => {
                    if let Ok(wide) = word.parse::<u16>() {
                        it.wide = wide.clamp(LEAST as u16, MOST as u16);
                    }
                }
            }
        }
        it
    }

    pub(crate) fn written(&self) -> String {
        let faces = if self.faces { " faces" } else { "" };
        let hidden = if self.hidden { " hidden" } else { "" };
        format!("{}{faces}{hidden}", self.wide)
    }

    /// How much of a window it takes.
    pub(crate) fn width(&self, window: f32) -> f32 {
        match self {
            Self { hidden: true, .. } => 0.0,
            Self { faces: true, .. } => FACES,
            _ => f32::from(self.wide).min(window - CHAT).max(LEAST),
        }
    }

    /// Its edge was drawn from here to there.
    fn drawn(self, from: f32, to: f32) -> Self {
        if to < TOO_NARROW {
            // On the way it was made narrower. Its words come back as wide as they were.
            let wide = if from < LEAST { self.wide } else { from.round() as u16 };
            return Self { wide, faces: true, ..self };
        }
        Self { wide: to.clamp(LEAST, MOST).round() as u16, faces: false, ..self }
    }
}

impl Window {
    /// Without a list that says everything, the chat says what it would.
    pub(crate) fn list_is_small(&self) -> bool {
        let sidebar = self.theme().sidebar;
        !self.narrow.get() && (sidebar.hidden || sidebar.faces)
    }

    /// Hides the list of chats, or shows it as it was. A window with room for one of them only
    /// always has it behind the chat.
    pub fn toggle_sidebar(&mut self) {
        if !self.narrow.get() {
            let sidebar = self.theme().sidebar;
            self.arrange(Sidebar { hidden: !sidebar.hidden, ..sidebar }, true);
        }
    }

    /// For what is only in the list. It is as wide as somebody left it.
    pub(crate) fn bring_sidebar(&mut self) {
        if self.theme().sidebar.hidden {
            self.toggle_sidebar();
        }
    }

    fn arrange(&mut self, sidebar: Sidebar, keep: bool) {
        let before = self.theme().sidebar;
        if (sidebar.faces, sidebar.hidden) != (before.faces, before.hidden) {
            // Not all of them have the field, or the way back from the archived ones.
            self.show_archived(self.archived && !sidebar.hidden);
        }
        self.set_sidebar(sidebar, keep);
    }
}

/// Hides the list or shows it, with a dot when something is new in a list that is not there.
pub fn button(s: &Window, look: &Look) -> El {
    let hidden = s.theme().sidebar.hidden;
    let button = look
        .icon_button(
            &icons::SIDEBAR,
            if hidden { look.w.show_sidebar } else { look.w.hide_sidebar },
        )
        .shortcut(if cfg!(target_vendor = "apple") { "⌃⌘S" } else { "Ctrl+B" })
        .on_press(|s: &mut Window| s.toggle_sidebar())
        .build(&look.k)
        .key("sidebar");
    let new = s.view.chats.iter().any(|chat| chat.unread > 0 && (!chat.muted || chat.named));
    // What was not sent in the open chat is said there.
    let unsent = s.view.unsent.iter().any(|(_, what)| Some(&what.chat) != s.picked.as_ref());
    if !hidden || !(new || unsent || s.view.calls.missed > 0) {
        return button;
    }
    let dot = el()
        .a11y_hidden()
        .key("sidebar-new")
        .pin(None, Some(4.0), Some(4.0), None)
        .size(8.0, 8.0)
        .radius(4.0)
        .fill(look.k.c.bg_accent);
    el().child(button).child(dot)
}

/// What the list is drawn wider and narrower by. Pressed twice, it goes between words and faces.
pub fn edge(s: &Window, look: &Look, at: f32, window: f32) -> El {
    const GRIP: f32 = 8.0;
    let now = s.theme().sidebar.width(window);
    el().key("sidebar-edge")
        .role("separator")
        .label(look.w.sidebar_width)
        .pin(Some(at - GRIP / 2.0), Some(0.0), None, Some(0.0))
        .w(GRIP)
        .cursor(Cursor::ResizeColumn)
        .on_drag(move |s: &mut Window, drag: &mut Drag, _: &mut Tx| {
            let sidebar = s.theme().sidebar;
            match drag.phase {
                Phase::Down if drag.clicks == 2 => {
                    s.arrange(Sidebar { faces: !sidebar.faces, ..sidebar }, true);
                    drag.data = f32::NAN;
                }
                Phase::Down => drag.data = now,
                _ if drag.data.is_nan() => (),
                // A press alone draws nothing.
                Phase::Move if drag.dx != 0.0 => {
                    s.arrange(sidebar.drawn(drag.data, drag.data + drag.dx), false);
                }
                Phase::Move => (),
                Phase::Up => s.arrange(sidebar, true),
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_drawn_to_faces_and_back() {
        let usual = Sidebar::default();
        assert_eq!(usual.width(1080.0), 304.0);
        assert_eq!(usual.drawn(304.0, 380.0).width(1080.0), 380.0);
        assert_eq!(usual.drawn(304.0, 900.0).width(1080.0), MOST);
        assert_eq!(usual.drawn(304.0, 180.0).width(1080.0), LEAST);
        let faces = usual.drawn(304.0, 100.0);
        assert_eq!((faces.width(1080.0), faces.wide), (FACES, usual.wide));
        assert!(!faces.drawn(FACES, 240.0).faces);
        assert_eq!(usual.drawn(380.0, 220.0).drawn(380.0, 100.0).wide, 380);
        // The chat keeps its room.
        assert_eq!(usual.drawn(304.0, 440.0).width(700.0), 700.0 - CHAT);
    }

    #[test]
    fn it_is_read_as_it_was_written() {
        for sidebar in [
            Sidebar::default(),
            Sidebar { wide: 260, faces: true, hidden: false },
            Sidebar { wide: 440, faces: true, hidden: true },
        ] {
            assert_eq!(Sidebar::read(sidebar.written().split(' ')), sidebar);
        }
        assert_eq!(Sidebar::read(["9", "purple"].into_iter()).width(1080.0), LEAST);
    }
}
