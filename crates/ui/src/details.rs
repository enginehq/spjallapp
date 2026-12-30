//! What there is to know about the open chat, beside it or in its place.

use rune::{El, ScrollSpec, col, el, row, spacer};
use rune_kit::{ButtonVariant, Switch};
use spjallapp_model::{Ask, Kind, Stage};

use crate::style::Look;
use crate::view::Edges;
use crate::window::{Sheet, Window};
use crate::{icons, people};

pub fn view(s: &Window, look: &Look, edges: Edges, width: f32, alone: bool) -> El {
    let (k, w) = (&look.k, look.w);
    let Some(open) = s.open() else { return el() };
    let me = match &s.view.stage {
        Stage::Ready { me, .. } => Some(&me.id),
        _ => None,
    };
    let close = look
        .icon_button(
            if alone { &icons::BACK } else { &icons::CLOSE },
            if alone { w.back } else { w.close },
        )
        .on_press(|s: &mut Window| s.show_details(false))
        .build(k)
        .key("details-close");
    let mut top = row()
        .key("details-top")
        .w_full()
        .h(look.top + edges.top)
        .pt(edges.top)
        .pl(if alone { 6.0 } else { 18.0 } + edges.left.max(edges.leading))
        .pr(10.0 + edges.right + edges.trailing)
        .gap(6.0)
        .items_center()
        .window_drag();
    let title = look.title(w.details).role("heading").level(2);
    top = if alone {
        top.child(close).child(title)
    } else {
        top.child(title).child(spacer()).child(close)
    };

    let group = open.kind == Kind::Group;
    let action = |icon, label: &str| look.button(label).icon(icon).variant(ButtonVariant::Ghost);
    let mut head = col()
        .w_full()
        .items_center()
        .gap(4.0)
        .pb(16.0)
        .child(look.face(s, &open.name, open.picture.as_ref(), 72.0).mb(8.0))
        .child(look.title(&*open.name).wrap().align(rune::Align::Center))
        .child(
            row()
                .gap(5.0)
                .items_center()
                .child(
                    look.icon(
                        if open.encrypted { &icons::LOCK } else { &icons::LOCK_OPEN },
                        14.0,
                        k.c.icon_muted,
                    )
                    .a11y_hidden(),
                )
                .child(
                    look.small(if open.encrypted { w.encrypted_help } else { w.not_encrypted })
                        .wrap()
                        .shrink()
                        .max_w(width - 64.0),
                ),
        );
    if group && open.may.rename {
        head = head.child(
            action(&icons::PEN, w.rename)
                .on_press(|s: &mut Window| s.show(Sheet::Rename))
                .build(k)
                .key("rename"),
        );
    }

    let id = open.id.clone();
    let muted = s.view.chats.iter().any(|chat| chat.id == open.id && chat.muted);
    let quiet = row()
        .w_full()
        .h(44.0)
        .gap(10.0)
        .items_center()
        .child(look.body(w.notifications).grow(1.0).a11y_hidden())
        .child(
            Switch::new(!muted)
                .on_toggle(move |s: &mut Window| s.ask(Ask::Mute(id.clone(), !muted)))
                .build(k)
                .label(w.notifications)
                .key("notifications"),
        );

    let mut members = col()
        .w_full()
        .pt(12.0)
        .gap(2.0)
        .child(look.section(format!(
            "{} · {}",
            w.members,
            open.members.iter().filter(|m| !m.invited).count()
        )))
        .child(
            col()
                .w_full()
                .role("list")
                .label(w.members)
                .children(open.members.iter().map(|m| people::member(s, look, open, m, me))),
        );
    if group && open.may.invite {
        members = members.child(
            row().child(
                action(&icons::PLUS, w.add_people)
                    .on_press(|s: &mut Window| s.show(Sheet::AddPeople))
                    .build(k)
                    .key("add-people"),
            ),
        );
    }
    let leave = look
        .quiet_danger(w.leave)
        .icon(&icons::LEAVE)
        .on_press(|s: &mut Window| s.show(Sheet::Leave))
        .build(k)
        .key("leave")
        .w((width - edges.left - edges.right - 36.0).min(460.0))
        .fill(k.c.danger.fg.alpha(0.1));
    // Always there, however many members there are.
    let foot = row()
        .w_full()
        .justify_center()
        .pl(edges.left)
        .pr(edges.right)
        .pt(10.0)
        .pb(18.0 + edges.bottom)
        .child(leave);

    let pane = col()
        .key("details")
        .role("complementary")
        .label(w.details)
        .w(width)
        .h_full()
        .fill(if alone { k.c.bg_base } else { k.c.bg_deep });
    let inside = width - edges.left - edges.right - 36.0;
    // In a call, its panel is under this.
    let to_call = alone.then(|| crate::chat::to_call(s, look)).flatten();
    pane.child(top)
        .children(to_call)
        .child(
            col()
                .key("details-page")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec::default())
                .child(
                    // Wide enough to read when it has the whole pane.
                    col()
                        .w_full()
                        .items_center()
                        .pl(edges.left)
                        .pr(edges.right)
                        .pt(8.0)
                        .pb(16.0)
                        .child(
                            col()
                                .w(inside.min(460.0))
                                .child(head)
                                .child(look.line())
                                .child(quiet)
                                .child(look.line())
                                .child(members),
                        ),
                ),
        )
        .child(foot)
}
