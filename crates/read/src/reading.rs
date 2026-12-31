//! Taking documents apart.

mod old;
mod page;
mod pdf;
mod rich;
mod slides;
mod tables;
mod text;
mod word;
mod zipped;

use std::sync::Arc;

use crate::{Block, Document, Kind, Office, kind};

/// More of these are left out.
const MOST_BLOCKS: usize = 50_000;
/// How far things may be inside each other.
const DEEPEST: usize = 60;

/// Takes a document apart. Nothing when it is not what its name says, or cannot be read. It may take
/// a while, so not where a window is drawn.
pub fn read(name: &str, bytes: &Arc<[u8]>) -> Option<Document> {
    let kind = kind(name).filter(|kind| kind.is(bytes))?;
    let bytes = bytes.clone();
    // What is far inside itself takes room to walk through.
    let reading = std::thread::Builder::new()
        .name("reads a document".into())
        .stack_size(16 << 20)
        .spawn(move || take_apart(kind, &bytes));
    match reading.ok()?.join() {
        Ok(read) => read,
        Err(_) => {
            log::warn!("a document could not be read, and that ended badly");
            None
        }
    }
}

fn take_apart(kind: Kind, bytes: &Arc<[u8]>) -> Option<Document> {
    let some = |blocks: Vec<Block>| (!blocks.is_empty()).then_some(Document::Text(blocks));
    match kind {
        Kind::Pdf => pdf::pages(bytes.clone()).map(Document::Pages),
        Kind::Page => some(page::blocks(&text::letters(bytes, true))),
        Kind::Text { even } => {
            Some(Document::Text(text::blocks(&text::letters(bytes, false), even)))
        }
        Kind::Rows(between) => {
            Some(Document::Sheets(vec![text::rows(&text::letters(bytes, false), between)]))
        }
        Kind::Office(Office::Word) => some(word::blocks(bytes)?),
        Kind::Office(Office::OldWord) => some(old::word(bytes)?),
        Kind::Office(Office::Excel | Office::OldExcel) => {
            tables::sheets(bytes).map(Document::Sheets)
        }
        Kind::Office(Office::Slides) => slides::slides(bytes).map(Document::Slides),
        Kind::Office(Office::OldSlides) => old::slides(bytes).map(Document::Slides),
        Kind::Office(Office::Rich) => some(rich::blocks(bytes)),
    }
}

#[cfg(test)]
mod tests;
