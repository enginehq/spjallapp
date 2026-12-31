//! What there is to know about the open chat, beside it or in its place.

use rune::{El, ScrollSpec, col, el, row, spacer};
use rune_kit::ButtonVariant;
use spjallapp_model::{Kind, Stage};

use crate::style::Look;
use crate::view::Edges;
use crate::window::{Sheet, Window};
use crate::{icons, people, sidebar};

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
        let sidebar = s.list_is_small().then(|| sidebar::button(s, look));
        top.children(sidebar).child(close).child(title)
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
    if !open.about.is_empty() {
        let about = look.body(&*open.about).wrap().align(rune::Align::Center);
        head = head.child(about.key("about").pt(6.0));
    }
    if group && (open.may.rename || open.may.describe || open.may.picture) {
        head = head.child(
            action(&icons::PEN, w.rename)
                .on_press(|s: &mut Window| s.show(Sheet::Rename))
                .build(k)
                .key("rename"),
        );
    }

    let id = open.id.clone();
    let known = s.view.chats.iter().find(|chat| chat.id == open.id);
    let quiet = known.map(|chat| {
        let how = look.quiet(crate::list::how_quiet(look, chat)).truncate();
        let icon = if chat.muted { &icons::BELL_OFF } else { &icons::BELL };
        let to = move |s: &mut Window| s.show(Sheet::Mute(id.clone()));
        look.leads_and_says(icon, w.notifications, false, Some(how), to).key("notifications")
    });
    let shared =
        look.leads(&icons::PICTURE, w.shared, false, |s| s.show(Sheet::Shared)).key("shared");
    let id = open.id.clone();
    let starred = look
        .leads(&icons::STAR, w.starred, false, move |s| s.show(Sheet::Starred(Some(id.clone()))))
        .key("starred");
    let rows = look.group(quiet.into_iter().chain([shared, starred]));

    // What can be done about the others of a group is in the list of them.
    let about_them = s.other().map(|other| {
        let (who, reported) = (other.clone(), other.clone());
        let on = s.has_blocked(&other.id);
        let block = look
            .leads(&icons::BLOCK, if on { w.unblock } else { w.block }, !on, move |s| {
                s.show(Sheet::Block(who.clone()))
            })
            .key("block");
        let report = look
            .leads(&icons::FLAG, w.report, true, move |s| {
                s.show(Sheet::Report { who: reported.clone(), message: None })
            })
            .key("report");
        look.group([block, report]).mt(16.0)
    });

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
                                .child(rows)
                                .child(members)
                                .children(about_them),
                        ),
                ),
        )
        .child(foot)
}
