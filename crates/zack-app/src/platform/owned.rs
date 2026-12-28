//! What Zack put on this device, by path and digest: the receipt. Zack writes, replaces and removes
//! what is on it and nothing else. It never moves, copies or saves what is not its own, so there is
//! nothing to get wrong about it.
//!
//! An update replaces a whole folder, and the updater deletes the old one with everything in it. So
//! only a copy that is exactly what was installed is updated by itself. Any other one gets the
//! download offered. An installer works file by file and leaves the rest alone.
use crate::store::hex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// The receipt, at the top of the installed folder.
pub use zack_proto::place::APP_LIST as RECORD;
/// Rune's own note next to it. It is on the receipt like every other file.
pub const NOTE: &str = "install.json";

/// Path below the folder, always with `/`, and the SHA-256 of what Zack wrote.
type Files = BTreeMap<String, String>;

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
    /// Files elsewhere: the desktop entry, the icons.
    #[serde(default)]
    pub outside: BTreeMap<PathBuf, String>,
    /// The folders that were not there before those files.
    #[serde(default)]
    folders: BTreeSet<PathBuf>,
    /// The version that wrote them.
    #[serde(default)]
    shown: String,
    /// The folder around this one is Zack's as well.
    #[serde(default)]
    around: bool,
    /// Empty files in it for the updater's locks.
    #[serde(default)]
    locks: Vec<PathBuf>,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Step {
    /// What a file is called until it is complete.
    part: String,
    files: Files,
}
/// A file of a package: where it goes, what is in it, whether it is a program.
pub type File = (String, Vec<u8>, bool);

fn digest(path: &Path) -> io::Result<String> {
    Ok(hex(fs::read(path)?))
}
/// A plain file that still holds exactly these bytes.
fn is(path: &Path, sum: &str) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_file()) && digest(path).is_ok_and(|d| d == sum)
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
    let done = done.and_then(|()| patiently(|| fs::rename(part, path)));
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
    /// The files elsewhere are from another version.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub fn stale(&self) -> bool {
        self.shown != self.version
    }
    fn write(&self, root: &Path) -> io::Result<()> {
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

/// One program at a time changes a folder. On Linux that is a lock on the folder around it, so no
/// file is needed. Also says whether it made that folder.
pub fn lock(root: &Path) -> io::Result<(fs::File, bool)> {
    let dir = root.parent().ok_or_else(|| io::Error::other("no folder"))?;
    let made = !there(dir);
    fs::create_dir_all(dir)?;
    let file = if cfg!(windows) {
        let mut how = fs::File::options();
        // Whatever has that name already is not emptied.
        how.write(true).create(true).truncate(false);
        how.open(dir.join(".zack.lock"))?
    } else {
        fs::File::open(dir)?
    };
    file.try_lock()
        .map_err(|_| io::Error::other("Zack is being installed or removed already"))?;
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

/// Removes our files and the folders that leaves empty.
fn take_apart(root: &Path, files: &Files) -> io::Result<()> {
    for (name, sum) in files {
        if let Some(path) = at(root, name).filter(|path| is(path, sum)) {
            patiently(|| fs::remove_file(&path))?;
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
fn drop_part(root: &Path, r: &Record) {
    if let Some(step) = &r.step {
        let _ = fs::remove_file(root.join(&step.part));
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
        drop_part(root, old);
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
    r.files.clear();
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

/// Removes a folder of ours that holds nothing any more, or only what the desktop knew about our
/// files.
fn take_folder(dir: &Path) {
    let all = fs::read_dir(dir).and_then(Iterator::collect::<io::Result<Vec<_>>>);
    let Ok(all) = all else { return };
    let cache = |e: &fs::DirEntry| {
        let name = e.file_name();
        CACHES.iter().any(|c| name == *c) && e.file_type().is_ok_and(|t| t.is_file())
    };
    if is_dir(dir) && all.iter().all(cache) {
        for e in all {
            let _ = fs::remove_file(e.path());
        }
        let _ = fs::remove_dir(dir);
    }
}
/// Removes the installation and nothing else. Returns what stays in the folder.
pub fn remove(root: &Path) -> Result<Vec<PathBuf>, String> {
    let mut r = Record::of(root).ok_or_else(|| {
        format!(
            "{} is not an installation of Zack. Nothing was changed.",
            root.display()
        )
    })?;
    for (path, sum) in std::mem::take(&mut r.outside) {
        if is(&path, &sum) {
            let _ = fs::remove_file(path);
        }
    }
    // The longer path is the deeper one.
    for dir in std::mem::take(&mut r.folders).iter().rev() {
        take_folder(dir);
    }
    for lock in std::mem::take(&mut r.locks) {
        if is(&lock, &hex("")) {
            let _ = fs::remove_file(lock);
        }
    }
    drop_part(root, &r);
    let known = r.known(root);
    take_apart(root, &known).map_err(|_| format!("{} is still in use", root.display()))?;
    let mut left = leaves(root);
    left.retain(|rel| rel != Path::new(RECORD));
    if left.is_empty() {
        let gone = patiently(|| fs::remove_file(root.join(RECORD)));
        gone.and_then(|()| patiently(|| fs::remove_dir(root)))
            .map_err(|e| format!("{} could not be removed: {e}", root.display()))?;
        // It goes too if nothing else is in it.
        if let Some(dir) = root.parent().filter(|_| r.around) {
            let _ = fs::remove_dir(dir);
        }
    } else {
        // Still ours to install into, with nothing left to remove.
        r.files.clear();
        r.shown.clear();
        r.step = None;
        r.write(root).map_err(|e| e.to_string())?;
    }
    Ok(left)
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
    let want: Vec<_> = want.into_iter().filter(|(path, _)| mine(path)).collect();
    let new: BTreeMap<_, _> = want
        .iter()
        .map(|(path, bytes)| (path.clone(), hex(bytes)))
        .collect();
    for (path, sum) in was.iter().filter(|(path, _)| !new.contains_key(*path)) {
        if is(path, sum) {
            let _ = fs::remove_file(path);
        }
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
        assert_eq!(remove(&lab.root()).unwrap(), Vec::<PathBuf>::new());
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
        assert_eq!(remove(&lab.root()).unwrap(), [Path::new("notes.txt")]);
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
}
