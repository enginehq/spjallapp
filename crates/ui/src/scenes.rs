//! Made-up moments, for pictures of the windows and for tests. No server, no people.

use std::sync::{Arc, LazyLock};

use rune::NativeSurface;
use spjalla_model::*;

use crate::call::{Calls, Current, Ringing, Shows, Tile};
use crate::window::{EmojiFor, LineMenu, Sheet, Window};

/// For `AppSpec::scenes`.
pub const ALL: &[(&str, fn(&mut Window))] = &[
    ("chat", |s| s.set_view(view())),
    ("list", |s| {
        s.set_view(View {
            open: None,
            line: Line::Offline,
            trouble: Some("The picture could not be sent: it is larger than 100 MB.".into()),
            ..view()
        });
    }),
    ("starting", |s| s.set_view(View::default())),
    ("sign-in", |s| s.set_view(signed_out(false, None))),
    ("sign-up", |s| {
        s.set_view(signed_out(
            false,
            Some("This invite code has already been used."),
        ));
        s.sign.create = true;
        s.sign.name = rune::TextEdit::new("anna");
        s.sign.password = rune::TextEdit::new("correct horse");
    }),
    ("sign-in-busy", |s| {
        s.set_view(signed_out(true, None));
        s.sign.name = rune::TextEdit::new("anna");
        s.sign.password = rune::TextEdit::new("correct horse");
    }),
    ("details", |s| {
        s.set_view(view());
        s.show_details(true);
    }),
    ("menu", |s| {
        s.set_view(view());
        s.menu = Some(LineMenu {
            line: "m10".into(),
            at: (880.0, 330.0),
        });
    }),
    ("emoji", |s| {
        s.set_view(view());
        s.emoji = Some(EmojiFor::Draft);
    }),
    ("reply", |s| {
        s.set_view(view());
        s.start_reply(&"m4".into());
        s.attach(&[
            "/tmp/drawing of the porch.pdf".into(),
            "/tmp/colours.png".into(),
        ]);
        s.draft_mut().text = rune::TextEdit::new(
            "Looks good to me.\nHere is what I had in mind, with the porch and both of the windows on the south side.",
        );
    }),
    ("edit", |s| {
        s.set_view(view());
        s.start_edit(&"m10".into());
    }),
    ("new-group", |s| {
        s.set_view(View {
            found: found("d"),
            ..view()
        });
        s.show(Sheet::NewChat { group: true });
        s.form.find = rune::TextEdit::new("d");
        s.form.name = rune::TextEdit::new("Hiking");
        s.form.who = found("d").people[..1].to_vec();
    }),
    ("new-chat", |s| {
        s.set_view(view());
        s.show(Sheet::NewChat { group: false });
    }),
    ("settings", |s| {
        s.set_view(view());
        s.show(Sheet::Settings);
    }),
    ("sign-out", |s| {
        s.set_view(view());
        s.show(Sheet::SignOut);
    }),
    ("delete", |s| {
        s.set_view(view());
        s.show(Sheet::Delete("m10".into()));
    }),
    ("new-key", |s| {
        let mut view = view();
        view.safety.new_key =
            Some("EsTc 5rr7 8Lkq m9Bh wXyF 2dPv 6NnA tGzJ cU4s KeRw qH3f 7YbM".into());
        s.set_view(view);
    }),
    ("check", |s| {
        let seven = [
            ("🐶", "Dog"),
            ("🔑", "Key"),
            ("☂️", "Umbrella"),
            ("🎸", "Guitar"),
            ("🌵", "Cactus"),
            ("⏰", "Clock"),
            ("🚀", "Rocket"),
        ];
        s.set_view(checking(CheckStep::Compare(
            seven.map(|(a, b)| (a.into(), b.into())).to_vec(),
        )));
    }),
    ("check-asked", |s| s.set_view(checking(CheckStep::Asked))),
    ("check-done", |s| s.set_view(checking(CheckStep::Done))),
    ("plain", |s| {
        // Not encrypted, others in a call, and few lines.
        let mut view = view();
        let open = Arc::make_mut(view.open.as_mut().unwrap());
        open.encrypted = false;
        open.typing.clear();
        open.members.truncate(4);
        open.lines = Arc::new(open.lines[..5].to_vec());
        open.call = Some(Call {
            who: vec![
                open.members[1].person.clone(),
                open.members[2].person.clone(),
            ],
            since: 0,
            ringing: false,
        });
        s.set_view(view);
    }),
    ("picture", |s| {
        let mut view = view();
        let open = Arc::make_mut(view.open.as_mut().unwrap());
        open.lines = Arc::new(open.lines[2..9].to_vec());
        for member in &mut open.members {
            member.trust = Trust::Checked;
        }
        s.set_view(view);
    }),
    ("viewer", |s| {
        s.set_view(view());
        s.show(Sheet::Picture {
            media: "house".into(),
            name: "house.jpg".into(),
        });
    }),
    ("call", |s| {
        s.set_view(view());
        s.set_calls(call(false));
    }),
    ("call-big", |s| {
        s.set_view(view());
        s.set_calls(call(true));
        s.call_big = true;
    }),
    ("ringing", |s| {
        s.set_view(view());
        let from = people()[1].clone();
        s.set_calls(Calls {
            ringing: Some(Ringing {
                chat: "!bjorn:example.org".into(),
                title: from.name.clone(),
                from,
                video: true,
            }),
            current: None,
        });
    }),
    ("long", |s| s.set_view(long(10_000))),
];

static HOUSE: LazyLock<Arc<[u8]>> = LazyLock::new(|| house(800, 534).into());

/// The made-up view, with its picture there.
pub fn view() -> View {
    let mut view = made_up::view();
    view.media = Arc::new([(MediaId::from("house"), Media::Ready(HOUSE.clone()))].into());
    view
}

fn signed_out(busy: bool, why: Option<&str>) -> View {
    View {
        stage: Stage::SignedOut {
            busy,
            why: why.map(Into::into),
        },
        ..View::default()
    }
}

fn people() -> Vec<Person> {
    let open = made_up::view().open.unwrap();
    open.members.iter().map(|m| m.person.clone()).collect()
}

fn found(words: &str) -> Arc<Found> {
    Arc::new(Found {
        words: words.into(),
        people: people()[2..5].to_vec(),
    })
}

fn checking(step: CheckStep) -> View {
    let mut view = view();
    view.safety.checking = Some(Checking {
        with: people()[2].clone(),
        own: false,
        step,
    });
    view
}

/// A chat with as many lines as nobody reads.
pub fn long(n: usize) -> View {
    let mut view = view();
    let open = Arc::make_mut(view.open.as_mut().unwrap());
    let some: Vec<_> = open
        .lines
        .iter()
        .filter(|row| matches!(&row.what, What::Message(_)))
        .cloned()
        .collect();
    let lines = (0..n).map(|i| {
        let mut row = some[i % some.len()].clone();
        row.id = format!("l{i}").as_str().into();
        if let What::Message(message) = &mut row.what {
            Arc::make_mut(message).at += 1000 * i as u64;
            Arc::make_mut(message).reply = None;
        }
        row
    });
    open.lines = Arc::new(lines.collect());
    open.older = Older::More;
    view
}

fn call(screen: bool) -> Calls {
    let surface = |shade| {
        let surface = NativeSurface::new();
        let mut bytes = rune::native_surface::synthetic(640, 360, shade);
        bytes.color = rune::native_surface::ColorInfo::default();
        let _ = surface.push_bytes(bytes, 1);
        Some(surface)
    };
    let mut shows = vec![
        Shows::Camera(surface(120)),
        Shows::Camera(None),
        Shows::Voice,
        Shows::WaitingForKey,
    ];
    let mut tiles: Vec<_> = people()
        .into_iter()
        .zip(shows.drain(..))
        .enumerate()
        .map(|(i, (person, shows))| Tile {
            id: person.id.0.clone(),
            mine: i == 0,
            muted: i == 2,
            speaking: i == 1,
            person,
            shows,
        })
        .collect();
    if screen {
        let shared = Tile {
            id: "screen".into(),
            speaking: false,
            shows: Shows::Screen(surface(40)),
            ..tiles[1].clone()
        };
        tiles.push(shared);
    }
    let current = Current {
        chat: made_up::view().open.unwrap().id.clone(),
        title: "Summer house".into(),
        tiles,
        muted: false,
        camera: true,
        sharing: false,
        note: None,
    };
    Calls {
        current: Some(current),
        ringing: None,
    }
}

/// A red house on a green hill, as a PNG without compression.
fn house(w: usize, h: usize) -> Vec<u8> {
    let mut raw = Vec::with_capacity(h * (1 + w * 3));
    for y in 0..h {
        raw.push(0);
        for x in 0..w {
            let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
            let hill = 0.78 - 0.12 * (u * 3.0).sin();
            let roof = v > 0.28 && v < 0.46 && (u - 0.5).abs() < (v - 0.24) * 1.3;
            let wall = (0.46..0.80).contains(&v) && (u - 0.5).abs() < 0.23;
            let window =
                (0.54..0.65).contains(&v) && ((u - 0.4).abs() < 0.045 || (u - 0.6).abs() < 0.045);
            raw.extend(match () {
                _ if roof => [62, 60, 66],
                _ if window => [240, 236, 214],
                _ if wall => [168, 52, 44],
                _ if v > hill => [98, 132, 84],
                _ => [(150.0 + v * 90.0) as u8, (184.0 + v * 50.0) as u8, 226],
            });
        }
    }
    let mut packed = vec![0x78, 0x01];
    let last = raw.len().div_ceil(65535) - 1;
    for (i, block) in raw.chunks(65535).enumerate() {
        let n = block.len() as u16;
        packed.push((i == last) as u8);
        packed.extend(n.to_le_bytes());
        packed.extend((!n).to_le_bytes());
        packed.extend(block);
    }
    let (a, b) = raw.iter().fold((1u32, 0u32), |(a, b), byte| {
        let a = (a + *byte as u32) % 65521;
        (a, (a + b) % 65521)
    });
    packed.extend((b << 16 | a).to_be_bytes());

    let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut part = |kind: &[u8; 4], bytes: &[u8]| {
        let body = [kind, bytes].concat();
        let sum = !body.iter().fold(!0u32, |sum, byte| {
            (0..8).fold(sum ^ *byte as u32, |c, _| {
                if c & 1 == 1 {
                    c >> 1 ^ 0xEDB8_8320
                } else {
                    c >> 1
                }
            })
        });
        png.extend((bytes.len() as u32).to_be_bytes());
        png.extend(body);
        png.extend(sum.to_be_bytes());
    };
    let size = [
        &(w as u32).to_be_bytes()[..],
        &(h as u32).to_be_bytes(),
        &[8, 2, 0, 0, 0],
    ]
    .concat();
    part(b"IHDR", &size);
    part(b"IDAT", &packed);
    part(b"IEND", &[]);
    png
}
