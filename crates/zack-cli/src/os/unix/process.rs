//! Processes of this user, as far as the system tells about them.
use super::super::{Env, Started};
use std::{
    fs, io,
    process::{Command, Stdio},
};
use tokio::{
    io::AsyncWriteExt,
    process::{Child, ChildStdin},
};

pub fn parent_id() -> u32 {
    std::os::unix::process::parent_id()
}
/// Whoever ends the starter does not end this one, and it can be ended with all that it starts.
pub fn own_group(command: &mut Command) -> &mut Command {
    std::os::unix::process::CommandExt::process_group(command, 0)
}
/// Nothing here. `pass_on` tells a child what this process hears before it ends.
pub struct Tied(());
pub fn tie(_child: &Child) -> Tied {
    Tied(())
}
/// A line of shell that `Paused` needs before the program, if this system has no other way.
pub const GATE: Option<&str> = Some("read -r go && exec \"$@\" </dev/null");
/// A program that was started and does nothing yet. It ends when this process dies before `go`.
pub struct Paused(Option<ChildStdin>);
impl Paused {
    /// The command begins with `GATE`. It gets no input and has its `own_group`.
    pub fn start(command: &mut tokio::process::Command) -> io::Result<(Child, Self)> {
        command.stdin(Stdio::piped());
        own_group(command.as_std_mut());
        let mut child = command.spawn()?;
        let gate = child.stdin.take();
        Ok((child, Self(gate)))
    }
    /// An error means that nobody knows whether it began.
    pub async fn go(&mut self) -> io::Result<()> {
        match &mut self.0 {
            Some(gate) => gate.write_all(b"go\n").await,
            None => Ok(()),
        }
    }
}
/// Ends a process that has its `own_group`, with everything it started there. `hard`: without a
/// chance to tidy up.
pub async fn end(pid: u32, hard: bool) {
    let signal = if hard { "KILL" } else { "TERM" };
    let mut kill = tokio::process::Command::new("/bin/sh");
    let kill = kill.args(["-c", &format!("kill -s {signal} -- -{pid}")]);
    let _ = kill.stderr(Stdio::null()).status().await;
}
pub(super) fn stat(pid: u32) -> Option<Vec<String>> {
    let text = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The name before the last bracket can hold anything.
    let fields = text.rsplit_once(')')?.1.split_whitespace();
    Some(fields.map(str::to_owned).collect())
}
pub fn started(pid: u32) -> Started {
    if cfg!(target_os = "linux") {
        return match stat(pid).and_then(|f| f.get(19).cloned()) {
            Some(at) => Started::At(at),
            None => Started::No,
        };
    }
    match ps(pid, "pid=") {
        Some(_) => Started::Unknown,
        None => Started::No,
    }
}
pub(super) fn ps(pid: u32, what: &str) -> Option<String> {
    let args = ["-o", what, "-p", &pid.to_string()];
    let out = Command::new("ps").args(args).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (out.status.success() && !text.is_empty()).then_some(text)
}
pub fn parent(pid: u32) -> Option<u32> {
    let id = match cfg!(target_os = "linux") {
        true => stat(pid)?.get(1)?.parse().ok()?,
        false => ps(pid, "ppid=")?.parse().ok()?,
    };
    (id > 1).then_some(id)
}
pub fn group(pid: u32) -> Option<u32> {
    match cfg!(target_os = "linux") {
        true => stat(pid)?.get(2)?.parse().ok(),
        false => ps(pid, "pgid=")?.parse().ok(),
    }
}
/// A process and when it began, because numbers are used again. `None` once it has ended.
pub fn born(pid: u32) -> Option<String> {
    let began = match cfg!(target_os = "linux") {
        true => stat(pid).filter(|s| s[0] != "Z")?.get(19)?.clone(),
        false => ps(pid, "lstart=")?,
    };
    Some(format!("{pid} {began}"))
}
/// The arguments and the environment with which a process of this user was started. It may have
/// changed neither, because no system tells that.
pub fn process(pid: u32) -> Option<(Vec<String>, Env)> {
    let (args, env) = raw(pid)?;
    let text = |part: &[u8]| String::from_utf8_lossy(part).into_owned();
    let pair = |part: &[u8]| {
        let part = text(part);
        let (name, value) = part.split_once('=')?;
        Some((name.to_owned(), value.to_owned()))
    };
    Some((
        args.iter().map(|a| text(a)).collect(),
        env.iter().filter_map(|e| pair(e)).collect(),
    ))
}
type Parts = Vec<Vec<u8>>;
#[cfg(not(target_os = "macos"))]
fn raw(pid: u32) -> Option<(Parts, Parts)> {
    let parts = |name: &str| -> Option<Parts> {
        let bytes = std::fs::read(format!("/proc/{pid}/{name}")).ok()?;
        let bytes = bytes.strip_suffix(b"\0").unwrap_or(&bytes);
        let parts = bytes.split(|b| *b == 0).map(<[u8]>::to_vec);
        Some(if bytes.is_empty() {
            vec![]
        } else {
            parts.collect()
        })
    };
    Some((parts("cmdline")?, parts("environ").unwrap_or_default()))
}
#[cfg(target_os = "macos")]
fn raw(pid: u32) -> Option<(Parts, Parts)> {
    use std::ffi::{c_int, c_void};
    unsafe extern "C" {
        fn sysctl(
            name: *mut c_int,
            count: u32,
            old: *mut c_void,
            old_len: *mut usize,
            new: *mut c_void,
            new_len: usize,
        ) -> c_int;
    }
    const CTL_KERN: c_int = 1;
    const KERN_PROCARGS2: c_int = 49;
    let mut name = [CTL_KERN, KERN_PROCARGS2, c_int::try_from(pid).ok()?];
    // The most that the system lets a process start with.
    let mut bytes = vec![0_u8; 1024 * 1024];
    let mut len = bytes.len();
    // SAFETY: `name` has three parts, and `len` is the size of `bytes`.
    let failed = unsafe {
        sysctl(
            name.as_mut_ptr(),
            3,
            bytes.as_mut_ptr().cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    if failed != 0 {
        return None;
    }
    bytes.truncate(len);
    // How many arguments, the path of the program, zeros, the arguments, the environment.
    let (count, rest) = bytes.split_first_chunk::<4>()?;
    let count = usize::try_from(i32::from_ne_bytes(*count)).ok()?;
    let path = rest.iter().position(|b| *b == 0)?;
    let rest = &rest[path..];
    let rest = &rest[rest.iter().position(|b| *b != 0)?..];
    let mut parts = rest.split(|b| *b == 0).map(<[u8]>::to_vec);
    let args: Parts = parts.by_ref().take(count).collect();
    let env = parts.take_while(|part| !part.is_empty()).collect();
    (args.len() == count).then_some((args, env))
}
