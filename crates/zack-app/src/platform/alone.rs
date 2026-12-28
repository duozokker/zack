//! One process per saved workspace. A second start brings the first window forward, hands over its
//! link and ends, also when it names the profile with a flag.
//!
//! Rune does this on Linux and Windows. On macOS it relies on the system, which only knows the app
//! and not the workspace, and which `open -n` or a start from a terminal walks around. There a
//! socket next to the replica does the same.
use crate::state::State;
use rune::AppHandle;
use std::path::Path;

/// The name the first process holds. Two people, two data folders and two workspaces never meet.
fn name(what: &str, dir: Option<&Path>) -> String {
    let place = dir.map(|d| d.display().to_string()).unwrap_or_default();
    let sum = crate::store::hex(format!("{place}\n{what}"));
    format!("{}-{}", super::APP_ID, &sum[..16])
}

/// True if this process is the first one for `what`, false if the first one took over. An error is a
/// sentence for the person: nobody took over, and no window opens.
pub(super) fn claim(what: &str, dir: Option<&Path>) -> Result<bool, String> {
    let name = name(what, dir);
    super::notify::own(name[super::APP_ID.len() + 1..].to_string());
    let first = rune::single_instance(&name);
    #[cfg(target_os = "macos")]
    if let (true, Some(dir)) = (first, dir) {
        return door::open(dir, &name[super::APP_ID.len()..], std::env::args().skip(1));
    }
    Ok(first)
}

/// Links other processes hand over arrive here.
pub(super) fn listen(app: &AppHandle<State>) {
    #[cfg(target_os = "macos")]
    door::listen(app.clone());
    #[cfg(not(target_os = "macos"))]
    let _ = app;
}

#[cfg(any(target_os = "macos", all(test, unix)))]
mod door {
    #[cfg(target_os = "macos")]
    use super::super::links;
    use super::*;
    use std::fs::{File, TryLockError};
    use std::io::{Read as _, Seek as _, Write as _};
    use std::os::unix::ffi::OsStrExt as _;
    use std::os::unix::fs::FileTypeExt as _;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::PathBuf;
    #[cfg(target_os = "macos")]
    use std::sync::Mutex;
    use std::time::Duration;

    pub(super) enum Start {
        /// The lock lives as long as the process, the socket until somebody listens on it.
        First(File, Option<UnixListener>),
        /// The first process has the links and brings its window forward.
        Handed,
    }
    #[cfg(target_os = "macos")]
    static HELD: Mutex<Option<(File, Option<UnixListener>)>> = Mutex::new(None);

    #[cfg(target_os = "macos")]
    pub(super) fn open(
        dir: &Path,
        name: &str,
        args: impl Iterator<Item = String>,
    ) -> Result<bool, String> {
        let links: Vec<_> = args.filter(|a| links::Link::parse(a).is_some()).collect();
        Ok(match knock(dir, name, &links.join("\n"))? {
            Start::First(lock, door) => {
                *HELD.lock().unwrap_or_else(|e| e.into_inner()) = Some((lock, door));
                true
            }
            Start::Handed => false,
        })
    }
    /// Listens beside the replica, or in the person's own temporary folder: the path of a socket is
    /// at most 103 bytes long, and a home folder may be further away.
    fn listener(dir: &Path, name: &str) -> Option<(UnixListener, PathBuf)> {
        [dir.to_path_buf(), std::env::temp_dir()]
            .into_iter()
            .map(|dir| dir.join(format!("{name}.sock")))
            .filter(|at| at.as_os_str().as_bytes().len() < 104)
            .find_map(|at| {
                // One an earlier process left behind.
                if std::fs::symlink_metadata(&at).is_ok_and(|m| m.file_type().is_socket()) {
                    let _ = std::fs::remove_file(&at);
                }
                let door = UnixListener::bind(&at);
                let door = door.inspect_err(|e| tracing::warn!("{}: {e}", at.display()));
                Some((door.ok()?, at))
            })
    }
    pub(super) fn knock(dir: &Path, name: &str, links: &str) -> Result<Start, String> {
        let at = dir.join(format!("{name}.lock"));
        let bad = |e: std::io::Error| format!("Zack cannot open {}: {e}", at.display());
        std::fs::create_dir_all(dir).map_err(bad)?;
        let mut open = File::options();
        let open = open.read(true).write(true).create(true).truncate(false);
        let mut file = open.open(&at).map_err(bad)?;
        // The first one may still be on its way in, or on its way out.
        for _ in 0..50 {
            match file.try_lock() {
                Ok(()) => {
                    let door = listener(dir, name);
                    // The lock says where the socket is.
                    let place = door.as_ref().map(|d| d.1.as_os_str().as_bytes());
                    file.set_len(0)
                        .and_then(|()| file.write_all(place.unwrap_or_default()))
                        .map_err(bad)?;
                    return Ok(Start::First(file, door.map(|d| d.0)));
                }
                Err(TryLockError::WouldBlock) => {}
                Err(TryLockError::Error(e)) => return Err(bad(e)),
            }
            let mut place = Vec::new();
            let sent = file
                .rewind()
                .and_then(|()| file.read_to_end(&mut place))
                .and_then(|_| UnixStream::connect(std::ffi::OsStr::from_bytes(&place)))
                .and_then(|mut s| s.write_all(links.as_bytes()));
            if sent.is_ok() {
                return Ok(Start::Handed);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        Err("Zack is open already, but it does not answer. Quit it, then open it again.".into())
    }
    #[cfg(target_os = "macos")]
    pub(super) fn listen(app: AppHandle<State>) {
        let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
        let Some(door) = held.as_mut().and_then(|(_, door)| door.take()) else {
            return;
        };
        std::thread::spawn(move || {
            for text in heard(&door) {
                app.update(move |s: &mut State, tx: &mut rune::Tx| {
                    rune_notify::bring_to_front();
                    links::front(s, None);
                    for link in text.lines() {
                        links::opened(s, link, tx);
                    }
                });
            }
        });
    }
    pub(super) fn heard(door: &UnixListener) -> impl Iterator<Item = String> + '_ {
        door.incoming().flatten().map(|s| {
            let mut text = String::new();
            let _ = s.set_read_timeout(Some(Duration::from_secs(1)));
            let _ = s.take(4096).read_to_string(&mut text);
            text
        })
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_second_process_hands_its_link_to_the_first() {
            let lab = std::env::temp_dir().join(format!("zd-{}", uuid::Uuid::new_v4()));
            // Also where the path is too long for a socket.
            for dir in [lab.clone(), lab.join("a long way from home".repeat(6))] {
                let name = format!("-{}", &uuid::Uuid::new_v4().simple().to_string()[..16]);
                let Ok(Start::First(lock, Some(door))) = knock(&dir, &name, "") else {
                    panic!("nobody listens for {}", dir.display());
                };
                let link = "zack://issue/Z-42";
                assert!(matches!(knock(&dir, &name, link), Ok(Start::Handed)));
                assert_eq!(heard(&door).next().unwrap(), link);
                // Another workspace is another process.
                assert!(matches!(knock(&dir, "b", ""), Ok(Start::First(..))));
                // The first one ends without a word. The next start is the first.
                drop((lock, door));
                assert!(matches!(knock(&dir, &name, ""), Ok(Start::First(..))));
            }
            std::fs::remove_dir_all(lab).unwrap();
        }
        /// A start without a window always has a reason a person can read.
        #[test]
        fn a_start_nobody_took_over_is_an_error() {
            let dir = std::env::temp_dir().join(format!("zd-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(dir.join("a.lock")).unwrap();
            let why = knock(&dir, "a", "").err().unwrap();
            assert!(why.contains("a.lock"), "{why}");
            // Somebody holds the lock and does not listen.
            let Ok(Start::First(_lock, door)) = knock(&dir, "b", "") else {
                panic!()
            };
            drop(door);
            let why = knock(&dir, "b", "").err().unwrap();
            assert!(why.contains("does not answer"), "{why}");
            std::fs::remove_dir_all(dir).unwrap();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_belongs_to_one_workspace_on_one_device() {
        let (a, b) = (Path::new("/a"), Path::new("/b"));
        assert_eq!(name("one", Some(a)), name("one", Some(a)));
        assert_ne!(name("one", Some(a)), name("two", Some(a)));
        assert_ne!(name("one", Some(a)), name("one", Some(b)));
        // Part of a socket's path, which is short.
        assert!(name("one", Some(a)).len() < 50);
    }
}
