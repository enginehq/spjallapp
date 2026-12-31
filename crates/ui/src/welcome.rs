//! What the system lets the app use, and a way to allow it. It comes by itself once somebody has
//! signed in, can be put away with nothing allowed, and is in the settings after that.

use rune::{Color, El, col, el, row};
use rune_kit::ControlSize;

use crate::icons;
use crate::style::Look;
use crate::window::Window;

/// Something the system asks the person about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Need {
    Microphone,
    Camera,
    Notices,
    /// There is nothing to allow where the system has them choose each time.
    Screen,
    /// Going on while the app is closed and the phone sleeps.
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum May {
    Yes,
    /// The system asks when we do.
    Unasked,
    /// It does not ask again: only its settings help.
    No,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AllowAsk {
    /// See how it is now. [`Window::set_needs`] follows.
    Look,
    /// Have the system ask.
    Allow(Need),
    /// Open the system's settings where this is.
    Settings(Need),
    /// They have seen it, whatever they allowed.
    Seen,
}

pub fn view(s: &Window, look: &Look, wide: f32, over: &mut Vec<El>) {
    let (k, w) = (&look.k, look.w);
    let all = s.needs.iter().all(|(_, may)| *may == May::Yes);
    let rows = s.needs.iter().map(|(need, may)| line(look, *need, *may));
    let go = look.primary(w.go_on).on_press(|s: &mut Window| s.back()).build(k).key("go-on");
    look.sheet("welcome", w.welcome, wide.min(460.0), Some(Window::back))
        .child(
            col()
                .w_full()
                .gap(16.0)
                .child(look.quiet(if all { w.all_allowed } else { w.welcome_help }).wrap())
                .child(look.group(rows).role("list")),
        )
        .buttons([go])
        .build(k, over);
}

fn line(look: &Look, need: Need, may: May) -> El {
    let (k, w) = (&look.k, look.w);
    let (key, icon, title, help) = match need {
        Need::Microphone => ("need-microphone", &icons::MIC, w.microphone, w.need_microphone),
        Need::Camera => ("need-camera", &icons::CAMERA, w.camera, w.need_camera),
        Need::Notices => ("need-notices", &icons::BELL, w.notifications, w.need_notices),
        Need::Screen => ("need-screen", &icons::SCREEN, w.screen_sharing, w.need_screen),
        Need::Closed => ("need-closed", &icons::MOON, w.while_closed, w.need_closed),
    };
    let what = match may {
        May::Yes => {
            // The one thing here that is meant to be seen from afar.
            let green = Color::srgb(if k.dark { 0x6FCF97 } else { 0x1F7A45 });
            let round = el().size(26.0, 26.0).radius(13.0).center().fill(green.alpha(0.16));
            round.role("image").label(w.allowed).child(look.icon(&icons::CHECK, 18.0, green))
        }
        May::Unasked => look
            .button(w.allow)
            .control_size(ControlSize::Small)
            .on_press(move |s: &mut Window| s.ask_allow(AllowAsk::Allow(need)))
            .build(k)
            .key(format!("{key}-allow")),
        May::No => look
            .button(w.open_settings)
            .control_size(ControlSize::Small)
            .on_press(move |s: &mut Window| s.ask_allow(AllowAsk::Settings(need)))
            .build(k)
            .key(format!("{key}-settings")),
    };
    let help = if may == May::No { w.not_allowed } else { help };
    let about = col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(2.0)
        .child(look.body(title))
        .child(look.small(help).wrap());
    // The longest of them takes the room of the words on a phone.
    let (under, beside) =
        if look.phone && may == May::No { (Some(what), None) } else { (None, Some(what)) };
    look.row()
        .key(key)
        .role("listitem")
        .child(look.icon(icon, k.text_size(22.0), k.c.icon_muted).a11y_hidden())
        .child(about.children(under.map(|button| row().pt(6.0).child(button))))
        .children(beside)
}
