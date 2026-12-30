//! What stands over the window: a dialog in the middle of it, and on a phone a sheet that comes up
//! from the bottom, where the thumb is, or a page of its own.

use rune::{Anim, El, ScrollSpec, Transition, col, el, row};
use rune_kit::{ControlSize, Dialog, Kit, headless};

use crate::icons;
use crate::style::Look;
use crate::window::Window;

/// The room at the sides on a phone.
pub const SIDE: f32 = 16.0;

pub struct Panel<'a> {
    look: &'a Look,
    key: String,
    title: String,
    width: f32,
    close: Option<fn(&mut Window)>,
    outside: bool,
    role: &'static str,
    page: bool,
    back: Option<fn(&mut Window)>,
    body: Vec<El>,
    buttons: Option<El>,
}

impl<'a> Panel<'a> {
    pub fn new(
        look: &'a Look,
        key: &str,
        title: &str,
        width: f32,
        close: Option<fn(&mut Window)>,
    ) -> Self {
        Self {
            look,
            key: key.into(),
            title: title.into(),
            width,
            close,
            outside: close.is_some(),
            role: "dialog",
            page: false,
            back: None,
            body: Vec::new(),
            buttons: None,
        }
    }

    pub fn child(mut self, child: El) -> Self {
        self.body.push(child);
        self
    }

    /// See [`Look::buttons`]. One of them closes it.
    pub fn buttons(mut self, buttons: impl IntoIterator<Item = El>) -> Self {
        self.buttons = Some(self.look.buttons(buttons));
        self
    }

    pub fn role(mut self, role: &'static str) -> Self {
        self.role = role;
        self
    }

    pub fn click_outside(mut self, closes: bool) -> Self {
        self.outside = closes;
        self
    }

    /// On a phone, the whole screen: for what is stayed in, or has a list.
    pub fn page(mut self) -> Self {
        self.page = true;
        self
    }

    /// It was opened from another page, and leads back to it. It comes from the side.
    pub fn back(mut self, back: fn(&mut Window)) -> Self {
        self.back = Some(back);
        self
    }

    pub fn build(self, k: &Kit, over: &mut Vec<El>) {
        if self.look.phone { self.on_phone(k, over) } else { self.in_middle(k, over) }
    }

    fn title(&self) -> El {
        self.look.title(&*self.title).wrap().grow(1.0).shrink().role("heading").level(2)
    }

    fn in_middle(self, k: &Kit, over: &mut Vec<El>) {
        let back = self.back.map(|back| {
            let button = self.look.icon_button(&icons::BACK, self.look.w.back);
            let button = button.control_size(ControlSize::Small).on_press(back);
            button.build(k).key("page-back")
        });
        let mut top = row().w_full().min_h(34.0).pb(12.0).gap(8.0).items_center();
        top = top.children(back).child(self.title());
        let mut dialog = Dialog::new(self.key, self.title)
            .open(true)
            .width(self.width)
            .fit()
            .header(false)
            .body_padded(true)
            // A small window has no room for all of it.
            .body_scrollable(true)
            .role(self.role)
            .click_outside(self.outside);
        if let Some(close) = self.close {
            let button = self.look.icon_button(&icons::CLOSE, self.look.w.close);
            let button = button.control_size(ControlSize::Small).on_press(close);
            top = top.child(button.build(k).key("sheet-close"));
            dialog = dialog.on_close(self.back.unwrap_or(close));
        }
        let all = self.body.into_iter().chain(self.buttons);
        all.fold(dialog.child(top), Dialog::child).build(k, over);
    }

    fn on_phone(self, k: &Kit, over: &mut Vec<El>) {
        let (look, c) = (self.look, &k.c);
        let (width, height) = look.window;
        let title = self.title();
        let sideways = self.back.is_some();
        let leaves = self.back.or(self.close);
        let closes = |icon, label: &str, close: fn(&mut Window)| {
            let key = if sideways { "page-back" } else { "sheet-close" };
            look.icon_button(icon, label).on_press(close).build(k).key(key)
        };
        let (top, room) = if self.page {
            let top = row()
                .w_full()
                .h(look.top + look.high)
                .pt(look.high)
                .pl(6.0)
                .pr(SIDE)
                .gap(6.0)
                .items_center()
                .children(leaves.map(|close| closes(&icons::BACK, look.w.back, close)))
                .child(title);
            (top, col().h(height))
        } else {
            // Whoever can press a button that closes it needs no other.
            let close = self.close.filter(|_| self.buttons.is_none());
            let top = row()
                .w_full()
                .min_h(k.text_size(28.0))
                .pl(SIDE)
                .pr(if close.is_some() { 6.0 } else { SIDE })
                .pt(if close.is_some() { 10.0 } else { 22.0 })
                .pb(8.0)
                .gap(8.0)
                .items_center()
                .child(title)
                .children(close.map(|close| closes(&icons::CLOSE, look.w.close, close)));
            let round = [k.radius.xl, k.radius.xl, 0.0, 0.0];
            (top, col().max_h(height - look.high - 12.0).corners(round).clip_corners(round))
        };
        // A sheet is as tall as what is in it. On a page the buttons stay, over the keyboard, and what
        // is above them scrolls.
        let (within, foot) = if self.page { (None, self.buttons) } else { (self.buttons, None) };
        let low = look.low.max(8.0) + 12.0;
        let foot = foot.map(|buttons| col().w_full().px(SIDE).pb(low).child(buttons));
        let body =
            col().key("body").w_full().min_h(0.0).shrink().scroll(ScrollSpec::default()).child(
                col()
                    .w_full()
                    .px(SIDE)
                    .pt(4.0)
                    .pb(if foot.is_some() { 0.0 } else { low })
                    .children(self.body)
                    .children(within),
            );
        let body = if self.page { body.grow(1.0) } else { body };
        let quick = if look.calm { Anim::INSTANT } else { k.motion.disclosure.into() };
        let panel = room
            .w_full()
            .min_h(0.0)
            .shrink()
            .fill(if self.page { c.bg_base } else { c.layer_01 })
            .child(top)
            .child(body)
            .children(foot)
            .transition(match (look.calm, sideways) {
                (true, _) => Transition::offset(0.0, 0.0),
                (false, true) => Transition::offset(width, 0.0),
                (false, false) => Transition::offset(0.0, height),
            })
            .transition_motion(quick, quick);
        let mut dialog = headless::Dialog::new(self.key)
            .open(true)
            .label(self.title)
            .role(self.role)
            .click_outside(self.outside)
            .scrim(el().fill(rune::Color::BLACK.alpha(0.5)))
            .layer_box(col().justify_end())
            .content(panel);
        if let Some(close) = leaves {
            dialog = dialog.on_close(close);
        }
        dialog.build(over);
    }
}
