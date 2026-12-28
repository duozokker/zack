//! What starts the listener at sign-in: a task of this user in the Task Scheduler. It runs without
//! an administrator. A program for the console would open a window there, so `conhost` gives it one
//! that nobody sees. The task knows nothing of a crash, so `keep` looks after the listener.
use super::{own_group, security, tie};
use crate::{
    adapters::Homes,
    daemon::stop,
    error::{Context, EXIT_RECONNECT, Error, Result},
    profile::{Store, valid_profile_id},
};
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};

fn task(id: &str) -> String {
    format!("Zack listener {id}")
}
fn system(program: &str) -> PathBuf {
    let root = super::var("SYSTEMROOT").unwrap_or_else(|| r"C:\Windows".into());
    Path::new(&root).join("System32").join(program)
}
/// A call of the Task Scheduler. An error is what it said.
fn call(args: &[&str]) -> std::result::Result<(), String> {
    let mut command = std::process::Command::new(system("schtasks.exe"));
    own_group(&mut command).args(args).stdin(Stdio::null());
    let output = command.output().map_err(|e| format!("schtasks: {e}"))?;
    if output.status.success() {
        return Ok(());
    }
    // It speaks the language and the code page of the system.
    let why = String::from_utf8_lossy(&output.stderr);
    Err(format!(
        "schtasks {} failed: {}",
        args.join(" "),
        why.trim()
    ))
}
fn is_known(id: &str) -> bool {
    call(&["/query", "/tn", &task(id)]).is_ok()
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
    if homes.isolated {
        return Ok(());
    }
    let new = changed || !is_known(id);
    if new {
        let [file] = service_files(store, id, homes);
        let file = file.to_string_lossy();
        call(&["/create", "/f", "/tn", &task(id), "/xml", &file]).map_err(Error::Invalid)?;
    }
    if new || restart {
        // One that somebody else started would keep the new one from starting.
        let _ = stop(store, id).await;
        let _ = call(&["/end", "/tn", &task(id)]);
    }
    // The system starts no second one, also while the old one is about to end.
    for _ in 0..20 {
        call(&["/run", "/tn", &task(id)]).map_err(Error::Invalid)?;
        for _ in 0..10 {
            if store.try_lock_daemon(id)?.is_none() {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
    Err(Error::invalid("The Task Scheduler does not start it."))
}
/// Has the service manager start the listener again. A process that this one starts ends together
/// with the agent above, so on this system nobody else can do it. `None`: there is no task.
pub fn wake(store: &Store, id: &str) -> Option<Result<()>> {
    store.home().entry(file_name(id)).ok()?;
    Some(call(&["/run", "/tn", &task(id)]).map_err(Error::Invalid))
}
fn file_name(id: &str) -> String {
    format!("listener-{id}.xml")
}
/// The file with which the service manager of this system finds the listener, and what is in it.
/// Only the `door` writes and removes it.
pub fn service_file(
    store: &Store,
    id: &str,
    exe: &Path,
    homes: &Homes,
) -> Result<(PathBuf, String)> {
    let [file] = service_files(store, id, homes);
    let user = security::me().at("this user")?;
    Ok((file, task_text(store.root(), id, exe, user)?))
}
/// The system has its own copy of what is in there.
pub fn service_files(store: &Store, id: &str, _homes: &Homes) -> [PathBuf; 1] {
    [store.root().join(file_name(id))]
}
/// Whose listener such a file starts.
pub fn service_id(file: &Path) -> Option<String> {
    let name = file.file_name()?.to_str()?;
    let id = name.strip_prefix("listener-")?.strip_suffix(".xml")?;
    valid_profile_id(id).then(|| id.to_owned())
}
/// Only signs that every program reads the same, whatever it takes the file for.
fn escaped(text: &str) -> String {
    let one = |c: char| match c {
        ' '..='~' if !matches!(c, '&' | '<' | '>' | '"') => c.to_string(),
        c => format!("&#{};", u32::from(c)),
    };
    text.chars().map(one).collect()
}
/// One argument the way every program of this system takes its line apart. No path has a quote.
fn quoted(arg: &str) -> String {
    let end = arg.len() - arg.trim_end_matches('\\').len();
    format!("\"{arg}{}\"", &r"\".repeat(end))
}
fn task_text(root: &Path, id: &str, exe: &Path, user: &str) -> Result<String> {
    let paths = [exe.to_str(), root.to_str()];
    let [Some(exe), Some(root)] = paths else {
        return Err(Error::invalid("The task needs paths of whole characters."));
    };
    // The Task Scheduler puts something else in place of these.
    if let Some(path) = [exe, root]
        .iter()
        .find(|p| p.contains('%') || p.contains("$("))
    {
        return Err(Error::invalid(format!(
            "The Task Scheduler cannot use {path}, because of the sign % or $( in it."
        )));
    }
    let args = format!(
        "--headless {} --profile {id} daemon --foreground --keep {}",
        quoted(exe),
        quoted(root)
    );
    let conhost = system("conhost.exe");
    Ok(format!(
        r#"<?xml version="1.0"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
<RegistrationInfo><Description>Brings answers from Zack to your agents.</Description></RegistrationInfo>
<Triggers><LogonTrigger><Enabled>true</Enabled><UserId>{user}</UserId></LogonTrigger></Triggers>
<Principals><Principal id="Author"><UserId>{user}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>
<Settings>
<MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
<StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
<AllowHardTerminate>true</AllowHardTerminate>
<AllowStartOnDemand>true</AllowStartOnDemand>
<Hidden>false</Hidden>
<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
<Priority>6</Priority>
</Settings>
<Actions Context="Author"><Exec><Command>{}</Command><Arguments>{}</Arguments></Exec></Actions>
</Task>
"#,
        escaped(&conhost.to_string_lossy()),
        escaped(&args)
    ))
}
/// Runs the listener and starts it again after a crash. Its sign-in has ended or somebody stopped
/// it: then this ends as well.
pub async fn keep(root: &Path, id: &str) -> Result<()> {
    let exe = std::env::current_exe().at("zack binary")?;
    let mut wait = 5;
    loop {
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
        // Whoever ends the task ends the listener.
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
        tokio::time::sleep(Duration::from_secs(wait)).await;
    }
}
/// Takes the task away. The listener itself still runs. An error says why the system would still
/// start it.
pub fn end_service(store: &Store, id: &str, homes: &Homes) -> std::result::Result<(), String> {
    let [file] = service_files(store, id, homes);
    if homes.isolated || !file.exists() {
        return Ok(());
    }
    match call(&["/delete", "/f", "/tn", &task(id)]) {
        Err(why) if is_known(id) => Err(why),
        _ => Ok(()),
    }
}
/// Version 1 had none on this system.
pub fn end_earlier(_service: &str) -> Result<()> {
    Ok(())
}
/// Nothing remembers a file that is gone here.
pub fn forget_services(_: &Homes) {}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_task_has_only_plain_signs_and_whole_arguments() {
        let (exe, root) = (Path::new(r"C:\Jörg & Co\zack.exe"), Path::new(r"D:\"));
        let text = task_text(root, "p-0a1b2c3d", exe, "S-1-5-21-1").unwrap();
        assert!(text.is_ascii(), "{text}");
        for part in [
            r"--headless &#34;C:\J&#246;rg &#38; Co\zack.exe&#34; --profile p-0a1b2c3d",
            r"--keep &#34;D:\\&#34;</Arguments>",
            "<UserId>S-1-5-21-1</UserId>",
        ] {
            assert!(text.contains(part), "{part} in {text}");
        }
        for odd in [r"C:\%TEMP%\zack.exe", r"C:\$(Arg0)\zack.exe"] {
            assert!(task_text(root, "p-0a1b2c3d", Path::new(odd), "S-1-5-21-1").is_err());
        }
        assert_eq!(
            service_id(Path::new(r"C:\x\listener-p-0a1b2c3d.xml")).as_deref(),
            Some("p-0a1b2c3d")
        );
    }
}
