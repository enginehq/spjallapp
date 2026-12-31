//! My name and picture, how the app looks, and how well my messages are protected.

use std::time::Duration;

use rune::{Color, ColorScheme, El, Icon, ScrollSpec, Tx, col, el, row};
use rune_kit::{Button, ButtonVariant, ControlSize, Dialog, SegmentedControl, TextInput};
use spjallapp_model::{Ask, Backup, Device, Person};

use crate::icons;
use crate::sheets::device_fields;
use crate::style::Look;
use crate::theme::{Dye, Ground, Theme};
use crate::window::{Notices, Part, Sheet, Window};

/// The parts and what is in the chosen one stand beside each other from this width and height on.
const BESIDE: (f32, f32) = (720.0, 480.0);
const NAMES: f32 = 190.0;

pub fn view(s: &Window, look: &Look, me: &Person, width: f32, over: &mut Vec<El>) {
    if fits_beside(look) {
        return beside(s, look, me, over);
    }
    let sheet = |key, title| look.sheet(key, title, width.min(460.0), Some(Window::hide)).page();
    // What is behind a page is there again when it goes. A dialog has the same place for both.
    if look.phone || !s.in_part {
        sheet("settings", look.w.settings).child(all(s, look, me)).build(&look.k, over);
    }
    if s.in_part {
        let mut lists = Vec::new();
        let key = if look.phone { "settings-part" } else { "settings" };
        let name = parts(look).into_iter().find(|(part, ..)| *part == s.part);
        sheet(key, name.map_or("", |(.., name)| name))
            .back(Window::leave_part)
            .child(inside(s, look, me, &mut lists))
            .build(&look.k, over);
        over.append(&mut lists);
    }
}

fn parts(look: &Look) -> [(Part, &'static str, &'static Icon, &'static str); 7] {
    let w = look.w;
    [
        (Part::Account, "part-account", &icons::PERSON, w.account),
        (Part::Privacy, "part-privacy", &icons::SHIELD_CHECK, w.privacy),
        (Part::Notices, "part-notices", &icons::BELL, w.notifications),
        (Part::Chats, "part-chats", &icons::CHAT, w.chats),
        (Part::Calls, "part-calls", &icons::PHONE, w.calls),
        (Part::Devices, "part-devices", &icons::DEVICES, w.my_devices),
        (Part::About, "part-about", &icons::INFO, w.about_app),
    ]
}

/// Who I am, and the other parts by their names.
fn all(s: &Window, look: &Look, me: &Person) -> El {
    let k = &look.k;
    let who = look
        .row()
        .key("part-account")
        .role("button")
        .label(format!("{}: {}", look.w.account, me.name))
        .focusable(true)
        .press_on_return()
        .hover(k.c.hover)
        .press(k.c.pressed)
        .on_press(|s: &mut Window| s.show_part(Part::Account))
        .child(look.person(s, me, 56.0))
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .child(look.title(&*me.name).truncate())
                .child(look.small(&*me.id.0).truncate_middle()),
        )
        .child(look.icon(&icons::FORWARD, k.text_size(16.0), k.c.icon_faint).a11y_hidden());
    let rest = parts(look).into_iter().filter(|(part, ..)| match part {
        Part::Account => false,
        // A phone has its own ways to choose.
        Part::Calls => !look.touch,
        _ => true,
    });
    let rest = rest.map(|(part, key, icon, name)| {
        let says = match part {
            Part::Privacy if s.waits().is_some() => {
                let size = k.text_size(18.0);
                Some(look.icon(&icons::WARNING, size, k.c.warning.icon).a11y_hidden())
            }
            Part::Devices => {
                let count = s.view.safety.devices.len();
                (count > 0).then(|| look.quiet(count.to_string()))
            }
            _ => None,
        };
        let label = match s.waits().filter(|_| part == Part::Privacy) {
            Some(waits) => format!("{name}: {waits}"),
            None => name.into(),
        };
        let to = move |s: &mut Window| s.show_part(part);
        look.leads_and_says(icon, name, false, says, to).label(label).key(key)
    });
    let permissions = look.touch.then(|| permissions(s, look)).flatten();
    col().w_full().gap(24.0).child(look.group([who])).child(look.group(rest.chain(permissions)))
}

/// What is in the part that is open. Lists that stand over the settings come after them.
fn inside(s: &Window, look: &Look, me: &Person, lists: &mut Vec<El>) -> El {
    let inside = col().w_full().gap(24.0);
    match s.part {
        Part::Account => {
            let who = if fits_beside(look) {
                let words = col()
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .child(look.title(&*me.name).truncate())
                    .child(look.small(&*me.id.0).truncate_middle());
                let who = row().w_full().gap(16.0).items_center();
                who.child(look.person(s, me, 72.0)).child(words).child(change_picture(look))
            } else {
                picture(s, look, me)
            };
            inside
                .child(who)
                .child(name(s, look, me))
                .child(look.group([password(look)]))
                .child(look.group([sign_out(look), delete_account(look)]))
        }
        Part::Privacy => {
            let lock = s.lock.system.is_some().then(|| lock(s, look));
            inside
                .child(look.group([reading(s, look), blocked(s, look)]))
                .children(lock)
                .child(part(look, look.w.safety, look.group([device(s, look), backup(s, look)])))
        }
        Part::Notices => inside.child(notices(s, look)),
        Part::Chats => {
            let documents = s.documents.is_there().then(|| look.group([documents(s, look)]));
            inside
                .child(theme(s, look))
                .children(documents)
                .child(look.group([starred(look), archived(s, look)]))
        }
        Part::About => inside.child(about(s, look)),
        Part::Devices => inside.children(devices(s, look)),
        Part::Calls => inside
            .child(device_fields(s, look, lists))
            .children(permissions(s, look).map(|line| look.group([line]))),
    }
}

fn fits_beside(look: &Look) -> bool {
    !look.phone && look.window.0 >= BESIDE.0 && look.window.1 >= BESIDE.1
}

fn beside(s: &Window, look: &Look, me: &Person, over: &mut Vec<El>) {
    let (k, w, c) = (&look.k, look.w, &look.k.c);
    let parts = parts(look);
    let title = parts.iter().find(|(part, ..)| *part == s.part).map_or("", |(.., name)| name);
    let names = parts.map(|(part, key, icon, name)| {
        let on = part == s.part;
        let line = row()
            .key(key)
            .role("tab")
            .label(name)
            .a11y_selected(on)
            .focusable(true)
            .press_on_return()
            .w_full()
            .h(34.0)
            .px(10.0)
            .gap(10.0)
            .items_center()
            .radius(k.radius.md)
            .hover(c.hover)
            .press(c.pressed)
            .on_press(move |s: &mut Window| s.show_part(part))
            .child(
                look.icon(icon, 18.0, if on { c.text_accent } else { c.icon_muted }).a11y_hidden(),
            )
            .child(
                if on { look.strong(name) } else { look.body(name) }.truncate().grow(1.0).shrink(),
            );
        // What it is about is said there.
        let waits = (part == Part::Privacy && s.waits().is_some())
            .then(|| look.icon(&icons::WARNING, 16.0, c.warning.icon).a11y_hidden());
        let line = line.children(waits);
        if on { line.fill(look.picked()) } else { line }
    });
    let names = col()
        .role("tablist")
        .label(w.settings)
        .w(NAMES)
        .h_full()
        .px(10.0)
        .pt(16.0)
        .gap(2.0)
        .fill(c.bg_deep)
        .child(look.title(w.settings).px(10.0).pb(12.0).role("heading").level(2))
        .children(names);

    let mut lists = Vec::new();
    let inside = inside(s, look, me, &mut lists);
    let close = look
        .icon_button(&icons::CLOSE, w.close)
        .control_size(ControlSize::Small)
        .on_press(Window::hide)
        .build(k)
        .key("sheet-close");
    let top = row()
        .w_full()
        .pl(24.0)
        .pr(12.0)
        .pt(12.0)
        .pb(8.0)
        .items_center()
        .child(look.title(title).grow(1.0).shrink().role("heading").level(3))
        .child(close);
    let shown = col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .h_full()
        .child(top)
        // Another part begins at its own top.
        .child(
            col()
                .key(format!("in {title}"))
                .role("tabpanel")
                .label(title)
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec::default())
                .child(inside.px(24.0).pt(8.0).pb(24.0)),
        );
    let high = (look.window.1 - 80.0).min(540.0);
    Dialog::new("settings", w.settings)
        .open(true)
        .width(740.0_f32.min(look.window.0 - 48.0))
        .height(high)
        .header(false)
        .body_padded(false)
        .click_outside(true)
        .on_close(Window::hide)
        .child(row().w_full().h(high).clip_rounded(k.radius.lg).child(names).child(shown))
        .build(k, over);
    over.append(&mut lists);
}

fn picture(s: &Window, look: &Look, me: &Person) -> El {
    col()
        .w_full()
        .items_center()
        .gap(4.0)
        .child(look.person(s, me, if look.phone { 88.0 } else { 72.0 }))
        .child(change_picture(look))
}

fn change_picture(look: &Look) -> El {
    let title = look.w.change_picture;
    look.button(title)
        .variant(ButtonVariant::Ghost)
        .control_size(ControlSize::Small)
        .on_press(move |s: &mut Window, tx: &mut Tx| s.choose_my_picture(title, tx))
        .build(&look.k)
        .key("my-picture")
}

fn name(s: &Window, look: &Look, me: &Person) -> El {
    let (k, w) = (&look.k, look.w);
    let changed = {
        let name = s.form.me.text.trim();
        !name.is_empty() && *name != *me.name
    };
    let call_me = |s: &mut Window| {
        let name = s.form.me.text.trim().to_string();
        if !name.is_empty() {
            s.ask(Ask::CallMe(name));
        }
    };
    let name = TextInput::new(&s.form.me)
        .label(w.your_name)
        .on_edit(|s: &mut Window| &mut s.form.me)
        .on_submit(move |s: &mut Window, _| call_me(s))
        .build(k)
        .key("my-name");
    // Nothing to press until there is something to save.
    let save = changed.then(|| look.primary(w.save).on_press(call_me).build(k).key("save-name"));
    let name = look.labelled(
        w.your_name,
        row().w_full().gap(8.0).child(name.grow(1.0).shrink().min_w(0.0)).children(save),
    );
    // Said beside the picture where there is room for it.
    if fits_beside(look) {
        return name;
    }
    name.child(look.small(&*me.id.0).truncate_middle())
}

/// How the app looks, with a piece of a chat that shows it.
fn theme(s: &Window, look: &Look) -> El {
    let w = look.w;
    let dyes = Dye::ALL.map(|dye| {
        let on = s.theme.dye == dye;
        // The full colour: one bubble is hardly told from the other when they are this small.
        let colors = dye.accent(look.k.dark);
        swatch(look, dye.word(), dye.name(w), colors, on, move |theme| theme.dye = dye)
    });
    let grounds = Ground::ALL.map(|ground| {
        let on = s.theme.ground == ground;
        let colors = (ground.color(look.k.dark), look.k.c.text_base);
        let name = ground.name(w, look.k.dark);
        let key = format!("ground-{}", ground.word());
        swatch(look, &key, name, colors, on, move |theme| theme.ground = ground)
    });
    look.group([
        scheme(s, look),
        preview(look),
        swatches(look, "dyes", w.dye, dyes),
        swatches(look, "grounds", w.ground, grounds),
    ])
}

fn scheme(s: &Window, look: &Look) -> El {
    const ALL: [ColorScheme; 3] = [ColorScheme::System, ColorScheme::Light, ColorScheme::Dark];
    let w = look.w;
    let names = [w.theme_system, w.theme_light, w.theme_dark];
    let choice = SegmentedControl::new(&names, ALL.iter().position(|one| *one == s.theme.scheme))
        .key("theme")
        .label(w.theme)
        .segment_key(0, "theme-system")
        .segment_key(1, "theme-light")
        .segment_key(2, "theme-dark")
        .fit()
        .on_pick(|s: &mut Window, i, _| s.choose_theme(Theme { scheme: ALL[i], ..s.theme }))
        .build(&look.k);
    look.row().flex_wrap().child(look.body(w.theme).grow(1.0).a11y_hidden()).child(choice)
}

/// Two messages, as they are in a chat.
fn preview(look: &Look) -> El {
    let r = look.k.radius.lg;
    let bubble = |mine: bool, words: &str| {
        let corners = if mine { [r, 3.0, r, r] } else { [3.0, r, r, r] };
        let bubble = row()
            .px(12.0)
            .py(8.0)
            .gap(8.0)
            .items_end()
            .corners(corners)
            .fill(look.bubble(mine))
            .child(look.body(words));
        let ticks = || look.icon(&icons::TICKS, look.k.text_size(16.0), look.read());
        let line = row().w_full();
        if mine { line.justify_end().child(bubble.child(ticks())) } else { line.child(bubble) }
    };
    col()
        .key("preview")
        .w_full()
        .padding(14.0)
        .gap(8.0)
        .fill(look.ground())
        .a11y_hidden()
        .child(bubble(false, look.w.preview_theirs))
        .child(bubble(true, look.w.preview_mine))
}

fn swatches(look: &Look, key: &str, name: &str, all: [El; 8]) -> El {
    col()
        .w_full()
        .px(14.0)
        .py(12.0)
        .gap(10.0)
        .child(look.body(name).a11y_hidden())
        .child(row().key(key).role("radiogroup").label(name).w_full().children(all))
}

fn swatch(
    look: &Look,
    key: &str,
    name: &str,
    (color, ink): (Color, Color),
    on: bool,
    choose: impl Fn(&mut Theme) + 'static,
) -> El {
    let c = &look.k.c;
    let (place, size) = if look.touch { (44.0, 30.0) } else { (36.0, 26.0) };
    let mut dot = el().size(size, size).radius(size / 2.0).center().fill(color);
    dot = if on {
        dot.border(1.0, c.border_strong).child(look.icon(&icons::CHECK, size * 0.7, ink))
    } else {
        dot.border(1.0, c.border_strong)
    };
    el().key(key)
        .role("radio")
        .label(name)
        .help(name)
        .checked(on)
        .focusable(true)
        .press_on_return()
        .h(place)
        .w(place)
        .shrink()
        .min_w(0.0)
        .radius(place / 2.0)
        .center()
        .hover(c.hover)
        .press(c.pressed)
        .on_press(move |s: &mut Window| {
            let mut theme = s.theme;
            choose(&mut theme);
            s.choose_theme(theme);
        })
        .child(dot)
}

/// Whether others see what I have read, and I what they have.
fn reading(s: &Window, look: &Look) -> El {
    let (w, quiet) = (look.w, s.view.reads_quietly);
    let to = move |s: &mut Window| s.ask(Ask::ReadQuietly(!quiet));
    look.switch("show-read", w.show_read, Some(w.show_read_help), !quiet, to)
}

fn blocked(s: &Window, look: &Look) -> El {
    let count = s.view.blocked.len();
    let says = (count > 0).then(|| look.quiet(count.to_string()));
    let to = |s: &mut Window| s.show(Sheet::Blocked);
    look.leads_and_says(&icons::BLOCK, look.w.blocked, false, says, to).key("blocked")
}

/// After how long the app locks itself.
fn lock(s: &Window, look: &Look) -> El {
    let (w, now) = (look.w, s.lock.after);
    let all = [(w.lock_now, 0), (w.lock_minute, 60), (w.lock_quarter, 900), (w.lock_hour, 3600)];
    // On a computer another window comes in front of it all the time.
    let some = if look.touch { &all[..] } else { &all[1..] };
    // Large words leave no room for four.
    let too_many = |seconds| look.big() && seconds == 900 && now != Some(Duration::from_secs(900));
    let some: Vec<_> = some.iter().filter(|(_, seconds)| !too_many(*seconds)).collect();
    let after: Vec<_> = some.iter().map(|(_, seconds)| Duration::from_secs(*seconds)).collect();
    let first = after[0];
    let help = if s.lock.by_password() { w.app_lock_password } else { w.app_lock_help };
    let on = look.switch("app-lock", w.app_lock, Some(help), now.is_some(), move |s| {
        s.lock_after(if now.is_some() { None } else { Some(first) })
    });
    let when = now.map(|now| {
        let names: Vec<_> = some.iter().map(|(name, _)| *name).collect();
        let choice = SegmentedControl::new(&names, after.iter().position(|one| *one == now))
            .key("lock-after")
            .label(w.lock_after)
            .fit()
            .on_pick(move |s: &mut Window, i, _| s.lock_after(Some(after[i])))
            .build(&look.k);
        let label = look.body(w.lock_after).grow(1.0).a11y_hidden();
        look.row().flex_wrap().child(label).child(choice)
    });
    look.group([on].into_iter().chain(when))
}

fn notices(s: &Window, look: &Look) -> El {
    let (w, now) = (look.w, s.notices);
    let words = look.switch(
        "notice-words",
        w.message_words,
        Some(w.message_words_help),
        now.words,
        move |s| s.choose_notices(Notices { words: !now.words, ..now }),
    );
    let sound = look.switch("notice-sound", w.message_sound, None, now.sound, move |s| {
        s.choose_notices(Notices { sound: !now.sound, ..now })
    });
    let closed = s.closed.as_ref().map(|closed| {
        let now = closed.now;
        look.switch("while-closed", w.while_closed, Some(w.closed_help), now, move |s| {
            s.go_on_closed(!now)
        })
    });
    look.group([words, sound].into_iter().chain(closed))
}

/// Whether a press on a document opens it here.
fn documents(s: &Window, look: &Look) -> El {
    let (w, on) = (look.w, s.documents.is_on());
    let to = move |s: &mut Window| s.read_here(!on);
    look.switch("read-here", w.read_here, Some(w.read_here_help), on, to)
}

fn starred(look: &Look) -> El {
    look.leads(&icons::STAR, look.w.starred, false, |s| s.show(Sheet::Starred(None))).key("starred")
}

fn archived(s: &Window, look: &Look) -> El {
    let count = s.view.chats.iter().filter(|chat| chat.archived).count();
    let says = (count > 0).then(|| look.quiet(count.to_string()));
    look.leads_and_says(&icons::ARCHIVE, look.w.archived, false, says, |s| {
        s.over_nothing();
        s.bring_sidebar();
        s.show_archived(true);
        // On a phone the list is behind the chat.
        if s.narrow.get() && s.picked.is_some() {
            s.close();
        }
    })
    .key("archived-chats")
}

fn about(s: &Window, look: &Look) -> El {
    let w = look.w;
    let version = look
        .row()
        .key("version")
        .label(format!("{} {}", w.version, s.version))
        .child(look.body(w.version).grow(1.0).a11y_hidden())
        .child(look.quiet(&*s.version).a11y_hidden());
    let link = |key: &'static str, icon, name: &str, to: &'static str| {
        look.leads(icon, name, false, |_| ())
            .key(key)
            .role("link")
            .on_press(move |_: &mut Window, tx: &mut Tx| drop(tx.open_url(to)))
    };
    let others = if cfg!(windows) {
        "https://spjall.app/windows/licences.txt"
    } else if cfg!(target_os = "android") {
        "https://spjall.app/android/licences.txt"
    } else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
        "https://spjall.app/linux-aarch64/licences.txt"
    } else if cfg!(target_os = "linux") {
        "https://spjall.app/linux-x86_64/licences.txt"
    } else {
        "https://spjall.app/mac/licences.txt"
    };
    let site = [
        link("privacy-policy", &icons::SHIELD, w.privacy_policy, "https://spjall.app/privacy"),
        link("licences", &icons::FILE, w.licences, others),
    ];
    let mine = look.group([version].into_iter().chain(update(s, look)));
    col().w_full().gap(24.0).child(mine).child(look.group(site))
}

fn delete_account(look: &Look) -> El {
    look.leads(&icons::BIN, look.w.delete_account, true, |s| s.show(Sheet::DeleteAccount))
        .key("delete-account")
}

fn permissions(s: &Window, look: &Look) -> Option<El> {
    let shown = |s: &mut Window| s.show(Sheet::Welcome);
    (!s.needs.is_empty()).then(|| {
        look.leads(&icons::SHIELD_CHECK, look.w.permissions, false, shown).key("permissions")
    })
}

fn password(look: &Look) -> El {
    look.leads(&icons::LOCK, look.w.change_password, false, |s| s.show(Sheet::ChangePassword))
        .key("change-password")
}

fn update(s: &Window, look: &Look) -> Option<El> {
    s.updates_itself().then(|| {
        look.leads(&icons::SAVE, look.w.check_updates, false, |s| {
            s.update();
            // Elsewhere the system has a window for it.
            if s.newer.is_ours() {
                s.show(Sheet::Newer);
            }
        })
        .key("check-updates")
    })
}

fn sign_out(look: &Look) -> El {
    look.leads(&icons::LEAVE, look.w.sign_out, true, |s| s.show(Sheet::SignOut)).key("sign-out")
}

/// A group with its name above it.
fn part(look: &Look, name: &str, group: El) -> El {
    col().w_full().gap(8.0).child(look.section(name)).child(group)
}

/// A thing that is well, or not, with what to do about it.
fn state(
    look: &Look,
    title: &str,
    words: &str,
    well: Option<bool>,
    buttons: Vec<(&'static str, Button)>,
) -> El {
    let c = &look.k.c;
    let (icon, color) = match well {
        Some(true) => (&icons::SHIELD_CHECK, c.text_accent),
        Some(false) => (&icons::WARNING, c.warning.icon),
        None => (&icons::SHIELD, c.icon_muted),
    };
    let buttons = buttons
        .into_iter()
        .map(|(key, b)| b.control_size(ControlSize::Small).build(&look.k).key(key));
    let mut about = col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(2.0)
        .child(look.body(title))
        .child(look.small(words).wrap());
    if buttons.len() > 0 {
        about = about.child(row().w_full().flex_wrap().gap(8.0).pt(8.0).children(buttons));
    }
    look.row()
        .items_start()
        .child(look.icon(icon, look.k.text_size(20.0), color).a11y_hidden())
        .child(about)
}

fn device(s: &Window, look: &Look) -> El {
    let w = look.w;
    let (words, well) = match s.view.safety.device {
        Device::Trusted => (w.device_trusted, Some(true)),
        Device::Unconfirmed => (w.device_unconfirmed, Some(false)),
        Device::Unknown => (w.device_unknown, None),
    };
    let confirm = (
        "confirm-device",
        look.button(w.confirm_device).on_press(|s: &mut Window| s.show(Sheet::Confirm)),
    );
    state(
        look,
        w.this_device,
        words,
        well,
        if well == Some(false) { vec![confirm] } else { vec![] },
    )
}

/// Where I am signed in. Nothing until the server has said.
fn devices(s: &Window, look: &Look) -> Option<El> {
    let (k, w) = (&look.k, look.w);
    let rows = s.view.safety.devices.iter().enumerate().map(|(i, device)| {
        let mut about = Vec::new();
        if device.this {
            about.push(w.this_device.to_string());
        } else if let Some(at) = device.seen {
            about.push(format!("{}: {}", w.last_used, look.now.short(at, w)));
        }
        if !device.confirmed {
            about.push(w.device_not_confirmed.to_string());
        }
        let line = look.row().role("listitem").child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .child(look.body(&*device.name).truncate())
                .child(look.small(about.join(" · ")).truncate()),
        );
        if device.this {
            return line;
        }
        let removed = device.clone();
        line.child(
            look.quiet_danger(w.device_remove)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut Window| s.show(Sheet::RemoveDevice(removed.clone())))
                .build(k)
                .key(format!("remove-device-{i}")),
        )
    });
    (rows.len() > 0).then(|| look.group(rows).role("list").label(w.devices))
}

fn backup(s: &Window, look: &Look) -> El {
    let w = look.w;
    let make = |label| {
        ("make-key", look.button(label).on_press(|s: &mut Window| s.ask(Ask::MakeRecoveryKey)))
    };
    let enter =
        ("enter-key", look.button(w.enter_key).on_press(|s: &mut Window| s.show(Sheet::EnterKey)));
    let (words, well, buttons) = match s.view.safety.backup {
        Backup::On => (w.backup_on, Some(true), vec![make(w.make_new_key)]),
        // A key that is made on a device nobody has confirmed would not open everything.
        Backup::Off if s.view.safety.device == Device::Unconfirmed => {
            (w.backup_unconfirmed, Some(false), vec![])
        }
        Backup::Off => (w.backup_off, Some(false), vec![make(w.make_key)]),
        Backup::Locked => (w.backup_locked, Some(false), vec![enter]),
        Backup::Unknown => (w.device_unknown, None, vec![]),
    };
    state(look, w.recovery_key, words, well, buttons)
}
