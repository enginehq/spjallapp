//! What stands over the window, one at a time.

use std::rc::Rc;

use rune::{Align, Cx, El, SurfaceFit, TextStyle, Tx, col, el, row, text};
use rune_kit::{Dialog, Preview, SegmentedControl, Spinner, TextInput};
use spjalla_model::{Ask, Backup, CheckStep, Checking, MediaId, Stage};

use crate::people::{Pick, finder};
use crate::style::Look;
use crate::window::{Sheet, Window};
use crate::{icons, settings};

pub fn view(
    s: &Window,
    cx: &Cx<Window>,
    look: &Rc<Look>,
    (width, height): (f32, f32),
    over: &mut Vec<El>,
) {
    let w = look.w;
    let wide = width - 24.0;
    // These two come by themselves, and what was open is there again after them.
    if let Some(key) = &s.view.safety.new_key {
        return new_key(look, key, wide, over);
    }
    if let Some(checking) = &s.view.safety.checking {
        return checks(s, look, checking, wide, over);
    }
    let list = (height - 300.0).clamp(120.0, 320.0);
    match &s.sheet {
        None => (),
        Some(Sheet::NewChat { group }) => new_chat(s, look, *group, wide, list, over),
        Some(Sheet::AddPeople) => dialog("add-people-sheet", w.add_people, wide, look)
            .child(finder(s, look, Pick::Invite, list))
            .build(&look.k, over),
        Some(Sheet::Rename) => rename(s, look, wide, over),
        Some(Sheet::Settings) => {
            if let Stage::Ready { me, server } = &s.view.stage {
                settings::view(s, look, me, server, wide, over);
            }
        }
        Some(Sheet::EnterKey) => enter_key(s, look, wide, over),
        Some(Sheet::SignOut) => sign_out(s, look, wide, over),
        Some(Sheet::Leave) => {
            let Some(id) = s.open().map(|open| open.id.clone()) else {
                return;
            };
            confirm(
                look,
                w.leave_ask,
                w.leave_help,
                w.leave_yes,
                Ask::Leave(id),
                wide,
                over,
            );
        }
        Some(Sheet::Remove(person)) => {
            let title = format!("{}: {}", person.name, w.remove_ask);
            confirm(
                look,
                &title,
                w.remove_help,
                w.remove_yes,
                Ask::Remove(person.id.clone()),
                wide,
                over,
            );
        }
        Some(Sheet::Delete(line)) => {
            confirm(
                look,
                w.delete_message,
                w.delete_message_help,
                w.delete,
                Ask::Delete(line.clone()),
                wide,
                over,
            );
        }
        Some(Sheet::Picture { media, name }) => {
            picture(s, cx, look, media, name, (width, height), over)
        }
    }
}

fn dialog(key: &str, title: &str, wide: f32, look: &Look) -> Dialog {
    look.sheet(key, title, wide.min(420.0), Some(Window::hide))
}

fn cancel(look: &Look) -> El {
    look.button(look.w.cancel)
        .on_press(|s: &mut Window| s.hide())
        .build(&look.k)
        .key("cancel")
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
    look.sheet("confirm", title, wide.min(380.0), Some(Window::hide))
        .role("alertdialog")
        .child(look.quiet(help).wrap())
        .child(look.buttons([cancel(look), yes]))
        .build(&look.k, over);
}

fn new_chat(s: &Window, look: &Rc<Look>, group: bool, wide: f32, list: f32, over: &mut Vec<El>) {
    let (k, w) = (&look.k, look.w);
    let kinds = SegmentedControl::new(&[w.private_chat, w.group], Some(group as usize))
        .label(w.new_chat)
        .on_pick(|s: &mut Window, i, _| s.sheet = Some(Sheet::NewChat { group: i == 1 }))
        .build(k)
        .key("kind");
    let mut body = col().w_full().gap(12.0).child(kinds);
    if !group {
        return dialog("new-chat-sheet", w.new_chat, wide, look)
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
                .fill(look.bubble(true))
                .hover(k.c.hover)
                .on_press(move |s: &mut Window| s.toggle_person(&person))
                .child(look.person(s, p, 22.0))
                .child(look.body(&*p.name))
                .child(look.icon(&icons::CLOSE, 14.0, k.c.icon_muted))
        });
        body = body.child(
            row()
                .key("who-comes")
                .w_full()
                .flex_wrap()
                .gap(6.0)
                .children(chips),
        );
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
    body = body.child(finder(s, look, Pick::Gather, (list - 60.0).max(110.0)));
    dialog("new-chat-sheet", w.new_chat, wide, look)
        .child(body)
        .child(look.buttons([cancel(look), create]))
        .build(k, over);
}

fn rename(s: &Window, look: &Look, wide: f32, over: &mut Vec<El>) {
    let (k, w) = (&look.k, look.w);
    let go = |s: &mut Window| {
        let name = s.form.name.text.trim().to_string();
        if name.is_empty() {
            return;
        }
        if s.open().is_some_and(|open| *open.name != *name) {
            s.ask(Ask::Rename(name));
        }
        s.hide();
    };
    let name = TextInput::new(&s.form.name)
        .label(w.group_name)
        .on_edit(|s: &mut Window| &mut s.form.name)
        .on_submit(move |s: &mut Window, _| go(s))
        .build(k)
        .key("new-name");
    let save = look
        .primary(w.save)
        .disabled(s.form.name.text.trim().is_empty())
        .on_press(go)
        .build(k)
        .key("yes");
    dialog("rename-sheet", w.rename, wide, look)
        .child(name.w_full())
        .child(look.buttons([cancel(look), save]))
        .build(k, over);
}

fn enter_key(s: &Window, look: &Look, wide: f32, over: &mut Vec<El>) {
    let (k, w) = (&look.k, look.w);
    let go = |s: &mut Window| {
        let key = s.form.name.text.trim().to_string();
        if !key.is_empty() {
            s.ask(Ask::UseRecoveryKey(key));
            s.hide();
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
        .child(look.buttons([cancel(look), unlock]))
        .build(k, over);
}

/// The key that was just made. Only the button closes it: it is not shown again.
fn new_key(look: &Look, key: &str, wide: f32, over: &mut Vec<El>) {
    let (k, w) = (&look.k, look.w);
    let size = k.text_size(17.0);
    let shown = text(key)
        .span_family(0..key.len(), rune::SpanFamily::Mono)
        .font(TextStyle::new(size, 500.0).lh(size * 1.6))
        .color(k.c.text_base)
        .wrap()
        .selectable(true)
        .align(Align::Center);
    let copy = {
        let key = key.to_string();
        look.button(w.copy)
            .on_press(move |_: &mut Window, tx: &mut Tx| tx.copy(key.clone()))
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
            col()
                .w_full()
                .gap(16.0)
                .child(look.quiet(w.key_help).wrap())
                .child(
                    el().w_full()
                        .padding(16.0)
                        .justify_center()
                        .radius(k.radius.lg)
                        .fill(look.bubble(true))
                        .child(shown.shrink()),
                ),
        )
        .child(look.buttons([copy, written]))
        .build(k, over);
}

fn sign_out(s: &Window, look: &Look, wide: f32, over: &mut Vec<El>) {
    let (k, w) = (&look.k, look.w);
    let backup = s.view.safety.backup;
    let safe = backup == Backup::On;
    let words = match backup {
        Backup::On => w.sign_out_safe,
        Backup::Off => w.sign_out_lost,
        Backup::Locked => w.sign_out_locked,
        Backup::Unknown => w.sign_out_unsure,
    };
    let words = if safe {
        look.quiet(words).wrap()
    } else {
        look.note(&icons::WARNING, words, true)
    };
    let first = match backup {
        Backup::Off => Some(look.primary(w.make_key).on_press(|s: &mut Window| {
            s.ask(Ask::MakeRecoveryKey);
            s.show(Sheet::Settings);
        })),
        Backup::Locked => Some(
            look.primary(w.enter_key)
                .on_press(|s: &mut Window| s.show(Sheet::EnterKey)),
        ),
        _ => None,
    };
    let yes = if safe {
        look.danger(w.sign_out)
    } else {
        look.quiet_danger(w.sign_out_anyway)
    };
    let yes = yes
        .on_press(|s: &mut Window| {
            s.ask(Ask::SignOut);
            s.hide();
        })
        .build(k)
        .key("yes");
    let first = first.map(|b| b.build(k).key("safe-first"));
    look.sheet(
        "sign-out-sheet",
        w.sign_out_ask,
        wide.min(480.0),
        Some(Window::hide),
    )
    .role("alertdialog")
    .child(words)
    .child(look.buttons([Some(cancel(look)), Some(yes), first].into_iter().flatten()))
    .build(k, over);
}

fn checks(s: &Window, look: &Look, checking: &Checking, wide: f32, over: &mut Vec<El>) {
    let (k, w) = (&look.k, look.w);
    let own = checking.own;
    let pick = |a, b| if own { a } else { b };
    let press = |key: &'static str, label: &str, main: bool, ask: Ask| {
        let button = if main {
            look.primary(label)
        } else {
            look.button(label)
        };
        button
            .on_press(move |s: &mut Window| s.ask(ask.clone()))
            .build(k)
            .key(key)
    };
    let stop = || press("check-stop", w.cancel, false, Ask::CheckCancel);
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
            vec![
                stop(),
                press("check-start", w.check_start, true, Ask::CheckAccept),
            ],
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
            let rows = pictures.chunks(4).map(|some| {
                row()
                    .w_full()
                    .justify_center()
                    .children(some.iter().map(one))
            });
            (
                body.child(col().w_full().role("list").gap(12.0).children(rows))
                    .child(centred(pick(w.check_compare_own, w.check_compare))),
                vec![
                    press("check-differs", w.check_not_same, false, Ask::CheckCancel),
                    press("check-same", w.check_same, true, Ask::CheckSame),
                ],
            )
        }
        CheckStep::Done => (
            body.child(look.icon(&icons::SHIELD_CHECK, 40.0, k.c.text_accent))
                .child(centred(pick(w.check_done_own, w.check_done))),
            vec![press("check-close", w.done, true, Ask::CheckCancel)],
        ),
        CheckStep::Stopped(why) => (
            body.child(look.icon(&icons::WARNING, 40.0, k.c.warning.icon))
                .child(look.strong(w.check_stopped))
                .child(centred(why)),
            vec![press("check-close", w.close, true, Ask::CheckCancel)],
        ),
    };
    look.sheet(
        "checking",
        pick(w.check_own, w.check_person),
        wide.min(420.0),
        Some(|s| s.ask(Ask::CheckCancel)),
    )
    .click_outside(false)
    .child(body)
    .child(look.buttons(buttons))
    .build(k, over);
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
    let Some(image) = s.pictures.large(media) else {
        let wait = Spinner::new().size(24.0).build(k);
        return dialog("picture-wait", name, window.0 - 24.0, look)
            .child(el().w_full().h(120.0).center().child(wait))
            .build(k, over);
    };
    let [wide, high] = image.size().unwrap_or([1, 1]);
    let shown = el()
        .w_full()
        .h_full()
        .pixels_fit(image.pixels(), SurfaceFit::Fill)
        .role("img")
        .label(name);
    let (id, file) = (media.clone(), name.to_string());
    let save = look
        .icon_button(&icons::SAVE, w.save_as)
        .on_press(move |s: &mut Window, tx: &mut Tx| s.save_file(&id, &file, tx))
        .build(k)
        .key("save-picture");
    let viewer = Preview::new(
        |s: &mut Window| &mut s.zoom,
        [wide as f32, high as f32],
        shown,
    )
    .label(name)
    .labels(w.zoom_out, w.zoom_fit, w.zoom_in, w.close)
    .trailing(save)
    .on_close(|s: &mut Window, _| s.hide())
    .build(&s.zoom, k, [window.0, window.1], cx.is_reduced_motion());
    let behind = el()
        .key("picture-viewer")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .fill(rune::Color::BLACK.alpha(0.86));
    over.push(behind.child(viewer));
}
