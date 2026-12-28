//! Grouped proposals and requests with several answers.
use super::*;
use crate::actions::{On, Row};

/// Every action of this part. `Act::Proposals` carries it.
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
    pub(super) fn proposals(&mut self, act: Do) {
        match act {}
    }
}
