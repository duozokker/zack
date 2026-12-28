//! Everything that differs between systems. Both sides have the same functions, and the rest of the
//! code asks here and has no `cfg` of its own. Only `door/dir.rs` has its own twin, because the
//! handles of folders are a world of their own.
#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;
#[cfg(unix)]
pub use unix::*;
#[cfg(windows)]
pub use windows::*;

/// What the system tells a process that has to end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    /// Ctrl-C.
    Interrupt,
    Terminate,
    /// The terminal is gone.
    Hangup,
}
/// Whether a process still runs, and since when.
pub enum Started {
    At(String),
    /// It runs, and this system does not tell since when.
    Unknown,
    No,
}
/// Names and values.
pub type Env = Vec<(String, String)>;
