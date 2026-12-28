//! Old copies of Zack leave their place here. They are moved, never deleted: to the trash of the
//! system, where the person can take them back, or to a private folder where there is none.
use super::{Path, PathBuf, fs, io, is_there};
use std::{
    fmt::Write as _,
    io::Write as _,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
};

/// The trash that every Linux desktop shows, by the rules of freedesktop.org.
pub struct Desktop {
    root: PathBuf,
}
impl Desktop {
    /// `data`: the person's `XDG_DATA_HOME`. `None`: nobody ever looks into a trash here.
    pub fn of(data: &Path, screen: bool) -> Option<Self> {
        let root = data.join("Trash");
        (screen || root.is_dir()).then_some(Self { root })
    }
    /// `now` as `2026-12-28T14:00:00`, in the time of the person.
    pub fn take(&self, path: &Path, now: &str) -> io::Result<()> {
        let (files, info) = (self.root.join("files"), self.root.join("info"));
        for dir in [&files, &info] {
            let mut make = fs::DirBuilder::new();
            make.recursive(true).mode(0o700).create(dir)?;
        }
        let text = format!("[Trash Info]\nPath={}\nDeletionDate={now}\n", escaped(path));
        for name in names(path) {
            let note = info.join(format!("{name}.trashinfo"));
            let mut new = fs::OpenOptions::new();
            // Whoever makes the note has the name.
            let mut file = match new.write(true).create_new(true).mode(0o600).open(&note) {
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                file => file?,
            };
            let to = files.join(&name);
            if is_there(&to) {
                fs::remove_file(&note)?;
                continue;
            }
            let moved = file
                .write_all(text.as_bytes())
                .and_then(|()| fs::rename(path, &to));
            return moved.inspect_err(|_| drop(fs::remove_file(&note)));
        }
        Err(io::ErrorKind::AlreadyExists.into())
    }
}
/// Moves something into a private folder, under a name that is free there.
pub fn keep(path: &Path, dir: &Path) -> io::Result<()> {
    let free = names(path).map(|n| dir.join(n)).find(|to| !is_there(to));
    fs::rename(path, free.ok_or(io::ErrorKind::AlreadyExists)?)
}
/// `Zack.app`, `Zack.app.2` and so on.
fn names(path: &Path) -> impl Iterator<Item = String> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let name = name.into_owned();
    (1..1000).map(move |n| match n {
        1 => name.clone(),
        n => format!("{name}.{n}"),
    })
}
fn escaped(path: &Path) -> String {
    let mut out = String::new();
    for b in path.as_os_str().as_encoded_bytes() {
        match b {
            b'/' | b'-' | b'_' | b'.' | b'~' => out.push(char::from(*b)),
            b if b.is_ascii_alphanumeric() => out.push(char::from(*b)),
            b => drop(write!(out, "%{b:02X}")),
        }
    }
    out
}
