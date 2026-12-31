//! Draws a document that was taken apart: words, sheets of fields, slides and pages. For systems
//! without a view of their own that could be trusted with a file from somebody else.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::{Arc, mpsc};

use rune::{
    Align, Color, Cursor, El, Image, Link, MagnifyEvent, Pixels, ScrollPos, ScrollSpec, Span,
    SurfaceFit, TextStyle, Tx, Waker, col, el, rich, row, spacer,
};
use rune_kit::SegmentedControl;
use spjallapp_read::{Block, Document, Drawn, Sheet, Side, Slide, Style, Wanted, Words};

use crate::pictures::Pictures;
use crate::style::Look;
use crate::window::Window;

const PAGES: &str = "document-pages";
/// Lines of letters longer than this are hard to follow.
const COLUMN: f32 = 760.0;
/// Between two pages, and around them.
const GAP: f32 = 14.0;
/// A page beside others on a wide screen.
const PAGE: f32 = 860.0;
/// The largest and the smallest that a page is made. One that fills a phone does not become smaller.
const ZOOM: f32 = 6.0;
const SMALL: f32 = 0.4;
/// Rows of a table that are drawn together. A longer one is drawn in parts.
const TOGETHER: usize = 60;
/// Pictures of a document that are kept. Each takes some megabytes.
const PICTURES: usize = 12;
/// Pages before and after those on the screen that are drawn too.
const NEAR: usize = 1;

const FIELD: f32 = 30.0;
const NUMBERS: f32 = 52.0;
/// Columns are looked at again when this much was scrolled.
const STEP: f32 = 240.0;

/// A document on the screen.
pub struct Open {
    document: Document,
    /// What a row of the text shows: a block, and which rows of it if it is a table.
    lines: Vec<(usize, Range<usize>)>,
    /// The size of most of its letters, which are to be as large as ours.
    usual: Option<f32>,
    pub sheet: usize,
    /// How wide the columns of each sheet are, for letters of 14 points.
    wide: Vec<Vec<f32>>,
    /// Where it is scrolled to, and how large what shows it is.
    at: Cell<[f32; 2]>,
    room: Cell<[f32; 2]>,
    /// Which step to the side the columns were last drawn for.
    aside: i32,
    zoom: f32,
    /// How wide a page is at no zoom, in points. Nothing before it has been laid out.
    page: Cell<f32>,
    seen: Range<usize>,
    drawn: HashMap<usize, (u32, Option<Pixels>)>,
    asked: (Range<usize>, u32),
    told: (mpsc::Sender<Came>, mpsc::Receiver<Came>),
    pictures: RefCell<Kept>,
}

type Came = (usize, u32, Option<Drawn>);

/// The pictures in it, by where their bytes are, and when each was last drawn.
#[derive(Default)]
struct Kept {
    all: HashMap<usize, (Image, u64)>,
    undone: Vec<Image>,
    now: u64,
}

impl Open {
    pub fn new(document: Document) -> Self {
        let mut lines = Vec::new();
        let mut usual = None;
        if let Document::Text(blocks) = &document {
            usual = most_used(blocks);
            for (at, block) in blocks.iter().enumerate() {
                match block {
                    Block::Table(rows) => {
                        let parts = (0..rows.len()).step_by(TOGETHER);
                        lines.extend(parts.map(|from| (at, from..rows.len().min(from + TOGETHER))));
                    }
                    _ => lines.push((at, 0..0)),
                }
            }
        }
        let wide = match &document {
            Document::Sheets(sheets) => sheets.iter().map(columns_of).collect(),
            _ => Vec::new(),
        };
        Self {
            document,
            lines,
            usual,
            sheet: 0,
            wide,
            at: Cell::default(),
            room: Cell::default(),
            aside: 0,
            zoom: 1.0,
            page: Cell::default(),
            seen: 0..1,
            drawn: HashMap::new(),
            asked: (0..0, 0),
            told: mpsc::channel(),
            pictures: RefCell::default(),
        }
    }

    /// Whether it can be made larger.
    pub fn zooms(&self) -> bool {
        matches!(self.document, Document::Pages(_) | Document::Slides(_))
    }

    /// How high a page or a slide is with the room below it, at a zoom of one.
    fn high(&self, at: usize) -> f32 {
        let wide = self.page.get();
        match &self.document {
            Document::Pages(pages) => {
                let [w, h] = pages.sizes.get(at).copied().unwrap_or([1.0; 2]);
                wide * h / w + GAP
            }
            Document::Slides(slides) => wide / shape(slides.get(at)) + GAP,
            _ => 0.0,
        }
    }

    fn zoom(&mut self, by: f32, [x, y]: [f32; 2], tx: &mut Tx) {
        let before = self.zoom;
        let least = if self.page.get() >= self.room.get()[0] { 1.0 } else { SMALL };
        self.zoom = (before * by).clamp(least, ZOOM);
        let by = self.zoom / before;
        if by == 1.0 {
            return;
        }
        // What is under the fingers stays there.
        let [left, top] = self.at.get();
        let (left, top) = (((left + x) * by - x).max(0.0), ((top + y) * by - y).max(0.0));
        self.at.set([left, top]);
        tx.scroll_to_instant(PAGES, left, top);
    }

    /// Asks for the pages on the screen as they are to be drawn now.
    pub fn want(&mut self, scale: f32, waker: Option<&Waker>) {
        let Document::Pages(pages) = &self.document else { return };
        if self.page.get() == 0.0 {
            return;
        }
        let most = pages.sizes.len();
        let near = self.seen.start.saturating_sub(NEAR)..(self.seen.end + NEAR).min(most);
        // Until the screen has said it.
        let scale = if scale > 0.0 { scale } else { 2.0 };
        let wide = (self.page.get() * self.zoom * scale).round().max(1.0) as u32;
        if self.asked == (near.clone(), wide) {
            return;
        }
        self.asked = (near.clone(), wide);
        self.drawn.retain(|page, _| near.contains(page));
        let is = |page: &usize| self.drawn.get(page).is_some_and(|(drawn, _)| *drawn == wide);
        let mut left: Vec<_> = near.filter(|page| !is(page)).collect();
        left.sort_by_key(|page| !self.seen.contains(page));
        if left.is_empty() {
            return;
        }
        let (tell, waker) = (self.told.0.clone(), waker.cloned());
        let done = move |page, drawn| {
            let _ = tell.send((page, wide, drawn));
            if let Some(waker) = &waker {
                waker();
            }
        };
        (pages.ask)(Wanted { pages: left, wide, done: Box::new(done) });
    }

    /// Whether pages or pictures came since this was asked.
    pub fn came(&mut self) -> bool {
        let mut any = false;
        while let Ok((page, wide, drawn)) = self.told.1.try_recv() {
            if self.asked.0.contains(&page) {
                let picture = drawn.map(|page| Pixels::from_rgba(page.wide, page.high, page.dots));
                self.drawn.insert(page, (wide, picture));
                any = true;
            }
        }
        let Kept { all, undone, .. } = self.pictures.get_mut();
        let before = undone.len();
        undone.retain(|image| !image.is_ready() && image.error().is_none());
        while all.len() > PICTURES {
            let oldest = all.iter().min_by_key(|(_, (_, used))| *used).map(|(id, _)| *id);
            all.remove(&oldest.unwrap_or_default());
        }
        any || undone.len() < before
    }

    #[cfg(test)]
    pub fn kept(&self) -> Vec<usize> {
        self.drawn.keys().copied().collect()
    }

    fn picture(&self, bytes: &Arc<[u8]>, from: &Pictures) -> Option<Image> {
        let mut kept = self.pictures.borrow_mut();
        let Kept { all, undone, now } = &mut *kept;
        *now += 1;
        let id = Arc::as_ptr(bytes).cast::<u8>().addr();
        if let Some((image, used)) = all.get_mut(&id) {
            *used = *now;
            return Some(image.clone());
        }
        let image = from.of_document(bytes, COLUMN)?;
        undone.push(image.clone());
        all.insert(id, (image.clone(), *now));
        Some(image)
    }
}

/// The size of most of its letters.
fn most_used(blocks: &[Block]) -> Option<f32> {
    let mut many: HashMap<u32, usize> = HashMap::new();
    for block in blocks.iter().take(3000) {
        if let Block::Words { words, .. } = block {
            for (words, style) in &words.0 {
                if let Some(size) = style.size {
                    *many.entry((size * 2.0) as u32).or_default() += words.len();
                }
            }
        }
    }
    let most = many.into_iter().max_by_key(|(size, many)| (*many, *size));
    most.map(|(size, _)| size as f32 / 2.0).filter(|size| *size >= 4.0)
}

fn shape(slide: Option<&Slide>) -> f32 {
    slide.map_or(1.5, |slide| slide.shape).clamp(0.2, 5.0)
}

/// Where words stand, and what is behind them.
struct Place<'a> {
    s: &'a Window,
    open: &'a Open,
    look: &'a Look,
    behind: Color,
    /// The size of letters that nothing else is said about, and what all other sizes are times.
    size: f32,
    by: f32,
    /// On a slide everything is as it was made. Else it is made easy to read.
    slide: bool,
}

pub fn view(look: &Rc<Look>, open: &Open, width: f32, behind: Color) -> El {
    match &open.document {
        Document::Text(_) => text(look, open, width, behind),
        Document::Sheets(sheets) => all_sheets(look, open, sheets, width),
        Document::Slides(slides) => pages(look, open, slides.len(), width),
        Document::Pages(pages_) => pages(look, open, pages_.sizes.len(), width),
    }
}

fn text(look: &Rc<Look>, open: &Open, width: f32, behind: Color) -> El {
    let side = if look.phone { 18.0 } else { 40.0 };
    let wide = (width - 2.0 * side).min(COLUMN);
    let (above, below) = if look.phone { (10.0, 24.0 + look.low) } else { (26.0, 40.0) };
    let look = look.clone();
    let rows = col().w(wide).virtual_rows(
        open.lines.len(),
        40.0,
        |_: &Window, i| format!("line {i}").into(),
        move |s: &Window, i| {
            let Some((open, Document::Text(blocks))) =
                s.documents.open().map(|open| (open, &open.document))
            else {
                return el();
            };
            let Some((at, part)) = open.lines.get(i) else { return el() };
            let size = look.k.ty.ui.size + 1.0;
            let look = &*look;
            let place = Place {
                s,
                open,
                look,
                behind,
                size,
                by: open.usual.map_or(1.0, |usual| size / usual),
                slide: false,
            };
            match blocks.get(*at) {
                Some(Block::Table(rows)) => place.table(rows, part.clone(), wide),
                Some(block) => place.block(block, wide, i == 0),
                None => el(),
            }
        },
    );
    col()
        .key("document-text")
        .w_full()
        .h_full()
        .items_center()
        .scroll(ScrollSpec::default())
        .child(el().h(above))
        .child(rows)
        .child(el().h(below))
}

fn side(of: Side) -> Align {
    match of {
        Side::Start => Align::Start,
        Side::Middle => Align::Center,
        Side::End => Align::End,
    }
}

impl Place<'_> {
    fn words(&self, words: &Words, size: f32, weight: f32, to: Side) -> El {
        let c = &self.look.k.c;
        let sized = |style: &Style| match style.size {
            Some(said) if self.slide => said * self.by,
            // Nothing so small or so large that it is not read.
            Some(said) => (said * self.by).clamp(size * 0.8, size * 2.4),
            None => size,
        };
        let largest = words.0.iter().map(|(_, style)| sized(style)).fold(0.0, f32::max);
        let largest = if largest == 0.0 { size } else { largest };
        let mut all = String::new();
        let (mut spans, mut links) = (Vec::new(), Vec::new());
        for (words, style) in &words.0 {
            let from = all.len();
            all.push_str(words);
            let mut span = Span::new(from, all.len()).size(sized(style));
            (span.mono, span.italic) = (style.even, style.italic);
            if style.bold {
                span.weight = Some(weight.max(650.0));
            }
            let color = style.color.map(|[r, g, b]| Color::srgb_u8(r, g, b));
            let color = color.filter(|color| self.slide || color.contrast(self.behind) > 3.0);
            span.color = color;
            if let Some(to) = &style.link {
                let color = if self.slide { color } else { Some(c.text_accent) };
                span.color = color;
                span.underline = color.or(Some(c.text_accent));
                links.push(Link::new(from..all.len(), &**to));
            } else if style.under {
                span.underline = Some(color.unwrap_or(c.text_base));
            }
            spans.push(span);
        }
        let high = if self.slide { 1.2 } else { 1.45 };
        let base = if self.slide { Color::BLACK } else { c.text_base };
        let mut words = rich(all, spans)
            .font(TextStyle::new(largest, weight).lh(largest * high))
            .color(base)
            .wrap_anywhere()
            .align(side(to))
            .selectable(!self.look.touch);
        for link in links {
            words = words.link(link);
        }
        words.on_link(|s: &mut Window, to, tx: &mut Tx| s.follow_from_document(to, tx))
    }

    fn block(&self, block: &Block, wide: f32, first: bool) -> El {
        let c = &self.look.k.c;
        let size = self.size;
        match block {
            Block::Heading(level, words, to) => {
                let more = [1.75, 1.42, 1.2, 1.08][usize::from(level.clamp(&1, &4) - 1)];
                let above = if first { 0.0 } else { size * more * 0.8 };
                let words = self.words(words, size * more, 680.0, *to).w_full();
                let words = words.role("heading").level(u32::from(*level));
                col().w_full().pt(above).pb(size * 0.35).child(words)
            }
            Block::Words { words, side, depth, mark } => {
                let room = if self.slide { 0.0 } else { size * 0.3 };
                if words.is_empty() && mark.is_none() {
                    let large = words.0.first().and_then(|(_, style)| style.size);
                    let large = large.filter(|_| self.slide).map(|size| size * self.by);
                    return el().h(large.unwrap_or(size) * if self.slide { 1.2 } else { 0.7 });
                }
                // Deeper than this there would be no room left on a phone.
                let step = (size * 1.5).min(wide / 14.0);
                let deep = f32::from(*depth).min(8.0) * step;
                let line = row().w_full().py(room).items_start();
                match mark {
                    Some(mark) => {
                        let style = words.0.first().map(|(_, style)| Style {
                            size: style.size,
                            color: style.color,
                            ..Style::default()
                        });
                        let mut sign = Words::default();
                        sign.push(mark, &style.unwrap_or_default());
                        let own = words.0.first().and_then(|(_, style)| style.size);
                        let own = own.filter(|_| self.slide).map_or(size, |own| own * self.by);
                        let least = own * if self.slide { 1.1 } else { 1.4 };
                        let sign = self.words(&sign, size, 400.0, Side::Start).min_w(least);
                        let deep = if self.slide { deep } else { deep - step };
                        let sign = sign.pr(size * 0.4);
                        let words = self.words(words, size, 400.0, *side).grow(1.0).min_w(0.0);
                        line.pl(deep.max(0.0)).child(sign).child(words)
                    }
                    None => {
                        let words = self.words(words, size, 400.0, *side).grow(1.0).min_w(0.0);
                        line.pl(deep).child(words)
                    }
                }
            }
            Block::Typed(words) => {
                let style = Style { even: true, ..Style::default() };
                let mut all = Words::default();
                all.push(words, &style);
                self.words(&all, size * 0.9, 400.0, Side::Start).w_full()
            }
            Block::Table(rows) => self.table(rows, 0..rows.len().min(TOGETHER), wide),
            Block::Picture(bytes, said) => self.picture(bytes, *said, wide),
            Block::Line => {
                col().w_full().py(size * 1.2).child(el().w_full().h(1.0).fill(c.border_base))
            }
        }
    }

    fn picture(&self, bytes: &Arc<[u8]>, said: Option<[f32; 2]>, wide: f32) -> El {
        let image = self.open.picture(bytes, &self.s.pictures);
        let own = image.as_ref().and_then(Image::size).map(|[w, h]| [w as f32, h as f32]);
        // Of a kind that is not read, as those that Windows draws.
        if image.as_ref().is_none_or(|image| image.error().is_some()) {
            return el();
        }
        let [w, h] = said.or(own).unwrap_or([wide, wide * 0.6]).map(|side| side.max(1.0));
        let less = (wide / w).min(1.0);
        let place = el().w(w * less).h(h * less).radius(3.0).role("img");
        let place = match image.filter(|_| own.is_some()) {
            Some(image) => place.pixels_fit(image.pixels(), SurfaceFit::Fit),
            None => place.fill(self.look.k.c.border_muted),
        };
        row().w_full().py(self.size * 0.4).child(place)
    }

    fn table(&self, rows: &[Vec<spjallapp_read::Cell>], part: Range<usize>, wide: f32) -> El {
        let c = &self.look.k.c;
        let size = self.size * 0.93;
        let mut widths = columns(rows, wide, size);
        if self.slide {
            // It is as wide there as was said.
            let by = wide / widths.iter().sum::<f32>();
            widths.iter_mut().for_each(|column| *column *= by);
        }
        let all: f32 = widths.iter().sum();
        let pad = size * 0.55;
        let edge = if self.slide { Color::BLACK.alpha(0.3) } else { c.border_base };
        let last = part.end >= rows.len();
        let first = part.start == 0;
        let mut table =
            col().w(all).border_sides([1.0, 1.0, if last { 1.0 } else { 0.0 }, 1.0], edge);
        for (n, cells) in rows[part.clone()].iter().enumerate() {
            let mut line = row().w_full().items_stretch();
            if n > 0 {
                line = line.border_sides([1.0, 0.0, 0.0, 0.0], edge);
            }
            let mut at = 0;
            for cell in cells {
                let to = (at + cell.across.max(1)).min(widths.len());
                let w: f32 = widths[at.min(to)..to].iter().sum();
                let mut place = col().w(w).px(pad).py(pad * 0.5);
                if at > 0 {
                    place = place.border_sides([0.0, 0.0, 0.0, 1.0], edge);
                }
                if cell.head {
                    place = place.fill(if self.slide {
                        Color::BLACK.alpha(0.06)
                    } else {
                        c.bg_button_neutral
                    });
                }
                let inner = Place { size, s: self.s, open: self.open, look: self.look, ..*self };
                for block in &cell.blocks {
                    place = place.child(inner.block(block, (w - 2.0 * pad).max(10.0), true));
                }
                line = line.child(place);
                at = to;
            }
            table = table.child(line);
        }
        let above = if first && !self.slide { self.size * 0.6 } else { 0.0 };
        let below = if last && !self.slide { self.size * 0.6 } else { 0.0 };
        let place = col().w_full().pt(above).pb(below);
        if all > wide + 1.0 {
            // To the side by itself, or the words around it would go along.
            place.child(row().key("aside").w_full().scroll_x().child(table))
        } else {
            place.child(table)
        }
    }

    fn slide(&self, slide: &Slide, [w, h]: [f32; 2]) -> El {
        let white = [255; 3];
        let [r, g, b] = slide.back.unwrap_or(white);
        let mut card = el().w(w).h(h).fill(Color::srgb_u8(r, g, b)).clip_rounded(3.0);
        let mut flowing = col().w_full().h_full().px(h * 0.06).py(h * 0.06).gap(h * 0.03);
        let mut any = false;
        for item in &slide.items {
            let place = item.place.unwrap_or([0.0, 0.0, 0.88, 0.0]);
            let [left, top, wide, high] = place;
            let (wide, high) = (wide * w, high * h);
            let mut shape = col().w(wide);
            if let Some([r, g, b]) = item.fill {
                shape = shape.fill(Color::srgb_u8(r, g, b));
            }
            if let [Block::Picture(bytes, _)] = &*item.blocks {
                let image = self.open.picture(bytes, &self.s.pictures);
                if let Some(image) = image.filter(|image| image.size().is_some()) {
                    shape = shape.pixels_fit(image.pixels(), SurfaceFit::Fit);
                }
            } else {
                // PowerPoint keeps a tenth of an inch free at the sides, and half of it above.
                let pad = 7.2 * self.by;
                shape = shape.px(pad).py(pad / 2.0);
                shape = match item.down {
                    Side::Start => shape,
                    Side::Middle => shape.justify_center(),
                    Side::End => shape.justify_end(),
                };
                for block in &item.blocks {
                    shape = shape.child(self.block(block, wide - 2.0 * pad, true));
                }
            }
            if item.place.is_some() {
                card = card.child(shape.h(high).absolute(left * w, top * h));
            } else {
                flowing = flowing.child(shape);
                any = true;
            }
        }
        if any { card.child(flowing) } else { card }
    }
}

/// How wide the columns of a table are, by what is in them.
fn columns(rows: &[Vec<spjallapp_read::Cell>], wide: f32, size: f32) -> Vec<f32> {
    let many = rows.iter().map(|row| row.iter().map(|cell| cell.across.max(1)).sum::<usize>());
    let many = many.max().unwrap_or(1).clamp(1, 200);
    // The longest word of each, and the longest line.
    let mut need = vec![(0usize, 0usize); many];
    for row in rows.iter().take(300) {
        let mut at = 0;
        for cell in row {
            if let Some((word, line)) = need.get_mut(at).filter(|_| cell.across <= 1) {
                for block in &cell.blocks {
                    let (words, more) = match block {
                        Block::Heading(_, words, _) => (words.plain(), 0),
                        Block::Words { words, depth, .. } => (words.plain(), *depth as usize * 3),
                        Block::Typed(words) => (words.clone(), 0),
                        Block::Picture(..) => (String::new(), 24),
                        _ => continue,
                    };
                    let longest = words.split_whitespace().map(|word| word.chars().count()).max();
                    *word = (*word).max(longest.unwrap_or(0) + more);
                    let lines = words.lines().map(|line| line.chars().count()).max();
                    *line = (*line).max(lines.unwrap_or(0) + more);
                }
            }
            at += cell.across.max(1);
        }
    }
    let letter = size * 0.56;
    let room = |letters: usize| letters as f32 * letter + size * 1.6;
    let like: Vec<_> = need.iter().map(|(_, line)| room((*line).clamp(3, 60))).collect();
    let least: Vec<_> = need.iter().map(|(word, _)| room((*word).clamp(3, 14))).collect();
    let (all, few): (f32, f32) = (like.iter().sum(), least.iter().sum());
    if all <= wide {
        // One that is nearly as wide as the words around it is made just as wide.
        let by = if all > wide * 0.7 { wide / all } else { 1.0 };
        return like.iter().map(|wide| wide * by).collect();
    }
    if few >= wide {
        return least;
    }
    // What is left goes to those that want more than they have.
    let by = (wide - few) / (all - few).max(1.0);
    like.iter().zip(&least).map(|(like, least)| least + (like - least) * by).collect()
}

fn columns_of(sheet: &Sheet) -> Vec<f32> {
    let many = sheet.rows.iter().map(Vec::len).max().unwrap_or(0);
    let mut wide = vec![0usize; many];
    for row in sheet.rows.iter().take(500) {
        for (at, field) in row.iter().enumerate() {
            let letters = field.words.lines().next().unwrap_or_default().chars().count();
            wide[at] = wide[at].max(letters);
        }
    }
    wide.iter().map(|letters| (*letters as f32 * 8.2 + 24.0).clamp(64.0, 320.0)).collect()
}

/// A, B, … Z, AA, as Excel calls its columns.
fn called(mut at: usize) -> String {
    let mut name = Vec::new();
    loop {
        name.insert(0, char::from(b'A' + (at % 26) as u8));
        if at < 26 {
            return name.into_iter().collect();
        }
        at = at / 26 - 1;
    }
}

fn all_sheets(look: &Rc<Look>, open: &Open, sheets: &[Sheet], width: f32) -> El {
    let Some(sheet) = sheets.get(open.sheet) else { return el() };
    let c = &look.k.c;
    let large = look.k.ty.ui.size / 14.0;
    let widths = open.wide.get(open.sheet).into_iter().flatten();
    let widths: Vec<_> = widths.map(|wide| wide * large).collect();
    let all = NUMBERS + widths.iter().sum::<f32>();
    let high = (look.k.ty.ui.size + 16.0).max(FIELD).round();
    // Only the columns on the screen are drawn, and some beside them.
    let from = open.aside as f32 * STEP - STEP;
    let to = from + width + 3.0 * STEP;
    let look2 = look.clone();
    let rows = col()
        .w(all)
        .virtual_rows(
            sheet.rows.len() + 1,
            high,
            |_: &Window, i| format!("row {i}").into(),
            move |s: &Window, i| {
                let Some((open, Document::Sheets(sheets))) =
                    s.documents.open().map(|open| (open, &open.document))
                else {
                    return el();
                };
                let look = &*look2;
                let c = &look.k.c;
                let edge = c.border_muted;
                let head = c.bg_button_neutral;
                let fields = i.checked_sub(1).and_then(|i| sheets.get(open.sheet)?.rows.get(i));
                let number = if i == 0 { String::new() } else { i.to_string() };
                let number = row()
                    .w(NUMBERS)
                    .h(high)
                    .center()
                    .fill(head)
                    .border_sides([0.0, 1.0, 1.0, 0.0], edge)
                    .sticky_left(0.0)
                    .child(look.small(number));
                let mut line = row().w(all).h(high);
                let (mut x, mut before) = (NUMBERS, 0.0);
                let mut shown = Vec::new();
                for (at, wide) in widths.iter().enumerate() {
                    if x + wide < from {
                        before += wide;
                    } else if x < to {
                        let field =
                            fields.map(|fields| fields.get(at).cloned().unwrap_or_default());
                        let place = row()
                            .w(*wide)
                            .h(high)
                            .px(8.0)
                            .items_center()
                            .border_sides([0.0, 1.0, 1.0, 0.0], edge);
                        shown.push(match field {
                            Some(field) => {
                                let words = field.words.lines().next().unwrap_or_default();
                                let words = look.body(words).truncate().min_w(0.0);
                                let words = words.selectable(!look.touch);
                                let place = if field.number { place.justify_end() } else { place };
                                place.child(words)
                            }
                            None => place.fill(head).justify_center().child(look.small(called(at))),
                        });
                    }
                    x += wide;
                }
                line = line.child(number).child(el().w(before)).children(shown);
                if i == 0 { line.role("row") } else { line }
            },
        )
        .virtual_sticky_headers([0])
        .virtual_rows_version((open.sheet, open.aside));
    let sheet = el()
        .key(format!("sheet {}", open.sheet))
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll_xy()
        .on_scroll_offset_state(|s: &mut Window, pos: ScrollPos, tx| {
            let aside = (pos.offset[0] / STEP) as i32;
            match s.documents.open_mut() {
                Some(open) if open.aside != aside => open.aside = aside,
                _ => tx.live_only(),
            }
        })
        .child(col().w(all).child(rows).child(el().h(24.0)));
    let page = col().w_full().h_full().child(sheet);
    if sheets.len() < 2 {
        return page;
    }
    let names: Vec<&str> = sheets.iter().map(|sheet| &*sheet.name).collect();
    let tabs = SegmentedControl::new(&names, Some(open.sheet))
        .on_pick(|s: &mut Window, to, _| {
            if let Some(open) = s.documents.open_mut() {
                (open.sheet, open.aside) = (to, 0);
            }
        })
        .build(&look.k)
        .key("sheets");
    let tabs = row().w_full().px(12.0).py(8.0).scroll_x().child(tabs);
    let low = if look.phone { look.low } else { 0.0 };
    let edge = c.border_muted;
    page.child(tabs.border_sides([1.0, 0.0, 0.0, 0.0], edge)).child(el().h(low))
}

fn pages(look: &Rc<Look>, open: &Open, many: usize, width: f32) -> El {
    let page = if look.phone { width } else { (width - 2.0 * GAP).min(PAGE) };
    open.page.set(page);
    let zoom = open.zoom;
    let wide = (page * zoom).max(width);
    let look2 = look.clone();
    let rows = col()
        .w(wide)
        .virtual_rows(
            many,
            page * zoom,
            |_: &Window, i| format!("page {i}").into(),
            move |s: &Window, i| {
                let Some(open) = s.documents.open() else { return el() };
                let (w, h) = (page * zoom, open.high(i) * zoom);
                let paper = one_page(s, &look2, open, i, [w, h - GAP * zoom]);
                let paper = paper.border(1.0, Color::BLACK.alpha(0.12));
                row().w_full().h(h).justify_center().items_start().child(paper)
            },
        )
        .virtual_row_heights(|s: &Window, i| {
            s.documents.open().map_or(1.0, |open| open.high(i) * open.zoom)
        })
        .on_visible_rows(|s: &mut Window, rows| {
            s.see_pages(rows);
            false
        });
    let low = if look.phone { look.low + 8.0 } else { GAP };
    el().key(PAGES)
        .w_full()
        .h_full()
        .scroll_xy()
        .fill(look.k.c.bg_deep)
        .on_scroll_offset_state(|s: &mut Window, pos: ScrollPos, tx| {
            if let Some(open) = s.documents.open() {
                open.at.set(pos.offset);
                open.room.set(pos.viewport);
            }
            tx.live_only();
        })
        .on_magnify(|s: &mut Window, by: MagnifyEvent, tx| {
            if let Some(open) = s.documents.open_mut() {
                open.zoom(1.0 + by.delta, [by.x, by.y], tx);
            }
            s.want_pages();
            true
        })
        .child(col().w(wide).pt(if look.phone { 0.0 } else { GAP }).child(rows).child(el().h(low)))
}

fn one_page(s: &Window, look: &Look, open: &Open, at: usize, [w, h]: [f32; 2]) -> El {
    match &open.document {
        Document::Slides(slides) => {
            let Some(slide) = slides.get(at) else { return el() };
            let by = h / slide.high.max(1.0);
            let behind = Color::WHITE;
            let size = 18.0 * by;
            Place { s, open, look, behind, size, by, slide: true }.slide(slide, [w, h])
        }
        Document::Pages(pages) => {
            let mut paper = el().w(w).h(h).fill(Color::WHITE).role("img");
            if let Some((_, Some(picture))) = open.drawn.get(&at) {
                paper = paper.pixels(picture);
            }
            for lead in pages.leads.get(at).into_iter().flatten() {
                let ([x, y, wide, high], to) = (lead.place, lead.to.clone());
                paper = paper.child(
                    el().absolute(x * w, y * h)
                        .w(wide * w)
                        .h(high * h)
                        .cursor(Cursor::Pointer)
                        .role("link")
                        .on_press(move |s: &mut Window, tx: &mut Tx| {
                            s.follow_from_document(&to, tx);
                        }),
                );
            }
            paper
        }
        _ => spacer(),
    }
}

impl Window {
    fn see_pages(&mut self, rows: Range<usize>) {
        if let Some(open) = self.documents.open_mut() {
            open.seen = rows;
        }
        self.want_pages();
    }

    pub(crate) fn want_pages(&mut self) {
        let (scale, waker) = (self.documents.scale, self.waker.clone());
        if let Some(open) = self.documents.open_mut() {
            open.want(scale, waker.as_ref());
        }
    }

    pub(crate) fn zoom_document(&mut self, by: f32, tx: &mut Tx) {
        if let Some(open) = self.documents.open_mut() {
            let [w, h] = open.room.get();
            open.zoom(by, [w / 2.0, h / 2.0], tx);
        }
        self.want_pages();
    }
}
