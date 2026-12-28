//! Every action exists once, as a [`Row`]. Right-click, Cmd K and one key read the same rows.
//!
//! Each part writes its rows in its own `state/<part>.rs`. This file only puts them together.
use crate::state::{
    Act, Prop, Screen, State, capture, history, lists, palette, plan, proposals, props,
};
use rune::El;

/// What an action is about. The strings are the `id` of the thing in [`crate::model::Db`].
#[derive(Clone, Debug, PartialEq)]
pub enum On {
    Issues(Vec<String>),
    Project(String),
    Milestone(String),
    Cycle(String),
    View(String),
    Page(String),
    Agent(String),
    /// One line in the history of an issue. The part `history` names the lines.
    Line {
        issue: String,
        line: String,
    },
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
        today,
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

/// What the app could do before the parts came.
fn today(s: &State, on: &On) -> Vec<Row> {
    let row = |id, name: &str, group, act| Row {
        id,
        name: name.into(),
        words: &[],
        keys: None,
        group,
        danger: false,
        act,
        more: vec![],
    };
    let ids = match on {
        On::Issues(ids) => ids,
        // What is open already does not open again.
        On::Project(p)
            if s.screen == Screen::Projects
                && s.proj.as_ref() == Some(p)
                && s.open.is_none()
                && !s.on_contacts() =>
        {
            return vec![];
        }
        On::Page(p) if s.screen == Screen::Wiki && s.page == *p && s.open.is_none() => {
            return vec![];
        }
        On::Project(p) => return vec![row("project.open", "Open", 0, Act::OpenProject(p.clone()))],
        On::Page(p) => return vec![row("page.open", "Open", 0, Act::OpenPage(p.clone()))],
        _ => return vec![],
    };
    let found: Vec<_> = ids.iter().filter_map(|i| s.db.issue(i)).collect();
    if found.is_empty() {
        return vec![];
    }
    let mut out = vec![];
    if let [i] = found[..] {
        if s.open.as_ref() != Some(&i.id) {
            out.push(Row {
                keys: Some("enter"),
                ..row("issue.open", "Open", 0, Act::Open(i.id.clone()))
            });
        }
        out.push(row(
            "issue.link",
            "Copy link",
            3,
            Act::CopyLink(i.id.clone()),
        ));
        if i.draft {
            out.push(row(
                "issue.approve",
                "Approve",
                1,
                Act::Approve(i.id.clone()),
            ));
            out.push(Row {
                words: &["delete", "remove", "löschen", "verwerfen"],
                danger: true,
                ..row(
                    "issue.discard",
                    "Discard draft",
                    9,
                    Act::Discard(i.id.clone()),
                )
            });
        }
    }
    // A draft only waits for a yes or a no.
    let ids: Vec<String> = found
        .iter()
        .filter(|i| !i.draft)
        .map(|i| i.id.clone())
        .collect();
    if ids.is_empty() {
        return out;
    }
    let choose = |id, name, p, keys| Row {
        keys,
        ..row(id, name, 1, Act::IssueMenu(p, ids.clone()))
    };
    out.extend([
        choose("issue.priority", "Priority…", Prop::Priority, Some("p")),
        choose("issue.assign", "Assign to…", Prop::Who, Some("a")),
        choose("issue.move", "Move to project…", Prop::Project, None),
    ]);
    out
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
