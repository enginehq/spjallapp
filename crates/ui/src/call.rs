//! Calls: what a window shows of one, and what it asks for. The pictures themselves come from
//! elsewhere as native surfaces, so that no frame passes through here.

use std::sync::Arc;

use rune::{Color, El, Icon, LiveRegion, NativeSurface, SurfaceFit, Tx, col, el, row, spacer};
use spjallapp_model::{ChatId, Millis, Person};

use crate::full::Full;
use crate::icons;
use crate::style::Look;
use crate::window::{Leaving, Sheet, Window};

#[derive(Clone, Debug, PartialEq)]
pub enum CallAsk {
    /// Start one and ring for everybody in the chat.
    Start {
        chat: ChatId,
        video: bool,
    },
    Join(ChatId),
    /// These are about [`Ringing::event`]: another call may ring in the same chat by then.
    Answer {
        chat: ChatId,
        event: Arc<str>,
    },
    Decline {
        chat: ChatId,
        event: Arc<str>,
    },
    Leave,
    /// True turns my microphone off.
    Mute(bool),
    Camera(bool),
    Share(bool),
    /// Make a link that lets anybody into a call of its own.
    MakeLink,
    /// End every link I have made, and the calls with them.
    EndLinks,
    /// Join the call of a link that somebody gave me, or of my own.
    JoinLink(Arc<str>),
    /// Look for microphones, speakers and cameras. [`Calls::devices`] follows.
    FindDevices,
    /// Use this one from now on, or whatever the system uses.
    Use(DeviceKind, Option<Device>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceKind {
    Microphone,
    Speaker,
    Camera,
}

/// A microphone, a speaker or a camera.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub id: Arc<str>,
    pub name: Arc<str>,
}

/// The devices of one kind.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Devices {
    /// On a phone the one that is used now comes first.
    pub all: Vec<Device>,
    /// It may be unplugged, and is used again when it comes back. None is what the system uses.
    pub chosen: Option<Device>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AllDevices {
    pub microphones: Devices,
    pub speakers: Devices,
    pub cameras: Devices,
}

/// The calls that concern this window.
#[derive(Clone, Default)]
pub struct Calls {
    /// The one I am in.
    pub current: Option<Current>,
    pub ringing: Option<Ringing>,
    /// The phone shows one that rings, or has just been answered there, on its own screen.
    pub by_phone: bool,
    pub link: MyLink,
    pub devices: Arc<AllDevices>,
}

impl Calls {
    /// Whether the sound is for a call.
    pub fn busy(&self) -> bool {
        self.current.is_some() || self.ringing.is_some() || self.by_phone
    }
}

/// The link I have made to give to others.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum MyLink {
    #[default]
    None,
    /// It is being made.
    Coming,
    Ready {
        address: Arc<str>,
        until: Millis,
    },
}

#[derive(Clone)]
pub struct Current {
    pub chat: ChatId,
    /// The chat's name, for when another chat is open.
    pub title: Arc<str>,
    pub tiles: Vec<Tile>,
    pub muted: bool,
    pub camera: bool,
    pub sharing: bool,
    /// Something the person should know: "Connecting…", or why there is no camera.
    pub note: Option<Arc<str>>,
    /// The address of a call by link. It belongs to no chat then, and `chat` only names it.
    pub link: Option<Arc<str>>,
}

/// One rectangle in a call: a person, or a screen that somebody shares.
#[derive(Clone)]
pub struct Tile {
    /// Stays the same while the tile is there.
    pub id: Arc<str>,
    pub person: Person,
    pub mine: bool,
    pub muted: bool,
    pub speaking: bool,
    /// Their identity is not what it was. The chat says what can be done about it.
    pub changed: bool,
    pub shows: Shows,
}

#[derive(Clone)]
pub enum Shows {
    /// Only heard.
    Voice,
    /// In the call, but what they send cannot be opened yet.
    WaitingForKey,
    /// Their device is not confirmed as theirs, so it is neither heard nor seen.
    Untrusted,
    /// No surface yet: the first picture is on its way.
    Camera(Option<NativeSurface>),
    Screen(Option<NativeSurface>),
}

impl Shows {
    pub(crate) fn is_video(&self) -> bool {
        matches!(self, Self::Camera(_) | Self::Screen(_))
    }

    /// How wide and high the picture is.
    pub(crate) fn shape(&self) -> Option<(f32, f32)> {
        let (Self::Camera(Some(surface)) | Self::Screen(Some(surface))) = self else {
            return None;
        };
        let (_, [w, h]) = surface.latest_transfer_and_display_size()?;
        (w > 0 && h > 0).then_some((w as f32, h as f32))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Ringing {
    pub chat: ChatId,
    /// Which invitation it is.
    pub event: Arc<str>,
    pub title: Arc<str>,
    pub from: Person,
    pub video: bool,
}

/// A call is dark in both themes, so that the pictures are what is bright.
pub(crate) struct Ink {
    pub back: Color,
    tile: Color,
    text: Color,
    pub faint: Color,
    button: Color,
    leave: Color,
}

pub(crate) fn ink() -> Ink {
    let c = Color::srgb;
    Ink {
        back: c(0x111516),
        tile: c(0x23292C),
        text: c(0xF1F4F3),
        faint: c(0xA9B4B6),
        button: c(0x333B3F),
        leave: c(0xC23A24),
    }
}

const GAP: f32 = 8.0;

/// The call in the open chat, above its lines or instead of them.
pub(crate) fn panel(
    s: &Window,
    look: &Look,
    call: &Current,
    (width, height): (f32, f32),
    bottom: f32,
) -> El {
    let ink = ink();
    let (bar, pad) = (68.0, 12.0);
    let mut body = col()
        .key("call-panel")
        .role("group")
        .label(look.w.call)
        .w_full()
        .h(height + bottom)
        .pb(bottom)
        .fill(ink.back);
    let mut room = height - bar - pad;
    let note = call.note.as_deref().or((call.tiles.iter().all(|t| t.mine)).then_some(look.w.alone));
    if let Some(note) = note {
        room -= 32.0;
        let note = look.small(note).color(ink.faint).truncate();
        body = body.child(
            row()
                .role("status")
                .live_region(LiveRegion::Polite)
                .w_full()
                .h(32.0)
                .px(20.0)
                .pt(6.0)
                .center()
                .child(note),
        );
    }
    let area = (width - 2.0 * pad, room.max(80.0));
    if call.tiles.is_empty() {
        // Nobody is in it yet, not even I: whom it is with.
        let picture = s.open().and_then(|open| open.picture.as_ref());
        let size = (area.1 * 0.45).clamp(48.0, 128.0);
        let face = look.face(s, &call.title, picture, size);
        let face = el().key("tiles").size(area.0, area.1).center().child(face);
        return body.child(face.mx(pad).mt(pad)).child(controls(s, look, &ink, call, (width, bar)));
    }
    body.child(tiles(s, look, &ink, &call.tiles, area).mx(pad).mt(pad)).child(controls(
        s,
        look,
        &ink,
        call,
        (width, bar),
    ))
}

/// The tile that is larger than the others: the chosen one, or else a screen.
pub(crate) fn front(s: &Window, tiles: &[Tile], chosen: Option<&Arc<str>>) -> Option<usize> {
    let is = |f: &dyn Fn(&Tile) -> bool| tiles.iter().position(|t| f(t) && !s.is_out(&t.id));
    let chosen = chosen.and_then(|id| is(&|t| t.id == *id));
    chosen.or_else(|| is(&|t| matches!(t.shows, Shows::Screen(_))))
}

/// Whose it is, and whether it is a screen.
pub(crate) fn title(look: &Look, t: &Tile) -> String {
    let name = if t.mine { look.w.you } else { &*t.person.name };
    match t.shows {
        Shows::Screen(_) => format!("{name}: {}", look.w.screen),
        _ => name.into(),
    }
}

fn tiles(s: &Window, look: &Look, ink: &Ink, tiles: &[Tile], (w, h): (f32, f32)) -> El {
    let whole = el().key("tiles").size(w, h);
    let screen = front(s, tiles, s.full.as_ref().and_then(|full| full.front.as_ref()));
    let Some(screen) = screen.filter(|_| tiles.len() > 1) else {
        return whole.children(
            places(tiles.len(), (w, h), look.touch)
                .into_iter()
                .zip(tiles)
                .map(|(at, t)| tile(s, look, ink, t, at)),
        );
    };
    // A shared screen is there to be read: it gets the room, and the people stand beside it.
    let others: Vec<_> =
        tiles.iter().enumerate().filter(|(i, _)| *i != screen).map(|(_, t)| t).collect();
    let n = others.len() as f32;
    let beside = w > h * 1.3;
    let (big, strip) = if beside {
        ([0.0, 0.0, w * 0.78 - GAP, h], w * 0.22)
    } else {
        ([0.0, 0.0, w, h * 0.75 - GAP], h * 0.25)
    };
    let whole = whole.child(tile(s, look, ink, &tiles[screen], big));
    let long = if beside { h } else { w };
    let each = ((long - GAP * (n - 1.0)) / n).min(strip * if beside { 0.75 } else { 1.4 });
    // So many in so little room that nothing is left for each.
    let each = each.max(0.0);
    whole.children(others.into_iter().enumerate().map(|(i, t)| {
        let along = i as f32 * (each + GAP);
        let at =
            if beside { [w - strip, along, strip, each] } else { [along, h - strip, each, strip] };
        tile(s, look, ink, t, at)
    }))
}

/// Where `n` equal tiles stand: as many beside each other as makes them largest. On a phone they
/// rather stand under each other, where that makes them only a little smaller.
fn places(n: usize, (w, h): (f32, f32), touch: bool) -> Vec<[f32; 4]> {
    let size = |across: usize| {
        let down = n.div_ceil(across);
        let tile = (
            ((w - GAP * (across - 1) as f32) / across as f32).max(0.0),
            ((h - GAP * (down - 1) as f32) / down as f32).max(0.0),
        );
        // Faces fit in anything between a square and a wide picture.
        let tile = (tile.0.min(tile.1 * 1.8), tile.1.min(tile.0 * 1.2));
        (across, down, tile)
    };
    let area = |(across, _, (w, h)): &(usize, usize, (f32, f32))| {
        w * h * if touch && *across == 1 { 1.25 } else { 1.0 }
    };
    let best = (1..=n).map(size).max_by(|a, b| area(a).total_cmp(&area(b)));
    let Some((across, down, (tw, th))) = best else {
        return Vec::new();
    };
    let top = (h - th * down as f32 - GAP * (down - 1) as f32) / 2.0;
    (0..n)
        .map(|i| {
            let (x, y) = (i % across, i / across);
            // The last row may be shorter, and stands in the middle.
            let here = if y == down - 1 { n - across * y } else { across } as f32;
            let left = (w - tw * here - GAP * (here - 1.0)) / 2.0;
            [left + x as f32 * (tw + GAP), top + y as f32 * (th + GAP), tw, th]
        })
        .collect()
}

fn tile(s: &Window, look: &Look, ink: &Ink, t: &Tile, [x, y, w, h]: [f32; 4]) -> El {
    let words = look.w;
    let name = if t.mine { words.you } else { &*t.person.name };
    let screen = matches!(t.shows, Shows::Screen(_));
    let mut said = vec![name];
    if screen {
        said.push(words.screen);
    }
    if t.muted && !screen {
        said.push(words.microphone_off);
    }
    let locked = match t.shows {
        Shows::WaitingForKey => Some(words.waiting_key),
        Shows::Untrusted => Some(words.untrusted_device),
        _ => None,
    };
    said.extend(locked);
    said.extend(t.changed.then_some(words.changed));
    let place = el()
        .key(format!("tile {}", t.id))
        .role("group")
        .label(said.join(". "))
        .pin(Some(x), Some(y), None, None)
        .size(w, h)
        .radius(look.k.radius.lg)
        .clip_soft(0.0)
        .fill(ink.tile);
    let out = s.is_out(&t.id);
    let place = match &t.shows {
        _ if out => {
            let id = t.id.clone();
            let back = look
                .button(words.take_in)
                .on_press(move |s: &mut Window| s.take_in(&id))
                .build(&look.k)
                .key(format!("take-in {}", t.id));
            let said = look.small(words.in_own_window).color(ink.faint).truncate();
            // With little room only what can be done about it.
            let said = (h > 120.0).then_some(said);
            place.center().child(col().items_center().gap(10.0).children(said).child(back))
        }
        Shows::Camera(Some(surface)) => place.child(
            el().key("picture")
                .size(w, h)
                .radius(look.k.radius.lg)
                .native_surface(surface, SurfaceFit::Fill),
        ),
        Shows::Screen(Some(surface)) => place.child(
            el().key("picture")
                .size(w, h)
                .radius(look.k.radius.lg)
                .native_surface(surface, SurfaceFit::Fit),
        ),
        Shows::Screen(None) => place.center().child(look.icon(&icons::SCREEN, 32.0, ink.faint)),
        Shows::Voice | Shows::Camera(None) | Shows::WaitingForKey | Shows::Untrusted => {
            let face = look.person(s, &t.person, (w.min(h) * 0.4).clamp(28.0, 96.0));
            let words = locked.filter(|_| h > 170.0 && w > 170.0).map(|locked| {
                row()
                    .gap(6.0)
                    .items_center()
                    .child(look.icon(&icons::LOCK, 14.0, ink.faint))
                    .child(look.small(locked).color(ink.faint))
            });
            // Above the name, where that comes near.
            let up = if h < 130.0 { 24.0 } else { 0.0 };
            place.center().child(col().items_center().gap(10.0).pb(up).child(face).children(words))
        }
    };
    let mut plate = row()
        .key("name")
        .pin(Some(8.0), None, None, Some(8.0))
        .max_w(w - 16.0)
        .h(24.0)
        .px(8.0)
        .gap(5.0)
        .items_center()
        .radius(7.0)
        .fill(Color::BLACK.alpha(0.58))
        .a11y_hidden();
    if t.muted && !screen {
        plate = plate.child(look.icon(&icons::MIC_OFF, 14.0, ink.text));
    }
    if screen {
        plate = plate.child(look.icon(&icons::SCREEN, 14.0, ink.text));
    }
    let place = place.child(plate.child(look.small(name).color(ink.text).truncate().shrink()));
    let place = place.children(t.changed.then(|| {
        // On what is dark in every theme.
        let warning = Color::srgb(0xF5C66B);
        row()
            .key("tile-changed")
            .pin(Some(8.0), Some(8.0), None, None)
            .max_w(w - 16.0)
            .h(24.0)
            .px(8.0)
            .gap(5.0)
            .items_center()
            .radius(7.0)
            .fill(Color::BLACK.alpha(0.58))
            .a11y_hidden()
            .child(look.icon(&icons::WARNING, 14.0, warning))
            .child(look.small(words.changed).color(warning).truncate().shrink())
    }));
    let place =
        place.children((!out && t.shows.is_video()).then(|| tile_buttons(s, look, ink, t, (w, h))));
    // A finger or a click on the picture itself.
    let place = if !out && (s.full.is_some() || look.touch) {
        let id = t.id.clone();
        place.on_press(move |s: &mut Window| s.press_tile(&id))
    } else {
        place
    };
    if t.speaking {
        // Over the picture, so that a bright one does not hide it.
        return place.child(
            el().pin(Some(0.0), Some(0.0), None, None)
                .size(w, h)
                .radius(look.k.radius.lg)
                .border(2.5, Color::srgb(0xF0A3C5)),
        );
    }
    place
}

/// What can be done with one video, in its corner.
fn tile_buttons(s: &Window, look: &Look, ink: &Ink, t: &Tile, (w, h): (f32, f32)) -> El {
    let button = |key: &str, icon: &'static Icon, label: &str| {
        el().key(format!("{key} {}", t.id))
            .role("button")
            .label(label)
            .help(label)
            .focusable(true)
            .press_on_return()
            .size(30.0, 30.0)
            .center()
            .radius(8.0)
            .fill(Color::BLACK.alpha(0.58))
            .hover(Color::WHITE.alpha(0.16))
            .child(look.icon(icon, 18.0, ink.text))
    };
    let (id, title) = (t.id.clone(), title(look, t));
    // On a phone the picture itself is the button.
    let room = !look.touch && w >= 150.0 && h >= 90.0;
    let own = room.then(|| {
        button("own-window", &icons::OWN_WINDOW, look.w.own_window)
            .on_press(move |s: &mut Window, tx: &mut Tx| s.take_out(&id, title.clone(), tx))
    });
    let id = t.id.clone();
    // Nor is there room for two on a small one.
    let full = (room && w >= 220.0 && s.full.is_none()).then(|| {
        button("full", &icons::FULL, look.w.full).on_press(move |s: &mut Window| s.press_tile(&id))
    });
    row()
        .key("tile-buttons")
        .pin(None, Some(8.0), Some(8.0), None)
        .gap(6.0)
        .children(own)
        .children(full)
}

fn controls(s: &Window, look: &Look, ink: &Ink, call: &Current, (width, height): (f32, f32)) -> El {
    let w = look.w;
    let round =
        |key: &'static str, icon: &'static Icon, label: &str, lit: bool, ask: Option<CallAsk>| {
            let (fill, color) = if lit { (ink.text, ink.back) } else { (ink.button, ink.text) };
            let button = el()
                .key(key)
                .role("button")
                .label(label)
                .help(label)
                .focusable(true)
                .press_on_return()
                .size(44.0, 44.0)
                .center()
                .radius(22.0)
                .fill(fill)
                .hover(if lit { ink.faint } else { Color::srgb(0x424C51) })
                .child(look.icon(icon, 22.0, color));
            match ask {
                Some(ask) => button.on_press(move |s: &mut Window| s.ask_call(ask.clone())),
                None => button,
            }
        };
    let (mic, mic_label) =
        if call.muted { (&icons::MIC_OFF, w.unmute) } else { (&icons::MIC, w.mute) };
    let (camera, camera_label) = if call.camera {
        (&icons::CAMERA, w.camera_off)
    } else {
        (&icons::CAMERA_OFF, w.camera_on)
    };
    let share_label = if call.sharing { w.share_stop } else { w.share };
    // Behind a call by link there is no chat to show, and a phone has no room for a step between.
    let size = (!look.touch && s.full.is_none() && call.link.is_none()).then(|| {
        let (icon, label) =
            if s.call_big { (&icons::SMALLER, w.smaller) } else { (&icons::BIGGER, w.bigger) };
        round("call-size", icon, label, false, None)
            .fill(Color::TRANSPARENT)
            .on_press(|s: &mut Window| s.enlarge_call(!s.call_big))
    });
    let full = {
        let (icon, label) = match s.full {
            Some(_) => (&icons::FULL_END, w.full_end),
            None => (&icons::FULL, w.full),
        };
        round("call-full-screen", icon, label, false, None)
            .fill(Color::TRANSPARENT)
            .on_press(|s: &mut Window| s.set_full(s.full.is_none().then(Full::default)))
    };
    // The tiles have it as well.
    let full = (size.is_none() || width >= 480.0).then_some(full);
    let both = size.is_some() && full.is_some();
    row()
        .key("call-controls")
        .role("toolbar")
        .w_full()
        .h(height)
        .px(12.0)
        .gap(10.0)
        .items_center()
        // A phone has its own ways to choose. As wide as the button at the other end, so that
        // these stand in the middle.
        .child(if look.touch {
            match s.is_loud() {
                Some(loud) => {
                    let label = if loud { w.loud_off } else { w.loud_on };
                    round("loud", &icons::LOUD, label, loud, None)
                        .on_press(|s: &mut Window| s.other_device(DeviceKind::Speaker))
                }
                None => el().w(44.0),
            }
        } else {
            round("call-devices", &icons::SETTINGS, w.call_devices, false, None)
                .fill(Color::TRANSPARENT)
                .on_press(|s: &mut Window| s.show(Sheet::CallDevices))
        })
        .children(both.then(|| el().w(44.0)))
        .child(spacer())
        .child(round("microphone", mic, mic_label, call.muted, Some(CallAsk::Mute(!call.muted))))
        .child(round("camera", camera, camera_label, false, Some(CallAsk::Camera(!call.camera))))
        .children((look.touch && call.camera && s.calls.devices.cameras.all.len() > 1).then(|| {
            round("camera-turn", &icons::CAMERA_TURN, w.camera_turn, false, None)
                .on_press(|s: &mut Window| s.other_device(DeviceKind::Camera))
        }))
        // A phone cannot be asked for its screen from here.
        .children((!look.touch).then(|| {
            round(
                "share",
                &icons::SCREEN,
                share_label,
                call.sharing,
                Some(CallAsk::Share(!call.sharing)),
            )
        }))
        .child(
            round("leave-call", &icons::HANG_UP, w.end_call, false, Some(CallAsk::Leave))
                .fill(ink.leave)
                .hover(ink.leave.alpha(0.85)),
        )
        .child(spacer())
        .children(size)
        .children(full)
}

/// Somebody is calling. It does not take the keyboard: whoever is writing would answer with the
/// next Enter.
pub(crate) fn ringing(s: &Window, look: &Look, top: f32, width: f32, over: &mut Vec<El>) {
    // Whoever signs out cannot answer any more.
    let ringing = s.calls.ringing.as_ref().filter(|_| s.leaving != Leaving::Waiting);
    let Some(ringing) = ringing else { return };
    let (k, w) = (&look.k, look.w);
    let what = if ringing.video { w.ringing_video } else { w.ringing };
    let chat = ringing.chat.clone();
    let yes = CallAsk::Answer { chat: chat.clone(), event: ringing.event.clone() };
    let no = CallAsk::Decline { chat: chat.clone(), event: ringing.event.clone() };
    let button = |key: &'static str, icon: &'static Icon, label: &str, fill: Color| {
        row()
            .key(key)
            .role("button")
            .label(label)
            .focusable(true)
            .press_on_return()
            .grow(1.0)
            .h(if look.touch { 48.0 } else { 40.0 })
            .center()
            .gap(8.0)
            .radius(k.radius.md)
            .fill(fill)
            .hover(fill.alpha(0.88))
            .child(look.icon(icon, 20.0, Color::WHITE))
            .child(look.strong(label).color(Color::WHITE))
    };
    let from = &ringing.from;
    let mut who = col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .child(look.title(&*from.name).truncate())
        .child(look.quiet(what).truncate());
    if ringing.title != from.name {
        who = who.child(look.small(&*ringing.title).truncate());
    }
    let card = col()
        .key("ringing")
        .role("alertdialog")
        .label(format!("{what}. {}", from.name))
        .live_region(LiveRegion::Assertive)
        .pin(None, Some(top + 12.0), Some(12.0), None)
        .w((width - 24.0).min(if look.phone { width } else { 340.0 }))
        .padding(16.0)
        .gap(16.0)
        .radius(k.radius.xl)
        .fill(k.c.layer_01)
        .border(1.0, k.c.border_base)
        .shadow(10.0, 36.0, Color::BLACK.alpha(0.28))
        .child(row().w_full().gap(12.0).items_center().child(look.person(s, from, 48.0)).child(who))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .child(
                    button("hang-up", &icons::HANG_UP, w.hang_up, Color::srgb(0xB4321E))
                        .on_press(move |s: &mut Window| s.ask_call(no.clone())),
                )
                .child(
                    button("answer", &icons::PHONE, w.answer, Color::srgb(0x24744A))
                        .on_press(move |s: &mut Window| s.go_in(&chat, yes.clone())),
                ),
        );
    over.push(card);
}

#[cfg(test)]
mod tests {
    use super::places;

    #[test]
    fn tiles_stay_inside_and_apart() {
        // Too many for the room: they may lie over each other, but have a size.
        for [_, _, w, h] in places(500, (150.0, 80.0), false) {
            assert!(w >= 0.0 && h >= 0.0);
        }
        for n in 0..14 {
            for (w, h) in [(700.0, 300.0), (320.0, 600.0), (200.0, 200.0)] {
                let at = places(n, (w, h), n % 2 == 0);
                assert_eq!(at.len(), n);
                for (i, a) in at.iter().enumerate() {
                    assert!(
                        a[0] >= -0.01
                            && a[1] >= -0.01
                            && a[0] + a[2] <= w + 0.01
                            && a[1] + a[3] <= h + 0.01
                    );
                    assert!(a[2] > 20.0 && a[3] > 20.0);
                    for b in &at[..i] {
                        assert!(
                            a[0] >= b[0] + b[2]
                                || b[0] >= a[0] + a[2]
                                || a[1] >= b[1] + b[3]
                                || b[1] >= a[1] + a[3]
                        );
                    }
                }
            }
        }
    }
}
