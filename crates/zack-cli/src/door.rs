//! The one door. Nothing outside of this file removes, renames or replaces a file of this
//! computer. `clippy.toml` forbids the calls of the standard library, and those of `dir.rs` are
//! private to this module. There are three ways in:
//!
//! 1. Files among those of other tools. `take` removes a thing that still is what the receipt says,
//!    `shift` renames one, `put` replaces a file, and `edit_file` changes one of another tool: read,
//!    check strictly, change, check again, write. A file that its own tool could not read is never
//!    touched, and neither is a link: the file behind it changes in its own folder.
//! 2. `own`: the state in Zack's private folder, which it rewrites all the time.
//! 3. `export`: the files of `zack skill export`, in the folder that the person names.
#![allow(clippy::disallowed_methods)]
use crate::{
    adapters::Outcome,
    document,
    error::{Context, Error, Result},
    os,
    receipt::{Receipt, digest},
};
use dir::Dir;
use serde_json::{Value, json};
use std::{
    borrow::Cow,
    collections::BTreeMap,
    ffi::OsStr,
    fs, io,
    path::{Path, PathBuf},
};

#[cfg_attr(windows, path = "door/dir_windows.rs")]
pub mod dir;

/// Files that only Zack has, below its private folder.
pub mod own {
    use super::{Dir, OsStr, Result, io};
    /// Replaces a file in one step, but no link and no folder.
    pub fn write(dir: &Dir, name: &str, bytes: &[u8]) -> Result<()> {
        dir.replace(name, bytes, 0o600, || dir.check_replaceable(name))
    }
    pub fn remove(dir: &Dir, name: impl AsRef<OsStr>) -> io::Result<()> {
        dir.remove(name)
    }
    /// Only the name changes, so there is no moment without the file, and nothing to wait for.
    pub fn rename(dir: &Dir, from: &str, to: &str) -> io::Result<()> {
        dir.rename(from.as_ref(), to.as_ref())
    }
    /// The state of a connection that is over.
    pub fn remove_tree(dir: &Dir, name: impl AsRef<OsStr>) -> Result<()> {
        dir.remove_tree(name)
    }
}
/// Writes one file of `zack skill export`, over an earlier one but over no link and no folder.
pub fn export(dir: &Dir, name: &str, bytes: &[u8]) -> Result<()> {
    dir.replace(name, bytes, 0o644, || dir.check_replaceable(name))
}

/// What has to be true of a thing right before it goes.
pub enum Ours<'a> {
    /// A plain file with these bytes.
    File(&'a dyn Fn(&[u8]) -> bool),
    /// A link to this place.
    Link(&'a Path),
    Socket,
    /// A folder with nothing in it.
    Empty,
    /// A folder with everything in it. Only for one that `shift` looked at when it got this name.
    Tree,
}
/// Removes something. `false`: it is not what it should be, so it is still there.
pub fn take(path: &Path, ours: Ours) -> io::Result<bool> {
    let meta = match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(true),
        meta => meta?,
    };
    let kind = meta.file_type();
    // Nobody on Windows can read what is locked, and Zack locks files with nothing in them.
    let read = || match cfg!(windows) && meta.len() == 0 {
        true => Ok(vec![]),
        false => fs::read(path),
    };
    match ours {
        Ours::File(is) if kind.is_file() && is(&read()?) => fs::remove_file(path)?,
        Ours::Link(to) if kind.is_symlink() && fs::read_link(path)? == to => fs::remove_file(path)?,
        Ours::Socket if os::is_socket(kind) => fs::remove_file(path)?,
        Ours::Tree if kind.is_dir() => {
            // Or everything in it would be gone before the folder itself cannot go.
            if !path.parent().is_some_and(writable) {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            fs::remove_dir_all(path)?;
        }
        Ours::Empty if kind.is_dir() => {
            if fs::read_dir(path)?.next().is_some() {
                return Ok(false);
            }
            fs::remove_dir(path)?;
        }
        _ => return Ok(false),
    }
    Ok(true)
}
/// Whether entries of this folder can come and go.
pub fn writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".zack-{}", uuid::Uuid::new_v4().simple()));
    fs::create_dir(&probe).is_ok() && fs::remove_dir(&probe).is_ok()
}
/// Gives a folder another name that is free. `false`: its `tree_digest` is not one of ours, so it is
/// still there.
pub fn shift(from: &Path, to: &Path, ours: &dyn Fn(&str) -> bool) -> io::Result<bool> {
    match fs::symlink_metadata(to) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
        Ok(_) => return Err(io::ErrorKind::AlreadyExists.into()),
    }
    if !fs::symlink_metadata(from)?.is_dir() || !ours(&tree_digest(from)?) {
        return Ok(false);
    }
    fs::rename(from, to).map(|()| true)
}
/// Puts a file in its place in one step. `check` looks right before that whether it still may. The
/// directory may be reached through links. From then on its handle counts. A link in the place
/// itself stays, unless it is one of Zack's.
pub fn put(
    receipt: &Receipt,
    path: &Path,
    bytes: &[u8],
    mode: u32,
    check: impl FnOnce() -> Result<()>,
) -> Result<()> {
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(Error::invalid(format!("{} is no file.", path.display())));
    };
    let dir = Dir::open(&os::canonicalize(dir).at(dir.display())?)?;
    let unique = format!(".{}.{}.tmp", name.display(), uuid::Uuid::new_v4().simple());
    // Whoever is stopped before the last step leaves this one behind.
    let unfinished = dir.path().join(&unique);
    receipt.note(|list| list.unfinished.insert(unfinished.clone()))?;
    let done = dir.replace_through(unique.as_ref(), name, bytes, mode, || {
        check()?;
        let link = dir.entry(name).is_ok_and(|now| now.is_symlink());
        if link && !receipt.list().links.contains_key(path) {
            return Err(Error::invalid(format!("{} is a link now", path.display())));
        }
        Ok(())
    });
    if fs::symlink_metadata(&unfinished).is_err() {
        receipt.note(|list| list.unfinished.remove(&unfinished))?;
    }
    done
}
/// Every name, kind, link target and byte below a folder in one word.
pub fn tree_digest(root: &Path) -> io::Result<String> {
    let mut found = BTreeMap::new();
    let mut open = vec![PathBuf::new()];
    while let Some(dir) = open.pop() {
        for entry in fs::read_dir(root.join(&dir))? {
            let entry = entry?;
            let (name, path) = (dir.join(entry.file_name()), entry.path());
            let kind = entry.file_type()?;
            let what = if kind.is_dir() {
                open.push(name.clone());
                "folder".into()
            } else if kind.is_symlink() {
                format!("link {:?}", fs::read_link(path)?)
            } else if kind.is_file() {
                digest(&fs::read(path)?)
            } else {
                "other".into()
            };
            found.insert(name, what);
        }
    }
    Ok(digest(format!("{found:?}").as_bytes()))
}

/// How the tool reads its file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    Json,
    /// With comments and trailing commas.
    Jsonc,
    Toml,
    Yaml,
    /// Instructions for a model.
    Text,
}
impl Form {
    pub fn read(self, text: &str) -> Result<Value, String> {
        match self {
            Self::Json => document::strict_json(text),
            Self::Jsonc => document::json(text),
            Self::Toml => document::toml(text),
            Self::Yaml => document::yaml(text),
            Self::Text => Ok(Value::Null),
        }
    }
}
pub enum Edit {
    Write(String, Outcome),
    Collision(String),
}
/// What may differ after an edit, and what has to be on the disk before one.
pub struct Rules<'a> {
    pub form: Form,
    /// Takes out what the edit may change. The rest has to stay equal.
    pub without: &'a dyn Fn(&mut Value),
    /// Gets the file as it is, right before the change.
    pub ready: &'a dyn Fn(Option<&str>) -> Result<()>,
}

/// A file by its name, and where it is behind all links.
pub struct Spot {
    name: PathBuf,
    place: PathBuf,
}
impl Spot {
    pub fn of(name: &Path) -> Result<Self> {
        let place = match (os::canonicalize(name), name.parent(), name.file_name()) {
            (Ok(place), ..) => place,
            (Err(e), ..) if name.is_symlink() => {
                return Err(Error::invalid(match e.kind() {
                    io::ErrorKind::NotFound => "it is a link to a file that is missing".into(),
                    _ => format!("it is a link that leads nowhere: {e}"),
                }));
            }
            (Err(e), Some(dir), Some(file)) if e.kind() == io::ErrorKind::NotFound => {
                // For one that is not there yet its folder counts.
                os::canonicalize(dir).map_or_else(|_| name.into(), |dir| dir.join(file))
            }
            (Err(e), ..) => return Err(e).at("cannot read"),
        };
        Ok(Self {
            name: name.into(),
            place,
        })
    }
    /// The file itself, which is no link.
    pub fn place(&self) -> &Path {
        &self.place
    }
    fn is_still_there(&self) -> bool {
        Self::of(&self.name).is_ok_and(|now| now.place == self.place)
    }
}
/// Whether something has this name, also a link that leads nowhere.
pub fn is_there(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}
/// What the file of another tool says, read like `edit_file` reads it. `None`: nobody can tell.
pub fn look(path: &Path, form: Form) -> Option<Value> {
    let text = fs::read_to_string(path).ok()?;
    let (_, _, plain) = plain(&text);
    // Many a tool reads comments although its own documents say nothing about them.
    let read = form.read(&plain);
    read.or_else(|e| match form {
        Form::Json => Form::Jsonc.read(&plain),
        _ => Err(e),
    })
    .ok()
}
/// The byte order mark, whether the lines end like on Windows, and the text without both.
fn plain(text: &str) -> (&str, bool, Cow<'_, str>) {
    let (mark, text) = text.split_at(if text.starts_with(MARK) {
        MARK.len()
    } else {
        0
    });
    let windows = text.contains('\n') && !text.replace("\r\n", "").contains('\n');
    let plain = match windows {
        true => Cow::Owned(text.replace("\r\n", "\n")),
        false => Cow::Borrowed(text),
    };
    (mark, windows, plain)
}
fn read_text(path: &Path) -> Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e).at("cannot read"),
    }
}
/// A file that its owner protected, or a link whose file is missing, is not ours to replace.
pub fn may_replace(path: &Path) -> Result<()> {
    let link = fs::symlink_metadata(path).is_ok_and(|m| m.is_symlink());
    match fs::metadata(path) {
        Err(_) if link => Err(Error::invalid("it is a link to a file that is missing")),
        Err(_) => Ok(()),
        Ok(meta) => {
            let refused = |e: io::Error| {
                use io::ErrorKind::{PermissionDenied, ReadOnlyFilesystem};
                matches!(e.kind(), PermissionDenied | ReadOnlyFilesystem)
            };
            // Opening changes nothing. It also sees other owners and access lists.
            let opened = fs::OpenOptions::new().write(true).open(path);
            if meta.permissions().readonly() || opened.err().is_some_and(refused) {
                return Err(Error::invalid("the file is read-only"));
            }
            Ok(())
        }
    }
}
/// Edits the file behind all links, in its own folder. The links stay as they are, and when one of
/// them leads somewhere else before the end, nothing is written. `edit` gets the text with
/// plain line feeds and no byte order mark, and what it says. A file that has the mark or Windows
/// line endings keeps them.
pub fn edit_file(
    receipt: &Receipt,
    spot: &Spot,
    rules: &Rules,
    edit: impl Fn(&str, &Value) -> Result<Edit, String>,
) -> Result<Outcome> {
    let others = |mut data: Value| {
        (rules.without)(&mut data);
        // An empty document says as much as none.
        if data == json!({}) { Value::Null } else { data }
    };
    let changing = || Error::invalid("the client keeps changing this file. Try again");
    let path = spot.place();
    for _ in 0..3 {
        let before = read_text(path)?;
        let text = before.as_deref().unwrap_or_default();
        let (mark, windows, plain) = plain(text);
        let data = rules.form.read(&plain).map_err(Error::Invalid)?;
        let (after, outcome) = match edit(&plain, &data).map_err(Error::Invalid)? {
            Edit::Collision(what) => return Ok(Outcome::Collision(what)),
            Edit::Write(after, _) if after == plain => return Ok(Outcome::Unchanged),
            Edit::Write(after, outcome) => (after, outcome),
        };
        let now = rules.form.read(&after);
        if now.is_ok_and(|now| others(data) == others(now)) {
            // Only what the edit is for has changed.
        } else {
            return Err(Error::invalid(
                "the file is written in a way that Zack cannot edit safely",
            ));
        }
        may_replace(path)?;
        let mode = match fs::metadata(path) {
            Ok(meta) => os::mode(&meta) & 0o777,
            Err(_) => 0o600,
        };
        (rules.ready)(before.as_deref())?;
        let after = match windows {
            true => after.replace('\n', "\r\n"),
            false => after,
        };
        let after = [mark, &after].concat();
        let mut raced = false;
        let written = put(receipt, path, after.as_bytes(), mode, || {
            if !spot.is_still_there() {
                return Err(Error::invalid("the file is somewhere else now. Try again"));
            }
            raced = read_text(path)? != before;
            if raced { Err(changing()) } else { Ok(()) }
        });
        if !raced {
            return written.map(|()| outcome);
        }
    }
    Err(changing())
}
const MARK: &str = "\u{feff}";
