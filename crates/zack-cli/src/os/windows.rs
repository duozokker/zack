//! Windows. Every call of the system that std does not offer is below this module.
use crate::error::{Context, Result};
use std::{
    ffi::OsString,
    fs::{FileType, Metadata},
    io,
    path::{Path, PathBuf},
    process::ExitStatus,
};
use tokio::{
    io::{AsyncWrite, AsyncWriteExt},
    signal::windows::{CtrlBreak, CtrlC, CtrlClose, CtrlLogoff, CtrlShutdown},
};

mod channel;
mod click;
mod clients;
pub(crate) mod files;
mod process;
mod registry;
pub(crate) mod security;
pub mod service;
mod terminal;
pub use channel::{
    Line, Listener, accept, answers, bind, connect, finish, listener_at, same_user, unbind,
};
pub use click::double_click;
pub use clients::{SHOWS_CHANGES, WRAPPERS, lived, machine_id, program_in};
pub use files::{canonicalize, identity};
pub use process::{
    GATE, Paused, Tied, born, end, group, own_group, parent, parent_id, process, started, tie,
};
pub use terminal::Terminal;

use super::Stop;

// ---- The person's folders and variables ----

fn var(name: &str) -> Option<OsString> {
    std::env::var_os(name).filter(|v| !v.is_empty())
}
/// Git Bash sets `HOME` too, and only for the programs that it starts.
pub fn home() -> Option<OsString> {
    var(HOME)
}
/// What stands for `home` in a message.
pub const HOME: &str = "USERPROFILE";
/// Zack's folder if no variable of its own names one.
pub fn zack_folder() -> Option<PathBuf> {
    var("APPDATA").map(|dir| Path::new(&dir).join("zack"))
}
/// What a program that Zack starts gets to know on this system, besides what it gets on all.
pub const HANDED_ON: &[&str] = &[
    "ALLUSERSPROFILE",
    "APPDATA",
    "COMMONPROGRAMFILES",
    "COMMONPROGRAMFILES(X86)",
    "COMMONPROGRAMW6432",
    "COMPUTERNAME",
    "COMSPEC",
    "HOMEDRIVE",
    "HOMEPATH",
    "LOCALAPPDATA",
    "NUMBER_OF_PROCESSORS",
    "OS",
    "PATHEXT",
    "PROCESSOR_ARCHITECTURE",
    "PROCESSOR_IDENTIFIER",
    "PROGRAMDATA",
    "PROGRAMFILES",
    "PROGRAMFILES(X86)",
    "PROGRAMW6432",
    "PSMODULEPATH",
    "PUBLIC",
    "SESSIONNAME",
    "SYSTEMDRIVE",
    "SYSTEMROOT",
    "TEMP",
    "TMP",
    "USERDOMAIN",
    "USERNAME",
    "USERPROFILE",
    "WINDIR",
];
/// Names that change how a process loads or runs code on this system, besides those of all.
pub const DANGEROUS: &[&str] = &[
    "APPDATA",
    "COMSPEC",
    "HOMEDRIVE",
    "HOMEPATH",
    "LOCALAPPDATA",
    "PATHEXT",
    "PROGRAMDATA",
    "PROGRAMFILES",
    "PSMODULEPATH",
    "SYSTEMDRIVE",
    "SYSTEMROOT",
    "USERPROFILE",
    "WINDIR",
];
/// Whether two variables are the same one. `Path` and `PATH` are.
pub fn same_name(one: &str, other: &str) -> bool {
    one.eq_ignore_ascii_case(other)
}
/// Whether the name of a variable begins like this.
pub fn name_begins(name: &str, start: &str) -> bool {
    name.get(..start.len())
        .is_some_and(|head| same_name(head, start))
}

// ---- Files ----

/// The line between processes leaves no file here.
pub fn is_socket(_: FileType) -> bool {
    false
}
/// This system has access lists instead. `door/dir_windows.rs` makes one for a mode without rights
/// for others, and a file that is replaced hands its own list on.
pub fn mode(_: &Metadata) -> u32 {
    0o644
}
/// Only for what is in a folder that `Dir` has checked, because no other user can put a file there.
pub fn is_mine(_: &Metadata) -> bool {
    true
}
pub fn runnable(file: &Path) -> bool {
    let ends = |end: &str| {
        file.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(end))
    };
    file.is_file() && ["exe", "com", "cmd", "bat"].into_iter().any(ends)
}
pub fn symlink(target: &Path, link: &Path) -> io::Result<()> {
    std::os::windows::fs::symlink_file(target, link)
}

// ---- What a process hears and says ----

/// Where the replies of a server go.
pub trait Out: AsyncWrite + Unpin + Send + 'static {}
impl<T: AsyncWrite + Unpin + Send + 'static> Out for T {}
/// Waits until something can be written. Nothing tells that for a pipe whose reader waits already,
/// so this writes a space. In front of a line of JSON it says nothing.
pub async fn room(output: &mut impl Out) {
    if output.write_all(b" ").await.is_ok() {
        let _ = output.flush().await;
    }
}

/// Hears when this process has to end. From then on the system does not end it by itself.
pub struct Stops {
    c: CtrlC,
    pause: CtrlBreak,
    close: CtrlClose,
    logoff: CtrlLogoff,
    shutdown: CtrlShutdown,
}
impl Stops {
    /// The window of a console that closes takes its programs along here in any case.
    pub fn new(_hangup: bool) -> Result<Self> {
        use tokio::signal::windows;
        Ok(Self {
            c: windows::ctrl_c().at("signal")?,
            pause: windows::ctrl_break().at("signal")?,
            close: windows::ctrl_close().at("signal")?,
            logoff: windows::ctrl_logoff().at("signal")?,
            shutdown: windows::ctrl_shutdown().at("signal")?,
        })
    }
    pub async fn next(&mut self) -> Stop {
        tokio::select! {
            _ = self.c.recv() => Stop::Interrupt,
            _ = self.pause.recv() => Stop::Terminate,
            _ = self.close.recv() => Stop::Hangup,
            _ = self.logoff.recv() => Stop::Terminate,
            _ = self.shutdown.recv() => Stop::Terminate,
        }
    }
}
/// Every program in a console hears the same as this one, so there is nothing to pass on.
pub async fn pass_on(_: Stop, _child: u32) {}
/// The status of a child in the 8 bits that this process has for it. A failure stays one.
pub fn exit_code(status: ExitStatus) -> u8 {
    /// `STATUS_CONTROL_C_EXIT`
    const CTRL_C: i32 = 0xC000_013A_u32 as i32;
    match status.code() {
        Some(CTRL_C) => 130,
        Some(code) => u8::try_from(code).unwrap_or(1),
        None => 1,
    }
}
/// The program that a person or a file calls by this name. The system itself finds only an `.exe`,
/// and many a tool is a `.cmd`.
pub fn program(name: &str) -> PathBuf {
    let ends = ["", ".com", ".exe", ".bat", ".cmd"];
    let named = |at: &Path| {
        let mut all = ends.iter().map(|end| {
            let mut file = at.as_os_str().to_owned();
            file.push(end);
            PathBuf::from(file)
        });
        all.find(|file| runnable(file))
    };
    let own = Path::new(name);
    let found = match name.contains(['/', '\\', ':']) {
        true => named(own),
        false => std::env::split_paths(&var("PATH").unwrap_or_default())
            .filter(|dir| dir.is_absolute())
            .find_map(|dir| named(&dir.join(name))),
    };
    found.unwrap_or_else(|| own.into())
}
/// The name of this computer.
pub fn computer() -> Option<String> {
    var("COMPUTERNAME")?.into_string().ok()
}
