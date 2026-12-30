//! Names to choose from while somebody writes an @ in a group.

use rune::{El, Key, KeyEvent, Tx, col, el, row};
use spjallapp_model::{Kind, Person, Stage};

use crate::style::Look;
use crate::view::Edges;
use crate::window::Window;

const MOST: usize = 5;

/// Where the @ is that is being written, and what has been written after it.
fn begun(text: &str, caret: usize) -> Option<(usize, &str)> {
    let before = text.get(..caret)?;
    let at = before.rfind('@')?;
    // Not in the middle of an address.
    if before[..at].chars().next_back().is_some_and(char::is_alphanumeric) {
        return None;
    }
    let name = &before[at + 1..];
    (!name.contains('\n') && name.chars().count() < 40).then_some((at, name))
}

/// The beginning of a name, or of a later part of it.
fn fits(name: &str, written: &str) -> bool {
    let (name, written) = (name.to_lowercase(), written.to_lowercase());
    name.starts_with(&written)
        || name.match_indices(' ').any(|(at, _)| name[at + 1..].starts_with(&written))
}

fn names(s: &Window) -> Option<(usize, Vec<Person>)> {
    let open = s.open().filter(|open| open.kind == Kind::Group)?;
    let Stage::Ready { me, .. } = &s.view.stage else { return None };
    let edit = &s.draft().text;
    if edit.is_composing() || edit.anchor != edit.focus {
        return None;
    }
    let (at, written) = begun(&edit.text, edit.focus)?;
    if s.mention.1 == Some(at) {
        return None;
    }
    let others = open.members.iter().filter(|m| !m.invited && m.person.id != me.id);
    let some = others.filter(|m| fits(&m.person.name, written)).take(MOST);
    let some: Vec<_> = some.map(|m| m.person.clone()).collect();
    (!some.is_empty()).then_some((at, some))
}

fn choose(s: &mut Window, at: usize, person: &Person, tx: &mut Tx) {
    let draft = s.draft_mut();
    let caret = draft.text.focus;
    if at < caret && caret <= draft.text.text.len() {
        (draft.text.anchor, draft.text.focus) = (at, caret);
        draft.text.insert(&format!("@{} ", person.name));
        draft.text.focused = true;
    }
    // Another name may begin with this one.
    s.mention = (0, Some(at));
    s.typed(tx);
    tx.focus("write", false);
}

/// The keys that go through the names. Whether this was one of them.
pub fn key(s: &mut Window, key: &KeyEvent, tx: &mut Tx) -> bool {
    if key.mods != rune::Mods::default() {
        return false;
    }
    if !matches!(key.key, Key::Up | Key::Down | Key::Enter | Key::Tab | Key::Escape) {
        return false;
    }
    let Some((at, names)) = names(s) else { return false };
    let now = s.mention.0.min(names.len() - 1);
    match key.key {
        Key::Up => s.mention.0 = (now + names.len() - 1) % names.len(),
        Key::Down => s.mention.0 = (now + 1) % names.len(),
        Key::Escape => s.mention.1 = Some(at),
        _ => choose(s, at, &names[now], tx),
    }
    true
}

pub fn view(s: &Window, look: &Look, edges: Edges) -> Option<El> {
    let (at, names) = names(s)?;
    let c = &look.k.c;
    let now = s.mention.0.min(names.len() - 1);
    let rows = names.into_iter().enumerate().map(|(i, person)| {
        let line = row()
            .key(format!("mention {}", person.id))
            .role("option")
            .label(&*person.name)
            .a11y_selected(i == now)
            .w_full()
            .h(if look.touch { 44.0 } else { 36.0 })
            .px(10.0)
            .gap(10.0)
            .items_center()
            .radius(look.k.radius.md)
            .hover(c.hover)
            .press(c.pressed)
            .child(look.person(s, &person, 24.0))
            .child(look.body(&*person.name).truncate().shrink())
            .on_press(move |s: &mut Window, tx: &mut Tx| choose(s, at, &person, tx));
        // A finger points at what it wants.
        if i == now && !look.touch { line.fill(look.bubble(true)) } else { line }
    });
    let list = col()
        .key("mentions")
        .role("listbox")
        .label(look.w.members)
        .w_full()
        .max_w(360.0)
        .padding(5.0)
        .radius(look.k.radius.xl)
        .fill(c.layer_01)
        .border(1.0, c.border_base)
        .children(rows);
    Some(el().w_full().pl(12.0 + edges.left).pr(12.0 + edges.right).pb(4.0).child(list))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_at_begins_a_name_but_not_in_an_address() {
        assert_eq!(begun("@", 1), Some((0, "")));
        assert_eq!(begun("hi @An", 6), Some((3, "An")));
        assert_eq!(begun("hi @An", 4), Some((3, "")));
        assert_eq!(begun("anna@example.org", 16), None);
        assert_eq!(begun("@Anna\nhello", 11), None);
        assert_eq!(begun("nothing", 7), None);
    }

    #[test]
    fn any_part_of_a_name_finds_it() {
        assert!(fits("Þórdís Ósk", "þó"));
        assert!(fits("Þórdís Ósk", "ós"));
        assert!(!fits("Anna", "nna"));
        assert!(fits("Anna", ""));
    }
}
