//! What the tests ask of the system, for Windows. `unix.rs` has the same functions. Rights are set
//! and read with `icacls`, so nothing here believes the code that it tests.
use std::{
    fs, io,
    os::windows::{
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    ptr::null,
    sync::OnceLock,
};
use windows_sys::Win32::System::{
    Console::{CTRL_BREAK_EVENT, GenerateConsoleCtrlEvent, GetConsoleProcessList},
    JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject,
    },
    Threading::{CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW},
};

pub const EXE: &str = r"C:\opt\zack\bin\zack.exe";
pub const CLOSE_FOLDER: &str = "Other accounts can replace";
pub const CLOSE_FILE: &str = "icacls";
pub const ENDED: &str = "exit code: ";
/// The system itself.
pub const FIRST: u32 = 4;
pub const LISTENERS: [&str; 1] = ["zack/listener-test-0a1b2c3d.txt"];
pub const KEPT: &str = "being used by another process";
pub const HOME: &str = "USERPROFILE";

const EVERYBODY: &str = "*S-1-1-0";
const USERS: &str = "*S-1-5-32-545";

fn system(program: &str) -> PathBuf {
    let root = std::env::var_os("SYSTEMROOT").unwrap();
    Path::new(&root).join("System32").join(program)
}
fn run(command: &mut Command) -> String {
    let output = command.creation_flags(CREATE_NO_WINDOW).output().unwrap();
    let said = String::from_utf8_lossy(&output.stdout).into_owned();
    let why = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{command:?}: {said}{why}");
    said
}
fn icacls(path: &Path, args: &[&str]) {
    let mut command = Command::new(system("icacls.exe"));
    // It takes a long path only in this form.
    let path = match path.as_os_str().len() > 240 {
        true => PathBuf::from(format!(r"\\?\{}", path.display())),
        false => path.into(),
    };
    run(command.arg(path).args(args).arg("/L"));
}
/// This user, as an access list names one.
fn me() -> &'static str {
    static ME: OnceLock<String> = OnceLock::new();
    ME.get_or_init(|| {
        let said = run(Command::new(system("whoami.exe")).args(["/user", "/fo", "csv", "/nh"]));
        let id = said.trim().rsplit('"').nth(1).unwrap().to_owned();
        assert!(id.starts_with("S-1-"), "{said}");
        id
    })
}

pub fn private_folder(path: &Path) {
    fs::create_dir(path).unwrap();
    chmod(path, 0o700);
}
/// The access list as the mode that lets the same people in: 0600 and 0700 if nobody but this user
/// and those who run the system is in it.
pub fn mode(path: &Path) -> u32 {
    let to = std::env::temp_dir().join(format!("zk{:08x}.acl", rand::random::<u32>()));
    icacls(path, &["/save", to.to_str().unwrap()]);
    let bytes = fs::read(&to).unwrap();
    fs::remove_file(&to).unwrap();
    let units = bytes.as_chunks().0.iter().map(|b| u16::from_le_bytes(*b));
    let text = String::from_utf16(&units.collect::<Vec<_>>()).unwrap();
    let list = text.lines().nth(1).unwrap().trim();
    let meta = fs::symlink_metadata(path).unwrap();
    let mut mode = if meta.is_dir() { 0o700 } else { 0o600 };
    for entry in list.split('(').skip(1) {
        let entry = entry.split(')').next().unwrap();
        let parts: Vec<&str> = entry.split(';').collect();
        let (kind, flags, rights, who) = (parts[0], parts[1], parts[2], parts[5]);
        let ours = [me(), "SY", "BA", "LA", "CO", "OW"].contains(&who);
        if kind != "A" || flags.contains("IO") || ours {
            continue;
        }
        let write = match rights.strip_prefix("0x") {
            Some(hex) => u32::from_str_radix(hex, 16).unwrap() & 0x1_0002 != 0,
            None => rights.contains("FA") || rights.contains("FW"),
        };
        mode |= if write { 0o066 } else { 0o044 };
        if meta.is_dir() {
            mode |= 0o011;
        }
    }
    if meta.is_file() && meta.permissions().readonly() {
        mode &= 0o555;
    }
    mode
}
/// An access list that lets the same people do what this mode does.
pub fn chmod(path: &Path, mode: u32) {
    let meta = fs::metadata(path).unwrap();
    let folder = meta.is_dir();
    if !folder {
        let mut rights = meta.permissions();
        rights.set_readonly(mode & 0o200 == 0);
        fs::set_permissions(path, rights).unwrap();
    }
    let below = if folder { "(OI)(CI)" } else { "" };
    let mut rights = vec![format!("*{}:{below}(F)", me())];
    let may = |bits: u32| match bits {
        0 => None,
        // Everybody can put something in there, and nobody can replace what others put.
        _ if mode & 0o1000 != 0 => Some("(RX,WD,AD)"),
        bits if bits & 2 != 0 => Some("(M)"),
        _ => Some("(RX)"),
    };
    let who = [(EVERYBODY, mode & 7), (USERS, mode >> 3 & 7)];
    for (who, bits) in who {
        rights.extend(may(bits).map(|may| format!("{who}:{below}{may}")));
    }
    icacls(path, &["/reset"]);
    let mut args = vec!["/inheritance:r", "/grant:r"];
    args.extend(rights.iter().map(String::as_str));
    icacls(path, &args);
    if folder && mode & 0o200 == 0 {
        icacls(path, &["/deny", &format!("*{}:(WD,AD,DC)", me())]);
    }
}
pub fn symlink(target: impl AsRef<Path>, link: impl AsRef<Path>) -> io::Result<()> {
    use std::os::windows::fs::{symlink_dir, symlink_file};
    // It has to have the strokes of this system.
    let target: PathBuf = target.as_ref().components().collect();
    let link = link.as_ref();
    // A link knows what it leads to.
    let folder = link.parent().unwrap().join(&target).is_dir();
    match folder {
        true => symlink_dir(target, link),
        false => symlink_file(target, link),
    }
}
/// Somebody reads it and lets nobody remove it.
pub fn keep(file: &Path) -> OwnedHandle {
    use std::os::windows::fs::OpenOptionsExt;
    let others_read = 1;
    let mut open = fs::File::options();
    let file = open.read(true).share_mode(others_read).open(file);
    file.unwrap().into()
}
pub fn unlink_folder(link: &Path) {
    fs::remove_dir(link).unwrap();
}
pub fn path_with(bin: &Path) -> String {
    let system = system("");
    format!("{};{}", bin.display(), system.display())
}
/// A program that shares its console hears of a key only in a group of its own. Without a console
/// to share it gets one that nobody sees, like the listener at sign-in.
pub fn prepare(command: &mut tokio::process::Command) {
    // SAFETY: there is room for the one number.
    let shared = unsafe { GetConsoleProcessList(&mut 0, 1) } != 0;
    let quiet = if shared { 0 } else { CREATE_NO_WINDOW };
    command.creation_flags(CREATE_NEW_PROCESS_GROUP | quiet);
}

pub async fn terminate(pid: u32) {
    // SAFETY: this only takes numbers.
    let sent = unsafe { GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, pid) };
    assert!(sent != 0, "{}", io::Error::last_os_error());
}
pub fn running() -> tokio::process::Child {
    let mut command = tokio::process::Command::new(stand_in());
    command.arg("run").creation_flags(CREATE_NO_WINDOW);
    command.kill_on_drop(true).spawn().unwrap()
}
pub fn ending() -> std::process::Child {
    let mut command = Command::new(stand_in());
    command.arg("end").creation_flags(CREATE_NO_WINDOW);
    command.spawn().unwrap()
}
/// Runs a command the way Codex runs its servers: in a job that nobody can leave, and that ends
/// everything in it at the end.
pub fn in_a_job(command: &mut Command) -> std::process::Output {
    // SAFETY: the job is new and only known here, the size is that of the form, and both handles are
    // open as long as they are used.
    unsafe {
        let job = OwnedHandle::from_raw_handle(CreateJobObjectW(null(), null()));
        let mut limit = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limit.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let done = SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&raw const limit).cast(),
            size_of_val(&limit) as u32,
        );
        assert!(done != 0, "{}", io::Error::last_os_error());
        let child = command.spawn().unwrap();
        let taken = AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle());
        assert!(taken != 0, "{}", io::Error::last_os_error());
        child.wait_with_output().unwrap()
    }
}
/// What starts when this user signs in and has this in its name.
pub fn at_login(name: &str) -> Option<String> {
    let mut reg = Command::new(system("reg.exe"));
    let said = run(reg.args([
        "query",
        r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
    ]));
    let line = said.lines().find(|line| line.contains(name))?;
    Some(line.split_once("REG_SZ")?.1.trim().to_owned())
}
/// Nobody holds the other end of this one any more.
pub fn full(command: &mut tokio::process::Command) {
    let (read, write) = io::pipe().unwrap();
    drop(read);
    command.stdout(write);
}

/// A reply first writes a space here, so a pipe that is full to the last byte is the same as one
/// with another reply in the way.
pub const PIPES: [bool; 1] = [false];
pub fn pipe() -> (Stdio, tokio::fs::File, ()) {
    let (read, write) = io::pipe().unwrap();
    let read = fs::File::from(OwnedHandle::from(read));
    (write.into(), read.into(), ())
}
pub async fn fill(_: ()) {}

/// `stand_in.rs`, built once for all tests of this run, or before them.
fn stand_in() -> &'static Path {
    static BUILT: OnceLock<PathBuf> = OnceLock::new();
    BUILT.get_or_init(|| {
        if let Some(there) = std::env::var_os("STAND_IN") {
            return there.into();
        }
        let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/common/stand_in.rs");
        let to = Path::new(env!("CARGO_TARGET_TMPDIR"));
        let to = to.join(format!("stand-in-{}.exe", std::process::id()));
        let mut rustc = Command::new("rustc");
        rustc.args(["--edition", "2024", "-O", "-o"]);
        run(rustc.arg(&to).arg(from));
        to
    })
}
fn part(name: &str, more: Option<String>) -> Vec<String> {
    let program = stand_in().to_str().unwrap().to_owned();
    [program, name.into()].into_iter().chain(more).collect()
}
pub fn careless() -> Vec<String> {
    part("careless", None)
}
pub fn prints_pw() -> Vec<String> {
    part("pw", None)
}
pub fn says_bye(ready: &Path) -> Vec<String> {
    part("bye", Some(ready.display().to_string()))
}
pub fn deaf(code: u8) -> Vec<String> {
    part("deaf", Some(code.to_string()))
}
pub fn copies(to: &Path) -> Vec<String> {
    part("copy", Some(to.display().to_string()))
}
/// This command in a console of its own, with somebody who types.
pub fn typed(command: &tokio::process::Command, text: &str) -> tokio::process::Command {
    let command = command.as_std();
    let mut typist = tokio::process::Command::new(stand_in());
    typist.args(["type", text]).arg(command.get_program());
    typist
        .args(command.get_args())
        .creation_flags(CREATE_NO_WINDOW);
    for (name, value) in command.get_envs() {
        match value {
            Some(value) => typist.env(name, value),
            None => typist.env_remove(name),
        };
    }
    typist
}
/// A copy of the stand-in with this part.
fn plays(at: &Path, lines: &[&str]) -> PathBuf {
    fs::create_dir_all(at.parent().unwrap()).unwrap();
    let exe = at.with_extension("exe");
    fs::copy(stand_in(), &exe).unwrap();
    fs::write(at.with_extension("part"), lines.join("\n")).unwrap();
    exe
}
pub fn hook(at: &Path, log: &Path, gate: Option<&Path>) -> PathBuf {
    let gate = gate.map_or("", |gate| gate.to_str().unwrap());
    plays(at, &["hook", log.to_str().unwrap(), gate])
}
pub fn claude(home: &Path, record: &str) {
    plays(
        &home.join("bin/claude"),
        &["claude", home.to_str().unwrap(), record],
    );
}
