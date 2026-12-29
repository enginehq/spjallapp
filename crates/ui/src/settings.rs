//! My name and picture, and how well my messages are protected.

use rune::{El, Tx, col, row};
use rune_kit::{Button, ButtonVariant, TextInput};
use spjalla_model::{Ask, Backup, Device, Person};

use crate::icons;
use crate::style::Look;
use crate::window::{Sheet, Window};

pub fn view(s: &Window, look: &Look, me: &Person, server: &str, width: f32, over: &mut Vec<El>) {
    let (k, w) = (&look.k, look.w);
    let changed = {
        let name = s.form.name.text.trim();
        !name.is_empty() && *name != *me.name
    };
    let call_me = |s: &mut Window| {
        let name = s.form.name.text.trim().to_string();
        if !name.is_empty() {
            s.ask(Ask::CallMe(name));
        }
    };
    let name = TextInput::new(&s.form.name)
        .label(w.your_name)
        .on_edit(|s: &mut Window| &mut s.form.name)
        .on_submit(move |s: &mut Window, _| call_me(s))
        .build(k)
        .key("my-name");
    let title = w.change_picture;
    let who = row().w_full().gap(16.0).items_center().child(look.person(s, me, 64.0)).child(
        col()
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .gap(6.0)
            .child(look.small(&*me.id.0).truncate_middle())
            .child(
                row().child(
                    look.button(title)
                        .control_size(rune_kit::ControlSize::Small)
                        .on_press(move |s: &mut Window, tx: &mut Tx| s.choose_my_picture(title, tx))
                        .build(k)
                        .key("my-picture"),
                ),
            ),
    );
    let save = look.primary(w.save).disabled(!changed).on_press(call_me).build(k).key("save-name");
    let name = look.labelled(
        w.your_name,
        row().w_full().gap(8.0).child(name.grow(1.0).shrink().min_w(0.0)).child(save),
    );

    let body = col()
        .w_full()
        .gap(16.0)
        .child(who)
        .child(name)
        .child(look.line())
        .child(
            col()
                .w_full()
                .gap(10.0)
                .child(look.section(w.safety))
                .child(device(s, look))
                .child(backup(s, look)),
        )
        .children(devices(s, look))
        .child(look.line())
        .children((!look.touch || !s.needs.is_empty()).then(|| {
            // A phone has its own ways to choose.
            let devices = (!look.touch).then(|| {
                look.button(w.call_devices)
                    .icon(&icons::SETTINGS)
                    .on_press(|s: &mut Window| s.show(Sheet::CallDevices))
                    .build(k)
                    .key("call-devices")
            });
            let permissions = (!s.needs.is_empty()).then(|| {
                look.button(w.permissions)
                    .icon(&icons::SHIELD_CHECK)
                    .on_press(|s: &mut Window| s.show(Sheet::Welcome))
                    .build(k)
                    .key("permissions")
            });
            row().w_full().flex_wrap().gap(8.0).children(devices).children(permissions)
        }))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .items_center()
                .child(look.small(server).truncate().grow(1.0).shrink())
                .child(
                    look.button(w.change_password)
                        .variant(ButtonVariant::Ghost)
                        .on_press(|s: &mut Window| s.show(Sheet::ChangePassword))
                        .build(k)
                        .key("change-password"),
                )
                .child(
                    look.quiet_danger(w.sign_out)
                        .icon(&icons::LEAVE)
                        .on_press(|s: &mut Window| s.show(Sheet::SignOut))
                        .build(k)
                        .key("sign-out"),
                ),
        );
    look.sheet("settings", w.settings, width.min(460.0), Some(Window::hide))
        .child(body)
        .build(k, over);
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
        .map(|(key, b)| b.control_size(rune_kit::ControlSize::Small).build(&look.k).key(key));
    let mut words = col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(2.0)
        .child(look.strong(title))
        .child(look.quiet(words).wrap());
    if buttons.len() > 0 {
        words = words.child(row().flex_wrap().gap(8.0).pt(6.0).children(buttons));
    }
    row()
        .w_full()
        .padding(12.0)
        .gap(12.0)
        .items_start()
        .radius(look.k.radius.lg)
        .fill(look.bubble(false))
        .child(look.icon(icon, 20.0, color).a11y_hidden())
        .child(words)
}

fn device(s: &Window, look: &Look) -> El {
    let w = look.w;
    let (words, well) = match s.view.safety.device {
        Device::Trusted => (w.device_trusted, Some(true)),
        Device::Unconfirmed => (w.device_unconfirmed, Some(false)),
        Device::Unknown => (w.device_unknown, None),
    };
    let compare = (
        "check-device",
        look.button(w.check_device).on_press(|s: &mut Window| s.ask(Ask::CheckMyDevice)),
    );
    let over = (
        "start-over",
        look.quiet_danger(w.start_over).on_press(|s: &mut Window| s.show(Sheet::StartOver)),
    );
    state(
        look,
        w.this_device,
        words,
        well,
        if well == Some(false) { vec![compare, over] } else { vec![] },
    )
}

/// Where else I am signed in. Nothing until the server has said.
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
        let line = row().role("listitem").w_full().gap(12.0).items_center().child(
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
                .control_size(rune_kit::ControlSize::Small)
                .on_press(move |s: &mut Window| s.show(Sheet::RemoveDevice(removed.clone())))
                .build(k)
                .key(format!("remove-device-{i}")),
        )
    });
    (rows.len() > 0).then(|| {
        col().w_full().gap(10.0).role("list").child(look.section(w.devices)).children(rows)
    })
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
