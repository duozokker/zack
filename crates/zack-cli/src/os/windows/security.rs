//! Who may do what: users, owners and access lists.
use std::{
    ffi::c_void,
    fs::File,
    io,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle},
    ptr::{null, null_mut},
    sync::OnceLock,
};
use windows_sys::Win32::{
    Foundation::{GENERIC_ALL, GENERIC_WRITE, HANDLE, LocalFree},
    Security::{
        ACCESS_ALLOWED_ACE, ACE_HEADER, ACL,
        Authorization::{
            ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo, SE_FILE_OBJECT,
            SE_KERNEL_OBJECT, SE_OBJECT_TYPE, SetSecurityInfo,
        },
        DACL_SECURITY_INFORMATION, GetAce, GetSecurityDescriptorControl, GetSecurityDescriptorDacl,
        GetTokenInformation, OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION,
        PSECURITY_DESCRIPTOR, PSID, SE_DACL_PROTECTED, TOKEN_QUERY, TOKEN_USER, TokenUser,
        UNPROTECTED_DACL_SECURITY_INFORMATION,
    },
    Storage::FileSystem::{DELETE, FILE_DELETE_CHILD, WRITE_DAC, WRITE_OWNER},
    System::Threading::{GetCurrentProcess, OpenProcessToken},
};

/// A user or group in the form `S-1-5-…`.
type Sid = String;
const SYSTEM: &str = "S-1-5-18";
const ADMINISTRATORS: &str = "S-1-5-32-544";
/// Whoever sets this system up can read and replace everything here in any case.
fn is_root(sid: &str) -> bool {
    const INSTALLER: &str = "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464";
    // In a domain: its administrators, and the first account of a computer.
    let domain = sid.starts_with("S-1-5-21-")
        && ["-500", "-512", "-519"]
            .iter()
            .any(|end| sid.ends_with(end));
    [SYSTEM, ADMINISTRATORS, INSTALLER].contains(&sid) || domain
}
fn is_trusted(sid: &str) -> bool {
    // Whoever creates or owns the thing. The owner is looked at by itself.
    const PLACEHOLDERS: [&str; 2] = ["S-1-3-0", "S-1-3-4"];
    is_root(sid) || PLACEHOLDERS.contains(&sid) || me().is_ok_and(|me| me == sid)
}

/// # Safety
/// `sid` leads to a whole SID.
unsafe fn text(sid: PSID) -> Sid {
    let at = sid.cast::<u8>();
    // SAFETY: a SID has 8 bytes, the second one is the number of the 4 byte parts behind them.
    let (head, parts) = unsafe {
        let head = at.cast::<[u8; 8]>().read_unaligned();
        let part = |n: usize| at.add(8 + 4 * n).cast::<u32>().read_unaligned();
        (
            head,
            (0..usize::from(head[1])).map(part).collect::<Vec<_>>(),
        )
    };
    let authority = head[2..]
        .iter()
        .fold(0_u64, |all, b| all << 8 | u64::from(*b));
    let parts: String = parts.iter().map(|part| format!("-{part}")).collect();
    format!("S-{}-{authority}{parts}", head[0])
}
/// The user of this process.
pub fn me() -> io::Result<&'static str> {
    static ME: OnceLock<Sid> = OnceLock::new();
    if let Some(me) = ME.get() {
        return Ok(me);
    }
    // SAFETY: this pseudo handle is always valid and needs no closing.
    let user = user_of(unsafe { GetCurrentProcess() })?;
    Ok(ME.get_or_init(|| user))
}
/// The user of a process, by a handle that may ask for that.
pub fn user_of(process: HANDLE) -> io::Result<Sid> {
    let mut token = null_mut();
    // SAFETY: `token` is where the handle goes.
    if unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a new handle that nothing else owns.
    let token = unsafe { OwnedHandle::from_raw_handle(token) };
    // Larger than a user can be, and aligned like the pointer at its start.
    let mut user = [0_u64; 32];
    let mut len = 0;
    // SAFETY: the length is that of the buffer.
    let done = unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            user.as_mut_ptr().cast(),
            size_of_val(&user) as u32,
            &mut len,
        )
    };
    if done == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the call has filled it, and its SID is in the same buffer.
    Ok(unsafe { text((*user.as_ptr().cast::<TOKEN_USER>()).User.Sid) })
}

/// A description of who may do what. The system made it and gets it back.
pub struct Descriptor(PSECURITY_DESCRIPTOR);
impl Drop for Descriptor {
    fn drop(&mut self) {
        // SAFETY: the system asks for exactly this call, and nobody uses it any more.
        unsafe { LocalFree(self.0) };
    }
}
impl Descriptor {
    pub fn as_ptr(&self) -> *mut c_void {
        self.0
    }
    fn parse(words: &str) -> io::Result<Self> {
        let words: Vec<u16> = words.encode_utf16().chain([0]).collect();
        let mut made = null_mut();
        // SAFETY: the words end with NUL, and `made` is where the description goes.
        let done = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                words.as_ptr(),
                1,
                &mut made,
                null_mut(),
            )
        };
        match done {
            0 => Err(io::Error::last_os_error()),
            _ => Ok(Self(made)),
        }
    }
    /// Everything for this user, nothing for anybody else, and nothing from the folder above.
    pub fn private_file() -> io::Result<Self> {
        let me = me()?;
        Self::parse(&format!("O:{me}D:P(A;;FA;;;{me})"))
    }
    /// The same for what will be in there.
    pub fn private_folder() -> io::Result<Self> {
        let me = me()?;
        Self::parse(&format!("O:{me}D:P(A;OICI;FA;;;{me})"))
    }
    /// The same for a pipe. A process with fewer rights of the same user may use one that an
    /// administrator started.
    pub fn private_pipe() -> io::Result<Self> {
        let me = me()?;
        Self::parse(&format!("O:{me}D:P(A;;FA;;;{me})S:(ML;;NW;;;ME)"))
    }
    /// That of an open thing.
    fn of(handle: RawHandle, kind: SE_OBJECT_TYPE) -> io::Result<(Self, Sid, *mut ACL)> {
        let (mut owner, mut list, mut all) = (null_mut(), null_mut(), null_mut());
        // SAFETY: the handle is open, and the pointers lead to places for the answers.
        let error = unsafe {
            GetSecurityInfo(
                handle,
                kind,
                OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
                &mut owner,
                null_mut(),
                &mut list,
                null_mut(),
                &mut all,
            )
        };
        if error != 0 {
            return Err(io::Error::from_raw_os_error(error as i32));
        }
        let all = Self(all);
        if owner.is_null() {
            return Err(io::Error::other("it has no owner"));
        }
        // SAFETY: it is in `all`, which still is there.
        let owner = unsafe { text(owner) };
        Ok((all, owner, list))
    }
    /// The access list, and whether the folder above has a say in it.
    fn list(&self) -> io::Result<(*mut ACL, bool)> {
        let (mut there, mut list, mut default) = (0, null_mut(), 0);
        let (mut control, mut revision) = (0, 0);
        // SAFETY: the description is whole, and the pointers lead to places for the answers.
        let done = unsafe {
            GetSecurityDescriptorDacl(self.0, &mut there, &mut list, &mut default) != 0
                && GetSecurityDescriptorControl(self.0, &mut control, &mut revision) != 0
        };
        if !done {
            return Err(io::Error::last_os_error());
        }
        if there == 0 {
            return Err(io::Error::other("it has no access list"));
        }
        Ok((list, control & SE_DACL_PROTECTED == 0))
    }
    /// Gives a file or folder this access list. The handle may write it.
    fn apply(&self, file: &File) -> io::Result<()> {
        let (list, inherits) = self.list()?;
        let inherits = match inherits {
            true => UNPROTECTED_DACL_SECURITY_INFORMATION,
            false => PROTECTED_DACL_SECURITY_INFORMATION,
        };
        // SAFETY: the handle is open, and the list is in this description.
        let error = unsafe {
            SetSecurityInfo(
                file.as_raw_handle(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | inherits,
                null_mut(),
                null_mut(),
                list,
                null(),
            )
        };
        match error {
            0 => Ok(()),
            error => Err(io::Error::from_raw_os_error(error as i32)),
        }
    }
}
/// What other users than this one and those who run the system can do with a thing.
pub struct Others {
    /// It belongs to one of them.
    pub own: bool,
    /// They can read or change it.
    pub any: bool,
    /// They can replace it or what is in it.
    pub replace: bool,
}
impl Others {
    pub fn of(file: &File) -> io::Result<Self> {
        let (_all, owner, list) = Descriptor::of(file.as_raw_handle(), SE_FILE_OBJECT)?;
        let own = !is_trusted(&owner);
        if list.is_null() {
            // No list means that everybody may do everything.
            return Ok(Self {
                own,
                any: true,
                replace: true,
            });
        }
        let (mut any, mut replace) = (false, false);
        // SAFETY: the list is in `_all`.
        for n in 0..unsafe { (*list).AceCount } {
            let mut entry = null_mut();
            // SAFETY: the list has an entry with this number.
            if unsafe { GetAce(list, n.into(), &mut entry) } == 0 {
                return Err(io::Error::last_os_error());
            }
            // SAFETY: every entry begins with this head.
            let head = unsafe { entry.cast::<ACE_HEADER>().read_unaligned() };
            const FOR_CHILDREN_ONLY: u8 = 8;
            const DENIED: [u8; 4] = [1, 6, 10, 12];
            if head.AceFlags & FOR_CHILDREN_ONLY != 0 || DENIED.contains(&head.AceType) {
                continue;
            }
            // Other kinds, for example with a condition, count as if everybody had the right.
            const ALLOWED: u8 = 0;
            let entry = entry.cast::<ACCESS_ALLOWED_ACE>();
            // SAFETY: an entry of the kind `ALLOWED` has this form, and its SID begins at the end.
            let mask = unsafe { (&raw const (*entry).Mask).read_unaligned() };
            let trusted = head.AceType == ALLOWED
                && is_trusted(&unsafe { text((&raw const (*entry).SidStart).cast_mut().cast()) });
            if trusted {
                continue;
            }
            const REPLACE: u32 =
                DELETE | WRITE_DAC | WRITE_OWNER | FILE_DELETE_CHILD | GENERIC_ALL | GENERIC_WRITE;
            any |= mask != 0;
            replace |= mask & REPLACE != 0;
        }
        Ok(Self { own, any, replace })
    }
}
/// Whether this user, or an administrator, made the pipe on the other side of this handle.
pub fn is_ours(pipe: RawHandle) -> bool {
    let owner = Descriptor::of(pipe, SE_KERNEL_OBJECT).map(|(_, owner, _)| owner);
    owner.is_ok_and(|owner| is_trusted(&owner))
}
/// Closes a folder to everybody else.
pub fn make_private(folder: &File) -> io::Result<()> {
    Descriptor::private_folder()?.apply(folder)
}
/// Gives a file the access list of another one.
pub fn like(file: &File, other: &File) -> io::Result<()> {
    Descriptor::of(other.as_raw_handle(), SE_FILE_OBJECT)?
        .0
        .apply(file)
}
