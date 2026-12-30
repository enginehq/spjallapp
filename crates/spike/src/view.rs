//! The window. Plain on purpose: what Spjallapp looks like is not decided here.

use rune::tok::type_;
use rune::{
    ChromeInsets, Color, Cx, El, NativeSurface, SurfaceFit, Tx, Waker, col, el, row, spacer, text,
};
use spjallapp_call::VideoKind;
use tokio::sync::mpsc::UnboundedSender;

use crate::Args;
use crate::backend::{self, Said, Shared, Status, Tile, Wish};

pub struct State {
    args: Args,
    key: String,
    call: Option<(Shared, UnboundedSender<Wish>)>,
    said: Option<Said>,
    copied: bool,
    /// A picture of a state, not a call: nothing is joined.
    pretend: bool,
}

impl State {
    pub fn new(args: Args) -> Self {
        let key = args.key.clone().unwrap_or_else(new_key);
        Self { args, key, call: None, said: None, copied: false, pretend: false }
    }

    pub fn start(&mut self, waker: Waker) {
        if !self.pretend {
            self.call = Some(backend::start(self.args.clone(), self.key.clone(), waker));
            self.refresh();
        }
    }

    pub fn refresh(&mut self) -> bool {
        let Some((shared, _)) = &self.call else { return false };
        self.said = Some(shared.read());
        true
    }

    fn wish(&mut self, wish: Wish) {
        if let Some((_, wishes)) = &self.call {
            let _ = wishes.send(wish);
        }
    }

    fn invite(&self) -> String {
        let Args { url, room, .. } = &self.args;
        format!("spjallapp-spike --url {url} --room {room} --key {}", self.key)
    }

    /// A call with two videos, for pictures of the window.
    pub fn pretend(&mut self) {
        self.pretend = true;
        let tile = |who: &str, kind, mine, shade| {
            let surface = NativeSurface::new();
            let mut bytes = rune::native_surface::synthetic(640, 360, shade);
            bytes.color = rune::native_surface::ColorInfo::default();
            let _ = surface.push_bytes(bytes, 1);
            Tile { who: who.into(), kind, mine, device: None, surface, figures: Default::default() }
        };
        self.said = Some(Said {
            status: Status::In,
            people: vec!["Anna".into()],
            tiles: vec![
                tile("Anna", VideoKind::Screen, false, 0),
                tile("Anna", VideoKind::Camera, false, 40),
                tile("me", VideoKind::Camera, true, 80),
            ],
            locked: vec![],
            microphone: true,
            camera: true,
            screen: false,
            problem: None,
        });
    }
}

/// 128 bits, from the system.
fn new_key() -> String {
    let mut bytes = [0u8; 16];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| std::io::Read::read_exact(&mut f, &mut bytes))
        .expect("random bytes from the system");
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

struct Ink {
    back: Color,
    tile: Color,
    text: Color,
    faint: Color,
    button: Color,
    on: Color,
    leave: Color,
    bad: Color,
}

fn ink() -> Ink {
    let c = Color::srgb;
    Ink {
        back: c(0x111214),
        tile: c(0x1B1D20),
        text: c(0xF1F2F4),
        faint: c(0x9DA3AB),
        button: c(0x2A2D32),
        on: c(0x2563EB),
        leave: c(0xB3261E),
        bad: c(0xF2B8B5),
    }
}

pub fn view(state: &State, cx: &mut Cx<State>) -> El {
    let ink = ink();
    let whole = col().w_full().h_full().fill(ink.back);
    let Some(said) = &state.said else { return whole };
    let (w, h) = cx.window_size();
    match &said.status {
        Status::Joining => whole.center().child(words("Joining…", ink.faint)),
        Status::Ended(why) => whole.center().padding(32.0).child(words(why.clone(), ink.text)),
        Status::In => whole
            .child(top(state, said, cx.chrome_insets(), &ink))
            .child(videos(said, (w, h - TOP - BOTTOM), &ink))
            .child(buttons(said, &ink)),
    }
}

pub const TOP: f32 = 44.0;
const BOTTOM: f32 = 76.0;
const GAP: f32 = 8.0;

fn words(s: impl Into<String>, color: Color) -> El {
    text(s.into()).font(type_::BODY).color(color)
}

fn top(state: &State, said: &Said, chrome: ChromeInsets, ink: &Ink) -> El {
    let who = match said.people.as_slice() {
        [] => "Nobody else is here yet".to_string(),
        people => format!("With {}", people.join(", ")),
    };
    let copy = if state.copied { "Invite copied" } else { "Copy invite" };
    row()
        .w_full()
        .h(TOP)
        // Clear of the window's own buttons, which are drawn over this bar.
        .pl(12.0 + chrome.leading)
        .pr(12.0 + chrome.trailing)
        .window_drag()
        .gap(12.0)
        .items_center()
        .child(text(state.args.room.clone()).font(type_::TITLE).color(ink.text))
        .child(words(who, ink.faint).truncate().shrink())
        .child(spacer())
        .child(words("End-to-end encrypted", ink.faint))
        .child(button("invite", copy, ink.button, ink).on_press(|s: &mut State, tx: &mut Tx| {
            tx.copy(s.invite());
            s.copied = true;
        }))
}

/// The videos as large as they fit: a shared screen alone on top, with the faces under it.
fn videos(said: &Said, (w, h): (f32, f32), ink: &Ink) -> El {
    let area = col().w(w).h(h).padding(GAP).gap(GAP).center();
    if said.tiles.is_empty() {
        return area.child(words("Share your screen or camera to start", ink.faint));
    }
    // Someone else's screen, not one's own: that would be a hall of mirrors.
    let big = said.tiles.iter().position(|t| t.kind == VideoKind::Screen && !t.mine);
    let Some(big) = big.filter(|_| said.tiles.len() > 1) else {
        let tiles: Vec<&Tile> = said.tiles.iter().collect();
        return area.children(grid(&tiles, (w - 2.0 * GAP, h - 2.0 * GAP), ink));
    };
    let strip = (h * 0.22).clamp(72.0, 180.0);
    let rest = said.tiles.iter().enumerate().filter(|(i, _)| *i != big);
    let faces = rest.map(|(_, t)| tile(t, (strip * 16.0 / 9.0, strip), ink));
    area.child(tile(&said.tiles[big], (w - 2.0 * GAP, h - strip - 3.0 * GAP), ink))
        .child(row().gap(GAP).children(faces))
}

fn grid(tiles: &[&Tile], (w, h): (f32, f32), ink: &Ink) -> Vec<El> {
    // As many columns as make the videos largest.
    let size = |columns: usize| {
        let (c, r) = (columns as f32, tiles.len().div_ceil(columns) as f32);
        let (tw, th) = ((w - GAP * (c - 1.0)) / c, (h - GAP * (r - 1.0)) / r);
        (tw.min(th * 16.0 / 9.0), th.min(tw * 9.0 / 16.0))
    };
    let columns = (1..=tiles.len()).max_by(|a, b| size(*a).0.total_cmp(&size(*b).0)).unwrap_or(1);
    tiles
        .chunks(columns)
        .map(|line| row().gap(GAP).children(line.iter().map(|t| tile(t, size(columns), ink))))
        .collect()
}

fn tile(tile: &Tile, (w, h): (f32, f32), ink: &Ink) -> El {
    let what = if tile.kind == VideoKind::Screen { "screen" } else { "camera" };
    let whose = if tile.mine { "Your".into() } else { format!("{}’s", tile.who) };
    let name = format!("{whose} {what}");
    let figures = tile.figures.lock().unwrap().words();
    let label = match &tile.device {
        Some(device) => format!("{name} · {device} · {figures}"),
        None => format!("{name} · {figures}"),
    };
    // A face may lose its edges; a screen may not.
    let fit = if tile.kind == VideoKind::Screen { SurfaceFit::Fit } else { SurfaceFit::Fill };
    el().key(format!("{}-{what}-{}", tile.who, tile.mine))
        .role("img")
        .label(name)
        .w(w)
        .h(h)
        .radius(10.0)
        .fill(ink.tile)
        .native_surface(&tile.surface, fit)
        .child(
            el().pin(Some(8.0), None, None, Some(8.0))
                .px(8.0)
                .py(4.0)
                .radius(6.0)
                .fill(Color::srgba(0x000000B0))
                .child(text(label).font(type_::LABEL).color(ink.text)),
        )
}

fn button(key: &'static str, label: &'static str, fill: Color, ink: &Ink) -> El {
    el().key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .h(32.0)
        .px(14.0)
        .radius(8.0)
        .center()
        .fill(fill)
        .hover(Color::srgba(0xFFFFFF18))
        .child(text(label).font(type_::LABEL).color(ink.text))
}

fn buttons(said: &Said, ink: &Ink) -> El {
    let fill = |on: bool| if on { ink.on } else { ink.button };
    let (mic, camera, screen) = (said.microphone, said.camera, said.screen);
    let bar = row()
        .gap(8.0)
        .child(
            button("mic", if mic { "Mute" } else { "Unmute" }, fill(mic), ink)
                .on_press(move |s: &mut State| s.wish(Wish::Microphone(!mic))),
        )
        .child(
            button(
                "camera",
                if camera { "Stop camera" } else { "Start camera" },
                fill(camera),
                ink,
            )
            .on_press(move |s: &mut State| s.wish(Wish::Camera(!camera))),
        )
        .child(
            button(
                "screen",
                if screen { "Stop sharing" } else { "Share screen" },
                fill(screen),
                ink,
            )
            .on_press(move |s: &mut State| s.wish(Wish::Screen(!screen))),
        )
        .child(
            button("leave", "Leave", ink.leave, ink).on_press(|s: &mut State| s.wish(Wish::Leave)),
        );
    let trouble = said.problem.clone().or_else(|| {
        let who = said.locked.first()?;
        Some(format!("{who} has another key, so neither of you can see the other."))
    });
    col()
        .w_full()
        .h(BOTTOM)
        .center()
        .gap(6.0)
        .children(trouble.map(|t| words(t, ink.bad)))
        .child(bar)
}
