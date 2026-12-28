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
    /// Opens an own menu for this property. False leaves it to the plain one.
    pub(super) fn props_menu(&mut self, _: Prop, _ids: &[String], _anchor: &str) -> bool {
        false
    }
}
