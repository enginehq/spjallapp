//! How everything looks: colours, sizes and the few shapes that views share.

use std::rc::Rc;

use rune::{Color, Cx, El, Icon, TextStyle, col, el, icon, oklch, row, text};
use rune_kit::{
    Button, ButtonMetrics, ButtonSkin, ButtonVariant, BySize, FieldMetrics, IconButton,
    IconButtonMetrics, IconButtonVariant, Kit, KitCx, KitEnv, KitTheme, PaletteFocus, PaletteSeed,
    Radius, TextAreaMetrics,
};
use spjallapp_model::Person;

use crate::icons;
use crate::panel::Panel;
use crate::theme::{Ground, Theme};
use crate::time::Now;
use crate::window::Window;
use crate::words::{WORDS, Words};

/// The height of a pane's top bar, which is also the window's titlebar.
pub const TOP: f32 = 56.0;
/// Narrower than this, the list and the chat take turns.
pub const NARROW: f32 = 640.0;
/// From this width the details stand beside the chat instead of over it.
pub const ROOMY: f32 = 1000.0;
pub const LIST: f32 = 304.0;
pub const DETAILS: f32 = 304.0;
/// The room at the sides of a row in a group.
const ROW: f32 = 14.0;
/// Also on pictures, which have something dark under it.
pub const READ_ON_DARK: u32 = 0x6CC4FF;

/// The kit in the colours that were chosen. `as_phone` is as on a phone, whatever this is.
pub fn theme(chosen: Theme, as_phone: bool) -> KitTheme {
    let theme = KitTheme::new(move |env| {
        let mut env = *env;
        // Rune says how the system is, also when the app was told to be otherwise.
        env.dark = chosen.dark(env.dark);
        env.touch_controls |= as_phone;
        kit(&env, chosen)
    });
    if as_phone { theme.with_touch_controls(true) } else { theme }
}

fn kit(env: &KitEnv, chosen: Theme) -> Kit {
    let c = Color::srgb;
    // Cool basalt greys and one colour, that of a bilberry unless another was chosen.
    let (bg, fg) = if env.dark { (c(0x1A1F21), c(0xE9EDEC)) } else { (c(0xFAFBFA), c(0x1A2123)) };
    let (accent, on_accent) = chosen.dye.accent(env.dark);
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
    // The kit's knob is in the colour of the text when it is on, which is dark in the light theme.
    k.c.knob = Color::WHITE;
    k.c.knob_on = Color::WHITE;
    k.c.danger.fg = if env.dark { c(0xFF9C8A) } else { c(0xA92A14) };
    k.c.danger.icon = k.c.danger.fg;
    k.c.warning.fg = if env.dark { c(0xEBC177) } else { c(0x7A5200) };
    k.c.warning.icon = k.c.warning.fg;
    k.c.warning.bg = if env.dark { c(0x33290F) } else { c(0xFBF0D6) };
    let touch = env.touch_controls;
    // A phone is held closer than a screen stands, but its letters are read in passing.
    let (ui, line, small, small_line) =
        if touch { (16.0, 22.0, 13.0, 18.0) } else { (14.0, 20.0, 12.0, 16.0) };
    k.radius = if touch {
        Radius { xs: 4.0, sm: 6.0, md: 12.0, lg: 14.0, xl: 22.0 }
    } else {
        Radius { xs: 4.0, sm: 6.0, md: 9.0, lg: 12.0, xl: 16.0 }
    };
    k.ty.ui = TextStyle::new(ui, 400.0).lh(line);
    k.ty.ui_medium = TextStyle::new(ui, 550.0).lh(line);
    k.ty.ui_compact = TextStyle::new(ui, 400.0).lh(line);
    k.ty.small = TextStyle::new(small, 400.0).lh(small_line);
    k.ty.small_medium = TextStyle::new(small, 550.0).lh(small_line);

    // Letters that are large already need not grow as much to be as large as asked for.
    let scale = if touch && env.text_scale > 1.0 {
        1.0 + (env.text_scale - 1.0) * 0.6
    } else {
        env.text_scale
    };
    // Fingers need 44 points; a mouse does not. What grows is the line in it, and not the room
    // around that.
    let around = |room: f32| line + room / scale.max(1.0);
    let tall = if touch { around(26.0) } else { 34.0 };
    let short = if touch { around(18.0) } else { 30.0 };
    let button =
        |height: f32| ButtonMetrics { height, padding_x: 14.0, radius: k.radius.md, icon: 20.0 };
    k.metrics.button = Some(BySize {
        mini: ButtonMetrics { padding_x: 10.0, ..button(if touch { short } else { 26.0 }) },
        small: ButtonMetrics { padding_x: 12.0, ..button(short) },
        regular: button(tall),
        large: button(if touch { around(30.0) } else { 40.0 }),
        extra_large: button(if touch { around(30.0) } else { 48.0 }),
    });
    let square = |size| IconButtonMetrics { size, radius: k.radius.md, icon: 20.0 };
    k.metrics.icon_button = Some(BySize {
        mini: IconButtonMetrics { icon: 16.0, ..square(24.0) },
        small: IconButtonMetrics { icon: 18.0, ..square(if touch { 40.0 } else { 28.0 }) },
        regular: square(if touch { 44.0 } else { 34.0 }),
        large: square(if touch { 48.0 } else { 40.0 }),
        extra_large: square(48.0),
    });
    k.metrics.field = Some(FieldMetrics {
        height: if touch { tall } else { 38.0 },
        padding_x: if touch { 14.0 } else { 12.0 },
        ..FieldMetrics::kit(&k)
    });
    k.metrics.text_area =
        Some(TextAreaMetrics { style: k.ty.ui, padding: if touch { 12.0 } else { 7.0 } });
    k = k.with_fill_fields(true);
    if env.increased_contrast {
        k = k.increased_contrast();
    }
    if scale != 1.0 {
        k = k.with_text_scale(scale);
    }
    k.legible_text()
}

/// What every view needs besides the state, read once per drawing.
pub struct Look {
    pub k: Rc<Kit>,
    pub w: &'static Words,
    pub theme: Theme,
    pub now: Now,
    pub touch: bool,
    /// Fingers, and no room for one thing beside another.
    pub phone: bool,
    /// The height of a pane's top bar: [`TOP`], or more where fingers are and letters are large.
    pub top: f32,
    /// What the system needs at the top and at the bottom, where the keyboard may be.
    pub high: f32,
    pub low: f32,
    pub window: (f32, f32),
    /// Nothing is to move.
    pub calm: bool,
}

impl Look {
    pub fn new(cx: &Cx<Window>, theme: Theme, [high, _, low, _]: [f32; 4]) -> Self {
        let k = cx.kit();
        let (touch, window) = (k.touch_controls(), cx.window_size());
        // Two lines of letters, and room around them. A titlebar is as high as the window says.
        let top = if touch { TOP.max(k.text_size(40.0) + 16.0) } else { TOP };
        Self {
            k,
            w: &WORDS,
            theme,
            now: Now { at: cx.unix_ms().max(0) as u64, day_clock: cx.uses_24_hour_time() },
            touch,
            phone: touch && window.0 < NARROW,
            top,
            high,
            low: low.max(cx.keyboard_inset()),
            window,
            calm: cx.is_reduced_motion(),
        }
    }

    /// Whether letters are so large that something has to make room for them.
    pub fn big(&self) -> bool {
        self.touch && self.k.ty.ui.size > 18.5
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
        let size = self.k.text_size(if self.touch { 18.0 } else { 16.0 });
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
        let Theme { dye, ground, .. } = self.theme;
        if mine { dye.bubble(self.k.dark) } else { ground.bubble(self.k.dark) }
    }

    /// What is behind the messages.
    pub fn ground(&self) -> Color {
        self.theme.ground.color(self.k.dark)
    }

    /// What is picked out from others in a list.
    pub fn picked(&self) -> Color {
        self.theme.dye.bubble(self.k.dark)
    }

    /// The ground of things that belong together.
    pub fn grouped(&self) -> Color {
        Ground::Plain.bubble(self.k.dark)
    }

    /// The ticks of what everybody has read. Not the pink of the bubble that they are on.
    pub fn read(&self) -> Color {
        Color::srgb(if self.k.dark { READ_ON_DARK } else { 0x0B63C5 })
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

    /// To put a file somewhere: a computer asks where, a phone what is to be done with it.
    pub fn save(&self) -> &'static str {
        if self.touch { self.w.save } else { self.w.save_as }
    }

    pub fn button(&self, label: &str) -> Button {
        Button::new(label).press_on_return(true)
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
        picture: Option<&spjallapp_model::MediaId>,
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
    ) -> Panel<'_> {
        Panel::new(self, key, title, width, close)
    }

    /// Rows that belong together, on one ground with lines between them.
    pub fn group(&self, rows: impl IntoIterator<Item = El>) -> El {
        let mut group = col()
            .w_full()
            .radius(self.k.radius.lg)
            .clip_rounded(self.k.radius.lg)
            .fill(self.grouped());
        for (i, row) in rows.into_iter().enumerate() {
            if i > 0 {
                group = group.child(el().w_full().pl(ROW).child(self.line()));
            }
            group = group.child(row);
        }
        group
    }

    /// A row of a group that leads somewhere.
    pub fn leads(
        &self,
        i: &'static Icon,
        label: &str,
        bad: bool,
        to: impl Fn(&mut Window) + 'static,
    ) -> El {
        self.leads_and_says(i, label, bad, None, to)
    }

    /// The same with something at its end.
    pub fn leads_and_says(
        &self,
        i: &'static Icon,
        label: &str,
        bad: bool,
        says: Option<El>,
        to: impl Fn(&mut Window) + 'static,
    ) -> El {
        let c = &self.k.c;
        let (ink, tint) =
            if bad { (c.danger.fg, c.danger.icon) } else { (c.text_base, c.icon_muted) };
        let row = self
            .row()
            .role("button")
            .label(label)
            .focusable(true)
            .press_on_return()
            .hover(c.hover)
            .press(c.pressed)
            .on_press(to)
            .child(self.icon(i, self.k.text_size(20.0), tint).a11y_hidden())
            .child(self.body(label).color(ink).wrap().grow(1.0).shrink().min_w(0.0))
            .children(says);
        if bad {
            return row;
        }
        row.child(self.icon(&icons::FORWARD, self.k.text_size(16.0), c.icon_faint).a11y_hidden())
    }

    /// A row of a group that is one of several ways, with a mark on the one that it is.
    pub fn choice(
        &self,
        i: &'static Icon,
        label: &str,
        on: bool,
        to: impl Fn(&mut Window) + 'static,
    ) -> El {
        let c = &self.k.c;
        self.row()
            .role("option")
            .label(label)
            .a11y_selected(on)
            .focusable(true)
            .press_on_return()
            .hover(c.hover)
            .press(c.pressed)
            .on_press(to)
            .child(self.icon(i, self.k.text_size(20.0), c.icon_muted).a11y_hidden())
            .child(self.body(label).wrap().grow(1.0).shrink().min_w(0.0))
            .children(on.then(|| {
                self.icon(&icons::CHECK, self.k.text_size(20.0), c.text_accent).a11y_hidden()
            }))
    }

    /// A row of a group with something to turn on and off.
    pub fn switch(
        &self,
        key: &'static str,
        label: &'static str,
        help: Option<&str>,
        on: bool,
        to: impl Fn(&mut Window) + 'static,
    ) -> El {
        let words = col()
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .gap(2.0)
            .a11y_hidden()
            .child(self.body(label).wrap())
            .children(help.map(|help| self.small(help).wrap()));
        self.row()
            .child(words)
            .child(rune_kit::Switch::new(on).on_toggle(to).build(&self.k).label(label).key(key))
    }

    pub fn row(&self) -> El {
        row()
            .w_full()
            .min_h(if self.touch { 52.0 } else { 44.0 })
            .px(ROW)
            .py(10.0)
            .gap(12.0)
            .items_center()
    }

    /// For what cannot be taken back, where it is not what is meant to be pressed.
    pub fn quiet_danger(&self, label: &str) -> Button {
        let c = self.k.c.danger;
        self.button(label)
            .variant(ButtonVariant::Ghost)
            .skin_with(move |skin| skin.ink(c.fg).icon(c.icon))
    }

    /// The buttons at the end of a dialog, with what is meant to be pressed last. Under a thumb they
    /// are as wide as there is room, and that one is on top.
    pub fn buttons(&self, buttons: impl IntoIterator<Item = El>) -> El {
        if self.phone {
            let mut all: Vec<_> = buttons.into_iter().map(|button| button.w_full()).collect();
            all.reverse();
            return col().key("buttons").w_full().pt(20.0).gap(8.0).children(all);
        }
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
            .child(icon(i, self.k.text_size(18.0)).color(c.icon).mt(1.0).a11y_hidden())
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
    use crate::theme::Dye;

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
            let same = Dye::ALL.into_iter().zip(Ground::ALL);
            let grounds = Ground::ALL.into_iter().map(|ground| (Dye::Bilberry, ground));
            for (dye, ground) in same.chain(grounds) {
                can_be_read(dark, Theme { dye, ground, ..Theme::default() });
            }
        }
    }

    fn can_be_read(dark: bool, theme: Theme) {
        let look = Look {
            k: Rc::new(kit(&KitEnv::new(dark), theme)),
            w: &WORDS,
            theme,
            now: Now { at: 0, day_clock: true },
            touch: false,
            phone: false,
            top: TOP,
            high: 0.0,
            low: 0.0,
            window: (1080.0, 760.0),
            calm: false,
        };
        let c = &look.k.c;
        let of = format!("dark {dark}, {theme:?}");
        assert!(look.k.text_short_of_floor().is_empty(), "{of}");
        let grounds = [look.ground(), look.bubble(true), look.bubble(false), look.grouped()];
        for (i, under) in grounds.into_iter().chain([c.bg_base, c.bg_deep, c.layer_01]).enumerate()
        {
            assert!(c.text_base.contrast(under) > 9.0, "{i}, {of}");
            for (name, ink) in [
                ("muted", c.text_muted),
                ("accent", c.text_accent),
                ("danger", c.danger.fg),
                ("read", look.read()),
            ] {
                let there = ink.contrast(under);
                assert!(there > 4.5, "{name} on {i} is {there}, {of}");
            }
            for id in 0..12 {
                assert!(look.name_color(&format!("@{id}:x")).contrast(under) > 4.5, "{of}");
            }
        }
        assert!(c.text_contrast.contrast(c.bg_contrast) > 4.5, "{of}");
    }

    #[test]
    fn the_choice_goes_before_the_system() {
        use rune::ColorScheme::{Dark, Light, System};
        for system in [false, true] {
            for (scheme, dark) in [(System, system), (Light, false), (Dark, true)] {
                let theme = theme(Theme { scheme, ..Theme::default() }, false);
                assert_eq!(theme.kit(&KitEnv::new(system)).dark, dark);
            }
        }
    }
}
