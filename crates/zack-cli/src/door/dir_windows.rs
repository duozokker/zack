//! Directory handles on Windows, with the same functions as `dir.rs`. Below a handle every step
//! goes through it, takes one name and follows no link. An access list for this user only stands
//! for the modes 0700 and 0600.
use crate::{
    error::{Context, Error, Result},
    os::{
        files::{self, Kind, Make, open_in, patiently},
        security::{self, Others},
    },
};
use std::{
    ffi::{OsStr, OsString},
    fs::{self, File, Metadata, OpenOptions},
    io::{self, Read, Write},
    os::windows::fs::OpenOptionsExt,
    path::{Component, Path, PathBuf},
    sync::Arc,
};
use zeroize::Zeroizing;

/// What a handle may be used for, as Windows names it.
mod may {
    pub const LIST: u32 = 1;
    pub const TRAVERSE: u32 = 0x20;
    pub const LOOK: u32 = 0x80;
    pub const DELETE: u32 = 0x1_0000;
    pub const READ_RIGHTS: u32 = 0x2_0000;
    pub const WRITE_RIGHTS: u32 = 0x4_0000;
    pub const READ: u32 = 0x12_0089;
    pub const WRITE: u32 = 0x12_0116;
    pub const APPEND: u32 = WRITE & !2;
    /// What every handle of a folder may.
    pub const FOLDER: u32 = LIST | TRAVERSE | LOOK | READ_RIGHTS;
    /// Opens a folder, and a link itself instead of what it leads to.
    pub const AS_FOLDER: u32 = 0x0200_0000 | 0x0020_0000;
}

/// How to open a file. Every variant refuses links.
#[derive(Clone, Copy)]
pub enum Access {
    Read,
    /// Creates the file when it is missing.
    Lock,
    /// Creates the file when it is missing.
    Append,
    /// The file must not exist yet.
    New,
}
impl Access {
    fn rights(self) -> (u32, Make) {
        match self {
            Self::Read => (may::READ, Make::No),
            Self::Lock => (may::READ | may::WRITE, Make::IfMissing),
            Self::Append => (may::APPEND | may::READ_RIGHTS, Make::IfMissing),
            Self::New => (may::WRITE, Make::New),
        }
    }
}
/// The access lists of this system say who is who, so there is nothing to read beforehand.
#[derive(Default)]
pub struct Accounts;
impl Accounts {
    pub fn here() -> Self {
        Self
    }
}

#[derive(Clone)]
pub struct Dir {
    handle: Arc<File>,
    /// Where the directory was opened. For messages, child processes and pipes.
    path: PathBuf,
}
impl Dir {
    /// The caller answers for the path up to its last component, which must not be a link.
    pub fn open(path: &Path) -> Result<Self> {
        let handle = OpenOptions::new()
            .access_mode(may::FOLDER)
            .custom_flags(may::AS_FOLDER)
            .open(path)
            .at(path.display())?;
        check_type(path, &handle.metadata().at(path.display())?, true)?;
        Ok(Self {
            handle: Arc::new(handle),
            path: path.into(),
        })
    }
    /// Walks from the root of the disk to `path` and checks each directory and link on the way
    /// through its own handle. Missing directories are created after everything above passed.
    pub fn trusted(path: &Path) -> Result<Self> {
        Self::walk(path, Below::Profile)
    }
    /// The same walk. No folder of a home is open to a group here, so none has to be closed.
    pub fn trusted_at_home(
        path: &Path,
        _home: &Path,
        _accounts: &Accounts,
        _close: bool,
    ) -> Result<(Self, Vec<PathBuf>)> {
        Ok((Self::trusted(path)?, vec![]))
    }
    /// The same walk for the directory of an export, which refuses every link. Who else may write
    /// there is not asked: that is everybody in each folder that somebody makes beside `Users`.
    pub fn export_root(path: &Path) -> Result<Self> {
        let full = std::path::absolute(path).at(path.display())?;
        Self::walk(&full, Below::Export)
    }
    /// `path` is absolute.
    fn walk(path: &Path, below: Below) -> Result<Self> {
        let root = |path: &Path| -> Result<Self> {
            let parts = path.components();
            let top: PathBuf = parts
                .take_while(|c| matches!(c, Component::Prefix(_) | Component::RootDir))
                .collect();
            if !top.has_root() || !top.is_absolute() {
                return Err(Error::invalid(format!(
                    "{} is not a whole path.",
                    path.display()
                )));
            }
            Self::open(&top)
        };
        let parts = |path: &Path| -> Vec<OsString> {
            path.components()
                .rev()
                .filter(|c| matches!(c, Component::Normal(_) | Component::ParentDir))
                .map(|c| c.as_os_str().to_owned())
                .collect()
        };
        let mut here = root(path)?;
        below.directory(&here)?;
        let mut rest = parts(path);
        let mut links = 0;
        while let Some(part) = rest.pop() {
            if part == ".." {
                // Only the target of a link still has one. Its parent was checked on the way.
                let above = here.path.parent().unwrap_or(&here.path).to_owned();
                rest.extend(parts(&above));
                here = root(&above)?;
                continue;
            }
            let full = here.path.join(&part);
            let open = || open_in(&here.handle, &part, may::FOLDER, Make::No, Kind::Any, false);
            let handle = match open() {
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    here.make(&part, below == Below::Profile)?;
                    open()
                }
                handle => handle,
            }
            .at(full.display())?;
            let meta = handle.metadata().at(full.display())?;
            if meta.is_symlink() && below != Below::Export {
                below.owner(&handle, &full)?;
                links += 1;
                if links > 40 {
                    return Err(Error::invalid(format!(
                        "{} has too many symbolic links.",
                        path.display()
                    )));
                }
                let target = fs::read_link(&full).at(full.display())?;
                if target.has_root() {
                    // One without a disk stays on this one.
                    here = root(&here.path.join(&target))?;
                    below.directory(&here)?;
                }
                rest.extend(parts(&target));
                continue;
            }
            check_type(&full, &meta, true)?;
            here = Self {
                handle: Arc::new(handle),
                path: full,
            };
            below.directory(&here)?;
        }
        Ok(here)
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
    /// Keeps the spelling the user chose in messages and in the environment of children.
    pub fn shown_as(self, path: PathBuf) -> Self {
        Self { path, ..self }
    }

    /// Describes the entry itself, not what a link there points to.
    pub fn entry(&self, name: impl AsRef<OsStr>) -> io::Result<Metadata> {
        self.look_at(name.as_ref())?.metadata()
    }
    fn look_at(&self, name: &OsStr) -> io::Result<File> {
        open_in(&self.handle, name, may::LOOK, Make::No, Kind::Any, false)
    }
    /// Whether the entry still is the open file or directory.
    pub fn holds(&self, name: impl AsRef<OsStr>, file: &File) -> bool {
        let entry = self.look_at(name.as_ref());
        match (
            entry.and_then(|e| files::identity(&e)),
            files::identity(file),
        ) {
            (Ok(a), Ok(b)) => a == b,
            _ => false,
        }
    }
    pub fn holds_dir(&self, name: impl AsRef<OsStr>, dir: &Dir) -> bool {
        self.holds(name, &dir.handle)
    }
    /// Names the entry when it has the wrong type. The system error alone would not.
    fn explain(&self, name: &OsStr, error: io::Error, dir: bool) -> Error {
        let path = self.path.join(name);
        match self.entry(name) {
            Ok(meta) => check_type(&path, &meta, dir).err(),
            Err(_) => None,
        }
        .unwrap_or_else(|| Error::Io {
            what: path.display().to_string(),
            source: error,
        })
    }

    fn make(&self, name: &OsStr, private: bool) -> Result<()> {
        let new = (Make::New, Kind::Folder);
        match open_in(&self.handle, name, may::LOOK, new.0, new.1, private) {
            // Whoever was faster is checked when the directory is opened.
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(()),
            made => made.map(drop).at(self.path.join(name).display()),
        }
    }
    fn folder(&self, name: &OsStr, more: u32) -> Result<Self> {
        let path = self.path.join(name);
        let access = may::FOLDER | more;
        let handle = open_in(&self.handle, name, access, Make::No, Kind::Folder, false)
            .map_err(|e| self.explain(name, e, true))?;
        // Opened like this, a link to a folder is one itself.
        check_type(&path, &handle.metadata().at(path.display())?, true)?;
        Ok(Self {
            handle: Arc::new(handle),
            path,
        })
    }
    /// An existing directory that is not a link.
    pub fn child(&self, name: impl AsRef<OsStr>) -> Result<Self> {
        self.folder(name.as_ref(), 0)
    }
    /// A mode without rights for others makes a private one.
    pub fn child_or_new(&self, name: impl AsRef<OsStr>, mode: u32) -> Result<Self> {
        let name = name.as_ref();
        match self.child(name) {
            Err(e) if e.is_not_found() => {
                self.make(name, is_private(mode))?;
                self.child(name)
            }
            child => child,
        }
    }
    /// An existing directory of this user.
    pub fn own_child(&self, name: impl AsRef<OsStr>) -> Result<Self> {
        let child = self.child(name)?;
        child.others()?;
        Ok(child)
    }
    /// A directory that only this user can open, created or repaired as needed.
    pub fn private_child(&self, name: impl AsRef<OsStr>) -> Result<Self> {
        let name = name.as_ref();
        let child = self.child_or_new(name, 0o700)?;
        if child.others()?.any {
            let again = self.folder(name, may::WRITE_RIGHTS)?;
            security::make_private(&again.handle).at(child.path.display())?;
        }
        Ok(child)
    }
    fn others(&self) -> Result<Others> {
        others(&self.path, &self.handle)
    }

    /// A regular file that only this user can open.
    pub fn private_file(&self, name: impl AsRef<OsStr>, access: Access) -> Result<File> {
        let name = name.as_ref();
        let path = self.path.join(name);
        let (rights, make) = access.rights();
        let file = open_in(&self.handle, name, rights, make, Kind::File, true)
            .map_err(|e| self.explain(name, e, false))?;
        check_type(&path, &file.metadata().at(path.display())?, false)?;
        if others(&path, &file)?.any {
            return Err(Error::invalid(format!(
                "{} is open to others. Run: icacls \"{}\" /reset",
                path.display(),
                path.display()
            )));
        }
        Ok(file)
    }
    pub fn read_private(&self, name: impl AsRef<OsStr>) -> Result<Zeroizing<Vec<u8>>> {
        let name = name.as_ref();
        let mut file = self.private_file(name, Access::Read)?;
        let what = self.path.join(name);
        let len = file.metadata().at(what.display())?.len();
        let mut bytes = Zeroizing::new(Vec::with_capacity(len as usize + 1));
        file.read_to_end(&mut bytes).at(what.display())?;
        Ok(bytes)
    }
    /// A mode without rights for others makes a private file. Every other one has the rights that
    /// its folder gives.
    pub fn create_new(&self, name: impl AsRef<OsStr>, bytes: &[u8], mode: u32) -> Result<()> {
        self.create(name.as_ref(), bytes, mode, 0).map(drop)
    }
    fn create(&self, name: &OsStr, bytes: &[u8], mode: u32, more: u32) -> Result<File> {
        let what = self.path.join(name);
        let (rights, make) = Access::New.rights();
        let private = is_private(mode);
        let file = open_in(&self.handle, name, rights | more, make, Kind::File, private);
        let mut file = file.at(what.display())?;
        file.write_all(bytes).at(what.display())?;
        file.sync_all().at(what.display())?;
        Ok(file)
    }
    /// Copies bytes to a new private file of this name, or of the next free one. Whatever has a
    /// name already stays, also with the same bytes. `ready` hears the name before the file is
    /// there. Returns it once the copy was read back.
    pub fn keep(
        &self,
        name: &str,
        bytes: &[u8],
        ready: impl Fn(&str) -> Result<()>,
    ) -> Result<String> {
        let mut free = name.to_owned();
        for n in 2.. {
            if self.entry(&free).is_err() {
                ready(&free)?;
                match self.create_new(&free, bytes, 0o600) {
                    Ok(()) => break,
                    Err(e) if e.is_taken() => {}
                    Err(e) => {
                        // Whatever has this name now is the unfinished copy.
                        let _ = self.remove(&free);
                        return Err(e);
                    }
                }
            }
            free = format!("{name}.{n}");
        }
        if *self.read_private(&free)? != bytes {
            return Err(Error::invalid("The copy could not be read back."));
        }
        Ok(free)
    }
    /// Refuses to put a file in place of a link or a directory.
    pub fn check_replaceable(&self, name: impl AsRef<OsStr>) -> Result<()> {
        let path = self.path.join(name.as_ref());
        match self.entry(name) {
            Ok(meta) => check_type(&path, &meta, false),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e).at(path.display()),
        }
    }
    /// `check` runs after the sibling `temp` is durable, right before the rename. A file that is
    /// not private takes the access list of the one that it replaces.
    pub(super) fn replace_through(
        &self,
        temp: &OsStr,
        name: &OsStr,
        bytes: &[u8],
        mode: u32,
        check: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        let at = self.path.join(name);
        let more = may::DELETE | may::READ_RIGHTS | may::WRITE_RIGHTS;
        let result = self.create(temp, bytes, mode, more).and_then(|file| {
            let old = open_in(
                &self.handle,
                name,
                may::READ_RIGHTS,
                Make::No,
                Kind::File,
                false,
            );
            if let (false, Ok(old)) = (is_private(mode), old) {
                security::like(&file, &old).at(at.display())?;
            }
            check()?;
            patiently(|| files::rename(&file, name)).at(at.display())
        });
        if result.is_err() {
            let _ = self.remove(temp);
        }
        result
    }
    /// For `door::own` and `door::export`. Everything else on this computer goes through `door::put`.
    pub(super) fn replace(
        &self,
        name: impl AsRef<OsStr>,
        bytes: &[u8],
        mode: u32,
        check: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        let (name, unique) = (name.as_ref(), uuid::Uuid::new_v4().simple());
        let temp = OsString::from(format!(".{}.{unique}.tmp", name.display()));
        self.replace_through(&temp, name, bytes, mode, check)
    }
    pub(super) fn rename(&self, from: &OsStr, to: &OsStr) -> io::Result<()> {
        patiently(|| {
            let access = may::DELETE | may::LOOK;
            let file = open_in(&self.handle, from, access, Make::No, Kind::Any, false)?;
            files::rename(&file, to)
        })
    }
    fn unlink(&self, name: &OsStr, folder: bool) -> io::Result<()> {
        patiently(|| {
            let access = may::DELETE | may::LOOK;
            let file = open_in(&self.handle, name, access, Make::No, Kind::Any, false)?;
            if file.metadata()?.is_dir() != folder {
                return Err(match folder {
                    true => io::ErrorKind::NotADirectory.into(),
                    false => io::ErrorKind::IsADirectory.into(),
                });
            }
            files::remove(&file)
        })
    }
    /// Removes a file or a link.
    pub(super) fn remove(&self, name: impl AsRef<OsStr>) -> io::Result<()> {
        self.unlink(name.as_ref(), false)
    }
    /// Removes a directory with everything in it. Links inside go, their targets stay.
    pub(super) fn remove_tree(&self, name: impl AsRef<OsStr>) -> Result<()> {
        let name = name.as_ref();
        let child = self.child(name)?;
        for inner in child.names()? {
            let what = child.path.join(&inner);
            if child.entry(&inner).at(what.display())?.is_dir() {
                child.remove_tree(&inner)?;
            } else {
                child.remove(&inner).at(what.display())?;
            }
        }
        self.unlink(name, true).at(child.path.display())
    }
    /// Names to try. std lists by path only, so after a swap they can be those of another
    /// directory. Whatever happens to them still goes through this handle.
    pub fn names(&self) -> Result<Vec<OsString>> {
        fs::read_dir(&self.path)
            .and_then(|entries| entries.map(|e| Ok(e?.file_name())).collect())
            .at(self.path.display())
    }
}

fn is_private(mode: u32) -> bool {
    mode & 0o077 == 0
}
fn check_type(path: &Path, meta: &Metadata, dir: bool) -> Result<()> {
    let path = path.display();
    if meta.is_symlink() {
        return Err(Error::invalid(format!(
            "{path} is a symbolic link. Zack does not follow links here."
        )));
    }
    match dir {
        true if !meta.is_dir() => Err(Error::invalid(format!("{path} is not a directory."))),
        false if !meta.is_file() => Err(Error::invalid(format!("{path} is not a regular file."))),
        _ => Ok(()),
    }
}
/// What others may do with a thing that has to be this user's.
fn others(path: &Path, file: &File) -> Result<Others> {
    let others = Others::of(file).at(path.display())?;
    match others.own {
        false => Ok(others),
        true => Err(Error::invalid(format!(
            "{} belongs to another account.",
            path.display()
        ))),
    }
}

/// What the checked directories lead to.
#[derive(Clone, Copy, PartialEq)]
enum Below {
    Profile,
    Export,
}
impl Below {
    fn owner(self, file: &File, path: &Path) -> Result<Others> {
        let others = Others::of(file).at(path.display())?;
        match others.own && self == Self::Profile {
            false => Ok(others),
            true => Err(Error::invalid(format!(
                "{} belongs to another account, which could replace the Zack profile below it. Set ZACK_HOME to a directory of your own.",
                path.display()
            ))),
        }
    }
    /// Whoever may delete what is in a directory can replace the Zack profile.
    fn directory(self, dir: &Dir) -> Result<()> {
        if self == Self::Export {
            return Ok(());
        }
        match self.owner(&dir.handle, &dir.path)?.replace {
            false => Ok(()),
            true => Err(Error::invalid(format!(
                "Other accounts can replace the Zack profile below {}. Set ZACK_HOME to a directory of your own.",
                dir.path.display()
            ))),
        }
    }
}
