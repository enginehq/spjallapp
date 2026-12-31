//! What Word, Excel and PowerPoint write: a packed folder of small files.

use std::collections::HashMap;
use std::io::{Cursor, Read};
use std::sync::Arc;

use roxmltree::{Document, Node, ParsingOptions};
use zip::ZipArchive;

/// One file in it, and all of them together. A small one may be made to unpack to a great deal.
const MOST: u64 = 64 << 20;
const MOST_TOGETHER: u64 = 256 << 20;

pub struct Folder {
    files: ZipArchive<Cursor<Arc<[u8]>>>,
    left: u64,
}

impl Folder {
    pub fn open(bytes: &Arc<[u8]>) -> Option<Self> {
        let files = ZipArchive::new(Cursor::new(bytes.clone())).ok()?;
        Some(Self { files, left: MOST_TOGETHER })
    }

    pub fn bytes(&mut self, name: &str) -> Option<Vec<u8>> {
        let file = self.files.by_name(name.trim_start_matches('/')).ok()?;
        let most = MOST.min(self.left);
        let mut all = Vec::new();
        file.take(most + 1).read_to_end(&mut all).ok()?;
        self.left -= (all.len() as u64).min(self.left);
        (all.len() as u64 <= most).then_some(all)
    }

    pub fn text(&mut self, name: &str) -> Option<String> {
        self.bytes(name).map(|bytes| super::text::letters(&bytes, false))
    }

    /// What the file `of` calls other files, and what they are: `(kind, name)`.
    pub fn others(&mut self, of: &str) -> HashMap<String, (String, String)> {
        let (folder, name) = of.rsplit_once('/').unwrap_or(("", of));
        let Some(text) = self.text(&format!("{folder}/_rels/{name}.rels")) else {
            return HashMap::new();
        };
        let Some(xml) = parse(&text) else { return HashMap::new() };
        let one = |node: Node| {
            let to = node.attribute("Target")?;
            let outside = node.attribute("TargetMode") == Some("External");
            let kind = node.attribute("Type")?.rsplit('/').next()?;
            let to = if outside { to.into() } else { at(folder, to) };
            // A picture on some server is not ours to fetch.
            let kind = if outside && kind != "hyperlink" { "outside" } else { kind };
            Some((node.attribute("Id")?.to_string(), (kind.to_string(), to)))
        };
        xml.root_element().children().filter_map(one).collect()
    }
}

/// Where a name leads from a folder.
fn at(folder: &str, to: &str) -> String {
    if let Some(whole) = to.strip_prefix('/') {
        return whole.into();
    }
    let mut parts: Vec<&str> = folder.split('/').filter(|part| !part.is_empty()).collect();
    for part in to.split('/') {
        match part {
            ".." => drop(parts.pop()),
            "." | "" => {}
            part => parts.push(part),
        }
    }
    parts.join("/")
}

pub fn parse(text: &str) -> Option<Document<'_>> {
    let how = ParsingOptions { nodes_limit: 5_000_000, ..Default::default() };
    Document::parse_with_options(text, how).ok()
}

/// Names are without what stands before the colon: files differ in that.
pub trait Look<'a, 'i> {
    fn is(&self, name: &str) -> bool;
    fn child(&self, name: &str) -> Option<Node<'a, 'i>>;
    fn has(&self, name: &str) -> Option<&'a str>;
    /// Whether something like `<w:b/>` is there and is not turned off again.
    fn on(&self, name: &str) -> bool;
}

impl<'a, 'i> Look<'a, 'i> for Node<'a, 'i> {
    fn is(&self, name: &str) -> bool {
        self.is_element() && self.tag_name().name() == name
    }

    fn child(&self, name: &str) -> Option<Node<'a, 'i>> {
        self.children().find(|child| child.is(name))
    }

    fn has(&self, name: &str) -> Option<&'a str> {
        self.attributes().find(|attribute| attribute.name() == name).map(|found| found.value())
    }

    fn on(&self, name: &str) -> bool {
        self.child(name)
            .is_some_and(|child| !matches!(child.has("val"), Some("0" | "false" | "none" | "off")))
    }
}

/// `RRGGBB`.
pub fn color(text: &str) -> Option<[u8; 3]> {
    let all = u32::from_str_radix(text, 16).ok().filter(|_| text.len() == 6)?;
    let [_, r, g, b] = all.to_be_bytes();
    Some([r, g, b])
}
