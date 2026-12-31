//! PowerPoint's files.

use std::collections::HashMap;
use std::sync::Arc;

use roxmltree::Node;

use super::word::PART;
use super::zipped::{Folder, Look, color, parse};
use super::{DEEPEST, MOST_BLOCKS};
use crate::{Block, Cell, Item, Side, Slide, Style, Words};

const TALK: &str = "ppt/presentation.xml";
const MOST_SLIDES: usize = 2000;
const LEVELS: usize = 9;
/// Of letters that nothing is said about.
const SIZE: f32 = 18.0;

type Others = HashMap<String, (String, String)>;

/// What is said about the paragraphs of one level. Nothing where another says it.
#[derive(Clone, Default)]
struct Like {
    size: Option<f32>,
    bold: Option<bool>,
    italic: Option<bool>,
    color: Option<[u8; 3]>,
    side: Option<Side>,
    mark: Option<Mark>,
}

#[derive(Clone, Copy, PartialEq)]
enum Mark {
    None,
    Dot,
    Number,
}

type Levels = [Like; LEVELS];

/// A place that the slides made after this one put something in.
struct Holder {
    kind: String,
    number: Option<String>,
    place: Option<[f32; 4]>,
    down: Option<Side>,
    levels: Levels,
}

/// What slides are made after: the master with its colors, or one of its layouts.
#[derive(Default)]
struct Model {
    holders: Vec<Holder>,
    titles: Levels,
    bodies: Levels,
    others: Levels,
    back: Option<[u8; 3]>,
    items: Vec<Item>,
    colors: Colors,
}

/// The colors of a theme by name.
#[derive(Clone, Default)]
struct Colors(HashMap<String, [u8; 3]>);

/// How what is inside a group stands on the slide.
#[derive(Clone, Copy)]
struct Within {
    by: [f32; 2],
    to: [f32; 2],
}

struct Reading {
    folder: Folder,
    size: [f32; 2],
    pictures: HashMap<String, Arc<[u8]>>,
    masters: HashMap<String, Arc<Model>>,
    layouts: HashMap<String, (Arc<Model>, Arc<Model>)>,
    left: usize,
}

pub fn slides(bytes: &Arc<[u8]>) -> Option<Vec<Slide>> {
    let mut folder = Folder::open(bytes)?;
    let text = folder.text(TALK)?;
    let xml = parse(&text)?;
    let talk = xml.root_element();
    let size = talk.child("sldSz").and_then(|size| pair(size, "cx", "cy"));
    let size = size.filter(|[w, h]| *w > 1.0 && *h > 1.0).unwrap_or([720.0, 540.0]);
    let others = folder.others(TALK);
    let mut reading = Reading {
        folder,
        size,
        pictures: HashMap::new(),
        masters: HashMap::new(),
        layouts: HashMap::new(),
        left: MOST_BLOCKS,
    };
    let list = talk.child("sldIdLst")?;
    let names = list.children().filter_map(|one| Some(&others.get(other(one, "id")?)?.1));
    let slides = names.take(MOST_SLIDES).filter_map(|name| reading.slide(name));
    Some(slides.collect()).filter(|slides: &Vec<_>| !slides.is_empty())
}

/// The name of another file. Something beside it may have the same name and be a number.
fn other<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    let found = node.attributes().find(|attribute| {
        attribute.name() == name
            && attribute.namespace().is_some_and(|space| space.ends_with("relationships"))
    });
    found.map(|found| found.value())
}

fn pair(node: Node, one: &str, two: &str) -> Option<[f32; 2]> {
    let of = |name| Some(node.has(name)?.parse::<f32>().ok()? / PART);
    Some([of(one)?, of(two)?])
}

impl Colors {
    /// The color that is in here, as `<a:srgbClr>` or by name.
    fn of(&self, node: Node) -> Option<[u8; 3]> {
        node.children().filter(Node::is_element).find_map(|said| {
            let value = said.has("val").unwrap_or_default();
            let found = match said.tag_name().name() {
                "srgbClr" => color(value)?,
                "sysClr" => color(said.has("lastClr")?)?,
                "schemeClr" => *self.0.get(value)?,
                "prstClr" => match value {
                    "white" => [255; 3],
                    "black" => [0; 3],
                    "red" => [255, 0, 0],
                    "green" => [0, 128, 0],
                    "blue" => [0, 0, 255],
                    "yellow" => [255, 255, 0],
                    _ => return None,
                },
                _ => return None,
            };
            Some(changed(found, said))
        })
    }

    fn fill(&self, node: Node) -> Option<[u8; 3]> {
        if let Some(fill) = node.child("solidFill") {
            return self.of(fill);
        }
        // Of one that goes from color to color, the first.
        self.of(node.child("gradFill")?.child("gsLst")?.child("gs")?)
    }
}

/// Lighter or darker, as is said inside the color.
fn changed(color: [u8; 3], said: Node) -> [u8; 3] {
    let mut color = color.map(f32::from);
    for change in said.children().filter(Node::is_element) {
        let Some(by) = change.has("val").and_then(|by| by.parse::<f32>().ok()) else { continue };
        let by = (by / 100_000.0).clamp(0.0, 4.0);
        color = color.map(|part| match change.tag_name().name() {
            "lumMod" | "shade" => part * by,
            "lumOff" => part + 255.0 * by,
            "tint" => 255.0 - (255.0 - part) * by,
            _ => part,
        });
    }
    color.map(|part| part.round() as u8)
}

fn down(body: Option<Node>) -> Option<Side> {
    match body?.child("bodyPr")?.has("anchor")? {
        "ctr" => Some(Side::Middle),
        "b" => Some(Side::End),
        _ => Some(Side::Start),
    }
}

fn like(says: Node, colors: &Colors) -> Like {
    let mut like = letters(says.child("defRPr"), colors);
    like.side = side(says);
    like.mark = mark(says);
    like
}

fn letters(says: Option<Node>, colors: &Colors) -> Like {
    let Some(says) = says else { return Like::default() };
    let yes = |name| says.has(name).map(|value| matches!(value, "1" | "true"));
    Like {
        // In hundredths of a point.
        size: says.has("sz").and_then(|size| size.parse::<f32>().ok()).map(|size| size / 100.0),
        bold: yes("b"),
        italic: yes("i"),
        color: colors.fill(says),
        ..Like::default()
    }
}

fn side(says: Node) -> Option<Side> {
    says.has("algn").map(|side| match side {
        "ctr" => Side::Middle,
        "r" => Side::End,
        _ => Side::Start,
    })
}

fn mark(says: Node) -> Option<Mark> {
    says.children().find_map(|node| match node.tag_name().name() {
        "buNone" => Some(Mark::None),
        "buChar" | "buBlip" => Some(Mark::Dot),
        "buAutoNum" => Some(Mark::Number),
        _ => None,
    })
}

fn levels(says: Option<Node>, colors: &Colors) -> Levels {
    std::array::from_fn(|n| {
        let level = says.and_then(|says| says.child(&format!("lvl{}pPr", n + 1)));
        level.map(|level| like(level, colors)).unwrap_or_default()
    })
}

/// What `over` says, and `like` where it says nothing.
fn onto(like: &Like, over: &Like) -> Like {
    Like {
        size: over.size.or(like.size),
        bold: over.bold.or(like.bold),
        italic: over.italic.or(like.italic),
        color: over.color.or(like.color),
        side: over.side.or(like.side),
        mark: over.mark.or(like.mark),
    }
}

fn holder<'a, 'i>(shape: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
    let about = shape.children().find(|node| node.tag_name().name().starts_with("nv"))?;
    about.child("nvPr")?.child("ph")
}

impl Holder {
    /// Whether this one is meant by a place of this kind and number.
    fn is(&self, kind: &str, number: Option<&str>) -> bool {
        match number {
            Some(number) => self.number.as_deref() == Some(number),
            None => plain(&self.kind) == plain(kind),
        }
    }
}

/// The kinds that the master knows.
fn plain(kind: &str) -> &str {
    match kind {
        "ctrTitle" | "title" => "title",
        "dt" | "ftr" | "sldNum" => kind,
        _ => "body",
    }
}

impl Reading {
    fn colors(&mut self, others: &Others, master: Node) -> Colors {
        let mut colors = Colors::default();
        let theme = others.values().find(|(kind, _)| kind == "theme").map(|(_, name)| name);
        let text = theme.and_then(|name| self.folder.text(name)).unwrap_or_default();
        if let Some(xml) = parse(&text) {
            let scheme =
                xml.root_element().child("themeElements").and_then(|all| all.child("clrScheme"));
            for one in scheme.into_iter().flat_map(|scheme| scheme.children()) {
                if let Some(color) = colors.of(one) {
                    colors.0.insert(one.tag_name().name().into(), color);
                }
            }
        }
        let says = master.child("clrMap");
        for (name, usual) in [("bg1", "lt1"), ("tx1", "dk1"), ("bg2", "lt2"), ("tx2", "dk2")] {
            let is = says.and_then(|says| says.has(name)).unwrap_or(usual);
            if let Some(color) = colors.0.get(is).copied() {
                colors.0.insert(name.into(), color);
            }
        }
        colors
    }

    fn model(&mut self, name: &str, master: Option<&Model>) -> Option<(Model, Others)> {
        let text = self.folder.text(name)?;
        let xml = parse(&text)?;
        let root = xml.root_element();
        let others = self.folder.others(name);
        let colors = match master {
            Some(master) => master.colors.clone(),
            None => self.colors(&others, root),
        };
        let page = root.child("cSld")?;
        let says = root.child("txStyles");
        let of = |name| levels(says.and_then(|says| says.child(name)), &colors);
        let mut model = Model {
            titles: of("titleStyle"),
            bodies: of("bodyStyle"),
            others: of("otherStyle"),
            colors,
            ..Model::default()
        };
        let tree = page.child("spTree")?;
        for shape in tree.children().filter(|node| node.is("sp")) {
            let Some(says) = holder(shape) else { continue };
            let body = shape.child("txBody");
            model.holders.push(Holder {
                kind: says.has("type").unwrap_or("obj").into(),
                number: says.has("idx").map(String::from),
                place: place(shape.child("spPr").and_then(|says| says.child("xfrm"))),
                down: down(body),
                levels: levels(body.and_then(|body| body.child("lstStyle")), &model.colors),
            });
        }
        // What stands on every slide by itself. Titles and such are only shown where they are filled.
        let (back, picture) = self.back(page, &others, &model.colors);
        model.back = back;
        model.items.extend(picture);
        let bare = Model { colors: model.colors.clone(), ..Model::default() };
        let models = (&bare, &bare);
        self.shapes(tree, &others, models, Within::ALL, false, 0, &mut model.items);
        Some((model, others))
    }

    fn back(
        &mut self,
        page: Node,
        others: &Others,
        colors: &Colors,
    ) -> (Option<[u8; 3]>, Option<Item>) {
        let Some(says) = page.child("bg") else { return (None, None) };
        if let Some(named) = says.child("bgRef") {
            return (colors.of(named), None);
        }
        let Some(says) = says.child("bgPr") else { return (None, None) };
        let picture = says.child("blipFill").and_then(|fill| self.picture(fill, others));
        let picture = picture.map(|picture| Item {
            place: Some([0.0, 0.0, 1.0, 1.0]),
            blocks: vec![Block::Picture(picture, None)],
            ..Item::default()
        });
        (colors.fill(says), picture)
    }

    fn models(&mut self, others: &Others) -> (Arc<Model>, Arc<Model>) {
        let of = |others: &Others, wanted: &str| {
            others.values().find(|(kind, _)| kind == wanted).map(|(_, name)| name.clone())
        };
        let Some(layout) = of(others, "slideLayout") else { return Default::default() };
        if let Some(there) = self.layouts.get(&layout) {
            return there.clone();
        }
        let others = self.folder.others(&layout);
        let master = of(&others, "slideMaster").map(|name| {
            if let Some(there) = self.masters.get(&name) {
                return there.clone();
            }
            let model = self.model(&name, None).map(|(model, _)| model).unwrap_or_default();
            self.masters.entry(name).or_insert(Arc::new(model)).clone()
        });
        let master = master.unwrap_or_default();
        let model = self.model(&layout, Some(&master)).map(|(model, _)| model);
        let both = (Arc::new(model.unwrap_or_default()), master);
        self.layouts.insert(layout, both.clone());
        both
    }

    fn slide(&mut self, name: &str) -> Option<Slide> {
        let text = self.folder.text(name)?;
        let xml = parse(&text)?;
        let others = self.folder.others(name);
        let page = xml.root_element().child("cSld")?;
        let (layout, master) = self.models(&others);
        let (back, picture) = self.back(page, &others, &master.colors);
        let mut items = Vec::new();
        let own = picture.is_some();
        items.extend(picture);
        for model in [&master, &layout] {
            for item in &model.items {
                let whole = item.place == Some([0.0, 0.0, 1.0, 1.0]);
                if !(own && whole) {
                    items.push(item.clone());
                }
            }
        }
        let tree = page.child("spTree")?;
        self.shapes(tree, &others, (&layout, &master), Within::ALL, true, 0, &mut items);
        let back = back.or(layout.back).or(master.back);
        Some(Slide { shape: self.size[0] / self.size[1], high: self.size[1], back, items })
    }

    #[allow(clippy::too_many_arguments)]
    fn shapes(
        &mut self,
        tree: Node,
        others: &Others,
        models: (&Model, &Model),
        within: Within,
        fills: bool,
        deep: usize,
        to: &mut Vec<Item>,
    ) {
        for node in tree.children().filter(Node::is_element) {
            if self.left == 0 || deep > DEEPEST {
                return;
            }
            self.left -= 1;
            let says = node.child("spPr");
            let at = place(says.and_then(|says| says.child("xfrm")));
            match node.tag_name().name() {
                "grpSp" => {
                    let says = node.child("grpSpPr").and_then(|says| says.child("xfrm"));
                    let inner = says.and_then(|says| within.inside(says)).unwrap_or(within);
                    self.shapes(node, others, models, inner, fills, deep + 1, to);
                }
                "AlternateContent" => {
                    let old = node.child("Fallback").or_else(|| node.child("Choice"));
                    if let Some(old) = old {
                        self.shapes(old, others, models, within, fills, deep + 1, to);
                    }
                }
                "pic" => {
                    let holder = holder(node).and_then(|says| self.held(says, models));
                    let place = at.or(holder.and_then(|(place, ..)| place));
                    let picture =
                        node.child("blipFill").and_then(|fill| self.picture(fill, others));
                    if let Some(picture) = picture {
                        to.push(Item {
                            place: place.map(|place| within.on(place, self.size)),
                            blocks: vec![Block::Picture(picture, None)],
                            ..Item::default()
                        });
                    }
                }
                "graphicFrame" => {
                    let table = node.descendants().find(|node| node.is("tbl"));
                    let Some(table) = table else { continue };
                    to.push(Item {
                        place: place(node.child("xfrm")).map(|place| within.on(place, self.size)),
                        blocks: vec![self.table(table, others, models)],
                        ..Item::default()
                    });
                }
                "sp" | "cxnSp" => {
                    let holder = holder(node);
                    if holder.is_some() && !fills {
                        continue;
                    }
                    let item = self.shape(node, holder, others, models, within);
                    if !item.blocks.is_empty() || item.fill.is_some() {
                        to.push(item);
                    }
                }
                _ => {}
            }
        }
    }

    /// What the layout and the master say about a place: where it is, and how its words look.
    fn held(
        &self,
        says: Node,
        models: (&Model, &Model),
    ) -> Option<(Option<[f32; 4]>, Option<Side>, Levels)> {
        let kind = says.has("type").unwrap_or("obj");
        let number = says.has("idx");
        let layout = models.0.holders.iter().find(|holder| holder.is(kind, number));
        let kind = layout.map_or(kind, |layout| &layout.kind);
        let master = models.1.holders.iter().find(|holder| holder.is(kind, None));
        let usual = match plain(kind) {
            "title" => &models.1.titles,
            "body" => &models.1.bodies,
            _ => &models.1.others,
        };
        let levels = std::array::from_fn(|n| {
            let mut like = usual[n].clone();
            for holder in [master, layout].into_iter().flatten() {
                like = onto(&like, &holder.levels[n]);
            }
            like
        });
        let first = |of: fn(&Holder) -> Option<[f32; 4]>| {
            layout.and_then(of).or_else(|| master.and_then(of))
        };
        let down = layout.and_then(|holder| holder.down).or(master.and_then(|holder| holder.down));
        Some((first(|holder| holder.place), down, levels))
    }

    fn shape(
        &mut self,
        node: Node,
        holder: Option<Node>,
        others: &Others,
        models: (&Model, &Model),
        within: Within,
    ) -> Item {
        let colors = &models.1.colors;
        let colors = if colors.0.is_empty() { &models.0.colors } else { colors };
        let says = node.child("spPr");
        let style = node.child("style");
        let held = holder.and_then(|says| self.held(says, models));
        let (at, usual_down, mut like) = held.unwrap_or((None, None, models.1.others.clone()));
        let at = place(says.and_then(|says| says.child("xfrm"))).or(at);
        let mut fill = says.and_then(|says| colors.fill(says));
        if fill.is_none() && !says.is_some_and(|says| says.child("noFill").is_some()) {
            let named = style.and_then(|style| style.child("fillRef"));
            fill = named
                .filter(|named| named.has("idx") != Some("0"))
                .and_then(|named| colors.of(named));
        }
        // A line has no inside.
        let line = node.is("cxnSp")
            || says.and_then(|says| says.child("prstGeom")?.has("prst")) == Some("line");
        if line {
            fill = None;
        }
        if let Some(color) = style.and_then(|style| colors.of(style.child("fontRef")?)) {
            for level in &mut like {
                level.color = Some(color);
            }
        }
        let body = node.child("txBody");
        let mut blocks = Vec::new();
        if let Some(body) = body {
            let own = levels(body.child("lstStyle"), colors);
            for (level, own) in like.iter_mut().zip(&own) {
                *level = onto(level, own);
            }
            blocks = self.words(body, &like, others, colors);
        }
        let picture = says.and_then(|says| self.picture(says.child("blipFill")?, others));
        if let Some(picture) = picture {
            blocks.insert(0, Block::Picture(picture, None));
        }
        Item {
            place: at.map(|place| within.on(place, self.size)),
            fill,
            blocks,
            down: down(body).or(usual_down).unwrap_or_default(),
        }
    }

    fn words(&mut self, body: Node, like: &Levels, others: &Others, colors: &Colors) -> Vec<Block> {
        // PowerPoint makes the letters smaller when they do not fit.
        let fit = body.child("bodyPr").and_then(|says| says.child("normAutofit")?.has("fontScale"));
        let fit = fit.and_then(|fit| fit.parse::<f32>().ok()).map_or(1.0, |fit| fit / 100_000.0);
        let mut blocks = Vec::new();
        let mut counts = [0u32; LEVELS];
        for line in body.children().filter(|node| node.is("p")) {
            let says = line.child("pPr");
            let depth = says.and_then(|says| says.has("lvl")?.parse().ok()).unwrap_or(0);
            let depth = usize::min(depth, LEVELS - 1);
            let mut like = like[depth].clone();
            if let Some(says) = says {
                like.side = side(says).or(like.side);
                like.mark = mark(says).or(like.mark);
            }
            let mut words = Words::default();
            for run in line.children().filter(Node::is_element) {
                let said = run.child("rPr");
                let like = onto(&like, &letters(said, colors));
                let link =
                    said.and_then(|said| others.get(other(said.child("hlinkClick")?, "id")?));
                let style = Style {
                    bold: like.bold == Some(true),
                    italic: like.italic == Some(true),
                    under: said.and_then(|said| said.has("u")).is_some_and(|under| under != "none"),
                    even: false,
                    size: Some(like.size.unwrap_or(SIZE) * fit.clamp(0.1, 1.0)),
                    color: like.color.or_else(|| colors.0.get("tx1").copied()),
                    link: link
                        .filter(|(kind, _)| kind == "hyperlink")
                        .map(|(_, to)| (&**to).into()),
                };
                match run.tag_name().name() {
                    "r" | "fld" => {
                        let text = run.child("t").and_then(|text| text.text());
                        words.push(text.unwrap_or_default(), &style);
                    }
                    "br" => words.push("\n", &style),
                    _ => {}
                }
            }
            for deeper in &mut counts[depth + 1..] {
                *deeper = 0;
            }
            let mark = match like.mark {
                _ if words.is_empty() => None,
                Some(Mark::Dot) => Some(["•", "–"][depth % 2].into()),
                Some(Mark::Number) => {
                    counts[depth] += 1;
                    Some(format!("{}.", counts[depth]))
                }
                _ => None,
            };
            self.left = self.left.saturating_sub(1);
            if self.left == 0 {
                break;
            }
            let side = like.side.unwrap_or_default();
            // Its first level with a dot is at the edge.
            blocks.push(Block::Words { words, side, depth: depth as u8, mark });
        }
        // An empty line at the end is only where somebody pressed the key once more.
        while matches!(blocks.last(), Some(Block::Words { words, .. }) if words.is_empty()) {
            blocks.pop();
        }
        blocks
    }

    fn table(&mut self, table: Node, others: &Others, models: (&Model, &Model)) -> Block {
        let first = table.child("tblPr").is_some_and(|says| says.has("firstRow") == Some("1"));
        let mut rows = Vec::new();
        for (n, row) in table.children().filter(|node| node.is("tr")).enumerate() {
            let mut cells = Vec::new();
            for cell in row.children().filter(|node| node.is("tc")) {
                // It is under the one before it.
                if cell.has("hMerge").is_some_and(|merged| merged != "0") {
                    continue;
                }
                let body = cell.child("txBody");
                let like = &models.1.others;
                let blocks = body.map(|body| self.words(body, like, others, &models.1.colors));
                let across = cell.has("gridSpan").and_then(|n| n.parse().ok()).unwrap_or(1);
                cells.push(Cell {
                    blocks: blocks.unwrap_or_default(),
                    across: across.clamp(1, 100),
                    head: first && n == 0,
                });
            }
            rows.push(cells);
            if self.left == 0 {
                break;
            }
        }
        Block::Table(rows)
    }

    fn picture(&mut self, fill: Node, others: &Others) -> Option<Arc<[u8]>> {
        let (kind, name) = others.get(other(fill.child("blip")?, "embed")?)?;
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

/// Where something is, in points: left, top, width and height.
fn place(says: Option<Node>) -> Option<[f32; 4]> {
    let says = says?;
    let [x, y] = pair(says.child("off")?, "x", "y")?;
    let [w, h] = pair(says.child("ext")?, "cx", "cy")?;
    Some([x, y, w, h])
}

impl Within {
    const ALL: Self = Self { by: [1.0; 2], to: [0.0; 2] };

    fn inside(self, says: Node) -> Option<Self> {
        let [x, y, w, h] = place(Some(says))?;
        let from = pair(says.child("chOff")?, "x", "y")?;
        let size = pair(says.child("chExt")?, "cx", "cy")?;
        let by = [w / size[0], h / size[1]].map(|by| if by.is_finite() { by } else { 1.0 });
        let own = [x - from[0] * by[0], y - from[1] * by[1]];
        Some(Self {
            by: [self.by[0] * by[0], self.by[1] * by[1]],
            to: [self.to[0] + own[0] * self.by[0], self.to[1] + own[1] * self.by[1]],
        })
    }

    /// As parts of the slide.
    fn on(self, [x, y, w, h]: [f32; 4], [wide, high]: [f32; 2]) -> [f32; 4] {
        [
            (x * self.by[0] + self.to[0]) / wide,
            (y * self.by[1] + self.to[1]) / high,
            w * self.by[0] / wide,
            h * self.by[1] / high,
        ]
    }
}
