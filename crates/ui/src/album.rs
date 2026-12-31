//! Several pictures and videos in one message: four of them in the chat, and all on a page.

use std::collections::HashSet;
use std::sync::Arc;

use rune::{Cursor, El, SurfaceFit, Tx, col, el, row, text};
use spjallapp_model::{Album, Body, LineId, Media, MediaId};

use crate::icons;
use crate::style::Look;
use crate::window::{Sheet, Window};

/// Between two pictures.
const GAP: f32 = 3.0;
/// So many are in the chat, two by two. The last one leads to the others.
pub const SHOWN: usize = 4;

/// The pictures and videos of it, which are shown and not only named.
pub fn seen(album: &Album) -> impl Iterator<Item = &Body> {
    album.all.iter().filter(|one| matches!(one, Body::Picture(_) | Body::Video(_)))
}

/// The first ones, beside and above each other. `corners` are those of all of them together.
pub fn grid(
    s: &Window,
    look: &Look,
    line: &LineId,
    album: &Album,
    wide: f32,
    corners: [f32; 4],
) -> El {
    let count = seen(album).count();
    let whole = wide.min(340.0);
    let half = (whole - GAP) / 2.0;
    let tile = |(i, body): (usize, &Body)| {
        // The third of three has the room of two.
        let across = if count == 3 && i == 2 { whole } else { half };
        // Each has those of the whole that it is at.
        let shown_here = count.min(SHOWN);
        let [top_left, top_right, low_right, low_left] = corners;
        let (left, wide) = (i % 2 == 0, across == whole);
        let (top, low) = (i < 2, i + 2 >= shown_here + shown_here % 2);
        let at = |on: bool, r: f32| if on { r } else { 0.0 };
        let corners = [
            at(top && left, top_left),
            at(top && !left, top_right),
            at(low && (!left || wide), low_right),
            at(low && left, low_left),
        ];
        let shown = tile(s, look, body, (across, half), "").corners(corners);
        let more = count > SHOWN && i == SHOWN - 1;
        if !more {
            return shown.key(format!("album-{i}"));
        }
        let line = line.clone();
        let label = look.w.show_all(count);
        // Nothing of the mark for a picture that is on its way shows through the words.
        let there = body.file().is_some_and(|file| s.pictures.shown(&file.media).is_some());
        let dark = if there { 0.58 } else { 0.94 };
        let shade = el()
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .center()
            .corners(corners)
            .fill(rune::Color::BLACK.alpha(dark))
            .child(text(label.clone()).font(look.k.ty.ui_medium).color(rune::Color::WHITE));
        shown
            .key("album-all")
            .label(label)
            .on_press(move |s: &mut Window| s.show(Sheet::Album(line.clone())))
            .child(shade)
    };
    let mut tiles = seen(album).take(SHOWN).enumerate().map(tile);
    let mut rows = col().key("album").w(whole).gap(GAP);
    loop {
        let two: Vec<_> = tiles.by_ref().take(2).collect();
        if two.is_empty() {
            return rows;
        }
        rows = rows.child(row().gap(GAP).children(two));
    }
}

/// A picture or a video that fills its place, and opens. `about` is said with what it is.
pub fn tile(s: &Window, look: &Look, body: &Body, (w, h): (f32, f32), about: &str) -> El {
    let c = &look.k.c;
    let tile = el()
        .role("button")
        .focusable(true)
        .press_on_return()
        .cursor(Cursor::Pointer)
        .size(w, h)
        .clip_soft(0.0)
        .fill(look.grouped())
        .center();
    let Some(file) = body.file().cloned() else { return tile };
    if matches!(body, Body::Video(_)) {
        let length = file.millis.map(|long| {
            look.small(crate::time::length(long)).pin(None, None, Some(6.0), Some(4.0))
        });
        return tile
            .label(format!("{}{about}", look.w.video))
            .hover(c.hover)
            .child(look.icon(&icons::PLAY, 28.0, c.icon_muted))
            .children(length)
            .on_press(move |s: &mut Window| s.play(&file, true));
    }
    let tile = tile.label(format!("{}{about}", look.w.picture));
    // Not one that we can read, but perhaps something else can.
    if s.pictures.broken(&file.media) {
        let name = look.small(&*file.name).truncate_middle();
        return tile
            .child(
                col()
                    .w_full()
                    .px(6.0)
                    .gap(4.0)
                    .items_center()
                    .child(look.icon(&icons::SAVE, 22.0, c.icon_muted))
                    .child(name),
            )
            .on_press(move |s: &mut Window, tx: &mut Tx| s.save_file(&file.media, &file.name, tx));
    }
    let image = s.pictures.shown(&file.media);
    if image.is_none() && matches!(s.view.media.get(&file.media), Some(Media::Failed(_))) {
        return tile
            .child(look.icon(&icons::WARNING, 24.0, c.icon_muted))
            .on_press(move |s: &mut Window| s.fetch_again(&file.media));
    }
    let tile = match image {
        Some(image) => tile.pixels_fit(image.pixels(), SurfaceFit::Fill),
        None => tile.child(look.icon(&icons::PICTURE, 24.0, c.icon_faint)),
    };
    let sheet = Sheet::Picture { media: file.media, name: file.name };
    tile.on_press(move |s: &mut Window| s.show(sheet.clone()))
}

/// Tiles in rows of the same size.
pub fn tiles(all: Vec<El>, across: usize) -> El {
    let mut rows = col().w_full().gap(GAP);
    let mut all = all.into_iter();
    loop {
        let some: Vec<_> = all.by_ref().take(across).collect();
        if some.is_empty() {
            return rows;
        }
        rows = rows.child(row().gap(GAP).children(some));
    }
}

/// The room for them in a dialog of this width, or on a page, which is as wide as the phone.
pub fn inside(look: &Look, width: f32) -> f32 {
    if look.phone { look.window.0 - 2.0 * crate::panel::SIDE } else { width - 2.0 * 24.0 }
}

/// How many are beside each other on a page, and how large each is.
pub fn across(width: f32) -> (usize, f32) {
    let across = if width > 420.0 { 4 } else { 3 };
    (across, ((width - GAP * (across - 1) as f32) / across as f32).floor())
}

/// All of them.
pub fn page(s: &Window, look: &Look, line: &LineId, wide: f32, over: &mut Vec<El>) {
    let Some(Body::Album(album)) = s.message(line).map(|m| &m.body) else { return };
    let width = wide.min(520.0);
    let (beside, size) = across(inside(look, width));
    let all = seen(album).enumerate().map(|(i, body)| {
        tile(s, look, body, (size, size), "").key(format!("one-{i}")).radius(look.k.radius.sm)
    });
    let all = tiles(all.collect(), beside);
    look.sheet("album-sheet", &look.w.album(album), width, Some(Window::back))
        .page()
        .child(all)
        .build(&look.k, over);
}

fn sheet(body: &Body) -> Option<Sheet> {
    let Body::Picture(file) = body else { return None };
    Some(Sheet::Picture { media: file.media.clone(), name: file.name.clone() })
}

/// Which of them it is, when there are others.
fn which(mut all: Vec<Sheet>, media: &MediaId) -> Option<(Vec<Sheet>, usize)> {
    let of = |one: &Sheet| match one {
        Sheet::Picture { media, .. } => Some(media.clone()),
        _ => None,
    };
    // The same one may be in a chat twice, and from the second there would be no way on.
    let mut seen = HashSet::new();
    all.retain(|one| seen.insert(of(one)));
    let at = all.iter().position(|one| of(one).as_ref() == Some(media))?;
    (all.len() > 1).then_some((all, at))
}

impl Window {
    /// The pictures that the one on show was opened among, and which of them it is: those of a page,
    /// or all in the chat.
    pub(crate) fn among(&self, media: &MediaId) -> Option<(Vec<Sheet>, usize)> {
        if self.over_page().is_some() {
            return self.together(media);
        }
        let mut all = Vec::new();
        for row in self.open()?.lines.iter() {
            let spjallapp_model::What::Message(message) = &row.what else { continue };
            match &message.body {
                Body::Album(album) => all.extend(album.all.iter().filter_map(sheet)),
                body => all.extend(sheet(body)),
            }
        }
        which(all, media)
    }

    /// The same, of only those that were sent together or are on the same page.
    pub(crate) fn together(&self, media: &MediaId) -> Option<(Vec<Sheet>, usize)> {
        let all: Vec<_> = match (self.over_page(), &self.view.shared) {
            (Some(Sheet::Shared), Some(shared)) => {
                shared.pictures.iter().filter_map(|sent| sheet(&sent.body)).collect()
            }
            _ => self.album_with(media)?.all.iter().filter_map(sheet).collect(),
        };
        which(all, media)
    }

    fn album_with(&self, media: &MediaId) -> Option<&Arc<Album>> {
        let lines = self.open()?.lines.iter();
        lines.rev().find_map(|row| match &row.what {
            spjallapp_model::What::Message(message) => match &message.body {
                Body::Album(album) => {
                    let mut files = album.all.iter().filter_map(Body::file);
                    files.any(|file| file.media == *media).then_some(album)
                }
                _ => None,
            },
            _ => None,
        })
    }

    /// From the picture on show to the one before or after it.
    pub(crate) fn turn(&mut self, on: bool) -> bool {
        let Some(Sheet::Picture { media, .. }) = &self.sheet else { return false };
        let Some((mut all, at)) = self.among(media) else { return false };
        let to = if on { at + 1 } else { at.wrapping_sub(1) };
        if to >= all.len() {
            return false;
        }
        self.show(all.swap_remove(to));
        true
    }

    /// The one before or after the picture on show.
    pub(crate) fn beside(&self, on: bool) -> Option<Sheet> {
        let Some(Sheet::Picture { media, .. }) = &self.sheet else { return None };
        let (mut all, at) = self.among(media)?;
        let to = if on { at + 1 } else { at.checked_sub(1)? };
        (to < all.len()).then(|| all.swap_remove(to))
    }

    /// So that the ones beside it are there when somebody goes on.
    pub(crate) fn want_beside(&mut self) {
        let Some(Sheet::Picture { media, .. }) = &self.sheet else { return };
        let Some((all, at)) = self.among(media) else { return };
        for one in all.iter().skip(at.saturating_sub(1)).take(3) {
            if let Sheet::Picture { media, .. } = one {
                self.want(media);
            }
        }
    }
}
