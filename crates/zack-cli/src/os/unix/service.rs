//! What starts the listener at sign-in and after a crash: launchd on a Mac, systemd on Linux.
use crate::{
    adapters::Homes,
    daemon::stop,
    error::{Error, Result},
    profile::{Store, valid_profile_id},
};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

fn unit_quote(value: &str) -> String {
    let escaped = value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('%', "%%");
    format!("\"{escaped}\"")
}
pub fn unit_text(store: &Store, id: &str, exe: &Path) -> Result<String> {
    let paths = [exe.to_str(), store.root().to_str()];
    let [Some(exe), Some(root)] = paths else {
        return Err(Error::invalid("The service needs UTF-8 paths."));
    };
    if [exe, root].iter().any(|p| p.contains(['\n', '\r'])) {
        return Err(Error::invalid(
            "The service needs paths without line breaks.",
        ));
    }
    Ok(format!(
        "[Unit]\nDescription=Zack listener {id}\n\n[Service]\nEnvironment={}\nExecStart={} --profile {id} daemon --foreground\nRestart=on-failure\nRestartSec=5\nKillMode=process\nRestartPreventExitStatus={}\nNoNewPrivileges=true\nUMask=0077\n\n[Install]\nWantedBy=default.target\n",
        unit_quote(&format!("ZACK_HOME={root}")),
        unit_quote(&exe.replace('$', "$$")),
        crate::error::EXIT_RECONNECT,
    ))
}
/// Has the service manager start what `service_file` describes, unless this is a test home.
/// `changed`: the file is new. `restart`: the one that runs has an older sign-in.
pub async fn start(
    store: &Store,
    id: &str,
    homes: &Homes,
    changed: bool,
    restart: bool,
) -> Result<()> {
    match cfg!(target_os = "macos") {
        true => launch_agent(store, id, homes, changed, restart, &call).await,
        false => service(id, homes, changed || restart),
    }
}
/// The file with which the service manager of this system finds the listener, and what is in it.
/// Only the `door` writes and removes it.
pub fn service_file(
    store: &Store,
    id: &str,
    exe: &Path,
    homes: &Homes,
) -> Result<(PathBuf, String)> {
    let [agent, unit] = service_files(store, id, homes);
    Ok(match cfg!(target_os = "macos") {
        true => (agent, agent_text(store, id, exe)?),
        false => (unit, unit_text(store, id, exe)?),
    })
}
/// Has the service manager start the listener again. `None`: a process that this one starts can live
/// on without it, so nobody has to ask.
pub async fn wake(_store: &Store, _id: &str) -> Option<Result<()>> {
    None
}
/// Those of both systems.
pub fn service_files(_store: &Store, id: &str, homes: &Homes) -> [PathBuf; 2] {
    let unit = format!("systemd/user/zack-{id}.service");
    [agent_path(id, homes), homes.config.join(unit)]
}
/// Whose listener such a file starts.
pub fn service_id(file: &Path) -> Option<String> {
    let name = file.file_name()?.to_str()?;
    let agent = || name.strip_prefix(AGENT)?.strip_suffix(".plist");
    let unit = name.strip_prefix("zack-");
    let id = unit
        .and_then(|n| n.strip_suffix(".service"))
        .or_else(agent)?;
    valid_profile_id(id).then(|| id.to_owned())
}

const AGENT: &str = "io.github.duozokker.zack.listener.";
fn agent_label(id: &str) -> String {
    format!("{AGENT}{id}")
}
fn agent_path(id: &str, homes: &Homes) -> PathBuf {
    let dir = homes.home.join("Library/LaunchAgents");
    dir.join(format!("{}.plist", agent_label(id)))
}
/// `gui/<uid>` is the session of whoever sits at this Mac.
fn agent_domain() -> String {
    format!("gui/{}", crate::dir::effective_uid())
}
/// Starts at sign-in and after a crash. launchd knows only success and failure, so with
/// `--launchd` a listener whose sign-in has ended leaves with success and stays away.
fn agent_text(store: &Store, id: &str, exe: &Path) -> Result<String> {
    let paths = [exe.to_str(), store.root().to_str()];
    let [Some(exe), Some(root)] = paths else {
        return Err(Error::invalid("The service needs UTF-8 paths."));
    };
    if [exe, root].iter().any(|p| p.contains(char::is_control)) {
        return Err(Error::invalid(
            "The service needs paths without line breaks.",
        ));
    }
    let text = |s: &str| {
        let s = s.replace('&', "&amp;").replace('<', "&lt;");
        format!("<string>{}</string>", s.replace('>', "&gt;"))
    };
    let args = [exe, "--profile", id, "daemon", "--foreground", "--launchd"];
    let args: String = args.into_iter().map(text).collect();
    Ok(format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>Label</key>{}
<key>ProgramArguments</key><array>{args}</array>
<key>EnvironmentVariables</key><dict><key>ZACK_HOME</key>{}</dict>
<key>RunAtLoad</key><true/>
<key>KeepAlive</key><dict><key>SuccessfulExit</key><false/></dict>
<key>ThrottleInterval</key><integer>10</integer>
<key>ProcessType</key><string>Background</string>
<key>Umask</key><integer>63</integer>
</dict></plist>
"#,
        text(&agent_label(id)),
        text(root)
    ))
}
/// A call of the service manager. An error is what it said.
type Call<'a> = dyn Fn(&str, &[&str]) -> std::result::Result<(), String> + Sync + 'a;
fn call(program: &str, args: &[&str]) -> std::result::Result<(), String> {
    let output = std::process::Command::new(program).args(args).output();
    let output = output.map_err(|e| format!("{program}: {e}"))?;
    if output.status.success() {
        return Ok(());
    }
    let why = String::from_utf8_lossy(&output.stderr);
    Err(format!(
        "{program} {} failed: {}",
        args.join(" "),
        why.trim()
    ))
}
async fn launch_agent(
    store: &Store,
    id: &str,
    homes: &Homes,
    changed: bool,
    restart: bool,
    call: &Call<'_>,
) -> Result<()> {
    if homes.isolated {
        return Ok(());
    }
    let path = agent_path(id, homes);
    let domain = agent_domain();
    let target = format!("{domain}/{}", agent_label(id));
    let file = path.to_string_lossy();
    let launchctl = |args: &[&str]| call("launchctl", args);
    launchctl(&["print", &domain]).map_err(|why| {
        Error::invalid(format!(
            "Nobody is signed in at the screen of this Mac. {why}"
        ))
    })?;
    let loaded = launchctl(&["print", &target]).is_ok();
    if loaded && !changed && !restart {
        // Does nothing while it runs.
        return launchctl(&["kickstart", &target]).map_err(Error::Invalid);
    }
    // When this fails, the new one cannot be loaded either, and that has a reason too.
    let ended = match loaded {
        true => launchctl(&["bootout", &target]),
        false => Ok(()),
    };
    // One without launchd would keep the new one from starting.
    let _ = stop(store, id).await;
    let mut why = String::new();
    for _ in 0..20 {
        match launchctl(&["bootstrap", &domain, &file]) {
            Ok(()) => return Ok(()),
            Err(e) => why = e,
        }
        // After a bootout launchd needs a moment.
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let ended = ended.err().map(|e| format!("{e}. ")).unwrap_or_default();
    Err(Error::invalid(format!("{ended}{why}")))
}
fn service(id: &str, homes: &Homes, restart: bool) -> Result<()> {
    if homes.isolated {
        return Ok(());
    }
    let name = format!("zack-{id}.service");
    let start = if restart { "restart" } else { "start" };
    for args in [&["daemon-reload"][..], &["enable", &name], &[start, &name]] {
        call("systemctl", &[&["--user"], args].concat()).map_err(Error::Invalid)?;
    }
    Ok(())
}
/// Stops what the service manager runs, so that the file can go. An error says why it would still
/// start the listener. Without a session there is no service manager, and then it does not.
pub fn end_service(store: &Store, id: &str, homes: &Homes) -> std::result::Result<(), String> {
    match homes.isolated {
        true => Ok(()),
        false => end_service_by(store, id, homes, &call),
    }
}
fn end_service_by(
    store: &Store,
    id: &str,
    homes: &Homes,
    call: &Call,
) -> std::result::Result<(), String> {
    let [agent, unit] = service_files(store, id, homes);
    if agent.exists() {
        let target = format!("{}/{}", agent_domain(), agent_label(id));
        let ended = call("launchctl", &["bootout", &target]);
        // One that was not loaded cannot be ended either, and one that is still ending needs a moment.
        let loaded = || call("launchctl", &["print", &target]).is_ok();
        let mut tries = 50;
        while ended.is_err() && loaded() {
            if tries == 0 {
                return ended;
            }
            tries -= 1;
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    if unit.exists() {
        let name = format!("zack-{id}.service");
        let ended = call("systemctl", &["--user", "disable", "--now", &name]);
        let wanted = homes.config.join("systemd/user/default.target.wants");
        if ended.is_err() && wanted.join(&name).is_symlink() {
            return ended;
        }
    }
    Ok(())
}
/// Ends a service of version 1.
pub fn end_earlier(service: &str) -> Result<()> {
    let call = |program: &str, args: &[&str]| call(program, args).map_err(Error::Invalid);
    if service.ends_with(".service") {
        return call("systemctl", &["--user", "disable", "--now", service]);
    }
    let target = format!("{}/{service}", agent_domain());
    match call("launchctl", &["print", &target]) {
        Ok(()) => call("launchctl", &["bootout", &target]),
        Err(_) => Ok(()),
    }
}
/// Nobody has to stand between the two here, see `wake`.
pub fn apart(_root: &Path, _id: &str) -> Result<()> {
    Err(Error::invalid(
        "A listener of this system needs no process that starts it.",
    ))
}
/// launchd and systemd do this themselves.
pub async fn keep(_root: &Path, _id: &str) -> Result<()> {
    Err(Error::invalid(
        "The service manager of this system starts the listener again.",
    ))
}
/// Has the service manager forget files that are gone. It does that at the next sign-in anyway, so
/// an error is none.
pub fn forget_services(homes: &Homes) {
    if !homes.isolated && !cfg!(target_os = "macos") {
        let _ = call("systemctl", &["--user", "daemon-reload"]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        os::unix::fs::PermissionsExt,
        sync::{
            Mutex, MutexGuard, PoisonError,
            atomic::{AtomicBool, Ordering},
        },
    };
    use zack_proto::Id;

    fn held<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
        mutex.lock().unwrap_or_else(PoisonError::into_inner)
    }

    #[tokio::test]
    async fn a_launch_agent_is_loaded_once_and_again_after_a_change() {
        let dir = std::env::temp_dir().join(format!("zack-agent-{}", Id::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let private = std::fs::Permissions::from_mode(0o700);
        std::fs::set_permissions(&dir, private).unwrap();
        let store = Store::open(dir.join("a&b")).unwrap();
        let mut homes = Homes::at(&dir);
        homes.isolated = false;
        let calls = Mutex::new(vec![]);
        let loaded = AtomicBool::new(false);
        let screen = AtomicBool::new(false);
        let launchctl = |_: &str, args: &[&str]| {
            held(&calls).push(args[0].to_owned());
            let done = match args[0] {
                "print" if args[1].matches('/').count() == 1 => screen.load(Ordering::Relaxed),
                "print" => loaded.load(Ordering::Relaxed),
                "bootstrap" => !loaded.swap(true, Ordering::Relaxed),
                "bootout" => loaded.swap(false, Ordering::Relaxed),
                _ => true,
            };
            done.then_some(()).ok_or_else(|| "no such process".into())
        };
        let run = async |changed, restart| {
            held(&calls).clear();
            let done = launch_agent(&store, "p", &homes, changed, restart, &launchctl).await;
            (done, held(&calls).join(" "))
        };
        // Over SSH nobody is at the screen. launchd reads the file at the next sign-in.
        let (result, called) = run(true, false).await;
        assert!(result.is_err());
        assert_eq!(called, "print");
        let text = agent_text(&store, "p", Path::new("/x/zack")).unwrap();
        for part in [
            "<string>io.github.duozokker.zack.listener.p</string>",
            "<key>RunAtLoad</key><true/>",
            "<string>/x/zack</string><string>--profile</string><string>p</string><string>daemon</string><string>--foreground</string><string>--launchd</string>",
            "a&amp;b</string>",
        ] {
            assert!(text.contains(part), "{part} in {text}");
        }
        screen.store(true, Ordering::Relaxed);
        for (changed, restart, want) in [
            (true, false, "print print bootstrap"),
            (false, false, "print print kickstart"),
            (false, true, "print print bootout bootstrap"),
            (true, false, "print print bootout bootstrap"),
        ] {
            let (result, called) = run(changed, restart).await;
            result.unwrap();
            assert_eq!(called, want);
        }
        // What launchd says about a file that it does not load is what the person reads.
        let refuse = |_: &str, args: &[&str]| match args[0] {
            "bootstrap" => Err("Bootstrap failed: 5".into()),
            _ => Ok(()),
        };
        let done = launch_agent(&store, "p", &homes, true, false, &refuse).await;
        let why = done.unwrap_err().to_string();
        assert!(why.contains("Bootstrap failed: 5"), "{why}");
        std::fs::remove_dir_all(dir).unwrap();
    }
    /// A failed call counts only while the listener would still start.
    #[test]
    fn a_service_that_does_not_end_is_named() {
        let dir = std::env::temp_dir().join(format!("zack-end-{}", Id::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        let store = Store::open(dir.join("zack")).unwrap();
        let homes = Homes::at(&dir);
        let [agent, unit] = service_files(&store, "p", &homes);
        let wanted = unit.with_file_name("default.target.wants");
        for file in [&agent, &unit, &wanted.join("x")] {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        }
        let loaded = AtomicBool::new(true);
        let call = |_: &str, args: &[&str]| match args[0] {
            "print" if loaded.load(Ordering::Relaxed) => Ok(()),
            _ => Err("no bus".into()),
        };
        let end = || end_service_by(&store, "p", &homes, &call);
        assert_eq!(end(), Ok(()));
        std::fs::File::create(&agent).unwrap();
        assert_eq!(end(), Err("no bus".into()));
        loaded.store(false, Ordering::Relaxed);
        assert_eq!(end(), Ok(()));
        std::fs::File::create(&unit).unwrap();
        assert_eq!(end(), Ok(()));
        let link = wanted.join(unit.file_name().unwrap());
        std::os::unix::fs::symlink(&unit, link).unwrap();
        assert_eq!(end(), Err("no bus".into()));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
