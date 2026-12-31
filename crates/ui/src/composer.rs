//! Where messages are written.

use rune::{El, ScrollSpec, Tx, col, el, row};
use rune_kit::{ControlSize, IconButtonVariant, Menu, MenuItem, TextArea};

use crate::icons;
use crate::style::Look;
use crate::view::Edges;
use crate::window::{EmojiFor, Window};

pub fn view(s: &Window, look: &Look, edges: Edges, width: f32) -> El {
    let (k, w) = (&look.k, look.w);
    let c = &k.c;
    let draft = s.draft();
    let files = draft.has_files();
    // As tall as the field while it has one line, so that they stand beside it, and at its foot
    // when it has more.
    let side = if look.touch { 44.0 } else { 34.0 };

    let field = TextArea::new(&draft.text)
        .plain()
        .auto_grow(1, 8)
        .width(None)
        .label(if files { w.caption } else { w.write })
        .scroll_bar(true)
        .on_edit(|s: &mut Window| &mut s.draft_mut().text)
        .on_change(|s: &mut Window, tx: &mut Tx| s.typed(tx))
        .on_submit(|s: &mut Window, tx: &mut Tx| s.submit(tx))
        .on_key_preview(|s: &mut Window, key, tx| s.write_key(key, tx))
        .on_input_paste(|s: &mut Window, content, _| s.paste(content))
        .build(k)
        .key("write");

    let bottom = |button: El| col().h_full().justify_end().child(button);
    let send = look
        .icon_button(
            if draft.edit.is_some() { &icons::CHECK } else { &icons::SEND },
            if draft.edit.is_some() { w.save } else { w.send },
        )
        .variant(IconButtonVariant::Contrast)
        .skin_with(|skin| skin.sheen(None))
        .disabled(!s.can_send())
        .on_press(|s: &mut Window, tx: &mut Tx| {
            s.submit(tx);
            tx.focus("write", false);
        })
        .build(k)
        .key("send");
    let line = row()
        .w_full()
        .gap(2.0)
        .items_end()
        .child(bottom(
            look.icon_button(&icons::CLIP, w.attach)
                .on_press(
                    |s: &mut Window, tx: &mut Tx| {
                        if s.photos.here { s.attaching = true } else { s.choose_files(tx) }
                    },
                )
                .build(k)
                .key("attach-trigger"),
        ))
        .child(el().grow(1.0).shrink().min_w(0.0).min_h(side).child(field.w_full()))
        .child(bottom(
            look.icon_button(&icons::SMILE, w.emoji)
                .pressed(matches!(s.emoji, Some(EmojiFor::Draft)))
                .on_press(|s: &mut Window| {
                    s.emoji = if s.emoji.is_some() { None } else { Some(EmojiFor::Draft) };
                })
                .build(k)
                .key("emoji-button"),
        ))
        .child(bottom(send).ml(4.0));

    let mut frame = col()
        .key("composer")
        .w_full()
        .padding(5.0)
        .gap(4.0)
        .radius(k.radius.xl)
        .fill(c.layer_01)
        .border(1.0, if draft.text.focused { c.bg_accent.alpha(0.6) } else { c.border_base });
    if let Some(line) = &draft.edit {
        let words =
            s.message(line).and_then(|m| crate::window::excerpt(&m.body)).unwrap_or_default();
        frame = frame.child(bar(look, &icons::PEN, w.editing, &words, |s| s.stop_edit()));
    } else if let Some(quote) = &draft.reply {
        let title = format!("{}: {}", w.replying, quote.from);
        frame = frame
            .child(bar(look, &icons::REPLY, &title, &quote.text, |s| s.draft_mut().reply = None));
    }
    if files {
        frame = frame.child(attached(s, look, width));
    }
    el().w_full()
        .pl(12.0 + edges.left)
        .pr(12.0 + edges.right)
        .pt(2.0)
        .pb(12.0 + edges.bottom)
        .child(frame.child(line))
}

/// Where a phone has what one can attach.
pub fn menu(s: &Window, look: &Look, over: &mut Vec<El>) {
    if !s.attaching || s.open().is_none() {
        return;
    }
    let w = look.w;
    let item = |label: &str, icon, key: &str, to: fn(&mut Window, &mut Tx)| {
        MenuItem::new(label).icon(icon).key(key).on_select_tx(move |s: &mut Window, tx| {
            s.attaching = false;
            to(s, tx);
        })
    };
    // A call has it for itself.
    let camera = s.photos.camera.is_some() && s.may_play();
    let mut menu = Menu::new("attach")
        .label(w.attach)
        .open(true)
        .min_width(180.0)
        .on_close(|s: &mut Window| s.attaching = false)
        .item(item(w.photo_library, &icons::PICTURE, "attach-photos", |s, tx| s.choose_photos(tx)));
    if camera {
        menu = menu
            .item(item(w.take_photo, &icons::PHOTO, "attach-camera", |s, _| s.open_camera(false)));
        if s.photos.films.is_some() {
            let film = item(w.take_film, &icons::CAMERA, "attach-film", |s, _| s.open_camera(true));
            menu = menu.item(film);
        }
    }
    menu.item(item(w.from_files, &icons::FILE, "attach-files", |s, tx| s.choose_files(tx)))
        .build_overlay(&look.k, over);
}

/// What the message is about: the one it answers, or the one it replaces.
fn bar(
    look: &Look,
    icon: &'static rune::Icon,
    title: &str,
    words: &str,
    stop: fn(&mut Window),
) -> El {
    let c = &look.k.c;
    row()
        .key("about")
        .w_full()
        .pl(9.0)
        .gap(10.0)
        .items_center()
        .child(look.icon(icon, 18.0, c.text_accent).a11y_hidden())
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .child(
                    look.small(title).font(look.k.ty.small_medium).color(c.text_accent).truncate(),
                )
                .child(look.small(words).truncate()),
        )
        .child(
            look.icon_button(&icons::CLOSE, look.w.cancel)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut Window, tx: &mut Tx| {
                    stop(s);
                    tx.focus("write", false);
                })
                .build(&look.k)
                .key("about-stop"),
        )
}

/// One chosen file.
const HIGH: f32 = 34.0;

fn attached(s: &Window, look: &Look, width: f32) -> El {
    let draft = s.draft();
    let names = draft
        .files
        .iter()
        .map(|path| path.file_name().unwrap_or_default().to_string_lossy().into_owned());
    let mut chips: Vec<_> = names
        .enumerate()
        .map(|(i, name)| {
            let path = draft.files[i].clone();
            chip(look, &icons::FILE, &name, i, width, move |s| {
                s.draft_mut().files.retain(|p| *p != path);
                spjallapp_model::photo_is_sent(&path);
            })
        })
        .collect();
    for i in 0..draft.pictures.len() {
        let n = chips.len();
        let remove = move |s: &mut Window| drop(s.draft_mut().pictures.remove(i));
        chips.push(chip(look, &icons::PICTURE, look.w.pasted, n, width, remove));
    }
    // Many of them must leave room for the chat.
    col()
        .key("attached")
        .w_full()
        .max_h(HIGH * 4.5)
        .scroll(ScrollSpec::default())
        .child(row().w_full().flex_wrap().gap(6.0).padding(3.0).children(chips))
}

fn chip(
    look: &Look,
    icon: &'static rune::Icon,
    name: &str,
    i: usize,
    width: f32,
    remove: impl Fn(&mut Window) + 'static,
) -> El {
    let k = &look.k;
    row()
        .key(format!("file {i}"))
        .h(HIGH)
        .max_w((width - 60.0).min(260.0))
        .pl(10.0)
        .pr(4.0)
        .gap(7.0)
        .items_center()
        .radius(k.radius.md)
        .fill(look.grouped())
        .child(look.icon(icon, 18.0, k.c.icon_muted).a11y_hidden())
        .child(look.body(name).truncate_middle().shrink())
        .child(
            look.icon_button(&icons::CLOSE, &format!("{}: {name}", look.w.remove_file))
                .control_size(ControlSize::Mini)
                .on_press(remove)
                .build(k)
                .key("remove"),
        )
}
