//! RTF, which is text with signs in it for how it looks.

use encoding_rs::{Encoding, WINDOWS_1252};

use super::MOST_BLOCKS;
use crate::{Block, Cell, Side, Style, Words};

/// Groups inside each other. What is further in is read as if it were here.
const MOST_INSIDE: usize = 2000;

#[derive(Clone, Default)]
struct At {
    style: Style,
    /// Not something to be read: fonts, colors, who wrote it.
    aside: bool,
    /// How many letters stand after each `\u` for programs that do not know it.
    spare: usize,
    colors: bool,
    picture: bool,
    /// What a field does, as `HYPERLINK "https://…"`.
    does: bool,
    fonts: bool,
    font: i32,
}

struct Reading<'a> {
    bytes: &'a [u8],
    at: usize,
    now: At,
    outer: Vec<At>,
    all: Vec<Block>,
    words: Words,
    side: Side,
    depth: u8,
    mark: Option<String>,
    letters: &'static Encoding,
    /// Of letters that are more than one byte, those that came.
    raw: Vec<u8>,
    /// Half of a letter that is written in two.
    half: Option<u16>,
    skip: usize,
    colors: Vec<Option<[u8; 3]>>,
    color: [Option<u8>; 3],
    /// Fonts with all letters as wide.
    even: Vec<i32>,
    picture: Vec<u8>,
    nibble: Option<u8>,
    does: String,
    link: Option<std::sync::Arc<str>>,
    /// How deep the group is that a field is in.
    field: usize,
    rows: Vec<Vec<Cell>>,
    row: Vec<Cell>,
    cell: Vec<Block>,
    in_table: bool,
}

pub fn blocks(bytes: &[u8]) -> Vec<Block> {
    let mut reading = Reading {
        bytes,
        at: 0,
        now: At { spare: 1, ..At::default() },
        outer: Vec::new(),
        all: Vec::new(),
        words: Words::default(),
        side: Side::Start,
        depth: 0,
        mark: None,
        letters: WINDOWS_1252,
        raw: Vec::new(),
        half: None,
        skip: 0,
        colors: Vec::new(),
        color: [None; 3],
        even: Vec::new(),
        picture: Vec::new(),
        nibble: None,
        does: String::new(),
        link: None,
        field: 0,
        rows: Vec::new(),
        row: Vec::new(),
        cell: Vec::new(),
        in_table: false,
    };
    while reading.at < bytes.len() && reading.all.len() < MOST_BLOCKS {
        reading.next();
    }
    reading.settle();
    if !reading.words.is_empty() {
        reading.line();
    }
    reading.end_table();
    reading.all
}

impl Reading<'_> {
    fn next(&mut self) {
        let byte = self.bytes[self.at];
        self.at += 1;
        match byte {
            b'{' => {
                self.settle();
                self.skip = 0;
                if self.outer.len() < MOST_INSIDE {
                    self.outer.push(self.now.clone());
                }
            }
            b'}' => {
                self.settle();
                self.skip = 0;
                self.close();
            }
            b'\\' => self.sign(),
            b'\r' | b'\n' => {}
            _ if self.skip > 0 => self.skip -= 1,
            _ if self.now.picture => self.hex(byte),
            _ if self.now.colors => {
                if byte == b';' {
                    let [r, g, b] = std::mem::take(&mut self.color);
                    self.colors.push(r.zip(g).zip(b).map(|((r, g), b)| [r, g, b]));
                }
            }
            byte => self.raw.push(byte),
        }
    }

    fn close(&mut self) {
        let Some(outer) = self.outer.pop() else { return };
        if self.now.picture && !outer.picture && !self.picture.is_empty() {
            let bytes = std::mem::take(&mut self.picture);
            if !self.words.is_empty() {
                self.line();
            }
            self.put(Block::Picture(bytes.into(), None));
        }
        if self.now.does && !outer.does {
            let does = std::mem::take(&mut self.does);
            let to = does.trim().strip_prefix("HYPERLINK").map(|to| to.trim().trim_matches('"'));
            self.link = to.filter(|to| !to.is_empty() && !to.starts_with('\\')).map(|to| to.into());
            self.field = self.outer.len();
        }
        if self.outer.len() < self.field {
            (self.link, self.field) = (None, 0);
        }
        self.now = outer;
    }

    /// Two letters are one byte of a picture.
    fn hex(&mut self, byte: u8) {
        let Some(four) = char::from(byte).to_digit(16).map(|four| four as u8) else { return };
        match self.nibble.take() {
            Some(high) => self.picture.push(high << 4 | four),
            None => self.nibble = Some(four),
        }
    }

    /// The bytes that came become words.
    fn settle(&mut self) {
        if self.raw.is_empty() {
            return;
        }
        let raw = std::mem::take(&mut self.raw);
        if self.now.fonts {
            let name = String::from_utf8_lossy(&raw).to_lowercase();
            if ["courier", "consolas", "menlo", "mono"].iter().any(|even| name.contains(even)) {
                self.even.push(self.now.font);
            }
        }
        let text = self.letters.decode_without_bom_handling(&raw).0;
        self.say(&text);
    }

    fn say(&mut self, text: &str) {
        if self.now.does {
            self.does.push_str(text);
        } else if !self.now.aside {
            let mut style = self.now.style.clone();
            style.link = self.link.clone();
            style.even = self.even.contains(&self.now.font);
            self.words.push(text, &style);
        }
    }

    fn put(&mut self, block: Block) {
        if self.in_table {
            self.cell.push(block);
        } else {
            self.end_table();
            self.all.push(block);
        }
    }

    fn line(&mut self) {
        let words = std::mem::take(&mut self.words);
        let mark = self.mark.take();
        self.put(Block::Words { words, side: self.side, depth: self.depth, mark });
    }

    fn end_table(&mut self) {
        if !self.rows.is_empty() {
            let rows = std::mem::take(&mut self.rows);
            self.all.push(Block::Table(rows));
        }
    }

    fn sign(&mut self) {
        let Some(&first) = self.bytes.get(self.at) else { return };
        if !first.is_ascii_alphabetic() {
            self.at += 1;
            if self.skip > 0 && first != b'*' {
                self.skip -= 1;
                if first == b'\'' {
                    self.at += 2;
                }
                return;
            }
            match first {
                b'\'' => {
                    let hex = self.bytes.get(self.at..self.at + 2);
                    let hex = hex.and_then(|hex| std::str::from_utf8(hex).ok());
                    if let Some(byte) = hex.and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
                        self.raw.push(byte);
                        self.at += 2;
                    }
                }
                b'\\' | b'{' | b'}' => self.raw.push(first),
                b'~' => self.text("\u{a0}"),
                b'_' => self.text("-"),
                // Something new, which only those who know it are to read.
                b'*' => self.now.aside = true,
                b'\n' | b'\r' => {
                    self.settle();
                    self.word("par", None);
                }
                _ => {}
            }
            return;
        }
        let from = self.at;
        while self.bytes.get(self.at).is_some_and(u8::is_ascii_alphabetic) {
            self.at += 1;
        }
        let name = std::str::from_utf8(&self.bytes[from..self.at]).unwrap_or_default().to_string();
        let from = self.at;
        if self.bytes.get(self.at) == Some(&b'-') {
            self.at += 1;
        }
        while self.bytes.get(self.at).is_some_and(u8::is_ascii_digit) {
            self.at += 1;
        }
        let number = std::str::from_utf8(&self.bytes[from..self.at]).ok();
        let number = number.and_then(|number| number.parse::<i32>().ok());
        if self.bytes.get(self.at) == Some(&b' ') {
            self.at += 1;
        }
        self.settle();
        if name == "bin" {
            // Raw bytes, which may look like anything.
            let many = number.unwrap_or(0).max(0) as usize;
            let to = self.at.saturating_add(many).min(self.bytes.len());
            if self.now.picture {
                self.picture.extend_from_slice(&self.bytes[self.at..to]);
            }
            self.at = to;
            return;
        }
        self.word(&name, number);
    }

    fn text(&mut self, text: &str) {
        self.settle();
        self.say(text);
    }

    fn word(&mut self, name: &str, number: Option<i32>) {
        let on = number != Some(0);
        match name {
            "fonttbl" => (self.now.aside, self.now.fonts) = (true, true),
            "colortbl" => (self.now.aside, self.now.colors) = (true, true),
            "stylesheet" | "info" | "header" | "headerl" | "headerr" | "headerf" | "footer"
            | "footerl" | "footerr" | "footerf" | "footnote" | "listtable" | "generator"
            | "listoverridetable" | "themedata" | "datastore" | "xmlnstbl" | "rsidtbl"
            | "nonshppict" | "object" | "bkmkstart" | "bkmkend" | "annotation" => {
                self.now.aside = true;
            }
            "shppict" => self.now.aside = false,
            "pict" => {
                (self.now.aside, self.now.picture) = (true, true);
                self.picture.clear();
                self.nibble = None;
            }
            // Its own settings are not the picture.
            "picprop" | "blipuid" => self.now.picture = false,
            "fldinst" => (self.now.aside, self.now.does) = (true, true),
            // The dot or number of a line in a list, as it was last seen.
            "listtext" | "pntext" => {
                self.now.aside = true;
                self.mark = Some("•".into());
            }
            "u" => {
                let unit = number.unwrap_or(0) as u16;
                let letter = match (self.half.take(), unit) {
                    (_, 0xD800..=0xDBFF) => {
                        self.half = Some(unit);
                        None
                    }
                    (Some(half), unit) => {
                        char::decode_utf16([half, unit]).next().and_then(Result::ok)
                    }
                    (None, unit) => char::from_u32(unit.into()),
                };
                if let Some(letter) = letter {
                    self.say(letter.encode_utf8(&mut [0; 4]));
                }
                self.skip = self.now.spare;
            }
            "uc" => self.now.spare = number.unwrap_or(1).clamp(0, 20) as usize,
            "ansicpg" => {
                let label = match number {
                    Some(65001) => "utf-8".to_string(),
                    Some(932) => "shift_jis".into(),
                    Some(936) => "gbk".into(),
                    Some(949) => "euc-kr".into(),
                    Some(950) => "big5".into(),
                    Some(number) => format!("windows-{number}"),
                    None => return,
                };
                self.letters = Encoding::for_label(label.as_bytes()).unwrap_or(WINDOWS_1252);
            }
            "f" => self.now.font = number.unwrap_or(0),
            "red" | "green" | "blue" => {
                let which = ["red", "green", "blue"].iter().position(|one| *one == name);
                self.color[which.unwrap_or(0)] = Some(number.unwrap_or(0).clamp(0, 255) as u8);
            }
            _ if self.now.aside => {}
            "par" => self.line(),
            "line" => self.say("\n"),
            "tab" => self.say("\t"),
            "page" | "sect" => {
                if !self.words.is_empty() {
                    self.line();
                }
                if name == "page" && !self.in_table {
                    self.put(Block::Line);
                }
            }
            "emdash" => self.say("—"),
            "endash" => self.say("–"),
            "bullet" => self.say("•"),
            "lquote" => self.say("‘"),
            "rquote" => self.say("’"),
            "ldblquote" => self.say("“"),
            "rdblquote" => self.say("”"),
            "b" => self.now.style.bold = on,
            "i" => self.now.style.italic = on,
            "ul" => self.now.style.under = on,
            "ulnone" => self.now.style.under = false,
            // In halves of a point.
            "fs" => self.now.style.size = number.map(|size| size.clamp(2, 400) as f32 / 2.0),
            "cf" => {
                let which = number.unwrap_or(0).max(0) as usize;
                self.now.style.color = self.colors.get(which).copied().flatten();
            }
            "plain" => self.now.style = Style::default(),
            "pard" => {
                (self.side, self.depth, self.in_table) = (Side::Start, 0, false);
            }
            "qc" => self.side = Side::Middle,
            "qr" => self.side = Side::End,
            "ql" | "qj" => self.side = Side::Start,
            // In twentieths of a point. Lists stand half an inch further in each time.
            "li" => self.depth = (number.unwrap_or(0) / 720).clamp(0, 9) as u8,
            "intbl" => self.in_table = true,
            "cell" => {
                self.in_table = true;
                if !self.words.is_empty() {
                    self.line();
                }
                let blocks = std::mem::take(&mut self.cell);
                self.words = Words::default();
                self.row.push(Cell { blocks, across: 1, head: false });
            }
            "row" => {
                let row = std::mem::take(&mut self.row);
                if !row.is_empty() && self.rows.len() < MOST_BLOCKS {
                    self.rows.push(row);
                }
            }
            _ => {}
        }
    }
}
