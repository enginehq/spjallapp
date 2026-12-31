//! Says what is read out of documents: `cargo run -p spjallapp-read --example show FILE...`

use std::sync::{Arc, mpsc};

use spjallapp_read::{Block, Document, Wanted, read};

fn main() {
    for name in std::env::args().skip(1) {
        let bytes: Arc<[u8]> = std::fs::read(&name).expect("no such file").into();
        let began = std::time::Instant::now();
        let read = read(&name, &bytes);
        println!("== {name} ({:?})", began.elapsed());
        match read {
            None => println!("cannot be read"),
            Some(Document::Text(blocks)) => show(&blocks, 0),
            Some(Document::Sheets(sheets)) => {
                for sheet in sheets {
                    println!("sheet {:?} with {} rows", sheet.name, sheet.rows.len());
                    for row in sheet.rows.iter().take(8) {
                        let words = row.iter().map(|field| &*field.words);
                        println!("  {}", words.collect::<Vec<_>>().join(" | "));
                    }
                }
            }
            Some(Document::Slides(slides)) => {
                for slide in slides {
                    println!("slide {:.2} {} {:?}", slide.shape, slide.high, slide.back);
                    for item in slide.items {
                        println!("  at {:.2?} fill {:?} {:?}", item.place, item.fill, item.down);
                        show(&item.blocks, 4);
                    }
                }
            }
            Some(Document::Pages(pages)) => {
                println!("{} pages, the first {:?}", pages.sizes.len(), pages.sizes[0]);
                println!("leads {:?}", pages.leads);
                let (tell, told) = mpsc::channel();
                let all = (0..pages.sizes.len().min(5)).collect();
                let done = move |page, drawn: Option<spjallapp_read::Drawn>| {
                    // To look at them: `PAGES=folder`.
                    if let (Ok(to), Some(drawn)) = (std::env::var("PAGES"), &drawn) {
                        let mut bytes =
                            format!("P6 {} {} 255\n", drawn.wide, drawn.high).into_bytes();
                        bytes.extend(drawn.dots.chunks(4).flat_map(|dot| &dot[..3]));
                        std::fs::write(format!("{to}/page-{page}.ppm"), bytes)
                            .expect("no such folder");
                    }
                    let _ = tell.send((page, drawn.map(|drawn| (drawn.wide, drawn.high))));
                };
                (pages.ask)(Wanted { pages: all, wide: 1000, done: Box::new(done) });
                for (page, drawn) in told.iter().take(pages.sizes.len().min(5)) {
                    println!("  page {page} {drawn:?} after {:?}", began.elapsed());
                }
            }
        }
    }
}

fn show(blocks: &[Block], by: usize) {
    for block in blocks {
        match block {
            Block::Picture(bytes, size) => {
                println!("{:by$}picture of {} bytes, {size:?}", "", bytes.len());
            }
            Block::Table(rows) => {
                println!("{:by$}table", "");
                for row in rows {
                    println!("{:by$}  row", "");
                    for cell in row {
                        println!("{:by$}    cell over {} {}", "", cell.across, cell.head);
                        show(&cell.blocks, by + 6);
                    }
                }
            }
            Block::Words { words, side, depth, mark } => {
                println!("{:by$}{side:?} {depth} {mark:?} {}", "", said(words));
            }
            Block::Heading(level, words, side) => {
                println!("{:by$}heading {level} {side:?} {}", "", said(words));
            }
            other => println!("{:by$}{other:?}", ""),
        }
    }
}

fn said(words: &spjallapp_read::Words) -> String {
    let one = |(words, style): &(String, spjallapp_read::Style)| {
        let signs = [(style.bold, "b"), (style.italic, "i"), (style.under, "u"), (style.even, "e")];
        let signs: String = signs.iter().filter(|(on, _)| *on).map(|(_, sign)| *sign).collect();
        let size = style.size.map(|size| size.to_string()).unwrap_or_default();
        let color = style.color.map(|color| format!("{color:?}")).unwrap_or_default();
        format!("{words:?}{signs}{size}{color}{}", style.link.as_deref().unwrap_or_default())
    };
    words.0.iter().map(one).collect::<Vec<_>>().join(" ")
}
