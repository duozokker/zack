//! Prepare a replacement beside the installed app so the final moves stay on one filesystem.
use super::{
    FEED_KEY, FEED_URL, VERSION,
    feed::{self, Error, Feed, Release},
};
use std::{
    env, fs,
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    time::{Duration, Instant},
};
use tempfile::{Builder, TempDir};

const ARCHIVE: &str = "release.archive";
const METADATA: &str = "release.json";
const READY: &str = "ready";
const RESUME: &str = "resume.json";
const BACKUP: &str = "previous";
const FINISHED: &str = "finished";
const FAILED: &str = "update-failed";
const EXE: &str = if cfg!(windows) {
    "Zack.exe"
} else {
    "zack-desktop"
};
const HELPER: &str = if cfg!(windows) {
    "finish-update.exe"
} else {
    "finish-update"
};

pub(super) struct Staged {
    pub version: String,
    dir: TempDir,
    executable: PathBuf,
    target: PathBuf,
}

#[cfg(test)]
pub(super) fn missing_archive_fixture() -> Staged {
    let dir = tempfile::tempdir().unwrap();
    let executable = dir.path().join(EXE);
    Staged { version: "999.0.0".into(), target: executable.clone(), executable, dir }
}

fn bundle() -> bool {
    cfg!(target_os = "macos")
}

fn executable(target: &Path) -> PathBuf {
    if bundle() {
        target.join("Contents/MacOS").join(EXE) // i18n-ignore: bundle path
    } else {
        target.into()
    }
}

fn target(exe: &Path) -> Option<PathBuf> {
    if exe.file_name()? != EXE {
        return None;
    }
    if bundle() {
        let app = exe.parent()?.parent()?.parent()?;
        if app.file_name()? == "Zack.app" && executable(app) == exe {
            return Some(app.into());
        }
        None
    } else {
        Some(exe.into())
    }
}

fn candidate(dir: &Path) -> PathBuf {
    dir.join(if bundle() { "Zack.app" } else { EXE })
}

fn system_tar() -> PathBuf {
    if cfg!(windows) {
        env::var_os("SystemRoot")
            .map(PathBuf::from)
            .unwrap_or_default()
            .join("System32/tar.exe") // i18n-ignore: system path
    } else {
        PathBuf::from("/usr/bin/tar")
    }
}

fn unpack(archive: &Path, dir: &Path) -> io::Result<()> {
    let candidate = candidate(dir);
    if bundle() {
        let status = Command::new("/usr/bin/ditto")
            .args(["-x", "-k"])
            .arg(archive)
            .arg(dir)
            .status()?;
        if !status.success()
            || !executable(&candidate).is_file()
            || !Command::new("/usr/bin/codesign")
                .args(["--verify", "--strict"])
                .arg(&candidate)
                .status()?
                .success()
        {
            // i18n-ignore: internal error, shown as Error::Install
            return Err(io::Error::other("invalid macOS bundle"));
        }
    } else {
        let entry = format!("Zack/{EXE}"); // i18n-ignore: archive member path
        let file = fs::File::create(&candidate)?;
        // Extract just the known member to a file we opened ourselves.
        let status = Command::new(system_tar())
            .arg("-xOf")
            .arg(archive)
            .arg(entry)
            .stdout(Stdio::from(file))
            .status()?;
        if !status.success() || fs::metadata(&candidate)?.len() == 0 {
            // i18n-ignore: internal error, shown as Error::Install
            return Err(io::Error::other("invalid executable archive"));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&candidate, fs::Permissions::from_mode(0o755))?;
        }
        fs::File::options()
            .write(true)
            .open(&candidate)?
            .sync_all()?;
    }
    Ok(())
}

pub(super) fn stage(feed: &Feed, release: &Release) -> Result<Option<Staged>, Error> {
    let exe = env::current_exe()
        .and_then(fs::canonicalize)
        .map_err(|_| Error::Install)?;
    // Rust canonicalize on Windows returns a verbatim path, which Command handles directly.
    let Some(target) = target(&exe) else {
        return Ok(None);
    };
    let parent = target.parent().ok_or(Error::Install)?;
    let dir = match Builder::new().prefix(".zack-update-").tempdir_in(parent) {
        Ok(dir) => dir,
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => return Ok(None),
        Err(_) => return Err(Error::Install),
    };
    feed.download(release, &dir.path().join(ARCHIVE))?;
    fs::write(dir.path().join(METADATA), &release.metadata).map_err(|_| Error::Install)?;
    Ok(Some(Staged {
        version: release.version.clone(),
        dir,
        executable: exe,
        target,
    }))
}

/// The old process keeps the pipe open until its event loop and single-instance server exit.
pub(super) fn handoff(staged: Staged, resume: &super::Resume) -> io::Result<ChildStdin> {
    let handoff = Builder::new()
        .prefix(".zack-update-")
        .tempdir_in(staged.target.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
    let dir = handoff.path();
    fs::rename(staged.dir.path().join(ARCHIVE), dir.join(ARCHIVE))?;
    fs::rename(staged.dir.path().join(METADATA), dir.join(METADATA))?;
    fs::copy(&staged.executable, dir.join(HELPER))?;
    let mut file = fs::File::create(dir.join(RESUME))?;
    serde_json::to_writer(&mut file, resume)?;
    file.sync_all()?;
    let mut child = Command::new(dir.join(HELPER))
        .arg("--finish-update")
        .arg(&staged.executable)
        .arg(&staged.target)
        .arg(&staged.version)
        .stdin(Stdio::piped())
        .spawn()?;
    let pipe = child
        .stdin
        .take()
        // i18n-ignore: internal error, shown as Error::Install
        .ok_or_else(|| io::Error::other("update helper has no input pipe"))?;
    let _ = handoff.keep();
    Ok(pipe)
}

fn move_with_retry(from: &Path, to: &Path) -> io::Result<()> {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        match fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(error) if !cfg!(windows) || Instant::now() >= deadline => return Err(error),
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn swap(source: &Path, target: &Path, backup: &Path) -> io::Result<()> {
    // Preserve the installed path during replacement, including if rename fails.
    fs::hard_link(target, backup).or_else(|_| fs::copy(target, backup).map(|_| ()))?;
    move_with_retry(source, target)
}

#[cfg(target_os = "macos")]
fn swap(source: &Path, target: &Path, _: &Path) -> io::Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let from = CString::new(source.as_os_str().as_bytes())?;
    let to = CString::new(target.as_os_str().as_bytes())?;
    // APFS exchanges both bundle paths atomically. The old bundle remains at source.
    if unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_SWAP) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn rollback(source: &Path, installed: &Path, backup: &Path) -> io::Result<()> {
    if cfg!(target_os = "macos") {
        return swap(source, installed, backup);
    }
    move_with_retry(backup, installed)
}

fn wait_for_start(child: &mut Child, ready: &Path, expected: &str) -> io::Result<()> {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if fs::read_to_string(ready).is_ok_and(|reported| reported == expected) {
            return Ok(());
        }
        if child.try_wait()?.is_some() || Instant::now() >= deadline {
            // i18n-ignore: internal error, never shown (the helper rolls back)
            return Err(io::Error::other("updated app did not become ready"));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn launch(exe: &Path, dir: &Path) -> io::Result<Child> {
    Command::new(exe)
        .env("ZACK_RESUME_UPDATE", dir)
        .stdin(Stdio::null())
        .spawn()
}

pub(super) fn finish(exe: &Path, installed: &Path, expected: &str) -> io::Result<()> {
    let helper = fs::canonicalize(env::current_exe()?)?;
    let dir = helper.parent().ok_or(io::ErrorKind::InvalidInput)?;
    if target(exe).as_deref() != Some(installed)
        || !is_stage(dir)
        || installed
            .parent()
            .and_then(|path| fs::canonicalize(path).ok())
            != dir.parent().map(Path::to_owned)
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    // A byte authorizes the swap. EOF follows as the original process exits.
    let mut input = io::stdin().lock();
    let mut permit = [0];
    input.read_exact(&mut permit)?;
    if permit != [1] || input.read(&mut permit)? != 0 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let previous = dir.join(BACKUP);
    match prepare_replacement(dir, expected).and_then(|prepared| {
        let next = candidate(prepared.path());
        swap(&next, installed, &previous)?;
        Ok((prepared, next))
    }) {
        Ok((prepared, next)) => {
            if let Ok(mut child) = launch(exe, dir) {
                if wait_for_start(&mut child, &dir.join(READY), expected).is_ok() {
                    fs::write(dir.join(FINISHED), [])?;
                    return Ok(());
                }
                let _ = child.kill();
                child.wait()?;
            }
            if let Err(error) = rollback(&next, installed, &previous) {
                let _ = prepared.keep();
                return Err(error);
            }
        }
        Err(error) if !installed.exists() => return Err(error),
        Err(_) => {}
    }
    fs::write(dir.join(FAILED), [])?;
    fs::write(dir.join(FINISHED), [])?;
    launch(exe, dir)?;
    Ok(())
}

fn prepare_replacement(dir: &Path, expected: &str) -> io::Result<TempDir> {
    let verified = || {
        let feed = Feed::new(
            FEED_URL.ok_or(Error::Feed)?,
            FEED_KEY.ok_or(Error::Signature)?,
        )?;
        let platform = feed::platform().ok_or(Error::Feed)?;
        let metadata = feed::read_metadata(&dir.join(METADATA))?;
        let release = feed
            .validate(metadata, VERSION, platform)?
            .filter(|release| release.version == expected)
            .ok_or(Error::Signature)?;
        let prepared = Builder::new()
            .prefix("verified-")
            .tempdir_in(dir)
            .map_err(|_| Error::Install)?;
        let archive = prepared.path().join("verified.archive");
        release.copy_verified(
            fs::File::open(dir.join(ARCHIVE)).map_err(|_| Error::Download)?,
            &archive,
        )?;
        unpack(&archive, prepared.path()).map_err(|_| Error::Install)?;
        Ok(prepared)
    };
    verified().map_err(|error: Error| io::Error::other(error.message()))
}

fn is_stage(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|s| s.starts_with(".zack-update-"))
}

pub(super) fn resume_dir() -> Option<PathBuf> {
    let path = fs::canonicalize(env::var_os("ZACK_RESUME_UPDATE")?).ok()?;
    let installed = target(&fs::canonicalize(env::current_exe().ok()?).ok()?)?;
    (path.parent() == installed.parent() && is_stage(&path)).then_some(path)
}

pub(super) fn load_resume(path: &Path) -> Option<super::Resume> {
    serde_json::from_slice(&fs::read(path.join(RESUME)).ok()?).ok()
}

pub(super) fn failed(path: &Path) -> bool {
    path.join(FAILED).exists()
}

pub(super) fn ready(path: PathBuf) {
    if fs::write(path.join(READY), VERSION).is_err() {
        return;
    }
    // The Windows helper cannot remove its own image. The restarted app cleans up once it exits.
    std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(15);
        while Instant::now() < deadline {
            if path.join(FINISHED).is_file() && fs::remove_file(path.join(HELPER)).is_ok() {
                let _ = fs::remove_dir_all(&path);
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    });
}
