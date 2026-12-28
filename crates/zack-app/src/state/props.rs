//! Properties of an issue: status, labels, dates, sub-issues, private.
use super::*;
use crate::actions::{On, Row};
use rune::KeyEvent;

/// Every action of this part. `Act::Props` carries it.
#[derive(Clone, Debug)]
pub enum Do {}
/// What this part remembers while the window is open.
#[derive(Clone, Debug, Default)]
pub struct Local {}

/// What is open in [`Overlay::Props`].
#[derive(Clone, Debug)]
pub enum Sheet {}
impl Sheet {
    /// The text field it starts in.
    pub fn field(&self) -> Option<&'static str> {
        match *self {}
    }
}
/// A key while a sheet is open. Escape never comes here.
pub fn key(_: &mut State, _: &KeyEvent, _: &mut Tx) -> bool {
    false
}

/// The rows for right-click, Cmd K and keys.
pub fn rows(_: &State, _: &On) -> Vec<Row> {
    vec![]
}

impl State {
    pub(super) fn props(&mut self, act: Do) {
        match act {}
    }
    pub(super) fn write_status(&mut self, ids: Vec<String>, stored: Stored) {
        let st = stored.plain();
        let done = self.set(
            &ids,
            format!("moved to {}", st.name()),
            |_, i| format!("changed status from {} to {}", i.st.name(), st.name()),
            |i| {
                i.stored = stored;
                i.unmet = false;
            },
        );
        // An open question or blocker still decides what is shown. Say so instead of looking broken.
        if let [id] = &done[..]
            && let Some(i) = self.db.issue(id)
            && i.st != st
        {
            let why = if i.st == St::Needs {
                "a question is still open"
            } else {
                "another issue still blocks it"
            };
            self.say(
                format!("{id} is set to {}, but {why}", st.name()),
                ToastAct::Undo,
            );
        }
        for id in done {
            let r = self.remote(&id);
            self.send("issue.transition", r, json!({"status": stored.wire()}));
        }
    }
    /// Opens an own menu for this property. False leaves it to the plain one.
    pub(super) fn props_menu(&mut self, _: Prop, _ids: &[String], _anchor: &str) -> bool {
        false
    }
}
