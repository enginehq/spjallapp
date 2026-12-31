//! What somebody chose for how the app looks on this device: light or dark, a colour, what is
//! behind the chat, and how the list of chats stands beside it.

use rune::{Color, ColorScheme, oklch};

use crate::sidebar::Sidebar;
use crate::words::Words;

/// All that is chosen. It is kept as a few words, see [`Theme::read`].
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Theme {
    pub scheme: ColorScheme,
    pub dye: Dye,
    pub ground: Ground,
    pub sidebar: Sidebar,
}

/// The colour of my own messages, and of buttons and links.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Dye {
    #[default]
    Bilberry,
    Coral,
    Amber,
    Moss,
    Teal,
    Blue,
    Violet,
    Grey,
}

/// What is behind the messages of a chat.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Ground {
    #[default]
    Plain,
    Rose,
    Sand,
    Moss,
    Mint,
    Sky,
    Lilac,
    /// White, or black when it is dark.
    Pure,
}

const SCHEMES: [(ColorScheme, &str); 3] =
    [(ColorScheme::System, "system"), (ColorScheme::Light, "light"), (ColorScheme::Dark, "dark")];

impl Theme {
    /// Reads what [`Self::written`] wrote. What it does not know is as it is without a choice.
    pub fn read(words: &str) -> Self {
        let mut words = words.split_whitespace();
        let mut next = || words.next().unwrap_or_default();
        let (scheme, dye, ground) = (next(), next(), next());
        Self {
            scheme: SCHEMES.iter().find(|(_, word)| *word == scheme).map_or_default(|(s, _)| *s),
            dye: Dye::ALL.into_iter().find(|one| one.word() == dye).unwrap_or_default(),
            ground: Ground::ALL.into_iter().find(|one| one.word() == ground).unwrap_or_default(),
            sidebar: Sidebar::read(words),
        }
    }

    pub fn written(&self) -> String {
        let scheme = SCHEMES.iter().find(|(s, _)| *s == self.scheme).map_or("system", |(_, w)| w);
        let sidebar = self.sidebar.written();
        format!("{scheme} {} {} {sidebar}", self.dye.word(), self.ground.word())
    }

    /// Whether it is dark now, on a system that is dark or not.
    pub(crate) fn dark(&self, system: bool) -> bool {
        match self.scheme {
            ColorScheme::System => system,
            ColorScheme::Light => false,
            ColorScheme::Dark => true,
        }
    }
}

impl Dye {
    pub(crate) const ALL: [Self; 8] = [
        Self::Bilberry,
        Self::Coral,
        Self::Amber,
        Self::Moss,
        Self::Teal,
        Self::Blue,
        Self::Violet,
        Self::Grey,
    ];

    /// How it is kept. Not to be changed: it is on people's disks.
    pub(crate) const fn word(self) -> &'static str {
        match self {
            Self::Bilberry => "bilberry",
            Self::Coral => "coral",
            Self::Amber => "amber",
            Self::Moss => "moss",
            Self::Teal => "teal",
            Self::Blue => "blue",
            Self::Violet => "violet",
            Self::Grey => "grey",
        }
    }

    pub(crate) fn name(self, w: &'static Words) -> &'static str {
        match self {
            Self::Bilberry => w.bilberry,
            Self::Coral => w.coral,
            Self::Amber => w.amber,
            Self::Moss => w.moss,
            Self::Teal => w.teal,
            Self::Blue => w.blue,
            Self::Violet => w.violet,
            Self::Grey => w.grey,
        }
    }

    /// The hue, and how much of it there is.
    const fn hue(self) -> (f32, f32) {
        match self {
            Self::Bilberry => (350.0, 1.0),
            Self::Coral => (32.0, 1.0),
            Self::Amber => (78.0, 1.0),
            Self::Moss => (138.0, 1.0),
            Self::Teal => (188.0, 0.8),
            Self::Blue => (250.0, 0.9),
            Self::Violet => (295.0, 1.0),
            Self::Grey => (220.0, 0.12),
        }
    }

    /// For buttons and links, and what is written on such a button.
    pub(crate) fn accent(self, dark: bool) -> (Color, Color) {
        let (hue, much) = self.hue();
        match (self, dark) {
            (Self::Bilberry, true) => (Color::srgb(0xF0A3C5), Color::srgb(0x2B0F1D)),
            (Self::Bilberry, false) => (Color::srgb(0x8F2F5C), Color::srgb(0xFFFFFF)),
            (_, true) => (oklch(0.80, 0.10 * much, hue), oklch(0.20, 0.04 * much, hue)),
            (_, false) => (oklch(0.44, 0.12 * much, hue), Color::WHITE),
        }
    }

    /// The bubble of my own messages.
    pub(crate) fn bubble(self, dark: bool) -> Color {
        let (hue, much) = self.hue();
        match (self, dark) {
            (Self::Bilberry, true) => Color::srgb(0x4B2B3D),
            (Self::Bilberry, false) => Color::srgb(0xF5E1EA),
            (_, true) => oklch(0.34, 0.055 * much, hue),
            (_, false) => oklch(0.93, 0.045 * much, hue),
        }
    }
}

impl Ground {
    pub(crate) const ALL: [Self; 8] = [
        Self::Plain,
        Self::Rose,
        Self::Sand,
        Self::Moss,
        Self::Mint,
        Self::Sky,
        Self::Lilac,
        Self::Pure,
    ];

    pub(crate) const fn word(self) -> &'static str {
        match self {
            Self::Plain => "plain",
            Self::Rose => "rose",
            Self::Sand => "sand",
            Self::Moss => "moss",
            Self::Mint => "mint",
            Self::Sky => "sky",
            Self::Lilac => "lilac",
            Self::Pure => "pure",
        }
    }

    pub(crate) fn name(self, w: &'static Words, dark: bool) -> &'static str {
        match self {
            Self::Plain => w.plain,
            Self::Rose => w.rose,
            Self::Sand => w.sand,
            Self::Moss => w.moss,
            Self::Mint => w.mint,
            Self::Sky => w.sky,
            Self::Lilac => w.lilac,
            Self::Pure if dark => w.black,
            Self::Pure => w.white,
        }
    }

    const fn hue(self) -> Option<f32> {
        match self {
            Self::Plain | Self::Pure => None,
            Self::Rose => Some(5.0),
            Self::Sand => Some(80.0),
            Self::Moss => Some(130.0),
            Self::Mint => Some(180.0),
            Self::Sky => Some(240.0),
            Self::Lilac => Some(300.0),
        }
    }

    pub(crate) fn color(self, dark: bool) -> Color {
        match (self.hue(), dark) {
            (Some(hue), true) => oklch(0.22, 0.02, hue),
            (Some(hue), false) => oklch(0.945, 0.026, hue),
            (None, true) if self == Self::Pure => Color::BLACK,
            (None, false) if self == Self::Pure => Color::WHITE,
            (None, true) => Color::srgb(0x1A1F21),
            (None, false) => Color::srgb(0xFAFBFA),
        }
    }

    /// The bubble of what others say: grey on grey, but white on a colour.
    pub(crate) fn bubble(self, dark: bool) -> Color {
        match (self.hue(), dark) {
            (Some(hue), true) => oklch(0.30, 0.016, hue),
            (Some(_), false) => Color::WHITE,
            (None, true) => Color::srgb(0x282F32),
            (None, false) => Color::srgb(0xE9EDEC),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_chosen_is_read_as_it_was_written() {
        assert_eq!(Theme::read(""), Theme::default());
        assert_eq!(Theme::read("purple"), Theme::default());
        // From before there were colours.
        assert_eq!(Theme::read("dark\n"), Theme { scheme: ColorScheme::Dark, ..Theme::default() });
        for (scheme, _) in SCHEMES {
            for dye in Dye::ALL {
                for ground in Ground::ALL {
                    let sidebar = Sidebar { wide: 260, faces: true, hidden: false };
                    let theme = Theme { scheme, dye, ground, sidebar };
                    assert_eq!(Theme::read(&theme.written()), theme);
                }
            }
        }
    }
}
