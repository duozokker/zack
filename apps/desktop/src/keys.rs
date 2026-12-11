//! The one table of keyboard shortcuts. The key handlers (`hit`, `sequence`), the `?` help,
//! the palette's key hints and every tooltip read these rows, so a key is written once.
//!
//! Ids, keys, labels and groups are the web's (`apps/web/src/keyboard/shortcuts.ts`), in its
//! tinykeys notation: `"g h"` is a sequence, `"$mod+k"` is ⌘K or Ctrl+K, `"[Shift]+?"` lets Shift
//! be held or not (symbols need it on some layouts). Native rows the web has no binding for carry
//! their own ids and stand in `scripts/parity/exceptions.json` with the reason.

use crate::i18n::messages;
use crate::{Screen, State};
use rune::{Key, KeyEvent, Tx};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Allgemein,
    Navigation,
    Liste,
    Aufgabe,
    Inbox,
    Wiki,
    ProjekteAgents,
    /// Keys inside a text field. The web handles them in its editors and lists none of them in
    /// its help; the desktop does the same.
    Text,
}

impl Group {
    /// The help's sections, in the web's order.
    pub const HELP: [Group; 7] =
        [Group::Allgemein, Group::Navigation, Group::Liste, Group::Aufgabe, Group::Inbox, Group::Wiki, Group::ProjekteAgents];

    pub fn title(self) -> &'static str {
        match self {
            Group::Allgemein => messages::desktop_shortcuts_general(),
            Group::Navigation => messages::desktop_shortcuts_navigation(),
            Group::Liste => messages::desktop_shortcuts_list(),
            Group::Aufgabe => messages::desktop_shortcuts_task(),
            Group::Inbox => messages::nav_inbox(),
            Group::Wiki => messages::nav_wiki(),
            Group::ProjekteAgents => messages::desktop_shortcuts_projects_agents(),
            Group::Text => messages::desktop_shortcuts_in_text(),
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            Group::Allgemein => "Allgemein", // i18n-ignore: existing help tree key
            Group::Navigation => "Navigation", // i18n-ignore: existing help tree key
            Group::Liste => "Liste", // i18n-ignore: existing help tree key
            Group::Aufgabe => "Aufgabe", // i18n-ignore: existing help tree key
            Group::Inbox => "Inbox", // i18n-ignore: existing help tree key
            Group::Wiki => "Wiki", // i18n-ignore: existing help tree key
            Group::ProjekteAgents => "Projekte und Agents", // i18n-ignore: existing help tree key
            Group::Text => "Im Text", // i18n-ignore: existing help tree key
        }
    }

}

/// Where a row fires. The handlers add finer conditions (an open panel, a selected row); a key
/// never fires outside its scope.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// Also while typing (the web's `inInputs`).
    Always,
    /// Anywhere, but not while a text field has focus (the web's default).
    Keys,
    /// On one screen, not while typing.
    On(Screen),
    TaskColumns,
    /// On one screen, also while typing.
    OnAlways(Screen),
    /// Only while a text field has focus.
    Text,
}

pub struct Binding {
    pub id: &'static str,
    pub keys: &'static [&'static str],
    pub label: fn() -> &'static str,
    pub group: Group,
    pub scope: Scope,
}

pub const KEYS: &[Binding] = &[
    // Allgemein
    Binding { id: "palette", keys: &["$mod+k"], label: messages::desktop_shortcuts_palette, group: Group::Allgemein, scope: Scope::Always },
    Binding { id: "find", keys: &["$mod+f"], label: messages::desktop_shortcuts_search, group: Group::Allgemein, scope: Scope::Always },
    Binding { id: "newTask", keys: &["c"], label: messages::desktop_shortcuts_new_task, group: Group::Allgemein, scope: Scope::Keys },
    Binding { id: "idea.new", keys: &["i"], label: messages::desktop_shortcuts_new_idea, group: Group::Allgemein, scope: Scope::Keys },
    // A native window takes these from the menu; browsers keep them for windows and tabs.
    Binding { id: "newTask", keys: &["$mod+n", "$mod+t"], label: messages::desktop_shortcuts_new_task, group: Group::Allgemein, scope: Scope::Always },
    Binding { id: "search", keys: &["[Shift]+/"], label: messages::desktop_shortcuts_search, group: Group::Allgemein, scope: Scope::Keys },
    Binding { id: "help", keys: &["[Shift]+?"], label: messages::desktop_shortcuts_help, group: Group::Allgemein, scope: Scope::Keys },
    Binding { id: "undo", keys: &["$mod+z", "z"], label: messages::desktop_shortcuts_undo, group: Group::Allgemein, scope: Scope::Keys },
    Binding { id: "rail", keys: &["["], label: messages::desktop_shortcuts_toggle_rail, group: Group::Allgemein, scope: Scope::Keys },
    Binding { id: "close", keys: &["Escape"], label: messages::common_close, group: Group::Allgemein, scope: Scope::Always }, // i18n-ignore: shortcut notation
    Binding { id: "time.toggle", keys: &["Shift+T"], label: messages::desktop_shortcuts_timer, group: Group::Allgemein, scope: Scope::Keys }, // i18n-ignore: shortcut notation
    Binding { id: "transcript", keys: &["t"], label: messages::desktop_shortcuts_transcript, group: Group::Allgemein, scope: Scope::Keys },
    Binding { id: "settings.open", keys: &["$mod+,"], label: messages::settings_title, group: Group::Allgemein, scope: Scope::Always },
    Binding { id: "browser.open", keys: &["$mod+Shift+o"], label: messages::desktop_shortcuts_browser, group: Group::Allgemein, scope: Scope::Always },
    // Navigation
    Binding { id: "nav.zeit", keys: &["g z"], label: messages::nav_time, group: Group::Navigation, scope: Scope::Keys },
    Binding { id: "nav.heute", keys: &["g h"], label: messages::nav_today, group: Group::Navigation, scope: Scope::Keys },
    Binding { id: "nav.inbox", keys: &["g i"], label: messages::nav_inbox, group: Group::Navigation, scope: Scope::Keys },
    Binding { id: "nav.pinnwand", keys: &["g n"], label: messages::nav_pinboard, group: Group::Navigation, scope: Scope::Keys },
    Binding { id: "nav.backlog", keys: &["g b"], label: messages::labels_status_backlog, group: Group::Navigation, scope: Scope::Keys },
    Binding { id: "nav.projekte", keys: &["g p"], label: messages::nav_projects, group: Group::Navigation, scope: Scope::Keys },
    Binding { id: "nav.asse", keys: &["g s"], label: messages::nav_aces, group: Group::Navigation, scope: Scope::Keys },
    Binding { id: "nav.alle", keys: &["g a"], label: messages::nav_all, group: Group::Navigation, scope: Scope::Keys },
    Binding { id: "nav.ideen", keys: &["g d"], label: messages::nav_ideas, group: Group::Navigation, scope: Scope::Keys },
    Binding { id: "nav.team", keys: &["g t"], label: messages::nav_team, group: Group::Navigation, scope: Scope::Keys },
    Binding { id: "nav.wiki", keys: &["g w"], label: messages::nav_wiki, group: Group::Navigation, scope: Scope::Keys },
    Binding { id: "nav.verlauf", keys: &["g v"], label: messages::nav_history, group: Group::Navigation, scope: Scope::Keys },
    Binding { id: "nav.agents", keys: &["g k"], label: messages::labels_agents, group: Group::Navigation, scope: Scope::Keys },
    Binding { id: "alle.list", keys: &["g l"], label: messages::desktop_shortcuts_all_list, group: Group::Navigation, scope: Scope::Keys },
    Binding { id: "alle.board", keys: &["g o"], label: messages::desktop_shortcuts_all_board, group: Group::Navigation, scope: Scope::Keys },
    Binding { id: "alle.table", keys: &["g e"], label: messages::desktop_shortcuts_all_table, group: Group::Navigation, scope: Scope::Keys },
    Binding { id: "alle.graph", keys: &["g r"], label: messages::desktop_shortcuts_all_graph, group: Group::Navigation, scope: Scope::Keys },
    // A native window's tabs; browsers keep these for their own.
    Binding {
        id: "nav.jump",
        keys: &["$mod+1", "$mod+2", "$mod+3", "$mod+4", "$mod+5", "$mod+6", "$mod+7", "$mod+8", "$mod+9"],
        label: messages::desktop_shortcuts_rail_jump,
        group: Group::Navigation,
        scope: Scope::Always,
    },
    // Liste
    Binding { id: "list.selectAll", keys: &["$mod+a"], label: messages::task_selection_all, group: Group::Liste, scope: Scope::Keys },
    Binding { id: "list.extendDown", keys: &["Shift+J", "Shift+ArrowDown"], label: messages::task_selection_extend_down, group: Group::Liste, scope: Scope::Keys }, // i18n-ignore: shortcut notation
    Binding { id: "list.extendUp", keys: &["Shift+K", "Shift+ArrowUp"], label: messages::task_selection_extend_up, group: Group::Liste, scope: Scope::Keys }, // i18n-ignore: shortcut notation
    Binding { id: "list.deleteSelection", keys: &["Delete", "Backspace"], label: messages::web_tasks_to_trash, group: Group::Liste, scope: Scope::Keys }, // i18n-ignore: shortcut notation
    Binding { id: "list.copySelection", keys: &["$mod+c"], label: messages::desktop_task_detail_copy_id, group: Group::Liste, scope: Scope::Keys },
    Binding { id: "list.down", keys: &["j", "ArrowDown"], label: messages::desktop_shortcuts_next_task, group: Group::Liste, scope: Scope::Keys },
    Binding { id: "list.up", keys: &["k", "ArrowUp"], label: messages::desktop_shortcuts_previous_task, group: Group::Liste, scope: Scope::Keys },
    Binding { id: "list.open", keys: &["Enter"], label: messages::desktop_shortcuts_open, group: Group::Liste, scope: Scope::Keys }, // i18n-ignore: shortcut notation
    Binding { id: "list.left", keys: &["ArrowLeft"], label: messages::desktop_shortcuts_previous_column, group: Group::Liste, scope: Scope::Keys },
    Binding { id: "list.right", keys: &["ArrowRight"], label: messages::desktop_shortcuts_next_column, group: Group::Liste, scope: Scope::Keys },
    Binding { id: "project.tab", keys: &["1", "2", "3"], label: messages::desktop_shortcuts_project_tabs, group: Group::Liste, scope: Scope::On(Screen::Project) },
    Binding { id: "timeline.zoomIn", keys: &["[Shift]++", "="], label: messages::desktop_shortcuts_timeline_zoom_in, group: Group::Liste, scope: Scope::On(Screen::Project) },
    Binding { id: "timeline.zoomOut", keys: &["-"], label: messages::desktop_shortcuts_timeline_zoom_out, group: Group::Liste, scope: Scope::On(Screen::Project) },
    // Aufgabe
    Binding { id: "task.done", keys: &["x"], label: messages::labels_status_done, group: Group::Aufgabe, scope: Scope::Keys },
    Binding { id: "task.start", keys: &["s"], label: messages::desktop_shortcuts_start, group: Group::Aufgabe, scope: Scope::Keys },
    Binding { id: "task.backlog", keys: &["b"], label: messages::desktop_shortcuts_backlog_move, group: Group::Aufgabe, scope: Scope::Keys },
    Binding { id: "task.assign", keys: &["a"], label: messages::desktop_shortcuts_assign, group: Group::Aufgabe, scope: Scope::Keys },
    Binding { id: "task.priority", keys: &["p"], label: messages::desktop_shortcuts_priority, group: Group::Aufgabe, scope: Scope::Keys },
    Binding { id: "task.project", keys: &["[Shift]+#"], label: messages::labels_field_project, group: Group::Aufgabe, scope: Scope::Keys },
    Binding { id: "task.plan", keys: &["d"], label: messages::desktop_shortcuts_plan, group: Group::Aufgabe, scope: Scope::Keys },
    Binding { id: "task.today", keys: &["h"], label: messages::desktop_shortcuts_today_move, group: Group::Aufgabe, scope: Scope::On(Screen::Backlog) },
    Binding { id: "task.extend", keys: &["v"], label: messages::desktop_shortcuts_extend, group: Group::Aufgabe, scope: Scope::On(Screen::Backlog) },
    Binding { id: "task.drop", keys: &["w"], label: messages::desktop_shortcuts_dismiss_card, group: Group::Aufgabe, scope: Scope::On(Screen::Backlog) },
    Binding { id: "task.moveLeft", keys: &["Shift+ArrowLeft"], label: messages::desktop_shortcuts_move_previous_column, group: Group::Aufgabe, scope: Scope::TaskColumns }, // i18n-ignore: shortcut notation
    Binding { id: "task.moveRight", keys: &["Shift+ArrowRight"], label: messages::desktop_shortcuts_move_next_column, group: Group::Aufgabe, scope: Scope::TaskColumns }, // i18n-ignore: shortcut notation
    Binding { id: "task.answer", keys: &["1", "2", "3", "4"], label: messages::desktop_shortcuts_choose_answer, group: Group::Aufgabe, scope: Scope::Keys },
    // Inbox
    Binding { id: "inbox.option", keys: &["1", "2", "3", "4"], label: messages::desktop_shortcuts_card_choice, group: Group::Inbox, scope: Scope::On(Screen::Inbox) },
    Binding {
        id: "inbox.decide",
        keys: &["ArrowRight", "ArrowLeft"],
        label: messages::desktop_shortcuts_card_yes_no,
        group: Group::Inbox,
        scope: Scope::On(Screen::Inbox),
    },
    Binding { id: "inbox.move", keys: &["ArrowDown", "j", "ArrowUp", "k"], label: messages::desktop_shortcuts_next_previous_card, group: Group::Inbox, scope: Scope::On(Screen::Inbox) },
    Binding {
        id: "inbox.card",
        keys: &["Enter", "d", "r", "o", "f"], // i18n-ignore: shortcut notation
        label: messages::web_keyboard_inbox_card,
        group: Group::Inbox,
        scope: Scope::On(Screen::Inbox),
    },
    // Wiki
    Binding { id: "wiki.new", keys: &["n"], label: messages::desktop_shortcuts_new_document, group: Group::Wiki, scope: Scope::On(Screen::Wiki) },
    Binding { id: "wiki.save", keys: &["$mod+s"], label: messages::desktop_shortcuts_save_now, group: Group::Wiki, scope: Scope::OnAlways(Screen::Wiki) },
    Binding {
        id: "wiki.move",
        keys: &["$mod+Shift+ArrowUp", "$mod+Shift+ArrowDown", "$mod+Shift+ArrowRight", "$mod+Shift+ArrowLeft"],
        label: messages::desktop_shortcuts_move_page,
        group: Group::Wiki,
        scope: Scope::On(Screen::Wiki),
    },
    // Projekte und Agents
    Binding { id: "agent.new", keys: &["n"], label: messages::desktop_shortcuts_new_agent, group: Group::ProjekteAgents, scope: Scope::On(Screen::Agents) },
    Binding { id: "project.new", keys: &["Shift+N"], label: messages::desktop_shortcuts_new_project, group: Group::ProjekteAgents, scope: Scope::On(Screen::Projects) }, // i18n-ignore: shortcut notation
    // Im Text: the web editor's keys with its tooltip labels (`wiki/editor/Chrome.tsx`,
    // `blocks.ts`, `useWikiEditor.tsx`) and the form keys of `Composer` and `Editors`.
    Binding { id: "text.bold", keys: &["$mod+b"], label: messages::desktop_shortcuts_bold, group: Group::Text, scope: Scope::Text },
    Binding { id: "text.italic", keys: &["$mod+i"], label: messages::desktop_shortcuts_italic, group: Group::Text, scope: Scope::Text },
    Binding { id: "text.strike", keys: &["$mod+Shift+s"], label: messages::desktop_shortcuts_strike, group: Group::Text, scope: Scope::Text },
    Binding { id: "text.code", keys: &["$mod+e"], label: messages::desktop_shortcuts_code, group: Group::Text, scope: Scope::Text },
    Binding { id: "text.highlight", keys: &["$mod+Shift+h"], label: messages::desktop_shortcuts_highlight, group: Group::Text, scope: Scope::Text },
    Binding { id: "text.link", keys: &["$mod+k"], label: messages::desktop_shortcuts_link, group: Group::Text, scope: Scope::Text },
    Binding { id: "text.paragraph", keys: &["$mod+Alt+0"], label: messages::desktop_shortcuts_paragraph, group: Group::Text, scope: Scope::Text },
    Binding { id: "text.heading", keys: &["$mod+Alt+1", "$mod+Alt+2", "$mod+Alt+3"], label: messages::desktop_shortcuts_heading, group: Group::Text, scope: Scope::Text },
    Binding { id: "text.bullet", keys: &["$mod+Shift+8"], label: messages::desktop_shortcuts_list, group: Group::Text, scope: Scope::Text },
    Binding { id: "text.numbered", keys: &["$mod+Shift+7"], label: messages::desktop_shortcuts_numbered_list, group: Group::Text, scope: Scope::Text },
    Binding { id: "text.checklist", keys: &["$mod+Shift+9"], label: messages::desktop_shortcuts_checklist, group: Group::Text, scope: Scope::Text },
    Binding { id: "text.quote", keys: &["$mod+Shift+b"], label: messages::desktop_shortcuts_quote, group: Group::Text, scope: Scope::Text },
    Binding { id: "text.codeBlock", keys: &["$mod+Alt+c"], label: messages::desktop_shortcuts_code_block, group: Group::Text, scope: Scope::Text },
    Binding { id: "text.blockUp", keys: &["$mod+Shift+ArrowUp"], label: messages::desktop_shortcuts_block_up, group: Group::Text, scope: Scope::Text },
    Binding { id: "text.blockDown", keys: &["$mod+Shift+ArrowDown"], label: messages::desktop_shortcuts_block_down, group: Group::Text, scope: Scope::Text },
    Binding { id: "text.indent", keys: &["Tab"], label: messages::desktop_shortcuts_indent, group: Group::Text, scope: Scope::Text }, // i18n-ignore: shortcut notation
    Binding { id: "text.outdent", keys: &["Shift+Tab"], label: messages::desktop_shortcuts_outdent, group: Group::Text, scope: Scope::Text }, // i18n-ignore: shortcut notation
    // The composer and the comment field send with ⌘↩ wherever the focus sits inside them.
    Binding { id: "text.send", keys: &["$mod+Enter"], label: messages::desktop_shortcuts_send_and_continue, group: Group::Text, scope: Scope::Always },
];

/// The screen a `nav.*` row opens.
pub fn nav_screen(id: &str) -> Option<Screen> {
    Some(match id {
        "nav.zeit" => Screen::Zeit,
        "nav.heute" => Screen::Today,
        "nav.inbox" => Screen::Inbox,
        "nav.pinnwand" => Screen::Pinnwand,
        "nav.backlog" => Screen::Backlog,
        "nav.projekte" => Screen::Projects,
        "nav.asse" => Screen::Asse,
        "nav.alle" => Screen::Alle,
        "nav.team" => Screen::Team,
        "nav.wiki" => Screen::Wiki,
        "nav.verlauf" => Screen::Verlauf,
        "nav.agents" => Screen::Agents,
        "nav.ideen" => Screen::Ideen,
        _ => return None,
    })
}

/// The `nav.*` row that opens `screen`, for the rail's tooltips.
pub fn nav_id(screen: Screen) -> Option<&'static str> {
    ids().into_iter().find(|id| nav_screen(id) == Some(screen))
}

/// The `alle.*` view a row picks, as the view letter `alle_view` takes.
pub fn alle_view(id: &str) -> Option<char> {
    Some(match id {
        "alle.list" => 'l',
        "alle.board" => 'o',
        "alle.table" => 'e',
        "alle.graph" => 'r',
        _ => return None,
    })
}

pub fn rows(id: &str) -> impl Iterator<Item = &'static Binding> + '_ {
    KEYS.iter().filter(move |b| b.id == id)
}

/// Every id once, in table order.
pub fn ids() -> Vec<&'static str> {
    let mut seen: Vec<&'static str> = Vec::new();
    for binding in KEYS {
        if !seen.contains(&binding.id) {
            seen.push(binding.id);
        }
    }
    seen
}

fn known(id: &str) {
    debug_assert!(KEYS.iter().any(|b| b.id == id), "unknown shortcut id {id}");
}

struct Press<'a> {
    command: bool,
    shift: Option<bool>,
    alt: bool,
    key: &'a str,
}

fn press(binding: &str) -> Press<'_> {
    let (mods, key) = match binding.strip_suffix("++") {
        Some(mods) => (mods, "+"),
        None => binding.rsplit_once('+').filter(|(_, key)| !key.is_empty()).unwrap_or(("", binding)),
    };
    let mut press = Press { command: false, shift: Some(false), alt: false, key };
    for part in mods.split('+').filter(|p| !p.is_empty()) {
        match part {
            "$mod" => press.command = true,
            "Shift" => press.shift = Some(true), // i18n-ignore: key name
            "[Shift]" => press.shift = None,
            "Alt" => press.alt = true, // i18n-ignore: key name
            other => debug_assert!(false, "unknown modifier {other} in {binding}"),
        }
    }
    press
}

fn named(key: &str) -> Option<Key> {
    Some(match key {
        "Enter" => Key::Enter, // i18n-ignore: key name
        "Escape" => Key::Escape, // i18n-ignore: key name
        "Tab" => Key::Tab, // i18n-ignore: key name
        "ArrowUp" => Key::Up,
        "ArrowDown" => Key::Down,
        "ArrowLeft" => Key::Left,
        "ArrowRight" => Key::Right,
        "Backspace" => Key::Backspace, // i18n-ignore: key name
        "Delete" => Key::Delete, // i18n-ignore: key name
        _ => return None,
    })
}

/// Whether `event` is this single press (sequences never match here).
fn matches(binding: &str, event: &KeyEvent) -> bool {
    if binding.contains(' ') {
        return false;
    }
    let p = press(binding);
    let mods = event.mods;
    let command = mods.ctrl || mods.cmd || mods.logo;
    if command != p.command || mods.alt != p.alt || p.shift.is_some_and(|shift| shift != mods.shift) {
        return false;
    }
    if let Some(key) = named(p.key) {
        return event.key == key;
    }
    let mut chars = p.key.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else { return false };
    match &event.key {
        Key::Text(text) => text.eq_ignore_ascii_case(p.key),
        _ => p.command && event.is_command(c),
    }
}

/// Whether the row's scope holds right now.
pub fn in_scope(scope: Scope, state: &State, tx: &Tx) -> bool {
    match scope {
        Scope::Always => true,
        Scope::Keys => !tx.text_focused(),
        Scope::On(screen) => state.model.screen == screen && !tx.text_focused(),
        Scope::TaskColumns => !tx.text_focused()
            && matches!(state.model.screen, Screen::Alle | Screen::Ideen | Screen::Project),
        Scope::OnAlways(screen) => state.model.screen == screen,
        Scope::Text => tx.text_focused(),
    }
}

/// The dispatch test every handler uses: `event` is one of `id`'s keys and the row's scope holds.
pub fn hit(state: &State, event: &KeyEvent, tx: &Tx, id: &str) -> bool {
    known(id);
    rows(id).any(|b| in_scope(b.scope, state, tx) && b.keys.iter().any(|k| matches(k, event)))
}

/// Which of `id`'s keys was pressed (for rows like `1 2 3` or `← →` that carry a value).
pub fn which(state: &State, event: &KeyEvent, tx: &Tx, id: &str) -> Option<usize> {
    known(id);
    rows(id)
        .filter(|b| in_scope(b.scope, state, tx))
        .find_map(|b| b.keys.iter().position(|k| matches(k, event)))
}

/// The row a G sequence names with its second key, among those in scope.
pub fn sequence(state: &State, tx: &Tx, second: char) -> Option<&'static str> {
    KEYS.iter()
        .filter(|b| in_scope(b.scope, state, tx))
        .find(|b| b.keys.iter().any(|k| k.strip_prefix("g ").is_some_and(|rest| rest.len() == 1 && rest.starts_with(second))))
        .map(|b| b.id)
}

fn cap(press: &str, mac: bool) -> String {
    let p = self::press(press);
    let mut parts = Vec::new();
    if p.command {
        parts.push(if mac { "⌘" } else { "Ctrl" }.to_string()); // i18n-ignore: key name
    }
    if p.shift == Some(true) {
        parts.push(if mac { "⇧" } else { "Shift" }.to_string()); // i18n-ignore: key name
    }
    if p.alt {
        parts.push(if mac { "⌥" } else { "Alt" }.to_string()); // i18n-ignore: key name
    }
    parts.push(match p.key {
        "ArrowDown" => "↓".into(),
        "ArrowUp" => "↑".into(),
        "ArrowLeft" => "←".into(),
        "ArrowRight" => "→".into(),
        "Escape" => messages::desktop_shortcuts_escape().into(), // i18n-ignore: key name
        "Enter" | "Tab" | "Delete" => p.key.into(), // i18n-ignore: key name
        key => key.to_uppercase(),
    });
    parts.join(if mac { "" } else { "+" })
}

/// Key caps for display, one string per binding: `"G H"`, `"⌘K"`, `"Ctrl+K"`.
pub fn caps_for(id: &str, mac: bool) -> Vec<String> {
    known(id);
    let mut out: Vec<String> = Vec::new();
    for binding in rows(id).flat_map(|b| b.keys.iter()) {
        let shown = binding.split(' ').map(|p| cap(p, mac)).collect::<Vec<_>>().join(" ");
        // A row repeated for another screen (task.moveLeft on Alle and Ideen) shows its keys once.
        if !out.contains(&shown) {
            out.push(shown);
        }
    }
    out
}

pub fn caps(id: &str) -> Vec<String> {
    caps_for(id, cfg!(target_os = "macos"))
}

/// The first key of `id`, for a tooltip or a palette hint.
pub fn hint(id: &str) -> String {
    caps(id).into_iter().next().unwrap_or_default()
}

/// The `index`th key of `id` (`text.heading` 1 to 3, `inbox.decide` → and ←).
pub fn hint_at(id: &str, index: usize) -> String {
    caps(id).into_iter().nth(index).unwrap_or_default()
}


#[cfg(test)]
mod tests {
    use super::*;
    use rune::Mods;

    fn text(s: &str, mods: Mods) -> KeyEvent {
        KeyEvent { key: Key::Text(s.into()), mods }
    }

    #[test]
    fn every_binding_parses_and_no_key_is_taken_twice_in_one_scope() {
        let mut seen: Vec<(String, String)> = Vec::new();
        for b in KEYS {
            assert!(!b.keys.is_empty() && !(b.label)().is_empty(), "{}", b.id);
            for k in b.keys {
                let p = press(k);
                assert!(!p.key.is_empty(), "{k}");
                let slot = (format!("{:?}", b.scope), k.to_lowercase());
                // Rows that share a key must be told apart by scope or by the handler (task
                // keys on a list or panel, inbox keys on the Inbox); the table names them all.
                let shared = ["1", "2", "3", "4", "enter", "j", "k", "arrowdown", "arrowup", "arrowleft", "arrowright", "n"];
                if !shared.contains(&slot.1.as_str()) {
                    assert!(!seen.contains(&slot), "{k} twice in {:?}", b.scope);
                }
                seen.push(slot);
            }
        }
    }

    #[test]
    fn presses_match_with_the_web_s_modifier_rules() {
        let none = Mods::default();
        let shift = Mods { shift: true, ..none };
        let ctrl = Mods { ctrl: true, cmd: true, ..none };
        assert!(matches("c", &text("c", none)));
        assert!(!matches("c", &text("c", ctrl)));
        assert!(!matches("c", &text("C", shift)));
        assert!(matches("Shift+T", &text("T", shift)));
        assert!(!matches("Shift+T", &text("t", none)));
        assert!(matches("[Shift]+?", &text("?", shift)));
        assert!(matches("[Shift]+?", &text("?", none)));
        assert!(matches("[Shift]++", &text("+", shift)));
        assert!(matches("$mod+k", &KeyEvent { key: Key::Command('k'), mods: ctrl }));
        assert!(matches("$mod+,", &KeyEvent { key: Key::Command(','), mods: ctrl }));
        assert!(!matches("$mod+k", &KeyEvent { key: Key::Command('k'), mods: Mods { shift: true, ..ctrl } }));
        assert!(matches("$mod+Shift+o", &KeyEvent { key: Key::Command('o'), mods: Mods { shift: true, ..ctrl } }));
        assert!(matches("ArrowDown", &KeyEvent { key: Key::Down, mods: none }));
        assert!(matches("Shift+ArrowLeft", &KeyEvent { key: Key::Left, mods: shift }));
        assert!(!matches("ArrowLeft", &KeyEvent { key: Key::Left, mods: shift }));
        assert!(!matches("g h", &text("h", none)));
    }

    #[test]
    fn application_undo_matches_plain_and_platform_z_outside_editors() {
        let binding = rows("undo").next().unwrap();
        assert_eq!(binding.scope, Scope::Keys);
        let none = Mods::default();
        for mods in [none, Mods { ctrl: true, ..none }, Mods { cmd: true, ..none }] {
            assert!(binding.keys.iter().any(|key| matches(key, &text("z", mods))));
        }
        let redo = text("z", Mods { ctrl: true, shift: true, ..none });
        assert!(!binding.keys.iter().any(|key| matches(key, &redo)));
    }

    #[test]
    fn caps_read_like_the_web_s() {
        assert_eq!(caps_for("palette", false), ["Ctrl+K"]);
        assert_eq!(caps_for("palette", true), ["⌘K"]);
        assert_eq!(caps_for("nav.agents", false), ["G K"]);
        assert_eq!(caps_for("time.toggle", false), ["Shift+T"]);
        assert_eq!(caps_for("help", false), ["?"]);
        assert_eq!(caps_for("list.down", false), ["J", "↓"]);
        assert_eq!(caps_for("task.moveLeft", false).len(), 1);
        assert_eq!(caps_for("newTask", false), ["C", "Ctrl+N", "Ctrl+T"]);
    }

    #[test]
    fn every_nav_row_opens_a_screen_and_every_alle_row_a_view() {
        for id in ids() {
            if id.starts_with("nav.") && id != "nav.jump" {
                assert!(nav_screen(id).is_some(), "{id}");
            }
            if id.starts_with("alle.") {
                assert!(alle_view(id).is_some(), "{id}");
            }
        }
    }
}
