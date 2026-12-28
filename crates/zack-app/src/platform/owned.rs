//! What Zack put on this device, by path and digest: the receipt. Zack writes, replaces and removes
//! what is on it and nothing else. It never moves, copies or saves what is not its own, so there is
//! nothing to get wrong about it.
//!
//! An update replaces a whole folder, and the updater deletes the old one with everything in it. So
//! only a copy that is exactly what was installed is updated by itself. Any other one gets the
//! download offered. An installer works file by file and leaves the rest alone.
use super::desk::Desk;
use crate::store::hex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use zack_proto::fork::Held;

/// The receipt, at the top of the installed folder.
pub use zack_proto::place::APP_LIST as RECORD;
/// Rune's own note next to it. It is on the receipt like every other file.
pub const NOTE: &str = "install.json";

/// Path below the folder, always with `/`, and the SHA-256 of what Zack wrote.
type Files = BTreeMap<String, String>;
const LOCK: &str = ".zack.lock";
/// The digest of nothing.
const THEIRS: &str = "";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Record {
    /// The app id. A folder of another product never matches.
    product: String,
    /// The folder this receipt is about. A copy of the folder elsewhere is not this installation.
    root: PathBuf,
    version: String,
    files: Files,
    /// An installation that has begun. Afterwards there is none.
    #[serde(default)]
    step: Option<Step>,
    /// Files elsewhere: the desktop entry, the icons. What somebody changed stays on it with the
    /// digest of ours, and `THEIRS` marks what had the place before.
    #[serde(default)]
    pub outside: BTreeMap<PathBuf, String>,
    /// The folders that were not there before those files.
    #[serde(default)]
    folders: BTreeSet<PathBuf>,
    /// Links that Zack made, and where they lead.
    #[serde(default)]
    links: BTreeMap<PathBuf, PathBuf>,
    /// The version that wrote them.
    #[serde(default)]
    shown: String,
    /// The folder around this one is Zack's as well.
    #[serde(default)]
    around: bool,
    /// Empty files in it for the updater's locks.
    #[serde(default)]
    locks: Vec<PathBuf>,
    /// The files of the version before this one. On Windows its folder stays beside this one for as
    /// long as one of its programs runs.
    #[serde(default, skip_serializing_if = "Files::is_empty")]
    before: Files,
    /// What is not in files: links, the search path, shortcuts on Windows.
    #[serde(default, skip_serializing_if = "Desk::is_empty")]
    pub desk: Desk,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Step {
    /// What a file is called until it is complete.
    part: String,
    files: Files,
}
/// A file of a package: where it goes, what is in it, whether it is a program.
pub type File = (String, Vec<u8>, bool);

pub fn digest(path: &Path) -> io::Result<String> {
    Ok(hex(fs::read(path)?))
}
/// A plain file that still holds exactly these bytes.
fn is(path: &Path, sum: &str) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_file()) && digest(path).is_ok_and(|d| d == sum)
}
fn leads(link: &Path, to: &Path) -> bool {
    fs::read_link(link).is_ok_and(|now| now == to)
}
pub fn there(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}
fn is_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}
/// The folder's one name, also before it exists.
fn real(root: &Path) -> Option<PathBuf> {
    Some(root.parent()?.canonicalize().ok()?.join(root.file_name()?))
}
fn name(rel: &Path) -> Option<String> {
    let parts: Option<Vec<_>> = rel.iter().map(|p| p.to_str()).collect();
    Some(parts?.join("/"))
}
/// Where a file of ours is or would be. None if the way there leads through a link or a file, and so
/// maybe out of our folder.
fn at(root: &Path, name: &str) -> Option<PathBuf> {
    let rel = Path::new(name);
    let way = rel.ancestors().skip(1).map(|dir| root.join(dir));
    let plain = |dir: PathBuf| !there(&dir) || is_dir(&dir);
    way.into_iter().all(plain).then(|| root.join(rel))
}
/// Whether this file of ours is there as we wrote it.
fn ours(root: &Path, name: &str, sum: &str) -> bool {
    at(root, name).is_some_and(|path| is(&path, sum))
}

/// On Windows a virus scanner looks into new files, and a program that just ended keeps its own, both
/// for a moment.
fn patiently(act: impl Fn() -> io::Result<()>) -> io::Result<()> {
    let mut tries = if cfg!(windows) { 40 } else { 0 };
    loop {
        match act() {
            Err(e) if tries > 0 && e.kind() == io::ErrorKind::PermissionDenied => {
                tries -= 1;
                std::thread::sleep(std::time::Duration::from_millis(250));
            }
            done => return done,
        }
    }
}

const OLD: &str = "zack-old-";
#[cfg(any(windows, test))]
fn is_old(path: &Path) -> bool {
    let name = path.file_name().and_then(OsStr::to_str);
    let id = name.and_then(|n| n.strip_prefix(OLD)?.strip_suffix(".exe"));
    id.is_some_and(|id| id.len() == 32 && uuid::Uuid::try_parse(id).is_ok())
        && fs::symlink_metadata(path).is_ok_and(|m| m.is_file())
}
/// Windows neither replaces nor deletes a program that runs, but it gives it another name. An agent
/// that is open holds `zack.exe` and goes on with it. `dirs`: where the old one may lie until
/// [`sweep_old`], the first that takes it.
fn aside(path: &Path, dirs: &[PathBuf]) -> io::Result<PathBuf> {
    let name = format!("{OLD}{}.exe", uuid::Uuid::new_v4().simple());
    let mut last = io::ErrorKind::PermissionDenied.into();
    for to in dirs.iter().map(|dir| dir.join(&name)) {
        match fs::rename(path, &to) {
            Ok(()) => return Ok(to),
            Err(e) => last = e,
        }
    }
    Err(last)
}
fn in_use(e: &io::Error, path: &Path) -> bool {
    cfg!(windows)
        && e.kind() == io::ErrorKind::PermissionDenied
        && path.extension().is_some_and(|x| x == "exe")
}
/// Renames `part` to `path`, over whatever is there.
fn switch(part: &Path, path: &Path) -> io::Result<()> {
    let go = || fs::rename(part, path);
    match go() {
        Err(e) if in_use(&e, path) => {}
        Err(e) if cfg!(windows) && e.kind() == io::ErrorKind::PermissionDenied => {
            return patiently(go);
        }
        done => return done,
    }
    // Beside the folder of the installation, where everything is on the same disk.
    let around = part.parent().and_then(Path::parent);
    let Ok(old) = aside(
        path,
        &around
            .map(Path::to_path_buf)
            .into_iter()
            .collect::<Vec<_>>(),
    ) else {
        return patiently(go);
    };
    let done = patiently(go);
    let _ = match done {
        Ok(()) => fs::remove_file(old),
        Err(_) => fs::rename(old, path),
    };
    done
}
/// Deletes a file of ours. A program that runs leaves its place all the same.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn discard(path: &Path, around: Option<&Path>) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if in_use(&e, path) => {
            let dirs = std::iter::once(std::env::temp_dir()).chain(around.map(Path::to_path_buf));
            match aside(path, &dirs.collect::<Vec<_>>()) {
                Ok(_) => Ok(()),
                Err(_) => patiently(|| fs::remove_file(path)),
            }
        }
        Err(e) if cfg!(windows) && e.kind() == io::ErrorKind::PermissionDenied => {
            patiently(|| fs::remove_file(path))
        }
        done => done,
    }
}
/// Programs that ran when their place was needed and may have ended since.
#[cfg(windows)]
pub fn sweep_old(root: &Path) {
    let dirs = [
        Some(std::env::temp_dir()),
        root.parent().map(Path::to_path_buf),
    ];
    for dir in dirs.iter().flatten() {
        let all = fs::read_dir(dir).into_iter().flatten().flatten();
        for old in all.map(|e| e.path()).filter(|p| is_old(p)) {
            let _ = fs::remove_file(old);
        }
    }
}

/// Puts a complete file there in one step. `part` is its name until then and must be nobody's.
fn put_as(part: &Path, path: &Path, bytes: &[u8], program: bool) -> io::Result<()> {
    use std::io::Write as _;
    let mut how = fs::File::options();
    how.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        how.mode(if program { 0o755 } else { 0o644 });
    }
    let _ = program;
    let mut file = how.open(part)?;
    let done = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    let done = done.and_then(|()| switch(part, path));
    if done.is_err() {
        let _ = fs::remove_file(part);
    }
    done
}
fn unique() -> String {
    format!(".{}.zack", uuid::Uuid::new_v4().simple())
}
pub fn put(path: &Path, bytes: &[u8]) -> io::Result<()> {
    put_as(&path.with_file_name(unique()), path, bytes, false)
}

/// Everything below `root` that is no folder with something in it. A folder that cannot be read to
/// its end counts as one thing.
pub fn leaves(root: &Path) -> Vec<PathBuf> {
    fn walk(root: &Path, at: &Path, out: &mut Vec<PathBuf>) {
        let all = fs::read_dir(root.join(at)).and_then(Iterator::collect::<io::Result<Vec<_>>>);
        let all = all.unwrap_or_default();
        if all.is_empty() && at != Path::new("") {
            return out.push(at.into());
        }
        for e in all {
            let rel = at.join(e.file_name());
            // A link is one thing too, wherever it leads.
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                walk(root, &rel, out);
            } else {
                out.push(rel);
            }
        }
    }
    let mut out = Vec::new();
    walk(root, Path::new(""), &mut out);
    out.sort();
    out
}
fn not_ours(what: &str) -> String {
    format!("{what} is not from Zack, so Zack does not replace itself")
}

impl Record {
    /// The receipt of the installation in this folder, if it is one of ours.
    pub fn of(root: &Path) -> Option<Self> {
        if !is_dir(root) {
            return None;
        }
        let r: Self = serde_json::from_slice(&fs::read(root.join(RECORD)).ok()?).ok()?;
        (r.product == super::APP_ID && Some(&r.root) == real(root).as_ref()).then_some(r)
    }
    /// Whether this file of ours is as we wrote it. None if Zack did not bring one.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn has(&self, root: &Path, name: &str) -> Option<bool> {
        self.files.get(name).map(|sum| ours(root, name, sum))
    }
    /// The files elsewhere are from another version.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub fn stale(&self) -> bool {
        self.shown != self.version
    }
    pub fn write(&self, root: &Path) -> io::Result<()> {
        put(&root.join(RECORD), &serde_json::to_vec_pretty(self)?)
    }
    /// What is there of ours, as we wrote it, also after an installation that was cut short.
    fn known(&self, root: &Path) -> Files {
        let step = self.step.iter().flat_map(|s| &s.files);
        let all = self.files.iter().chain(step);
        all.filter(|(name, sum)| ours(root, name, sum))
            .map(|(name, sum)| (name.clone(), sum.clone()))
            .collect()
    }
}

/// The receipt of a folder that holds exactly what was installed, no more, no less and unchanged.
/// Otherwise a sentence that names the first thing that is different.
pub fn exact(root: &Path) -> Result<Record, String> {
    let r = Record::of(root).ok_or("This copy of Zack has no receipt")?;
    if r.step.is_some() {
        return Err("Zack was not installed to the end".into());
    }
    let known = r.known(root);
    for rel in leaves(root) {
        let name = name(&rel).unwrap_or_else(|| rel.display().to_string());
        if name != RECORD && !known.contains_key(&name) {
            return Err(not_ours(&name));
        }
    }
    match r.files.keys().find(|name| !known.contains_key(*name)) {
        Some(name) => Err(format!(
            "{name} is missing, so Zack does not replace itself"
        )),
        None => Ok(r),
    }
}

/// The digest the signature of a macOS bundle has for a file below `Contents`.
fn sealed(seal: &str, inner: &str) -> Option<String> {
    use base64::Engine as _;
    let plain = inner.replace('&', "&amp;").replace('<', "&lt;");
    // The first list is from another time and has other digests.
    let (_, all) = seal.split_once("<key>files2</key>")?;
    let (_, after) = all.split_once(&format!("<key>{plain}</key>"))?;
    let (entry, _) = after.split_once("</dict>")?;
    let (_, sum) = entry.split_once("<key>hash2</key>")?;
    let (sum, _) = sum.split_once("<data>")?.1.split_once("</data>")?;
    let sum: String = sum.split_whitespace().collect();
    let sum = base64::engine::general_purpose::STANDARD.decode(sum).ok()?;
    Some(sum.iter().map(|b| format!("{b:02x}")).collect())
}
/// The same for a macOS bundle, whose signature is its receipt. `whole` is the system's word that the
/// signature fits. It covers the programs, the settings and the list, which are not on the list.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn exact_bundle(bundle: &Path, whole: bool) -> Result<(), String> {
    let seal = bundle.join("Contents/_CodeSignature/CodeResources");
    let seal = fs::read_to_string(seal).unwrap_or_default();
    for rel in leaves(bundle) {
        let path = bundle.join(&rel);
        let name = name(&rel).unwrap_or_else(|| rel.display().to_string());
        let good = match name.strip_prefix("Contents/") {
            Some(
                "Info.plist" | "_CodeSignature/CodeResources" | "MacOS/zack-app" | "MacOS/zack",
            ) => true,
            Some("PkgInfo") => is(&path, &hex("APPL????")),
            Some(inner) => sealed(&seal, inner).is_some_and(|sum| is(&path, &sum)),
            None => false,
        };
        if !good {
            return Err(not_ours(&name));
        }
    }
    if whole {
        Ok(())
    } else {
        Err("The signature of this copy of Zack is broken, so Zack does not replace itself".into())
    }
}

/// Something beside `app` with a name the updater takes for its own leftover. It would remove it, so
/// where there is one, Zack does not update itself. What an update that was cut short left behind
/// stays as well.
pub fn beside(app: &Path) -> Option<PathBuf> {
    let start = format!(".{}.", app.file_name()?.to_str()?);
    let around = fs::read_dir(app.parent()?).ok()?;
    around.flatten().map(|e| e.path()).find(|path| {
        let name = path.file_name().and_then(|n| n.to_str());
        let rest = name.and_then(|n| n.strip_prefix(&start));
        rest.is_some_and(|rest| {
            let kind = rest.split('-').next().unwrap_or(rest);
            ["update", "previous", "incoming", "failed", "rollback"].contains(&kind)
        })
    })
}

/// Whether everything in this folder is a file of an installation at `root`, of the one there now, the
/// one before, or the one whose receipt lies in it. Some may be missing: the updater was removing it.
/// `more`: names of its own.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn was_ours(dir: &Path, root: &Path, more: &[&str]) -> bool {
    let list = |at: &Path| -> Option<Record> {
        let r: Record = serde_json::from_slice(&fs::read(at.join(RECORD)).ok()?).ok()?;
        (r.product == super::APP_ID && Some(&r.root) == real(root).as_ref()).then_some(r)
    };
    let lists = [list(root), list(dir)];
    let lists: Vec<&Files> = lists
        .iter()
        .flatten()
        .flat_map(|r| [&r.files, &r.before])
        .collect();
    is_dir(dir)
        && leaves(dir).iter().all(|rel| {
            let (Some(name), path) = (name(rel), dir.join(rel)) else {
                return false;
            };
            if name == RECORD || more.contains(&&*name) {
                return true;
            }
            if is_dir(&path) {
                // An empty folder that files of ours were in.
                let inner = format!("{name}/");
                return lists
                    .iter()
                    .any(|l| l.keys().any(|k| k.starts_with(&inner)));
            }
            lists
                .iter()
                .any(|l| l.get(&name).is_some_and(|sum| is(&path, sum)))
        })
}
/// Opens a file that is only there to be locked. Whatever it holds stays.
pub fn lock_file(at: &Path) -> io::Result<fs::File> {
    let mut how = fs::File::options();
    how.read(true).write(true).create(true).truncate(false);
    how.open(at)
}
/// One program at a time changes a folder. On Linux that is a lock on the folder around it, so no
/// file is needed. Also says whether it made that folder.
pub fn lock(root: &Path) -> io::Result<(Held, bool)> {
    let dir = root.parent().ok_or_else(|| io::Error::other("no folder"))?;
    let made = !there(dir);
    fs::create_dir_all(dir)?;
    let file = if cfg!(windows) {
        lock_file(&dir.join(LOCK))?
    } else {
        fs::File::open(dir)?
    };
    let file = Held::new(file);
    file.try_lock().map_err(|e| match e {
        fs::TryLockError::Error(e) => e,
        fs::TryLockError::WouldBlock => {
            io::Error::other("Zack is being installed or removed already")
        }
    })?;
    Ok((file, made))
}

/// Whether Zack may be put at `root`: nothing is there, or our own installation. The folder around
/// it is Zack's as well, unless a person `chose` one: there an updater's work would land between
/// somebody's files.
pub fn may_take(root: &Path, chose: bool) -> Result<(), String> {
    let empty = |dir: &Path| fs::read_dir(dir).is_ok_and(|mut d| d.next().is_none());
    let around = root.parent().ok_or("there is no such folder")?;
    let free = !there(root) || empty(root);
    let shared = chose && there(around) && !empty(around) && !there(root);
    if Record::of(root).is_some() || (free && !shared) {
        return Ok(());
    }
    let at = if there(root) { root } else { around };
    Err(format!(
        "{} holds files Zack did not put there. Nothing was changed. Choose another folder.",
        at.display()
    ))
}

/// Removes our files and the folders that leaves empty. The programs go last, because only they can
/// finish what did not work.
fn take_apart(root: &Path, files: &Files) -> io::Result<()> {
    let program =
        |name: &String| name.starts_with("bin/") || cfg!(windows) && name.ends_with(".exe");
    let rest = files.iter().filter(|(name, _)| !program(name));
    for (name, sum) in rest.chain(files.iter().filter(|(name, _)| program(name))) {
        if let Some(path) = at(root, name).filter(|path| is(path, sum)) {
            discard(&path, root.parent())?;
        }
    }
    let up = |name: &String| {
        Path::new(name)
            .ancestors()
            .skip(1)
            .map(Path::to_path_buf)
            .collect()
    };
    let mut dirs: Vec<PathBuf> = files.keys().flat_map(|n| -> Vec<_> { up(n) }).collect();
    dirs.sort();
    dirs.dedup();
    // The longer path is the deeper one, and a folder with something in it does not go.
    for dir in dirs.iter().rev().filter(|d| *d != Path::new("")) {
        if let Some(path) = dir.to_str().and_then(|d| at(root, d)).filter(|p| is_dir(p)) {
            let _ = fs::remove_dir(path);
        }
    }
    Ok(())
}
/// The one unfinished file of an installation that was cut short.
fn drop_part(root: &Path, r: &Record) -> io::Result<()> {
    match r.step.as_ref().map(|s| fs::remove_file(root.join(&s.part))) {
        Some(Err(e)) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Installs a package at `root`, over an older one or into an empty folder. Where something else has
/// the place of one of its files, nothing is changed at all. `made`: Zack made the folder around it.
pub fn install(root: &Path, package: &[File], version: &str, made: bool) -> Result<(), String> {
    let old = Record::of(root);
    let had = old.as_ref().map(|r| r.known(root)).unwrap_or_default();
    let files: Files = package.iter().map(|f| (f.0.clone(), hex(&f.1))).collect();
    for name in files.keys() {
        let path = at(root, name);
        if path.is_none_or(|p| there(&p) && !had.contains_key(name)) {
            return Err(format!(
                "{} is not from Zack. Nothing was changed. Move it away and try again.",
                root.join(name).display()
            ));
        }
    }
    let step = Step {
        part: unique(),
        files: files.clone(),
    };
    let io = |e: io::Error| format!("{}: {e}", root.display());
    fs::create_dir_all(root).map_err(io)?;
    if let Some(old) = &old {
        drop_part(root, old).map_err(io)?;
    }
    let mut r = Record {
        product: super::APP_ID.into(),
        root: real(root).ok_or("the folder has no place")?,
        ..old.unwrap_or_default()
    };
    r.around |= made;
    // The receipt first. A file without one would be nobody's for good.
    r.files.clone_from(&had);
    let part = root.join(&step.part);
    r.step = Some(step);
    // Rune makes these beside the folder and never removes them.
    for kind in ["install", "stage"].iter().filter(|_| cfg!(unix)) {
        let name = root.file_name().unwrap_or_default().to_string_lossy();
        let lock = root.with_file_name(format!(".{name}.{kind}.lock"));
        if fs::File::create_new(&lock).is_ok() {
            r.locks.push(lock);
        }
    }
    r.write(root).map_err(io)?;
    // The program comes last, so whatever goes wrong before that leaves one that starts.
    for (name, bytes, program) in package.iter().rev() {
        let path = root.join(name);
        fs::create_dir_all(path.parent().unwrap_or(root)).map_err(io)?;
        put_as(&part, &path, bytes, *program).map_err(io)?;
    }
    let gone = had
        .into_iter()
        .filter(|(name, _)| !files.contains_key(name));
    take_apart(root, &gone.collect()).map_err(io)?;
    (r.files, r.step, r.version) = (files, None, version.into());
    r.write(root).map_err(io)
}

/// Right before the updater swaps `staged` for `root` and deletes the old folder with everything in
/// it: makes sure that everything in it is ours, and writes the receipt of the next one.
#[cfg_attr(target_os = "macos", allow(dead_code))]
pub fn hand_over(root: &Path, staged: &Path, version: &str) -> Result<(), String> {
    let mut r = exact(root)?;
    let before = std::mem::take(&mut r.files);
    if cfg!(windows) {
        r.before = before;
    }
    for rel in leaves(staged) {
        let path = staged.join(&rel);
        let name = name(&rel).filter(|_| fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()));
        let name = name.ok_or("the new version holds something that is no file")?;
        if name != RECORD {
            r.files
                .insert(name, digest(&path).map_err(|e| e.to_string())?);
        }
    }
    r.version = version.into();
    r.write(staged).map_err(|e| e.to_string())
}

/// What the desktop writes into a folder about the files in it.
const CACHES: [&str; 2] = ["mimeinfo.cache", "icon-theme.cache"];

/// Whether such a cache speaks of no file but these. Nobody else can read the one about icons, and
/// without an icon beside it there is nothing in it.
fn only_about(cache: &Path, ours: &[&OsStr]) -> io::Result<bool> {
    if cache.file_name() != Some(CACHES[0].as_ref()) {
        return Ok(true);
    }
    // `text/plain=one.desktop;two.desktop;`
    let text = String::from_utf8_lossy(&fs::read(cache)?).into_owned();
    let mut lists = text
        .lines()
        .filter_map(|line| Some(line.split_once('=')?.1));
    Ok(lists.all(|list| {
        let mut names = list.split(';').map(str::trim).filter(|n| !n.is_empty());
        names.all(|n| ours.contains(&n.as_ref()))
    }))
}
/// Removes a folder of ours that holds nothing any more, or only what the desktop knew about our
/// files.
fn take_folder(dir: &Path, ours: &[&OsStr]) -> io::Result<()> {
    if !is_dir(dir) {
        return Ok(());
    }
    let all = fs::read_dir(dir)?.collect::<io::Result<Vec<_>>>()?;
    for e in &all {
        let name = e.file_name();
        let cache = CACHES.iter().any(|c| name == *c) && e.file_type()?.is_file();
        if !cache || !only_about(&e.path(), ours)? {
            return Ok(());
        }
    }
    for e in all {
        fs::remove_file(e.path())?;
    }
    fs::remove_dir(dir)
}
/// Whether files in this folder can go. Asked before the first one does, so that a removal that
/// cannot be finished is not begun and a second try finds everything.
fn may_change(dir: &Path) -> io::Result<()> {
    let probe = dir.join(unique());
    fs::File::create_new(&probe)?;
    patiently(|| fs::remove_file(&probe))
}

/// Whether a file elsewhere names the program of this installation.
pub fn starts(path: &Path, root: &Path) -> bool {
    let program = root.join("bin/zack-app");
    let text = fs::read(path).unwrap_or_default();
    String::from_utf8_lossy(&text).contains(&*program.to_string_lossy())
}

/// What is still there after a removal.
#[derive(Debug, Default, PartialEq)]
pub struct Left {
    /// In the folder.
    pub inside: Vec<PathBuf>,
    /// Files elsewhere that somebody changed.
    pub outside: Vec<PathBuf>,
}
/// Removes the installation and nothing else. After an error the receipt and the programs are still
/// there for another try.
pub fn remove(root: &Path) -> Result<Left, String> {
    let r = Record::of(root).ok_or_else(|| {
        format!(
            "{} is not an installation of Zack. Nothing was changed.",
            root.display()
        )
    })?;
    let stays = |path: &Path, e: io::Error| format!("{} cannot be removed: {e}", path.display());
    let known = r.known(root);
    let (ours, changed): (Vec<_>, Vec<_>) = r
        .outside
        .iter()
        .filter(|(path, _)| there(path))
        .partition(|(path, sum)| is(path, sum));
    let links = r.links.iter().filter(|(at, to)| leads(at, to));
    let elsewhere: Vec<&PathBuf> = links.map(|l| l.0).chain(ours.iter().map(|f| f.0)).collect();
    let mut all: Vec<PathBuf> = known.keys().filter_map(|name| at(root, name)).collect();
    all.extend(elsewhere.iter().map(|path| path.to_path_buf()));
    all.extend([root.to_path_buf(), root.join(RECORD)]);
    let dirs: BTreeSet<_> = all.iter().filter_map(|path| path.parent()).collect();
    for dir in dirs {
        may_change(dir).map_err(|e| {
            let dir = dir.display();
            format!("{dir} cannot be changed, so nothing was removed: {e}")
        })?;
    }

    for path in elsewhere {
        fs::remove_file(path).map_err(|e| stays(path, e))?;
    }
    let names: Vec<_> = r.outside.keys().filter_map(|p| p.file_name()).collect();
    // The longer path is the deeper one.
    for dir in r.folders.iter().rev() {
        take_folder(dir, &names).map_err(|e| stays(dir, e))?;
    }
    // One that was somebody's before is worth a word only if it starts Zack.
    let outside = changed.into_iter();
    let outside = outside.filter(|(path, sum)| *sum != THEIRS || starts(path, root));
    let outside = outside.map(|(path, _)| path.clone()).collect();

    for lock in &r.locks {
        if is(lock, &hex("")) {
            fs::remove_file(lock).map_err(|e| stays(lock, e))?;
        }
    }
    drop_part(root, &r).map_err(|e| stays(root, e))?;
    take_apart(root, &known).map_err(|e| stays(root, e))?;
    let mut inside = leaves(root);
    inside.retain(|rel| rel != Path::new(RECORD));
    if inside.is_empty() {
        let gone = patiently(|| fs::remove_file(root.join(RECORD)));
        gone.and_then(|()| patiently(|| fs::remove_dir(root)))
            .map_err(|e| stays(root, e))?;
        // It goes too if nothing else is in it.
        if let Some(dir) = root.parent().filter(|_| r.around) {
            let _ = fs::remove_dir(dir);
        }
    } else {
        // Still ours to install into, with nothing left to remove.
        let r = Record {
            product: r.product,
            root: r.root,
            version: r.version,
            around: r.around,
            ..Record::default()
        };
        r.write(root).map_err(|e| e.to_string())?;
    }
    Ok(Left { inside, outside })
}

/// What is left beside the folder once it is gone: on Windows locks are files, and nobody can look at
/// one while it is held.
#[cfg(windows)]
pub fn sweep_around(root: &Path, r: &Record) {
    let (Some(dir), Some(name)) = (root.parent(), root.file_name()) else {
        return;
    };
    let name = name.to_string_lossy();
    let updater = ["install", "stage"].map(|kind| format!(".{name}.{kind}.lock"));
    for lock in updater.into_iter().chain([LOCK.into()]) {
        let lock = dir.join(lock);
        if is(&lock, &hex("")) {
            let _ = patiently(|| fs::remove_file(&lock));
        }
    }
    // One an earlier update found running goes where it is in nobody's way.
    let all = fs::read_dir(dir).into_iter().flatten().flatten();
    for old in all.map(|e| e.path()).filter(|p| is_old(p)) {
        let _ = discard(&old, None);
    }
    if r.around {
        let _ = fs::remove_dir(dir);
    }
}

/// Puts a link in a free place and says whether it is there. One that was there before is somebody
/// else's, also if it leads to the same file.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
#[cfg(unix)]
pub fn link(root: &Path, at: &Path, to: &Path) -> io::Result<bool> {
    let Some(mut r) = Record::of(root) else {
        return Ok(false);
    };
    if there(at) {
        return Ok(r.links.get(at).is_some_and(|to| leads(at, to)));
    }
    fs::create_dir_all(at.parent().unwrap_or(root))?;
    // The receipt first here too.
    r.links.insert(at.into(), to.into());
    r.write(root)?;
    std::os::unix::fs::symlink(to, at).or_else(|e| {
        r.links.remove(at);
        r.write(root)?;
        Err(e)
    })?;
    Ok(true)
}

/// Brings files elsewhere up to date, such as the desktop entry. A path that holds something else
/// stays as it is and is not ours.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn show(root: &Path, want: Vec<(PathBuf, Vec<u8>)>) -> io::Result<()> {
    let Some(mut r) = Record::of(root) else {
        return Ok(());
    };
    let was = std::mem::take(&mut r.outside);
    let mine = |path: &Path| !there(path) || was.get(path).is_some_and(|sum| is(path, sum));
    let (want, theirs): (Vec<_>, Vec<_>) = want.into_iter().partition(|(path, _)| mine(path));
    let theirs = theirs.into_iter().map(|(path, _)| path);
    let mut new: BTreeMap<_, _> = want
        .iter()
        .map(|(path, bytes)| (path.clone(), hex(bytes)))
        .collect();
    let old: Vec<_> = was
        .iter()
        .filter(|(path, _)| !new.contains_key(*path))
        .collect();
    for (path, sum) in old {
        // What cannot go now, or is somebody's version, is still there when Zack goes.
        let gone = is(path, sum) && fs::remove_file(path).is_ok();
        if !gone && there(path) {
            new.insert(path.clone(), sum.clone());
        }
    }
    for path in theirs {
        new.entry(path).or_insert_with(|| THEIRS.into());
    }
    // The receipt first here too.
    r.outside = new;
    r.shown.clone_from(&r.version);
    for dir in want.iter().filter_map(|(path, _)| path.parent()) {
        let new = dir.ancestors().take_while(|dir| !there(dir));
        r.folders.extend(new.map(Path::to_path_buf));
    }
    r.write(root)?;
    for (path, bytes) in want {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        put(&path, &bytes)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// On Windows the folder of the version before stays for as long as one of its programs runs.
    #[test]
    fn the_folder_before_is_ours_until_something_else_is_in_it() {
        let lab = Lab::new();
        lab.install("1").unwrap();
        let old = lab.0.join("zack/.app.old-7");
        let part = "zack/.app.old-7/bin/zack-app";
        fs::rename(lab.root(), &old).unwrap();
        assert!(was_ours(&old, &lab.root(), &[]));
        // Half removed, also its own receipt.
        for rel in leaves(&old).iter().filter(|rel| !is_dir(&old.join(rel))) {
            let to = lab.root().join(rel);
            fs::create_dir_all(to.parent().unwrap()).unwrap();
            fs::copy(old.join(rel), to).unwrap();
        }
        lab.install("2").unwrap();
        fs::remove_file(old.join(RECORD)).unwrap();
        assert!(!was_ours(&old, &lab.root(), &[]));
        let mut r = Record::of(&lab.root()).unwrap();
        let first = package("1").into_iter();
        r.before = first.map(|(name, text, _)| (name, hex(&text))).collect();
        r.write(&lab.root()).unwrap();
        for (name, _, _) in package("1")
            .iter()
            .filter(|(name, ..)| name != "bin/zack-app")
        {
            fs::remove_file(old.join(name)).unwrap();
        }
        assert!(
            leaves(&old)
                .iter()
                .all(|rel| rel.starts_with("bin") || old.join(rel).is_dir())
        );
        lab.put("zack/.app.old-7/.mark", "");
        assert!(was_ours(&old, &lab.root(), &[".mark"]) && !was_ours(&old, &lab.root(), &[]));
        lab.put(part, "changed");
        assert!(!was_ours(&old, &lab.root(), &[".mark"]));
    }

    /// An agent is open while Zack is installed again, and while it is removed.
    #[cfg(windows)]
    #[test]
    fn a_running_command_makes_room_and_goes_on() {
        use std::process::{Command, Stdio};
        let lab = Lab::new();
        let root = lab.root();
        let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32");
        let ping = fs::read(system.join("ping.exe")).unwrap();
        let more = |tail: &[u8]| [&ping[..], tail].concat();
        let put = |bytes: Vec<u8>| {
            let (_alone, made) = lock(&root).unwrap();
            super::install(&root, &[("zack.exe".into(), bytes, true)], "1", made).unwrap();
        };
        let runs = || {
            let mut run = Command::new(root.join("zack.exe"));
            run.args(["-n", "60", "127.0.0.1"]).stdout(Stdio::null());
            run.spawn().unwrap()
        };
        put(more(b"1"));
        let mut one = runs();
        put(more(b"2"));
        assert!(fs::read(root.join("zack.exe")).unwrap().ends_with(b"2"));
        let old = || {
            let all = fs::read_dir(root.parent().unwrap()).unwrap().flatten();
            all.filter(|e| is_old(&e.path())).count()
        };
        sweep_old(&root);
        assert_eq!((old(), one.try_wait().unwrap()), (1, None));
        let mut two = runs();
        assert_eq!(remove(&root), Ok(Left::default()));
        assert!(!there(&root) && two.try_wait().unwrap().is_none());
        for run in [&mut one, &mut two] {
            run.kill().unwrap();
            run.wait().unwrap();
        }
        sweep_old(&root);
        assert_eq!(old(), 0);
    }
    #[test]
    fn only_a_name_with_our_mark_is_an_old_program() {
        let lab = Lab::new();
        let id = uuid::Uuid::new_v4().simple();
        for (name, ours) in [
            (format!("zack-old-{id}.exe"), true),
            (format!("zack-old-{id}"), false),
            ("zack-old-photos.exe".into(), false),
        ] {
            lab.put(&name, "");
            assert_eq!(is_old(&lab.0.join(&name)), ours, "{name}");
        }
    }

    struct Lab(PathBuf);
    impl Lab {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("zack-owned-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(&dir).unwrap();
            Self(dir.canonicalize().unwrap())
        }
        fn put(&self, at: &str, text: &str) {
            let path = self.0.join(at);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        fn get(&self, at: &str) -> Option<String> {
            fs::read_to_string(self.0.join(at)).ok()
        }
        fn root(&self) -> PathBuf {
            self.0.join("zack/app")
        }
        fn install(&self, version: &str) -> Result<(), String> {
            may_take(&self.root(), true)?;
            let (_alone, made) = lock(&self.root()).unwrap();
            super::install(&self.root(), &package(version), version, made)
        }
        /// The new version, unpacked where the updater does it.
        fn staged(&self, version: &str) -> PathBuf {
            let staged = self.0.join(format!("updates/{}", uuid::Uuid::new_v4()));
            for (name, bytes, _) in package(version) {
                fs::create_dir_all(staged.join(&name).parent().unwrap()).unwrap();
                fs::write(staged.join(name), bytes).unwrap();
            }
            staged
        }
        /// What the updater does: swaps the folders and deletes the old one with everything in it.
        fn update(&self, version: &str) -> Result<(), String> {
            let staged = self.staged(version);
            hand_over(&self.root(), &staged, version)?;
            fs::remove_dir_all(self.root()).unwrap();
            fs::rename(staged, self.root()).unwrap();
            Ok(())
        }
        fn version(&self) -> Option<String> {
            self.get("zack/app/bin/zack-app")
        }
        /// Every file, link and empty folder with what is in it.
        fn all(&self) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
            let all = leaves(&self.0).into_iter();
            all.map(|rel| {
                let at = self.0.join(&rel);
                let link = fs::read_link(&at)
                    .map(|to| to.to_str().unwrap().into())
                    .ok();
                (rel, link.or_else(|| fs::read(at).ok()))
            })
            .collect()
        }
    }
    impl Drop for Lab {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn package(version: &str) -> Vec<File> {
        let file = |name: &str, text: &str| (name.to_string(), text.as_bytes().to_vec(), false);
        vec![
            (("bin/zack-app").into(), version.into(), true),
            file("share/icon.png", "icon"),
            file("share/deep/er/one.txt", version),
            file(
                &format!("share/only-{version}/file"),
                "goes with its version",
            ),
            file(NOTE, "{}"),
        ]
    }

    #[test]
    fn what_zack_brought_goes_and_nothing_else() {
        let lab = Lab::new();
        lab.install("1").unwrap();
        assert!(exact(&lab.root()).is_ok());
        assert_eq!(remove(&lab.root()).unwrap(), Left::default());
        assert!(!there(&lab.0.join("zack")), "{:?}", lab.all());

        // A folder that was there stays.
        fs::create_dir(lab.0.join("zack")).unwrap();
        lab.install("1").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = |name| {
                fs::metadata(lab.root().join(name))
                    .unwrap()
                    .permissions()
                    .mode()
            };
            assert_eq!(
                (mode("bin/zack-app") & 0o111, mode("share/icon.png") & 0o111),
                (0o111, 0)
            );
        }
        lab.put("zack/app/notes.txt", "mine");
        assert_eq!(
            remove(&lab.root()).unwrap().inside,
            [Path::new("notes.txt")]
        );
        assert_eq!(lab.version(), None);
        // And Zack may come back to it.
        lab.install("2").unwrap();
        assert_eq!(lab.version().unwrap(), "2");
        fs::remove_file(lab.root().join("notes.txt")).unwrap();
        remove(&lab.root()).unwrap();
        assert!(lab.0.join("zack").is_dir());
    }
    #[test]
    fn a_new_version_over_the_old_one() {
        let lab = Lab::new();
        lab.install("1").unwrap();
        lab.install("2").unwrap();
        assert!(exact(&lab.root()).is_ok());
        assert_eq!(lab.version().unwrap(), "2");
        assert!(!there(&lab.root().join("share/only-1")));
        lab.update("3").unwrap();
        assert!(exact(&lab.root()).unwrap().version == "3" && lab.version().unwrap() == "3");
        remove(&lab.root()).unwrap();
        assert!(!there(&lab.0.join("zack")), "{:?}", lab.all());
    }
    /// The power went in the middle. Both versions are ours, and so is the one unfinished file.
    #[test]
    fn an_installation_cut_short_is_finished_by_the_next_one() {
        let lab = Lab::new();
        lab.install("1").unwrap();
        lab.put("zack/app/notes.txt", "mine");
        let mut r = Record::of(&lab.root()).unwrap();
        let files = package("2")
            .iter()
            .map(|f| (f.0.clone(), hex(&f.1)))
            .collect();
        let part = unique();
        r.step = Some(Step {
            part: part.clone(),
            files,
        });
        r.write(&lab.root()).unwrap();
        lab.put("zack/app/share/deep/er/one.txt", "2");
        lab.put("zack/app/share/only-2/file", "goes with its version");
        lab.put(&format!("zack/app/{part}"), "half a fi");
        assert!(exact(&lab.root()).unwrap_err().contains("to the end"));
        lab.install("3").unwrap();
        let left: Vec<_> = leaves(&lab.root())
            .into_iter()
            .filter_map(|p| name(&p))
            .collect();
        let mut want: Vec<_> = package("3").into_iter().map(|f| f.0).collect();
        want.extend([RECORD.into(), "notes.txt".into()]);
        want.sort();
        assert_eq!(left, want);
    }
    #[test]
    fn a_folder_of_somebody_else_is_not_touched() {
        let lab = Lab::new();
        lab.put("theirs/notes.txt", "theirs");
        lab.put(
            "theirs/install.json",
            "{\"schema\":1,\"channel\":\"stable\"}",
        );
        lab.put("theirs/zack-files.json", "{\"product\":\"another\"}");
        let root = lab.0.join("theirs");
        lab.install("1").unwrap();
        fs::rename(lab.root(), lab.0.join("zack/moved")).unwrap();
        let before = lab.all();
        assert!(may_take(&root, false).is_err() && remove(&root).is_err());
        assert!(may_take(&root.join("app"), true).is_err());
        // A copy of an installation is not that installation.
        assert!(remove(&lab.0.join("zack/moved")).is_err());
        assert!(hand_over(&lab.0.join("zack/moved"), &root, "2").is_err());
        assert_eq!(lab.all(), before);
    }
    #[test]
    fn a_copy_with_something_else_in_it_says_what() {
        for (change, what) in [
            ("notes.txt", "notes.txt"),
            ("share/icon.png", "share/icon.png"),
        ] {
            let lab = Lab::new();
            lab.install("1").unwrap();
            lab.put(&format!("zack/app/{change}"), "mine");
            let why = lab.update("2").unwrap_err();
            assert!(why.starts_with(what), "{why}");
            assert_eq!(lab.version().unwrap(), "1");
        }
        let lab = Lab::new();
        lab.install("1").unwrap();
        fs::remove_file(lab.root().join("share/icon.png")).unwrap();
        assert!(exact(&lab.root()).unwrap_err().contains("missing"));
        fs::create_dir(lab.root().join("empty")).unwrap();
        assert!(exact(&lab.root()).unwrap_err().starts_with("empty "));
    }

    /// Numbers that look random and are the same in every run.
    struct Dice(u64);
    impl Dice {
        fn roll(&mut self, sides: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % sides as u64) as usize
        }
    }
    /// Whatever somebody keeps in, beside and around Zack: after every step of Zack's life each byte
    /// that is not on the receipt is where it was.
    #[test]
    fn nothing_that_is_not_on_the_receipt_ever_moves() {
        let part = unique();
        let names = [
            "app/notes.txt",
            "app/bin/my tools/run.sh",
            "app/share/deep/mine",
            "app/share/only-2/file",
            "app/share/icon.png",
            "app/bin/zack-app",
            "app/install.json",
            "app/zack-files.json.part",
            "app/share/only-1/more",
            "app/new/version/file",
            &format!("app/{part}"),
            ".before-1/zack-files.json",
            ".app.update-1/file",
            ".app.rollback-notes",
            ".app.install.lock",
            ".new-1/bin/zack-app",
            ".zack.lock",
            "notes.txt",
        ];
        let (mut updated, mut refused) = (0, 0);
        for seed in 1..=300 {
            let mut dice = Dice(0x9E37_79B9_7F4A_7C15_u64.wrapping_mul(seed));
            let lab = Lab::new();
            fs::create_dir(lab.0.join("zack")).unwrap();
            let mut version = 1;
            lab.install("1").unwrap();
            let mut theirs = BTreeMap::new();
            for _ in 0..6 {
                // Somebody leaves something, in a place that may be one of ours.
                for _ in 0..dice.roll(3) {
                    let rel = Path::new("zack").join(names[dice.roll(names.len())]);
                    let path = lab.0.join(&rel);
                    let text = format!("mine {}", dice.roll(1000));
                    if fs::create_dir_all(path.parent().unwrap()).is_err() || is_dir(&path) {
                        continue;
                    }
                    let _ = fs::remove_file(&path);
                    match dice.roll(5) {
                        0 => fs::create_dir(&path).unwrap(),
                        #[cfg(unix)]
                        1 => std::os::unix::fs::symlink(&text, &path).unwrap(),
                        _ => fs::write(&path, &text).unwrap(),
                    }
                    let link = fs::read_link(&path)
                        .map(|to| to.to_str().unwrap().into())
                        .ok();
                    theirs.insert(rel, link.or_else(|| fs::read(&path).ok()));
                }
                let before = (lab.all(), lab.version());
                version += 1;
                let next = version.to_string();
                let done = match dice.roll(5) {
                    0 | 1 => lab.install(&next),
                    2 | 3 => {
                        let done = lab.update(&next);
                        *(if done.is_ok() {
                            &mut updated
                        } else {
                            &mut refused
                        }) += 1;
                        // Nothing of ours is asked to go on a copy with something else in it.
                        let inside = theirs.keys().any(|p| p.starts_with("zack/app"));
                        assert_eq!(done.is_err(), inside || !there(&lab.root()), "{seed}");
                        done
                    }
                    _ => remove(&lab.root()).map(drop),
                };
                let after = lab.all();
                for (path, bytes) in &theirs {
                    assert_eq!(
                        after.get(path),
                        Some(bytes),
                        "{seed}: {} {done:?}",
                        path.display()
                    );
                }
                if done.is_err() {
                    let zack = |all: &BTreeMap<PathBuf, _>| -> Vec<PathBuf> {
                        let all = all.keys().filter(|p| p.starts_with("zack"));
                        all.cloned().collect()
                    };
                    assert_eq!(zack(&after), zack(&before.0), "{seed}: {done:?}");
                    assert_eq!(lab.version(), before.1);
                }
            }
        }
        assert!(updated > 30 && refused > 30, "{updated} {refused}");
    }

    #[cfg(unix)]
    #[test]
    fn only_a_link_we_made_goes_with_us() {
        let lab = Lab::new();
        let (root, at) = (lab.root(), lab.0.join("bin/zack-app"));
        let to = root.join("bin/zack-app");
        let is_there = || fs::read_link(&at).is_ok();
        let make = |to: &Path| std::os::unix::fs::symlink(to, &at).unwrap();
        // Ours, over an installation and an update.
        lab.install("1").unwrap();
        assert!(link(&root, &at, &to).unwrap());
        lab.install("2").unwrap();
        assert!(link(&root, &at, &to).unwrap());
        lab.update("3").unwrap();
        remove(&root).unwrap();
        assert!(!is_there());
        // Somebody made it before, exactly the same.
        make(&to);
        lab.install("1").unwrap();
        assert!(!link(&root, &at, &to).unwrap());
        lab.install("2").unwrap();
        assert!(!link(&root, &at, &to).unwrap());
        remove(&root).unwrap();
        assert!(is_there());
        fs::remove_file(&at).unwrap();
        // Ended between the receipt and the link: the next try makes it, and it goes with us.
        lab.install("1").unwrap();
        assert!(link(&root, &at, &to).unwrap());
        fs::remove_file(&at).unwrap();
        assert!(link(&root, &at, &to).unwrap() && is_there());
        remove(&root).unwrap();
        assert!(!is_there());
        // Whoever cannot write the receipt makes no link.
        lab.install("1").unwrap();
        let lock = |mode| {
            use std::os::unix::fs::PermissionsExt as _;
            fs::set_permissions(&root, fs::Permissions::from_mode(mode)).unwrap();
        };
        lock(0o555);
        assert!(link(&root, &at, &to).is_err());
        assert!(!is_there(), "a link without a receipt");
        lock(0o755);
        remove(&root).unwrap();
        // Ours, and then somebody led it elsewhere.
        lab.install("1").unwrap();
        assert!(link(&root, &at, &to).unwrap());
        fs::remove_file(&at).unwrap();
        make(Path::new("/elsewhere"));
        assert!(!link(&root, &at, &to).unwrap());
        remove(&root).unwrap();
        assert!(is_there());
    }
    #[test]
    fn only_what_the_updater_would_remove_is_in_the_way() {
        let lab = Lab::new();
        let app = lab.0.join("Zack.app");
        for fine in [
            ".Zack.app.updates-501",
            ".Zack.app.old-7",
            "Zack.app.update-1",
            "notes",
        ] {
            lab.put(fine, "theirs");
        }
        assert_eq!(beside(&app), None);
        for name in [
            ".Zack.app.previous-1",
            ".Zack.app.update",
            ".Zack.app.rollback-1.bak",
        ] {
            lab.put(name, "theirs");
            assert_eq!(beside(&app), Some(lab.0.join(name)));
            fs::remove_file(lab.0.join(name)).unwrap();
        }
    }
    #[test]
    fn a_bundle_is_what_its_signature_says() {
        use base64::Engine as _;
        use sha2::Digest as _;
        let sum = |text: &str| {
            base64::engine::general_purpose::STANDARD.encode(sha2::Sha256::digest(text))
        };
        let seal = format!(
            "<key>files</key><dict><key>Resources/zack.icns</key><data>old</data></dict>
            <key>files2</key><dict>
            <key>MacOS/zack</key><dict><key>cdhash</key><data>x</data></dict>
            <key>Resources/zack.icns</key><dict><key>hash2</key><data>\n\t{}\n</data></dict>
            <key>Resources/a &amp; b</key><dict><key>hash2</key><data>{}</data></dict></dict>",
            sum("icon"),
            sum("both")
        );
        let lab = Lab::new();
        for (name, text) in [
            ("_CodeSignature/CodeResources", &*seal),
            ("Info.plist", "x"),
            ("PkgInfo", "APPL????"),
            ("MacOS/zack-app", "x"),
            ("MacOS/zack", "x"),
            ("Resources/zack.icns", "icon"),
            ("Resources/a & b", "both"),
        ] {
            lab.put(&format!("Zack.app/Contents/{name}"), text);
        }
        let app = lab.0.join("Zack.app");
        assert_eq!(exact_bundle(&app, true), Ok(()));
        // A changed program is the system's to see.
        assert!(exact_bundle(&app, false).unwrap_err().contains("signature"));
        for (name, text) in [
            ("Contents/Resources/notes.txt", "mine"),
            ("Contents/Resources/zack.icns", "my own icon"),
            ("Contents/PkgInfo", "mine"),
            ("notes.txt", "mine"),
        ] {
            let was = lab.get(&format!("Zack.app/{name}"));
            lab.put(&format!("Zack.app/{name}"), text);
            assert!(exact_bundle(&app, true).unwrap_err().starts_with(name));
            match was {
                Some(was) => lab.put(&format!("Zack.app/{name}"), &was),
                None => fs::remove_file(app.join(name)).unwrap(),
            }
        }
        // A list that cannot be read proves nothing.
        fs::remove_file(app.join("Contents/_CodeSignature/CodeResources")).unwrap();
        assert!(exact_bundle(&app, true).is_err());
    }
    #[test]
    fn files_elsewhere_are_ours_only_while_nobody_changed_them() {
        let lab = Lab::new();
        lab.install("1").unwrap();
        lab.put("share/theirs.desktop", "theirs");
        // What a file is called on its way is nobody's business either.
        lab.put("share/zack.zack-part", "theirs too");
        let want = |text: &str| {
            ["zack.desktop", "icon.png", "theirs.desktop"]
                .map(|n| (lab.0.join("share").join(n), text.as_bytes().to_vec()))
                .to_vec()
        };
        show(&lab.root(), want("1")).unwrap();
        assert_eq!(lab.get("share/zack.desktop").unwrap(), "1");
        lab.put("share/icon.png", "my own icon");
        show(&lab.root(), want("2")).unwrap();
        assert_eq!(lab.get("share/zack.desktop").unwrap(), "2");
        remove(&lab.root()).unwrap();
        assert!(!there(&lab.0.join("share/zack.desktop")));
        assert_eq!(lab.get("share/icon.png").unwrap(), "my own icon");
        assert_eq!(lab.get("share/theirs.desktop").unwrap(), "theirs");
        assert_eq!(lab.get("share/zack.zack-part").unwrap(), "theirs too");
    }
    #[test]
    fn folders_elsewhere_go_with_our_files_and_not_with_theirs() {
        let lab = Lab::new();
        lab.install("1").unwrap();
        fs::create_dir(lab.0.join("share")).unwrap();
        let files = [
            "apps/zack.desktop",
            "icons/16/zack.png",
            "icons/32/zack.png",
        ];
        let want = |text: &str| {
            files
                .map(|n| (lab.0.join("share").join(n), text.as_bytes().to_vec()))
                .to_vec()
        };
        show(&lab.root(), want("1")).unwrap();
        // The desktop writes these, and an update keeps in mind who made the folders.
        lab.put("share/apps/mimeinfo.cache", "[MIME Cache]");
        lab.put("share/icons/icon-theme.cache", "x");
        lab.put("share/icons/32/theirs.png", "theirs");
        lab.update("2").unwrap();
        show(&lab.root(), want("2")).unwrap();
        remove(&lab.root()).unwrap();
        assert!(!there(&lab.0.join("share/apps")) && !there(&lab.0.join("share/icons/16")));
        assert_eq!(lab.get("share/icons/32/theirs.png").unwrap(), "theirs");
        assert!(there(&lab.0.join("share/icons/icon-theme.cache")));

        // What the desktop knows about the files of others stays, and its folder with it.
        for (others, stays) in [("", false), ("text/plain=theirs.desktop;\n", true)] {
            let lab = Lab::new();
            lab.install("1").unwrap();
            let at = lab.0.join("apps/zack.desktop");
            show(&lab.root(), vec![(at, b"1".to_vec())]).unwrap();
            let text = format!("[MIME Cache]\nx-scheme-handler/zack=zack.desktop;\n{others}");
            lab.put("apps/mimeinfo.cache", &text);
            remove(&lab.root()).unwrap();
            assert_eq!(lab.get("apps/mimeinfo.cache"), stays.then_some(text));
            assert_eq!(there(&lab.0.join("apps")), stays);
        }

        // A folder that was there stays, also with nothing in it.
        let lab = Lab::new();
        lab.install("1").unwrap();
        fs::create_dir_all(lab.0.join("share/apps")).unwrap();
        let at = lab.0.join("share/apps/zack.desktop");
        show(&lab.root(), vec![(at, b"1".to_vec())]).unwrap();
        remove(&lab.root()).unwrap();
        assert!(lab.0.join("share/apps").is_dir());
        assert_eq!(fs::read_dir(lab.0.join("share/apps")).unwrap().count(), 0);
    }
    /// Nobody hears "removed" about a menu entry that is still there, also after an update that left it
    /// alone, and also when it was there before Zack.
    #[test]
    fn a_changed_file_elsewhere_stays_and_is_named() {
        let lab = Lab::new();
        let exec = format!("Exec={}/bin/zack-app %U\n", lab.root().display());
        lab.put("share/before.desktop", &format!("{exec}Name=Before\n"));
        lab.put("share/other.desktop", "Exec=other\n");
        lab.install("1").unwrap();
        let want = |version: &str| {
            ["before.desktop", "changed.desktop", "other.desktop"]
                .map(|n| (lab.0.join("share").join(n), format!("{exec}{version}")))
                .map(|(at, text)| (at, text.into_bytes()))
                .to_vec()
        };
        show(&lab.root(), want("1")).unwrap();
        let mine = format!("{exec}1\nComment=mine\n");
        lab.put("share/changed.desktop", &mine);
        lab.update("2").unwrap();
        show(&lab.root(), want("2")).unwrap();
        let left = remove(&lab.root()).unwrap();
        let named = ["before.desktop", "changed.desktop"].map(|n| lab.0.join("share").join(n));
        assert_eq!(left.outside, named);
        assert_eq!(lab.get("share/changed.desktop").unwrap(), mine);
        assert!(there(&lab.0.join("share/other.desktop")));
        assert!(!there(&lab.root()));
    }
    /// A folder that cannot be changed stops the removal before anything is gone, and the next try
    /// finishes it.
    #[cfg(unix)]
    #[test]
    fn a_removal_that_cannot_finish_does_not_begin() {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = |dir: &Path, mode| {
            fs::set_permissions(dir, fs::Permissions::from_mode(mode)).unwrap();
        };
        for dir in [
            "menu",
            "links",
            "zack",
            "zack/app",
            "zack/app/bin",
            "zack/app/share/deep/er",
        ] {
            let lab = Lab::new();
            lab.install("1").unwrap();
            for dir in ["menu", "links"] {
                fs::create_dir(lab.0.join(dir)).unwrap();
            }
            let entry = lab.0.join("menu/zack.desktop");
            show(&lab.root(), vec![(entry, b"1".to_vec())]).unwrap();
            let program = lab.root().join("bin/zack-app");
            assert!(link(&lab.root(), &lab.0.join("links/zack-app"), &program).unwrap());
            let before = lab.all();
            let at = lab.0.join(dir);
            mode(&at, 0o555);
            let why = remove(&lab.root()).unwrap_err();
            mode(&at, 0o755);
            assert!(why.starts_with(&*at.to_string_lossy()), "{dir}: {why}");
            assert_eq!(lab.all(), before, "{dir}");
            assert_eq!(remove(&lab.root()).unwrap(), Left::default(), "{dir}");
            assert_eq!(
                leaves(&lab.0),
                ["links", "menu"].map(PathBuf::from),
                "{dir}"
            );
        }
    }
    /// The same words in a link do not make it ours.
    #[cfg(unix)]
    #[test]
    fn a_link_that_was_there_before_stays() {
        let lab = Lab::new();
        let (at, to) = (lab.0.join("zack-app"), lab.root().join("bin/zack-app"));
        for before in [true, false] {
            if before {
                std::os::unix::fs::symlink(&to, &at).unwrap();
            }
            // Twice, like an installer that runs again.
            for version in ["1", "2"] {
                lab.install(version).unwrap();
                assert_eq!(link(&lab.root(), &at, &to).unwrap(), !before);
            }
            lab.update("3").unwrap();
            remove(&lab.root()).unwrap();
            assert_eq!(there(&at), before);
            let _ = fs::remove_file(&at);
        }
    }
}
