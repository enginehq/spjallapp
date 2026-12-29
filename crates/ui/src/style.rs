//! How everything looks: colours, sizes and the few shapes that views share.

use std::rc::Rc;

use rune::{Color, Cx, El, Icon, TextEdit, TextStyle, Tx, col, el, icon, oklch, row, text};
use rune_kit::{
    Button, ButtonMetrics, ButtonSkin, ButtonVariant, BySize, ControlSize, Dialog, FieldMetrics,
    IconButton, IconButtonMetrics, IconButtonVariant, Kit, KitCx, KitEnv, KitTheme, PaletteFocus,
    PaletteSeed, Radius, TextAreaMetrics,
};
use spjalla_model::Person;

use crate::icons;
use crate::time::Now;
use crate::window::Window;
use crate::words::Words;

/// The height of a pane's top bar, which is also the window's titlebar.
pub const TOP: f32 = 56.0;
/// Narrower than this, the list and the chat take turns.
pub const NARROW: f32 = 640.0;
/// From this width the details stand beside the chat instead of over it.
pub const ROOMY: f32 = 1000.0;
pub const LIST: f32 = 304.0;
pub const DETAILS: f32 = 304.0;

pub fn theme() -> KitTheme {
    KitTheme::new(kit)
}

fn kit(env: &KitEnv) -> Kit {
    let c = Color::srgb;
    // Cool basalt greys and one warm colour, that of a bilberry.
    let (bg, fg, accent, on_accent) = if env.dark {
        (c(0x1A1F21), c(0xE9EDEC), c(0xF0A3C5), c(0x2B0F1D))
    } else {
        (c(0xFAFBFA), c(0x1A2123), c(0x8F2F5C), c(0xFFFFFF))
    };
    let mut k = Kit::from_palette_focus(PaletteSeed { bg, fg, accent }, PaletteFocus::Accent);
    let (side, raised, button, muted, faint) = if env.dark {
        (c(0x14181A), c(0x23292C), c(0x2E3539), c(0xA3AEB0), c(0x87939A))
    } else {
        (c(0xEDF0EF), c(0xFFFFFF), c(0xE6EAE9), c(0x556064), c(0x6B7679))
    };
    k.c.bg_deep = side;
    k.c.layer_01 = raised;
    k.c.surface_raised = raised;
    k.c.bg_button_neutral = button;
    k.c.text_muted = muted;
    k.c.icon_muted = muted;
    k.c.text_faint = faint;
    k.c.bg_contrast = accent;
    k.c.bg_icon_button_contrast = accent;
    k.c.text_contrast = on_accent;
    k.c.icon_contrast = on_accent;
    k.c.submit_fg = on_accent;
    k.c.submit_icon = on_accent;
    k.c.danger.fg = if env.dark { c(0xFF9C8A) } else { c(0xA92A14) };
    k.c.danger.icon = k.c.danger.fg;
    k.c.warning.fg = if env.dark { c(0xEBC177) } else { c(0x7A5200) };
    k.c.warning.icon = k.c.warning.fg;
    k.c.warning.bg = if env.dark { c(0x33290F) } else { c(0xFBF0D6) };
    k.radius = Radius { xs: 4.0, sm: 6.0, md: 9.0, lg: 12.0, xl: 16.0 };
    k.ty.ui = TextStyle::new(14.0, 400.0).lh(20.0);
    k.ty.ui_medium = TextStyle::new(14.0, 550.0).lh(20.0);
    k.ty.ui_compact = TextStyle::new(14.0, 400.0).lh(20.0);
    k.ty.small = TextStyle::new(12.0, 400.0).lh(16.0);
    k.ty.small_medium = TextStyle::new(12.0, 550.0).lh(16.0);

    // Fingers need 44 points; a mouse does not.
    let touch = env.touch_controls;
    let tall = if touch { 44.0 } else { 34.0 };
    let button =
        |height: f32| ButtonMetrics { height, padding_x: 14.0, radius: k.radius.md, icon: 20.0 };
    k.metrics.button = Some(BySize {
        mini: ButtonMetrics { padding_x: 10.0, ..button(if touch { 40.0 } else { 26.0 }) },
        small: ButtonMetrics { padding_x: 12.0, ..button(if touch { 40.0 } else { 30.0 }) },
        regular: button(tall),
        large: button(if touch { 48.0 } else { 40.0 }),
        extra_large: button(48.0),
    });
    let square = |size| IconButtonMetrics { size, radius: k.radius.md, icon: 20.0 };
    k.metrics.icon_button = Some(BySize {
        mini: IconButtonMetrics { icon: 16.0, ..square(24.0) },
        small: IconButtonMetrics { icon: 18.0, ..square(if touch { 40.0 } else { 28.0 }) },
        regular: square(tall),
        large: square(if touch { 48.0 } else { 40.0 }),
        extra_large: square(48.0),
    });
    k.metrics.field = Some(FieldMetrics {
        // The letters grow in it, and the room around them need not as much.
        height: if touch { 26.0 + 20.0 / env.text_scale.max(1.0) } else { 38.0 },
        padding_x: 12.0,
        ..FieldMetrics::kit(&k)
    });
    k.metrics.text_area =
        Some(TextAreaMetrics { style: k.ty.ui, padding: if touch { 12.0 } else { 7.0 } });
    k = k.with_fill_fields(true);
    if env.increased_contrast {
        k = k.increased_contrast();
    }
    if env.text_scale != 1.0 {
        k = k.with_text_scale(env.text_scale);
    }
    k.legible_text()
}

/// What every view needs besides the state, read once per drawing.
pub struct Look {
    pub k: Rc<Kit>,
    pub w: &'static Words,
    pub now: Now,
    pub touch: bool,
    /// The height of a pane's top bar: [`TOP`], or more where fingers are and letters are large.
    pub top: f32,
}

impl Look {
    pub fn new(cx: &Cx<Window>, w: &'static Words) -> Self {
        let (k, touch) = (cx.kit(), cx.touch_controls());
        // Two lines of letters, and room around them. A titlebar is as high as the window says.
        let top = if touch { TOP.max(k.text_size(36.0) + 20.0) } else { TOP };
        Self {
            k,
            w,
            now: Now { at: cx.unix_ms().max(0) as u64, day_clock: cx.uses_24_hour_time() },
            touch,
            top,
        }
    }

    /// Whether letters are so large that something has to make room for them.
    pub fn big(&self) -> bool {
        self.touch && self.k.text_scale() > 1.3
    }

    pub fn body(&self, s: impl Into<String>) -> El {
        text(s.into()).font(self.k.ty.ui).color(self.k.c.text_base)
    }

    pub fn strong(&self, s: impl Into<String>) -> El {
        text(s.into()).font(self.k.ty.ui_medium).color(self.k.c.text_base)
    }

    pub fn quiet(&self, s: impl Into<String>) -> El {
        text(s.into()).font(self.k.ty.ui).color(self.k.c.text_muted)
    }

    pub fn small(&self, s: impl Into<String>) -> El {
        text(s.into()).font(self.k.ty.small).color(self.k.c.text_muted)
    }

    pub fn title(&self, s: impl Into<String>) -> El {
        let size = self.k.text_size(16.0);
        text(s.into()).font(TextStyle::new(size, 650.0).lh(size * 1.35)).color(self.k.c.text_base)
    }

    pub fn section(&self, s: impl Into<String>) -> El {
        text(s.into())
            .font(self.k.ty.small_medium)
            .color(self.k.c.text_muted)
            .role("heading")
            .level(3)
    }

    /// The bubble of somebody else's message, and of mine.
    pub fn bubble(&self, mine: bool) -> Color {
        let c = Color::srgb;
        match (self.k.dark, mine) {
            (true, false) => c(0x282F32),
            (true, true) => c(0x4B2B3D),
            (false, false) => c(0xE9EDEC),
            (false, true) => c(0xF5E1EA),
        }
    }

    pub fn icon(&self, i: &'static Icon, size: f32, color: Color) -> El {
        icon(i, size).color(color)
    }

    pub fn icon_button(&self, i: &'static Icon, label: &str) -> IconButton {
        IconButton::new(i)
            .variant(IconButtonVariant::GhostMuted)
            .label(label)
            .help(label)
            .press_on_return(true)
    }

    pub fn button(&self, label: &str) -> Button {
        Button::new(label).press_on_return(true)
    }

    /// For the end of a field that is mostly pasted into. With fingers the system offers to paste
    /// only after a long hold, and an empty field gives no hint of it. Gone once there is text.
    pub fn paste(&self, edit: &TextEdit, to: fn(&mut Window) -> &mut TextEdit) -> Option<El> {
        (self.touch && edit.text.is_empty()).then(|| {
            self.button(self.w.paste)
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(move |_: &mut Window, tx: &mut Tx| {
                    tx.read_clipboard(move |s: &mut Window, content, _| {
                        *to(s) = TextEdit::new(content.text().trim());
                    });
                })
                .build(&self.k)
                .key("paste")
        })
    }

    pub fn primary(&self, label: &str) -> Button {
        self.button(label).variant(ButtonVariant::Contrast).skin_with(|skin| skin.sheen(None))
    }

    /// For what cannot be taken back.
    pub fn danger(&self, label: &str) -> Button {
        let k = &self.k;
        let (fill, ink) = if k.dark {
            (Color::srgb(0xFF9C8A), Color::srgb(0x34100A))
        } else {
            (Color::srgb(0xA92A14), Color::WHITE)
        };
        let skin = ButtonSkin::for_variant(k, ButtonVariant::Contrast);
        self.button(label).skin(skin.sheen(None).fill(fill).ink(ink).icon(ink))
    }

    pub fn line(&self) -> El {
        el().w_full().h(1.0).fill(self.k.c.border_muted).a11y_hidden()
    }

    /// A round picture of somebody, or their initials on a colour of their own.
    pub fn face(
        &self,
        s: &Window,
        name: &str,
        picture: Option<&spjalla_model::MediaId>,
        size: f32,
    ) -> El {
        let round = el().size(size, size).radius(size / 2.0).a11y_hidden();
        if let Some(image) = picture.and_then(|p| s.pictures.shown(p)) {
            return round.pixels_fit(image.pixels(), rune::SurfaceFit::Fill);
        }
        let hue = hue(name);
        let (fill, ink) = if self.k.dark {
            (oklch(0.40, 0.055, hue), oklch(0.90, 0.045, hue))
        } else {
            (oklch(0.86, 0.055, hue), oklch(0.36, 0.075, hue))
        };
        let letters = TextStyle::new(size * 0.38, 600.0);
        round.fill(fill).center().child(text(initials(name)).font(letters).color(ink))
    }

    pub fn person(&self, s: &Window, p: &Person, size: f32) -> El {
        self.face(s, &p.name, p.picture.as_ref(), size)
    }

    /// The colour of somebody's name, the hue of their initials.
    pub fn name_color(&self, name: &str) -> Color {
        if self.k.dark { oklch(0.82, 0.07, hue(name)) } else { oklch(0.42, 0.09, hue(name)) }
    }

    /// Something that stands over the window, with its name on top. Without a way to close, it has
    /// to be answered.
    pub fn sheet(
        &self,
        key: &str,
        title: &str,
        width: f32,
        close: Option<fn(&mut Window)>,
    ) -> Dialog {
        let mut top = row()
            .w_full()
            .min_h(34.0)
            .pb(12.0)
            .gap(8.0)
            .items_center()
            .child(self.title(title).wrap().grow(1.0).shrink().role("heading").level(2));
        let mut sheet = Dialog::new(key, title)
            .open(true)
            .width(width)
            .fit()
            .header(false)
            .body_padded(true)
            // A small window has no room for all of it.
            .body_scrollable(true)
            .click_outside(close.is_some());
        if let Some(close) = close {
            let button =
                self.icon_button(&icons::CLOSE, self.w.close).control_size(ControlSize::Small);
            top = top.child(button.on_press(close).build(&self.k).key("sheet-close"));
            sheet = sheet.on_close(close);
        }
        sheet.child(top)
    }

    /// For what cannot be taken back, where it is not what is meant to be pressed.
    pub fn quiet_danger(&self, label: &str) -> Button {
        let c = self.k.c.danger;
        self.button(label)
            .variant(ButtonVariant::Ghost)
            .skin_with(move |skin| skin.ink(c.fg).icon(c.icon))
    }

    /// A row of buttons at the end of a dialog.
    pub fn buttons(&self, buttons: impl IntoIterator<Item = El>) -> El {
        row().key("buttons").w_full().pt(20.0).gap(8.0).justify_end().flex_wrap().children(buttons)
    }

    pub fn note(&self, i: &'static Icon, words: impl Into<String>, bad: bool) -> El {
        self.note_with(i, words, bad, None)
    }

    /// A note with something to do about it.
    pub fn note_with(
        &self,
        i: &'static Icon,
        words: impl Into<String>,
        bad: bool,
        under: Option<El>,
    ) -> El {
        let c = if bad { self.k.c.danger } else { self.k.c.warning };
        row()
            .w_full()
            .px(12.0)
            .py(10.0)
            .gap(10.0)
            .items_start()
            .radius(self.k.radius.md)
            .fill(c.bg)
            .child(icon(i, 18.0).color(c.icon).mt(1.0).a11y_hidden())
            .child(
                col()
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .gap(8.0)
                    .child(self.body(words).color(c.fg).wrap())
                    .children(under),
            )
    }

    pub fn labelled(&self, label: &str, field: El) -> El {
        col().w_full().gap(6.0).child(self.section(label).a11y_hidden()).child(field)
    }
}

/// Twelve hues that can be told apart, picked by the name, so that somebody looks the same in the
/// list and in every chat.
fn hue(name: &str) -> f32 {
    let sum = name.bytes().fold(5381u32, |sum, b| sum.wrapping_mul(33) ^ b as u32);
    (sum % 12) as f32 * 30.0 + 15.0
}

fn initials(name: &str) -> String {
    let mut words = name.split_whitespace().filter_map(|w| w.chars().find(|c| c.is_alphanumeric()));
    let first = words.next();
    let last = words.next_back();
    first.into_iter().chain(last).flat_map(char::to_uppercase).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initials_come_from_the_first_and_last_word() {
        assert_eq!(initials("Summer house"), "SH");
        assert_eq!(initials("bjorn"), "B");
        assert_eq!(initials("Jón Már Ólafsson"), "JÓ");
        assert_eq!(initials("…"), "");
    }

    #[test]
    fn text_can_be_read_on_what_it_stands_on() {
        for dark in [false, true] {
            let look = Look {
                k: Rc::new(kit(&KitEnv::new(dark))),
                w: crate::words::Lang::En.words(),
                now: Now { at: 0, day_clock: true },
                touch: false,
                top: TOP,
            };
            let c = &look.k.c;
            assert!(look.k.text_short_of_floor().is_empty());
            for under in [look.bubble(true), look.bubble(false), c.bg_base, c.bg_deep, c.layer_01] {
                assert!(c.text_base.contrast(under) > 10.0);
                assert!(c.text_muted.contrast(under) > 4.5, "muted, dark {dark}");
                assert!(c.text_accent.contrast(under) > 4.5, "accent, dark {dark}");
                assert!(c.danger.fg.contrast(under) > 4.5, "danger, dark {dark}");
                for id in 0..12 {
                    assert!(look.name_color(&format!("@{id}:x")).contrast(under) > 4.5);
                }
            }
            assert!(c.text_contrast.contrast(c.bg_contrast) > 4.5);
        }
    }
}
