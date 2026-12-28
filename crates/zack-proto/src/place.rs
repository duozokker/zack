//! Where Zack is on a computer, for everybody who has to know: the app puts itself there and
//! updates itself, and `zack setup` installs, finds and removes it.

/// What the system calls the app: its bundle, its desktop entry, its service.
pub const APP_ID: &str = "io.github.duozokker.zack";
/// The folder in the home that the app for Linux makes for itself and its updates.
pub const LINUX_AROUND: &str = ".local/lib/zack-app";
/// The app itself in there, with `bin` and `share`.
pub const LINUX_APP: &str = ".local/lib/zack-app/app";
/// The list that the app keeps of its own files, at the top of its folder.
pub const APP_LIST: &str = "zack-files.json";
