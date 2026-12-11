mod feed;
mod install;

use crate::i18n::messages;
use crate::{State, desktop, state::Screen};
use feed::{Error, Feed};
use rune::{Tx, WakeKey};
use serde::{Deserialize, Serialize};
use std::{
    io::Write,
    path::{Path, PathBuf},
    process::ChildStdin,
    sync::{
        OnceLock,
        mpsc::{self, Receiver},
    },
};

pub const VERSION: &str = match option_env!("ZACK_DESKTOP_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};

const FEED_URL: Option<&str> = match option_env!("ZACK_DOWNLOADS_URL") {
    Some(value) if !value.is_empty() => Some(value),
    _ => None,
};
const FEED_KEY: Option<&str> = match option_env!("ZACK_UPDATE_PUBLIC_KEY") {
    Some(value) if !value.is_empty() => Some(value),
    _ => None,
};
const CHECK_INTERVAL: f64 = 4.0 * 60.0 * 60.0;
const FOCUS_INTERVAL: f64 = 5.0 * 60.0;
const CHECK_WAKE: WakeKey = WakeKey::new(72);
const RESTART_WAKE: WakeKey = WakeKey::new(73);
static PIPE: OnceLock<ChildStdin> = OnceLock::new();
static RESUMING: OnceLock<Option<PathBuf>> = OnceLock::new();

pub fn command() -> Option<bool> {
    let mut args = std::env::args_os().skip(1);
    match args.next()?.to_str()? {
        "--version" => {
            println!("{VERSION}");
            Some(true)
        }
        "--finish-update" => {
            let success = match (args.next(), args.next(), args.next()) {
                (Some(exe), Some(target), Some(expected)) => {
                    expected.to_str().is_some_and(|expected| {
                        install::finish(Path::new(&exe), Path::new(&target), expected).is_ok()
                    })
                }
                _ => false,
            };
            Some(success)
        }
        _ => None,
    }
}

fn resume_dir() -> Option<&'static Path> {
    RESUMING.get_or_init(install::resume_dir).as_deref()
}

// The packaging smoke build uses a throwaway key and loopback feed. Release builds
// never accept this test driver, even when the process inherits its environment.
fn integration_marker() -> Option<PathBuf> {
    (option_env!("ZACK_UPDATE_INTEGRATION") == Some("1")
        && FEED_URL.is_some_and(|url| url.starts_with("http://127.0.0.1:")))
    .then(|| std::env::var_os("ZACK_UPDATE_TEST_READY").map(PathBuf::from))
    .flatten()
}

pub fn mark_ready() {
    if let Some(path) = resume_dir() {
        install::ready(path.into());
        if let Some(marker) = integration_marker() {
            let _ = std::fs::write(marker, format!("{VERSION}\n{}", std::process::id()));
        }
    }
}

#[derive(Default, Deserialize, Serialize)]
pub struct Resume {
    view: String,
    panel: Option<u32>,
    settings: bool,
    board: bool,
    table: bool,
    archive: bool,
}

impl Resume {
    fn from_state(state: &State) -> Self {
        use crate::views::projects::Tab;
        let view = match state.model.screen {
            Screen::Project => {
                let slug = state.model.project.as_deref().unwrap_or_default();
                let suffix = match state.projects.tab {
                    Tab::Tasks => "",
                    Tab::Timeline => "/timeline",
                    Tab::Graph => "/graph",
                };
                format!("projekt/{slug}{suffix}")
            }
            Screen::Wiki => match state.wiki.current() {
                Some(slug) => format!("wiki/{slug}"),
                _ => "wiki".into(),
            },
            Screen::Alle if state.model.graph => "alle/graph".into(),
            screen => screen.key().into(),
        };
        Self {
            view,
            panel: state.panel.as_ref().map(|panel| panel.task.num),
            settings: state.settings.is_some(),
            board: state.model.board,
            table: state.model.table,
            archive: state.project_archive_open(),
        }
    }

    pub fn load() -> Option<Self> {
        install::load_resume(resume_dir()?)
    }

    pub fn apply(self, state: &mut State, tx: &mut Tx) {
        if let Some(target) = desktop::parse_link(&format!("zack://{}", self.view)) {
            state.go_to(target, tx);
        }
        state.model.board = self.board;
        state.model.table = self.table;
        if self.archive {
            state.open_project_archive();
        }
        if let Some(num) = self.panel {
            state.open_task(num, tx);
        }
        if self.settings {
            state.open_settings(tx);
        }
    }
}

enum Reply {
    Available(String),
    Ready(Option<install::Staged>),
    Current,
    Failed(Error),
}

#[derive(Default)]
pub struct Updater {
    pub version: Option<String>,
    pub error: Option<&'static str>,
    pub status: Status,
    job: Option<Receiver<Reply>>,
    staged: Option<install::Staged>,
    last_check: Option<f64>,
    restart: Option<(crate::ExitWait, install::Staged)>,
    check_on_focus: bool,
}

#[derive(Default, PartialEq, Eq)]
pub enum Status {
    #[default]
    Idle,
    Preparing,
    Ready,
    Manual,
    Restarting,
}

impl Updater {
    pub fn new() -> Self {
        let mut state = Self::default();
        if resume_dir().is_some_and(install::failed) {
            state.error = Some(
                messages::desktop_update_rollback(),
            );
            state.last_check = Some(0.0);
        }
        state
    }

    fn check(&mut self, clock: f64, waker: rune::Waker) {
        if self.job.is_some() || self.status == Status::Restarting {
            return;
        }
        let (Some(base), Some(key), Some(platform)) = (FEED_URL, FEED_KEY, feed::platform()) else {
            return;
        };
        let staged_version = matches!(self.status, Status::Ready | Status::Manual)
            .then(|| self.version.clone())
            .flatten();
        let (sender, receiver) = mpsc::channel();
        self.job = Some(receiver);
        self.last_check = Some(clock);
        std::thread::spawn(move || {
            let reply = |value| {
                let _ = sender.send(value);
                waker();
            };
            let result = (|| {
                let feed = Feed::new(base, key)?;
                let Some(release) = feed.check(VERSION, platform)? else {
                    return Ok(Reply::Current);
                };
                if staged_version.as_deref() == Some(&release.version) {
                    return Ok(Reply::Current);
                }
                reply(Reply::Available(release.version.clone()));
                Ok(Reply::Ready(install::stage(&feed, &release)?))
            })();
            reply(result.unwrap_or_else(Reply::Failed));
        });
    }

    pub fn window_closed(&mut self) {
        self.check_on_focus = true;
    }

    pub fn resumed(&mut self, clock: f64, waker: Option<&rune::Waker>) {
        let reopening = std::mem::take(&mut self.check_on_focus);
        if let Some(waker) = waker
            && (reopening
                || self
                    .last_check
                    .is_none_or(|last| clock - last >= FOCUS_INTERVAL))
        {
            self.check(clock, waker.clone());
        }
    }

    pub fn poll(&mut self, clock: f64, waker: Option<&rune::Waker>, tx: &mut Tx) -> bool {
        if self.status == Status::Restarting || FEED_KEY.is_none() || FEED_URL.is_none() {
            return false;
        }
        if let Some(waker) = waker
            && self
                .last_check
                .is_none_or(|last| clock >= last + CHECK_INTERVAL)
        {
            self.check(clock, waker.clone());
        }
        if let Some(last) = self.last_check {
            tx.wake_at_key(CHECK_WAKE, last + CHECK_INTERVAL);
        }
        let mut changed = false;
        while let Some(Ok(reply)) = self.job.as_ref().map(Receiver::try_recv) {
            match reply {
                Reply::Available(version) => {
                    self.version = Some(version);
                    self.error = None;
                    self.staged = None;
                    self.status = Status::Preparing;
                    changed = true;
                }
                Reply::Ready(staged) => {
                    self.status = if staged.is_some() {
                        Status::Ready
                    } else {
                        Status::Manual
                    };
                    self.staged = staged;
                    self.job = None;
                    changed = true;
                }
                Reply::Current => self.job = None,
                Reply::Failed(error) => {
                    self.job = None;
                    if matches!(error, Error::Offline) && self.status != Status::Preparing {
                        continue;
                    }
                    self.error = Some(error.message());
                    if self.status == Status::Preparing {
                        self.status = Status::Idle;
                    }
                    changed = true;
                }
            }
        }
        changed
    }
}

impl State {
    pub fn download_page(&mut self, tx: &mut Tx) {
        if let Some(origin) = self.origin() {
            self.open_url(&format!("{origin}/desktop-app"), tx);
        }
    }

    #[cfg(test)]
    pub(crate) fn stage_missing_archive_for_test(&mut self) {
        self.update.status = Status::Ready;
        self.update.staged = Some(install::missing_archive_fixture());
    }

    pub fn restart_for_update(&mut self, tx: &mut Tx) {
        match self.update.status {
            Status::Manual => self.download_page(tx),
            Status::Ready => {
                if self.has_exit_draft() {
                    self.update.error =
                        Some(messages::desktop_update_save_before_restart());
                    return;
                }
                let Some(staged) = self.update.staged.take() else {
                    return;
                };
                self.update.error = None;
                self.update.status = Status::Restarting;
                self.update.job = None;
                let at = tx.clock() + 0.18;
                self.update.restart = Some((crate::ExitWait { after: at, save_deadline: None }, staged));
                tx.wake_at_key(RESTART_WAKE, at);
            }
            _ => {}
        }
    }

    pub fn poll_update(&mut self, clock: f64, tx: &mut Tx) -> bool {
        if self.mock.is_some() {
            return false;
        }
        let mut changed = self.update.poll(clock, self.waker.as_ref(), tx);
        if self.update.status == Status::Ready && integration_marker().is_some() {
            self.restart_for_update(tx);
            changed = true;
        }
        if let Some((mut wait, staged)) = self.update.restart.take() {
            let already_waiting = self.wiki_exit_waiting_for_uploads();
            let Some(ready) = self.poll_exit(&mut wait, clock, RESTART_WAKE, tx) else {
                self.update.restart = Some((wait, staged));
                return changed || already_waiting != self.wiki_exit_waiting_for_uploads();
            };
            if !ready {
                self.update.staged = Some(staged);
                self.update.status = Status::Ready;
                self.update.error =
                    Some(messages::desktop_update_save_before_restart());
                return true;
            }
            let resumed = Resume::from_state(self);
            let result = install::handoff(staged, &resumed)
                .ok()
                .and_then(|mut pipe| {
                    pipe.write_all(&[1]).ok()?;
                    PIPE.set(pipe).ok()?;
                    Some(())
                });
            if result.is_some() {
                tx.quit();
            } else {
                self.update.status = Status::Idle;
                self.update.error = Some(Error::Install.message());
            }
            changed = true;
        }
        changed
    }
}
