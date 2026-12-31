//! One line in a chat, and what can be done with it.

use rune::{
    Anim, Color, Cursor, Drag, El, Haptic, ImpactStrength, Live, Phase, PointerEvent, PointerKind,
    PointerPress, SurfaceFit, TextStyle, Tx, col, el, row, text,
};
use rune_kit::markdown::Dialect;
use rune_kit::{
    ButtonVariant, ControlSize, Markdown, MarkdownStyle, Menu, MenuItem, Progress, Spinner,
};
use spjallapp_model::*;

use crate::emoji::{often, react_button};
use crate::style::{Look, READ_ON_DARK};
use crate::window::{EmojiFor, LineMenu, Sheet, Window, written};
use crate::{album, icons, past, player, time};

/// Messages of one person stand together while no more than this lies between them.
const TOGETHER: Millis = 5 * 60 * 1000;
const FACE: f32 = 32.0;
const SIDE: f32 = 18.0;
/// How wide the tick is, and how much of a line it takes. Both grow with the text.
const TICK: f32 = 24.0;
const TICK_LINE: f32 = 18.0;
/// Three small buttons.
const TOOLS: f32 = 76.0;
const IPHONE: bool = cfg!(target_os = "ios");

pub fn view(
    s: &Window,
    look: &Look,
    open: &OpenChat,
    i: usize,
    width: f32,
    (left, right): (f32, f32),
) -> El {
    let line = &open.lines[i];
    let new = s.new_at.as_ref() == Some(&line.id);
    let mark = new.then(|| divider(look, look.w.new.into(), true).key("new").pl(left + 20.0));
    let one = one(s, look, open, i, width, (left, right), new).key("one");
    col().w_full().children(mark.map(|mark| mark.pr(right + 20.0))).child(one)
}

fn one(
    s: &Window,
    look: &Look,
    open: &OpenChat,
    i: usize,
    width: f32,
    (left, right): (f32, f32),
    new: bool,
) -> El {
    let line = &open.lines[i];
    let lit = s.flash.as_ref().is_some_and(|(id, _)| *id == line.id);
    let place = el().w_full().pl(left).pr(right).fill(if lit {
        look.k.c.bg_accent.alpha(0.13)
    } else {
        Color::TRANSPARENT
    });
    let width = width - left - right;
    place.child(match &line.what {
        What::Day(at) => divider(look, look.now.day(*at, look.w), false),
        What::Event { at, text } => {
            row().w_full().px(24.0).py(6.0).justify_center().child(
                look.small(&**text).wrap().align(rune::Align::Center).help(look.now.clock(*at)),
            )
        }
        // Many of them say the same: they are one line, where the last of them is.
        What::Call(call) => past::line(s, look, call, open.kind == Kind::Group),
        What::Message(_) if same_lock(open, i, i + 1).is_some() => el(),
        What::Message(_)
            if let Some(why) = i.checked_sub(1).and_then(|b| same_lock(open, i, b)) =>
        {
            let before = (0..i).rev().take_while(|b| same_lock(open, i, *b).is_some()).count();
            locked(look, before + 1, why)
        }
        What::Message(m) => {
            let near = |other: Option<&Row>| match other.map(|row| &row.what) {
                // Whose that was is not said there.
                Some(What::Message(o)) if matches!(o.body, Body::Locked(_)) => false,
                Some(What::Message(o)) => o.from.id == m.from.id && o.at.abs_diff(m.at) < TOGETHER,
                _ => false,
            };
            let first = new || i == 0 || !near(open.lines.get(i - 1));
            Shown { s, look, open, id: &line.id, m, first, width }.view()
        }
    })
}

/// Why both of these lines are locked, if it is the same.
fn same_lock(open: &OpenChat, a: usize, b: usize) -> Option<&str> {
    let why = |i: usize| match &open.lines.get(i)?.what {
        What::Message(m) => match &m.body {
            Body::Locked(why) => Some(&**why),
            _ => None,
        },
        _ => None,
    };
    why(a).filter(|a| why(b) == Some(a))
}

fn locked(look: &Look, n: usize, why: &str) -> El {
    let title = row()
        .gap(6.0)
        .items_center()
        .child(look.icon(&icons::LOCK, 16.0, look.k.c.icon_muted).a11y_hidden())
        .child(look.strong(look.w.locked(n)));
    col()
        .key("locked")
        .w_full()
        .px(24.0)
        .py(12.0)
        .gap(2.0)
        .items_center()
        .child(title)
        .child(look.small(why).wrap().align(rune::Align::Center))
}

fn divider(look: &Look, words: String, new: bool) -> El {
    let c = &look.k.c;
    let (ink, rule) =
        if new { (c.text_accent, c.bg_accent.alpha(0.45)) } else { (c.text_muted, c.border_muted) };
    let rule = || el().grow(1.0).h(1.0).fill(rule).a11y_hidden();
    row()
        .role("separator")
        .label(words.clone())
        .w_full()
        .px(20.0)
        .pt(18.0)
        .pb(8.0)
        .gap(12.0)
        .items_center()
        .child(rule())
        .child(look.small(words).font(look.k.ty.small_medium).color(ink))
        .child(rule())
}

struct Shown<'a> {
    s: &'a Window,
    look: &'a Look,
    open: &'a OpenChat,
    id: &'a LineId,
    m: &'a Message,
    /// The first of those that stand together.
    first: bool,
    width: f32,
}

impl Shown<'_> {
    fn view(&self) -> El {
        let (look, m) = (self.look, self.m);
        let group = self.open.kind == Kind::Group && !m.mine;
        let gutter = if group { FACE + 10.0 } else { 0.0 };
        // The buttons beside it, for a mouse.
        let tools = if look.touch { 0.0 } else { TOOLS + 4.0 };
        let wide = (self.width - 2.0 * SIDE - gutter - tools.max(36.0)).clamp(120.0, 580.0);

        let mut column = col().max_w(wide + tools).gap(3.0);
        column = if m.mine { column.items_end() } else { column.items_start() };
        if self.first {
            column = column.child(self.header(group));
        }
        column = column.children(self.passed_on());
        // The bubble's own row, so that its buttons can stand beside it.
        let bubble = el().key("bubble").max_w(wide).child(self.body(wide));
        let bubble = match (look.touch, m.mine) {
            (true, _) => bubble,
            (false, true) => {
                row().key("line").gap(4.0).items_center().child(self.tools()).child(bubble)
            }
            (false, false) => {
                row().key("line").gap(4.0).items_center().child(bubble).child(self.tools())
            }
        };
        column = column.child(bubble);
        if !m.reactions.is_empty() {
            column = column.child(self.reactions());
        }
        column = column.children(self.doubt()).children(self.state()).children(self.seen());
        // Anywhere on it, so that a finger does not have to hit the words.
        let (menu, held) = (self.id.clone(), self.id.clone());
        column = column
            .on_secondary_press(move |s: &mut Window, at: PointerPress, _: &mut Tx| {
                s.menu = Some(LineMenu { line: menu.clone(), at: Some((at.x, at.y)) });
            })
            .long_press_pointer_kinds([PointerKind::Touch])
            .on_long_press(move |s: &mut Window, at: PointerEvent, tx: &mut Tx| {
                let at = Some((at.window_x, at.window_y));
                s.menu = Some(LineMenu { line: held.clone(), at });
                tx.haptic(Haptic::Impact(ImpactStrength::Medium));
            });

        let mut line = row()
            .role(if IPHONE { "group" } else { "article" })
            .label(self.spoken())
            .hover_group()
            .w_full()
            .px(SIDE)
            .pt(if self.first { 10.0 } else { 0.0 })
            .pb(3.0);
        if m.mine {
            line = line.justify_end();
        } else if group {
            let face = el().w(gutter).pt(2.0);
            line = line.child(if self.first {
                face.child(look.person(self.s, &m.from, FACE))
            } else {
                face
            });
        }
        let line = line.child(column);
        if look.touch && can_answer(m) { self.pulled(line) } else { line }
    }

    /// A finger that pulls it to the right answers it, as in other apps for chats.
    fn pulled(&self, line: El) -> El {
        let look = self.look;
        let id = self.id.clone();
        let line = match self.s.pull.as_ref().filter(|pull| pull.line == id) {
            Some(pull) => {
                let back = if look.calm { Anim::INSTANT } else { look.k.motion.control.into() };
                let arrow = el()
                    .absolute(14.0, 0.0)
                    .h_full()
                    .center()
                    .a11y_hidden()
                    .live_opacity(&pull.shown)
                    .child(look.icon(&icons::REPLY, 20.0, look.k.c.text_accent));
                let line = line.live_offset(pull.by.smooth_with(back));
                el().w_full().child(arrow).child(line)
            }
            None => el().w_full().child(line),
        };
        line.key("pull")
            .touch_drag_axis(true)
            .claims_drag_axis(true)
            // Not for a mouse, which selects words.
            .drag_threshold(f32::INFINITY)
            .on_drag(move |s: &mut Window, drag: &mut Drag, tx: &mut Tx| {
                if drag.touch() {
                    s.pull(&id, drag, tx);
                }
            })
    }

    fn spoken(&self) -> String {
        let what = crate::window::excerpt(&self.m.body).unwrap_or_default();
        let from = if self.m.mine { self.look.w.you } else { &*self.m.from.name };
        let at = self.look.now.clock(self.m.at);
        // VoiceOver on an iPhone reads what is in it as well, right after this.
        if IPHONE { format!("{from}, {at}") } else { format!("{from}, {at}: {what}") }
    }

    fn header(&self, named: bool) -> El {
        let (look, m) = (self.look, self.m);
        let mut header = row().key("header").px(2.0).gap(8.0).items_baseline().a11y_hidden();
        if named {
            let name = look.strong(&*m.from.name).color(look.name_color(&m.from.name));
            header = header.child(name.truncate().shrink());
        }
        header.child(look.small(look.now.clock(m.at)))
    }

    /// Whoever sent it did not write it.
    fn passed_on(&self) -> Option<El> {
        let look = self.look;
        self.m.forwarded.then(|| {
            row()
                .key("forwarded")
                .px(2.0)
                .gap(4.0)
                .items_center()
                .child(
                    look.icon(&icons::PASS_ON, look.k.text_size(14.0), look.k.c.icon_muted)
                        .a11y_hidden(),
                )
                .child(look.small(look.w.forwarded))
        })
    }

    /// Reply, react and the rest, beside the bubble while the pointer is on the line.
    fn tools(&self) -> El {
        let (look, m) = (self.look, self.m);
        // There as long as something stands beside them.
        let open = match (&self.s.menu, &self.s.emoji) {
            (Some(menu), _) => menu.line == *self.id && menu.at.is_none(),
            (_, Some(EmojiFor::Line(line, None))) => line == self.id,
            _ => false,
        };
        let rest = if open { 1.0 } else { 0.0 };
        let tools = row().key("tools").w(TOOLS).items_center().group_opacity(rest, 1.0);
        let tools = if m.mine { tools.justify_end() } else { tools };
        if !can_answer(m) {
            return tools;
        }
        let small = |icon, label| look.icon_button(icon, label).control_size(ControlSize::Mini);
        let (reply, react, more) = (self.id.clone(), self.id.clone(), self.id.clone());
        let buttons = [
            small(&icons::REPLY, look.w.reply)
                .on_press(move |s: &mut Window| s.start_reply(&reply))
                .build(&look.k)
                .key("reply"),
            small(&icons::SMILE, look.w.react)
                .on_press(move |s: &mut Window| {
                    s.emoji = Some(EmojiFor::Line(react.clone(), None));
                })
                .build(&look.k)
                .key(react_button(self.id)),
            small(&icons::MORE, look.w.more)
                .on_press(move |s: &mut Window| {
                    s.menu = Some(LineMenu { line: more.clone(), at: None });
                })
                .build(&look.k)
                .key(format!("{}-trigger", menu_name(self.id))),
        ];
        tools.children(buttons)
    }

    fn body(&self, wide: f32) -> El {
        let (look, m) = (self.look, self.m);
        let (k, c) = (&look.k, &look.k.c);
        let quote = self.quote();
        let content = match &m.body {
            Body::Text(words) if emoji_alone(words) => {
                let size = k.text_size(34.0);
                let big = text(&**words).font(TextStyle::new(size, 400.0).lh(size * 1.25));
                match quote {
                    None => return self.with_tick(big),
                    Some(_) => self.with_tick(big),
                }
            }
            Body::Text(words) => self.words(words, wide),
            Body::Emote(words) => self.with_tick(
                look.body(format!("{} {words}", m.from.name)).wrap().shrink().color(c.text_muted),
            ),
            Body::Picture(file) => {
                let picture = self.picture(file, wide);
                let Some(words) = &file.caption else {
                    let picture = el().child(picture).children(self.tick(true));
                    return match quote {
                        None => picture,
                        Some(quote) => self.bubble(wide).child(quote).child(picture),
                    };
                };
                col().gap(6.0).child(picture).child(self.words(words, wide))
            }
            Body::Video(file) | Body::Sound(file) | Body::File(file) => {
                let sort = match m.body {
                    Body::Video(_) => Some((look.w.video, true)),
                    Body::Sound(_) => Some((look.w.sound, false)),
                    _ => None,
                };
                let shown = self.file(file, sort, wide);
                match &file.caption {
                    Some(words) => col().gap(6.0).child(shown).child(self.words(words, wide)),
                    None => self.with_tick(shown),
                }
            }
            Body::Album(album) => match self.album(album, wide) {
                Ok(content) => content,
                // Pictures and nothing else stand by themselves.
                Err(bare) => match quote {
                    None => return bare,
                    Some(quote) => return self.bubble(wide).child(quote).child(bare),
                },
            },
            Body::Deleted => self.aside(&icons::BIN, look.w.deleted),
            Body::Locked(why) => self.aside(&icons::LOCK, why),
            Body::Unknown(words) => self.aside(&icons::INFO, words),
        };
        let gone = matches!(m.body, Body::Deleted | Body::Locked(_) | Body::Unknown(_));
        let bubble = self.bubble(wide).children(quote).child(content);
        if gone { bubble.fill(Color::TRANSPARENT).border(1.0, c.border_base) } else { bubble }
    }

    fn bubble(&self, wide: f32) -> El {
        // Paler until it is sent. Not see-through as a whole: that is slow to scroll.
        let pale = matches!(self.m.sent, Sent::Sending(_));
        let fill = self.look.bubble(self.m.mine).alpha(if pale { 0.55 } else { 1.0 });
        col()
            .max_w(wide)
            .px(12.0)
            .py(8.0)
            .gap(6.0)
            .corners(self.corners(self.look.k.radius.lg))
            .fill(fill)
    }

    /// Round, but for the corner that points at who is speaking.
    fn corners(&self, r: f32) -> [f32; 4] {
        match (self.first, self.m.mine) {
            (true, true) => [r, 3.0, r, r],
            (true, false) => [3.0, r, r, r],
            _ => [r; 4],
        }
    }

    fn words(&self, words: &str, wide: f32) -> El {
        let (k, c) = (&self.look.k, &self.look.k.c);
        let style = MarkdownStyle::from_kit(k)
            .body_font(k.ty.ui)
            .link(c.text_accent)
            .paragraph_margin(0.0, 6.0);
        let shown = Markdown::new(words)
            .key("words")
            .style(style)
            .dialect(Dialect::default().hard_breaks(true).html_as_text(true))
            .wrap_anywhere(true)
            // Not with a finger, which opens the menu or pulls instead. They can be copied there.
            .selectable(!self.look.touch)
            .on_link_tx(|s: &mut Window, to, tx| s.follow(to, tx))
            .build(k);
        self.with_tick(shown.max_w(wide - 24.0 - self.tick_room()))
    }

    fn aside(&self, icon: &'static rune::Icon, words: &str) -> El {
        let c = &self.look.k.c;
        row()
            .gap(8.0)
            .items_center()
            .child(self.look.icon(icon, 16.0, c.icon_muted).a11y_hidden())
            .child(self.look.quiet(words).wrap().shrink())
    }

    fn quote(&self) -> Option<El> {
        let quote = self.m.reply.as_ref()?;
        let look = self.look;
        let c = &look.k.c;
        let shown = row()
            .key("quote")
            .label(format!("{}: {}", quote.from, quote.text))
            .shrink()
            .gap(8.0)
            .child(el().w(2.0).h_full().radius(1.0).fill(c.bg_accent))
            .child(
                col()
                    .shrink()
                    .min_w(0.0)
                    .child(look.small(&*quote.from).font(look.k.ty.small_medium).truncate())
                    .child(look.small(&*quote.text).truncate()),
            );
        Some(match quote.line.clone() {
            Some(line) => shown
                .role("button")
                .cursor(Cursor::Pointer)
                .focusable(true)
                .press_on_return()
                .on_press(move |s: &mut Window, tx: &mut Tx| s.jump(&line, tx)),
            None => shown,
        })
    }

    /// Its pictures together, and below them what cannot be shown. An error is one that needs no
    /// bubble.
    fn album(&self, album: &Album, wide: f32) -> Result<El, El> {
        let look = self.look;
        let r = look.k.radius;
        let bare = self.m.reply.is_none() && album.caption.is_none();
        let pictures = album::seen(album).next().is_some().then(|| {
            let corners = if bare { self.corners(r.lg) } else { [r.md; 4] };
            let wide = if bare { wide } else { wide - 24.0 };
            album::grid(self.s, look, self.id, album, wide, corners)
        });
        let others: Vec<_> = (album.all.iter())
            .filter_map(|one| match one {
                Body::Sound(file) => Some(self.file(file, Some((look.w.sound, false)), wide)),
                Body::File(file) => Some(self.file(file, None, wide)),
                _ => None,
            })
            .collect();
        match (pictures, &album.caption) {
            (Some(pictures), None) if others.is_empty() => {
                Err(el().child(pictures).children(self.tick(true)))
            }
            (pictures, words) => {
                let all = col().gap(6.0).children(pictures).children(others);
                Ok(match words {
                    Some(words) => all.child(self.words(words, wide)),
                    None => self.with_tick(all),
                })
            }
        }
    }

    fn picture(&self, file: &File, wide: f32) -> El {
        let (look, s) = (self.look, self.s);
        let k = &look.k;
        // Its size is known before it has come, so that the lines do not move when it does.
        let (w, h) = file.size.filter(|(w, h)| *w > 0 && *h > 0).unwrap_or((4, 3));
        let (w, h) = (w as f32, h as f32);
        let most = (wide.min(420.0), 320.0);
        let scale =
            (most.0 / w).min(most.1 / h).min(if file.size.is_some() { 1.0 } else { f32::MAX });
        let (w, h) = ((w * scale).max(96.0).min(most.0), (h * scale).max(56.0));
        let place = el()
            .key("picture")
            .size(w, h)
            .corners(if self.m.reply.is_none() && file.caption.is_none() {
                self.corners(k.radius.lg)
            } else {
                [k.radius.md; 4]
            })
            .clip_soft(0.0);
        let failed = |why: &str| {
            let media = file.media.clone();
            col()
                .center()
                .gap(6.0)
                .padding(8.0)
                .fill(look.bubble(self.m.mine))
                .size(w, h)
                .child(look.small(why).wrap().align(rune::Align::Center))
                .child(
                    look.button(look.w.again)
                        .variant(ButtonVariant::Ghost)
                        .control_size(ControlSize::Small)
                        .on_press(move |s: &mut Window| s.fetch_again(&media))
                        .build(k)
                        .key("fetch"),
                )
        };
        if let Some(image) = s.pictures.shown(&file.media) {
            let sheet = Sheet::Picture { media: file.media.clone(), name: file.name.clone() };
            return place
                .role("button")
                .label(format!("{}: {}", look.w.picture, file.name))
                .focusable(true)
                .press_on_return()
                .cursor(Cursor::Pointer)
                .pixels_fit(image.pixels(), SurfaceFit::Fill)
                .on_press(move |s: &mut Window| s.show(sheet.clone()));
        }
        match s.view.media.get(&file.media) {
            Some(Media::Failed(why)) => place.child(failed(why)),
            // Also when the file itself was let go of since.
            Some(Media::Ready(_)) | None if s.pictures.broken(&file.media) => {
                place.child(failed(&file.name))
            }
            _ => place
                .role("img")
                .label(format!("{}: {}", look.w.picture, file.name))
                .fill(look.bubble(self.m.mine))
                .center()
                .child(
                    col()
                        .items_center()
                        .gap(8.0)
                        .child(look.icon(&icons::PICTURE, 26.0, k.c.icon_muted))
                        .child(look.small(file.bytes.map(|n| look.w.bytes(n)).unwrap_or_default())),
                ),
        }
    }

    /// Sounds and videos too, with what they are called and whether there is something to see.
    fn file(&self, file: &File, sort: Option<(&str, bool)>, wide: f32) -> El {
        let look = self.look;
        let (k, c) = (&look.k, &look.k.c);
        let sending = matches!(self.m.sent, Sent::Sending(_));
        let playing = self.s.plays(&file.media).filter(|playing| !playing.video);
        let mut facts = Vec::new();
        match player::so_far(self.s, &file.media).filter(|_| playing.is_some()) {
            Some(so_far) => facts.push(so_far),
            None => {
                facts.extend(file.millis.map(time::length));
                facts.extend(file.bytes.map(|n| look.w.bytes(n)));
            }
        }
        let facts = match playing {
            Some(playing) if self.s.is_spoilt(playing) => look.w.cannot_play.into(),
            _ => facts.join(" · "),
        };
        let sign = match sort {
            // Until it is sent there is nothing to fetch.
            Some((_, video)) if !sending => player::button(self.s, look, file, video),
            _ => el()
                .size(38.0, 38.0)
                .center()
                .radius(k.radius.md)
                .fill(c.bg_base.alpha(0.65))
                .a11y_hidden()
                .child(look.icon(
                    if sort.is_some() { &icons::PLAY } else { &icons::FILE },
                    20.0,
                    c.icon_muted,
                )),
        };
        let (media, name) = (file.media.clone(), file.name.clone());
        let whole = (wide - 24.0 - self.tick_room()).min(320.0);
        // What is left beside the two buttons.
        let room = (whole - if look.touch { 108.0 } else { 92.0 }).max(40.0);
        let title = match sort {
            Some((name, _)) => player::progress(self.s, look, k, &file.media, room)
                .filter(|_| playing.is_some())
                .map(|slider| el().h(k.ty.ui.size * 1.4).items_center().child(slider))
                .unwrap_or_else(|| look.body(name).truncate()),
            None => look.body(&*file.name).truncate_middle(),
        };
        let words =
            col().grow(1.0).shrink().min_w(0.0).child(title).child(look.small(facts).wrap());
        let mut shown = row().w(whole).gap(10.0).items_center().child(sign).child(words);
        if !sending && sort.is_none() && self.s.reads(file) {
            // It is saved from there, and from the menu of the message.
            let file = file.clone();
            return shown
                .key(format!("read {}", file.media))
                .role("button")
                .label(format!("{} {}", look.w.open_file, file.name))
                .focusable(true)
                .press_on_return()
                .cursor(rune::Cursor::Pointer)
                .on_press(move |s: &mut Window| s.read(&file));
        }
        if !sending {
            shown = shown.child(
                look.icon_button(&icons::SAVE, look.save())
                    .on_press(move |s: &mut Window, tx: &mut Tx| s.save_file(&media, &name, tx))
                    .build(k)
                    .key("save"),
            );
        }
        shown
    }

    fn reactions(&self) -> El {
        let look = self.look;
        let (k, c) = (&look.k, &look.k.c);
        let chips = self.m.reactions.iter().map(|r| {
            let (line, key) = (self.id.clone(), r.key.to_string());
            let who = look.w.reacted(&r.key, &r.who);
            let chip =
                row()
                    .key(format!("reaction {}", r.key))
                    .role("button")
                    .label(who.clone())
                    .help(who)
                    .focusable(true)
                    .press_on_return()
                    .h(if look.touch { 32.0 } else { 24.0 })
                    .px(8.0)
                    .gap(5.0)
                    .center()
                    .radius(16.0)
                    .hover(c.hover)
                    .press(c.pressed)
                    .on_press(move |s: &mut Window| {
                        s.ask_here(Ask::React { line: line.clone(), key: key.clone() })
                    })
                    .child(look.body(&*r.key))
                    .child(
                        look.small(r.who.len().to_string())
                            .font(k.ty.small_medium)
                            .color(if r.mine { c.text_accent } else { c.text_muted }),
                    );
            if r.mine {
                chip.fill(look.bubble(true)).border(1.0, c.bg_accent.alpha(0.6))
            } else {
                chip.fill(look.bubble(false))
            }
        });
        row().key("reactions").flex_wrap().gap(4.0).children(chips)
    }

    fn doubt(&self) -> Option<El> {
        let why = self.m.doubt.as_ref()?;
        let c = &self.look.k.c;
        Some(
            row()
                .key("doubt")
                .role("note")
                .px(2.0)
                .gap(5.0)
                .items_center()
                .child(self.look.icon(&icons::WARNING, 16.0, c.warning.icon).a11y_hidden())
                .child(self.look.small(&**why).color(c.warning.fg).wrap().shrink()),
        )
    }

    /// Where it is on its way, and that it was changed.
    fn state(&self) -> Option<El> {
        let look = self.look;
        let (k, c, w) = (&look.k, &look.k.c, look.w);
        let line = || row().key("state").role("status").px(2.0).gap(6.0).items_center();
        match &self.m.sent {
            Sent::Yes => {
                let m = self.m;
                let mark = |on: bool, icon, words: &str| {
                    let icon = look.icon(icon, k.text_size(14.0), c.icon_muted);
                    on.then(|| icon.role("img").label(words).help(words))
                };
                (m.edited || m.starred || m.pinned).then(|| {
                    line()
                        .children(mark(m.pinned, &icons::PIN, w.pinned_message))
                        .children(mark(m.starred, &icons::STARRED, w.starred_one))
                        .children(m.edited.then(|| look.small(w.edited)))
                })
            }
            Sent::Sending(None) => {
                Some(line().child(Spinner::new().size(12.0).build(k)).child(look.small(w.sending)))
            }
            Sent::Sending(Some(done)) => {
                Some(
                    line()
                        .child(el().w(120.0).child(
                            Progress::new(Some(*done)).label(w.sending).height(4.0).build(k),
                        ))
                        .child(look.small(format!("{:.0}%", done.clamp(0.0, 1.0) * 100.0))),
                )
            }
            Sent::Failed(why) => {
                let (again, give_up) = (self.id.clone(), self.id.clone());
                let small = |label| {
                    look.button(label).variant(ButtonVariant::Ghost).control_size(ControlSize::Mini)
                };
                // Trying again would do nothing before that, and it goes by itself after it.
                let first = self.s.view.safety.device == Device::Unconfirmed;
                // What stands above the lines says why.
                let words = match first {
                    true => w.not_sent.into(),
                    false => format!("{}. {why}", w.not_sent),
                };
                let again = if first {
                    small(w.confirm)
                        .on_press(|s: &mut Window| s.show(Sheet::Confirm))
                        .build(k)
                        .key("confirm-first")
                } else {
                    small(w.again)
                        .on_press(move |s: &mut Window| s.ask_here(Ask::Again(again.clone())))
                        .build(k)
                        .key("again")
                };
                Some(
                    line()
                        .flex_wrap()
                        .justify_end()
                        .child(look.icon(&icons::WARNING, 16.0, c.danger.icon).a11y_hidden())
                        .child(look.small(words).color(c.danger.fg).wrap().shrink())
                        .child(again)
                        .child(
                            small(w.cancel)
                                .on_press(move |s: &mut Window| {
                                    s.ask_here(Ask::GiveUp(give_up.clone()))
                                })
                                .build(k)
                                .key("give-up"),
                        ),
                )
            }
        }
    }

    /// What the tick takes beside the words, also before there is one, so that nothing moves when
    /// it comes.
    fn tick_room(&self) -> f32 {
        if self.m.mine { self.look.k.text_size(TICK) + 8.0 } else { 0.0 }
    }

    /// The end of the bubble, with the tick after the last line.
    fn with_tick(&self, content: El) -> El {
        if !self.m.mine {
            return content;
        }
        let (wide, high) = (self.look.k.text_size(TICK), self.look.k.text_size(TICK_LINE));
        let place = el().size(wide, high).min_w(wide).children(self.tick(false));
        // The words want all of the width that they are given.
        let content = el().shrink().min_w(0.0).child(content);
        row().gap(8.0).items_end().child(content).child(place)
    }

    /// One when it was sent, two when everybody has it, and in colour when everybody has read it. On a
    /// picture it stands in its corner.
    fn tick(&self, on_picture: bool) -> Option<El> {
        if !self.m.mine || self.m.sent != Sent::Yes {
            return None;
        }
        let (look, c) = (self.look, &self.look.k.c);
        let came = came(self.open, self.m);
        let (icon, words) = match came {
            Came::Sent => (&icons::TICK, look.w.sent),
            Came::Received => (&icons::TICKS, look.w.received),
            Came::Read => (&icons::TICKS, look.w.read),
        };
        let color = match (on_picture, came == Came::Read) {
            (false, true) => look.read(),
            (false, false) => c.text_muted,
            (true, true) => Color::srgb(READ_ON_DARK),
            (true, false) => Color::WHITE,
        };
        let (wide, high) = (look.k.text_size(TICK), look.k.text_size(TICK_LINE));
        let tick = row()
            .key("tick")
            .role("img")
            .label(words)
            .help(sent_and_read(self.s, look, self.m).join("\n"))
            .child(look.icon(icon, wide, color).my((high - wide) / 2.0));
        Some(if on_picture {
            tick.pin(None, None, Some(8.0), Some(8.0))
                .px(6.0)
                .py(2.0)
                .radius(look.k.radius.md)
                .fill(Color::BLACK.alpha(0.55))
        } else {
            tick
        })
    }

    fn seen(&self) -> Option<El> {
        let who = &self.m.seen;
        if who.is_empty() {
            return None;
        }
        // There is only one it can be, and what they wrote since says it already.
        if self.open.kind == Kind::Private {
            let last = self.open.lines.iter().rev().find_map(|row| match &row.what {
                What::Message(m) => Some((&row.id, m.mine)),
                _ => None,
            });
            let at = who[0].at.filter(|_| last == Some((self.id, true)))?;
            let words = format!("{} {}", self.look.w.read, self.look.now.at(at, self.look.w));
            return Some(row().key("seen").role("note").px(2.0).child(self.look.small(words)));
        }
        let words = who.iter().map(|reader| match reader.at {
            Some(at) => format!("{} {}", reader.who.name, self.look.now.at(at, self.look.w)),
            None => reader.who.name.to_string(),
        });
        let words =
            format!("{}\n{}", self.look.w.read_so_far, words.collect::<Vec<_>>().join("\n"));
        // Beside each other, over each other's edges.
        let faces = who.iter().take(6).enumerate().map(|(i, p)| {
            self.look.person(self.s, &p.who, 16.0).ml(if i > 0 { -4.0 } else { 0.0 })
        });
        let more = who.len().saturating_sub(6);
        let more = (more > 0).then(|| self.look.small(format!("+{more}")).ml(4.0));
        Some(
            row()
                .key("seen")
                .role("note")
                .label(words.clone())
                .help(words)
                .px(2.0)
                .pt(1.0)
                .items_center()
                .children(faces)
                .children(more),
        )
    }
}

/// The menu of a message. It opens at the button that is called this and "-trigger".
fn menu_name(line: &LineId) -> String {
    format!("more-{line}")
}

/// How far a message has come with all of the others.
#[derive(Clone, Copy, PartialEq)]
enum Came {
    Sent,
    Received,
    Read,
}

fn came(open: &OpenChat, m: &Message) -> Came {
    let all = |who: &[Person]| {
        let mut others =
            open.members.iter().filter(|one| !one.invited && one.person.id != m.from.id);
        !who.is_empty() && others.all(|one| who.iter().any(|p| p.id == one.person.id))
    };
    match () {
        () if all(&m.read) => Came::Read,
        () if all(&m.received) => Came::Received,
        () => Came::Sent,
    }
}

/// When it was sent, who has read it, and who has it and has not.
fn sent_and_read(s: &Window, look: &Look, m: &Message) -> Vec<String> {
    let w = look.w;
    let mut words = vec![format!("{} {}", w.sent, look.now.at(m.at, w))];
    let Some(open) = s.open() else { return words };
    let names = |who: &[&Person]| {
        let names: Vec<_> = who.iter().map(|who| who.name.clone()).collect();
        names
    };
    let came = came(open, m);
    // When they came further than this, it is not known when they were here.
    let at = m.seen.iter().find_map(|reader| reader.at).filter(|_| open.kind == Kind::Private);
    if !m.read.is_empty() {
        words.push(match (open.kind, at) {
            (Kind::Private, Some(at)) => format!("{} {}", w.read, look.now.at(at, w)),
            (Kind::Private, None) => w.read.into(),
            (Kind::Group, _) if came == Came::Read => w.read_by_all.into(),
            (Kind::Group, _) => w.read_by(&names(&m.read.iter().collect::<Vec<_>>())),
        });
    }
    let unread = m.received.iter().filter(|who| m.read.iter().all(|one| one.id != who.id));
    let unread = names(&unread.collect::<Vec<_>>());
    if !unread.is_empty() {
        words.push(match open.kind {
            Kind::Private => w.received.into(),
            Kind::Group if came == Came::Received && m.read.is_empty() => w.received_by_all.into(),
            Kind::Group => w.received_by(&unread),
        });
    }
    words
}

/// Something that can be answered: it is there, and it is on the server.
fn can_answer(m: &Message) -> bool {
    m.sent == Sent::Yes && !matches!(m.body, Body::Deleted | Body::Locked(_))
}

/// One to three emoji and nothing else are drawn large.
fn emoji_alone(words: &str) -> bool {
    let words = words.trim();
    let joins = |c: char| {
        matches!(c, '\u{200D}' | '\u{FE0F}' | '\u{20E3}' | '\u{1F3FB}'..='\u{1F3FF}' | ' ')
    };
    let picture = |c: char| matches!(c, '\u{2600}'..='\u{27BF}' | '\u{2B00}'..='\u{2BFF}' | '\u{1F000}'..='\u{1FAFF}');
    let mut count = 0;
    let mut joined = false;
    for c in words.chars() {
        if joins(c) {
            joined = c == '\u{200D}';
        } else if picture(c) {
            count += !joined as usize;
            joined = false;
        } else {
            return false;
        }
    }
    (1..=3).contains(&count)
}

/// A message that a finger pulls aside.
pub struct Pull {
    pub line: LineId,
    by: Live<[f32; 2]>,
    /// The arrow behind it.
    shown: Live<f32>,
    /// Far enough to answer it when the finger is lifted.
    far: bool,
}

const FAR: f32 = 56.0;

impl Pull {
    fn new(line: &LineId) -> Self {
        Self { line: line.clone(), by: Live::new([0.0; 2]), shown: Live::new(0.0), far: false }
    }
}

impl Window {
    fn pull(&mut self, line: &LineId, drag: &Drag, tx: &mut Tx) {
        if drag.phase == Phase::Down || self.pull.as_ref().is_none_or(|pull| pull.line != *line) {
            self.pull = Some(Pull::new(line));
        }
        let Some(pull) = &mut self.pull else { return };
        if drag.phase != Phase::Up {
            // Harder to pull the further it is.
            let by = drag.dx.max(0.0);
            let by = by.min(FAR) + (by - FAR).max(0.0) * 0.2;
            let far = by >= FAR;
            if far && !pull.far {
                tx.haptic(Haptic::Impact(ImpactStrength::Medium));
            }
            pull.far = far;
            pull.by.snap([by, 0.0]);
            pull.shown.snap((by / FAR).min(1.0));
            return;
        }
        pull.by.set([0.0; 2]);
        pull.shown.set(0.0);
        if std::mem::take(&mut pull.far) && !drag.cancelled() {
            self.start_reply(line);
            tx.focus("write", false);
        }
    }
}

/// What can be done with a message, where it was pressed.
pub fn menu(s: &Window, look: &Look, over: &mut Vec<El>) {
    let Some(LineMenu { line, at }) = &s.menu else {
        return;
    };
    let Some(m) = s.message(line) else { return };
    let w = look.w;
    let item = |label: &str, icon| MenuItem::new(label).icon(icon);
    let mut menu = Menu::new(menu_name(line))
        .label(w.more)
        .open(true)
        .min_width(190.0)
        .on_close(|s: &mut Window| s.menu = None);
    if let Some((x, y)) = *at {
        menu = menu.at(x, y);
    }
    if can_answer(m) {
        menu = menu.custom(often(look, line, *at)).separator();
    }
    if m.mine && m.sent == Sent::Yes {
        for words in sent_and_read(s, look, m) {
            menu = menu.group_label(words);
        }
    }
    if can_answer(m) {
        let reply = line.clone();
        menu = menu.item(item(w.reply, &icons::REPLY).key("menu-reply").on_select_tx(
            move |s: &mut Window, tx| {
                s.menu = None;
                s.start_reply(&reply);
                tx.focus("write", false);
            },
        ));
    }
    let words = written(&m.body).or_else(|| m.body.caption().map(ToString::to_string));
    if let Some(words) = words {
        menu = menu.item(item(w.copy_text, &icons::COPY).key("menu-copy").on_select_tx(
            move |s: &mut Window, tx| {
                s.menu = None;
                tx.copy(words.clone());
            },
        ));
    }
    if can_answer(m) && !matches!(m.body, Body::Unknown(_)) {
        let line = line.clone();
        menu = menu.item(
            item(w.forward, &icons::PASS_ON)
                .key("menu-forward")
                .on_select(move |s: &mut Window| s.show(Sheet::Forward(line.clone()))),
        );
    }
    if let (Some(open), Some(event)) = (s.open(), m.event.as_ref().filter(|_| can_answer(m))) {
        let (label, icon) = match m.starred {
            true => (w.unstar, &icons::STARRED),
            false => (w.star, &icons::STAR),
        };
        let star = Ask::Star { chat: open.id.clone(), message: event.clone(), on: !m.starred };
        menu = menu.item(item(label, icon).key("menu-star").on_select(move |s: &mut Window| {
            s.menu = None;
            s.ask(star.clone());
        }));
        if open.may.pin {
            let label = if m.pinned { w.unpin } else { w.pin_message };
            let pin = Ask::PinMessage { message: event.clone(), on: !m.pinned };
            menu = menu.item(item(label, &icons::PIN).key("menu-pin").on_select(
                move |s: &mut Window| {
                    s.menu = None;
                    s.ask_here(pin.clone());
                },
            ));
        }
    }
    if m.can_edit && m.sent == Sent::Yes && written(&m.body).is_some() {
        let line = line.clone();
        menu = menu.item(item(w.edit, &icons::PEN).key("menu-edit").on_select_tx(
            move |s: &mut Window, tx| {
                s.menu = None;
                s.start_edit(&line);
                tx.focus("write", false);
            },
        ));
    }
    if let Some(file) = m.body.file() {
        let (media, name) = (file.media.clone(), file.name.clone());
        menu = menu.item(item(look.save(), &icons::SAVE).key("menu-save").on_select_tx(
            move |s: &mut Window, tx| {
                s.menu = None;
                s.save_file(&media, &name, tx);
            },
        ));
    }
    let deletes = m.can_delete && m.body != Body::Deleted;
    let reports = m.event.as_ref().filter(|_| !m.mine && can_answer(m));
    if deletes || reports.is_some() {
        menu = menu.separator();
    }
    if let Some(event) = reports {
        let sheet = Sheet::Report { who: m.from.clone(), message: Some(event.clone()) };
        menu = menu.item(
            item(w.report, &icons::FLAG)
                .key("menu-report")
                .on_select(move |s: &mut Window| s.show(sheet.clone())),
        );
    }
    if deletes {
        let line = line.clone();
        menu = menu.item(item(w.delete, &icons::BIN).danger(true).key("menu-delete").on_select(
            move |s: &mut Window| {
                s.show(Sheet::Delete(line.clone()));
            },
        ));
    }
    menu.build_overlay(&look.k, over);
}

#[cfg(test)]
mod tests {
    use super::emoji_alone;

    #[test]
    fn only_a_few_emoji_are_large() {
        assert!(emoji_alone("🎨"));
        assert!(emoji_alone("👩‍👩‍👧 ❤️"));
        assert!(emoji_alone("👍🏽👍🏽👍🏽"));
        assert!(!emoji_alone("🎨🎨🎨🎨"));
        assert!(!emoji_alone("Red 🎨"));
        assert!(!emoji_alone("12"));
        assert!(!emoji_alone(""));
    }
}
