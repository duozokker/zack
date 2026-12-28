//! The line between the processes of one user: a socket that only this user can open.
use crate::{
    dir::effective_uid,
    door::{Ours, take},
    error::{Context, Error, Result},
};
use std::{io, path::Path, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{UnixListener, UnixStream},
};

pub type Line = UnixStream;
pub type Listener = UnixListener;

pub async fn connect(path: &Path) -> io::Result<Line> {
    UnixStream::connect(path).await
}
/// Can be dropped at any time without losing a line.
pub async fn accept(listener: &mut Listener) -> io::Result<Line> {
    listener.accept().await.map(|(line, _)| line)
}
/// Whether somebody listens on this socket file.
pub fn answers(path: &Path) -> bool {
    std::os::unix::net::UnixStream::connect(path).is_ok()
}
/// The process that listens on the socket file of another program, if one does and as far as the
/// system tells.
pub async fn listener_at(path: &Path) -> Option<Option<u32>> {
    let peer = UnixStream::connect(path).await.ok()?.peer_cred().ok()?;
    Some(peer.pid().and_then(|pid| u32::try_from(pid).ok()))
}
/// Takes the place away again once nobody listens there any more.
pub fn unbind(path: &Path) {
    let _ = take(path, Ours::Socket);
}
/// Called with the listener role held, so a leftover socket has no owner.
pub fn bind(path: &Path) -> Result<Listener> {
    if let Ok(meta) = path.symlink_metadata() {
        if !super::is_socket(meta.file_type()) {
            return Err(Error::invalid(format!(
                "{} is not a socket.",
                path.display()
            )));
        }
        if answers(path) {
            return Err(Error::invalid(format!("{} is in use.", path.display())));
        }
        take(path, Ours::Socket).at(path.display())?;
    }
    let listener = UnixListener::bind(path).at(path.display())?;
    let private = std::os::unix::fs::PermissionsExt::from_mode(0o600);
    std::fs::set_permissions(path, private).at(path.display())?;
    Ok(listener)
}

/// Whether the other side is a process of this user.
pub fn same_user(stream: &Line) -> bool {
    stream
        .peer_cred()
        .is_ok_and(|peer| peer.uid() == effective_uid())
}
/// Ends what this side says, and waits a moment until the other side has read all of it.
pub async fn finish(mut line: Line) -> io::Result<()> {
    line.shutdown().await?;
    // It says nothing back. The end of the stream means that it has read everything.
    let mut rest = [0; 256];
    let ended = async { while line.read(&mut rest).await.is_ok_and(|n| n > 0) {} };
    let _ = tokio::time::timeout(Duration::from_secs(3), ended).await;
    Ok(())
}
