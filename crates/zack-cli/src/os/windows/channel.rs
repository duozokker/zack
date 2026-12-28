//! The line between the processes of one user: a named pipe that only this user can open.
use super::security::{self, Descriptor};
use crate::error::{Context as _, Error, Result};
use sha2::{Digest, Sha256};
use std::{
    ffi::OsString,
    io,
    os::windows::io::{
        AsHandle, AsRawHandle, BorrowedHandle, FromRawHandle, OwnedHandle, OwnedSocket,
    },
    path::Path,
    pin::Pin,
    ptr::{null, null_mut},
    task::{Context, Poll},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf, ReadHalf, WriteHalf},
    net::windows::named_pipe::{ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions},
};
use windows_sys::Win32::{
    Foundation::{ERROR_ACCESS_DENIED, ERROR_PIPE_BUSY},
    Networking::WinSock::{
        AF_UNIX, INVALID_SOCKET, SIO_AF_UNIX_GETPEERPID, SOCK_STREAM, SOCKADDR_UN, WSADATA,
        WSAIoctl, WSASocketW, WSAStartup, connect as connect_socket,
    },
    Security::SECURITY_ATTRIBUTES,
    Storage::FileSystem::FlushFileBuffers,
    System::{
        Pipes::GetNamedPipeClientProcessId,
        Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
    },
};

pub enum Line {
    Client(NamedPipeClient),
    Server(NamedPipeServer),
}
pub struct Listener {
    name: OsString,
    /// Whoever comes next is on this one. There always is one, so nobody finds the name free.
    next: NamedPipeServer,
}
impl Line {
    pub fn into_split(self) -> (ReadHalf<Self>, WriteHalf<Self>) {
        tokio::io::split(self)
    }
}
impl AsyncRead for Line {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Client(pipe) => Pin::new(pipe).poll_read(cx, buf),
            Self::Server(pipe) => Pin::new(pipe).poll_read(cx, buf),
        }
    }
}
impl AsyncWrite for Line {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        match self.get_mut() {
            Self::Client(pipe) => Pin::new(pipe).poll_write(cx, buf),
            Self::Server(pipe) => Pin::new(pipe).poll_write(cx, buf),
        }
    }
    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Client(pipe) => Pin::new(pipe).poll_flush(cx),
            Self::Server(pipe) => Pin::new(pipe).poll_flush(cx),
        }
    }
    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        self.poll_flush(cx)
    }
}

const PIPES: &str = r"\\.\pipe\";
/// A socket has a place on the disk, a pipe has a name that all users share. So the name is made
/// from the place and the user.
fn pipe(path: &Path) -> io::Result<OsString> {
    if path.as_os_str().to_string_lossy().starts_with(PIPES) {
        return Ok(path.into());
    }
    let full = std::path::absolute(path)?;
    let full = full.to_string_lossy().to_lowercase();
    let digest = Sha256::digest(format!("{}\n{full}", security::me()?));
    Ok(format!("{PIPES}zack-{}", hex::encode(&digest[..16])).into())
}
/// `path` is the full name of a pipe, `\\.\pipe\…`, or a place that `bind` got.
pub async fn connect(path: &Path) -> io::Result<Line> {
    let name = pipe(path)?;
    for _ in 0..100 {
        match ClientOptions::new().open(&name) {
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) => {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            opened => return opened.map(Line::Client),
        }
    }
    Err(io::ErrorKind::TimedOut.into())
}
fn instance(name: &OsString, first: bool) -> io::Result<NamedPipeServer> {
    let rights = Descriptor::private_pipe()?;
    let mut rights = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: rights.as_ptr(),
        bInheritHandle: 0,
    };
    let mut options = ServerOptions::new();
    options
        .first_pipe_instance(first)
        .reject_remote_clients(true);
    // SAFETY: this is the form that the call wants, and it lives until the call is over.
    unsafe { options.create_with_security_attributes_raw(name, (&raw mut rights).cast()) }
}
/// Can be dropped at any time without losing a line.
pub async fn accept(listener: &mut Listener) -> io::Result<Line> {
    listener.next.connect().await?;
    let next = instance(&listener.name, false)?;
    Ok(Line::Server(std::mem::replace(&mut listener.next, next)))
}
/// Called with the listener role held. A pipe ends with its process, so one of this name is in use.
pub fn bind(path: &Path) -> Result<Listener> {
    let name = pipe(path).at(path.display())?;
    match instance(&name, true) {
        Ok(next) => Ok(Listener { name, next }),
        Err(e) if e.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32) => {
            Err(Error::invalid(format!("{} is in use.", path.display())))
        }
        Err(e) => Err(e).at(path.display()),
    }
}
/// The name goes with its last process.
pub fn unbind(_: &Path) {}
/// Whether the other side is a process of this user.
pub fn same_user(line: &Line) -> bool {
    match line {
        // Nobody can make a pipe that belongs to somebody else.
        Line::Client(pipe) => security::is_ours(pipe.as_raw_handle()),
        // Only this user could open it at all. This looks a second time.
        Line::Server(pipe) => {
            let mut pid = 0;
            // SAFETY: the handle is open, and `pid` is where the answer goes.
            if unsafe { GetNamedPipeClientProcessId(pipe.as_raw_handle(), &mut pid) } == 0 {
                return false;
            }
            // SAFETY: this takes a number and gives a new handle or none.
            let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
            if process.is_null() {
                // One that this user started as administrator tells nothing about itself.
                let refused = io::Error::last_os_error().raw_os_error();
                return refused == Some(ERROR_ACCESS_DENIED as i32);
            }
            // SAFETY: a new handle that nothing else owns.
            let process = unsafe { OwnedHandle::from_raw_handle(process) };
            let user = security::user_of(process.as_raw_handle());
            match (user, security::me()) {
                (Ok(user), Ok(me)) => user == me,
                (Err(e), _) => e.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32),
                _ => false,
            }
        }
    }
}
/// Ends what this side says, and waits a moment until the other side has read all of it. A pipe
/// cannot be closed in one direction, but the system tells when it is empty.
pub async fn finish(line: Line) -> io::Result<()> {
    let handle = match &line {
        // SAFETY: the pipe lives longer than the copy takes.
        Line::Client(pipe) => unsafe { BorrowedHandle::borrow_raw(pipe.as_raw_handle()) },
        // SAFETY: the same.
        Line::Server(pipe) => unsafe { BorrowedHandle::borrow_raw(pipe.as_raw_handle()) },
    };
    let handle = handle.as_handle().try_clone_to_owned()?;
    let empty = tokio::task::spawn_blocking(move || {
        // SAFETY: the handle is a copy that lives here.
        unsafe { FlushFileBuffers(handle.as_raw_handle()) }
    });
    let _ = tokio::time::timeout(Duration::from_secs(3), empty).await;
    // Whoever has not read it by now gets nothing any more, and the thread above ends.
    drop(line);
    Ok(())
}

/// The socket file of another program, which std does not know on this system.
fn socket(path: &Path) -> Option<OwnedSocket> {
    use std::os::windows::io::FromRawSocket;
    let mut data = WSADATA::default();
    // SAFETY: `data` is where the answer goes. More than one start of it is fine.
    if unsafe { WSAStartup(0x0202, &mut data) } != 0 {
        return None;
    }
    let mut to = SOCKADDR_UN {
        sun_family: AF_UNIX,
        sun_path: [0; 108],
    };
    let path = path.to_str()?.as_bytes();
    // The last byte stays zero.
    if path.is_empty() || path.len() >= to.sun_path.len() {
        return None;
    }
    for (to, from) in to.sun_path.iter_mut().zip(path) {
        *to = *from as i8;
    }
    // SAFETY: this takes numbers and gives a new socket or none.
    let socket = unsafe { WSASocketW(AF_UNIX.into(), SOCK_STREAM, 0, null(), 0, 0x80) };
    if socket == INVALID_SOCKET {
        return None;
    }
    // SAFETY: a new socket that nothing else owns.
    let owned = unsafe { OwnedSocket::from_raw_socket(socket as u64) };
    let len = size_of::<SOCKADDR_UN>() as i32;
    // SAFETY: the socket is open, and the length is that of the address.
    let done = unsafe { connect_socket(socket, (&raw const to).cast(), len) };
    (done == 0).then_some(owned)
}
/// Whether somebody listens on this socket file.
pub fn answers(path: &Path) -> bool {
    socket(path).is_some()
}
/// The process that listens on the socket file of another program, if one does and as far as the
/// system tells.
pub async fn listener_at(path: &Path) -> Option<Option<u32>> {
    use std::os::windows::io::AsRawSocket;
    let path = path.to_owned();
    let ask = move || {
        let socket = socket(&path)?;
        let (mut pid, mut len) = (0_u32, 0);
        // SAFETY: the socket is open, and the size is that of the number for the answer.
        let done = unsafe {
            WSAIoctl(
                socket.as_raw_socket() as usize,
                SIO_AF_UNIX_GETPEERPID,
                null(),
                0,
                (&raw mut pid).cast(),
                4,
                &mut len,
                null_mut(),
                None,
            )
        };
        Some((done == 0 && pid != 0).then_some(pid))
    };
    tokio::task::spawn_blocking(ask).await.ok()?
}
