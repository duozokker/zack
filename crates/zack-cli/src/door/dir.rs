//! Directory handles. Below a handle every step goes through its descriptor, takes one name
//! and follows no link. A path that changes meanwhile cannot move a read or write elsewhere.
use crate::error::{Context, Error, Result};
use std::{
    cell::RefCell,
    ffi::{CStr, CString, OsStr, OsString, c_int, c_uint},
    fs::{self, File, Metadata, OpenOptions, Permissions},
    io::{self, Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{
            ffi::{OsStrExt, OsStringExt},
            fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
        },
    },
    path::{Component, Path, PathBuf},
    sync::Arc,
};
use zeroize::Zeroizing;

/// The descriptor calls std does not offer. Values as in the libc crate.
mod sys {
    use std::ffi::{c_char, c_int};

    #[cfg(any(target_os = "linux", target_os = "android"))]
    mod os {
        use std::ffi::c_int;
        #[cfg(not(any(
            target_arch = "x86",
            target_arch = "x86_64",
            target_arch = "riscv64",
            target_arch = "loongarch64",
            target_arch = "s390x",
            target_arch = "aarch64",
            target_arch = "arm",
            target_arch = "powerpc",
            target_arch = "powerpc64"
        )))]
        compile_error!("zack-cli does not know the open flags of this architecture");
        const SWAPPED: bool = cfg!(any(
            target_arch = "aarch64",
            target_arch = "arm",
            target_arch = "powerpc",
            target_arch = "powerpc64"
        ));
        pub type Mode = u32;
        pub const O_APPEND: c_int = 0x400;
        pub const O_CREAT: c_int = 0x40;
        pub const O_EXCL: c_int = 0x80;
        pub const O_NONBLOCK: c_int = 0x800;
        pub const O_CLOEXEC: c_int = 0x8_0000;
        pub const O_DIRECTORY: c_int = if SWAPPED { 0x4000 } else { 0x1_0000 };
        pub const O_NOFOLLOW: c_int = if SWAPPED { 0x8000 } else { 0x2_0000 };
        /// Passes through a directory without the right to list it.
        pub const TRAVERSE: c_int = 0x20_0000 | O_DIRECTORY;
        /// Describes the entry itself, also when it is a link, without opening it.
        pub const DESCRIBE: c_int = 0x20_0000 | O_NOFOLLOW;
        pub const AT_REMOVEDIR: c_int = 0x200;
    }
    #[cfg(target_vendor = "apple")]
    mod os {
        use std::ffi::c_int;
        pub type Mode = u16;
        pub const O_APPEND: c_int = 0x8;
        pub const O_CREAT: c_int = 0x200;
        pub const O_EXCL: c_int = 0x800;
        pub const O_NONBLOCK: c_int = 0x4;
        pub const O_CLOEXEC: c_int = 0x100_0000;
        pub const O_DIRECTORY: c_int = 0x10_0000;
        pub const O_NOFOLLOW: c_int = 0x100;
        /// `O_SEARCH`
        pub const TRAVERSE: c_int = 0x4000_0000 | O_DIRECTORY;
        /// `O_SYMLINK`
        pub const DESCRIBE: c_int = 0x20_0000 | O_NONBLOCK;
        pub const AT_REMOVEDIR: c_int = 0x80;
    }
    #[cfg(not(any(target_os = "linux", target_os = "android", target_vendor = "apple")))]
    compile_error!("zack-cli knows the directory calls of Linux and macOS only");

    pub use os::*;
    pub const O_RDONLY: c_int = 0;
    pub const O_WRONLY: c_int = 1;
    pub const O_RDWR: c_int = 2;

    unsafe extern "C" {
        pub fn openat(dir: c_int, path: *const c_char, flags: c_int, ...) -> c_int;
        pub fn mkdirat(dir: c_int, path: *const c_char, mode: Mode) -> c_int;
        pub fn renameat(from: c_int, old: *const c_char, to: c_int, new: *const c_char) -> c_int;
        pub fn unlinkat(dir: c_int, path: *const c_char, flags: c_int) -> c_int;
        pub fn readlinkat(dir: c_int, path: *const c_char, to: *mut u8, size: usize) -> isize;
        pub safe fn geteuid() -> u32;
    }
}

pub fn effective_uid() -> u32 {
    sys::geteuid()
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
    fn flags(self) -> c_int {
        match self {
            Self::Read => sys::O_RDONLY,
            Self::Lock => sys::O_RDWR | sys::O_CREAT,
            Self::Append => sys::O_WRONLY | sys::O_APPEND | sys::O_CREAT,
            Self::New => sys::O_WRONLY | sys::O_CREAT | sys::O_EXCL,
        }
    }
}

/// One entry of a directory, never a path. This is what keeps every call inside its handle.
fn entry_name(name: &OsStr) -> io::Result<CString> {
    let bytes = name.as_bytes();
    if matches!(bytes, b"" | b"." | b"..") || bytes.contains(&b'/') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not the name of a directory entry",
        ));
    }
    Ok(CString::new(bytes)?)
}
fn done(result: c_int) -> io::Result<()> {
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[derive(Clone)]
pub struct Dir {
    handle: Arc<File>,
    /// Where the directory was opened. For messages, child processes and sockets.
    path: PathBuf,
}
impl Dir {
    /// The caller answers for the path up to its last component, which must not be a link.
    pub fn open(path: &Path) -> Result<Self> {
        let handle = OpenOptions::new()
            .read(true)
            .custom_flags(sys::O_DIRECTORY | sys::O_NOFOLLOW)
            .open(path)
            .at(path.display())?;
        Ok(Self {
            handle: Arc::new(handle),
            path: path.into(),
        })
    }
    /// Walks from the file system root to `path` and checks each directory and link on the way
    /// through its own handle. Missing directories are created after everything above passed.
    /// The result only serves to reach entries. It cannot be synced.
    pub fn trusted(path: &Path) -> Result<Self> {
        Self::walk(path, &Trust::new(Below::Profile))
    }
    /// The same walk for a person whose umask of 002 leaves folders writable for a group that
    /// only this person is in. The home folder is accepted like that. `close` is for
    /// `zack connect`: folders below the home, such as ~/.config, lose that right. Returns them.
    pub fn trusted_at_home(
        path: &Path,
        home: &Path,
        accounts: &Accounts,
        close: bool,
    ) -> Result<(Self, Vec<PathBuf>)> {
        let mut trust = Trust::new(Below::Profile);
        trust.alone = Some(Alone {
            home: fs::canonicalize(home).at(home.display())?,
            accounts,
            close,
            closed: RefCell::default(),
        });
        let dir = Self::walk(path, &trust)?;
        let closed = trust.alone.map(|a| a.closed.into_inner());
        Ok((dir, closed.unwrap_or_default()))
    }
    /// The same walk for the directory of an export, which refuses every link. Missing
    /// directories are created with 0755 at most, whatever the umask is, so that the next
    /// export accepts them.
    pub fn export_root(path: &Path) -> Result<Self> {
        let full = std::path::absolute(path).at(path.display())?;
        let here = Self::walk(&full, &Trust::new(Below::Export))?;
        // The same directory again, now with a handle that can be synced.
        let flags = sys::O_RDONLY | sys::O_DIRECTORY;
        let handle = here.open_raw(c".", flags, 0).at(here.path.display())?;
        Ok(Self {
            handle: Arc::new(handle),
            path: here.path,
        })
    }
    /// `path` is absolute.
    fn walk(path: &Path, trust: &Trust) -> Result<Self> {
        let root = || {
            let handle = OpenOptions::new()
                .read(true)
                .custom_flags(sys::TRAVERSE)
                .open("/")
                .at("/")?;
            Ok::<_, Error>(Self {
                handle: Arc::new(handle),
                path: "/".into(),
            })
        };
        let parts = |path: &Path| -> Vec<OsString> {
            path.components()
                .rev()
                .filter(|c| matches!(c, Component::Normal(_) | Component::ParentDir))
                .map(|c| c.as_os_str().to_owned())
                .collect()
        };
        let mut here = root()?;
        trust.directory(&here)?;
        let mut rest = parts(path);
        let mut links = 0;
        while let Some(part) = rest.pop() {
            if part == ".." {
                here = Self {
                    handle: Arc::new(here.open_raw(c"..", sys::TRAVERSE, 0).at("..")?),
                    path: here.path.parent().unwrap_or(&here.path).into(),
                };
                trust.directory(&here)?;
                continue;
            }
            let full = here.path.join(&part);
            let flags = sys::TRAVERSE | sys::O_NOFOLLOW;
            let next = match here.open_at(&part, flags, 0) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    // Would leave the new directory again, for places not checked so far.
                    if trust.below == Below::Export && rest.iter().any(|part| part == "..") {
                        return Err(Error::invalid(format!(
                            "{} does not exist, so \"..\" cannot follow it.",
                            full.display()
                        )));
                    }
                    here.make(&part, trust.below.mode())?;
                    here.open_at(&part, flags, 0)
                }
                next => next,
            };
            match next {
                Ok(handle) => {
                    here = Self {
                        handle: Arc::new(handle),
                        path: full,
                    };
                    trust.directory(&here)?;
                }
                Err(e) => {
                    let meta = here.entry(&part).at(full.display())?;
                    if !meta.is_symlink() || trust.below == Below::Export {
                        return Err(here.explain(&part, e, true));
                    }
                    trust.owner(&meta, &full)?;
                    links += 1;
                    if links > 40 {
                        return Err(Error::invalid(format!(
                            "{} has too many symbolic links.",
                            path.display()
                        )));
                    }
                    let target = here.read_link(&part).at(full.display())?;
                    if target.is_absolute() {
                        here = root()?;
                    }
                    rest.extend(parts(&target));
                }
            }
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

    fn open_raw(&self, name: &CStr, flags: c_int, mode: c_uint) -> io::Result<File> {
        loop {
            // SAFETY: the name ends with NUL, the handle is open, and `mode` is the one
            // variadic argument the call reads.
            let fd = unsafe {
                sys::openat(
                    self.handle.as_raw_fd(),
                    name.as_ptr(),
                    flags | sys::O_CLOEXEC,
                    mode,
                )
            };
            if fd >= 0 {
                // SAFETY: a new descriptor that nothing else owns.
                return Ok(unsafe { File::from_raw_fd(fd) });
            }
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(error);
            }
        }
    }
    fn open_at(&self, name: &OsStr, flags: c_int, mode: c_uint) -> io::Result<File> {
        self.open_raw(&entry_name(name)?, flags, mode)
    }
    fn read_link(&self, name: &OsStr) -> io::Result<PathBuf> {
        let name = entry_name(name)?;
        let mut target = vec![0; 8192];
        // SAFETY: the name ends with NUL and the length is that of the buffer.
        let len = unsafe {
            sys::readlinkat(
                self.handle.as_raw_fd(),
                name.as_ptr(),
                target.as_mut_ptr(),
                target.len(),
            )
        };
        let len = usize::try_from(len).map_err(|_| io::Error::last_os_error())?;
        if len == target.len() {
            return Err(io::ErrorKind::InvalidFilename.into());
        }
        target.truncate(len);
        Ok(OsString::from_vec(target).into())
    }
    /// Describes the entry itself, not what a link there points to.
    pub fn entry(&self, name: impl AsRef<OsStr>) -> io::Result<Metadata> {
        self.open_at(name.as_ref(), sys::DESCRIBE, 0)?.metadata()
    }
    /// Whether the entry still is the open file or directory.
    pub fn holds(&self, name: impl AsRef<OsStr>, file: &File) -> bool {
        match (self.entry(name), file.metadata()) {
            (Ok(a), Ok(b)) => (a.dev(), a.ino()) == (b.dev(), b.ino()),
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

    fn make(&self, name: &OsStr, mode: u32) -> Result<()> {
        let path = self.path.join(name);
        let c_name = entry_name(name).at(path.display())?;
        // SAFETY: the name ends with NUL and the handle is open.
        let made = done(unsafe {
            sys::mkdirat(self.handle.as_raw_fd(), c_name.as_ptr(), mode as sys::Mode)
        });
        match made {
            // Whoever was faster is checked when the directory is opened.
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(()),
            Err(e) => Err(e).at(path.display()),
            Ok(()) => {
                // A handle from `trusted` cannot sync. Losing an empty directory is harmless.
                let _ = self.handle.sync_all();
                Ok(())
            }
        }
    }
    /// An existing directory that is not a link.
    pub fn child(&self, name: impl AsRef<OsStr>) -> Result<Self> {
        let name = name.as_ref();
        let flags = sys::O_RDONLY | sys::O_DIRECTORY | sys::O_NOFOLLOW;
        match self.open_at(name, flags, 0) {
            Ok(handle) => Ok(Self {
                handle: Arc::new(handle),
                path: self.path.join(name),
            }),
            Err(e) => Err(self.explain(name, e, true)),
        }
    }
    pub fn child_or_new(&self, name: impl AsRef<OsStr>, mode: u32) -> Result<Self> {
        let name = name.as_ref();
        match self.child(name) {
            Err(e) if e.is_not_found() => {
                self.make(name, mode)?;
                self.child(name)
            }
            child => child,
        }
    }
    /// An existing directory of the effective user.
    pub fn own_child(&self, name: impl AsRef<OsStr>) -> Result<Self> {
        let child = self.child(name)?;
        let meta = child.handle.metadata().at(child.path.display())?;
        check_owner(&child.path, &meta)?;
        Ok(child)
    }
    /// A 0700 directory of the effective user, created or repaired as needed.
    pub fn private_child(&self, name: impl AsRef<OsStr>) -> Result<Self> {
        let child = self.child_or_new(name, 0o700)?;
        let meta = child.handle.metadata().at(child.path.display())?;
        check_owner(&child.path, &meta)?;
        if meta.mode() & 0o7777 != 0o700 {
            child
                .handle
                .set_permissions(Permissions::from_mode(0o700))
                .at(child.path.display())?;
        }
        Ok(child)
    }

    /// A regular 0600 file of the effective user.
    pub fn private_file(&self, name: impl AsRef<OsStr>, access: Access) -> Result<File> {
        let name = name.as_ref();
        let path = self.path.join(name);
        // Without O_NONBLOCK a pipe would block before its type can be checked.
        let flags = access.flags() | sys::O_NOFOLLOW | sys::O_NONBLOCK;
        let file = self
            .open_at(name, flags, 0o600)
            .map_err(|e| self.explain(name, e, false))?;
        let meta = file.metadata().at(path.display())?;
        check_type(&path, &meta, false)?;
        check_owner(&path, &meta)?;
        if meta.mode() & 0o077 != 0 {
            return Err(Error::invalid(format!(
                "{} is open to others. Run: chmod 600 {}",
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
    /// Private until it has its final mode.
    pub fn create_new(&self, name: impl AsRef<OsStr>, bytes: &[u8], mode: u32) -> Result<()> {
        let name = name.as_ref();
        let what = self.path.join(name);
        let mut file = self
            .open_at(name, Access::New.flags() | sys::O_NOFOLLOW, 0o600)
            .at(what.display())?;
        file.set_permissions(Permissions::from_mode(mode))
            .at(what.display())?;
        file.write_all(bytes).at(what.display())?;
        file.sync_all().at(what.display())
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
        self.handle.sync_all().at(self.path.display())?;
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
    /// `check` runs after the sibling `temp` is durable, right before the rename.
    pub(super) fn replace_through(
        &self,
        temp: &OsStr,
        name: &OsStr,
        bytes: &[u8],
        mode: u32,
        check: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        let result = self
            .create_new(temp, bytes, mode)
            .and_then(|()| check())
            .and_then(|()| self.rename(temp, name).at(self.path.join(name).display()));
        if result.is_err() {
            let _ = self.remove(temp);
            return result;
        }
        self.handle.sync_all().at(self.path.display())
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
    fn rename(&self, from: &OsStr, to: &OsStr) -> io::Result<()> {
        let (from, to) = (entry_name(from)?, entry_name(to)?);
        let fd = self.handle.as_raw_fd();
        // SAFETY: both names end with NUL and the handle is open.
        done(unsafe { sys::renameat(fd, from.as_ptr(), fd, to.as_ptr()) })
    }
    fn unlink(&self, name: &OsStr, flags: c_int) -> io::Result<()> {
        let name = entry_name(name)?;
        // SAFETY: the name ends with NUL and the handle is open.
        done(unsafe { sys::unlinkat(self.handle.as_raw_fd(), name.as_ptr(), flags) })
    }
    /// Removes a file or a link.
    pub(super) fn remove(&self, name: impl AsRef<OsStr>) -> io::Result<()> {
        self.unlink(name.as_ref(), 0)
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
        self.unlink(name, sys::AT_REMOVEDIR)
            .at(child.path.display())
    }
    /// Names to try. std lists by path only, so after a swap they can be those of another
    /// directory. Whatever happens to them still goes through this handle.
    pub fn names(&self) -> Result<Vec<OsString>> {
        fs::read_dir(&self.path)
            .and_then(|entries| entries.map(|e| Ok(e?.file_name())).collect())
            .at(self.path.display())
    }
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
fn check_owner(path: &Path, meta: &Metadata) -> Result<()> {
    if meta.uid() == effective_uid() {
        return Ok(());
    }
    Err(Error::invalid(format!(
        "{} belongs to another account.",
        path.display()
    )))
}

/// What the checked directories lead to.
#[derive(Clone, Copy, PartialEq)]
enum Below {
    Profile,
    Export,
}
impl Below {
    /// For directories created on the way.
    fn mode(self) -> u32 {
        match self {
            Self::Profile => 0o700,
            Self::Export => 0o755,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Profile => "Zack profile",
            Self::Export => "export",
        }
    }
    fn way_out(self) -> &'static str {
        match self {
            Self::Profile => "Set ZACK_HOME to a directory of your own.",
            Self::Export => "Choose a directory of your own.",
        }
    }
}
/// Who may own the directories above the store or an export, and with which modes.
struct Trust<'a> {
    below: Below,
    me: u32,
    hidden: Option<u32>,
    alone: Option<Alone<'a>>,
}
struct Alone<'a> {
    home: PathBuf,
    accounts: &'a Accounts,
    close: bool,
    closed: RefCell<Vec<PathBuf>>,
}
/// The accounts and groups of this computer, in the form of /etc/passwd and /etc/group.
#[derive(Default)]
pub struct Accounts {
    pub passwd: String,
    pub group: String,
}
impl Accounts {
    pub fn here() -> Self {
        let read = |path| fs::read_to_string(path).unwrap_or_default();
        Self {
            passwd: read("/etc/passwd"),
            group: read("/etc/group"),
        }
    }
    /// Whether this group has the user's own name and no other member. A group or user that these
    /// files do not list, for example one from a directory service, does not count.
    pub fn only(&self, uid: u32, gid: u32) -> bool {
        let field = |line: &str, n: usize| line.split(':').nth(n).unwrap_or_default().to_owned();
        let (uid, gid) = (uid.to_string(), gid.to_string());
        let users: Vec<&str> = self.passwd.lines().collect();
        let Some(me) = users.iter().find(|l| field(l, 2) == uid) else {
            return false;
        };
        let me = field(me, 0);
        let mut groups = self.group.lines().filter(|l| field(l, 2) == gid);
        let Some(group) = groups.next().filter(|_| groups.next().is_none()) else {
            return false;
        };
        let members = field(group, 3);
        let mut members = members.split(',').map(str::trim).filter(|m| !m.is_empty());
        !me.is_empty()
            && field(group, 0) == me
            && members.all(|m| m == me)
            && users
                .iter()
                .all(|l| field(l, 3) != gid || field(l, 0) == me)
    }
}
impl Alone<'_> {
    /// Whether only the user can have used the group's right to this directory.
    fn accepts(&self, dir: &Dir, meta: &Metadata) -> Result<bool> {
        let mine = meta.uid() == effective_uid() && self.accounts.only(meta.uid(), meta.gid());
        if !mine || meta.mode() & 0o002 != 0 {
            return Ok(false);
        }
        // How the home itself is set up is not for Zack to change.
        if dir.path == self.home {
            return Ok(true);
        }
        if !self.close || !dir.path.starts_with(&self.home) {
            return Ok(false);
        }
        // The handle of a walk cannot change anything.
        let flags = sys::O_RDONLY | sys::O_DIRECTORY;
        let path = dir.path.display();
        let handle = dir.open_raw(c".", flags, 0).at(&path)?;
        let mode = Permissions::from_mode(meta.mode() & 0o7777 & !0o020);
        handle.set_permissions(mode).at(&path)?;
        self.closed.borrow_mut().push(dir.path.clone());
        Ok(true)
    }
}
impl Trust<'_> {
    fn new(below: Below) -> Self {
        Self {
            below,
            me: effective_uid(),
            hidden: hidden_root(),
            alone: None,
        }
    }
    fn owner(&self, meta: &Metadata, path: &Path) -> Result<()> {
        let owner = meta.uid();
        if owner == 0 || owner == self.me || Some(owner) == self.hidden {
            return Ok(());
        }
        Err(Error::invalid(format!(
            "{} belongs to another account, which could replace the {} below it. {}",
            path.display(),
            self.below.name(),
            self.below.way_out()
        )))
    }
    /// Whoever can write to a directory can replace what is in it, unless it is sticky. A
    /// group counts as others even if it has the user's own number, because its members are
    /// not known here.
    fn directory(&self, dir: &Dir) -> Result<()> {
        let path = dir.path.display();
        let meta = dir.handle.metadata().at(&path)?;
        self.owner(&meta, &dir.path)?;
        let mode = meta.mode();
        if mode & 0o1000 == 0 && mode & 0o022 != 0 {
            if let Some(alone) = &self.alone
                && alone.accepts(dir, &meta)?
            {
                return Ok(());
            }
            return Err(Error::invalid(format!(
                "Other accounts can replace the {} below {path}. Run: chmod go-w {path}",
                self.below.name()
            )));
        }
        Ok(())
    }
}
/// Inside a sandbox with its own user namespace, files of the real root show this owner.
fn hidden_root() -> Option<u32> {
    let map = fs::read_to_string("/proc/self/uid_map").ok()?;
    // Columns: first id inside, first id outside, count.
    if map
        .lines()
        .any(|line| line.split_whitespace().nth(1) == Some("0"))
    {
        return None;
    }
    let nobody = fs::read_to_string("/proc/sys/kernel/overflowuid").ok()?;
    nobody.trim().parse().ok()
}
