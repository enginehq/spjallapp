//! The window as a whole: which panes there are and what stands over them.

use std::rc::Rc;

use rune::{Cx, El, LiveRegion, col, el, row};
use rune_kit::KitCx;
use spjallapp_model::{Line, Stage};

use crate::style::{DETAILS, LIST, Look, NARROW, ROOMY};
use crate::window::Window;
use crate::{
    call, chat, composer, details, emoji, full, icons, line, list, lock, people, sheets, sidebar,
    sign_in,
};

/// Space that the system needs at the edges: rounded corners, a camera, the keyboard.
#[derive(Clone, Copy, Default)]
pub struct Edges {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
    /// The window's own buttons in the top bar.
    pub leading: f32,
    pub trailing: f32,
}

pub fn view(s: &Window, cx: &mut Cx<Window>) -> El {
    cx.with_kit(&s.kit, |cx| {
        cx.focus_ring(2.0, 1.0, cx.kit().c.border_focus);
        let safe = if s.as_phone { [59.0, 0.0, 34.0, 0.0] } else { cx.safe_area() };
        let look = Rc::new(Look::new(cx, s.theme, safe));
        whole(s, cx, &look, safe)
    })
}

fn whole(
    s: &Window,
    cx: &mut Cx<Window>,
    look: &Rc<Look>,
    [top, right, bottom, left]: [f32; 4],
) -> El {
    let c = &look.k.c;
    let (width, height) = cx.window_size();
    let chrome = if s.as_phone { Default::default() } else { cx.chrome_insets() };
    let edges = Edges {
        top,
        right,
        bottom: bottom.max(cx.keyboard_inset()),
        left,
        leading: chrome.leading,
        trailing: chrome.trailing,
    };
    let root = col()
        .key("spjallapp")
        .w_full()
        .h_full()
        .fill(c.bg_base)
        .on_window_focus(|s: &mut Window, on, _| s.became_active(on));

    let Stage::Ready { me, .. } = &s.view.stage else {
        return root.child(sign_in::view(s, look, edges, width));
    };

    if s.is_locked() {
        let mut over = Vec::new();
        call::ringing(s, look, edges.top + chrome.height.max(0.0), width, &mut over);
        return root.child(lock::view(s, look, edges, (width, height))).children(over);
    }
    let narrow = width < NARROW;
    s.narrow.set(narrow);
    let sidebar = if narrow { 0.0 } else { s.theme().sidebar.width(width - left) };
    // The other two get what the list does not take.
    let roomy = !narrow && width - sidebar >= ROOMY - LIST;
    s.roomy.set(roomy);
    s.touch.set(look.touch);
    let mut over = Vec::new();
    let full = s.full.as_ref().and_then(|full| Some((full, s.call_here()?)));
    let mut panes = row().key("panes").w_full().grow(1.0).min_h(0.0);
    if let Some((full, call)) = full {
        let bar = chrome.height.max(0.0);
        panes = panes.child(full::view(s, look, call, full, edges, bar, (width, height)));
    }
    if full.is_none() && if narrow { s.picked.is_none() } else { sidebar > 0.0 } {
        let own = Edges {
            right: if narrow { right } else { 0.0 },
            trailing: if narrow { edges.trailing } else { 0.0 },
            ..edges
        };
        let wide = if narrow { width } else { sidebar + left };
        panes = panes.child(list::view(s, look, me, own, wide));
    }
    if full.is_none() && (!narrow || s.picked.is_some()) {
        let beside = s.details && s.open().is_some() && roomy;
        let list = if sidebar > 0.0 { sidebar + left } else { 0.0 };
        let taken = list + if beside { DETAILS + right } else { 0.0 };
        let mut own = edges;
        if list > 0.0 {
            (own.left, own.leading) = (0.0, (edges.leading - list).max(0.0));
        }
        if beside {
            (own.right, own.trailing) = (0.0, 0.0);
        }
        let pane = (width - taken, height);
        if s.details && !beside && s.open().is_some() {
            panes = panes.child(details::view(s, look, own, pane.0, true));
        } else {
            panes = panes.child(chat::view(s, look, own, pane, narrow));
        }
        if beside {
            let own = Edges { left: 0.0, leading: 0.0, ..edges };
            panes = panes.child(details::view(s, look, own, DETAILS + right, false));
        }
    }
    if full.is_none() && sidebar > 0.0 {
        panes = panes.child(sidebar::edge(s, look, sidebar + left, width - left));
    }
    line::menu(s, look, &mut over);
    list::menu(s, look, &mut over);
    people::menu(s, look, &mut over);
    composer::menu(s, look, &mut over);
    emoji::picker(s, look, &mut over);
    let sheet = over.len() + 1;
    sheets::view(s, cx, look, (width, height), &mut over);
    // A tall one keeps clear of a phone's clock and camera. What comes first is the shade behind it.
    if look.touch && !look.phone && sheet < over.len() {
        let layer = over.remove(sheet).pt(edges.top.max(16.0)).pb(edges.bottom.max(16.0));
        over.insert(sheet, layer);
    }
    call::ringing(s, look, edges.top + chrome.height.max(0.0), width, &mut over);

    root.child(panes).children(trouble(s, look, edges)).children(over)
}

/// Something went wrong that belongs to no message.
fn trouble(s: &Window, look: &Look, edges: Edges) -> Option<El> {
    let words = s.trouble()?;
    let k = &look.k;
    let toast = row()
        .key("trouble")
        .role("alert")
        .live_region(LiveRegion::Assertive)
        .max_w(520.0)
        .shrink()
        .pl(14.0)
        .pr(6.0)
        .py(6.0)
        .gap(10.0)
        .items_center()
        .radius(k.radius.lg)
        .fill(k.c.layer_01)
        .border(1.0, k.c.danger.border)
        .shadow(6.0, 24.0, rune::Color::BLACK.alpha(0.22))
        .child(look.icon(&icons::WARNING, 20.0, k.c.danger.icon).a11y_hidden())
        .child(look.body(words).wrap().shrink())
        .child(
            look.icon_button(&icons::CLOSE, look.w.close)
                .on_press(Window::dismiss)
                .build(k)
                .key("dismiss"),
        );
    Some(
        el().key("trouble-place")
            .pin(Some(16.0), None, Some(16.0), Some(edges.bottom + 88.0))
            .justify_center()
            .child(toast),
    )
}

/// Whether the server is there, only while it is not.
pub fn connection(s: &Window, look: &Look) -> Option<El> {
    let (words, bad) = match s.view.line {
        Line::Online => return None,
        Line::Connecting => (look.w.connecting, false),
        Line::Offline => (look.w.offline, true),
    };
    let c = if bad { look.k.c.warning.fg } else { look.k.c.text_muted };
    Some(
        row()
            .key("connection")
            .role("status")
            .live_region(LiveRegion::Polite)
            .w_full()
            .px(16.0)
            .pb(8.0)
            .gap(8.0)
            .items_center()
            .child(rune_kit::Spinner::new().size(14.0).color(c).build(&look.k))
            .child(look.small(words).color(c)),
    )
}
