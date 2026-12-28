//! Every action exists once, as a [`Row`]. Right-click, Cmd K and one key read the same rows.
//!
//! Each part writes its rows in its own `state/<part>.rs`. This file only puts them together.
use crate::state::{Act, Screen, State, capture, history, lists, palette, plan, proposals, props};
use rune::El;

/// What an action is about. The strings are the `id` of the thing in [`crate::model::Db`].
/// Milestones, cycles and views get theirs with the fields of the next commits, and their rows a
/// menu with it.
#[derive(Clone, Debug, PartialEq)]
pub enum On {
    Issues(Vec<String>),
    Project(String),
    Milestone(String),
    Cycle(String),
    View(String),
    Page(String),
    Agent(String),
    /// `collection/NAME`, the collection as the vault shows it.
    Key(String),
    Nothing,
}

/// One action. One that cannot run now has no row.
#[derive(Clone, Debug)]
pub struct Row {
    /// "issue.archive", unique, for tests and "recently used".
    pub id: &'static str,
    /// What the person reads.
    pub name: String,
    /// What else finds it in Cmd K: "delete", "löschen".
    pub words: &'static [&'static str],
    /// Rune spelling: "l", "mod+backspace".
    pub keys: Option<&'static str>,
    /// 0 open, 1 change, 2 add, 3 copy, 9 archive. A line stands between groups.
    pub group: u8,
    pub danger: bool,
    pub act: Act,
    /// Not empty: a submenu.
    pub more: Vec<Row>,
}

/// The rows of all parts for one thing, sorted by group. Inside a group the parts keep this order.
pub fn rows(s: &State, on: &On) -> Vec<Row> {
    let parts = [
        props::rows,
        history::rows,
        capture::rows,
        plan::rows,
        lists::rows,
        palette::rows,
        proposals::rows,
    ];
    let mut all: Vec<Row> = parts.iter().flat_map(|rows| rows(s, on)).collect();
    all.sort_by_key(|r| r.group);
    all
}

/// The action behind a key, also when its row stands in a submenu.
pub fn by_key(s: &State, on: &On, key: &str) -> Option<Act> {
    fn find(rows: Vec<Row>, key: &str) -> Option<Act> {
        rows.into_iter().find_map(|r| {
            if r.keys == Some(key) {
                Some(r.act)
            } else {
                find(r.more, key)
            }
        })
    }
    find(rows(s, on), key)
}

/// What a key or Cmd K means right now: the selection, else the open thing, else the cursor row.
pub fn current(s: &State) -> On {
    if !s.sel.is_empty() {
        return On::Issues(s.sel.iter().cloned().collect());
    }
    if let Some(id) = &s.open {
        return On::Issues(vec![id.clone()]);
    }
    if s.is_list() && s.db.issue(&s.cur).is_some() {
        return On::Issues(vec![s.cur.clone()]);
    }
    match (s.screen, &s.proj) {
        (Screen::Projects, Some(p)) if !s.on_contacts() => On::Project(p.clone()),
        (Screen::Wiki, _) if s.db.page(&s.page).is_some() => On::Page(s.page.clone()),
        _ => On::Nothing,
    }
}

/// Right-click on `e` offers the rows of what it stands for. Does nothing until the native menu
/// (`platform::context`) is there.
pub fn menu(e: El, on: impl Fn(&State) -> On + 'static) -> El {
    let _ = on;
    e
}
