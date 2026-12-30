//! What starts the listener at sign-in and after a crash: launchd on a Mac, systemd on Linux.
use crate::{
    adapters::Homes,
    daemon::stop,
    door::{Ours, take},
    error::{Error, Result},
    profile::{Store, valid_profile_id},
};
use std::{
    os::unix::fs::MetadataExt,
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
/// A shell on this computer may ask for more rights with `sudo`, as after every other sign-in. Without
/// visitors the listener does not need that, and nothing that it starts can get them.
fn rights(store: &Store, id: &str) -> &'static str {
    match crate::road::is_in(store, id) {
        true => "",
        false => "NoNewPrivileges=true\n",
    }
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
        "[Unit]\nDescription=Zack listener {id}\n\n[Service]\nEnvironment={}\nExecStart={} --profile {id} daemon --foreground\nRestart=on-failure\nRestartSec=5\nKillMode=process\nRestartPreventExitStatus={}\n{}UMask=0077\n\n[Install]\nWantedBy=default.target\n",
        unit_quote(&format!("ZACK_HOME={root}")),
        unit_quote(&exe.replace('$', "$$")),
        crate::error::EXIT_RECONNECT,
        rights(store, id),
    ))
}
/// Whether 0.1 wrote this unit. It kept no receipt, and its program may have been in another folder.
pub fn from_0_1(store: &Store, id: &str, unit: &[u8]) -> bool {
    let (Ok(unit), Some(root)) = (std::str::from_utf8(unit), store.root().to_str()) else {
        return false;
    };
    let start = unit.lines().find(|line| line.starts_with("ExecStart="));
    let end = format!(" --profile {id} daemon --foreground");
    let Some(exe) = start.and_then(|line| line.strip_prefix("ExecStart=")?.strip_suffix(&end))
    else {
        return false;
    };
    // One program in quotes, and no second word behind it.
    let inner = exe.strip_prefix('"').and_then(|e| e.strip_suffix('"'));
    if inner.is_none_or(|e| e.is_empty() || e.replace("\\\"", "").contains('"')) {
        return false;
    }
    let home = unit_quote(&format!("ZACK_HOME={root}"));
    let code = crate::error::EXIT_RECONNECT;
    unit == format!(
        "[Unit]\nDescription=Zack listener {id}\n\n[Service]\nEnvironment={home}\nExecStart={exe}{end}\nRestart=on-failure\nRestartSec=5\nRestartPreventExitStatus={code}\nNoNewPrivileges=true\nUMask=0077\n\n[Install]\nWantedBy=default.target\n"
    )
}
fn linger_state() -> Result<(String, bool), String> {
    let user = std::process::Command::new("id").arg("-un").output();
    let user = user.map_err(|e| e.to_string())?.stdout;
    let user = String::from_utf8_lossy(&user).trim().to_owned();
    let is = PathBuf::from("/var/lib/systemd/linger")
        .join(&user)
        .exists();
    Ok((user, is))
}

pub fn lingers() -> bool {
    cfg!(target_os = "linux") && linger_state().is_ok_and(|(_, on)| on)
}

/// Has the system start the listener without a sign-in. `Ok(true)`: it did not before.
pub fn linger(on: bool) -> std::result::Result<bool, String> {
    if cfg!(target_os = "macos") {
        return Err("A Mac starts it once somebody has signed in.".into());
    }
    if on
        && std::path::Path::new("/run/systemd/system")
            .symlink_metadata()
            .is_err()
    {
        return Err("This system has no systemd.".into());
    }
    let (user, is) = linger_state()?;
    if is == on {
        return Ok(false);
    }
    let verb = if on {
        "enable-linger"
    } else {
        "disable-linger"
    };
    // Nobody can type a password for it here.
    match call("loginctl", &["--no-ask-password", verb, &user]) {
        Ok(()) => Ok(true),
        Err(_) => Err(linger_advice(verb, &user)),
    }
}
fn linger_advice(verb: &str, user: &str) -> String {
    if verb == "enable-linger" {
        return zack_i18n::t!("credentials.linger", user = user);
    }
    format!("An administrator can change that with: loginctl {verb} {user}")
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
/// Whether systemd may run the services of whoever has this unit. In a container, or in a WSL without
/// it, there is none, and then none of its services runs either. The shell can belong to somebody
/// else or name another folder, so each place counts, and so does one that nobody may look into.
fn managed(unit: &Path) -> bool {
    let own = std::env::var_os("XDG_RUNTIME_DIR").filter(|dir| !dir.is_empty());
    let Ok(owner) = std::fs::metadata(unit).map(|meta| meta.uid()) else {
        return true;
    };
    let usual = PathBuf::from(format!("/run/user/{owner}"));
    listens(own.map(PathBuf::from).into_iter().chain([usual]))
}
fn listens(places: impl IntoIterator<Item = PathBuf>) -> bool {
    let mut places = places.into_iter();
    places.any(|dir| dir.join("systemd/private").try_exists().unwrap_or(true))
}
/// Ends a service of version 1, whose file is `unit`. `false`: there is no service manager here, so nothing
/// was stopped.
pub fn end_earlier(service: &str, unit: &Path) -> Result<bool> {
    end_earlier_by(service, unit, managed(unit), &call).map_err(Error::Invalid)
}
fn end_earlier_by(
    service: &str,
    unit: &Path,
    managed: bool,
    call: &Call,
) -> std::result::Result<bool, String> {
    if service.ends_with(".service") {
        if managed {
            return call("systemctl", &["--user", "disable", "--now", service]).map(|()| true);
        }
        // Nothing to stop. Without this link a systemd that comes later does not look for it.
        let wanted = unit.with_file_name("default.target.wants").join(service);
        let Ok(to) = std::fs::read_link(&wanted) else {
            return Ok(false);
        };
        if to == unit || to == Path::new("..").join(service) {
            take(&wanted, Ours::Link(&to)).map_err(|e| format!("{}: {e}", wanted.display()))?;
        }
        return Ok(false);
    }
    let target = format!("{}/{service}", agent_domain());
    if call("launchctl", &["print", &target]).is_ok() {
        call("launchctl", &["bootout", &target])?;
    }
    Ok(true)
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

    #[test]
    fn enabling_linger_also_needs_a_sign_in_on_file() {
        let advice = linger_advice("enable-linger", "alex");
        assert!(advice.contains("loginctl enable-linger alex"));
        assert!(advice.contains("zack disconnect") && advice.contains("zack computer add"));
        assert!(!linger_advice("disable-linger", "alex").contains("--store"));
    }

    fn held<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
        mutex.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// In a container, or in a WSL without systemd, nothing runs the old unit. Then it needs no
    /// systemctl, and a systemd that comes later does not look for it.
    #[test]
    fn a_unit_of_version_one_ends_without_systemd_too() {
        let dir = std::env::temp_dir().join(format!("zack-unit-{}", Id::new_v4()));
        let wants = dir.join("default.target.wants");
        std::fs::create_dir_all(&wants).unwrap();
        let name = "zack-runner-agent.service";
        let unit = dir.join(name);
        let said = Mutex::new(vec![]);
        let refuse = |program: &str, args: &[&str]| {
            held(&said).push(format!("{program} {}", args.join(" ")));
            Err("Failed to connect to bus".to_owned())
        };
        for to in [unit.clone(), Path::new("..").join(name)] {
            std::os::unix::fs::symlink(&to, wants.join(name)).unwrap();
            // One that runs and refuses may still run it, so everything stays.
            let ended = end_earlier_by(name, &unit, true, &refuse);
            assert_eq!(ended, Err("Failed to connect to bus".into()));
            assert!(wants.join(name).is_symlink());
            assert_eq!(
                std::mem::take(&mut *held(&said)),
                [format!("systemctl --user disable --now {name}")]
            );
            assert_eq!(end_earlier_by(name, &unit, false, &refuse), Ok(false));
            assert!(!wants.join(name).is_symlink() && held(&said).is_empty());
        }
        // A link that leads elsewhere is not from version 1.
        std::os::unix::fs::symlink("/x/mine.service", wants.join(name)).unwrap();
        assert_eq!(end_earlier_by(name, &unit, false, &refuse), Ok(false));
        assert!(wants.join(name).is_symlink());

        // One place of several is enough, and one that nobody may look into counts as well.
        let run = dir.join("run");
        std::fs::create_dir_all(run.join("systemd")).unwrap();
        assert!(!listens([dir.join("none"), run.clone()]));
        let closed = |mode| {
            let mode = std::fs::Permissions::from_mode(mode);
            std::fs::set_permissions(run.join("systemd"), mode).unwrap();
        };
        closed(0o000);
        if crate::dir::effective_uid() != 0 {
            assert!(listens([dir.join("none"), run.clone()]));
        }
        closed(0o700);
        std::fs::write(run.join("systemd/private"), "").unwrap();
        assert!(listens([dir.join("none"), run.clone()]));
        std::fs::remove_dir_all(dir).unwrap();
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
