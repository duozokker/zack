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
                    .is_none_or(|p| self.db.project(p).is_some_and(|p| p.remote.is_some())))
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
