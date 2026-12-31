//! Web pages: their words, lists, tables and the pictures that are in the file itself. Nothing is
//! fetched, no script runs, and how the page wants to look is mostly left out.

use std::sync::Arc;

use html5ever::tendril::TendrilSink;
use html5ever::{ParseOpts, parse_document};
use markup5ever_rcdom::{Handle, NodeData, RcDom};

use super::{DEEPEST, MOST_BLOCKS, zipped};
use crate::{Block, Cell, Side, Style, Words};

/// A page has many more boxes inside each other than there are lists and tables.
const DEEPEST_BOX: usize = 10 * DEEPEST;

pub fn blocks(text: &str) -> Vec<Block> {
    let page = parse_document(RcDom::default(), ParseOpts::default()).one(text);
    let mut out = Out::default();
    out.walk(&page.document, &At::default(), 0);
    out.end();
    out.all
}

#[derive(Clone, Default)]
struct At {
    style: Style,
    side: Side,
    depth: u8,
    typed: bool,
    heading: Option<u8>,
}

#[derive(Default)]
struct Out {
    all: Vec<Block>,
    words: Words,
    /// How the words that are being collected stand.
    at: At,
    mark: Option<String>,
}

fn has(node: &Handle, name: &str) -> Option<String> {
    let NodeData::Element { attrs, .. } = &node.data else { return None };
    let attrs = attrs.borrow();
    attrs.iter().find(|attr| &*attr.name.local == name).map(|attr| attr.value.to_string())
}

fn name(node: &Handle) -> &str {
    match &node.data {
        NodeData::Element { name, .. } => &name.local,
        _ => "",
    }
}

fn children(node: &Handle) -> Vec<Handle> {
    node.children.borrow().clone()
}

impl Out {
    /// What was collected is a paragraph.
    fn end(&mut self) {
        let mut words = std::mem::take(&mut self.words);
        let at = self.at.clone();
        if !at.typed {
            if let Some((last, _)) = words.0.last_mut() {
                last.truncate(last.trim_end().len());
            }
        }
        if words.is_empty() || self.all.len() >= MOST_BLOCKS {
            return;
        }
        self.all.push(match at.heading {
            _ if at.typed => Block::Typed(words.plain().trim_end().into()),
            Some(level) => Block::Heading(level, words, at.side),
            None => Block::Words { words, side: at.side, depth: at.depth, mark: self.mark.take() },
        });
    }

    fn text(&mut self, text: &str, at: &At) {
        if self.words.0.is_empty() {
            self.at = at.clone();
        }
        if at.typed {
            return self.words.push(text, &at.style);
        }
        // All that is empty is one space, and none where a line begins.
        let ends = |words: &Words| {
            words.0.last().is_none_or(|(last, _)| last.ends_with([' ', '\n', '\u{a0}']))
        };
        let mut short = String::new();
        let mut space = ends(&self.words);
        for letter in text.chars() {
            let empty = matches!(letter, ' ' | '\t' | '\n' | '\r' | '\u{c}');
            if !(empty && space) {
                short.push(if empty { ' ' } else { letter });
            }
            space = empty;
        }
        self.words.push(&short, &at.style);
    }

    fn inside(&mut self, node: &Handle, at: &At, deep: usize) {
        for child in children(node) {
            self.walk(&child, at, deep + 1);
        }
    }

    /// Something with a line of its own.
    fn alone(&mut self, node: &Handle, at: &At, deep: usize) {
        self.end();
        self.inside(node, at, deep);
        self.end();
    }

    fn walk(&mut self, node: &Handle, at: &At, deep: usize) {
        if deep > DEEPEST_BOX || self.all.len() >= MOST_BLOCKS {
            return;
        }
        match &node.data {
            NodeData::Document => return self.inside(node, at, deep),
            NodeData::Text { contents } => return self.text(&contents.borrow(), at),
            NodeData::Element { .. } => {}
            _ => return,
        }
        let mut at = at.clone();
        if !looks(node, &mut at) {
            return;
        }
        match name(node) {
            "script" | "style" | "head" | "template" | "noscript" | "iframe" | "object"
            | "embed" | "video" | "audio" | "svg" | "math" | "select" | "textarea" | "input"
            | "button" | "canvas" | "map" | "dialog" => {}
            "b" | "strong" => {
                at.style.bold = true;
                self.inside(node, &at, deep);
            }
            "i" | "em" | "cite" | "var" | "dfn" => {
                at.style.italic = true;
                self.inside(node, &at, deep);
            }
            "u" | "ins" => {
                at.style.under = true;
                self.inside(node, &at, deep);
            }
            "code" | "kbd" | "samp" | "tt" => {
                at.style.even = true;
                self.inside(node, &at, deep);
            }
            "a" => {
                let to = has(node, "href").filter(|to| leads(to));
                at.style.link = to.map(|to| to.trim().into());
                self.inside(node, &at, deep);
            }
            "br" => {
                if !self.words.0.is_empty() {
                    self.words.push("\n", &at.style);
                }
            }
            "hr" => {
                self.end();
                self.all.push(Block::Line);
            }
            "img" => self.picture(node, &at),
            "pre" | "listing" | "xmp" => {
                at.typed = true;
                self.alone(node, &at, deep);
            }
            tag @ ("h1" | "h2" | "h3" | "h4" | "h5" | "h6") => {
                at.heading = tag[1..].parse().ok();
                self.alone(node, &at, deep);
            }
            "center" => {
                at.side = Side::Middle;
                self.alone(node, &at, deep);
            }
            "blockquote" | "dd" => {
                at.depth = at.depth.saturating_add(1);
                self.alone(node, &at, deep);
            }
            tag @ ("ul" | "ol" | "menu" | "dir") => self.list(node, tag == "ol", &at, deep),
            "table" => {
                self.end();
                self.table(node, &at, deep);
            }
            "p" | "div" | "section" | "article" | "header" | "footer" | "main" | "nav"
            | "aside" | "address" | "li" | "dl" | "dt" | "figure" | "figcaption" | "form"
            | "fieldset" | "legend" | "details" | "summary" | "body" | "html" | "caption"
            | "tr" | "tbody" | "thead" | "tfoot" => self.alone(node, &at, deep),
            _ => self.inside(node, &at, deep),
        }
    }

    fn list(&mut self, node: &Handle, numbers: bool, at: &At, deep: usize) {
        self.end();
        let mut at = at.clone();
        at.depth = at.depth.saturating_add(1);
        let mut n: i64 = has(node, "start").and_then(|from| from.trim().parse().ok()).unwrap_or(1);
        for child in children(node) {
            if name(&child) == "li" {
                let dot = ["•", "◦", "▪"][(at.depth as usize - 1) % 3];
                self.mark = Some(if numbers { format!("{n}.") } else { dot.into() });
                n = n.saturating_add(1);
                self.alone(&child, &at, deep + 1);
                self.mark = None;
            } else {
                self.walk(&child, &at, deep + 1);
            }
        }
        self.end();
    }

    fn table(&mut self, node: &Handle, at: &At, deep: usize) {
        let mut rows = Vec::new();
        let mut parts = vec![node.clone()];
        // Rows are in it or in one of its parts. One inside a field is of another table.
        while let Some(part) = parts.pop() {
            for child in children(&part) {
                match name(&child) {
                    "tr" => rows.push(child),
                    "tbody" | "thead" | "tfoot" => parts.insert(0, child),
                    "caption" => self.alone(&child, at, deep + 1),
                    _ => {}
                }
            }
        }
        let mut table = Vec::new();
        let mut used = 0;
        for row in rows {
            let mut cells = Vec::new();
            for cell in children(&row) {
                let head = name(&cell) == "th";
                if !head && name(&cell) != "td" {
                    continue;
                }
                let across = has(&cell, "colspan").and_then(|n| n.trim().parse().ok());
                let mut inside = Out::default();
                let mut at = At { style: at.style.clone(), ..At::default() };
                if looks(&cell, &mut at) && self.all.len() + used < MOST_BLOCKS {
                    at.style.bold |= head;
                    inside.inside(&cell, &at, deep + 1);
                    inside.end();
                }
                used += inside.all.len() + 1;
                let across = across.unwrap_or(1).clamp(1, 100);
                cells.push(Cell { blocks: inside.all, across, head });
            }
            if !cells.is_empty() {
                table.push(cells);
            }
        }
        // One that only puts things beside each other would be a box around everything.
        match table.as_mut_slice() {
            [] => {}
            [row] if row.len() == 1 => self.all.append(&mut row[0].blocks),
            _ => self.all.push(Block::Table(table)),
        }
    }

    fn picture(&mut self, node: &Handle, at: &At) {
        let of = |name| has(node, name)?.trim().trim_end_matches("px").parse::<f32>().ok();
        let size = of("width").zip(of("height")).map(|(w, h)| [w, h]);
        // Those that only tell somebody that the page was opened.
        if size.is_some_and(|[w, h]| w <= 2.0 || h <= 2.0) {
            return;
        }
        if let Some(bytes) = has(node, "src").and_then(|from| packed(&from)) {
            self.end();
            self.all.push(Block::Picture(bytes, size));
        } else if let Some(words) = has(node, "alt").filter(|words| !words.trim().is_empty()) {
            self.text(&format!("[{}]", words.trim()), at);
        }
    }
}

/// Only what somebody could also write in a message.
fn leads(to: &str) -> bool {
    let to = to.trim().to_lowercase();
    ["https://", "http://", "mailto:"].iter().any(|begin| to.starts_with(begin))
}

/// What the page says about how this looks, as far as we keep to it. False when it is not seen.
fn looks(node: &Handle, at: &mut At) -> bool {
    if has(node, "hidden").is_some() {
        return false;
    }
    let side = |said: &str| match said {
        "center" => Some(Side::Middle),
        "right" | "end" => Some(Side::End),
        "left" | "start" | "justify" => Some(Side::Start),
        _ => None,
    };
    if let Some(side) = has(node, "align").and_then(|said| side(&said.to_lowercase())) {
        at.side = side;
    }
    for rule in has(node, "style").unwrap_or_default().to_lowercase().split(';') {
        let Some((what, how)) = rule.split_once(':') else { continue };
        let how = how.trim().trim_end_matches("!important").trim();
        match what.trim() {
            "display" if how == "none" => return false,
            "visibility" if how == "hidden" => return false,
            "text-align" => at.side = side(how).unwrap_or(at.side),
            "font-weight" => {
                at.style.bold = matches!(how, "bold" | "bolder" | "600" | "700" | "800" | "900")
            }
            "font-style" => at.style.italic = how == "italic",
            "text-decoration" | "text-decoration-line" => {
                at.style.under = how.contains("underline")
            }
            "white-space" if how.starts_with("pre") => at.typed = true,
            "color" => {
                at.style.color = how.strip_prefix('#').and_then(zipped::color).or(at.style.color)
            }
            _ => {}
        }
    }
    true
}

/// A picture that is written in the page itself.
fn packed(from: &str) -> Option<Arc<[u8]>> {
    let (kind, data) = from.trim().strip_prefix("data:")?.split_once(',')?;
    if !kind.starts_with("image/") || !kind.ends_with(";base64") {
        return None;
    }
    let mut all = Vec::with_capacity(data.len() / 4 * 3);
    let (mut bits, mut count) = (0u32, 0);
    for letter in data.bytes() {
        let six = match letter {
            b'A'..=b'Z' => letter - b'A',
            b'a'..=b'z' => letter - b'a' + 26,
            b'0'..=b'9' => letter - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            b' ' | b'\n' | b'\r' | b'\t' => continue,
            _ => return None,
        };
        (bits, count) = (bits << 6 | u32::from(six), count + 6);
        if count >= 8 {
            count -= 8;
            all.push((bits >> count) as u8);
            bits &= (1 << count) - 1;
        }
    }
    Some(all.into())
}
