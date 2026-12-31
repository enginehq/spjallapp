//! What stands over the window, one at a time.

use std::rc::Rc;
use std::sync::Arc;

use rune::{Align, Cx, El, TextEdit, TextStyle, Tx, col, el, row, text};
use rune_kit::{
    Preview, SegmentedControl, Select, SelectAppearance, SelectOption, Spinner, TextArea, TextInput,
};
use spjallapp_model::{Ask, Backup, ChatId, CheckStep, Checking, Device, MediaId, Stage, Standing};

use crate::call::{self, CallAsk, DeviceKind, MyLink};
use crate::panel::Panel;
use crate::people::{Pick, finder};
use crate::style::Look;
use crate::window::{Leaving, Sheet, Window};
use crate::{
    album, find, icons, marks, newer, past, player, reader, report, settings, swipe, welcome,
};

pub fn view(
    s: &Window,
    cx: &Cx<Window>,
    look: &Rc<Look>,
    (width, height): (f32, f32),
    over: &mut Vec<El>,
) {
    let w = look.w;
    let wide = width - 24.0;
    // Nothing is begun any more that the account may be gone for.
    if s.sheet == Some(Sheet::SignOut) && s.leaving == Leaving::Waiting {
        return signing_out(s, look, wide, over);
    }
    // What was opened from the settings stands over them where they are a page.
    if look.phone
        && (s.over_settings() || s.sheet == Some(Sheet::Settings))
        && let Stage::Ready { me, .. } = &s.view.stage
    {
        settings::view(s, look, me, wide, over);
    }
    // These come by themselves, and what was open is there again after them.
    if let Some(key) = &s.view.safety.new_key {
        return new_key(look, key, wide, over);
    }
    if let Some(name) = &s.view.safety.other_backup {
        return other_backup(look, name, wide, over);
    }
    if let Some(checking) = &s.view.safety.checking {
        return checks(s, look, checking, wide, over);
    }
    // A page scrolls as a whole, a dialog only the people in it.
    let list = (!look.phone).then(|| (height - 300.0).clamp(120.0, 320.0));
    let here = s.open().map(|open| open.id.clone());
    // The page that a photo was opened from is there behind it.
    match s.over_page().filter(|_| look.phone) {
        Some(Sheet::Shared) => marks::shared(s, look, wide, over),
        Some(Sheet::Album(line)) => album::page(s, look, line, wide, over),
        _ => (),
    }
    match &s.sheet {
        None => (),
        Some(Sheet::Mute(chat)) => report::mute(s, look, chat, wide, over),
        Some(Sheet::Find) => find::view(s, look, (wide, height), over),
        Some(Sheet::Invited(chat)) => invited(s, look, chat, wide, over),
        Some(Sheet::Calls) => past::view(s, look, wide, over),
        Some(Sheet::Starred(chat)) => marks::starred(s, look, chat.as_ref(), wide, over),
        Some(Sheet::Forward(line)) => marks::forward(s, look, line, wide, list, over),
        Some(Sheet::Shared) => marks::shared(s, look, wide, over),
        Some(Sheet::Album(line)) => album::page(s, look, line, wide, over),
        Some(Sheet::Block(who)) => report::block(s, look, who, wide, over),
        Some(Sheet::Blocked) => report::blocked(s, look, wide, over),
        Some(Sheet::Report { who, message }) => {
            report::report(s, look, who, message.as_ref(), wide, over)
        }
        Some(Sheet::Reported(who)) => report::reported(s, look, who, wide, over),
        Some(Sheet::DeleteAccount) => {
            let words = (w.delete_account_ask, w.delete_account_help, w.delete_account);
            with_password(s, look, words, wide, over, |password| Ask::DeleteAccount { password });
        }
        Some(Sheet::Video { media, name }) => player::viewer(s, look, media, name, over),
        Some(Sheet::NewChat { group }) => new_chat(s, look, *group, wide, list, over),
        Some(Sheet::AddPeople) => dialog("add-people-sheet", w.add_people, wide, look)
            .page()
            .child(finder(s, look, Pick::Invite, list))
            .build(&look.k, over),
        Some(Sheet::Rename) => rename(s, look, wide, over),
        // It is there already.
        Some(Sheet::Settings) if look.phone => (),
        Some(Sheet::Settings) => {
            if let Stage::Ready { me, .. } = &s.view.stage {
                settings::view(s, look, me, wide, over);
            }
        }
        Some(Sheet::Newer) => newer::view(s, look, wide, over),
        Some(Sheet::Welcome) => welcome::view(s, look, wide, over),
        Some(Sheet::Confirm) => confirm_device(s, look, wide, over),
        Some(Sheet::Changed(person)) => {
            let title = format!("{}: {}", person.name, w.changed);
            let ask = Ask::AcceptChange(person.id.clone());
            confirm(look, &title, w.changed_help, w.accept_change, ask, wide, over);
        }
        Some(Sheet::EnterKey) => enter_key(s, look, wide, over),
        Some(Sheet::RemoveDevice(device)) => {
            let id = device.id.to_string();
            let title = format!("{}: {}", device.name, w.device_remove_ask);
            let words = (&*title, w.device_remove_help, w.device_remove);
            with_password(s, look, words, wide, over, move |password| Ask::RemoveDevice {
                device: id.clone(),
                password,
            });
        }
        Some(Sheet::StartOver) => {
            let words = (w.start_over_ask, w.start_over_help, w.start_over_yes);
            with_password(s, look, words, wide, over, |password| Ask::StartOver { password });
        }
        Some(Sheet::ChangePassword) => change_password(s, look, wide, over),
        Some(Sheet::LockByPassword(after)) => lock_by_password(s, look, *after, wide, over),
        Some(Sheet::SignOut) => sign_out(s, look, wide, over),
        Some(Sheet::CallLink) => call_link(s, look, wide, over),
        Some(Sheet::CallDevices) => call_devices(s, look, wide, over),
        Some(Sheet::JoinLink { address, server }) => join_link(look, address, server, wide, over),
        Some(Sheet::Leave) => {
            let Some(id) = here else { return };
            confirm(look, w.leave_ask, w.leave_help, w.leave_yes, Ask::Leave(id), wide, over);
        }
        Some(Sheet::Remove(person)) => {
            let Some(id) = here else { return };
            let title = format!("{}: {}", person.name, w.remove_ask);
            confirm(
                look,
                &title,
                w.remove_help,
                w.remove_yes,
                Ask::In(id, Box::new(Ask::Remove(person.id.clone()))),
                wide,
                over,
            );
        }
        Some(Sheet::Delete(line)) => {
            let Some(id) = here else { return };
            confirm(
                look,
                w.delete_message,
                w.delete_message_help,
                w.delete,
                Ask::In(id, Box::new(Ask::Delete(line.clone()))),
                wide,
                over,
            );
        }
        Some(Sheet::Document { media, name }) => {
            reader::view(s, look, media, name, (width, height), over);
        }
        Some(Sheet::Picture { media, name }) => {
            picture(s, cx, look, media, name, (width, height), over)
        }
    }
}

pub(crate) fn dialog<'a>(key: &str, title: &str, wide: f32, look: &'a Look) -> Panel<'a> {
    look.sheet(key, title, wide.min(420.0), Some(Window::back))
}

fn cancel(look: &Look) -> El {
    look.button(look.w.cancel).on_press(|s: &mut Window| s.back()).build(&look.k).key("cancel")
}

fn confirm(
    look: &Look,
    title: &str,
    help: &str,
    yes: &str,
    ask: Ask,
    wide: f32,
    over: &mut Vec<El>,
) {
    let yes = look
        .danger(yes)
        .on_press(move |s: &mut Window| {
            s.ask(ask.clone());
            s.hide();
        })
        .build(&look.k)
        .key("yes");
    look.sheet("confirm", title, wide.min(380.0), Some(Window::back))
        .role("alertdialog")
        .child(look.quiet(help).wrap())
        .buttons([cancel(look), yes])
        .build(&look.k, over);
}

/// The question a face in the list has no room for.
fn invited(s: &Window, look: &Look, id: &ChatId, wide: f32, over: &mut Vec<El>) {
    let (k, w) = (&look.k, look.w);
    let Some(chat) = s.invites(id) else { return };
    let Standing::Invited { by } = &chat.standing else { return };
    let answer = |ask: Ask| {
        move |s: &mut Window| {
            s.ask(ask.clone());
            s.hide();
        }
    };
    let no = look.button(w.decline).on_press(answer(Ask::Decline(id.clone())));
    let yes = look.primary(w.accept).on_press(answer(Ask::Accept(id.clone())));
    let who = row()
        .w_full()
        .gap(12.0)
        .items_center()
        .child(look.face(s, &chat.name, chat.picture.as_ref(), 42.0))
        .child(look.body(w.invites_you(by.as_ref().map(|who| &*who.name))).wrap().shrink());
    look.sheet("invited-sheet", &chat.name, wide.min(380.0), Some(Window::hide))
        .child(who)
        .buttons([no.build(k).key("decline"), yes.build(k).key("accept")])
        .build(k, over);
}

fn new_chat(
    s: &Window,
    look: &Rc<Look>,
    group: bool,
    wide: f32,
    list: Option<f32>,
    over: &mut Vec<El>,
) {
    let (k, w) = (&look.k, look.w);
    let kinds = SegmentedControl::new(&[w.private_chat, w.group], Some(group as usize))
        .label(w.new_chat)
        .on_pick(|s: &mut Window, i, _| s.sheet = Some(Sheet::NewChat { group: i == 1 }))
        .build(k)
        .key("kind");
    let mut body = col().key("new-chat").w_full().gap(12.0).child(kinds);
    if !group {
        return dialog("new-chat-sheet", w.new_chat, wide, look)
            .page()
            .child(body.child(finder(s, look, Pick::Talk, list)))
            .build(k, over);
    }
    let name = TextInput::new(&s.form.name)
        .label(w.group_name)
        .placeholder(w.group_name)
        .on_edit(|s: &mut Window| &mut s.form.name)
        .build(k)
        .key("group-name")
        .w_full();
    body = body.child(name);
    if !s.form.who.is_empty() {
        let chips = s.form.who.iter().map(|p| {
            let person = p.clone();
            row()
                .key(p.id.to_string())
                .role("button")
                .label(format!("{}: {}", w.remove_file, p.name))
                .focusable(true)
                .press_on_return()
                .h(if look.touch { 40.0 } else { 30.0 })
                .pl(4.0)
                .pr(8.0)
                .gap(6.0)
                .items_center()
                .radius(20.0)
                .fill(look.picked())
                .hover(k.c.hover)
                .on_press(move |s: &mut Window| {
                    s.toggle_person(&person);
                })
                .child(look.person(s, p, 22.0))
                .child(look.body(&*p.name))
                .child(look.icon(&icons::CLOSE, 14.0, k.c.icon_muted))
        });
        body = body.child(row().key("who-comes").w_full().flex_wrap().gap(6.0).children(chips));
    }
    let ready = !s.form.name.text.trim().is_empty() && !s.form.who.is_empty();
    let create = look
        .primary(w.create_group)
        .disabled(!ready)
        .on_press(|s: &mut Window| {
            let name = s.form.name.text.trim().to_string();
            let who = s.form.who.iter().map(|p| p.id.clone()).collect();
            s.begin(Ask::StartGroup { name, who });
        })
        .build(k)
        .key("create-group");
    body = body.child(finder(s, look, Pick::Gather, list.map(|list| (list - 60.0).max(110.0))));
    dialog("new-chat-sheet", w.new_chat, wide, look)
        .page()
        .child(body)
        // A page is left by its arrow.
        .buttons([(!look.phone).then(|| cancel(look)), Some(create)].into_iter().flatten())
        .build(k, over);
}

/// The name, the picture and the description of a group, as far as I may change them.
fn rename(s: &Window, look: &Look, wide: f32, over: &mut Vec<El>) {
    let (k, w) = (&look.k, look.w);
    let Some(open) = s.open() else { return };
    let may = open.may;
    let go = move |s: &mut Window| {
        let name = s.form.name.text.trim().to_string();
        let about = s.form.about.text.trim().to_string();
        let Some(open) = s.open().cloned() else { return };
        if may.rename && name.is_empty() {
            return;
        }
        if may.rename && *open.name != *name {
            s.ask_here(Ask::Rename(name));
        }
        if may.describe && *open.about != *about {
            s.ask_here(Ask::Describe(about));
        }
        s.hide();
    };
    let picture = may.picture.then(|| {
        let title = w.change_picture;
        col()
            .w_full()
            .items_center()
            .gap(4.0)
            .child(look.face(s, &open.name, open.picture.as_ref(), 72.0))
            .child(
                look.button(title)
                    .variant(rune_kit::ButtonVariant::Ghost)
                    .control_size(rune_kit::ControlSize::Small)
                    .on_press(move |s: &mut Window, tx: &mut Tx| s.choose_chat_picture(title, tx))
                    .build(k)
                    .key("chat-picture"),
            )
    });
    let name = may.rename.then(|| {
        let name = TextInput::new(&s.form.name)
            .label(w.group_name)
            .on_edit(|s: &mut Window| &mut s.form.name)
            .on_submit(move |s: &mut Window, _| go(s))
            .build(k)
            .key("new-name");
        look.labelled(w.group_name, name.w_full())
    });
    let about = may.describe.then(|| {
        let about = TextArea::new(&s.form.about)
            .auto_grow(2, 6)
            .width(None)
            .label(w.about)
            .on_edit(|s: &mut Window| &mut s.form.about)
            .build(k)
            .key("new-about");
        look.labelled(w.about, about.w_full())
    });
    let save = look
        .primary(w.save)
        .disabled(may.rename && s.form.name.text.trim().is_empty())
        .on_press(go)
        .build(k)
        .key("yes");
    dialog("rename-sheet", w.rename, wide, look)
        .child(col().w_full().gap(16.0).children(picture).children(name).children(about))
        .buttons([cancel(look), save])
        .build(k, over);
}

/// Calls that belong to no chat, for whoever has their link.
fn call_devices(s: &Window, look: &Look, wide: f32, over: &mut Vec<El>) {
    // Their lists stand over the sheet, so they come after it.
    let mut lists = Vec::new();
    let fields = device_fields(s, look, &mut lists);
    let title = look.w.call_devices;
    dialog("call-devices-sheet", title, wide, look).child(fields).build(&look.k, over);
    over.append(&mut lists);
}

/// Which microphone, speaker and camera calls use.
pub fn device_fields(s: &Window, look: &Look, lists: &mut Vec<El>) -> El {
    let (k, w) = (&look.k, look.w);
    let devices = &s.calls.devices;
    let kinds = [
        (DeviceKind::Microphone, "microphones", w.microphone, &devices.microphones),
        (DeviceKind::Speaker, "speakers", w.speaker, &devices.speakers),
        (DeviceKind::Camera, "cameras", w.camera, &devices.cameras),
    ];
    let fields = kinds.into_iter().enumerate().map(|(i, (kind, key, label, devices))| {
        let gone = |device: &&call::Device| devices.all.iter().all(|other| other.id != device.id);
        let gone = devices.chosen.as_ref().filter(gone);
        let gone = gone.map(|d| SelectOption::new(&*d.id, format!("{} ({})", d.name, w.unplugged)));
        let all = devices.all.iter().map(|d| SelectOption::new(&*d.id, &*d.name));
        // No device has an empty id.
        let options = [SelectOption::new("", w.system_device)].into_iter().chain(all).chain(gone);
        let current = devices.chosen.as_ref().map_or("", |device| &*device.id);
        let select = Select::options(key, options)
            .appearance(SelectAppearance::Field)
            .fill()
            .label(label)
            .current(Some(current))
            .open_state(&s.form.lists[i], move |s: &mut Window| &mut s.form.lists[i])
            .on_choose(move |s: &mut Window, id, _| s.use_device(kind, id))
            .build(k, lists);
        look.labelled(label, select)
    });
    col().w_full().gap(16.0).children(fields)
}

fn call_link(s: &Window, look: &Look, wide: f32, over: &mut Vec<El>) {
    let (k, w) = (&look.k, look.w);
    let mut body =
        col().key("call-link").w_full().gap(12.0).child(look.quiet(w.call_link_help).wrap());
    match &s.calls.link {
        MyLink::Ready { address, until } => {
            let (copied, joined) = (address.clone(), address.clone());
            let shown = row()
                .w_full()
                .padding(12.0)
                .radius(k.radius.md)
                .fill(k.c.bg_deep)
                .child(look.body(&**address).truncate());
            let copy = look
                .button(w.copy_link)
                .on_press(move |_: &mut Window, tx: &mut Tx| tx.copy(copied.to_string()))
                .build(k)
                .key("copy-link");
            let join = look
                .primary(w.join_own)
                .on_press(move |s: &mut Window| s.join_link(&joined))
                .build(k)
                .key("join-own");
            body = body
                .child(shown)
                .child(look.small(w.link_until(&look.now.until(*until, w))))
                .child(look.buttons([copy, join]));
        }
        other => {
            let coming = *other == MyLink::Coming;
            let make = look
                .primary(if coming { w.making_link } else { w.make_link })
                .disabled(coming)
                .on_press(|s: &mut Window| s.ask_call(CallAsk::MakeLink))
                .build(k)
                .key("make-link");
            body = body.child(make);
        }
    }
    let pasted = s.pasted_link();
    let wrong = pasted.is_none() && !s.form.find.text.trim().is_empty();
    let field = TextInput::new(&s.form.find)
        .label(w.paste_link)
        .placeholder(w.paste_link)
        .autocorrect(false)
        .spellcheck(false)
        .autocapitalize(rune::Autocapitalize::None)
        .on_edit(|s: &mut Window| &mut s.form.find)
        .on_submit(|s: &mut Window, _| s.join_pasted())
        .build(k)
        .key("paste-link");
    let join = look
        .button(w.join)
        .disabled(pasted.is_none())
        .on_press(Window::join_pasted)
        .build(k)
        .key("join-pasted");
    body = body
        .child(
            row()
                .key("somebody-elses")
                .w_full()
                .pt(8.0)
                .gap(8.0)
                .items_center()
                .child(field.grow(1.0).shrink().min_w(0.0))
                .child(join),
        )
        .children(wrong.then(|| look.small(w.not_a_link).key("not-a-link")))
        .child(
            col()
                .key("all-links")
                .w_full()
                .pt(8.0)
                .gap(4.0)
                .child(
                    look.button(w.end_links)
                        .on_press(|s: &mut Window| s.ask_call(CallAsk::EndLinks))
                        .build(k)
                        .key("end-links"),
                )
                .child(look.small(w.end_links_help).wrap()),
        );
    dialog("call-link-sheet", w.call_link, wide, look).child(body).build(k, over);
}

/// A link in a message must not turn on the microphone just because it was pressed.
fn join_link(look: &Look, address: &Arc<str>, server: &str, wide: f32, over: &mut Vec<El>) {
    let w = look.w;
    let address = address.clone();
    let yes = look
        .primary(w.join)
        .on_press(move |s: &mut Window| s.join_link(&address))
        .build(&look.k)
        .key("yes");
    look.sheet("join-link", w.join_ask, wide.min(380.0), Some(Window::back))
        .child(
            col()
                .w_full()
                .gap(8.0)
                .child(look.strong(w.call_on(server)).truncate())
                .child(look.quiet(w.join_help).wrap()),
        )
        .buttons([cancel(look), yes])
        .build(&look.k, over);
}

fn enter_key(s: &Window, look: &Look, wide: f32, over: &mut Vec<El>) {
    let (k, w) = (&look.k, look.w);
    let go = |s: &mut Window| {
        let key = s.form.name.text.trim().to_string();
        if !key.is_empty() {
            s.ask(Ask::UseRecoveryKey(key));
            s.back();
        }
    };
    let field = TextInput::new(&s.form.name)
        .label(w.recovery_key)
        .placeholder(w.recovery_key)
        .autocorrect(false)
        .spellcheck(false)
        .autocapitalize(rune::Autocapitalize::None)
        .on_edit(|s: &mut Window| &mut s.form.name)
        .on_submit(move |s: &mut Window, _| go(s))
        .build(k)
        .key("key");
    let unlock = look
        .primary(w.use_key)
        .disabled(s.form.name.text.trim().is_empty())
        .on_press(go)
        .build(k)
        .key("yes");
    dialog("key-sheet", w.enter_key, wide, look)
        .child(
            col()
                .w_full()
                .gap(12.0)
                .child(look.quiet(w.backup_locked).wrap())
                .child(field.w_full()),
        )
        .buttons([cancel(look), unlock])
        .build(k, over);
}

pub(crate) fn secret(
    label: &str,
    edit: &TextEdit,
    lens: fn(&mut Window) -> &mut TextEdit,
) -> TextInput {
    TextInput::new(edit)
        .label(label)
        .on_edit(lens)
        .autocorrect(false)
        .spellcheck(false)
        .autocapitalize(rune::Autocapitalize::None)
        .secure()
}

/// Asks for something that cannot be taken back, with the password to it.
/// The ways to say that this device is mine, only those that there are.
fn confirm_device(s: &Window, look: &Look, wide: f32, over: &mut Vec<El>) {
    let w = look.w;
    let safety = &s.view.safety;
    let known = safety.devices.iter().any(|device| device.this);
    let by_key = safety.backup != Backup::Off;
    let by_device = safety.devices.iter().any(|device| !device.this && device.confirmed);
    if known && !by_key && safety.devices.len() == 1 {
        let words = (w.confirm_device, w.confirm_alone, w.confirm);
        return with_password(s, look, words, wide, over, |password| Ask::StartOver { password });
    }
    let mut ways = Vec::new();
    if by_key {
        ways.push(way(look, "by-key", &icons::LOCK_OPEN, (w.by_key, w.by_key_help), |s| {
            s.show(Sheet::EnterKey)
        }));
    }
    if by_device {
        ways.push(way(look, "by-device", &icons::SMILE, (w.by_device, w.by_device_help), |s| {
            s.ask(Ask::CheckMyDevice);
            s.back();
        }));
    }
    if known {
        let words = (w.by_password, w.by_password_help);
        ways.push(way(look, "by-password", &icons::WARNING, words, |s| s.show(Sheet::StartOver)));
    } else {
        ways.push(
            look.row()
                .child(Spinner::new().size(16.0).build(&look.k))
                .child(look.quiet(w.device_unknown)),
        );
    }
    look.sheet("confirm-sheet", w.confirm_device, wide.min(460.0), Some(Window::back))
        .child(
            col()
                .w_full()
                .gap(16.0)
                .child(look.quiet(w.confirm_help).wrap())
                .child(look.group(ways)),
        )
        .build(&look.k, over);
}

/// Something to choose, and what it means.
fn way(
    look: &Look,
    key: &'static str,
    icon: &'static rune::Icon,
    (title, help): (&str, &str),
    to: impl Fn(&mut Window) + 'static,
) -> El {
    let c = &look.k.c;
    look.row()
        .key(key)
        .role("button")
        .label(format!("{title}. {help}"))
        .focusable(true)
        .press_on_return()
        .hover(c.hover)
        .press(c.pressed)
        .on_press(to)
        .child(look.icon(icon, look.k.text_size(20.0), c.icon_muted).a11y_hidden())
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(2.0)
                .child(look.body(title))
                .child(look.small(help).wrap()),
        )
        .child(look.icon(&icons::FORWARD, look.k.text_size(16.0), c.icon_faint).a11y_hidden())
}

fn with_password(
    s: &Window,
    look: &Look,
    (title, help, yes): (&str, &str, &str),
    wide: f32,
    over: &mut Vec<El>,
    ask: impl Fn(String) -> Ask + 'static,
) {
    let (k, w) = (&look.k, look.w);
    let go = Rc::new(move |s: &mut Window| {
        // Not trimmed: a password may begin or end with a space.
        let password = s.form.name.text.to_string();
        if !password.is_empty() {
            s.ask(ask(password));
            s.back();
        }
    });
    let field = secret(w.password_needed, &s.form.name, |s| &mut s.form.name)
        .autofill(rune::Autofill::CurrentPassword)
        .on_submit({
            let go = go.clone();
            move |s: &mut Window, _| go(s)
        })
        .build(k)
        .key("password");
    let yes = look
        .danger(yes)
        .disabled(s.form.name.text.is_empty())
        .on_press(move |s: &mut Window| go(s))
        .build(k)
        .key("yes");
    dialog("password-sheet", title, wide, look)
        .role("alertdialog")
        .child(
            col()
                .w_full()
                .gap(16.0)
                .child(look.quiet(help).wrap())
                .child(look.labelled(w.password_needed, field)),
        )
        .buttons([cancel(look), yes])
        .build(k, over);
}

fn change_password(s: &Window, look: &Look, wide: f32, over: &mut Vec<El>) {
    let (k, w) = (&look.k, look.w);
    let ready = |s: &Window| !s.form.name.text.is_empty() && !s.form.find.text.is_empty();
    let go = move |s: &mut Window| {
        if ready(s) {
            s.ask(Ask::ChangePassword {
                old: s.form.name.text.to_string(),
                new: s.form.find.text.to_string(),
            });
            s.show(Sheet::Settings);
        }
    };
    let now = secret(w.password_now, &s.form.name, |s| &mut s.form.name)
        .autofill(rune::Autofill::CurrentPassword)
        .on_submit(move |s: &mut Window, _| go(s))
        .build(k)
        .key("password");
    let new = secret(w.password_new, &s.form.find, |s| &mut s.form.find)
        .autofill(rune::Autofill::NewPassword)
        .on_submit(move |s: &mut Window, _| go(s))
        .build(k)
        .key("new-password");
    let save = look.primary(w.save).disabled(!ready(s)).on_press(go).build(k).key("yes");
    dialog("password-sheet", w.change_password, wide, look)
        .child(
            col()
                .w_full()
                .gap(16.0)
                .child(look.labelled(w.password_now, now))
                .child(look.labelled(w.password_new, new)),
        )
        .buttons([cancel(look), save])
        .build(k, over);
}

/// The app is to lock from now on, which only whoever the computer belongs to may say.
fn lock_by_password(
    s: &Window,
    look: &Look,
    after: std::time::Duration,
    wide: f32,
    over: &mut Vec<El>,
) {
    let (k, w) = (&look.k, look.w);
    let asking = s.lock.is_asking();
    let field = crate::lock::password(s, look, move |s| s.turn_lock_on(after));
    let yes = look
        .primary(if asking { w.checking_password } else { w.turn_on })
        .disabled(asking || s.lock.typed.text.is_empty())
        .on_press(move |s: &mut Window| s.turn_lock_on(after))
        .build(k)
        .key("yes");
    dialog("password-sheet", w.app_lock, wide, look)
        .child(look.labelled(w.computer_password, field))
        .buttons([cancel(look), yes])
        .build(k, over);
}

/// How long the recovery key can be pasted somewhere.
const COPIED: std::time::Duration = std::time::Duration::from_secs(120);

/// The key that was just made. Only the button closes it: it is not shown again.
fn new_key(look: &Look, key: &str, wide: f32, over: &mut Vec<El>) {
    let (k, w) = (&look.k, look.w);
    let size = k.text_size(17.0);
    let shown = text(key)
        .span_family(0..key.len(), rune::SpanFamily::Mono)
        .font(TextStyle::new(size, 500.0).lh(size * 1.6))
        .color(k.c.text_base)
        .wrap()
        .align(Align::Center);
    // Not by selecting it: that would leave it in what other apps keep of the clipboard.
    let copy = {
        let key = key.to_string();
        look.button(w.copy)
            .on_press(move |_: &mut Window, tx: &mut Tx| {
                drop(tx.copy_secret(key.clone(), COPIED));
            })
            .build(k)
            .key("copy-key")
    };
    let written = look
        .primary(w.key_written)
        .on_press(|s: &mut Window| s.ask(Ask::KeyWrittenDown))
        .build(k)
        .key("key-written");
    look.sheet("new-key", w.key_title, wide.min(440.0), None)
        .child(
            col().w_full().gap(16.0).child(look.quiet(w.key_help).wrap()).child(
                el().w_full()
                    .padding(16.0)
                    .justify_center()
                    .radius(k.radius.lg)
                    .fill(look.picked())
                    .child(shown.shrink()),
            ),
        )
        .buttons([copy, written])
        .build(k, over);
}

fn other_backup(look: &Look, name: &std::sync::Arc<str>, wide: f32, over: &mut Vec<El>) {
    let (k, w) = (&look.k, look.w);
    let press = |button: rune_kit::Button, ask: Ask| {
        button.on_press(move |s: &mut Window| s.ask(ask.clone())).build(k)
    };
    let keep = press(look.button(w.cancel), Ask::KeepBackup).key("keep-backup");
    let yes = Ask::ReplaceBackup(name.clone());
    let replace = press(look.danger(w.other_backup_yes), yes).key("replace");
    let close = |s: &mut Window| s.ask(Ask::KeepBackup);
    look.sheet("other-backup", w.other_backup, wide.min(480.0), Some(close))
        .role("alertdialog")
        .child(look.note(&icons::WARNING, w.other_backup_help, true))
        .buttons([keep, replace])
        .build(k, over);
}

fn sign_out(s: &Window, look: &Look, wide: f32, over: &mut Vec<El>) {
    let (k, w) = (&look.k, look.w);
    if s.leaving != Leaving::No {
        return signing_out(s, look, wide, over);
    }
    let backup = s.view.safety.backup;
    let safe = backup == Backup::On;
    let words = match backup {
        Backup::On => w.sign_out_safe,
        Backup::Off => w.sign_out_lost,
        Backup::Locked => w.sign_out_locked,
        Backup::Unknown => w.sign_out_unsure,
    };
    let words =
        if safe { look.quiet(words).wrap() } else { look.note(&icons::WARNING, words, true) };
    let first = match backup {
        Backup::Off if s.view.safety.device == Device::Unconfirmed => None,
        Backup::Off => Some(look.primary(w.make_key).on_press(|s: &mut Window| {
            s.ask(Ask::MakeRecoveryKey);
            s.show(Sheet::Settings);
        })),
        Backup::Locked => {
            Some(look.primary(w.enter_key).on_press(|s: &mut Window| s.show(Sheet::EnterKey)))
        }
        _ => None,
    };
    let yes = if safe { look.danger(w.sign_out) } else { look.quiet_danger(w.sign_out_anyway) };
    let yes = yes.on_press(|s: &mut Window| s.sign_out(false)).build(k).key("yes");
    let first = first.map(|b| b.build(k).key("safe-first"));
    look.sheet("sign-out-sheet", w.sign_out_ask, wide.min(480.0), Some(Window::back))
        .role("alertdialog")
        .child(col().w_full().gap(12.0).child(words).child(look.quiet(w.sign_out_drafts).wrap()))
        .buttons([Some(cancel(look)), Some(yes), first].into_iter().flatten())
        .build(k, over);
}

/// It was asked for, but does not happen at once.
fn signing_out(s: &Window, look: &Look, wide: f32, over: &mut Vec<El>) {
    let (k, w) = (&look.k, look.w);
    // What would be written while it waits would be lost.
    let close = (s.leaving == Leaving::Behind).then_some(Window::back as fn(&mut Window));
    let sheet =
        look.sheet("sign-out-sheet", w.sign_out_ask, wide.min(480.0), close).role("alertdialog");
    let sheet = if s.leaving == Leaving::Waiting {
        let wait = row()
            .role("status")
            .gap(12.0)
            .items_center()
            .child(Spinner::new().size(20.0).build(k))
            .child(look.quiet(w.sign_out_waiting).wrap().shrink());
        sheet.child(wait)
    } else {
        let press = |button: rune_kit::Button, anyway: bool| {
            button.on_press(move |s: &mut Window| s.sign_out(anyway)).build(k)
        };
        let anyway = press(look.quiet_danger(w.sign_out_anyway), true).key("anyway");
        let again = press(look.primary(w.again), false).key("wait-again");
        sheet.child(look.note(&icons::WARNING, w.sign_out_behind, true)).buttons([
            cancel(look),
            anyway,
            again,
        ])
    };
    sheet.build(k, over);
}

fn checks(s: &Window, look: &Look, checking: &Checking, wide: f32, over: &mut Vec<El>) {
    let (k, w) = (&look.k, look.w);
    let own = checking.own;
    let pick = |a, b| if own { a } else { b };
    let press = |key: &'static str, label: &str, main: bool, ask: Ask| {
        let button = if main { look.primary(label) } else { look.button(label) };
        button.on_press(move |s: &mut Window| s.ask(ask.clone())).build(k).key(key)
    };
    let (accept, same) =
        (Ask::CheckAccept(checking.id.clone()), Ask::CheckSame(checking.id.clone()));
    let cancel = || Ask::CheckCancel(checking.id.clone());
    let stop = || press("check-stop", w.cancel, false, cancel());
    let centred = |words: &str| look.quiet(words).wrap().align(Align::Center);
    let mut body = col().w_full().gap(16.0).items_center();
    if !own {
        body = body.child(
            row()
                .gap(10.0)
                .items_center()
                .child(look.person(s, &checking.with, 36.0))
                .child(look.strong(&*checking.with.name)),
        );
    }
    let (body, buttons) = match &checking.step {
        CheckStep::Asked => (
            body.child(centred(pick(w.check_asked_own, w.check_asked))),
            vec![stop(), press("check-start", w.check_start, true, accept)],
        ),
        CheckStep::Waiting => (
            body.child(Spinner::new().size(24.0).build(k))
                .child(centred(pick(w.check_waiting_own, w.check_waiting))),
            vec![stop()],
        ),
        CheckStep::Compare(pictures) => {
            let one = |(emoji, name): &(std::sync::Arc<str>, std::sync::Arc<str>)| {
                let size = k.text_size(34.0);
                col()
                    .role("listitem")
                    .label(&**name)
                    .w(84.0)
                    .gap(4.0)
                    .items_center()
                    .child(text(&**emoji).font(TextStyle::new(size, 400.0).lh(size * 1.3)))
                    .child(look.small(&**name).wrap().align(Align::Center))
            };
            // In the same rows on both sides, so that they can be read out: four, then three.
            let rows = pictures
                .chunks(4)
                .map(|some| row().w_full().justify_center().children(some.iter().map(one)));
            (
                body.child(col().w_full().role("list").gap(12.0).children(rows))
                    .child(centred(pick(w.check_compare_own, w.check_compare))),
                vec![
                    press("check-differs", w.check_not_same, false, cancel()),
                    press("check-same", w.check_same, true, same),
                ],
            )
        }
        CheckStep::Done => (
            body.child(look.icon(&icons::SHIELD_CHECK, 40.0, k.c.text_accent))
                .child(centred(pick(w.check_done_own, w.check_done))),
            vec![press("check-close", w.done, true, cancel())],
        ),
        CheckStep::Stopped(why) => (
            body.child(look.icon(&icons::WARNING, 40.0, k.c.warning.icon))
                .child(look.strong(w.check_stopped))
                .child(centred(why)),
            vec![press("check-close", w.close, true, cancel())],
        ),
    };
    look.sheet(
        "checking",
        pick(w.check_own, w.check_person),
        wide.min(420.0),
        Some(Window::stop_checking),
    )
    .click_outside(false)
    .child(body)
    .buttons(buttons)
    .build(k, over);
}

/// To the pictures beside it, over the one on show.
fn turns(s: &Window, look: &Look, media: &MediaId, buttons: bool) -> Vec<El> {
    let Some((all, at)) = s.among(media) else { return vec![] };
    let white = rune::Color::WHITE;
    let dark = rune::Color::BLACK.alpha(0.5);
    let size = if look.touch { 44.0 } else { 40.0 };
    let button = |on: bool, icon, label: &str, key: &'static str| {
        let (left, right) = if on { (None, Some(12.0)) } else { (Some(12.0), None) };
        el().pin(left, Some((look.window.1 - size) / 2.0), right, None).child(
            el().key(key)
                .role("button")
                .label(label)
                .help(label)
                .size(size, size)
                .center()
                .radius(size / 2.0)
                .fill(dark)
                .hover(rune::Color::BLACK.alpha(0.75))
                .on_press(move |s: &mut Window| _ = s.turn(on))
                .child(look.icon(icon, 22.0, white)),
        )
    };
    let mut turns = Vec::new();
    // How many there are in a chat is not known before all of it was read.
    if let Some((all, at)) = s.together(media) {
        let count = rune::text(look.w.of(at + 1, all.len()));
        let count = count.font(look.k.ty.small_medium).color(white);
        let count = el().px(10.0).py(4.0).radius(12.0).fill(dark).child(count);
        let place = el().key("which").role("status").w_full().justify_center().child(count);
        turns.push(el().pin(Some(0.0), Some(look.high + 16.0), Some(0.0), None).child(place));
    }
    if !buttons {
        return turns;
    }
    if at > 0 {
        turns.push(button(false, &icons::BACK, look.w.previous, "previous"));
    }
    if at + 1 < all.len() {
        turns.push(button(true, &icons::FORWARD, look.w.next, "next"));
    }
    turns
}

fn picture(
    s: &Window,
    cx: &Cx<Window>,
    look: &Look,
    media: &MediaId,
    name: &str,
    window: (f32, f32),
    over: &mut Vec<El>,
) {
    let (w, k) = (look.w, &look.k);
    let shown = el().w_full().h_full().role("img").label(name);
    let (shown, [wide, high]) = match s.pictures.large(media) {
        Some(image) => {
            let size = image.size().unwrap_or([1, 1]);
            let strip = look.touch.then(|| swipe::strip(s, cx, look, media, name)).flatten();
            match strip {
                Some(strip) => (el().w_full().h_full().child(strip), size),
                None => (s.pictures.draw(media, shown, 0.0), size),
            }
        }
        None => {
            let wait = Spinner::new().size(24.0).color(rune::Color::WHITE).build(k);
            (shown.center().child(wait), [240, 160])
        }
    };
    let (id, file) = (media.clone(), name.to_string());
    let save = look
        .icon_button(&icons::SAVE, look.save())
        .on_press(move |s: &mut Window, tx: &mut Tx| s.save_file(&id, &file, tx))
        .build(k)
        // As the bar beside it, or it is not seen on the dark.
        .fill(k.c.layer_01)
        .radius(k.radius.lg)
        .key("save-picture");
    let viewer = Preview::new(|s: &mut Window| &mut s.zoom, [wide as f32, high as f32], shown)
        .label(name)
        .labels(w.zoom_out, w.zoom_fit, w.zoom_in, w.close)
        .trailing(save)
        .on_close(|s: &mut Window, _| s.back())
        .on_key(|s: &mut Window, key, _| match key.key {
            rune::Key::Left => s.turn(false),
            rune::Key::Right => s.turn(true),
            _ => false,
        })
        .build(&s.zoom, k, [window.0, window.1], cx.is_reduced_motion());
    let behind = el()
        .key("picture-viewer")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .child(swipe::behind(s, look));
    let finger = look.touch.then(|| swipe::over(cx, look)).flatten();
    // A finger needs no buttons, unless the phone is read aloud.
    let buttons = !look.touch || cx.system_screen_reader();
    // In it, because it lets nothing through to what is beside it.
    over.push(behind.child(viewer.children(finger).children(turns(s, look, media, buttons))));
}
