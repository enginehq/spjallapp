//! Signing in, and making an account.

use rune::{El, LiveRegion, ScrollSpec, TextEdit, col, el, row, spacer};
use rune_kit::{ButtonVariant, Spinner, TextInput};
use spjalla_model::Stage;

use crate::icons;
use crate::style::{Look, TOP};
use crate::view::Edges;
use crate::window::Window;

pub fn view(s: &Window, look: &Look, edges: Edges, width: f32) -> El {
    let page = col()
        .key("sign-in")
        .w_full()
        .h_full()
        .fill(look.k.c.bg_deep)
        .child(el().w_full().h(TOP + edges.top).window_drag());
    let Stage::SignedOut { busy, why } = &s.view.stage else {
        let waiting = row()
            .gap(10.0)
            .items_center()
            .child(Spinner::new().size(18.0).build(&look.k))
            .child(look.quiet(look.w.starting));
        return page.child(el().w_full().grow(1.0).center().pb(TOP).child(waiting));
    };
    let form = form(s, look, *busy, why.as_deref());
    let form = form.w((width - 32.0 - edges.left - edges.right).min(380.0));
    page.child(
        col()
            .key("sign-in-page")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .pb(edges.bottom)
            .scroll(ScrollSpec::default())
            // The spacers keep it in the middle while it fits, and let it scroll when not.
            .child(
                col()
                    .w_full()
                    .min_h_frac(1.0)
                    .items_center()
                    .child(spacer())
                    .child(form)
                    .child(spacer())
                    .child(spacer()),
            ),
    )
}

fn form(s: &Window, look: &Look, busy: bool, why: Option<&str>) -> El {
    let (w, k, sign) = (look.w, &look.k, &s.sign);
    let field = |label: &str, edit: &TextEdit, lens: fn(&mut Window) -> &mut TextEdit| {
        TextInput::new(edit)
            .label(label)
            .disabled(busy)
            .on_edit(lens)
            .on_submit(|s: &mut Window, _| s.sign_in())
            .autocorrect(false)
            .autocapitalize(rune::Autocapitalize::None)
            .spellcheck(false)
    };
    let server = field(w.server, &sign.server, |s| &mut s.sign.server).placeholder("example.org");
    let name =
        field(w.user_name, &sign.name, |s| &mut s.sign.name).autofill(rune::Autofill::Username);
    let reveal = sign.reveal;
    let eye = look
        .icon_button(
            if reveal { k.glyph.eye_off } else { k.glyph.eye },
            if reveal {
                w.hide_password
            } else {
                w.show_password
            },
        )
        .control_size(rune_kit::ControlSize::Small)
        .on_press(|s: &mut Window| s.sign.reveal = !s.sign.reveal)
        .build(k)
        .key("reveal");
    let password = field(w.password, &sign.password, |s| &mut s.sign.password)
        .autofill(if sign.create {
            rune::Autofill::NewPassword
        } else {
            rune::Autofill::CurrentPassword
        })
        .trailing(eye);
    let password = if reveal { password } else { password.secure() };

    let mut form = col()
        .key("sign-form")
        .py(24.0)
        .gap(16.0)
        .child(
            col()
                .w_full()
                .gap(6.0)
                .pb(8.0)
                .child(mark(look))
                .child(look.quiet(w.tagline).wrap()),
        )
        .child(look.labelled(w.server, server.build(k).key("server")))
        .child(look.labelled(w.user_name, name.build(k).key("name")))
        .child(look.labelled(w.password, password.build(k).key("password")));
    if sign.create {
        let invite = field(w.invite_code, &sign.invite, |s| &mut s.sign.invite)
            .description(w.invite_code_help);
        form = form.child(
            look.labelled(w.invite_code, invite.build(k).key("invite"))
                .child(look.small(w.invite_code_help).wrap()),
        );
    }
    if let Some(why) = why.filter(|_| !busy) {
        let note = look
            .note(&icons::WARNING, why, true)
            .key("why")
            .role("alert");
        form = form.child(note.live_region(LiveRegion::Assertive));
    }
    let words = match (busy, sign.create) {
        (true, false) => w.signing_in,
        (true, true) => w.creating_account,
        (false, false) => w.sign_in,
        (false, true) => w.create_account,
    };
    let empty = [&sign.server, &sign.name, &sign.password]
        .iter()
        .any(|edit| edit.text.trim().is_empty());
    let go = look
        .primary(words)
        .control_size(rune_kit::ControlSize::Large)
        .disabled(busy || empty)
        .on_press(|s: &mut Window| s.sign_in())
        .build(k)
        .key("go")
        .w_full();
    let (ask, other) = if sign.create {
        (w.have_account, w.sign_in)
    } else {
        (w.no_account_yet, w.create_account)
    };
    form.child(go.mt(4.0)).child(
        row()
            .w_full()
            .justify_center()
            .items_center()
            .flex_wrap()
            .gap(2.0)
            .child(look.quiet(ask))
            .child(
                look.button(other)
                    .variant(ButtonVariant::Ghost)
                    .disabled(busy)
                    .on_press(|s: &mut Window| s.sign.create = !s.sign.create)
                    .build(k)
                    .key("other"),
            ),
    )
}

/// The name, with two speech marks that lean on each other.
pub fn mark(look: &Look) -> El {
    let c = look.k.c.text_accent;
    let size = look.k.text_size(30.0);
    row()
        .items_center()
        .gap(10.0)
        .role("heading")
        .level(1)
        .label("Spjalla")
        .child(
            row()
                .gap(3.0)
                .items_end()
                .child(el().size(12.0, 12.0).corners([6.0, 6.0, 6.0, 1.5]).fill(c))
                .child(
                    el().size(12.0, 12.0)
                        .corners([6.0, 6.0, 1.5, 6.0])
                        .mb(6.0)
                        .fill(c.alpha(0.5)),
                ),
        )
        .child(
            rune::text("Spjalla")
                .font(rune::TextStyle {
                    tracking: -0.4,
                    ..rune::TextStyle::new(size, 680.0)
                })
                .color(look.k.c.text_base),
        )
}
