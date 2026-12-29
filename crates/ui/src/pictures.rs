//! Pictures that are on the screen: fetched, decoded, and let go of again.

use std::collections::{HashMap, HashSet};

use rune::{Image, ImageCache, Waker};
use spjalla_model::{Media, MediaId};

/// The largest a picture stands in a chat, in points. Decoding is kept to that, so that a chat
/// full of photographs does not fill the memory.
const SIDE: f32 = 480.0;

#[derive(Default)]
pub struct Pictures {
    cache: Option<ImageCache>,
    small: HashMap<MediaId, Image>,
    wanted: HashSet<MediaId>,
    asked: HashSet<MediaId>,
    /// The one picture that fills the window, at its full size.
    large: Option<(MediaId, Image)>,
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
        !fetched.contains_key(id) && self.asked.insert(id.clone())
    }

    /// New files may have come.
    pub fn refresh(&mut self, fetched: &Fetched) {
        for id in self.wanted.clone() {
            self.decode(&id, fetched);
        }
    }

    fn decode(&mut self, id: &MediaId, fetched: &Fetched) {
        if let (Some(cache), Some(Media::Ready(bytes)), false) =
            (&self.cache, fetched.get(id), self.small.contains_key(id))
        {
            self.small
                .insert(id.clone(), cache.load_scaled(bytes.clone(), SIDE, 2.0));
        }
    }

    /// Lets go of every picture but these.
    pub fn keep(&mut self, keep: &HashSet<MediaId>) {
        self.small.retain(|id, _| keep.contains(id));
        self.wanted.retain(|id| keep.contains(id));
        // What was let go of may have been dropped on the other side too.
        self.asked.retain(|id| keep.contains(id));
    }

    pub fn shown(&self, id: &MediaId) -> Option<&Image> {
        self.small.get(id).filter(|image| image.size().is_some())
    }

    /// It came, but it is no picture that we can read.
    pub fn broken(&self, id: &MediaId) -> bool {
        self.small
            .get(id)
            .is_some_and(|image| image.error().is_some())
    }

    pub fn ask_again(&mut self, id: &MediaId) {
        self.small.remove(id);
        self.asked.insert(id.clone());
    }

    pub fn enlarge(&mut self, id: &MediaId, fetched: &Fetched) {
        self.large = match (&self.cache, fetched.get(id)) {
            (Some(cache), Some(Media::Ready(bytes))) => {
                Some((id.clone(), cache.load(bytes.clone())))
            }
            _ => None,
        };
    }

    pub fn shrink(&mut self) {
        self.large = None;
    }

    /// The full picture, or the small one until it is ready.
    pub fn large(&self, id: &MediaId) -> Option<&Image> {
        let full = self
            .large
            .as_ref()
            .filter(|(at, image)| at == id && image.size().is_some());
        full.map(|(_, image)| image).or_else(|| self.shown(id))
    }
}
