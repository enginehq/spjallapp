//! What the pictures on spjall.app show: a group that agrees on the colour of a summer house, with
//! nothing in it that went wrong. `scripts/site-pictures.sh` takes them.

use std::sync::Arc;

use rune::NativeSurface;
use spjallapp_model::*;

use crate::call::{Calls, Shows, Tile};
use crate::scenes::{self, RED, house_at};
use crate::window::Window;

/// English and Icelandic.
type Both = [&'static str; 2];

const CHATS: [(&str, Both, Both); 5] = [
    ("Bjorn", ["Bjorn", "Björn"], ["See you at six", "Sjáumst klukkan sex"]),
    ("Work", ["Work", "Vinnan"], ["I will open tomorrow", "Ég opna á morgun"]),
    ("Dora", ["Dora", "Dóra"], ["Thanks for the lift!", "Takk fyrir farið!"]),
    ("Choir", ["Choir", "Kórinn"], ["No practice this week", "Engin æfing í vikunni"]),
    ("Book club", ["Book club", "Bókaklúbburinn"], ["Whose turn is it?", "Hver á að velja næst?"]),
];

const GROUP: Both = ["Summer house", "Bústaðurinn"];

/// What is said, by line of the made-up chat.
const SAID: [(usize, Both); 7] = [
    (
        0,
        [
            "Good morning! Who is coming to paint the summer house this weekend?",
            "Góðan daginn! Hverjir koma að mála bústaðinn um helgina?",
        ],
    ),
    (1, ["Me!", "Ég!"]),
    (
        2,
        [
            "I have rollers and two brushes. It looks dry on Saturday, so I would start early.",
            "Ég á rúllur og tvo pensla. Það spáir þurru á laugardag, svo ég myndi byrja snemma.",
        ],
    ),
    (3, ["I am in. What about the colour?", "Ég er með. En liturinn?"]),
    (5, ["Red.", "Rauður."]),
    (10, ["Then red it is 🎨", "Rauður skal hann vera 🎨"]),
    (12, ["I can bring the ladder", "Ég get komið með stigann"]),
];

const NAMES: [(&str, &str); 5] = [
    ("Anna", "Anna"),
    ("Bjorn", "Björn"),
    ("Dora", "Dóra"),
    ("Einar", "Einar"),
    ("Freyja", "Freyja"),
];

fn view(is: bool) -> View {
    let pick = |both: Both| both[is as usize];
    let called = |name: &str| match NAMES.iter().find(|(en, _)| *en == name) {
        Some((en, icelandic)) => if is { *icelandic } else { *en }.into(),
        None => name.into(),
    };
    let mut view = scenes::view();
    view.safety.backup = Backup::On;

    let chats = Arc::make_mut(&mut view.chats);
    chats.retain(|chat| chat.standing == Standing::In);
    chats[0].name = pick(GROUP).into();
    chats[0].last.as_mut().unwrap().text = pick(SAID[6].1).into();
    for (chat, (_, name, last)) in chats[1..].iter_mut().zip(CHATS) {
        chat.name = pick(name).into();
        chat.last.as_mut().unwrap().text = pick(last).into();
    }
    for chat in chats.iter_mut() {
        (chat.call, chat.named, chat.muted) = (false, false, false);
        chat.unread = if &*chat.name == pick(CHATS[1].1) { 2 } else { 0 };
        if let Some(from) = chat.last.as_mut().and_then(|last| last.from.as_mut()) {
            *from = called(from);
        }
    }

    let open = Arc::make_mut(view.open.as_mut().unwrap());
    open.name = pick(GROUP).into();
    open.typing.clear();
    open.members.truncate(5);
    for member in &mut open.members {
        member.person.name = called(&member.person.name);
        member.trust = Trust::Checked;
    }
    let mut lines = Vec::new();
    for row in open.lines.iter() {
        let mut row = row.clone();
        if let What::Message(message) = &mut row.what {
            let n: usize = row.id.0[1..].parse().unwrap();
            let said = SAID.iter().find(|(at, _)| *at == n).map(|(_, both)| pick(*both));
            let message = Arc::make_mut(message);
            match (&mut message.body, said) {
                (Body::Text(text), Some(said)) => *text = said.into(),
                (Body::Picture(_), _) => (),
                _ => continue,
            }
            message.from.name = called(&message.from.name);
            (message.doubt, message.edited, message.sent) = (None, false, Sent::Yes);
            if let Some(quote) = &mut message.reply {
                quote.text = pick(SAID[3].1).into();
            }
            for name in message.reactions.iter_mut().flat_map(|r| &mut r.who) {
                *name = called(name);
            }
        } else if !matches!(row.what, What::Day(_)) {
            continue;
        }
        lines.push(row);
    }
    open.lines = Arc::new(lines);
    view
}

pub fn chat(s: &mut Window, is: bool) {
    s.set_view(view(is));
    // The house is decoded on another thread, and a picture of the window does not wait for it.
    s.pictures.want(&"house".into(), &s.view.media);
    std::thread::sleep(std::time::Duration::from_millis(700));
}

/// Bjorn shows everybody how the house would look.
pub fn call(s: &mut Window, is: bool) {
    let view = view(is);
    let open = view.open.clone().unwrap();
    let mut calls: Calls = scenes::call(true);
    let current = calls.current.as_mut().unwrap();
    current.title = open.name.clone();
    current.camera = false;
    for tile in &mut current.tiles {
        let member = open.members.iter().find(|m| m.person.id == tile.person.id).unwrap();
        tile.person = member.person.clone();
        tile.shows = match &*tile.id {
            "screen" => Shows::Screen(Some(screen())),
            _ => Shows::Voice,
        };
    }
    current.tiles.sort_by_key(|tile: &Tile| tile.mine);
    s.set_view(view);
    s.set_calls(calls);
    s.call_big = true;
}

/// A window with the house in it, and beside it the paints to choose from.
fn screen() -> NativeSurface {
    const W: usize = 1600;
    const H: usize = 1000;
    const PAINTS: [[u8; 3]; 4] = [[236, 232, 220], RED, [46, 93, 80], [212, 160, 60]];
    let at = |x: usize, y: usize| -> [u8; 3] {
        let (x, y) = (x as f32, y as f32);
        let within = |cx: f32, cy: f32, r: f32| (x - cx).hypot(y - cy) < r;
        if y < 60.0 {
            return match () {
                _ if within(40.0, 30.0, 11.0) => [236, 106, 94],
                _ if within(76.0, 30.0, 11.0) => [245, 191, 79],
                _ if within(112.0, 30.0, 11.0) => [98, 197, 84],
                _ => [226, 223, 224],
            };
        }
        if (50.0..1250.0).contains(&x) && (110.0..950.0).contains(&y) {
            return house_at((x - 50.0) / 1200.0, (y - 110.0) / 840.0, RED);
        }
        for (i, paint) in PAINTS.iter().enumerate() {
            let cy = 200.0 + 215.0 * i as f32;
            if within(1425.0, cy, 78.0) {
                return *paint;
            }
            // The one that is chosen.
            if i == 1 && within(1425.0, cy, 96.0) && !within(1425.0, cy, 87.0) {
                return [143, 47, 92];
            }
        }
        [250, 248, 249]
    };
    let mut frame = rune::native_surface::synthetic(W as u32, H as u32, 0);
    let [luma, color] = &mut frame.planes;
    for y in 0..H {
        for x in 0..W {
            let [r, g, b] = at(x, y).map(|c| c as f32 / 255.0);
            let l = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            luma[y * W + x] = (16.0 + 219.0 * l).round() as u8;
            if x % 2 == 0 && y % 2 == 0 {
                let i = y / 2 * W + x;
                color[i] = (128.0 + 224.0 * (b - l) / 1.8556).round() as u8;
                color[i + 1] = (128.0 + 224.0 * (r - l) / 1.5748).round() as u8;
            }
        }
    }
    frame.color = rune::native_surface::ColorInfo::default();
    let surface = NativeSurface::new();
    let _ = surface.push_bytes(frame, 1);
    surface
}
