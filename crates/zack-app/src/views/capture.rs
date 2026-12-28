//! The small window of the global shortcut. Its field has the key `capture-input`.
use crate::state::State;
use rune::{El, el};

/// What stands in the window. `Overlay::Capture` shows it.
pub fn view(_: &State) -> El {
    el()
}
/// The name of a new collection in the Add key sheet, right below the choice.
pub fn collection(_: &State) -> Option<El> {
    None
}
