//! A call with the whole window to itself, and videos of it in windows of their own.

use std::sync::Arc;

use rune::{
    Color, ColorScheme, Cx, El, Key, KeyEvent, SharedWindowSpec, SurfaceFit, SystemChrome, Tx,
    WindowHandle, el,
};
use rune_kit::KitCx;

use crate::call::{self, Current, Shows, Tile};
use crate::style::Look;
use crate::view::Edges;
use crate::window::Window;

/// The call takes the whole window: no list of chats, and no bar with the chat's name.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Full {
    /// The tile that was chosen to be large. Without one it is a shared screen, if there is any.
    pub front: Option<Arc<str>>,
    /// Only the large one is there, from edge to edge.
    pub bare: bool,
}

/// The window's key for the video of a tile.
const VIDEO: &str = "video ";

/// A tile's video in a window of its own.
pub(crate) struct Out {
    pub tile: Arc<str>,
    pub window: WindowHandle,
}

/// What the system around the window was told last.
#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) struct Around {
    full: bool,
    bare: bool,
}

impl Window {
    /// Called with the windows there are besides this one, whenever that has changed. New pictures
    /// of a video have to wake them too.
    pub fn on_windows(mut self, tell: impl Fn(Vec<WindowHandle>) + 'static) -> Self {
        self.on_windows = Box::new(tell);
        self
    }

    /// The call that is on the screen.
    pub(crate) fn call_here(&self) -> Option<&Current> {
        let current = self.calls.current.as_ref();
        current.filter(|call| Some(&call.chat) == self.picked.as_ref())
    }

    pub(crate) fn set_full(&mut self, full: Option<Full>) {
        self.full = full;
        self.look_at_lines();
    }

    /// A tile was pressed: it becomes the large one, and that one shows by itself or not.
    pub(crate) fn press_tile(&mut self, id: &Arc<str>) {
        let large = self.call_here().and_then(|call| {
            let front = self.full.as_ref()?.front.as_ref();
            Some(call.tiles[call::front(self, &call.tiles, front)?].id.clone())
        });
        let bare = large.as_ref() == Some(id) && self.full.as_ref().is_some_and(|f| !f.bare);
        self.set_full(Some(Full { front: Some(id.clone()), bare }));
    }

    pub(crate) fn is_out(&self, tile: &str) -> bool {
        self.out.iter().any(|out| &*out.tile == tile)
    }

    /// Gives a tile's video a window of its own.
    pub(crate) fn take_out(&mut self, id: &Arc<str>, title: String, tx: &mut Tx) {
        if self.is_out(id) {
            return;
        }
        let tiles = self.calls.current.as_ref().map_or(&[][..], |call| &call.tiles);
        let shape = tiles.iter().find(|tile| tile.id == *id).and_then(|tile| tile.shows.shape());
        let spec =
            SharedWindowSpec::new(format!("{VIDEO}{id}"), title, window_for(shape), video_window)
                .min_size((240.0, 150.0))
                .color_scheme(ColorScheme::Dark)
                .on_key(|_: &mut Window, key: &KeyEvent, tx| {
                    let out = key.key == Key::Escape;
                    if out {
                        tx.set_full_screen(false);
                    }
                    out
                })
                .on_close(|s: &mut Window, tx| {
                    if let Some(tile) = tx.window_key().and_then(|key| key.strip_prefix(VIDEO)) {
                        s.out.retain(|out| &*out.tile != tile);
                        s.tell_windows();
                    }
                });
        let window = tx.open_shared_window(spec);
        self.out.push(Out { tile: id.clone(), window });
        self.tell_windows();
    }

    /// Back into the call.
    pub(crate) fn take_in(&mut self, id: &str) {
        self.close_videos(|tile| tile == id);
    }

    fn close_videos(&mut self, which: impl Fn(&str) -> bool) {
        let before = self.out.len();
        self.out.retain(|out| {
            let close = which(&out.tile);
            if close {
                out.window.close();
            }
            !close
        });
        if self.out.len() != before {
            self.tell_windows();
        }
    }

    fn tell_windows(&self) {
        (self.on_windows)(self.out.iter().map(|out| out.window.clone()).collect());
    }

    /// The call has changed, or is over.
    pub(crate) fn keep_videos(&mut self) {
        let tiles = self.calls.current.as_ref().map_or(&[][..], |call| &call.tiles);
        let there: Vec<_> =
            tiles.iter().filter(|t| t.shows.is_video()).map(|t| t.id.clone()).collect();
        self.close_videos(|tile| !there.iter().any(|id| &**id == tile));
        if self.calls.current.is_none() {
            self.full = None;
        }
    }

    /// Has the system make room, or take it back. A phone hides its clock, and another computer's
    /// window goes over the whole screen.
    pub(crate) fn tell_around(&mut self, tx: &mut Tx) {
        let full = self.full.as_ref().filter(|_| self.call_here().is_some());
        let now = Around { full: full.is_some(), bare: full.is_some_and(|full| full.bare) };
        if now == self.around {
            return;
        }
        if self.touch.get() {
            let chrome = SystemChrome::new();
            tx.set_system_chrome(
                chrome.status_bar_hidden(now.full).home_indicator_auto_hidden(now.bare),
            );
        } else if now.full != self.around.full {
            tx.set_full_screen(now.full);
        }
        self.around = now;
    }
}

/// The call over the whole window.
pub(crate) fn view(
    s: &Window,
    look: &Look,
    call: &Current,
    full: &Full,
    edges: Edges,
    // The window's own bar, where it has one.
    bar: f32,
    (width, height): (f32, f32),
) -> El {
    let large = call::front(s, &call.tiles, full.front.as_ref()).map(|i| &call.tiles[i]);
    if let Some(tile) = large.filter(|_| full.bare) {
        let id = tile.id.clone();
        return el()
            .key("call-bare")
            .role("button")
            .label(look.w.show_controls)
            .size(width, height)
            .fill(Color::BLACK)
            .on_press(move |s: &mut Window| s.press_tile(&id))
            .child(video(look, tile, (width, height)))
            .child(el().pin(Some(0.0), Some(0.0), None, None).size(width, bar).window_drag());
    }
    let top = edges.top.max(bar);
    let size = (width - edges.left - edges.right, height - top - edges.bottom);
    el().key("call-full")
        .size(width, height)
        .fill(call::ink().back)
        .child(el().pin(Some(0.0), Some(0.0), None, None).size(width, bar).window_drag())
        .child(el().pin(Some(edges.left), Some(top), None, None).w(size.0).child(call::panel(
            s,
            look,
            call,
            size,
            edges.bottom,
        )))
}

/// As large as a new window is to be for a video of this shape.
fn window_for(shape: Option<(f32, f32)>) -> (f32, f32) {
    let (w, h) = shape.unwrap_or((16.0, 10.0));
    let scale = (960.0 / w).min(640.0 / h);
    ((w * scale).max(320.0), (h * scale).max(200.0))
}

/// Only the picture. A face fills the room unless that would hide much of it.
fn video(look: &Look, tile: &Tile, (w, h): (f32, f32)) -> El {
    let faint = call::ink().faint;
    let place = el().size(w, h);
    match &tile.shows {
        Shows::Screen(Some(surface)) => place.native_surface(surface, SurfaceFit::Fit),
        Shows::Camera(Some(surface)) => {
            let hides = tile
                .shows
                .shape()
                .is_some_and(|(vw, vh)| !(0.7..=1.45).contains(&((vw * h) / (vh * w).max(1.0))));
            place.native_surface(surface, if hides { SurfaceFit::Fit } else { SurfaceFit::Fill })
        }
        _ => place.center().child(look.quiet(&*tile.person.name).color(faint)),
    }
}

/// What is in a window of its own.
pub(crate) fn video_window(s: &Window, cx: &mut Cx<Window>) -> El {
    cx.with_kit(&s.theme, |cx| {
        let look = Look::new(cx, s.lang(cx.system_languages()).words(), [0.0; 4]);
        let size = cx.window_size();
        let tiles = s.calls.current.as_ref().map_or(&[][..], |call| &call.tiles);
        let id = cx.window_key().and_then(|key| key.strip_prefix(VIDEO));
        let tile = tiles.iter().find(|tile| Some(&*tile.id) == id);
        el().key("video")
            .role("img")
            .label(tile.map_or_else(String::new, |tile| call::title(&look, tile)))
            .size(size.0, size.1)
            .fill(Color::BLACK)
            .on_double_press(|_: &mut Window, tx: &mut Tx| tx.toggle_full_screen())
            .children(tile.map(|tile| video(&look, tile, size)))
    })
}
