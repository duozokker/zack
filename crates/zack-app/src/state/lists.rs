//! Sort, group, filter and saved views.
use super::*;
use crate::actions::{On, Row};

/// Every action of this part. `Act::Lists` carries it.
#[derive(Clone, Debug)]
pub enum Do {}
/// What this part remembers while the window is open.
#[derive(Clone, Debug, Default)]
pub struct Local {}

/// The rows for right-click, Cmd K and keys.
pub fn rows(_: &State, _: &On) -> Vec<Row> {
    vec![]
}

impl State {
    pub(super) fn lists(&mut self, act: Do) {
        match act {}
    }

    /// The issues the current screen is about.
    pub fn pool(&self) -> Vec<&Issue> {
        let d = &self.db;
        let away: HashSet<&str> = d
            .projects
            .iter()
            .filter(|p| p.archived)
            .map(|p| p.id.as_str())
            .collect();
        d.issues
            .iter()
            // On the page of the project itself they stay.
            .filter(|i| self.screen == Screen::Projects || !away.contains(i.project.as_str()))
            .filter(|i| match (self.screen, &self.proj) {
                (Screen::My, _) => {
                    !d.me.is_empty() && (i.who == d.me || d.inbox.iter().any(|a| a.issue == i.id))
                }
                (Screen::Projects, Some(p)) => {
                    i.project == *p
                        && (!d.project(p).is_some_and(|p| p.product) || i.side == self.side)
                }
                (Screen::Projects, None) => d.in_cycle.contains(&i.id),
                _ => {
                    d.matches(i, &self.filter)
                        && (self.view != "Active" || !matches!(i.st, St::Done | St::Backlog))
                }
            })
            .collect()
    }
    /// Issue IDs in the order they are drawn, folded groups left out.
    pub fn order(&self) -> Vec<String> {
        let pool = self.pool();
        St::ORDER
            .into_iter()
            .filter(|s| !(self.fold.contains(s) && (!self.is_board() || *s == St::Done)))
            .flat_map(|s| {
                pool.iter()
                    .filter(move |i| i.st == s)
                    .map(|i| i.id.clone())
                    .collect::<Vec<_>>()
            })
            .collect()
    }
    pub(super) fn first(&self) -> String {
        self.order().into_iter().next().unwrap_or_default()
    }
    pub(super) fn fold_group(&mut self, s: St) {
        if !self.fold.remove(&s) {
            self.fold.insert(s);
        }
    }
    pub(super) fn set_board(&mut self, b: bool) {
        self.board = b;
        if !self.order().contains(&self.cur) {
            self.cur = self.first();
        }
    }
    pub(super) fn open_view(&mut self, name: String) {
        self.commit_inspector();
        let view = self.db.views.iter().find(|v| v.name == name);
        if let Some(v) = view {
            self.board = v.board;
        }
        self.filter = view.map(|v| v.filter.clone()).unwrap_or_default();
        self.view = name;
        self.screen = Screen::Issues;
        self.proj = None;
        self.contacts.leave();
        self.shut();
        self.ov = None;
        self.sel.clear();
        self.cur = self.first();
    }
    pub(super) fn filter_menu(&mut self) {
        let items = [
            "Status",
            "Project",
            "Assignee",
            "Label",
            "Agent drafts",
            "High and urgent",
        ]
        .iter()
        .enumerate()
        .map(|(n, t)| MenuItem {
            glyph: Glyph::None,
            text: (*t).into(),
            on: false,
            act: Act::FilterBy(n as u8),
        })
        .collect();
        self.menu("Filter by", "filter", items);
    }
    pub(super) fn set_filter(&mut self, f: Filter) {
        self.view = if f.is_empty() {
            "All".into()
        } else {
            String::new()
        };
        self.filter = f;
        self.cur = self.first();
    }
    /// `F` opens the filter here.
    pub(crate) fn can_filter(&self) -> bool {
        self.screen == Screen::Issues
    }
    /// The first card of the next column that shows one.
    pub(crate) fn beside(&self, right: bool) -> Option<String> {
        let pool = self.pool();
        let at = self
            .db
            .issue(&self.cur)
            .and_then(|i| St::ORDER.iter().position(|x| *x == i.st))
            .unwrap_or(0);
        let first = |st: &St| {
            let open = !(*st == St::Done && self.fold.contains(st));
            pool.iter()
                .find(|i| i.st == *st && open)
                .map(|i| i.id.clone())
        };
        if right {
            St::ORDER[at + 1..].iter().find_map(first)
        } else {
            St::ORDER[..at].iter().rev().find_map(first)
        }
    }
    /// What this part kept on this device. `theme` is the file next to it.
    pub(super) fn open_lists(&mut self, _theme: &std::path::Path) {}
    /// The data changed: drop what no longer exists.
    pub(super) fn repair_lists(&mut self) {}
    /// Another screen or a project opens: what was put away is no longer looked at.
    pub(super) fn leave_archived(&mut self) {}
    /// Escape in a text field of a page.
    pub(crate) fn leave_name(&mut self) {}

    pub(super) fn filter_by(&mut self, n: u8) {
        let f = self.filter.clone();
        let with = |g: &dyn Fn(&mut Filter)| {
            let mut x = f.clone();
            g(&mut x);
            Act::SetFilter(x)
        };
        let item = |glyph, text: &str, act| MenuItem {
            glyph,
            text: text.into(),
            on: false,
            act,
        };
        let (title, items) = match n {
            0 => (
                "Status",
                St::ORDER
                    .map(|s| item(Glyph::Ring(s), s.name(), with(&|f| f.st = Some(s))))
                    .to_vec(),
            ),
            1 => (
                "Project",
                self.db
                    .active()
                    .map(|p| {
                        item(
                            Glyph::Bead(p.bead),
                            &p.name,
                            with(&|f| f.project = Some(p.id.clone())),
                        )
                    })
                    .collect(),
            ),
            2 => (
                "Assignee",
                vec![
                    item(
                        Glyph::Icon(&icons::USERS),
                        "People",
                        with(&|f| f.agent = Some(false)),
                    ),
                    item(
                        Glyph::Icon(&icons::BOLT),
                        "Agents",
                        with(&|f| f.agent = Some(true)),
                    ),
                ],
            ),
            3 => (
                "Label",
                self.db
                    .labels()
                    .iter()
                    .map(|l| item(Glyph::None, l, with(&|f| f.label = Some(l.clone()))))
                    .collect(),
            ),
            4 => return self.apply(with(&|f| f.draft = true)),
            _ => return self.apply(with(&|f| f.high = true)),
        };
        self.menu(title, "filter", items);
    }
    pub fn can_save_view(&self) -> bool {
        self.live.is_none()
            || (self.filter.st.is_none_or(|s| s.writes().is_some())
                && self
                    .filter
                    .label
                    .as_ref()
                    .is_none_or(|l| self.db.label_ids.contains_key(l))
                && self
                    .filter
                    .project
                    .as_ref()
                    .is_none_or(|p| self.db.project(p).is_some_and(|p| p.remote.is_some()))
                && self
                    .filter
                    .who
                    .as_ref()
                    .is_none_or(|w| self.db.person(w).is_some_and(|w| w.remote.is_some())))
    }
    /// Names of the active filter parts, in chip order.
    pub fn filter_names(&self) -> Vec<String> {
        self.filter_parts().into_iter().map(|p| p.0).collect()
    }
    /// Chips with the filter that remains when the chip is removed.
    pub fn filter_parts(&self) -> Vec<(String, Filter)> {
        let f = &self.filter;
        let mut out = vec![];
        let mut add = |name: String, g: &dyn Fn(&mut Filter)| {
            let mut x = f.clone();
            g(&mut x);
            out.push((name, x));
        };
        if let Some(s) = f.st {
            add(format!("Status: {}", s.name()), &|f| f.st = None);
        }
        if let Some(p) = &f.project {
            let name = self.db.project(p).map_or(p.as_str(), |p| &p.name);
            add(format!("Project: {name}"), &|f| f.project = None);
        }
        if let Some(a) = f.agent {
            add(
                format!("Assignee: {}", if a { "Agents" } else { "People" }),
                &|f| f.agent = None,
            );
        }
        if let Some(l) = &f.label {
            add(format!("Label: {l}"), &|f| f.label = None);
        }
        if f.draft {
            add("Agent drafts".into(), &|f| f.draft = false);
        }
        if f.high {
            add("High and urgent".into(), &|f| f.high = false);
        }
        out
    }
    pub(super) fn save_view(&mut self) {
        if !self.can_save_view() {
            return self.say(
                "Remove the unsupported filter to save this view.",
                ToastAct::None,
            );
        }
        let parts = self.filter_names();
        let name = parts
            .iter()
            .map(|p| p.rsplit(": ").next().unwrap_or(p))
            .collect::<Vec<_>>()
            .join(", ");
        let input = sync::view_input(&name, &self.filter, self.board, &self.db);
        let view = SavedView {
            id: input["id"].as_str().unwrap_or_default().into(),
            private: false,
            mine: true,
            remote: None,
            board: self.board,
            name: name.clone(),
            filter: self.filter.clone(),
            caption: parts.join(", "),
        };
        self.change(format!("View “{name}” saved"), |db| {
            db.views.insert(0, view)
        });
        self.send("view.save", None, input);
        self.view = name;
    }
}
