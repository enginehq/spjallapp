//! Documents that somebody sent, taken apart so that the windows can draw them: what they say, not
//! every detail of how it looks. For systems that have no view of their own for that which could be
//! trusted: nothing that is in a file runs here, and nothing is fetched.
//!
//! A file may be made to do harm. So there is an end to how much is taken out of it, and what goes
//! wrong inside stays inside.

#![forbid(unsafe_code)]

mod kind;
#[cfg(feature = "reading")]
mod reading;

use std::sync::Arc;

pub use kind::{Kind, Office, kind};
#[cfg(feature = "reading")]
pub use reading::read;

pub enum Document {
    Text(Vec<Block>),
    Sheets(Vec<Sheet>),
    Slides(Vec<Slide>),
    Pages(Pages),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Side {
    #[default]
    Start,
    Middle,
    End,
}

/// How some words look. Sizes are in points.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub under: bool,
    /// All letters as wide.
    pub even: bool,
    pub size: Option<f32>,
    pub color: Option<[u8; 3]>,
    pub link: Option<Arc<str>>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Words(pub Vec<(String, Style)>);

impl Words {
    pub fn push(&mut self, words: &str, style: &Style) {
        match self.0.last_mut() {
            _ if words.is_empty() => {}
            Some((last, like)) if like == style => last.push_str(words),
            _ => self.0.push((words.into(), style.clone())),
        }
    }

    pub fn plain(&self) -> String {
        self.0.iter().map(|(words, _)| &**words).collect()
    }

    pub fn is_empty(&self) -> bool {
        self.0.iter().all(|(words, _)| words.trim().is_empty())
    }
}

impl From<&str> for Words {
    fn from(words: &str) -> Self {
        let mut all = Self::default();
        all.push(words, &Style::default());
        all
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    /// From 1, the largest.
    Heading(u8, Words, Side),
    Words {
        words: Words,
        side: Side,
        /// How far in it stands.
        depth: u8,
        /// A dot or a number before it.
        mark: Option<String>,
    },
    /// As it was typed, with all letters as wide.
    Typed(String),
    Table(Vec<Vec<Cell>>),
    /// A picture as it is in the file, and how large it is to be, if that is said.
    Picture(Arc<[u8]>, Option<[f32; 2]>),
    Line,
}

impl Block {
    pub fn words(words: Words) -> Self {
        Self::Words { words, side: Side::Start, depth: 0, mark: None }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cell {
    pub blocks: Vec<Block>,
    /// How many columns it is over.
    pub across: usize,
    pub head: bool,
}

#[derive(Debug, Default, PartialEq)]
pub struct Sheet {
    pub name: String,
    pub rows: Vec<Vec<Field>>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Field {
    pub words: String,
    /// It stands at the end of its column.
    pub number: bool,
}

/// All places are parts of the slide, from 0 to 1.
#[derive(Debug, Default, PartialEq)]
pub struct Slide {
    /// How wide it is for its height.
    pub shape: f32,
    /// How high it is in points, which is what sizes of letters are for.
    pub high: f32,
    pub back: Option<[u8; 3]>,
    pub items: Vec<Item>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Item {
    /// Left, top, width and height. An old file does not say it.
    pub place: Option<[f32; 4]>,
    pub fill: Option<[u8; 3]>,
    /// Where in its height the words stand.
    pub down: Side,
    pub blocks: Vec<Block>,
}

/// A page as it was drawn, four bytes for each dot.
pub struct Drawn {
    pub wide: u32,
    pub high: u32,
    pub dots: Vec<u8>,
}

/// A place on a page that leads somewhere: left, top, width and height as parts of the page.
#[derive(Clone, Debug, PartialEq)]
pub struct Leads {
    pub place: [f32; 4],
    pub to: Arc<str>,
}

/// Is told of each page that was drawn, on another thread. Nothing for one that cannot be drawn.
pub type Done = Box<dyn Fn(usize, Option<Drawn>) + Send>;

pub struct Wanted {
    /// In this order.
    pub pages: Vec<usize>,
    /// How many dots each is to be wide.
    pub wide: u32,
    pub done: Done,
}

/// Pages that are drawn when they are wanted.
pub struct Pages {
    /// How wide and high each page is, in points.
    pub sizes: Vec<[f32; 2]>,
    pub leads: Vec<Vec<Leads>>,
    /// What was asked for before and is not begun is forgotten.
    pub ask: Box<dyn Fn(Wanted) + Send>,
}
