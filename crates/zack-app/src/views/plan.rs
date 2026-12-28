//! Settings of a project, and the projects that were put away.
use crate::model::Project;
use crate::state::State;
use crate::state::plan::Sheet;
use rune::El;

/// What [`crate::state::Overlay::Plan`] shows.
pub fn sheet(_: &State, x: &Sheet) -> El {
    match *x {}
}

/// Stands under the facts of a project page.
pub fn settings(_: &State, _: &Project) -> Option<El> {
    None
}

/// Stands under the table of projects.
pub fn archived(_: &State) -> Option<El> {
    None
}
