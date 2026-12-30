//! What one does about a person: hear no more of them, or tell whoever runs the server. And for how
//! long a chat is not to disturb.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use rune::{El, col, el};
use rune_kit::TextArea;
use spjallapp_model::{Ask, ChatId, Millis, Mute, Person};

use crate::icons;
use crate::style::Look;
use crate::view::Edges;
use crate::window::{Sheet, Window};

const HOUR: Millis = 60 * 60 * 1000;

pub fn mute(s: &Window, look: &Look, chat: &ChatId, wide: f32, over: &mut Vec<El>) {
    let w = look.w;
    let known = s.view.chats.iter().find(|one| one.id == *chat);
    let (muted, until) = known.map_or((false, None), |chat| (chat.muted, chat.muted_until));
    let for_hours = |hours: Millis| move |now: Millis| Mute::Until(now + hours * HOUR);
    let one = |key: &'static str, label: &str, on: bool, how: Box<dyn Fn(Millis) -> Mute>| {
        let id = chat.clone();
        let icon = if key == "mute-no" { &icons::BELL } else { &icons::BELL_OFF };
        look.choice(icon, label, on, move |s: &mut Window| {
            let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
            s.ask(Ask::Mute(id.clone(), how(now.as_millis() as Millis)));
            s.back();
        })
        .key(key)
    };
    let rows = [
        one("mute-no", w.mute_no, !muted, Box::new(|_| Mute::No)),
        one("mute-hour", w.mute_hour, false, Box::new(for_hours(1))),
        one("mute-day", w.mute_day, false, Box::new(for_hours(8))),
        one("mute-week", w.mute_week, false, Box::new(for_hours(7 * 24))),
        one("mute-always", w.mute_always, muted && until.is_none(), Box::new(|_| Mute::Always)),
    ];
    let now =
        until.filter(|_| muted).map(|until| look.quiet(w.off_until(&look.now.until(until, w))));
    look.sheet("mute-sheet", w.notifications, wide.min(380.0), Some(Window::back))
        .child(
            col()
                .w_full()
                .gap(12.0)
                .children(now)
                .child(look.group(rows).role("listbox").label(w.notifications)),
        )
        .build(&look.k, over);
}

pub fn block(s: &Window, look: &Look, who: &Person, wide: f32, over: &mut Vec<El>) {
    let (k, w) = (&look.k, look.w);
    let on = !s.has_blocked(&who.id);
    let id = who.id.clone();
    let press = move |s: &mut Window| {
        s.ask(Ask::Block(id.clone(), on));
        s.back();
    };
    let (title, help, yes) = match on {
        true => (w.block_ask, w.block_help, look.danger(w.block)),
        false => (w.unblock_ask, w.unblock_help, look.primary(w.unblock)),
    };
    look.sheet("confirm", &format!("{title} {}?", who.name), wide.min(380.0), Some(Window::back))
        .role("alertdialog")
        .child(look.quiet(help).wrap())
        .buttons([
            look.button(w.cancel).on_press(Window::back).build(k).key("cancel"),
            yes.on_press(press).build(k).key("yes"),
        ])
        .build(k, over);
}

/// Everybody I do not want to hear from.
pub fn blocked(s: &Window, look: &Look, wide: f32, over: &mut Vec<El>) {
    let (k, w) = (&look.k, look.w);
    let rows = s.view.blocked.iter().map(|person| {
        let who = person.clone();
        look.row()
            .key(person.id.to_string())
            .role("listitem")
            .child(look.person(s, person, 34.0))
            .child(
                col()
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .child(look.body(&*person.name).truncate())
                    .child(look.small(&*person.id.0).truncate_middle()),
            )
            .child(
                look.button(w.unblock)
                    .control_size(rune_kit::ControlSize::Small)
                    .on_press(move |s: &mut Window| s.ask(Ask::Block(who.id.clone(), false)))
                    .build(k)
                    .key("unblock"),
            )
    });
    let body = if s.view.blocked.is_empty() {
        col().w_full().items_center().py(28.0).child(look.quiet(w.nobody_blocked))
    } else {
        look.group(rows).role("list").label(w.blocked)
    };
    look.sheet("blocked-sheet", w.blocked, wide.min(460.0), Some(Window::back))
        .page()
        .child(body)
        .build(k, over);
}

pub fn report(
    s: &Window,
    look: &Look,
    who: &Person,
    message: Option<&Arc<str>>,
    wide: f32,
    over: &mut Vec<El>,
) {
    let (k, w) = (&look.k, look.w);
    let why = TextArea::new(&s.form.about)
        .auto_grow(2, 6)
        .width(None)
        .label(w.report_why)
        .placeholder(w.report_why)
        .on_edit(|s: &mut Window| &mut s.form.about)
        .build(k)
        .key("why")
        .w_full();
    let help = if message.is_some() { w.report_message_help } else { w.report_help };
    let (person, message) = (who.clone(), message.cloned());
    let send = look
        .danger(w.report)
        .on_press(move |s: &mut Window| s.report(&person, message.clone()))
        .build(k)
        .key("yes");
    let title = match &s.sheet {
        Some(Sheet::Report { message: Some(_), .. }) => w.report_this.to_string(),
        _ => format!("{} {}?", w.report, who.name),
    };
    look.sheet("report-sheet", &title, wide.min(420.0), Some(Window::back))
        .child(col().w_full().gap(12.0).child(look.quiet(help).wrap()).child(why))
        .buttons([look.button(w.cancel).on_press(Window::back).build(k).key("cancel"), send])
        .build(k, over);
}

pub fn reported(s: &Window, look: &Look, who: &Person, wide: f32, over: &mut Vec<El>) {
    let (k, w) = (&look.k, look.w);
    let person = who.clone();
    let block = (!s.has_blocked(&who.id)).then(|| {
        look.button(&format!("{} {}", w.block, who.name))
            .on_press(move |s: &mut Window| s.show(Sheet::Block(person.clone())))
            .build(k)
            .key("block")
    });
    let done = look.primary(w.done).on_press(Window::back).build(k).key("yes");
    look.sheet("reported-sheet", w.reported, wide.min(380.0), Some(Window::back))
        .child(look.quiet(w.reported_help).wrap())
        .buttons([block, Some(done)].into_iter().flatten())
        .build(k, over);
}

/// Where one would write to somebody who is blocked.
pub fn instead(look: &Look, who: &Person, edges: Edges) -> El {
    let (k, w) = (&look.k, look.w);
    let id = who.id.clone();
    let note = col()
        .key("blocked-here")
        .w_full()
        .items_center()
        .gap(8.0)
        .padding(14.0)
        .radius(k.radius.xl)
        .fill(look.bubble(false))
        .child(look.quiet(w.blocked_here).wrap().align(rune::Align::Center))
        .child(
            look.button(w.unblock)
                .on_press(move |s: &mut Window| s.ask(Ask::Block(id.clone(), false)))
                .build(k)
                .key("unblock"),
        );
    el().w_full()
        .pl(12.0 + edges.left)
        .pr(12.0 + edges.right)
        .pt(2.0)
        .pb(12.0 + edges.bottom)
        .child(note)
}
