//! What `seat` has to know about this system to find the clients of agents.
use super::process::{ps, stat};
use std::{ffi::OsStr, fs, path::PathBuf, process::Command, time::Duration};

/// How many shells and wrappers can be between a client and this process, and the client itself.
pub const WRAPPERS: usize = 4;

/// Whether `process` shows an environment as the process has changed it. Here it is the one from its
/// start.
pub const SHOWS_CHANGES: bool = false;

/// What this computer calls itself for good.
pub fn machine_id() -> Option<String> {
    match cfg!(target_os = "macos") {
        true => {
            let mut sysctl = Command::new("/usr/sbin/sysctl");
            let out = sysctl.args(["-n", "kern.uuid"]).output();
            out.ok().and_then(|o| String::from_utf8(o.stdout).ok())
        }
        false => fs::read_to_string("/etc/machine-id").ok(),
    }
}
/// The program with this name in one of the folders of a `PATH`.
pub fn program_in(path: &OsStr, name: &str) -> Option<PathBuf> {
    std::env::split_paths(path)
        .map(|dir| dir.join(name))
        .find(|file| file.is_absolute() && super::runnable(file))
}
/// For how long this process has been running.
pub fn lived(pid: u32) -> Option<Duration> {
    let seconds = if cfg!(target_os = "linux") {
        let uptime = fs::read_to_string("/proc/uptime").ok()?;
        let uptime: f64 = uptime.split(' ').next()?.parse().ok()?;
        // In hundredths of a second since the start of the computer.
        uptime - stat(pid)?.get(19)?.parse::<f64>().ok()? / 100.0
    } else {
        // Days, hours, minutes and seconds: 2-03:04:05.
        let since = ps(pid, "etime=")?;
        let (days, time) = since.split_once('-').unwrap_or(("0", &since));
        let mut parts = time.split(':').map(|n| n.parse::<f64>().ok());
        let time = parts.try_fold(0.0, |all, n| Some(all * 60.0 + n?))?;
        days.parse::<f64>().ok()? * 86_400.0 + time
    };
    Duration::try_from_secs_f64(seconds.max(0.0)).ok()
}
