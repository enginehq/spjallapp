//! Word's files.

use std::collections::HashMap;
use std::sync::Arc;

use roxmltree::Node;

use super::zipped::{Folder, Look, color, parse};
use super::{DEEPEST, MOST_BLOCKS};
use crate::{Block, Cell, Side, Style, Words};

const DOCUMENT: &str = "word/document.xml";
/// Word measures pictures in parts of an inch: this many are a point.
pub const PART: f32 = 12700.0;

/// What a style says about its paragraphs. Nothing where it leaves that to another.
#[derive(Clone, Default)]
struct Like {
    after: Option<String>,
    level: Option<u8>,
    list: Option<(String, usize)>,
    further: u8,
    side: Option<Side>,
    style: Style,
}

struct Level {
    kind: String,
    /// With `%1` for the number of the first level.
    text: String,
    begin: u32,
}

struct Reading {
    folder: Folder,
    others: HashMap<String, (String, String)>,
    styles: HashMap<String, Like>,
    /// By the number of the list, its levels and which other list it goes on from.
    lists: HashMap<String, (String, Vec<Level>)>,
    /// Of letters that nothing is said about.
    size: f32,
    counts: HashMap<String, Vec<u32>>,
    pictures: HashMap<String, Arc<[u8]>>,
    left: usize,
}

pub fn blocks(bytes: &Arc<[u8]>) -> Option<Vec<Block>> {
    let mut folder = Folder::open(bytes)?;
    let text = folder.text(DOCUMENT)?;
    let xml = parse(&text)?;
    let looks = folder.text("word/styles.xml").unwrap_or_default();
    let mut reading = Reading {
        others: folder.others(DOCUMENT),
        size: usual(&looks),
        styles: styles(&looks),
        lists: lists(&folder.text("word/numbering.xml").unwrap_or_default()),
        folder,
        counts: HashMap::new(),
        pictures: HashMap::new(),
        left: MOST_BLOCKS,
    };
    let mut all = Vec::new();
    reading.inside(xml.root_element().child("body")?, 0, &mut all);
    Some(all)
}

fn usual(text: &str) -> f32 {
    let xml = parse(text);
    let says = xml
        .as_ref()
        .and_then(|xml| xml.root_element().child("docDefaults")?.child("rPrDefault")?.child("rPr"));
    let mut style = Style::default();
    look(says, &mut style);
    style.size.unwrap_or(10.0)
}

fn styles(text: &str) -> HashMap<String, Like> {
    let Some(xml) = parse(text) else { return HashMap::new() };
    let mut all = HashMap::new();
    for style in xml.root_element().children().filter(|node| node.is("style")) {
        let Some(id) = style.has("styleId") else { continue };
        let name = style.child("name").and_then(|name| name.has("val")).unwrap_or_default();
        let name = name.to_lowercase();
        let mut like = paragraph(style.child("pPr"));
        like.after = style.child("basedOn").and_then(|on| on.has("val")).map(String::from);
        look(style.child("rPr"), &mut like.style);
        let level = name.strip_prefix("heading ").and_then(|level| level.trim().parse().ok());
        like.level = level.or((name == "title").then_some(1)).or(like.level);
        // Lists further in may each be one of their own, as "List Bullet 2".
        if let Some((_, deeper)) = name.rsplit_once(' ').filter(|_| name.starts_with("list ")) {
            like.further = deeper.parse::<u8>().unwrap_or(1).clamp(1, 9) - 1;
        }
        all.insert(id.to_string(), like);
    }
    all
}

fn paragraph(says: Option<Node>) -> Like {
    let Some(says) = says else { return Like::default() };
    let level = says.child("outlineLvl").and_then(|level| level.has("val"));
    let list = says.child("numPr").and_then(|list| {
        let value = |name| list.child(name).and_then(|node| node.has("val"));
        let depth = value("ilvl").and_then(|depth| depth.parse().ok()).unwrap_or(0);
        Some((value("numId")?.to_string(), depth))
    });
    let side = says.child("jc").and_then(|side| side.has("val")).map(|side| match side {
        "center" => Side::Middle,
        "right" | "end" => Side::End,
        _ => Side::Start,
    });
    let level = level.and_then(|level| level.parse::<u8>().ok()).filter(|level| *level < 9);
    Like { level: level.map(|level| level + 1), list, side, ..Like::default() }
}

/// What `<w:rPr>` says on top of `style`.
fn look(says: Option<Node>, style: &mut Style) {
    let Some(says) = says else { return };
    for (name, on) in [("b", &mut style.bold), ("i", &mut style.italic), ("u", &mut style.under)] {
        if says.child(name).is_some() {
            *on = says.on(name);
        }
    }
    let value = |name| says.child(name).and_then(|node| node.has("val"));
    // In halves of a point.
    if let Some(size) = value("sz").and_then(|size| size.parse::<f32>().ok()) {
        style.size = Some(size / 2.0);
    }
    if let Some(said) = value("color") {
        style.color = color(said);
    }
    if let Some(font) = says.child("rFonts").and_then(|fonts| fonts.has("ascii")) {
        let font = font.to_lowercase();
        style.even =
            ["courier", "consolas", "mono", "menlo"].iter().any(|even| font.contains(even));
    }
}

fn lists(text: &str) -> HashMap<String, (String, Vec<Level>)> {
    let Some(xml) = parse(text) else { return HashMap::new() };
    let of = |id: &str| {
        let list = xml
            .root_element()
            .children()
            .find(|node| node.is("abstractNum") && node.has("abstractNumId") == Some(id))?;
        let level = |level: Node| {
            let value = |name| level.child(name).and_then(|node| node.has("val"));
            Level {
                kind: value("numFmt").unwrap_or("decimal").into(),
                text: value("lvlText").unwrap_or_default().into(),
                begin: value("start").and_then(|from| from.parse().ok()).unwrap_or(1),
            }
        };
        Some(list.children().filter(|node| node.is("lvl")).take(9).map(level).collect())
    };
    let numbers = xml.root_element().children().filter(|node| node.is("num"));
    let one = |node: Node| {
        let which = node.child("abstractNumId")?.has("val")?;
        // One that begins anew counts by itself.
        let again = node.child("lvlOverride").is_some();
        let id = node.has("numId")?;
        let counts = if again { format!("again {id}") } else { which.into() };
        Some((id.to_string(), (counts, of(which)?)))
    };
    numbers.take(5000).filter_map(one).collect()
}

/// A number as Word counts: 4, d, iv.
fn counted(n: u32, kind: &str) -> String {
    let letters = |n: u32| {
        let letter = char::from(b'a' + (n.max(1) - 1) as u8 % 26);
        letter.to_string().repeat((n.max(1) as usize - 1) / 26 % 5 + 1)
    };
    let roman = |mut n: u32| {
        let mut all = String::new();
        let parts = [
            (1000, "m"),
            (900, "cm"),
            (500, "d"),
            (400, "cd"),
            (100, "c"),
            (90, "xc"),
            (50, "l"),
            (40, "xl"),
            (10, "x"),
            (9, "ix"),
            (5, "v"),
            (4, "iv"),
            (1, "i"),
        ];
        n = n.min(3999);
        for (worth, letters) in parts {
            while n >= worth {
                all.push_str(letters);
                n -= worth;
            }
        }
        all
    };
    match kind {
        "lowerLetter" => letters(n),
        "upperLetter" => letters(n).to_uppercase(),
        "lowerRoman" => roman(n),
        "upperRoman" => roman(n).to_uppercase(),
        "decimalZero" => format!("{n:02}"),
        _ => n.to_string(),
    }
}

impl Reading {
    /// The style of this name with all that it is made from.
    fn like(&self, name: &str) -> Like {
        let mut all = Vec::new();
        let mut next = Some(name);
        while let Some(like) = next.and_then(|name| self.styles.get(name)) {
            all.push(like);
            next = like.after.as_deref().filter(|_| all.len() < 20);
        }
        let mut whole = Like::default();
        for like in all.into_iter().rev() {
            whole.level = like.level.or(whole.level);
            whole.further = like.further.max(whole.further);
            whole.side = like.side.or(whole.side);
            whole.list = like.list.clone().or(whole.list);
            whole.style.bold |= like.style.bold;
            whole.style.italic |= like.style.italic;
            whole.style.even |= like.style.even;
            whole.style.size = like.style.size.or(whole.style.size);
            whole.style.color = like.style.color.or(whole.style.color);
        }
        whole
    }

    fn inside(&mut self, node: Node, deep: usize, to: &mut Vec<Block>) {
        for child in node.children().filter(Node::is_element) {
            if self.left == 0 || deep > DEEPEST {
                return;
            }
            match child.tag_name().name() {
                "p" => self.paragraph(child, deep, to),
                "tbl" => self.table(child, deep, to),
                "sdt" | "sdtContent" | "ins" | "smartTag" | "customXml" => {
                    self.inside(child, deep + 1, to);
                }
                _ => {}
            }
        }
    }

    fn table(&mut self, table: Node, deep: usize, to: &mut Vec<Block>) {
        let mut rows = Vec::new();
        for row in table.children().filter(|node| node.is("tr")) {
            let head = row.child("trPr").is_some_and(|says| says.on("tblHeader"));
            let mut cells = Vec::new();
            for cell in row.children().filter(|node| node.is("tc")) {
                let says = cell.child("tcPr");
                let across = says.and_then(|says| says.child("gridSpan")?.has("val")?.parse().ok());
                let mut blocks = Vec::new();
                self.inside(cell, deep + 1, &mut blocks);
                cells.push(Cell { blocks, across: across.unwrap_or(1).clamp(1, 100), head });
            }
            rows.push(cells);
            if self.left == 0 {
                break;
            }
        }
        self.left = self.left.saturating_sub(1);
        to.push(Block::Table(rows));
    }

    fn paragraph(&mut self, node: Node, deep: usize, to: &mut Vec<Block>) {
        let says = node.child("pPr");
        let own = paragraph(says);
        let name = says.and_then(|says| says.child("pStyle")?.has("val"));
        let like = name.map(|name| self.like(name)).unwrap_or_default();
        let level = own.level.or(like.level).filter(|level| (1..=6).contains(level));
        let side = own.side.or(like.side).unwrap_or_default();
        let list = own.list.or(like.list).filter(|(id, _)| id != "0");
        let mut style = like.style;
        style.size = style.size.or(Some(self.size));
        if level.is_some() {
            // A heading looks like the app's own.
            style = Style { italic: style.italic, ..Style::default() };
        }
        let (mut mark, mut depth) = (None, 0);
        if let Some((id, at)) = list {
            (mark, depth) = (self.mark(&id, at), at as u8 + 1 + like.further);
        }
        let mut words = Words::default();
        let mut parts = Vec::new();
        self.runs(node, &style, deep, &mut words, &mut parts);
        let words = std::mem::take(&mut words);
        if parts.is_empty() || !words.is_empty() {
            parts.push(Block::words(words));
        }
        for part in parts {
            let part = match (part, level) {
                (Block::Words { words, .. }, Some(_)) if words.is_empty() => continue,
                (Block::Words { words, .. }, Some(level)) => {
                    let numbered = mark.take().map(|mark| {
                        let mut all = Words::from(&*format!("{mark} "));
                        all.0.extend(words.0.clone());
                        all
                    });
                    Block::Heading(level, numbered.unwrap_or(words), side)
                }
                (Block::Words { words, .. }, None) => {
                    Block::Words { words, side, depth, mark: mark.take() }
                }
                (other, _) => other,
            };
            self.left = self.left.saturating_sub(1);
            to.push(part);
        }
    }

    fn mark(&mut self, id: &str, at: usize) -> Option<String> {
        let (counts, levels) = self.lists.get(id)?;
        let level = levels.get(at)?;
        let counted_to = self.counts.entry(counts.clone()).or_default();
        while counted_to.len() <= at {
            counted_to.push(levels.get(counted_to.len()).map_or(1, |level| level.begin) - 1);
        }
        counted_to[at] = counted_to[at].saturating_add(1);
        counted_to.truncate(at + 1);
        match &*level.kind {
            // Its own sign is of a font that nobody has.
            "bullet" => Some(["•", "◦", "▪"][at % 3].into()),
            "none" => None,
            _ => {
                let mut text = level.text.clone();
                for (n, count) in counted_to.iter().enumerate() {
                    let kind = levels.get(n).map_or("decimal", |level| &level.kind);
                    text = text.replace(&format!("%{}", n + 1), &counted((*count).max(1), kind));
                }
                Some(text)
            }
        }
    }

    fn runs(
        &mut self,
        node: Node,
        style: &Style,
        deep: usize,
        words: &mut Words,
        to: &mut Vec<Block>,
    ) {
        if deep > DEEPEST {
            return;
        }
        for child in node.children().filter(Node::is_element) {
            match child.tag_name().name() {
                "r" => {
                    let mut style = style.clone();
                    look(child.child("rPr"), &mut style);
                    self.run(child, &style, deep, words, to);
                }
                "hyperlink" => {
                    let id = child.has("id").and_then(|id| self.others.get(id));
                    let mut style = style.clone();
                    style.link = id.map(|(_, to)| (&**to).into());
                    self.runs(child, &style, deep + 1, words, to);
                }
                "ins" | "smartTag" | "sdt" | "sdtContent" | "fldSimple" | "customXml" => {
                    self.runs(child, style, deep + 1, words, to);
                }
                _ => {}
            }
        }
    }

    fn run(
        &mut self,
        run: Node,
        style: &Style,
        deep: usize,
        words: &mut Words,
        to: &mut Vec<Block>,
    ) {
        for part in run.children().filter(Node::is_element) {
            match part.tag_name().name() {
                "t" => words.push(part.text().unwrap_or_default(), style),
                "tab" => words.push("\t", style),
                "br" if part.has("type") == Some("page") => {
                    if !words.is_empty() {
                        to.push(Block::words(std::mem::take(words)));
                    }
                    to.push(Block::Line);
                }
                "br" | "cr" => words.push("\n", style),
                "noBreakHyphen" => words.push("-", style),
                "drawing" | "pict" | "object" | "AlternateContent" => {
                    self.drawing(part, deep, words, to);
                }
                _ => {}
            }
        }
    }

    /// A picture, or a box with words in it.
    fn drawing(&mut self, node: Node, deep: usize, words: &mut Words, to: &mut Vec<Block>) {
        // The same is in it twice, for older versions of Word.
        let inside = node.descendants().find(|node| node.is("Choice")).unwrap_or(node);
        let mut pictures = Vec::new();
        for one in inside.descendants() {
            let id = match one.tag_name().name() {
                "blip" => one.has("embed"),
                "imagedata" => one.has("id"),
                _ => None,
            };
            let around = one.ancestors().find(|node| node.is("inline") || node.is("anchor"));
            let size = around.and_then(|around| {
                let says = around.child("extent")?;
                let of = |name| Some(says.has(name)?.parse::<f32>().ok()? / PART);
                Some([of("cx")?, of("cy")?])
            });
            if let Some(picture) = id.and_then(|id| self.picture(id)) {
                pictures.push(Block::Picture(picture, size));
            }
        }
        let boxed = inside.descendants().find(|node| node.is("txbxContent"));
        if (!pictures.is_empty() || boxed.is_some()) && !words.is_empty() {
            to.push(Block::words(std::mem::take(words)));
        }
        to.append(&mut pictures);
        if let Some(boxed) = boxed {
            self.inside(boxed, deep + 1, to);
        }
    }

    fn picture(&mut self, id: &str) -> Option<Arc<[u8]>> {
        let (kind, name) = self.others.get(id)?;
        if kind != "image" {
            return None;
        }
        if let Some(there) = self.pictures.get(name) {
            return Some(there.clone());
        }
        let bytes: Arc<[u8]> = self.folder.bytes(name)?.into();
        self.pictures.insert(name.clone(), bytes.clone());
        Some(bytes)
    }
}
