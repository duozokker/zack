//! Keyboard. Every shortcut ends in the same [`Act`] a click would send, and lands in the next frame.
use crate::model::*;
use crate::signin::Step;
use crate::state::contacts::ContactAct;
use crate::state::*;
use crate::theme::{Accent, Theme};
use rune::{Key, KeyEvent, KeyFallback, Mods, Tx};

enum K<'a> {
    Char(&'a str),
    Enter,
    Esc,
    Up,
    Down,
    Left,
    Right,
    Tab,
    Other,
}
fn key(e: &KeyEvent) -> K<'_> {
    match &e.key {
        Key::Text(t) => K::Char(t),
        Key::Enter => K::Enter,
        Key::Escape => K::Esc,
        Key::Up => K::Up,
        Key::Down => K::Down,
        Key::Left => K::Left,
        Key::Right => K::Right,
        Key::Tab => K::Tab,
        _ => K::Other,
    }
}
/// J and ↓ are 1, K and ↑ are -1.
fn step(k: &K) -> i32 {
    match k {
        K::Down | K::Char("j" | "J") => 1,
        K::Up | K::Char("k" | "K") => -1,
        _ => 0,
    }
}
fn digit(k: &K) -> Option<usize> {
    match k {
        K::Char(c) => c.parse::<usize>().ok().filter(|n| (1..=9).contains(n)),
        _ => None,
    }
}

/// Fields in which Enter starts a new line.
const LINES: [&str; 3] = ["new-details", "issue-desc", "block-edit"];
/// Whether this key runs a command here. A held key may type and move, but it runs nothing twice:
/// Enter would answer one question after the other.
fn commands(s: &State, k: &K, e: &KeyEvent, tx: &Tx) -> bool {
    // These layers take the keys themselves, whatever field lies behind them.
    let layer = matches!(
        s.ov,
        Some(Overlay::Menu(_) | Overlay::Peek { .. } | Overlay::Theme | Overlay::Keys)
    );
    if e.is_command('k') {
        true
    } else if tx.text_focused() && !layer {
        let line = tx.focused().is_some_and(|f| LINES.contains(&f));
        matches!(k, K::Esc) || (matches!(k, K::Enter) && (e.mods.cmd || !line))
    } else {
        step(k) == 0 && !matches!(k, K::Left | K::Right | K::Tab | K::Other)
    }
}
/// A layer uses up every key. One that was meant for the question behind it says so.
fn behind(s: &mut State, k: &K, tx: &mut Tx) -> bool {
    let answers = digit(k).is_some() || matches!(k, K::Enter | K::Char("e" | "E" | "h" | "H"));
    if answers && s.screen == Screen::Inbox && s.open.is_none() {
        s.tell_covered(tx);
    }
    true
}

/// The only keys that go through while a broken-off reply holds the keyboard: they close or hide the
/// window, or are nothing but a modifier or a lock. Any other key does nothing, known here or not.
fn passes(e: &KeyEvent, tx: &Tx) -> bool {
    let window = matches!(
        tx.key_fallback(),
        Some(KeyFallback::Close | KeyFallback::Minimize | KeyFallback::WindowMenu)
    );
    let app = matches!(e.key, Key::Command('q' | 'w' | 'h' | 'm'));
    let alone = matches!(
        e.key,
        Key::Modifier { .. } | Key::CapsLock | Key::NumLock | Key::ScrollLock
    );
    window || app || alone
}

/// `on_key_capture`: true means the key is used up.
pub fn capture(s: &mut State, e: &KeyEvent, tx: &mut Tx) -> bool {
    let k = key(e);
    if s.ov.is_none()
        && let Some(w) = &s.welcome
    {
        let idle = matches!(w.step, Step::Ready | Step::Failed(_));
        let act = match k {
            K::Enter if idle && tx.focused().is_none() => Act::SignIn,
            K::Esc if !idle || s.live.is_some() => Act::SignInCancel,
            _ => return false,
        };
        s.pointer = false;
        tx.instant();
        s.run(act, tx);
        return true;
    }
    if s.broken().is_some() && !passes(e, tx) {
        tx.instant();
        if matches!(k, K::Esc) && e.mods == Mods::default() && !tx.key_repeat() {
            s.go_on();
        } else {
            s.held_back(e.is_command('c'), tx);
        }
        return true;
    }
    // Somebody was writing, and the field is gone. What they go on typing is no command.
    let chord = e.mods.cmd || e.mods.ctrl || e.mods.alt;
    let letter = matches!(k, K::Char(_));
    let moves = step(&k) != 0 || matches!(k, K::Left | K::Right);
    if !matches!(k, K::Other)
        && !chord
        && !passes(e, tx)
        && s.astray(letter, matches!(k, K::Esc), moves, tx)
    {
        return true;
    }
    // A menu went away under the finger: the key that was meant for it lands nowhere. A key that is
    // still held does not count as that one.
    if s.menu_lost && !matches!(k, K::Other) && !passes(e, tx) {
        s.menu_lost = tx.key_repeat();
        let arrow = matches!(k, K::Up | K::Down | K::Left | K::Right);
        let aimed = arrow || matches!(k, K::Enter | K::Esc) || digit(&k).is_some();
        if aimed && !tx.text_focused() {
            return true;
        }
    }
    if tx.key_repeat() && commands(s, &k, e, tx) {
        return true;
    }
    let mut go = |s: &mut State, a: Act| {
        s.pointer = false;
        tx.instant();
        s.run(a, tx);
        true
    };
    if e.is_command('k') {
        let open = matches!(s.ov, Some(Overlay::Palette { .. }));
        return go(
            s,
            if open {
                Act::CloseOverlay
            } else {
                Act::Palette
            },
        );
    }
    if let Some(ov) = s.ov.clone() {
        if matches!(k, K::Esc) {
            // Let the drawn dialog handle Escape with the same guard as its buttons.
            if matches!(ov, Overlay::Conflict(_)) {
                return false;
            }
            return go(s, Act::CloseOverlay);
        }
        return overlay(s, ov, &k, e, tx);
    }
    if s.screen == Screen::Wiki && s.open.is_none() && s.wiki_key(e, tx) {
        return true;
    }
    if tx.text_focused() {
        // Enter is handled by the field itself. Everything else is typing.
        if matches!(k, K::Esc) {
            tx.instant();
            tx.blur();
            s.commit_inspector();
            s.refresh_drafts();
            return true;
        }
        return false;
    }
    if e.mods.cmd || e.mods.ctrl || e.mods.alt {
        return false;
    }
    // A focused button keeps its own Enter and Space.
    let on_button = tx.focused().is_some() && matches!(k, K::Enter | K::Char(" "));
    if on_button {
        return false;
    }
    // The team sheet is a layer like the others: what lies behind it takes no keys.
    if s.team && !matches!(k, K::Esc | K::Left | K::Right | K::Tab | K::Other) {
        return behind(s, &k, tx);
    }
    let now = tx.clock();
    if s.chord_take(now)
        && let K::Char(c) = &k
    {
        let to = match c.to_lowercase().as_str() {
            "i" => Some(Screen::Inbox),
            "m" => Some(Screen::My),
            "a" => Some(Screen::Issues),
            "p" => Some(Screen::Projects),
            "v" => Some(Screen::Views),
            "w" => Some(Screen::Wiki),
            "k" => Some(Screen::Agents),
            _ => None,
        };
        if let Some(to) = to {
            tx.instant();
            s.pointer = false;
            s.run(Act::Go(to), tx);
            return true;
        }
    }
    let mut go = |s: &mut State, a: Act| {
        s.pointer = false;
        tx.instant();
        s.run(a, tx);
        true
    };
    match &k {
        K::Char("V") if e.mods.shift => return go(s, Act::ThemePicker),
        K::Char("g" | "G") => {
            s.chord_start(now);
            return true;
        }
        K::Char("[") => return go(s, Act::Mini),
        K::Char("c" | "C") => return go(s, Act::New(String::new())),
        K::Char("z" | "Z") => return go(s, Act::Undo { sure: false }),
        K::Char("?") => return go(s, Act::Shortcuts),
        K::Esc => {
            let a = if s.sure.is_some() {
                Act::Sure(None)
            } else if s.team {
                Act::Team
            } else if s.open.is_some() {
                Act::Close
            } else if s.on_contacts() && s.contacts.open.is_some() {
                Act::Contact(ContactAct::Close)
            } else if !s.sel.is_empty() {
                Act::Unselect
            } else if s.proj.is_some() {
                Act::Go(Screen::Projects)
            } else {
                return false;
            };
            return go(s, a);
        }
        _ => {}
    }
    if s.screen == Screen::Inbox && s.open.is_none() {
        return inbox(s, &k, tx);
    }
    if s.on_contacts() && s.open.is_none() {
        return contacts(s, &k, tx);
    }
    if s.on_roadmap() && s.open.is_none() {
        let to = match k {
            K::Char("+" | "=") => s.span.zoom(1.5, 0.5),
            K::Char("-") => s.span.zoom(1.0 / 1.5, 0.5),
            K::Left | K::Right => {
                let by = s.span.days / if matches!(k, K::Left) { -4.0 } else { 4.0 };
                s.span.pan(by)
            }
            _ => return false,
        };
        s.show_span(to);
        tx.instant();
        return true;
    }
    if s.is_list() {
        return list(s, &k, e.mods.shift, tx);
    }
    // An issue can be open over any screen.
    s.open.is_some() && issue(s, &k, tx)
}

fn overlay(s: &mut State, ov: Overlay, k: &K, e: &KeyEvent, tx: &mut Tx) -> bool {
    let mut go = |s: &mut State, a: Act| {
        s.pointer = false;
        tx.instant();
        s.run(a, tx);
        true
    };
    let turn =
        |sel: usize, n: usize, down: bool| (sel + if down { 1 } else { n.max(1) - 1 }) % n.max(1);
    match ov {
        Overlay::Palette { pick } => match k {
            K::Down | K::Up => {
                let all = s.result_ids();
                let down = matches!(k, K::Down);
                // Nothing is marked when the marked result went away. Then it starts at an end.
                let at = all.iter().position(|id| *id == pick);
                let at = at.unwrap_or(if down { all.len().max(1) - 1 } else { 0 });
                if let Some(pick) = all.get(turn(at, all.len(), down)).cloned() {
                    tx.instant();
                    tx.scroll_into_view(format!("pal-{pick}"));
                    s.ov = Some(Overlay::Palette { pick });
                }
                true
            }
            K::Enter => go(s, Act::PaletteRun(pick)),
            K::Tab => true,
            _ => false,
        },
        Overlay::Menu(mut m) => {
            match k {
                K::Down | K::Up => {
                    m.sel = turn(m.sel, m.items.len(), matches!(k, K::Down));
                    tx.instant();
                    tx.scroll_into_view(format!("menu-{}", m.sel));
                    s.ov = Some(Overlay::Menu(m));
                }
                K::Enter => s.menu_key(m.sel, tx),
                _ => {
                    if let Some(n) = digit(k).filter(|n| *n <= m.items.len()) {
                        s.menu_key(n - 1, tx);
                    }
                }
            }
            true
        }
        Overlay::Peek { id } => match k {
            K::Char(" ") => go(s, Act::CloseOverlay),
            K::Enter => go(s, Act::Open(id)),
            _ => {
                let d = step(k);
                if d != 0 {
                    let o = s.ordered();
                    let at = o.iter().position(|x| x.id == id).map(|n| n as i32 + d);
                    let next = at.and_then(|n| o.get(usize::try_from(n).ok()?));
                    if let Some(next) = next.map(|i| i.id.clone()) {
                        s.go_to(next.clone());
                        s.ov = Some(Overlay::Peek { id: next.clone() });
                        tx.instant();
                        tx.scroll_into_view(format!("row-{next}"));
                    }
                    return true;
                }
                behind(s, k, tx)
            }
        },
        Overlay::Theme => {
            if let Some(t) = digit(k).and_then(|n| Theme::ALL.get(n - 1)) {
                return go(s, Act::Theme(*t));
            }
            let at = Accent::ALL
                .iter()
                .position(|a| *a == s.t.accent_name)
                .unwrap_or(0);
            match k {
                K::Right => go(s, Act::Accent(Accent::ALL[(at + 1) % 5])),
                K::Left => go(s, Act::Accent(Accent::ALL[(at + 4) % 5])),
                K::Char("V") if e.mods.shift => go(s, Act::CloseOverlay),
                K::Char("s") => go(s, Act::Sounds),
                _ => true,
            }
        }
        Overlay::Keys => {
            if matches!(k, K::Char("?")) {
                return go(s, Act::CloseOverlay);
            }
            behind(s, k, tx)
        }
        Overlay::Conflict(_) if matches!(k, K::Char("z" | "Z")) && s.can_restore_conflict() => {
            go(s, Act::Undo { sure: true })
        }
        // ⌘Enter sends from any field of a dialog. Plain Enter belongs to the title.
        Overlay::NewIssue if matches!(k, K::Enter) && e.mods.cmd => go(s, Act::Create),
        Overlay::NewProject if matches!(k, K::Enter) && e.mods.cmd => go(s, Act::CreateProject),
        Overlay::NewIssue
        | Overlay::NewProject
        | Overlay::Connect
        | Overlay::Conflict(_)
        | Overlay::Evidence
        | Overlay::Question { .. } => false,
    }
}

fn inbox(s: &mut State, k: &K, tx: &mut Tx) -> bool {
    let mut go = |s: &mut State, a: Act| {
        s.pointer = false;
        tx.instant();
        s.run(a, tx);
        true
    };
    let d = step(k);
    if d != 0 {
        let mut all: Vec<String> = s.db.inbox.iter().map(|a| a.id.clone()).collect();
        if !s.fold_quiet {
            all.extend(s.db.quiet.iter().map(|q| q.id.clone()));
        }
        if all.is_empty() {
            return true;
        }
        let at = s
            .item
            .as_ref()
            .and_then(|i| all.iter().position(|x| x == i))
            .map_or(-1, |n| n as i32);
        let to = (at + d).clamp(0, all.len() as i32 - 1);
        if let Some(id) = usize::try_from(to).ok().and_then(|n| all.get(n)) {
            let row = format!("item-{id}");
            go(s, Act::Item(id.clone()));
            tx.scroll_into_view(row);
        }
        return true;
    }
    let Some(id) = s.item.clone() else {
        return false;
    };
    if matches!(k, K::Char("e" | "E")) {
        return go(s, Act::Dismiss(id));
    }
    let Some(ask) = s.ask(&id).cloned() else {
        return false;
    };
    let (opts, cut) = (s.offered(&ask).len(), s.cut(&ask));
    match k {
        K::Char("r" | "R") if !matches!(ask.kind, AskKind::Proposal | AskKind::Notice) => {
            tx.instant();
            tx.focus("reply", false);
            true
        }
        K::Char("h" | "H") => go(s, Act::SnoozeMenu(id)),
        K::Char(" ") if !ask.issue.is_empty() => {
            s.ov = Some(Overlay::Peek { id: ask.issue });
            tx.instant();
            true
        }
        K::Enter if s.unread() => {
            s.pointer = false;
            s.read_on(tx);
            true
        }
        K::Enter if opts > 0 => go(s, Act::Choose(id, 0)),
        _ => match digit(k).filter(|n| *n <= opts) {
            Some(n) if ask.kind == AskKind::Multi && !cut => go(s, Act::Tick(id, n - 1)),
            Some(n) => go(s, Act::Choose(id, n - 1)),
            None => false,
        },
    }
}

/// The same keys as in an issue list, as far as they mean something here.
fn contacts(s: &mut State, k: &K, tx: &mut Tx) -> bool {
    let mut go = |s: &mut State, a: ContactAct| {
        s.pointer = false;
        tx.instant();
        s.run(Act::Contact(a), tx);
        true
    };
    match k {
        K::Char("v" | "V") => return go(s, ContactAct::Board(!s.contacts.board)),
        K::Char("n" | "N") => return go(s, ContactAct::Start),
        _ => {}
    }
    let cur = s.meant();
    let to = if step(k) != 0 {
        let order = s.contact_rows();
        let at = order.iter().position(|x| *x == cur);
        let next = at.map_or(0, |n| n as i32 + step(k));
        usize::try_from(next)
            .ok()
            .and_then(|n| order.get(n).map(|id| id.to_string()))
    } else if s.contacts.board && matches!(k, K::Left | K::Right) {
        let lists = s.stage_lists();
        let at = lists.iter().position(|l| l.iter().any(|c| c.id == cur));
        let folded = |n: &usize| *n == 4 && s.contacts.fold.contains(&Stage::Lost);
        let first = |n: usize| (!folded(&n)).then(|| lists[n].first()).flatten();
        let at = at.unwrap_or(0);
        if matches!(k, K::Right) {
            (at + 1..lists.len()).find_map(first)
        } else {
            (0..at).rev().find_map(first)
        }
        .map(|c| c.id.clone())
    } else if s.db.contact(&cur).is_some() {
        return match k {
            K::Enter if s.contacts.open.is_none() => {
                let open = Act::Contact(ContactAct::Open(cur));
                s.row_key(tx, move |s, tx| s.run(open, tx));
                true
            }
            K::Enter => go(s, ContactAct::Open(cur)),
            K::Char("s" | "S") => go(s, ContactAct::StageMenu(cur)),
            K::Char("a" | "A") => go(s, ContactAct::OwnerMenu(cur)),
            _ => false,
        };
    } else {
        return false;
    };
    if let Some(id) = to {
        let row = format!("contact-{id}");
        if s.contacts.open.is_some() {
            go(s, ContactAct::Open(id));
        } else {
            s.pointer = false;
            s.contacts.cur = id;
            tx.instant();
        }
        tx.scroll_into_view(row);
    }
    true
}

fn list(s: &mut State, k: &K, shift: bool, tx: &mut Tx) -> bool {
    let mut go = |s: &mut State, a: Act| {
        s.pointer = false;
        tx.instant();
        s.run(a, tx);
        true
    };
    let d = step(k);
    if d != 0 {
        let order = s.ordered();
        if order.is_empty() {
            return true;
        }
        let from = s.meant();
        let at = order.iter().position(|x| x.id == from);
        let at = at.map_or(-1, |n| n as i32);
        let next = order[(at + d).clamp(0, order.len() as i32 - 1) as usize]
            .id
            .clone();
        if shift {
            s.sel.extend((at >= 0).then_some(from));
            s.sel.insert(next.clone());
        }
        let row = format!("row-{next}");
        if s.open.is_some() {
            go(s, Act::Open(next));
        } else {
            s.pointer = false;
            s.go_to(next);
            tx.instant();
        }
        tx.scroll_into_view(row);
        return true;
    }
    if s.is_board() && matches!(k, K::Left | K::Right) {
        let lists = s.by_state();
        let at =
            s.db.issue(&s.meant())
                .and_then(|i| St::ORDER.iter().position(|x| *x == i.st))
                .unwrap_or(0);
        let first = |n: usize| {
            let folded = St::ORDER[n] == St::Done && s.fold.contains(&St::Done);
            let top = lists[n].first().filter(|_| !folded)?;
            Some(s.db.issues[*top].id.clone())
        };
        let next = match k {
            K::Right => (at + 1..lists.len()).find_map(first),
            _ => (0..at).rev().find_map(first),
        };
        if let Some(id) = next {
            let row = format!("row-{id}");
            if s.open.is_some() {
                go(s, Act::Open(id));
            } else {
                s.go_to(id);
                tx.instant();
            }
            tx.scroll_into_view(row);
        }
        return true;
    }
    issue(s, k, tx)
}

/// The keys for one issue: the open one, else the row under the cursor.
fn issue(s: &mut State, k: &K, tx: &mut Tx) -> bool {
    let mut go = |s: &mut State, a: Act| {
        s.pointer = false;
        tx.instant();
        s.run(a, tx);
        true
    };
    let cur = s.meant();
    if s.db.issue(&cur).is_none() {
        return false;
    }
    match k {
        K::Char(" " | "x" | "X") | K::Enter if s.open.is_none() => {
            let act = match k {
                K::Enter => Some(Act::Open(cur.clone())),
                K::Char(" ") => None,
                _ => Some(Act::Pick(cur.clone())),
            };
            s.row_key(tx, move |s, tx| match act {
                Some(a) => s.run(a, tx),
                None => s.ov = Some(Overlay::Peek { id: cur }),
            });
            true
        }
        // In the inspector it saves what was written there.
        K::Enter => go(s, Act::Open(cur)),
        K::Char("s" | "S") => go(s, Act::PropMenu(Prop::Status, cur)),
        K::Char("p" | "P") => go(s, Act::PropMenu(Prop::Priority, cur)),
        K::Char("a" | "A") => go(s, Act::PropMenu(Prop::Who, cur)),
        K::Char("f" | "F") if s.screen == Screen::Issues => go(s, Act::FilterMenu),
        K::Char("v" | "V") if s.screen != Screen::Projects => go(s, Act::Board(!s.board)),
        _ => false,
    }
}
