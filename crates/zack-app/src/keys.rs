//! Keyboard. Every shortcut ends in the same [`Act`] a click would send, and lands in the next frame.
use crate::actions::{self, On};
use crate::model::*;
use crate::signin::Step;
use crate::state::adding::Add;
use crate::state::map::MapAct;
use crate::state::time::TimeAct;
use crate::state::*;
use crate::state::{feedback, files, lists, pad, plan, props};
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
pub const LINES: [&str; 14] = [
    "house-team",
    "house-own",
    "new-details",
    "issue-desc",
    "block-edit",
    "comment",
    "contact-note",
    "feedback-text",
    "proof-note",
    "question-input",
    "record-fix",
    "record-long",
    "record-note",
    "reply",
];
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
        let line = tx
            .focused()
            .is_some_and(|f| LINES.contains(&f) || f.starts_with("revision-"));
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
    s.time_touch();
    if s.voice_key(e, tx) {
        return true;
    }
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
    let crm = s.record().is_some() || s.on_crm() && s.open.is_none();
    if crm && tx.text_focused() && s.crm_key(e, true, tx) {
        return true;
    }
    // The names under an "@" take these keys before the comment does.
    if tx.focused() == Some("comment")
        && matches!(k, K::Down | K::Up | K::Enter | K::Tab | K::Esc)
        && !chord
        && let Some((_, who)) = s.mentions()
    {
        let n = who.len();
        let at = s.mention.unwrap_or(0).min(n - 1);
        match k {
            K::Down => s.mention = Some((at + 1) % n),
            K::Up => s.mention = Some((at + n - 1) % n),
            K::Esc => s.mention = None,
            _ => s.run(Act::Mention(at), tx),
        }
        tx.instant();
        return true;
    }
    if tx.text_focused() {
        // Enter is handled by the field itself. Everything else is typing.
        if matches!(k, K::Esc) {
            tx.instant();
            tx.blur();
            s.leave_time();
            s.commit_inspector();
            s.refresh_drafts();
            return true;
        }
        return false;
    }
    // In the order set by hand, Alt moves the issue and not the cursor.
    let arrow = matches!(k, K::Up | K::Down);
    let only_alt = e.mods.alt && !e.mods.cmd && !e.mods.ctrl;
    if arrow && only_alt && s.is_list() && s.open.is_none() && !s.team {
        s.pointer = false;
        tx.instant();
        s.run(lists::Do::Step(step(&k)).into(), tx);
        if let Some(row) = s.cursor_row() {
            tx.scroll_into_view(row);
        }
        return true;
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
    if (s.team || s.wall) && !matches!(k, K::Esc | K::Left | K::Right | K::Tab | K::Other) {
        return behind(s, &k, tx);
    }
    let now = tx.clock();
    if s.chord_take(now)
        && let K::Char(c) = &k
    {
        let to = actions::by_key(s, &On::App, &format!("G {}", c.to_uppercase()));
        if let Some(to) = to {
            tx.instant();
            s.pointer = false;
            s.run(to, tx);
            return true;
        }
    }
    // T on the roadmap goes back to today first.
    if matches!(k, K::Char("t" | "T")) && s.on_roadmap() && s.open.is_none() {
        s.pointer = false;
        tx.instant();
        s.run(Act::Plan(plan::Do::Today), tx);
        return true;
    }
    if crm && s.crm_key(e, false, tx) {
        return true;
    }
    let mut go = |s: &mut State, a: Act| {
        s.pointer = false;
        tx.instant();
        s.run(a, tx);
        true
    };
    match &k {
        K::Char("g" | "G") => {
            s.chord_start(now);
            return true;
        }
        K::Esc => {
            let a = if s.sure.is_some() {
                Act::Sure(None)
            } else if s.wall {
                Act::Wall
            } else if s.team {
                Act::Team
            } else if s.open.is_some() {
                Act::Close
            } else if !s.sel.is_empty() {
                Act::Unselect
            } else if s.proj.is_some() {
                Act::Go(Screen::Projects)
            } else if s.from_map() {
                Act::Map(MapAct::Back)
            } else if s.on_map() && s.map.pin.is_some() {
                Act::Map(MapAct::Pin(None))
            } else {
                return false;
            };
            return go(s, a);
        }
        _ => {}
    }
    let act = shown(&k, e.mods.shift).and_then(|k| actions::by_key(s, &On::App, &k));
    if let Some(act) = act {
        return go(s, act);
    }
    if s.screen == Screen::Inbox && s.open.is_none() {
        if matches!(e.key, Key::Home | Key::End | Key::PageUp | Key::PageDown) {
            // The pane scrolls by itself.
            s.leaf(now);
            return false;
        }
        return inbox(s, &k, tx);
    }
    if s.on_time() && s.open.is_none() {
        let by = match k {
            K::Left => -1,
            K::Right => 1,
            _ => return false,
        };
        return go(s, Act::Time(TimeAct::Step(by)));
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
    if s.on_map() && s.open.is_none() {
        let by = match k {
            K::Left => [-1, 0],
            K::Right => [1, 0],
            _ if step(&k) != 0 => [0, step(&k)],
            _ => return false,
        };
        s.map_arrow(by, tx);
        return true;
    }
    if s.is_list() {
        return list(s, &k, e.mods.shift, tx);
    }
    // An issue can be open over any screen.
    s.open.is_some() && thing(s, &k, tx)
}
/// The key as the list of actions shows it.
fn shown(k: &K, shift: bool) -> Option<String> {
    Some(match k {
        K::Enter => "ret".into(),
        K::Char(" ") => t!("actions.space").into(),
        K::Char("v" | "V") if shift => t!("actions.shift_v").into(),
        K::Char(c) => c.to_uppercase(),
        _ => return None,
    })
}
/// A key for the issue or the customer that is open, selected or under the cursor.
fn thing(s: &mut State, k: &K, tx: &mut Tx) -> bool {
    let Some(key) = shown(k, false) else {
        return false;
    };
    // These mean the row under the cursor, whatever is selected.
    let on = match k {
        K::Enter | K::Char(" " | "x" | "X") => actions::one(s),
        _ => actions::current(s),
    };
    let Some(act) = actions::by_key(s, &on, &key) else {
        return false;
    };
    let open = s.open.is_some();
    // A menu looks for itself whether anybody can see what it hangs on.
    if open || !s.choices(&act).is_empty() {
        s.pointer = false;
        tx.instant();
        s.run(act, tx);
    } else {
        s.row_key(tx, move |s, tx| s.run(act, tx));
    }
    true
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
        Overlay::Props(_) => props::key(s, e, tx),
        Overlay::Plan(_) => plan::key(s, e, tx),
        Overlay::Merge => {
            let yes = matches!(k, K::Enter) && e.mods.cmd;
            yes && go(s, crm_merge::does(crm_merge::Do::Merge))
        }
        Overlay::File(_) => match k {
            K::Left => go(s, Act::Files(files::Do::Step(-1))),
            K::Right => go(s, Act::Files(files::Do::Step(1))),
            _ => true,
        },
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
            // They belong to the control that has the focus.
            if matches!(k, K::Tab | K::Enter | K::Char(" ")) {
                return false;
            }
            let at = Accent::ALL
                .iter()
                .position(|a| *a == s.t.accent_name)
                .unwrap_or(4);
            match k {
                K::Right => go(s, Act::Accent(Accent::ALL[(at + 1) % 5])),
                K::Left => go(s, Act::Accent(Accent::ALL[(at + 4) % 5])),
                K::Up | K::Down if s.can_glass() => {
                    let by = if matches!(k, K::Up) { 10 } else { -10 };
                    go(s, Act::Glass(s.t.glass.saturating_add_signed(by)))
                }
                K::Char("V") if e.mods.shift => go(s, Act::CloseOverlay),
                K::Char("s") => go(s, Act::Sounds),
                K::Char("k") => go(s, Act::Clicks),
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
        Overlay::NewIssue if matches!(k, K::Enter) && e.mods.cmd && e.mods.shift => {
            go(s, Act::CreateMore)
        }
        Overlay::NewIssue if matches!(k, K::Enter) && e.mods.cmd => go(s, Act::Create),
        Overlay::NewProject if matches!(k, K::Enter) && e.mods.cmd => go(s, Act::CreateProject),
        Overlay::Pad if matches!(k, K::Enter) && e.mods.cmd => go(s, pad::Do::Add.into()),
        Overlay::Pad if matches!(k, K::Char("z")) => go(s, pad::Do::Back.into()),
        Overlay::Import(_) if matches!(k, K::Enter) => go(s, Act::Import),
        Overlay::Adding if matches!(k, K::Enter) && e.mods.cmd => go(s, Act::Adding(Add::Save)),
        Overlay::Feedback if matches!(k, K::Enter) && e.mods.cmd => {
            go(s, feedback::Do::Send.into())
        }
        Overlay::NewIssue
        | Overlay::NewProject
        | Overlay::Feedback
        | Overlay::Import(_)
        | Overlay::Pad
        | Overlay::Connect
        | Overlay::ViewForm
        | Overlay::Adding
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
    // Sideways goes through what is open and nothing else, as a flick on the card does.
    if let K::Left | K::Right = k {
        if let Some(id) = s.leaf_to(if matches!(k, K::Right) { 1 } else { -1 }) {
            let row = format!("item-{id}");
            go(s, Act::Item(id));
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
        K::Char("r" | "R") if !ask.kind.mute() => {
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
        // Whoever wants to answer does it where the comment stands.
        K::Enter if ask.kind == AskKind::Mention && !ask.issue.is_empty() => {
            go(s, Act::Open(ask.issue))
        }
        K::Enter if opts > 0 && s.paged(&ask) => {
            s.pointer = false;
            tx.instant();
            s.at_end(&ask, tx);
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

fn list(s: &mut State, k: &K, shift: bool, tx: &mut Tx) -> bool {
    let mut go = |s: &mut State, a: Act| {
        s.pointer = false;
        tx.instant();
        s.run(a, tx);
        true
    };
    let d = step(k);
    if d != 0 {
        let order = s.ids();
        if order.is_empty() {
            return true;
        }
        let place = |id: &String| order.iter().position(|x| *x == id.as_str());
        // An issue of a customer can lie over the list, and it is no row of it.
        let open = s.open.as_ref().filter(|id| place(id).is_some());
        let from = open.unwrap_or(&s.cur).clone();
        let at = place(&from).map_or(-1, |n| n as i32);
        let next = order[(at + d).clamp(0, order.len() as i32 - 1) as usize].to_owned();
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
        let groups = s.groups();
        let cur = s.meant();
        let at = groups
            .iter()
            .position(|(_, list)| list.iter().any(|n| s.row_at(*n) == Some(&*cur)))
            .unwrap_or(0);
        let first = |(g, list): &(_, Vec<usize>)| {
            let n = list.first().filter(|_| !s.folded(g));
            n.and_then(|n| s.row_at(*n)).map(String::from)
        };
        // Along the row of a board that has some, as far as there are cards.
        let lane = s.db.issue(&cur).and_then(|i| s.lane_of(i));
        let beside = |g: &(_, Vec<usize>)| {
            let same = |n: &&usize| s.lane_at(**n) == lane;
            let n = g.1.iter().find(same).filter(|_| !s.folded(&g.0));
            n.and_then(|n| s.row_at(*n)).map(String::from)
        };
        let along = lane.as_ref().and_then(|_| match k {
            K::Right => groups.iter().skip(at + 1).find_map(beside),
            _ => groups[..at].iter().rev().find_map(beside),
        });
        let next = match k {
            _ if lane.is_some() => along,
            K::Right => groups.iter().skip(at + 1).find_map(first),
            _ => groups[..at].iter().rev().find_map(first),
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
    thing(s, k, tx)
}
