//! Pictures that are on the screen: fetched, decoded, and let go of again.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use rune::{El, Image, ImageCache, SurfaceFit, Waker, el};
use spjallapp_model::{Media, MediaId};

/// The largest a picture stands in a chat, in points. Decoding is kept to that, so that a chat
/// full of photographs does not fill the memory.
const SIDE: f32 = 480.0;

/// How many are kept before those that are far away are let go of.
const MANY: usize = 200;

#[derive(Default)]
pub struct Pictures {
    cache: Option<ImageCache>,
    small: HashMap<MediaId, Image>,
    /// Those that could not be read and have been asked for once more, as they were.
    broken: HashMap<MediaId, Arc<[u8]>>,
    wanted: HashSet<MediaId>,
    asked: HashSet<MediaId>,
    /// The one picture that fills the window, at its full size once it has been fetched.
    large: Option<(MediaId, Option<Image>)>,
    /// Those that are being decoded.
    undone: Vec<Image>,
}

type Fetched = HashMap<MediaId, Media>;

impl Pictures {
    pub fn start(&mut self, waker: Waker, fetched: &Fetched) {
        self.cache = Some(ImageCache::new(waker));
        self.refresh(fetched);
    }

    /// A picture is on the screen. True when it has to be fetched first.
    pub fn want(&mut self, id: &MediaId, fetched: &Fetched) -> bool {
        self.wanted.insert(id.clone());
        self.decode(id, fetched);
        // One that is decoded is good, also when the file itself was let go of since.
        !fetched.contains_key(id) && !self.small.contains_key(id) && self.asked.insert(id.clone())
    }

    /// New files may have come.
    pub fn refresh(&mut self, fetched: &Fetched) {
        // It may be let go of again later, and then has to be asked for again.
        self.asked.retain(|id| !fetched.contains_key(id));
        for id in self.wanted.clone() {
            self.decode(&id, fetched);
        }
        if let Some((id, None)) = self.large.clone() {
            self.enlarge(&id, fetched);
        }
    }

    fn decode(&mut self, id: &MediaId, fetched: &Fetched) {
        let (Some(cache), Some(Media::Ready(bytes))) = (&self.cache, fetched.get(id)) else {
            return;
        };
        if self.broken.get(id).is_some_and(|before| !Arc::ptr_eq(before, bytes)) {
            self.broken.remove(id);
            self.small.remove(id);
        }
        if !self.small.contains_key(id) {
            let image = cache.load_scaled(bytes.clone(), SIDE, 2.0);
            self.undone.push(image.clone());
            self.small.insert(id.clone(), image);
        }
    }

    /// One that is in a document, which keeps it itself.
    pub fn of_document(&self, bytes: &Arc<[u8]>, side: f32) -> Option<Image> {
        self.cache.as_ref().map(|cache| cache.load_scaled(bytes.clone(), side, 2.0))
    }

    /// Lets go of every picture but these.
    pub fn keep(&mut self, keep: &HashSet<MediaId>) {
        self.small.retain(|id, _| keep.contains(id));
        self.broken.retain(|id, _| keep.contains(id));
        self.wanted.retain(|id| keep.contains(id));
        // What was let go of may have been dropped on the other side too.
        self.asked.retain(|id| keep.contains(id));
    }

    pub fn shown(&self, id: &MediaId) -> Option<&Image> {
        self.small.get(id).filter(|image| image.size().is_some())
    }

    /// True when one has been decoded, well or not, since this was asked. That happens beside
    /// everything else, and nothing is drawn again because of it alone.
    pub fn came(&mut self) -> bool {
        let before = self.undone.len();
        self.undone.retain(|image| !image.is_ready() && image.error().is_none());
        self.undone.len() < before
    }

    /// It came, but it is no picture that we can read.
    pub fn broken(&self, id: &MediaId) -> bool {
        self.small.get(id).is_some_and(|image| image.error().is_some())
    }

    pub fn ask_again(&mut self, id: &MediaId, fetched: &Fetched) {
        if let Some(Media::Ready(bytes)) = fetched.get(id) {
            self.broken.insert(id.clone(), bytes.clone());
        } else {
            self.small.remove(id);
        }
        self.asked.insert(id.clone());
    }

    /// Shows this one at its full size as soon as it is there. True when it has to be fetched.
    pub fn enlarge(&mut self, id: &MediaId, fetched: &Fetched) -> bool {
        let image = match (&self.cache, fetched.get(id)) {
            (Some(cache), Some(Media::Ready(bytes))) => Some(cache.load(bytes.clone())),
            _ => None,
        };
        self.undone.extend(image.clone());
        self.large = Some((id.clone(), image));
        !fetched.contains_key(id) && self.asked.insert(id.clone())
    }

    /// There are more than a screen needs, and each takes some megabytes.
    pub fn many(&self) -> bool {
        self.small.len() > MANY
    }

    pub fn shrink(&mut self) {
        self.large = None;
    }

    /// The full picture, or the small one until it is ready.
    pub fn large(&self, id: &MediaId) -> Option<&Image> {
        let full = self.large.as_ref().filter(|(at, _)| at == id);
        full.and_then(|(_, image)| image.as_ref())
            .filter(|image| image.size().is_some())
            .or_else(|| self.shown(id))
    }

    /// Draws [`Pictures::large`] in a box, with the small one beneath it: the full one is not on
    /// the screen at once when it is ready, and the box would be empty for a moment.
    pub fn draw(&self, id: &MediaId, on: El, round: f32) -> El {
        let fill = |on: El, image: &Image| on.pixels_fit(image.pixels(), SurfaceFit::Fill);
        let Some(large) = self.large(id) else { return on };
        let on = on.radius(round);
        match self.shown(id) {
            Some(small) if !std::ptr::eq(small, large) => {
                let full = el().key("full").absolute(0.0, 0.0).w_full().h_full().radius(round);
                fill(on, small).child(fill(full, large))
            }
            _ => fill(on, large),
        }
    }
}
