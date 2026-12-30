//! What starts the listener at sign-in: a line in the `Run` key of this user. It needs no
//! administrator, and a person finds it in the Task Manager under Startup and can switch it off
//! there. Windows notes that elsewhere, and nothing here touches that note. A program for the
//! console would open a window at sign-in. The app starts it without one, and then the Task Manager
//! calls it Zack. Where the command came alone, `conhost` gives it a window that nobody sees.
//!
//! Windows knows nothing of a crash, so `keep` looks after the listener.
use super::{
    own_group,
    process::{away, is_bound},
    registry::{self, Entry},
    tie,
};
use crate::{
    adapters::Homes,
    daemon::stop,
    error::{Context, EXIT_RECONNECT, Error, Result},
    profile::{Store, valid_profile_id},
    terms,
};
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};

fn name(id: &str) -> String {
    format!("Zack listener {id}")
}
fn system(program: &str) -> PathBuf {
    let root = super::var("SYSTEMROOT").unwrap_or_else(|| r"C:\Windows".into());
    Path::new(&root).join("System32").join(program)
}

/// Has the system start what `service_file` describes, now and at every sign-in, unless this is a
/// test home. `changed`: the file is new. `restart`: the one that runs has an older sign-in.
pub async fn start(
    store: &Store,
    id: &str,
    homes: &Homes,
    changed: bool,
    restart: bool,
) -> Result<()> {
    if homes.isolated {
        return Ok(());
    }
    let known = known(store, id).at("the listener")?;
    if at_login(store, id)?.as_ref() != Some(&known.line) {
        registry::set_at_login(&name(id), &known.line).at("the Run key")?;
    }
    if changed || restart {
        // One that runs already would keep the new one from starting.
        let _ = stop(store, id).await;
    }
    if store.try_lock_daemon(id)?.is_some() {
        launch(store, id, &known).await?;
    }
    for _ in 0..100 {
        if store.try_lock_daemon(id)?.is_none() {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Err(Error::invalid("Windows does not start the listener."))
}
/// The line of Zack in the Run key. An error if the person or another program put something else
/// there under this name.
fn at_login(store: &Store, id: &str) -> Result<Option<String>> {
    let name = name(id);
    match registry::at_login(&name).at("the Run key")? {
        Entry::Missing => Ok(None),
        Entry::Line(line)
            if known(store, id).is_ok_and(|known| known.line == line)
                || is_ours(&line, store.root(), id) =>
        {
            Ok(Some(line))
        }
        _ => Err(Error::invalid(format!(
            "“{name}” in the Run key of Windows is not as Zack left it. Remove that entry, then run this again"
        ))),
    }
}
pub fn lingers() -> bool {
    false
}

/// Starts the listener again, also if the person does not want it at sign-in. It lives on when
/// whoever asked for it ends. `None`: it is not set up here.
/// Windows starts the listener once somebody has signed in.
pub fn linger(on: bool) -> std::result::Result<bool, String> {
    match on {
        true => Err("Windows starts it once somebody has signed in.".into()),
        false => Ok(false),
    }
}
pub async fn wake(store: &Store, id: &str) -> Option<Result<()>> {
    let known = known(store, id).ok()?;
    Some(launch(store, id, &known).await)
}
/// `Invoke-CimMethod` takes up to 25 seconds below Codex, which hands on few variables: its module
/// loads that long. This needs none and takes 0.3. After an error there is no number at all.
const ASK: &str =
    "$r = ([wmiclass]'Win32_Process').Create($env:ZACK_LINE); exit [int]($r.ReturnValue -ne 0)";
/// Agents end what they started: some with everything below it, some with a job that nobody can
/// leave. So this starts a process outside the job, which starts the listener and ends at once.
/// Then nothing leads from the agent to the listener any more. If the job allows nobody to leave,
/// the system itself is asked.
async fn launch(store: &Store, id: &str, known: &Known) -> Result<()> {
    let mut command = std::process::Command::new(&known.exe);
    command
        .args([
            "--profile",
            id,
            "daemon",
            "--foreground",
            "--apart",
            "--keep",
        ])
        .arg(store.root());
    terms::clean(&mut command);
    let status = quiet(away(&mut command)).status().await;
    if status.is_ok_and(|status| status.success()) {
        return Ok(());
    }
    let mut command = std::process::Command::new(system(r"WindowsPowerShell\v1.0\powershell.exe"));
    command.args(["-NoProfile", "-NonInteractive", "-Command", ASK]);
    terms::clean(&mut command).env("ZACK_LINE", &known.line);
    let asked = quiet(own_group(&mut command)).status();
    match tokio::time::timeout(Duration::from_secs(20), asked).await {
        Ok(Ok(status)) if status.success() => Ok(()),
        _ => Err(Error::invalid("Windows did not start the listener.")),
    }
}
fn quiet(command: &mut std::process::Command) -> tokio::process::Command {
    let command = std::mem::replace(command, std::process::Command::new(""));
    let mut command = tokio::process::Command::from(command);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    command
}
/// The process between the two, see `launch`. An error if it is still in a job.
pub fn apart(root: &Path, id: &str) -> Result<()> {
    if is_bound() {
        return Err(Error::invalid("It would end together with its starter."));
    }
    let exe = std::env::current_exe().at("zack binary")?;
    let mut command = std::process::Command::new(&exe);
    command
        .args(["--profile", id, "daemon", "--foreground", "--keep"])
        .arg(root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    own_group(&mut command).spawn().at(exe.display())?;
    Ok(())
}

fn file_name(id: &str) -> String {
    format!("listener-{id}.txt")
}
/// What `service_file` wrote.
struct Known {
    /// What starts at sign-in.
    line: String,
    /// The command itself.
    exe: PathBuf,
}
fn known(store: &Store, id: &str) -> std::io::Result<Known> {
    let text = std::fs::read_to_string(store.root().join(file_name(id)))?;
    let mut lines = text.lines().map(str::to_owned);
    let (Some(line), Some(exe)) = (lines.next(), lines.next()) else {
        return Err(std::io::ErrorKind::InvalidData.into());
    };
    let exe = exe.into();
    Ok(Known { line, exe })
}
/// The file that says what starts at sign-in. The registry has a copy, and the receipt knows only
/// files. Only the `door` writes and removes it.
pub fn service_file(
    store: &Store,
    id: &str,
    exe: &Path,
    homes: &Homes,
) -> Result<(PathBuf, String)> {
    let [file] = service_files(store, id, homes);
    let line = login_line(store.root(), id, exe)?;
    if !homes.isolated {
        at_login(store, id)?;
    }
    Ok((file, format!("{line}\r\n{}\r\n", exe.display())))
}
/// 0.1 did not run on Windows.
pub fn from_0_1(_store: &Store, _id: &str, _file: &[u8]) -> bool {
    false
}
pub fn service_files(store: &Store, id: &str, _homes: &Homes) -> [PathBuf; 1] {
    [store.root().join(file_name(id))]
}
/// Whose listener such a file starts.
pub fn service_id(file: &Path) -> Option<String> {
    let name = file.file_name()?.to_str()?;
    let id = name.strip_prefix("listener-")?.strip_suffix(".txt")?;
    valid_profile_id(id).then(|| id.to_owned())
}
/// One argument the way every program of this system takes its line apart. No path has a quote.
fn quoted(arg: &str) -> String {
    let end = arg.len() - arg.trim_end_matches('\\').len();
    format!("\"{arg}{}\"", r"\".repeat(end))
}
fn login_line(root: &Path, id: &str, exe: &Path) -> Result<String> {
    let app = exe.with_file_name("zack-app.exe");
    let paths = [exe.to_str(), root.to_str(), app.to_str()];
    let [Some(exe), Some(root), Some(beside)] = paths else {
        return Err(Error::invalid(
            "The start at sign-in needs paths of whole characters.",
        ));
    };
    let quiet = match app.is_file() {
        true => format!("{} --listener", quoted(beside)),
        false => {
            let console = system("conhost.exe");
            let console = quoted(&console.to_string_lossy());
            format!("{console} --headless {}", quoted(exe))
        }
    };
    Ok(quiet + &rest(root, id))
}
fn rest(root: &str, id: &str) -> String {
    let root = quoted(root);
    format!(" --profile {id} daemon --foreground --keep {root}")
}
/// Whether `login_line` made this for the same listener, also if the command was in another place
/// then or the file that knows the line is lost. Nothing else may be replaced or removed.
fn is_ours(line: &str, root: &Path, id: &str) -> bool {
    let start = root
        .to_str()
        .and_then(|root| line.strip_suffix(&rest(root, id)));
    let is = |path: &str, name| Path::new(path).is_absolute() && Path::new(path).ends_with(name);
    let parts: Vec<&str> = start.into_iter().flat_map(|s| s.split('"')).collect();
    match parts[..] {
        ["", app, " --listener"] => is(app, "zack-app.exe"),
        ["", console, " --headless ", exe, ""] => {
            Path::new(console) == system("conhost.exe") && is(exe, "zack.exe")
        }
        _ => false,
    }
}
/// Runs the listener and starts it again after a crash. Its sign-in has ended, somebody stopped it
/// or another process looks after it: then this ends as well.
pub async fn keep(root: &Path, id: &str) -> Result<()> {
    let store = Store::open(root)?;
    let exe = std::env::current_exe().at("zack binary")?;
    let mut wait = 5;
    loop {
        // Right before every start, also the first: Windows starts at sign-in what was in the Run
        // key a moment ago, and nobody may get back what they just disconnected.
        if known(&store, id).is_err() {
            return Ok(());
        }
        let began = Instant::now();
        let mut command = tokio::process::Command::new(&exe);
        command
            .args(["--profile", id, "daemon", "--foreground"])
            .env("ZACK_HOME", root)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        own_group(command.as_std_mut());
        let mut child = command.spawn().at(exe.display())?;
        // Whoever ends this process ends the listener.
        let tied = tie(&child);
        let status = child.wait().await.at(exe.display())?;
        drop(tied);
        if status.success() || status.code() == Some(EXIT_RECONNECT.into()) {
            return Ok(());
        }
        // One that cannot start at all is tried again less and less often.
        wait = match began.elapsed() > Duration::from_secs(60) {
            true => 5,
            false => (wait * 2).min(300),
        };
        if store.try_lock_daemon(id).is_ok_and(|lock| lock.is_none()) {
            return Ok(());
        }
        for _ in 0..wait {
            if known(&store, id).is_err() {
                break;
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }
}
/// Takes the line at sign-in away. The listener itself still runs. An error says why the system
/// would still start it.
pub fn end_service(store: &Store, id: &str, homes: &Homes) -> std::result::Result<(), String> {
    if homes.isolated {
        return Ok(());
    }
    // The file may be lost, and the line is there all the same.
    match at_login(store, id).map_err(|e| e.to_string())? {
        None => Ok(()),
        Some(_) => registry::remove_at_login(&name(id)).map_err(|e| format!("The Run key: {e}")),
    }
}
/// Version 1 had none on this system.
pub fn end_earlier(_service: &str, _unit: &Path) -> Result<bool> {
    Ok(true)
}
/// Nothing remembers a file that is gone here.
pub fn forget_services(_: &Homes) {}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn windows_that_says_nothing_has_not_started_it() {
        let asks = |ask: &str| {
            let mut shell =
                std::process::Command::new(system(r"WindowsPowerShell\v1.0\powershell.exe"));
            shell.args(["-NoProfile", "-NonInteractive", "-Command", ask]);
            let shell = own_group(shell.env("ZACK_LINE", "cmd.exe /c exit"));
            shell.output().unwrap().status.success()
        };
        assert!(asks(ASK));
        assert!(!asks(&ASK.replace(".Create(", ".Refuse(")));
    }
    #[test]
    fn a_line_at_sign_in_has_whole_arguments() {
        let (exe, root) = (Path::new(r"C:\Jörg & Co\zack.exe"), Path::new(r"D:\"));
        let line = login_line(root, "p-0a1b2c3d", exe).unwrap();
        let end = r#"conhost.exe" --headless "C:\Jörg & Co\zack.exe" --profile p-0a1b2c3d daemon --foreground --keep "D:\\""#;
        assert!(line.ends_with(end), "{line}");
        let ours = |line: &str| is_ours(line, root, "p-0a1b2c3d");
        assert!(ours(&line));
        assert!(!is_ours(&line, root, "p-0a1b2c3e"));
        assert!(!is_ours(&line, Path::new(r"C:\"), "p-0a1b2c3d"));
        for (from, to) in [
            (r"Co\zack.exe", r"Co\my.exe"),
            ("conhost", "launcher"),
            ("--foreground", "--foreground --more"),
        ] {
            assert!(!ours(&line.replace(from, to)), "{to}");
        }
        assert!(!ours(&format!("cmd /c {line}")) && !ours(&format!("{line} & x")));
        let dir = std::env::temp_dir().join(format!("zack-line-{}", zack_proto::Id::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("zack-app.exe"), "").unwrap();
        let line = login_line(root, "p-0a1b2c3d", &dir.join("zack.exe")).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(ours(&line));
        let end =
            r#"zack-app.exe" --listener --profile p-0a1b2c3d daemon --foreground --keep "D:\\""#;
        assert!(line.ends_with(end), "{line}");
        assert_eq!(
            service_id(Path::new(r"C:\x\listener-p-0a1b2c3d.txt")).as_deref(),
            Some("p-0a1b2c3d")
        );
    }
}
