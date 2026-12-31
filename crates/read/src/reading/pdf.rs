//! Pages of a PDF as pictures. They are drawn one after another on a thread of their own, the ones
//! that somebody looks at first.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};

use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::hayro_syntax::object::{Array, Dict, Name, Rect, String as Text};
use hayro::hayro_syntax::page::Page;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings};

use crate::{Drawn, Leads, Pages, Wanted};

const MOST_PAGES: usize = 5000;
/// Of one picture. A page may say that it is as large as a house.
const MOST_DOTS: f32 = 24e6;
const LONGEST: f32 = 16_000.0;

pub fn pages(bytes: Arc<[u8]>) -> Option<Pages> {
    let (tell, told) = mpsc::channel();
    let (ask, asked) = mpsc::channel();
    std::thread::Builder::new()
        .name("draws pages".into())
        .stack_size(16 << 20)
        .spawn(move || {
            let work = AssertUnwindSafe(|| draw(bytes, tell, asked));
            if catch_unwind(work).is_err() {
                log::warn!("the pages of a document could not be drawn, and that ended badly");
            }
        })
        .ok()?;
    let (sizes, leads) = told.recv().ok()?;
    Some(Pages { sizes, leads, ask: Box::new(move |wanted| drop(ask.send(wanted))) })
}

type Found = (Vec<[f32; 2]>, Vec<Vec<Leads>>);

fn draw(bytes: Arc<[u8]>, tell: Sender<Found>, asked: Receiver<Wanted>) {
    // One with a password is not read either.
    let Ok(pdf) = Pdf::new(Arc::new(bytes)) else { return };
    let pages = pdf.pages();
    let pages = &pages[..pages.len().min(MOST_PAGES)];
    if pages.is_empty() {
        return;
    }
    let size = |page: &Page| {
        let (wide, high) = page.render_dimensions();
        [wide, high].map(|size| if size.is_finite() { size.clamp(1.0, 100_000.0) } else { 100.0 })
    };
    let sizes: Vec<_> = pages.iter().map(size).collect();
    let leads = pages.iter().zip(&sizes).map(|(page, size)| leads(page, *size)).collect();
    if tell.send((sizes.clone(), leads)).is_err() {
        return;
    }
    let cache = RenderCache::new();
    let mut next = asked.recv().ok();
    while let Some(wanted) = next.take() {
        for which in wanted.pages {
            next = asked.try_iter().last();
            if next.is_some() {
                break;
            }
            let Some((page, size)) = pages.get(which).zip(sizes.get(which)) else { continue };
            let by = scale(*size, wanted.wide as f32);
            let one = || {
                let how = PixmapSettings { x_scale: by, y_scale: by, bg_color: WHITE };
                let settings = InterpreterSettings::default();
                hayro::render(page, &cache, &settings, &RenderSettings::default(), &how)
            };
            // The others may still be fine.
            let drawn = catch_unwind(AssertUnwindSafe(one)).ok();
            let drawn = drawn.filter(|drawn| drawn.width() > 0 && drawn.height() > 0);
            (wanted.done)(
                which,
                drawn.map(|drawn| Drawn {
                    wide: drawn.width().into(),
                    high: drawn.height().into(),
                    // Nothing is seen through on white.
                    dots: drawn.data_as_u8_slice().to_vec(),
                }),
            );
        }
        if next.is_none() {
            next = asked.recv().ok();
        }
    }
}

fn scale([w, h]: [f32; 2], wide: f32) -> f32 {
    let most = (MOST_DOTS / (w * h)).sqrt().min(LONGEST / w.max(h));
    // Never less than one dot.
    (wide / w).min(most).max(1.01 / w.min(h))
}

fn leads(page: &Page, [wide, high]: [f32; 2]) -> Vec<Leads> {
    let Some(notes) = page.raw().get::<Array>("Annots") else { return Vec::new() };
    let [a, b, c, d, e, f] = page.initial_transform(true).as_coeffs();
    let one = |note: Dict| {
        if note.get::<Name>("Subtype")?.as_str() != "Link" {
            return None;
        }
        let to = note.get::<Dict>("A")?.get::<Text>("URI")?;
        let to = std::str::from_utf8(to.as_bytes()).ok()?.to_string();
        let at = note.get::<Rect>("Rect")?;
        let on =
            |x: f64, y: f64| [(a * x + c * y + e) as f32 / wide, (b * x + d * y + f) as f32 / high];
        let ([x0, y0], [x1, y1]) = (on(at.x0, at.y0), on(at.x1, at.y1));
        let place = [x0.min(x1), y0.min(y1), (x1 - x0).abs(), (y1 - y0).abs()];
        place.iter().all(|part| part.is_finite()).then(|| Leads { place, to: to.into() })
    };
    notes.iter::<Dict>().take(1000).filter_map(one).collect()
}
