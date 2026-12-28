//! What happened to an issue, undo per line, comments.
use super::*;
use crate::actions::{On, Row};

/// Every action of this part. `Act::History` carries it.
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
    pub(super) fn history(&mut self, act: Do) {
        match act {}
    }
    /// Another issue is open now, or none. The comment box belongs to the one that is.
    pub(super) fn history_switch(&mut self) {
        if self.open.is_some() {
            self.comment.clear();
        }
    }
    /// The server refused to undo a change. The toast already says so.
    pub(super) fn history_refused(&mut self, _: &Pending) {}
}
