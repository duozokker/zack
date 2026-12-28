//! Leaving. What was typed is on the disk before the window goes, whoever asks it to go: the person,
//! an update, the system. Nobody waits for the network.
use crate::state::{State, ToastAct, Unsent};
use rune::{AppHandle, CloseResponse, QuitReason, QuitResponse, Tx};
use std::fs::{File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};
use zack_proto::fork::Held;

/// How long a start waits for an update to finish.
const PATIENCE: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, Default)]
pub(crate) struct Leave {
    warning: Option<Warning>,
    /// The message that said why the window stays.
    said: Option<u64>,
    /// Held shared by every window process of this device. An update needs it alone, because the
    /// updater ends the others. Without it Zack runs, but does not update itself.
    here: Option<Arc<Held>>,
    /// Held for the moment in which this window gives its share back to ask for all of it. Two that
    /// did so at once would both be left with nothing.
    turn: Option<Arc<Held>>,
}
/// What asking again would throw away: this text, on this way out, while this message is on screen.
#[derive(Clone, Debug, PartialEq)]
struct Warning {
    way: QuitReason,
    text: Unsent,
    toast: u64,
}

const TURN: &str = "open.turn";
fn open(dir: &Path, name: &str) -> io::Result<Arc<Held>> {
    std::fs::create_dir_all(dir)?;
    super::owned::lock_file(&dir.join(name)).map(|f| Arc::new(Held::new(f)))
}
impl Leave {
    /// Waits until no update runs. `handed` is the new version, which the updater itself started and
    /// waits for.
    fn enter(dir: Option<&Path>, handed: bool, patience: Duration) -> Result<Self, String> {
        let none = |e: &dyn std::fmt::Display| {
            tracing::warn!("no updates, the lock is not usable: {e}");
            Ok(Self::default())
        };
        let both = |dir| io::Result::Ok((open(dir, "open")?, open(dir, TURN)?));
        let (here, turn) = match dir.map(both) {
            Some(Ok(both)) => both,
            Some(Err(e)) => return none(&e),
            None => return Ok(Self::default()),
        };
        let start = Instant::now();
        loop {
            match here.try_lock_shared() {
                Ok(()) => break,
                Err(TryLockError::Error(e)) => return none(&e),
                Err(TryLockError::WouldBlock) if handed => {
                    let later = here.clone();
                    std::thread::spawn(move || later.lock_shared());
                    break;
                }
                Err(TryLockError::WouldBlock) if start.elapsed() < patience => {
                    std::thread::sleep(Duration::from_millis(100));
                }
                Err(TryLockError::WouldBlock) => {
                    return Err(
                        "Zack is still being updated. Wait a moment and start it again. If \
                                this stays, restart the computer."
                            .into(),
                    );
                }
            }
        }
        Ok(Self {
            here: Some(here),
            turn: Some(turn),
            ..Self::default()
        })
    }
    /// Takes this device for an update. Until [`Leave::share`], or the end of this process.
    pub(super) fn alone(&self) -> Result<(), &'static str> {
        const OTHER: &str = "Another Zack window is open. Close it, then restart to update";
        let (Some(f), Some(turn)) = (&self.here, &self.turn) else {
            return Err("Zack cannot write to its data folder, so it does not update itself");
        };
        let done = match turn.try_lock() {
            Ok(()) => {
                let _ = f.unlock();
                let done = f.try_lock();
                if done.is_err() {
                    let _ = f.try_lock_shared();
                }
                let _ = turn.unlock();
                done
            }
            Err(why) => Err(why),
        };
        done.map_err(|why| match why {
            TryLockError::WouldBlock => OTHER,
            TryLockError::Error(_) => {
                "Zack cannot see whether another window is open, so it does not update"
            }
        })
    }
    pub(super) fn share(&self) {
        if let (Some(f), Some(turn)) = (&self.here, &self.turn) {
            // Whoever has the turn gives it back at once.
            let _ = turn.lock();
            let _ = f.unlock();
            if let Err(e) = f.try_lock_shared() {
                tracing::warn!("another Zack is updating: {e}");
            }
            let _ = turn.unlock();
        }
    }
}

static ENTERED: Mutex<Option<Leave>> = Mutex::new(None);
static AWAITED: AtomicBool = AtomicBool::new(false);

/// Notes whether the updater started this process and waits for its window. On Windows it names a folder
/// for the answer, elsewhere a pipe, and [`rune::handoff`] takes that away.
pub(super) fn boot() {
    let name = if cfg!(windows) {
        "RUNE_READY_DIR"
    } else {
        "RUNE_UPDATE_READY_FD"
    };
    let set = std::env::var_os(name).is_some_and(|v| !v.is_empty());
    AWAITED.store(set, Ordering::Relaxed);
}
/// Differs once an update has put another program there.
fn stamp(program: &Path) -> Option<(u64, SystemTime)> {
    let file = std::fs::metadata(program).ok()?;
    Some((file.len(), file.modified().ok()?))
}

/// Before a window opens and before this process claims its workspace: nothing opens while an update
/// replaces the program. False if it did: then the one that is there now was started instead. An error is
/// a sentence for the person.
pub(super) fn enter(dir: Option<&Path>) -> Result<bool, String> {
    let image = std::env::var_os("APPIMAGE").map(PathBuf::from);
    let program = image.or_else(|| std::env::current_exe().ok());
    let program = program.unwrap_or_default();
    let before = stamp(&program);
    let leave = Leave::enter(dir, AWAITED.load(Ordering::Relaxed), PATIENCE)?;
    if stamp(&program) != before {
        let mut other = std::process::Command::new(&program);
        let started = other.args(std::env::args_os().skip(1)).spawn();
        return started
            .map(|_| false)
            .map_err(|e| format!("{}: {e}", program.display()));
    }
    *ENTERED.lock().unwrap_or_else(|e| e.into_inner()) = Some(leave);
    Ok(true)
}
pub(super) fn entered() -> Leave {
    let mut entered = ENTERED.lock().unwrap_or_else(|e| e.into_inner());
    entered.take().unwrap_or_default()
}
/// In the updater's own process, which outlives the window that started it: from before the swap until
/// the new version runs, nothing opens.
pub(super) fn hold(dir: &Path) -> Result<(), String> {
    let lock = open(dir, "open").map_err(|e| format!("{}: {e}", dir.display()))?;
    // On Linux the old window waits until the new version is in place, and has the lock until then.
    // Everywhere else it is gone before the swap, so the lock has to be here first.
    if cfg!(target_os = "linux") {
        std::thread::spawn(move || {
            let _ = lock.lock();
            // The end of the process gives it back.
            std::mem::forget(lock);
        });
        return Ok(());
    }
    take(&lock, 2 * PATIENCE)?;
    std::mem::forget(lock);
    Ok(())
}
fn take(lock: &File, patience: Duration) -> Result<(), String> {
    let start = Instant::now();
    while let Err(e) = lock.try_lock() {
        if start.elapsed() > patience {
            return Err(format!("another Zack window is open: {e}"));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

/// Every typed word on this disk, or what to tell the person.
pub(super) fn save(s: &mut State) -> Result<(), String> {
    s.hear();
    let done = s.keep_text();
    // What the store or the server refused is typed text again, and may still fit on the disk.
    let done = if s.hear() { s.keep_text() } else { done };
    // An undo is no text and does not come back, so nothing is promised about it.
    let done = done.map_err(|e| format!("{e} The window stays open until it is saved."));
    s.refused.take().map_or(done, Err)
}

/// The window stays and says why.
fn stay(s: &mut State, why: String, tx: &mut Tx) -> Option<u64> {
    super::links::front(s, None);
    s.say(why, ToastAct::None);
    s.arm(tx);
    s.shell.leave.said = s.toast.as_ref().map(|t| t.id);
    s.shell.leave.said
}
/// True if the message on screen is the one that said why the window stays.
pub(super) fn spoke(s: &State) -> bool {
    let shown = s.toast.as_ref().map(|t| t.id);
    shown.is_some() && shown == s.shell.leave.said
}
/// A warning is worth what it says. Any edit, another dialog or the end of the message ends it.
pub(super) fn poll(s: &mut State) -> bool {
    let Some(w) = &s.shell.leave.warning else {
        return false;
    };
    let shown = s.toast.as_ref().is_some_and(|t| t.id == w.toast);
    let same = s.unsent().as_ref() == Some(&w.text);
    if shown && same {
        return false;
    }
    s.shell.leave.warning = None;
    if shown {
        s.toast = None;
    }
    shown
}

/// `App::on_quit_request_with_reason`. Also when the system logs out: it asks, and takes a no.
pub(crate) fn quit(s: &mut State, reason: QuitReason, tx: &mut Tx) -> QuitResponse {
    // Ends a warning that is about something else by now.
    poll(s);
    let before = s.shell.leave.warning.take();
    let again = if reason.is_update() {
        "Restart"
    } else {
        "Quit"
    };
    if let Err(e) = save(s) {
        // The disk may have room in a moment. Only when nothing works on it any more is staying
        // pointless, and then the text in the dialogs decides.
        if !s.live.as_ref().is_some_and(|l| l.gone()) {
            stay(s, e, tx);
            return QuitResponse::Defer;
        }
    }
    let Some(text) = s.unsent() else {
        return QuitResponse::Quit;
    };
    if before.is_some_and(|w| w.way == reason && w.text == text) {
        return QuitResponse::Quit;
    }
    let why = format!(
        "Your {} not sent. {again} again to discard it.",
        text.words()
    );
    s.shell.leave.warning = stay(s, why, tx).map(|toast| Warning {
        way: reason,
        text,
        toast,
    });
    QuitResponse::Defer
}

/// The red button on macOS. The window only hides, so text in dialogs is safe. Edits still go to the
/// disk: nobody expects a hidden window to hold anything back.
pub(super) fn hide(s: &mut State, tx: &mut Tx) -> CloseResponse {
    match save(s) {
        Err(e) if !s.live.as_ref().is_some_and(|l| l.gone()) => {
            stay(s, e, tx);
            CloseResponse::Defer
        }
        _ => CloseResponse::Close,
    }
}

/// The updater and the system end a process with a signal, which no window hook hears of.
pub(super) fn on_signal(app: AppHandle<State>) {
    #[cfg(unix)]
    std::thread::spawn(move || {
        use tokio::signal::unix::{SignalKind, signal};
        let mut rt = tokio::runtime::Builder::new_current_thread();
        let Ok(rt) = rt.enable_io().build() else {
            return;
        };
        rt.block_on(async {
            let Ok(mut end) = signal(SignalKind::terminate()) else {
                return;
            };
            end.recv().await;
            app.update(|s: &mut State, tx: &mut Tx| {
                let _ = save(s);
                tx.quit();
            });
            // A second one does not wait for a window that hangs.
            end.recv().await;
            std::process::exit(143);
        });
    });
    #[cfg(not(unix))]
    let _ = app;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::Act;
    use rune::TextEdit;

    const STAY: QuitResponse = QuitResponse::Defer;
    const GO: QuitResponse = QuitResponse::Quit;

    #[test]
    fn unsent_text_asks_once() {
        for (reason, word) in [
            (QuitReason::User, "Quit again"),
            (QuitReason::Update, "Restart again"),
            // The system asks as well, and an answer costs nobody a text.
            (QuitReason::SessionEnd, "Quit again"),
        ] {
            let (mut s, mut tx) = (State::mock(), Tx::default());
            assert_eq!(quit(&mut s, reason, &mut tx), GO);
            s.run(Act::New("Mine".into()), &mut tx);
            assert_eq!(quit(&mut s, reason, &mut tx), STAY);
            let said = s.toast.as_ref().unwrap().text.clone();
            assert!(
                said.contains("new issue is not") && said.contains(word),
                "{said}"
            );
            // A hidden window keeps it.
            assert_eq!(hide(&mut s, &mut tx), CloseResponse::Close);
            assert_eq!(quit(&mut s, reason, &mut tx), GO);
        }
    }
    /// The warning was about one text. It never gives another one away, however fast somebody is.
    #[test]
    fn a_warning_covers_only_the_text_it_was_about() {
        let user = QuitReason::User;
        type Change = fn(&mut State, &mut Tx);
        let changes: [(&str, Change); 7] = [
            ("another issue", |s, tx| {
                s.run(Act::CloseOverlay, tx);
                s.run(Act::New("DraftBravo".into()), tx);
            }),
            ("a project instead", |s, tx| {
                s.run(Act::CloseOverlay, tx);
                s.run(Act::NewProject, tx);
                s.draft.title = TextEdit::new("DraftAlpha");
            }),
            ("one more letter", |s, _| {
                s.draft.title = TextEdit::new("DraftAlphas");
            }),
            ("a longer description", |s, _| {
                s.draft.desc = TextEdit::new("With more to it");
            }),
            ("a comment as well", |s, _| {
                s.comment = TextEdit::new("And this");
            }),
            ("the message is gone", |s, _| s.toast = None),
            ("another message", |s, _| s.say("Hello", ToastAct::None)),
        ];
        for (what, change) in changes {
            let (mut s, mut tx) = (State::mock(), Tx::default());
            s.run(Act::New("DraftAlpha".into()), &mut tx);
            assert_eq!(quit(&mut s, user, &mut tx), STAY);
            change(&mut s, &mut tx);
            assert_eq!(quit(&mut s, user, &mut tx), STAY, "{what}");
            assert!(s.unsent().is_some(), "{what}");
            // That was a warning of its own.
            assert_eq!(quit(&mut s, user, &mut tx), GO, "{what}");
        }
        // The same text typed anew is a new text, once the window saw it gone.
        let (mut s, mut tx) = (State::mock(), Tx::default());
        s.run(Act::New("DraftAlpha".into()), &mut tx);
        assert_eq!(quit(&mut s, user, &mut tx), STAY);
        s.run(Act::DropDraft, &mut tx);
        s.poll(0.0, &mut tx);
        super::super::poll(&mut s, 0.0, &mut tx);
        let said = &s.toast.as_ref().unwrap().text;
        assert_eq!(
            said, "Draft discarded",
            "it still offers to quit without it"
        );
        s.run(Act::New("DraftAlpha".into()), &mut tx);
        assert_eq!(quit(&mut s, user, &mut tx), STAY);
    }
    /// Quitting, an update and the end of the session are three things. A yes to one is none to the
    /// others.
    #[test]
    fn a_warning_covers_only_the_way_out_it_was_about() {
        use QuitReason::{SessionEnd, Unknown, Update, User};
        let all = [User, Update, SessionEnd, Unknown];
        for first in all {
            for then in all.into_iter().filter(|r| *r != first) {
                let (mut s, mut tx) = (State::mock(), Tx::default());
                s.run(Act::New("DraftAlpha".into()), &mut tx);
                assert_eq!(quit(&mut s, first, &mut tx), STAY);
                assert_eq!(quit(&mut s, then, &mut tx), STAY, "{first:?} {then:?}");
                assert_eq!(quit(&mut s, then, &mut tx), GO, "{first:?} {then:?}");
            }
        }
    }
    #[test]
    fn a_warning_names_everything_that_would_be_lost() {
        let (mut s, mut tx) = (State::mock(), Tx::default());
        s.comment = TextEdit::new("Half a thought");
        s.run(Act::New("Mine".into()), &mut tx);
        assert_eq!(quit(&mut s, QuitReason::User, &mut tx), STAY);
        let said = &s.toast.as_ref().unwrap().text;
        assert!(
            said.contains("new issue and comment are not sent"),
            "{said}"
        );
    }
    #[test]
    fn open_editors_are_handed_over() {
        let (mut s, mut tx) = (State::mock(), Tx::default());
        s.run(Act::Open("Z-42".into()), &mut tx);
        s.title_edit = TextEdit::new("Renamed while leaving");
        assert_eq!(quit(&mut s, QuitReason::User, &mut tx), QuitResponse::Quit);
        assert_eq!(s.db.issue("Z-42").unwrap().title, "Renamed while leaving");
        s.run(Act::OpenPage("payments".into()), &mut tx);
        s.wiki.title = TextEdit::new("Money");
        s.wiki_titled(&mut tx);
        assert_eq!(hide(&mut s, &mut tx), CloseResponse::Close);
        assert_eq!(s.db.page("payments").unwrap().name, "Money");
    }
    struct Dir(std::path::PathBuf);
    impl Dir {
        fn new() -> Self {
            Self(std::env::temp_dir().join(format!("zack-leave-{}", uuid::Uuid::new_v4())))
        }
        fn enter(&self, handed: bool, wait: u64) -> Result<Leave, String> {
            Leave::enter(Some(&self.0), handed, Duration::from_millis(wait))
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    #[test]
    fn a_program_that_was_replaced_is_another_one() {
        let dir = Dir::new();
        std::fs::create_dir_all(&dir.0).unwrap();
        let (here, new) = (dir.0.join("zack-app"), dir.0.join("new"));
        std::fs::write(&here, "1.0.1").unwrap();
        let before = stamp(&here);
        assert!(before.is_some() && before == stamp(&here));
        std::fs::write(&new, "1.0.0 again").unwrap();
        std::fs::rename(new, &here).unwrap();
        assert_ne!(before, stamp(&here));
    }
    #[test]
    fn an_update_waits_for_other_windows() {
        let dir = Dir::new();
        let one = dir.enter(false, 0).unwrap();
        assert!(one.alone().is_ok());
        one.share();
        let two = dir.enter(false, 0).unwrap();
        for w in [&one, &two] {
            assert!(w.alone().unwrap_err().contains("Another Zack window"));
        }
        // Another thread starts a program just now, and the child still has a copy of our files.
        let copy = two.here.as_ref().unwrap().try_clone().unwrap();
        drop(two);
        assert!(one.alone().is_ok());
        drop(copy);
    }
    /// Two windows, two buttons, one moment. Nobody updates, and nobody ends up without a lock.
    #[test]
    fn two_restarts_at_once_leave_both_windows_with_their_lock() {
        let dir = Dir::new();
        let both = [(); 2].map(|()| dir.enter(false, 0).unwrap());
        for _ in 0..200 {
            let at_once = std::sync::Barrier::new(2);
            std::thread::scope(|s| {
                for w in &both {
                    s.spawn(|| {
                        at_once.wait();
                        assert!(w.alone().is_err());
                    });
                }
            });
            // Each of them alone still keeps an update away.
            for w in &both {
                let update = open(&dir.0, "open").unwrap();
                assert!(update.try_lock().is_err());
                w.here.as_ref().unwrap().unlock().unwrap();
                let other = both.iter().find(|o| !std::ptr::eq(*o, w)).unwrap();
                assert!(update.try_lock().is_err(), "a window without its lock");
                w.share();
                drop(update);
                assert!(other.here.is_some());
            }
        }
    }
    #[test]
    fn the_updater_has_the_lock_or_does_nothing() {
        let dir = Dir::new();
        let window = dir.enter(false, 0).unwrap();
        let lock = open(&dir.0, "open").unwrap();
        assert!(take(&lock, Duration::from_millis(50)).is_err());
        drop(window);
        take(&lock, Duration::from_secs(5)).unwrap();
        assert!(dir.enter(false, 50).is_err());
    }
    #[test]
    fn nothing_opens_while_an_update_runs() {
        let dir = Dir::new();
        let old = dir.enter(false, 0).unwrap();
        old.alone().unwrap();
        // Somebody starts Zack. It waits, and says so if that takes too long.
        assert!(dir.enter(false, 150).unwrap_err().contains("being updated"));
        // The new version is part of the update.
        assert!(dir.enter(true, 0).is_ok());
        std::thread::scope(|s| {
            let start = s.spawn(|| dir.enter(false, 20_000).is_ok());
            std::thread::sleep(Duration::from_millis(150));
            assert!(!start.is_finished());
            drop(old);
            assert!(start.join().unwrap());
        });
    }
    #[test]
    fn a_lock_nobody_can_open_stops_updates_and_not_the_app() {
        let dir = Dir::new();
        std::fs::create_dir_all(dir.0.join("open")).unwrap();
        let start = Instant::now();
        let here = dir.enter(false, 20_000).unwrap();
        assert!(start.elapsed() < Duration::from_secs(5));
        assert!(here.alone().unwrap_err().contains("data folder"));
    }
}
