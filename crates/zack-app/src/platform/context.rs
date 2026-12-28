//! Right-click menus. The system draws them on macOS and Windows. Linux has no menu of its own, so
//! there we draw the same entries.
//!
//! ```ignore
//! context::menu(row, move |s| vec![
//!     Entry::act("Open", Act::Open(id.clone())).keys("enter"),
//!     Entry::act("Copy link", Act::CopyLink(id.clone())),
//!     Entry::Line,
//!     Entry::more("Status", statuses(s, &id)),
//!     Entry::act("Discard", Act::Discard(id.clone())).danger(),
//! ])
//! ```
use crate::state::{Act, State};
use crate::theme::Tokens;
use crate::views::widgets::*;
use rune::{
    El, Key, KeyEvent, PopupAnchor, PopupEntry, PopupItem, PopupMenu, PopupMenuRequest, Tx, col,
    el, row,
};

pub enum Entry {
    Act {
        title: String,
        act: Act,
        keys: Option<&'static str>,
        on: bool,
        off: bool,
        danger: bool,
    },
    Line,
    More(String, Vec<Entry>),
}
impl Entry {
    pub fn act(title: impl Into<String>, act: Act) -> Self {
        Self::Act {
            title: title.into(),
            act,
            keys: None,
            on: false,
            off: false,
            danger: false,
        }
    }
    pub fn more(title: impl Into<String>, entries: Vec<Entry>) -> Self {
        Self::More(title.into(), entries)
    }
    /// The key that does the same, as Rune spells it: `enter`, `mod+k`, `shift+v`.
    pub fn keys(mut self, k: &'static str) -> Self {
        if let Self::Act { keys, .. } = &mut self {
            *keys = Some(k);
        }
        self
    }
    /// The current value of a choice.
    pub fn checked(mut self, yes: bool) -> Self {
        if let Self::Act { on, .. } = &mut self {
            *on = yes;
        }
        self
    }
    pub fn enabled(mut self, yes: bool) -> Self {
        if let Self::Act { off, .. } = &mut self {
            *off = !yes;
        }
        self
    }
    pub fn danger(mut self) -> Self {
        if let Self::Act { danger, .. } = &mut self {
            *danger = true;
        }
        self
    }
}

/// Opens `entries` on a right-click, on Shift F10 and on the Menu key.
pub fn menu(e: El, entries: impl Fn(&State) -> Vec<Entry> + 'static) -> El {
    e.on_secondary_press(move |s: &mut State, at, tx: &mut Tx| {
        open(tx, entries(s), (at.x, at.y));
    })
}
/// The same menu on a button: `at` is the key of the element it hangs on.
pub fn open(tx: &mut Tx, entries: Vec<Entry>, at: impl Into<PopupAnchor>) {
    let mut acts = vec![];
    let menu = build(entries, &mut acts);
    if acts.is_empty() {
        return;
    }
    tx.popup_menu(menu, at, move |s: &mut State, id, tx| {
        let act = id
            .and_then(|id| id.parse::<usize>().ok())
            .and_then(|n| acts.get(n).cloned());
        if let Some(act) = act {
            s.pointer = true;
            s.run(act, tx);
        }
    });
}
/// Ids are positions in `acts`, so two entries may share a title.
fn build(entries: Vec<Entry>, acts: &mut Vec<Act>) -> PopupMenu {
    entries.into_iter().fold(PopupMenu::new(), |m, e| match e {
        Entry::Line => m.separator(),
        Entry::More(title, inner) => {
            let inner = build(inner, acts);
            m.submenu(title, inner)
        }
        Entry::Act {
            title,
            act,
            keys,
            on,
            off,
            danger,
        } => {
            let mut i = PopupItem::new(acts.len().to_string(), title)
                .checked(on)
                .enabled(!off)
                .destructive(danger);
            if let Some(k) = keys.and_then(|k| k.parse().ok()) {
                i = i.key_equivalent(k);
            }
            acts.push(act);
            m.item(i)
        }
    })
}

/// A menu we draw ourselves, and the entry the arrow keys are on.
pub struct Open {
    menu: PopupMenuRequest,
    at: Option<usize>,
}
impl Open {
    /// Ids of everything that can be picked, top to bottom.
    fn ids(&self) -> Vec<String> {
        fn walk(entries: &[PopupEntry], out: &mut Vec<String>) {
            for e in entries {
                match e {
                    PopupEntry::Item(i) if i.is_enabled() => out.push(i.id().to_string()),
                    PopupEntry::Submenu { menu, .. } => walk(menu.entries(), out),
                    _ => {}
                }
            }
        }
        let mut out = vec![];
        walk(self.menu.menu().entries(), &mut out);
        out
    }
}

/// `App::on_popup_menu`: Linux asks us to draw every context menu, those of text fields too.
pub(super) fn fallback(s: &mut State, menu: PopupMenuRequest, _: &mut Tx) {
    s.shell.menu = Some(Open { menu, at: None });
}

/// Arrows, Enter and Esc while such a menu is open. It takes every key, as a menu does.
pub fn keys(s: &mut State, e: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(open) = s.shell.menu.as_mut().filter(|m| m.menu.is_open()) else {
        return false;
    };
    let ids = open.ids();
    let n = ids.len();
    tx.instant();
    match &e.key {
        Key::Down if n > 0 => open.at = Some(open.at.map_or(0, |a| (a + 1) % n)),
        Key::Up if n > 0 => open.at = Some(open.at.map_or(n - 1, |a| (a + n - 1) % n)),
        Key::Enter => {
            if let Some(id) = open.at.and_then(|a| ids.get(a)) {
                tx.resolve_popup_menu(Some(id));
            }
        }
        Key::Escape => tx.resolve_popup_menu(None),
        _ => {}
    }
    true
}

/// The menu we draw ourselves, on top of everything.
pub fn view(s: &State, size: (f32, f32)) -> Option<El> {
    let open = s.shell.menu.as_ref().filter(|m| m.menu.is_open())?;
    let t = &s.t;
    let on = open.at.and_then(|a| open.ids().into_iter().nth(a));
    let (rows, height) = lines(t, open.menu.menu().entries(), 0, on.as_deref());
    let at = open.menu.point();
    let width = open.menu.min_width().max(200.0);
    // Below and right of the pointer, or as far as the window goes.
    let x = at.x.min(size.0 - width - 8.0).max(8.0);
    let y = at.y.min(size.1 - height - 16.0).max(8.0);
    let e = crate::views::widgets::overlay(t, col())
        .key("context-menu")
        .w(width)
        .max_h(size.1 - 16.0)
        .padding(4.0)
        .scroll(rune::ScrollSpec::default())
        .role("menu")
        .label("Menu")
        .children(rows)
        .modal_tx(true, |_: &mut State, tx: &mut Tx| {
            tx.resolve_popup_menu(None)
        });
    Some(e.absolute(x, y))
}
/// Submenus stand open and indented: one click less, and nothing to aim at.
fn lines(t: &Tokens, entries: &[PopupEntry], deep: usize, on: Option<&str>) -> (Vec<El>, f32) {
    let (mut out, mut high) = (vec![], 0.0);
    let pad = 8.0 + 12.0 * deep as f32;
    for e in entries {
        match e {
            PopupEntry::Separator => {
                high += 9.0;
                out.push(el().h(1.0).mx(4.0).my(4.0).fill(t.line));
            }
            PopupEntry::Submenu { title, menu, .. } => {
                high += 24.0;
                out.push(
                    row()
                        .h(24.0)
                        .pl(pad)
                        .items_center()
                        .child(txt(title, META, t.ink3)),
                );
                let (rows, h) = lines(t, menu.entries(), deep + 1, on);
                high += h;
                out.extend(rows);
            }
            PopupEntry::Item(i) => {
                high += 28.0;
                let ink = match (i.is_enabled(), i.is_destructive()) {
                    (false, _) => t.ink3,
                    (_, true) => t.blocked.glyph,
                    _ => t.ink,
                };
                let mut r = row()
                    .key(format!("context-{}", i.id()))
                    .h(28.0)
                    .pl(pad)
                    .pr(8.0)
                    .gap(10.0)
                    .items_center()
                    .radius(6.0)
                    .role("menuitem")
                    .checked(i.is_checked())
                    .label(i.title())
                    .child(cut(i.title(), BODY, ink).grow(1.0));
                if on == Some(i.id()) {
                    r = r.fill(t.selected);
                }
                if i.is_checked() {
                    r = r.child(ic(&crate::icons::CHECK, 14.0, t.ink3));
                } else if let Some(k) = i.key_equivalent_shortcut() {
                    r = r.child(txt(k.to_string(), num(KEY), t.ink3));
                }
                if i.is_enabled() {
                    let id = i.id().to_string();
                    r = r
                        .hover_fill(t.hover)
                        .on_press(move |_: &mut State, tx: &mut Tx| {
                            tx.resolve_popup_menu(Some(&id))
                        });
                }
                out.push(focusable(r, t));
            }
            _ => {}
        }
    }
    (out, high)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{App, AppSpec, Env, Mods, Runtime};

    fn ui() -> Runtime<State> {
        fn view(s: &State, cx: &mut rune::Cx<State>) -> El {
            let row = el().key("row").size(200.0, 40.0).fill(s.t.panel);
            let row = menu(row, |_| {
                vec![
                    Entry::act("Open", Act::Open("Z-42".into())).keys("enter"),
                    Entry::act("Gone", Act::Close).enabled(false),
                    Entry::Line,
                    Entry::more(
                        "Side",
                        vec![Entry::act("Wiki", Act::Go(crate::state::Screen::Wiki))],
                    ),
                    Entry::act("Discard", Act::Mini).danger(),
                ]
            });
            col()
                .size(800.0, 600.0)
                .child(row)
                .children(super::view(s, cx.window_size()))
        }
        App::new(AppSpec::new("t", (800.0, 600.0), State::mock, view))
            .in_window_popup_menus(true)
            .on_popup_menu(fallback)
            .on_key_capture(keys)
            .headless_runtime((800.0, 600.0), Env::new(true, 1.0))
    }
    fn open(rt: &mut Runtime<State>) {
        rt.frame(0.0);
        rt.update(|_, tx: &mut Tx| {
            let entries = vec![
                Entry::act("Open", Act::Open("Z-42".into())),
                Entry::act("Gone", Act::Close).enabled(false),
                Entry::more("Side", vec![Entry::act("Discard", Act::Mini).danger()]),
            ];
            super::open(tx, entries, (780.0, 590.0));
        });
        rt.frame(0.1);
        rt.frame(0.2);
    }

    #[test]
    fn the_menu_we_draw_stays_in_the_window_and_answers_the_keyboard() {
        let mut rt = ui();
        open(&mut rt);
        let r = rt
            .elements()
            .into_iter()
            .find(|e| e.path.ends_with("context-menu"));
        let [x, y, w, h] = r.expect("no menu").rect;
        assert!(x + w <= 800.0 && y + h <= 600.0, "{x} {y} {w} {h}");
        // Past the disabled entry, into the submenu.
        for key in [Key::Down, Key::Down, Key::Enter] {
            rt.key(KeyEvent {
                key,
                mods: Mods::default(),
            });
            rt.frame(0.3);
        }
        rt.frame(0.4);
        assert!(rt.state.mini && rt.state.open.is_none());
        open(&mut rt);
        rt.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        });
        rt.frame(0.5);
        assert!(super::view(&rt.state, (800.0, 600.0)).is_none());
    }
}
