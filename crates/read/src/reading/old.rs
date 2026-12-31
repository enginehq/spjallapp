//! What Word and PowerPoint wrote until 2007. Their words are taken out, and little of how they look.

use std::collections::HashMap;
use std::io::{Cursor, Read};
use std::sync::Arc;

use encoding_rs::WINDOWS_1252;

use super::{DEEPEST, MOST_BLOCKS};
use crate::{Block, Cell, Item, Side, Slide, Style, Words};

const MOST: u64 = 128 << 20;

type Folder = cfb::CompoundFile<Cursor<Arc<[u8]>>>;

fn open(bytes: &Arc<[u8]>) -> Option<Folder> {
    cfb::CompoundFile::open(Cursor::new(bytes.clone())).ok()
}

fn file(folder: &mut Folder, name: &str) -> Option<Vec<u8>> {
    let mut all = Vec::new();
    folder.open_stream(name).ok()?.take(MOST).read_to_end(&mut all).ok()?;
    Some(all)
}

fn two(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at.checked_add(2)?)?.try_into().ok()?))
}

fn four(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

fn part(bytes: &[u8], at: usize, long: usize) -> Option<&[u8]> {
    bytes.get(at..at.checked_add(long)?)
}

fn wide(bytes: &[u8]) -> String {
    let units = bytes.chunks_exact(2).map(|two| u16::from_le_bytes([two[0], two[1]]));
    char::decode_utf16(units).map(|letter| letter.unwrap_or('\u{fffd}')).collect()
}

fn narrow(bytes: &[u8]) -> String {
    WINDOWS_1252.decode_without_bom_handling(bytes).0.into_owned()
}

/// What Word says about a paragraph.
#[derive(Clone, Copy, Default)]
struct Line {
    level: Option<u8>,
    side: Side,
    table: bool,
    /// It only ends a row.
    row: bool,
}

/// The lines by where they end in the file.
fn lines(main: &[u8], table: &[u8]) -> Vec<(u32, Line)> {
    let mut all = Vec::new();
    let mut look = || {
        let list = part(table, four(main, 0x102)? as usize, four(main, 0x106)? as usize)?;
        let many = list.len().checked_sub(4)? / 8;
        for n in 0..many {
            let page = four(list, (many + 1 + n) * 4)? as usize & 0x3F_FFFF;
            let Some(page) = part(main, page * 512, 512) else { continue };
            let lines = page[511] as usize;
            for line in 0..lines {
                let Some(end) = four(page, (line + 1) * 4) else { break };
                let at = page.get((lines + 1) * 4 + line * 13).map_or(0, |at| *at as usize * 2);
                all.push((end, if at == 0 { Line::default() } else { said(page, at) }));
            }
        }
        Some(())
    };
    let _ = look();
    all.sort_by_key(|(end, _)| *end);
    all
}

fn said(page: &[u8], at: usize) -> Line {
    let (at, long) = match page.get(at) {
        Some(0) => (at + 2, page.get(at + 1).map_or(0, |long| *long as usize * 2)),
        Some(long) => (at + 1, *long as usize * 2 - 1),
        None => return Line::default(),
    };
    let says = &page[at.min(page.len())..(at + long).min(page.len())];
    let mut line = Line::default();
    if let Some(style @ 1..=6) = two(says, 0) {
        line.level = Some(style as u8);
    }
    let mut at = 2;
    while let Some(sign) = two(says, at) {
        let first = says.get(at + 2).copied().unwrap_or_default();
        match sign {
            0x2416 => line.table = first != 0,
            0x2417 => line.row = first != 0,
            0x2403 | 0x2461 => {
                line.side = match first {
                    1 => Side::Middle,
                    2 => Side::End,
                    _ => Side::Start,
                }
            }
            _ => {}
        }
        at += 2 + match sign >> 13 {
            0 | 1 => 1,
            2 | 4 | 5 => 2,
            3 => 4,
            7 => 3,
            // The one about the columns of a table says how long it is in two.
            _ if sign == 0xD608 => two(says, at + 2).unwrap_or(0) as usize + 1,
            _ => first as usize + 1,
        };
    }
    line
}

pub fn word(bytes: &Arc<[u8]>) -> Option<Vec<Block>> {
    let mut folder = open(bytes)?;
    let main = file(&mut folder, "WordDocument")?;
    let flags = two(&main, 0x0A)?;
    // Those with a password cannot be read, and those from before 1997 are something else.
    if flags & 0x0100 != 0 || two(&main, 2)? < 0xC1 {
        return None;
    }
    let table = file(&mut folder, if flags & 0x0200 != 0 { "1Table" } else { "0Table" })?;
    let mut left = four(&main, 0x4C)? as usize;
    let pieces = part(&table, four(&main, 0x1A2)? as usize, four(&main, 0x1A6)? as usize)?;
    let mut at = 0;
    while *pieces.get(at)? == 1 {
        at += 3 + two(pieces, at + 1)? as usize;
    }
    let pieces = part(pieces, at + 5, four(pieces, at + 1)? as usize)?;
    let many = pieces.len().checked_sub(4)? / 12;
    let lines = lines(&main, &table);
    let mut out = Out::default();
    for n in 0..many {
        let long = four(pieces, (n + 1) * 4)?.checked_sub(four(pieces, n * 4)?)? as usize;
        let long = long.min(left);
        left -= long;
        let from = four(pieces, (many + 1) * 4 + n * 8 + 2)?;
        let one = from & 0x4000_0000 != 0;
        let from = (from & 0x3FFF_FFFF) as usize / if one { 2 } else { 1 };
        let size = if one { 1 } else { 2 };
        let Some(bytes) = part(&main, from, long.checked_mul(size)?) else { continue };
        let text = if one { narrow(bytes) } else { wide(bytes) };
        // Two units are one letter only in signs like faces, which are never the end of a line.
        let mut at = from;
        for letter in text.chars() {
            at += size * if one { 1 } else { letter.len_utf16() };
            let line = matches!(letter, '\r' | '\u{7}' | '\u{c}').then(|| {
                let which = lines.partition_point(|(end, _)| (*end as usize) < at);
                lines.get(which).map(|(_, line)| *line).unwrap_or_default()
            });
            out.letter(letter, line);
        }
        if left == 0 || out.all.len() >= MOST_BLOCKS {
            break;
        }
    }
    if !out.words.is_empty() {
        out.line(Line::default());
    }
    out.table();
    Some(out.all)
}

#[derive(Default)]
struct Out {
    all: Vec<Block>,
    words: String,
    rows: Vec<Vec<Cell>>,
    row: Vec<Cell>,
    cell: Vec<Block>,
    /// Inside what a field does, which is not to be read, one for each it is in.
    does: Vec<bool>,
}

impl Out {
    fn letter(&mut self, letter: char, line: Option<Line>) {
        match letter {
            '\u{13}' => self.does.push(true),
            '\u{14}' => {
                if let Some(last) = self.does.last_mut() {
                    *last = false;
                }
            }
            '\u{15}' => drop(self.does.pop()),
            _ if self.does.contains(&true) => {}
            '\r' => self.line(line.unwrap_or_default()),
            '\u{c}' => {
                self.line(line.unwrap_or_default());
                self.table();
                self.all.push(Block::Line);
            }
            '\u{7}' => {
                let line = line.unwrap_or_default();
                if line.row {
                    self.words.clear();
                    let row = std::mem::take(&mut self.row);
                    if !row.is_empty() {
                        self.rows.push(row);
                    }
                    return;
                }
                self.line(Line { table: true, ..line });
                let blocks = std::mem::take(&mut self.cell);
                self.row.push(Cell { blocks, across: 1, head: false });
            }
            '\u{b}' => self.words.push('\n'),
            '\u{1e}' => self.words.push('-'),
            // Where a picture was, or a sign that only its own font has.
            '\u{1}'..='\u{8}' | '\u{1f}' | '\u{e}'..='\u{1d}' => {}
            _ => self.words.push(letter),
        }
    }

    fn line(&mut self, line: Line) {
        let words = Words::from(&*std::mem::take(&mut self.words));
        if words.is_empty() && line.table {
            return;
        }
        let block = match line.level {
            Some(_) if words.is_empty() => return,
            Some(level) => Block::Heading(level, words, line.side),
            None => Block::Words { words, side: line.side, depth: 0, mark: None },
        };
        if line.table {
            self.cell.push(block);
        } else {
            self.table();
            self.all.push(block);
        }
    }

    fn table(&mut self) {
        let mut row = std::mem::take(&mut self.row);
        if !self.cell.is_empty() {
            let blocks = std::mem::take(&mut self.cell);
            row.push(Cell { blocks, across: 1, head: false });
        }
        if !row.is_empty() {
            self.rows.push(row);
        }
        if !self.rows.is_empty() {
            self.all.push(Block::Table(std::mem::take(&mut self.rows)));
        }
    }
}

/// PowerPoint's file is things inside things, each with what it is and how long it is.
struct Thing<'a> {
    kind: u16,
    number: u16,
    holds: bool,
    inside: &'a [u8],
}

fn thing(bytes: &[u8], at: usize) -> Option<(Thing<'_>, usize)> {
    let first = two(bytes, at)?;
    let long = four(bytes, at + 4)? as usize;
    let from = at + 8;
    let to = from.saturating_add(long).min(bytes.len());
    let inside = bytes.get(from..to)?;
    let holds = first & 0xF == 0xF;
    Some((Thing { kind: two(bytes, at + 2)?, number: first >> 4, holds, inside }, to))
}

fn things(bytes: &[u8]) -> impl Iterator<Item = Thing<'_>> {
    let mut at = 0;
    std::iter::from_fn(move || {
        let (thing, next) = thing(bytes, at)?;
        at = next;
        Some(thing)
    })
}

impl Thing<'_> {
    fn text(&self) -> Option<String> {
        match self.kind {
            4000 => Some(wide(self.inside)),
            4008 => Some(narrow(self.inside)),
            _ => None,
        }
    }
}

/// Where the parts of the talk are by their numbers. Each time it was saved, only what was new was
/// written, at the end.
fn places(file: &[u8], user: &[u8]) -> Option<(u32, HashMap<u32, usize>)> {
    let mut places = HashMap::new();
    let mut next = four(user, 16)? as usize;
    let mut whole = None;
    for _ in 0..1000 {
        let (save, _) = thing(file, next).filter(|(save, _)| save.kind == 4085)?;
        whole = whole.or(four(save.inside, 16));
        let (list, _) = thing(file, four(save.inside, 12)? as usize)?;
        let mut at = 0;
        while let Some(first) = four(list.inside, at) {
            at += 4;
            for n in 0..first >> 20 {
                let Some(place) = four(list.inside, at) else { break };
                places.entry((first & 0xF_FFFF) + n).or_insert(place as usize);
                at += 4;
            }
        }
        next = four(save.inside, 8)? as usize;
        if next == 0 {
            break;
        }
    }
    Some((whole?, places))
}

pub fn slides(bytes: &Arc<[u8]>) -> Option<Vec<Slide>> {
    let mut folder = open(bytes)?;
    let file_ = file(&mut folder, "PowerPoint Document")?;
    let user = file(&mut folder, "Current User")?;
    let (whole, places) = places(&file_, &user)?;
    let (whole, _) = thing(&file_, *places.get(&whole)?)?;
    let mut size = [5760.0, 4320.0];
    // The number of each slide, and what is in its outline.
    let mut slides: Vec<(u32, Vec<(u32, String)>)> = Vec::new();
    for one in things(whole.inside) {
        match (one.kind, one.number) {
            (1001, _) => {
                let of =
                    |at| four(one.inside, at).map(|size| size as f32).filter(|size| *size > 9.0);
                size = [of(0).unwrap_or(size[0]), of(4).unwrap_or(size[1])];
            }
            (4080, 0) => {
                let mut kind = 1;
                for one in things(one.inside) {
                    match one.kind {
                        1011 => slides.push((four(one.inside, 0)?, Vec::new())),
                        3999 => kind = four(one.inside, 0).unwrap_or(1),
                        _ => {
                            if let (Some(text), Some(slide)) = (one.text(), slides.last_mut()) {
                                slide.1.push((kind, text));
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    // They were 576 to an inch.
    let high = size[1] / 8.0;
    let slide = |(number, outline): (u32, Vec<(u32, String)>)| {
        let mut items = Vec::new();
        if let Some((slide, _)) = places.get(&number).and_then(|at| thing(&file_, *at)) {
            shapes(slide.inside, &outline, size, 0, &mut items);
        }
        if items.is_empty() {
            items.extend(outline.iter().map(|(kind, text)| item(*kind, text, None)));
        }
        Slide { shape: size[0] / size[1], high, back: None, items }
    };
    let slides: Vec<_> = slides.into_iter().take(2000).map(slide).collect();
    (!slides.is_empty()).then_some(slides)
}

fn shapes(
    bytes: &[u8],
    outline: &[(u32, String)],
    size: [f32; 2],
    deep: usize,
    to: &mut Vec<Item>,
) {
    if deep > DEEPEST || to.len() > 1000 {
        return;
    }
    for one in things(bytes) {
        if one.kind != 0xF004 {
            if one.holds {
                shapes(one.inside, outline, size, deep + 1, to);
            }
            continue;
        }
        // A shape: where it is, and what it says.
        let mut place = None;
        let mut said = None;
        for part in things(one.inside) {
            if part.kind == 0xF010 && part.inside.len() == 8 {
                let of = |at| two(part.inside, at).unwrap_or(0) as i16 as f32;
                let [top, left, right, bottom] = [of(0), of(2), of(4), of(6)];
                let [wide, high] = size;
                place =
                    Some([left / wide, top / high, (right - left) / wide, (bottom - top) / high]);
            }
            if part.kind != 0xF00D {
                continue;
            }
            let mut kind = 4;
            for part in things(part.inside) {
                match part.kind {
                    3999 => kind = four(part.inside, 0).unwrap_or(4),
                    3998 => {
                        let which = four(part.inside, 0).unwrap_or(0) as usize;
                        said = outline.get(which).cloned();
                    }
                    _ => said = part.text().map(|text| (kind, text)).or(said),
                }
            }
        }
        if let Some((kind, text)) = said.filter(|(_, text)| !text.trim().is_empty()) {
            to.push(item(kind, &text, place));
        }
    }
}

fn item(kind: u32, text: &str, place: Option<[f32; 4]>) -> Item {
    let title = matches!(kind, 0 | 6);
    let style = Style {
        size: Some(match kind {
            0 | 6 => 36.0,
            1 | 5 | 7 | 8 => 24.0,
            _ => 18.0,
        }),
        ..Style::default()
    };
    let line = |line: &str| {
        let mut words = Words::default();
        words.push(&line.replace('\u{b}', "\n"), &style);
        let mark = (matches!(kind, 1 | 7 | 8) && !words.is_empty()).then(|| "•".to_string());
        let side = if title { Side::Middle } else { Side::Start };
        Block::Words { words, side, depth: 0, mark }
    };
    let blocks = text.trim_end_matches('\r').split('\r').take(1000).map(line).collect();
    let down = if title { Side::Middle } else { Side::Start };
    Item { place, fill: None, down, blocks }
}
