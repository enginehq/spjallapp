//! What a finger does with the picture that fills the window: to the side it leads to the ones beside
//! it, and up or down it puts it away. Once the picture is larger than the window, a finger moves it
//! about as before.

use rune::{Anim, Cx, Drag, El, Live, Phase, Tx, el};
use spjallapp_model::MediaId;

use crate::style::Look;
use crate::window::{Sheet, Window};

/// How far a finger goes before it is known where to.
const BEGUN: f32 = 8.0;
/// Points a second. Faster than this it need not go far.
const QUICK: f32 = 500.0;
/// How far up or down is far enough.
const AWAY: f32 = 90.0;
/// Between two pictures.
const GAP: f32 = 16.0;
/// The room that the viewer leaves around a picture.
const PAD: f32 = 12.0;

#[derive(Clone, Copy, PartialEq)]
enum Way {
    Aside,
    Away,
}

/// The pictures stand beside each other on a strip, and the strip moves.
pub struct Swipe {
    strip: Live<[f32; 2]>,
    /// How dark it is behind the picture.
    dark: Live<f32>,
    way: Option<Way>,
    /// Where on the strip the picture on show is, counted from the one it began with.
    place: i32,
    /// The finger came down on a picture that was larger than the window.
    zoomed: bool,
}

impl Default for Swipe {
    fn default() -> Self {
        Self {
            strip: Live::new([0.0; 2]),
            dark: Live::new(1.0),
            way: None,
            place: 0,
            zoomed: false,
        }
    }
}

fn wide(window: (f32, f32)) -> f32 {
    window.0 + GAP
}

/// How large a picture is that fits into this much room.
fn fitted([w, h]: [u32; 2], [room_w, room_h]: [f32; 2]) -> (f32, f32) {
    let (w, h) = (w.max(1) as f32, h.max(1) as f32);
    let less = ((room_w - 2.0 * PAD).max(1.0) / w).min((room_h - 2.0 * PAD).max(1.0) / h).min(1.0);
    (w * less, h * less)
}

/// The dark behind a picture.
pub fn behind(s: &Window, look: &Look) -> El {
    let calm = if look.calm { Anim::INSTANT } else { look.k.motion.control.into() };
    el().absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .a11y_hidden()
        .fill(rune::Color::BLACK.alpha(0.86))
        .live_opacity(s.swipe.dark.smooth_with(calm))
}

/// The place that the viewer gives a picture, `[x, y, w, h]`. Nothing before it has been drawn.
fn body(cx: &Cx<Window>) -> Option<[f32; 4]> {
    cx.layout("image-preview-body")
}

/// The picture on show and those beside it. The viewer makes it as large as that picture.
pub fn strip(s: &Window, cx: &Cx<Window>, look: &Look, media: &MediaId, name: &str) -> Option<El> {
    let size = s.pictures.large(media)?.size()?;
    let [_, _, room_w, room_h] = body(cx)?;
    let room = [room_w, room_h];
    let here = s.swipe.place as f32 * wide(look.window);
    let calm = if look.calm { Anim::INSTANT } else { look.k.motion.disclosure.into() };
    let (w, h) = fitted(size, room);
    let mut strip = el()
        .key("strip")
        .w_full()
        .h_full()
        .instant_changes()
        .live_offset(s.swipe.strip.smooth_with(calm));
    let picture = |media: &MediaId| {
        let size = s.pictures.large(media)?.size()?;
        let picture = el().key(media.0.to_string()).instant_changes();
        Some((s.pictures.draw(media, picture, look.k.radius.md), size))
    };
    // As large as the viewer makes it, also when it grows under two fingers.
    let (shown, _) = picture(media)?;
    let shown = shown.absolute(here, 0.0).w_full().h_full().role("img").label(name);
    strip = strip.child(shown);
    if s.zoom.zoomed() {
        return Some(strip);
    }
    for on in [false, true] {
        let Some((Sheet::Picture { media, .. }, side)) = s.beside(on).zip(Some(on)) else {
            continue;
        };
        let Some((beside, size)) = picture(&media) else { continue };
        let (other_w, other_h) = fitted(size, room);
        let aside = if side { wide(look.window) } else { -wide(look.window) };
        let beside = beside.absolute(here + aside + (w - other_w) / 2.0, (h - other_h) / 2.0);
        strip = strip.child(beside.size(other_w, other_h).a11y_hidden());
    }
    Some(strip)
}

/// What feels the finger, over the picture.
pub fn over(cx: &Cx<Window>, look: &Look) -> Option<El> {
    let [x, y, w, h] = body(cx)?;
    let wide = wide(look.window);
    let over = el().key("swipe").absolute(x, y).size(w, h).a11y_hidden();
    let over = over
        .on_drag(move |s: &mut Window, drag: &mut Drag, tx: &mut Tx| s.swiped(drag, wide, tx))
        .on_wheel(|s: &mut Window, turned, tx| s.zoom.wheel(turned, tx))
        .on_magnify(|s: &mut Window, by, tx| s.zoom.magnify(by, tx));
    Some(over)
}

impl Window {
    fn swiped(&mut self, drag: &mut Drag, wide: f32, tx: &mut Tx) {
        if drag.phase == Phase::Down {
            (self.swipe.way, self.swipe.zoomed) = (None, self.zoom.zoomed());
        }
        if drag.phase == Phase::Move
            && !self.swipe.zoomed
            && self.swipe.way.is_none()
            && drag.dx.hypot(drag.dy) > BEGUN
        {
            let aside = drag.dx.abs() > drag.dy.abs();
            self.swipe.way = Some(if aside { Way::Aside } else { Way::Away });
        }
        // The viewer's own: moving a large picture, and pressing twice to make it large.
        let Some(way) = self.swipe.way else {
            if self.zoom.press(drag, true, tx) {
                self.back();
            }
            return;
        };
        let here = -self.swipe.place as f32 * wide;
        if drag.phase != Phase::Up {
            let to = match way {
                // Where there is no other it gives way, but not far.
                Way::Aside if self.beside(drag.dx < 0.0).is_none() => [drag.dx * 0.25, 0.0],
                Way::Aside => [drag.dx, 0.0],
                Way::Away => {
                    self.swipe.dark.snap((1.0 - drag.dy.abs() / 500.0).max(0.4));
                    [0.0, drag.dy]
                }
            };
            self.swipe.strip.snap([here + to[0], to[1]]);
            return;
        }
        self.swipe.way = None;
        let [quick_x, quick_y] = drag.velocity();
        let far = |by: f32, quick: f32, enough: f32| {
            !drag.cancelled() && (by.abs() > enough || (quick.abs() > QUICK && quick * by > 0.0))
        };
        match way {
            Way::Aside if far(drag.dx, quick_x, wide / 4.0) => {
                let on = drag.dx < 0.0;
                if self.turn(on) {
                    self.swipe.place += if on { 1 } else { -1 };
                }
            }
            Way::Away if far(drag.dy, quick_y, AWAY) => return self.back(),
            _ => (),
        }
        self.swipe.strip.set([-self.swipe.place as f32 * wide, 0.0]);
        self.swipe.dark.set(1.0);
    }
}
