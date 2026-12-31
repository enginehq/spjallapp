//! Messages that are marked, and sending one on.

use std::sync::Arc;

use rune::{El, ScrollSpec, Tx, col, el, row};
use rune_kit::{ButtonVariant, ControlSize, TextInput};
use spjallapp_model::{Ask, Chat, ChatId, Hit, LineId, OpenChat, Standing};

use crate::icons;
use crate::list;
use crate::style::Look;
use crate::view::Edges;
use crate::window::{Sheet, Window};

/// Of one chat, or of all of them.
pub fn starred(s: &Window, look: &Look, chat: Option<&ChatId>, wide: f32, over: &mut Vec<El>) {
    let w = look.w;
    let hits: Vec<_> =
        s.view.starred.iter().filter(|hit| chat.is_none_or(|chat| hit.chat == *chat)).collect();
    let body = if hits.is_empty() {
        col()
            .w_full()
            .items_center()
            .py(36.0)
            .gap(4.0)
            .child(look.strong(w.no_starred))
            .child(look.quiet(w.no_starred_help).wrap().align(rune::Align::Center))
    } else {
        let rows = hits.into_iter().map(|hit| {
            let to = hit.clone();
            list::message(s, look, hit, "")
                .on_press(move |s: &mut Window, tx: &mut Tx| s.to_message(&to, tx))
        });
        col().w_full().role("listbox").label(w.starred).focus_group().children(rows)
    };
    look.sheet("starred-sheet", w.starred, wide.min(460.0), Some(Window::back))
        .page()
        .child(body)
        .build(&look.k, over);
}

/// What somebody pinned for everybody, above the lines. Pressing it goes there and shows the next.
pub fn pinned(s: &Window, look: &Look, open: &OpenChat, edges: Edges) -> Option<El> {
    let (k, w, c) = (&look.k, look.w, &look.k.c);
    let count = open.pins.len();
    let hit = open.pins.get(s.pin % count.max(1))?.clone();
    let title = match count {
        1 => w.pinned_message.to_string(),
        n => format!("{} {}/{n}", w.pinned_message, s.pin % n + 1),
    };
    let from = if hit.mine { w.you } else { &*hit.from };
    let words = format!("{from}: {}", hit.text.replace('\n', " "));
    Some(
        row()
            .key("pinned")
            .role("button")
            .label(format!("{title}. {words}"))
            .focusable(true)
            .press_on_return()
            .w_full()
            .pl(18.0 + edges.left)
            .pr(18.0 + edges.right)
            .py(7.0)
            .gap(10.0)
            .items_center()
            .fill(c.bg_deep)
            .hover(c.hover)
            .press(c.pressed)
            .border_sides([0.0, 0.0, 1.0, 0.0], c.border_muted)
            .on_press(move |s: &mut Window, tx: &mut Tx| {
                s.pin = (s.pin + 1) % count;
                s.pick_message(&hit, tx);
            })
            .child(look.icon(&icons::PIN, k.text_size(18.0), c.text_accent).a11y_hidden())
            .child(
                col()
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .child(look.small(title).font(k.ty.small_medium).color(c.text_accent))
                    .child(look.small(words).truncate()),
            ),
    )
}

/// The chats something can be sent to.
fn places(s: &Window) -> impl Iterator<Item = &Chat> {
    let words = s.form.find.text.trim().to_lowercase();
    s.view
        .chats
        .iter()
        .filter(|chat| chat.standing == Standing::In && chat.encrypted)
        .filter(|chat| !s.is_blocked_chat(&chat.id))
        .filter(move |chat| chat.name.to_lowercase().contains(&words))
}

pub fn forward(
    s: &Window,
    look: &Look,
    line: &LineId,
    wide: f32,
    list: Option<f32>,
    over: &mut Vec<El>,
) {
    let (k, w, c) = (&look.k, look.w, &look.k.c);
    let find = TextInput::new(&s.form.find)
        .label(w.find_chat)
        .placeholder(w.find_chat)
        .leading_icon(&icons::SEARCH)
        .on_edit(|s: &mut Window| &mut s.form.find)
        .build(k)
        .key("find-place")
        .w_full();
    let mut rows = places(s)
        .take(100)
        .map(|chat| {
            let on = s.form.chats.contains(&chat.id);
            let id = chat.id.clone();
            let line = row()
                .key(format!("to {}", chat.id))
                .role("option")
                .label(&*chat.name)
                .a11y_selected(on)
                .focusable(true)
                .press_on_return()
                .w_full()
                .h(52.0)
                .px(8.0)
                .gap(10.0)
                .items_center()
                .radius(k.radius.md)
                .hover(c.hover)
                .press(c.pressed)
                .on_press(move |s: &mut Window| s.toggle_chat(&id))
                .child(look.face(s, &chat.name, chat.picture.as_ref(), 34.0))
                .child(look.body(&*chat.name).truncate().grow(1.0).shrink());
            line.children(on.then(|| look.icon(&icons::CHECK, 20.0, c.text_accent)))
        })
        .peekable();
    let found = col().key("places").w_full();
    let found = match list {
        Some(height) => found.h(height).scroll(ScrollSpec::default()),
        None => found,
    };
    let found = if rows.peek().is_none() {
        found.items_center().child(look.quiet(w.nothing_found).pt(28.0))
    } else {
        found.child(col().w_full().role("listbox").label(w.chats).focus_group().children(rows))
    };
    let line = line.clone();
    let send = look
        .primary(w.forward)
        .disabled(s.form.chats.is_empty())
        .on_press(move |s: &mut Window| {
            let to = std::mem::take(&mut s.form.chats);
            s.ask_here(Ask::Forward { line: line.clone(), to });
            s.hide();
        })
        .build(k)
        .key("yes");
    look.sheet("forward-sheet", w.forward_to, wide.min(420.0), Some(Window::hide))
        .page()
        .child(col().w_full().gap(10.0).child(find).child(found))
        .buttons([send])
        .build(k, over);
}

/// What was sent in the open chat, sorted.
pub fn shared(s: &Window, look: &Look, wide: f32, over: &mut Vec<El>) {
    use spjallapp_model::Older;
    let (k, w) = (&look.k, look.w);
    let open = s.open().map(|open| &open.id);
    let shared = s.view.shared.as_ref().filter(|shared| Some(&shared.chat) == open);
    let tabs = rune_kit::SegmentedControl::new(&[w.photos, w.files, w.links], Some(s.form.tab))
        .label(w.shared)
        .segment_key(0, "tab-photos")
        .segment_key(1, "tab-files")
        .segment_key(2, "tab-links")
        .on_pick(|s: &mut Window, i, _| s.form.tab = i)
        .build(k)
        .key("tabs");
    let width = wide.min(520.0);
    let inside = width - 2.0 * if look.phone { crate::panel::SIDE } else { 24.0 };
    let mut body = col().w_full().gap(12.0).child(tabs);
    let Some(shared) = shared else {
        let wait = rune_kit::Spinner::new().size(20.0).build(k);
        return look
            .sheet("shared-sheet", w.shared, width, Some(Window::back))
            .page()
            .child(body.child(col().w_full().items_center().py(28.0).child(wait)))
            .build(k, over);
    };
    let empty = |words: &str| col().w_full().items_center().py(28.0).child(look.quiet(words));
    body = body.child(match s.form.tab {
        0 if shared.pictures.is_empty() => empty(w.no_photos),
        1 if shared.files.is_empty() => empty(w.no_files),
        2 if shared.links.is_empty() => empty(w.no_links),
        0 => photos(s, look, shared, inside),
        1 => files(s, look, shared),
        _ => links(look, shared),
    });
    body = body.children(match shared.older {
        Older::Beginning => None,
        Older::Loading => Some(
            col()
                .w_full()
                .items_center()
                .py(10.0)
                .child(rune_kit::Spinner::new().size(18.0).build(k)),
        ),
        Older::More => Some(
            el().w_full().justify_center().child(
                look.button(w.older)
                    .variant(ButtonVariant::GhostMuted)
                    .on_press(|s: &mut Window| s.ask_here(Ask::Shared { more: true }))
                    .build(k)
                    .key("more-shared"),
            ),
        ),
    });
    look.sheet("shared-sheet", w.shared, width, Some(Window::back))
        .page()
        .child(body)
        .build(k, over);
}

fn photos(s: &Window, look: &Look, shared: &spjallapp_model::Shared, width: f32) -> El {
    use spjallapp_model::Body;
    const GAP: f32 = 4.0;
    let across = if width > 420.0 { 4 } else { 3 };
    let size = ((width - GAP * (across - 1) as f32) / across as f32).floor();
    let c = &look.k.c;
    let tiles = shared.pictures.iter().filter_map(|sent| {
        let tile = el()
            .key(sent.message.to_string())
            .role("button")
            .focusable(true)
            .press_on_return()
            .size(size, size)
            .radius(look.k.radius.sm)
            .clip_rounded(look.k.radius.sm)
            .fill(look.bubble(false))
            .center()
            .hover(c.hover);
        let when = look.now.at(sent.at, look.w);
        match &sent.body {
            Body::Picture(file) => {
                let sheet = Sheet::Picture { media: file.media.clone(), name: file.name.clone() };
                let tile = tile
                    .label(format!("{}, {}, {when}", look.w.picture, sent.from))
                    .on_press(move |s: &mut Window| s.show(sheet.clone()));
                Some(match s.pictures.shown(&file.media) {
                    Some(image) => tile.pixels_fit(image.pixels(), rune::SurfaceFit::Fill),
                    None => tile.child(look.icon(&icons::PICTURE, 24.0, c.icon_faint)),
                })
            }
            Body::Video(file) => {
                let playing = file.clone();
                let tile = tile
                    .label(format!("{}, {}, {when}", look.w.video, sent.from))
                    .child(look.icon(&icons::PLAY, 26.0, c.icon_muted))
                    .children(file.millis.map(|long| {
                        let words = look.small(crate::time::length(long));
                        words.pin(None, None, Some(6.0), Some(4.0))
                    }));
                Some(tile.on_press(move |s: &mut Window| s.play(&playing, true)))
            }
            _ => None,
        }
    });
    let mut rows = col().w_full().gap(GAP);
    let tiles: Vec<_> = tiles.collect();
    let mut tiles = tiles.into_iter();
    loop {
        let some: Vec<_> = tiles.by_ref().take(across).collect();
        if some.is_empty() {
            return rows;
        }
        rows = rows.child(row().gap(GAP).children(some));
    }
}

/// Who sent it and when, as a line below something.
fn from(look: &Look, from: &str, at: spjallapp_model::Millis) -> String {
    format!("{from} · {}", look.now.at(at, look.w))
}

fn files(s: &Window, look: &Look, shared: &spjallapp_model::Shared) -> El {
    use spjallapp_model::Body;
    let (k, w, c) = (&look.k, look.w, &look.k.c);
    let rows = shared.files.iter().filter_map(|sent| {
        let (file, sound) = match &sent.body {
            Body::Sound(file) => (file, true),
            Body::File(file) => (file, false),
            _ => return None,
        };
        let sign = if sound {
            crate::player::button(s, look, file, false)
        } else {
            let size = if look.touch { 44.0 } else { 38.0 };
            el().size(size, size).center().child(look.icon(&icons::FILE, 22.0, c.icon_muted))
        };
        let said = from(look, &sent.from, sent.at);
        let mut facts = Vec::new();
        facts.extend(file.millis.map(crate::time::length));
        facts.extend(file.bytes.map(|n| w.bytes(n)));
        facts.push(said);
        let (media, name) = (file.media.clone(), file.name.clone());
        let save = look
            .icon_button(&icons::SAVE, w.save_as)
            .control_size(ControlSize::Small)
            .on_press(move |s: &mut Window, tx: &mut Tx| s.save_file(&media, &name, tx))
            .build(k)
            .key("save");
        Some(
            look.row()
                .key(sent.message.to_string())
                .role("listitem")
                .child(sign)
                .child(
                    col()
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .child(
                            look.body(if sound { w.sound } else { &file.name }).truncate_middle(),
                        )
                        .child(look.small(facts.join(" · ")).truncate()),
                )
                .child(save),
        )
    });
    look.group(rows).role("list").label(w.files)
}

fn links(look: &Look, shared: &spjallapp_model::Shared) -> El {
    let (k, w, c) = (&look.k, look.w, &look.k.c);
    let rows = shared.links.iter().enumerate().map(|(i, sent)| {
        let to = sent.link.clone();
        let hit = Hit {
            chat: shared.chat.clone(),
            message: sent.message.clone(),
            from: sent.from.clone(),
            mine: false,
            at: sent.at,
            text: Arc::default(),
        };
        let short = sent.link.trim_start_matches("https://").trim_start_matches("http://");
        look.row()
            .key(format!("link {i}"))
            .role("link")
            .label(&*sent.link)
            .focusable(true)
            .press_on_return()
            .hover(c.hover)
            .press(c.pressed)
            .on_press(move |s: &mut Window, tx: &mut Tx| s.follow(&to, tx))
            .child(look.icon(&icons::LINK, k.text_size(20.0), c.icon_muted).a11y_hidden())
            .child(
                col()
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .child(look.body(short).color(c.text_accent).truncate())
                    .child(look.small(from(look, &sent.from, sent.at)).truncate()),
            )
            .child(
                look.icon_button(&icons::FORWARD, w.show_in_chat)
                    .control_size(ControlSize::Small)
                    .on_press(move |s: &mut Window, tx: &mut Tx| s.to_message(&hit, tx))
                    .build(k)
                    .key("show"),
            )
    });
    look.group(rows).role("list").label(w.links)
}

impl Window {
    /// Goes to a message from what stands over the window.
    pub(crate) fn to_message(&mut self, hit: &Hit, tx: &mut Tx) {
        self.over_nothing();
        self.pick_message(hit, tx);
    }

    /// The chat with somebody I do not want to hear from.
    pub(crate) fn is_blocked_chat(&self, chat: &ChatId) -> bool {
        let known = self.view.chats.iter().find(|one| one.id == *chat);
        known.and_then(|chat| chat.with.as_ref()).is_some_and(|who| self.has_blocked(who))
    }
}
