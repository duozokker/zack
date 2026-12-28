//! What `seat` has to know about this system to find the clients of agents.
use super::super::Started;
use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// How many shells and wrappers can be between a client and this process, and the client itself.
/// One command in Git Bash is three of them already.
pub const WRAPPERS: usize = 8;

/// Whether `process` shows an environment as the process has changed it. The one from its start is
/// nowhere here.
pub const SHOWS_CHANGES: bool = true;

/// What this computer calls itself for good.
pub fn machine_id() -> Option<String> {
    let mut reg = Command::new(Path::new(&super::var("SYSTEMROOT")?).join(r"System32\reg.exe"));
    let query = [
        "query",
        r"HKLM\SOFTWARE\Microsoft\Cryptography",
        "/v",
        "MachineGuid",
        "/reg:64",
    ];
    let query = super::own_group(&mut reg).args(query).stdin(Stdio::null());
    let said = String::from_utf8(query.output().ok()?.stdout).ok()?;
    // Name, kind and value.
    let line = said.lines().find(|line| line.contains("MachineGuid"))?;
    line.split_whitespace().nth(2).map(str::to_owned)
}
/// The program with this name in one of the folders of a `PATH`. Many a client is only a `.cmd`,
/// and without an ending there is a script for Git Bash beside it.
pub fn program_in(path: &OsStr, name: &str) -> Option<PathBuf> {
    let folders = std::env::split_paths(path).filter(|dir| dir.is_absolute());
    folders
        .flat_map(|dir| ["exe", "cmd"].map(|end| dir.join(format!("{name}.{end}"))))
        .find(|file| super::runnable(file))
}
/// For how long this process has been running.
pub fn lived(pid: u32) -> Option<Duration> {
    /// The system counts from the year 1601.
    const BEFORE: Duration = Duration::from_secs(11_644_473_600);
    let Started::At(began) = super::started(pid) else {
        return None;
    };
    let began = Duration::from_nanos(began.parse::<u64>().ok()?.checked_mul(100)?);
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()? + BEFORE;
    Some(now.saturating_sub(began))
}
