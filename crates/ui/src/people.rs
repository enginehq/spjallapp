//! People: a row for each, and finding them by name.

use std::rc::Rc;

use rune::{El, ScrollSpec, Tx, col, row};
use rune_kit::{ButtonVariant, ControlSize, Menu, MenuItem, Spinner, TextInput};
use spjallapp_model::{Ask, Kind, Member, OpenChat, Person, PersonId, Trust};

use crate::icons;
use crate::style::Look;
use crate::window::{Sheet, Window, field};

/// A member of the open chat, with what can be done about them.
pub fn member(s: &Window, look: &Look, open: &OpenChat, m: &Member, me: Option<&PersonId>) -> El {
    let (k, w) = (&look.k, look.w);
    let mine = me == Some(&m.person.id);
    let (icon, color, words) = match m.trust {
        _ if m.invited => (None, k.c.text_muted, w.invited),
        _ if mine => (None, k.c.text_muted, w.you),
        Trust::Checked => (Some(&icons::SHIELD_CHECK), k.c.text_muted, w.checked),
        Trust::Unchecked => (None, k.c.text_muted, w.unchecked),
        Trust::Changed => (Some(&icons::WARNING), k.c.warning.fg, w.changed),
    };
    let words = if m.admin { format!("{words} · {}", w.admin) } else { words.into() };
    let small =
        |label| look.button(label).variant(ButtonVariant::Ghost).control_size(ControlSize::Small);
    let mut row = row()
        .key(m.person.id.to_string())
        .role("listitem")
        .label(format!("{}. {words}", m.person.name))
        .w_full()
        .min_h(48.0)
        .py(4.0)
        .gap(10.0)
        .items_center()
        .child(look.person(s, &m.person, 34.0))
        .child(
            col().grow(1.0).shrink().min_w(0.0).child(look.body(&*m.person.name).truncate()).child(
                row_of(icon.map(|i| look.icon(i, 14.0, color).a11y_hidden()))
                    .child(look.small(words).color(color).truncate().shrink()),
            ),
        );
    if mine {
        return row;
    }
    if !m.invited && m.trust != Trust::Checked {
        let id = m.person.id.clone();
        row = row.child(
            small(w.check)
                .on_press(move |s: &mut Window| s.ask(Ask::CheckPerson(id.clone())))
                .build(k)
                .key("check"),
        );
    }
    if open.kind == Kind::Group {
        let id = m.person.id.clone();
        row = row.child(
            look.icon_button(&icons::MORE, w.more)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut Window| s.member_menu = Some(id.clone()))
                .build(k)
                .key(format!("{}-trigger", menu_name(&m.person.id))),
        );
    }
    row
}

fn menu_name(who: &PersonId) -> String {
    format!("member-{who}")
}

/// What can be done about a member of a group.
pub fn menu(s: &Window, look: &Look, over: &mut Vec<El>) {
    let (Some(who), Some(open)) = (&s.member_menu, s.open()) else { return };
    let Some(m) = open.members.iter().find(|m| m.person.id == *who) else { return };
    let w = look.w;
    let sheet = |label: &str, icon, key: &str, sheet: Sheet| {
        MenuItem::new(label)
            .icon(icon)
            .key(key)
            .on_select(move |s: &mut Window| s.show(sheet.clone()))
    };
    let mut menu = Menu::new(menu_name(who))
        .label(&*m.person.name)
        .open(true)
        .min_width(190.0)
        .on_close(|s: &mut Window| s.member_menu = None);
    let mut above = false;
    if m.may_admin {
        let (id, on) = (who.clone(), !m.admin);
        let label = if on { w.make_admin } else { w.no_admin };
        menu = menu.item(MenuItem::new(label).icon(&icons::SHIELD).key("member-admin").on_select(
            move |s: &mut Window| {
                s.member_menu = None;
                s.ask_here(Ask::Admin(id.clone(), on));
            },
        ));
        above = true;
    }
    if open.may.remove {
        let remove = Sheet::Remove(m.person.clone());
        menu = menu.item(sheet(w.remove, &icons::CLOSE, "member-remove", remove));
        above = true;
    }
    if above {
        menu = menu.separator();
    }
    let block = if s.has_blocked(who) { w.unblock } else { w.block };
    let report = Sheet::Report { who: m.person.clone(), message: None };
    menu.item(sheet(block, &icons::BLOCK, "member-block", Sheet::Block(m.person.clone())))
        .item(sheet(w.report, &icons::FLAG, "member-report", report))
        .build_overlay(&look.k, over);
}

fn row_of(first: Option<El>) -> El {
    row().gap(4.0).items_center().children(first)
}

/// What a press on somebody who was found does.
#[derive(Clone, Copy, PartialEq)]
pub enum Pick {
    /// Go to our private chat.
    Talk,
    /// Put them in the new group, or take them out again.
    Gather,
    /// Ask them into the open chat.
    Invite,
}

/// A field, and under it whoever goes by that name.
pub fn finder(s: &Window, look: &Rc<Look>, pick: Pick, height: Option<f32>) -> El {
    let (k, w) = (&look.k, look.w);
    let words = s.form.find.text.trim();
    let mut field = TextInput::new(&s.form.find)
        .label(w.find_people)
        .placeholder(w.find_people)
        .leading_icon(&icons::SEARCH)
        .autocorrect(false)
        .spellcheck(false)
        .autocapitalize(rune::Autocapitalize::None)
        .on_edit(|s: &mut Window| &mut s.form.find)
        .on_change(|s: &mut Window, tx| s.find_typed(tx));
    if s.searching() {
        field = field.trailing(Spinner::new().size(16.0).build(k));
    }
    let found: Vec<_> = if words.is_empty() {
        Vec::new()
    } else {
        s.view.found.people.iter().map(|p| found(s, look, p, pick)).collect()
    };
    let hint = match (words.is_empty(), s.searching()) {
        (true, _) => Some(w.find_people_help),
        (false, true) if found.is_empty() => Some(w.searching),
        (false, false) if found.is_empty() => Some(w.nothing_found),
        _ => None,
    };
    let list = col().key("found").w_full();
    let list = match height {
        Some(height) => list.h(height).scroll(ScrollSpec::default()),
        None => list,
    };
    let list = match hint {
        Some(hint) => list.items_center().child(look.quiet(hint).pt(28.0)),
        None => list.child(
            col().w_full().role("listbox").label(w.find_people).focus_group().children(found),
        ),
    };
    col()
        .key("finder")
        .w_full()
        .gap(8.0)
        .child(field.build(k).key("find-people").w_full())
        .child(list)
}

fn found(s: &Window, look: &Look, p: &Person, pick: Pick) -> El {
    let (k, w) = (&look.k, look.w);
    let here = pick == Pick::Invite
        && s.open().is_some_and(|open| open.members.iter().any(|m| m.person.id == p.id));
    let chosen = pick == Pick::Gather && s.form.who.iter().any(|q| q.id == p.id);
    let row = row()
        .key(p.id.to_string())
        .role("option")
        .label(if here {
            format!("{}. {}", p.name, w.added)
        } else {
            format!("{}. {}", p.name, p.id)
        })
        .a11y_selected(chosen)
        .w_full()
        .h(52.0)
        .px(8.0)
        .gap(10.0)
        .items_center()
        .radius(k.radius.md)
        .child(look.person(s, p, 34.0))
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .child(look.body(&*p.name).truncate())
                .child(look.small(&*p.id.0).truncate_middle()),
        );
    if here {
        return row.child(look.small(w.added));
    }
    let row = if chosen { row.child(look.icon(&icons::CHECK, 20.0, k.c.text_accent)) } else { row };
    let person = p.clone();
    row.focusable(true).press_on_return().hover(k.c.hover).press(k.c.pressed).on_press(
        move |s: &mut Window, tx: &mut Tx| match pick {
            Pick::Talk => s.begin(Ask::StartPrivate(person.id.clone())),
            Pick::Gather => {
                if s.toggle_person(&person) {
                    // On to the next one.
                    s.form.find = field("");
                    tx.focus("find-people", false);
                }
            }
            Pick::Invite => {
                s.ask_here(Ask::Invite(person.id.clone()));
                s.hide();
            }
        },
    )
}
