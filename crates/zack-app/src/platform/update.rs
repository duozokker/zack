//! Signed updates, through rune-update. The app checks a small signed file on GitHub, downloads a
//! newer version in the background, verifies it and offers one button: Restart to update. Nothing
//! restarts by itself. A copy that cannot replace itself, such as one in a folder of the system or
//! one that was only unpacked, looks too and offers the page of the new version in the same place.
//!
//! A build without a public key never checks. That is every build outside the release workflow.
use super::bench;
use crate::state::{State, ToastAct};
use rune::{AppHandle, QuitReason, Tx};
use rune_update::apply::ApplyHostConfig;
use rune_update::config::UpdaterConfig;
use rune_update::engine::UpdateEngine;
use rune_update::feed::{CheckCtx, Feed, FeedOutcome, StaticJsonFeed, compare_semver};
use rune_update::hooks::{DefaultHooks, UpdateHooks};
use rune_update::machine::{Target, View};
use rune_update::model::{
    InstallKind, LinuxPkgKind, TargetArch, TargetOs, TargetPlatform, UpdateError,
};
use rune_update::platform::{Platform, Report};
use rune_update::service::{Answer, QuitDecision, QuitRequester, Ticket, UpdaterService};
use rune_update::store::{ApplyFailureKind, FailedApply, FileUpdateStore, StoreData, UpdateStore};
use rune_update::transport::UreqTransport;
use rune_update::trust::{TrustPolicy, check_monotonic_sequence};
use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};
use zack_proto::fork::Held;

/// The Ed25519 key that signs releases, base64. The release workflow takes it from
/// `scripts/desktop/update-key.pub`, and only if it holds the other half too.
const KEY: Option<&str> = option_env!("ZACK_UPDATE_PUBLIC_KEY");
/// One release of its own that is no version. Its only file is replaced by every published one, see
/// `scripts/desktop/publish-feed.py`. An installed app keeps this address for good, so it must not
/// depend on which release GitHub calls "Latest": other things in this repository are released too.
const FEED: &str = "https://github.com/duozokker/zack/releases/download/app-updates/latest.json";
/// Where this build looks. Only `scripts/desktop/prove-update.py` builds with another address.
fn feed() -> &'static str {
    option_env!("ZACK_UPDATE_FEED").unwrap_or(FEED)
}
/// Names in the signed file. Another app's release never fits.
pub const APP: &str = "zack";
pub const ARTIFACT: &str = "desktop";
pub const CHANNEL: &str = "stable";
const EVERY: Duration = Duration::from_secs(4 * 60 * 60);

/// Where a person gets that version by hand.
fn page(version: &str) -> String {
    format!("https://github.com/duozokker/zack/releases/tag/v2-desktop-{version}")
}

/// `zack-app --version`. The updater runs a new version with it before it trusts it.
pub fn version() -> String {
    format!("{APP} {} ({CHANNEL})", super::VERSION)
}

/// `scripts/desktop/prove-update.py`: check at once, and restart as soon as a version is ready.
/// Development builds only.
fn proof() -> bool {
    cfg!(debug_assertions) && std::env::var_os("ZACK_UPDATE_PROOF").is_some()
}

fn key(text: Option<&str>) -> Option<[u8; 32]> {
    use base64::Engine as _;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(text?.trim())
        .ok()?;
    bytes.try_into().ok()
}
/// The kind of package this copy is, as the feed names it. An AppImage and an unpacked folder on one
/// device are two things: other files, other digests, another state.
fn kind() -> &'static str {
    if std::env::var_os("APPIMAGE").is_some() {
        "linux-x86_64-appimage"
    } else if cfg!(target_os = "linux") {
        "linux-x86_64-zst"
    } else {
        here().map_or("unknown", TargetPlatform::target_key)
    }
}
fn here() -> Option<TargetPlatform> {
    let os = TargetOs::current()?;
    Some(TargetPlatform {
        os,
        arch: TargetArch::current()?,
        install: match os {
            TargetOs::Macos => InstallKind::MacosApp,
            TargetOs::Windows => InstallKind::WindowsBundle,
            TargetOs::Linux if std::env::var_os("APPIMAGE").is_some() => {
                InstallKind::Linux(LinuxPkgKind::AppImage)
            }
            TargetOs::Linux => InstallKind::Linux(LinuxPkgKind::Unpacked),
        },
    })
}
pub(super) fn dir() -> Option<PathBuf> {
    Some(crate::app::data_dir()?.join("updates").join(kind()))
}
fn config() -> UpdaterConfig {
    let mut c = UpdaterConfig::new(super::NAME, super::VERSION)
        .with_user_agent(concat!("zack-app/", env!("CARGO_PKG_VERSION")))
        .with_trust(TrustPolicy {
            ed25519_public_keys: key(KEY).into_iter().collect(),
            // A signed feed from last month is still signed. It must not count again.
            enforce_monotonic_sequence: true,
            ..TrustPolicy::default()
        });
    c.app_slug = APP.into();
    c.bundle_id = super::APP_ID.into();
    c.updates_dir = dir();
    c.gui_exe_names = vec!["zack-app".into(), "zack-app.exe".into()];
    // The CLI ships next to the app and keeps running through an update.
    c.excluded_sibling_binaries = vec!["zack".into(), "zack.exe".into()];
    c.initial_delay = Duration::from_secs(if proof() { 1 } else { 20 });
    c.check_interval = EVERY;
    c
}
#[cfg(target_os = "linux")]
pub(super) fn linux() -> rune_update::linux::LinuxUpdateConfig {
    rune_update::linux::LinuxUpdateConfig::from_updater(&config())
        // The folder it installs to and the name of the binary inside.
        .with_package_name("zack-app")
        .with_version_banner_prefix(APP)
        .with_url_scheme(super::SCHEME)
        .with_wm_class(super::APP_ID)
        .with_appimage_inner_bin(Some("zack-app".into()))
}
/// What the Windows installer registers: Start menu, Apps & features, the name on notifications.
#[cfg(windows)]
pub(super) fn product() -> rune_update::win_install::ProductSpec {
    rune_update::win_install::ProductSpec::new(
        super::NAME,
        super::APP_ID,
        "zack-app.exe",
        super::VERSION,
    )
    .with_folder(r"Zack\app")
    // What stays after an uninstall is no reason to refuse the folder.
    .with_allowed_existing_exes(vec![super::owned::RECORD.into()])
    .with_app_artifact(APP, ARTIFACT)
    .with_channels(CHANNEL, CHANNEL)
    .with_publisher("Zack")
    .with_homepage("https://github.com/duozokker/zack")
    .with_protected_data_dirs(crate::app::data_dir().into_iter().collect())
    // Rune would take the links from whoever has them, also after an update. `desk` does it.
    .with_scheme("")
}
/// Whether a `zack:` link leads to an installed Zack.
pub(super) fn answers_links() -> bool {
    #[cfg(windows)]
    {
        let root = rune_update::win_install::installed_root(&product());
        root.is_some_and(|root| super::desk::leads_to(&root))
    }
    #[cfg(not(windows))]
    true
}

/// Steps of an installer or a running update, which are this same binary with a flag. They exit.
pub(super) fn boot() {
    super::install::boot();
    let host = ApplyHostConfig::new(crate::app::data_dir);
    #[cfg(target_os = "linux")]
    let host = host.with_linux(linux);
    #[cfg(windows)]
    let host = host.with_windows(|| rune_update::windows::supervisor::SupervisorConfig {
        product: Some(product()),
        ..Default::default()
    });
    rune_update::apply::run_if_asked_with(host);
}

/// The highest release this device has seen, for this kind of package: the number of its feed and
/// its version. Reading, comparing and writing are one step, also between two copies of Zack that
/// check at the same moment.
struct Seen {
    file: FileUpdateStore,
    lock: PathBuf,
    /// The release in the feed that is being checked. It counts once its signature was good.
    named: Mutex<Option<(u64, String)>>,
}
impl Seen {
    fn new(dir: &Path) -> Self {
        Self {
            file: FileUpdateStore::new(dir.join("store.json")),
            lock: dir.join("store.lock"),
            named: Mutex::default(),
        }
    }
    fn alone<T>(&self, act: impl FnOnce() -> Result<T, UpdateError>) -> Result<T, UpdateError> {
        let held = || {
            std::fs::create_dir_all(self.lock.parent().unwrap_or(Path::new("")))?;
            let file = super::owned::lock_file(&self.lock)?;
            file.lock()?;
            Ok(Held::new(file))
        };
        let _held = held().map_err(|e: std::io::Error| UpdateError::io(e.to_string()))?;
        // What cannot be read is put aside, or Zack would never update itself again. A version below
        // the installed one is no update anyway.
        let aside = |path: &Path| std::fs::rename(path, path.with_extension("broken"));
        if self.file.load().is_err() {
            let _ = aside(self.file.path());
        }
        if self.floor().is_err() {
            let _ = aside(&self.newest());
        }
        act()
    }
    fn newest(&self) -> PathBuf {
        self.lock.with_file_name("newest")
    }
    /// The highest version so far.
    fn floor(&self) -> Result<Option<String>, UpdateError> {
        match std::fs::read_to_string(self.newest()) {
            Ok(v) if compare_semver(&v, &v).is_some() => Ok(Some(v)),
            Ok(_) => Err(UpdateError::io("the newest version is not readable")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(UpdateError::io(e.to_string())),
        }
    }
    /// Notes the version of a feed that counts from now on. Refuses one below an earlier version,
    /// whatever number its feed has.
    fn raise(&self, version: &str) -> Result<(), UpdateError> {
        let order = match self.floor()? {
            Some(old) => compare_semver(version, &old),
            None => compare_semver(version, version).map(|_| Ordering::Greater),
        };
        match order {
            Some(Ordering::Greater) => super::owned::put(&self.newest(), version.as_bytes())
                .map_err(|e| UpdateError::io(e.to_string())),
            Some(Ordering::Equal) => Ok(()),
            _ => Err(UpdateError::verification(format!(
                "{version} is older than a version this device was offered"
            ))),
        }
    }
    /// Whether no higher version came up since, also in another copy of Zack.
    fn still(&self, version: &str) -> bool {
        let floor = self.alone(|| self.floor());
        let floor = floor.inspect_err(|e| tracing::warn!("no update: {e}"));
        floor.is_ok_and(|old| {
            old.is_none_or(|old| compare_semver(version, &old).is_some_and(Ordering::is_ge))
        })
    }
    /// Changes whenever another version is noted.
    fn stamp(&self) -> Option<SystemTime> {
        std::fs::metadata(self.newest()).ok()?.modified().ok()
    }
}
/// The feed, which tells the store which version it is about.
struct Named(StaticJsonFeed, Arc<Seen>);
impl Feed for Named {
    fn id(&self) -> &str {
        self.0.id()
    }
    fn check(&self, ctx: &CheckCtx<'_>) -> Result<FeedOutcome, UpdateError> {
        // A download comes next, and the updater clears its folder with it.
        if let Some(what) = bench::since() {
            return Err(UpdateError::io(format!("{} is in the way", what.display())));
        }
        let found = self.0.check(ctx)?;
        // Before it is downloaded again, whoever asks.
        if let FeedOutcome::Available(c) = &found
            && failed(self.1.load()?.failed_apply.as_ref()) == Some(&c.offer.version)
        {
            return Ok(FeedOutcome::UpToDate);
        }
        let named = match &found {
            FeedOutcome::Available(c) => {
                Some((c.offer.sequence.unwrap_or(0), c.offer.version.clone()))
            }
            _ => None,
        };
        *self.1.named.lock().unwrap_or_else(|e| e.into_inner()) = named;
        Ok(found)
    }
    fn external_artifact_url(&self, ctx: &CheckCtx<'_>, target: &str) -> Option<String> {
        self.0.external_artifact_url(ctx, target)
    }
}
impl UpdateStore for Seen {
    fn load(&self) -> Result<StoreData, UpdateError> {
        self.alone(|| self.file.load())
    }
    fn save(&self, data: &StoreData) -> Result<(), UpdateError> {
        self.modify(&mut |now| {
            *now = data.clone();
            true
        })
        .map(drop)
    }
    fn modify(&self, f: &mut dyn FnMut(&mut StoreData) -> bool) -> Result<bool, UpdateError> {
        self.alone(|| {
            let mut back = Ok(());
            let done = self.file.modify(&mut |data| {
                let before = data.sequences_by_channel.clone();
                let changed = f(data);
                back = before.iter().try_for_each(|(channel, old)| {
                    let new = data.sequences_by_channel.get(channel);
                    let (n, digest) = new.map_or((0, ""), |s| (s.last_sequence, &*s.last_digest));
                    check_monotonic_sequence(Some(old), n, digest).map(drop)
                });
                // The signature was good and the number counts from here on, so the version does too.
                // It is on the disk first: a number without its version would let an older one in.
                let named = self.named.lock().unwrap_or_else(|e| e.into_inner()).clone();
                if changed
                    && back.is_ok()
                    && data.sequences_by_channel != before
                    && let Some((n, version)) = named
                    && data
                        .sequences_by_channel
                        .values()
                        .any(|s| s.last_sequence == n)
                {
                    back = self.raise(&version);
                }
                changed && back.is_ok()
            })?;
            back.map(|()| done)
        })
    }
}

/// Looks for a new version and leaves the rest to the person.
struct ByHand(Arc<UpdateEngine>);
impl Platform for ByHand {
    fn version(&self) -> &str {
        super::VERSION
    }
    fn check(&self) -> Result<Option<Target>, String> {
        let here = here().ok_or("there are no packages for this system")?;
        let found = self.0.check_feed_required(here, &[kind()]);
        Ok(match found.map_err(|e| e.to_string())? {
            FeedOutcome::Available(c) => Some(Target::External {
                url: page(&c.offer.version),
                version: c.offer.version,
            }),
            _ => None,
        })
    }
    fn stage(&self, _: Report<'_>) -> Result<(), String> {
        Err("this copy does not replace itself".into())
    }
    fn install(&self) -> Result<(), String> {
        self.stage(&|_, _, _| {})
    }
    fn external(&self) -> bool {
        true
    }
}

/// The updater for how this copy was installed.
fn platform(exe: &Path, config: &UpdaterConfig) -> Option<Arc<dyn Platform>> {
    let dir = config.updates_dir.as_ref()?;
    let feed = StaticJsonFeed::new(feed()).with_expected_identity(APP, ARTIFACT, CHANNEL);
    let seen = Arc::new(Seen::new(dir));
    // Before there is an updater, because it clears its folder as soon as there is one.
    let work = match super::install::app(exe).filter(|_| may_replace(exe)) {
        Some(app) => bench::set_up(dir, &app),
        None => None,
    };
    let mut config = config.clone();
    config.updates_dir = work.clone();
    let engine = Arc::new(UpdateEngine::new(
        config.clone(),
        Arc::new(Named(feed, seen.clone())),
        Arc::new(UreqTransport::new()),
        seen,
    ));
    bench::runs(&engine);
    let in_place = work.and_then(|_| in_place(exe, &config, engine.clone()));
    Some(in_place.unwrap_or_else(|| Arc::new(ByHand(engine))))
}
/// Only a copy that was installed is replaced, and only where the updater finds nothing that it would
/// take for its own. Whether the copy is still whole is looked at once there is a new version.
fn may_replace(exe: &Path) -> bool {
    let one = cfg!(target_os = "macos") || std::env::var_os("APPIMAGE").is_some();
    (one || super::install::root(exe).is_some()) && super::install::alone(exe).is_none()
}
fn in_place(
    exe: &Path,
    config: &UpdaterConfig,
    engine: Arc<UpdateEngine>,
) -> Option<Arc<dyn Platform>> {
    let hooks: Arc<dyn UpdateHooks> = Arc::new(DefaultHooks);
    #[cfg(target_os = "macos")]
    return Some(Arc::new(rune_update::macos::MacPlatform::with_engine(
        exe,
        config.clone(),
        rune_update::macos::MacUpdateConfig::default(),
        engine,
        hooks,
    )?));
    #[cfg(target_os = "linux")]
    {
        let _ = config;
        let linux = rune_update::linux::Linux::with_engine(exe, linux(), engine, hooks)?;
        Some(Arc::new(linux))
    }
    #[cfg(windows)]
    {
        let _ = config;
        let options = rune_update::windows::WindowsOptions {
            product: Some(product()),
            ..Default::default()
        };
        Some(rune_update::windows::WindowsPlatform::with_engine(
            exe,
            engine,
            Some(hooks),
            options,
        )?)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    {
        let _ = (exe, config, engine, hooks);
        None
    }
}

/// A newer version, and what the button does about it.
#[derive(Clone, Debug, PartialEq)]
pub enum Offer {
    /// It is here and checked. Restart into it.
    Restart(String),
    /// This copy cannot replace itself. Open the page to download it.
    Download(String),
}
impl Offer {
    pub fn version(&self) -> &str {
        let (Self::Restart(v) | Self::Download(v)) = self;
        v
    }
}

/// What a closer look at a new version said.
#[derive(Clone, Debug, PartialEq)]
enum Verdict {
    /// This device was offered a higher one before.
    Old,
    Good,
    /// This copy is not what was installed. The sentence says why.
    ByHand(String),
}
/// Reads every file of this copy, so not on the thread that draws.
fn look(version: &str) -> Verdict {
    if !dir().is_some_and(|d| Seen::new(&d).still(version)) {
        return Verdict::Old;
    }
    bench::unpacked();
    let whole = std::env::current_exe().map_err(|e| e.to_string());
    let whole = whole.and_then(|exe| super::install::whole(&exe));
    match whole.and_then(|()| bench::why().map_or(Ok(()), Err)) {
        Ok(()) => Verdict::Good,
        Err(why) => Verdict::ByHand(why),
    }
}

#[derive(Default)]
pub struct Update {
    service: Option<UpdaterService>,
    app: Option<AppHandle<State>>,
    /// A check somebody asked for. It says how it ended; the others are silent.
    asked: Option<Ticket>,
    install: Option<Ticket>,
    offer: Option<Offer>,
    /// The last version that came up and what is known about it, as of the newest one then.
    judged: Option<(String, Option<SystemTime>, Verdict)>,
    looking: bool,
    /// Somebody asked from the search, which cannot start a check itself.
    pub(crate) wanted: bool,
}
impl Update {
    pub fn offer(&self) -> Option<&Offer> {
        self.offer.as_ref()
    }
    /// Why this copy does not replace itself, if there is a reason a person can do something about.
    pub fn why(&self) -> Option<&str> {
        match &self.judged {
            Some((.., Verdict::ByHand(why))) => Some(why),
            _ => None,
        }
    }
    /// For pictures and tests.
    pub fn pretend(&mut self, offer: Offer) {
        self.offer = Some(offer);
    }
    pub(super) fn start(&mut self, app: AppHandle<State>) {
        if self.service.is_some() || key(KEY).is_none() {
            return;
        }
        let config = config();
        self.app = Some(app.clone());
        let wake = app.clone();
        let quit: QuitRequester = Arc::new(move |_, reply| {
            let reply = Mutex::new(Some(reply));
            let wake = app.clone();
            app.request_quit_then(QuitReason::Update, move |yes| {
                let reply = reply.lock().unwrap_or_else(|e| e.into_inner()).take();
                if let Some(reply) = reply {
                    reply(if yes {
                        QuitDecision::Approved
                    } else {
                        QuitDecision::Cancelled
                    });
                }
                wake.update(|s: &mut State, tx: &mut Tx| {
                    poll(s, tx);
                });
            });
        });
        let made = config.clone();
        // So that the next start still knows which version did not run here.
        let seen = config.updates_dir.as_deref().map(Seen::new);
        self.service = Some(UpdaterService::start(
            &config,
            Box::new(move || platform(&std::env::current_exe().ok()?, &made)),
            seen.map(|s| Arc::new(s) as Arc<dyn UpdateStore>),
            None,
            Some(quit),
            Some(Arc::new(move || {
                wake.update(|s: &mut State, tx: &mut Tx| {
                    poll(s, tx);
                });
            })),
        ));
    }
    pub(super) fn focused(&mut self, yes: bool) {
        if let Some(u) = &mut self.service {
            u.set_app_focused(yes);
        }
    }
    pub(super) fn quitting(&mut self) {
        if let Some(u) = &mut self.service {
            u.quitting();
            bench::stop();
        }
    }
}

/// Check for Updates, in the menu bar and in the search.
pub fn check(s: &mut State, tx: &mut Tx) {
    match &mut s.shell.update.service {
        Some(u) => {
            s.shell.update.asked = Some(u.check());
            say(s, tx, "Checking for updates");
        }
        None => {
            let text = format!("Zack {}. This build does not update itself", super::VERSION);
            say(s, tx, text);
        }
    }
}
/// The button: restarts into the version that waits, or opens its page.
pub fn take(s: &mut State, tx: &mut Tx) {
    match s.shell.update.offer.clone() {
        Some(Offer::Restart(_)) => restart(s, tx),
        Some(Offer::Download(v)) if tx.open_url(&page(&v)).is_err() => {
            say(s, tx, format!("Zack {v} is on github.com/duozokker/zack"));
        }
        Some(Offer::Download(_)) => {
            if let Some(why) = s.shell.update.why().map(String::from) {
                say(s, tx, why);
            }
        }
        None => {}
    }
}
fn restart(s: &mut State, tx: &mut Tx) {
    if s.shell.update.looking {
        return;
    }
    if s.shell.update.service.is_some()
        && let Err(why) = s.shell.leave.alone()
    {
        return say(s, tx, why);
    }
    // No other window can note a version or change this copy now, so what was seen when the button
    // came up is looked at again.
    if let Some(offer) = s.shell.update.offer.clone() {
        examine(&mut s.shell.update, offer.version(), true);
    }
}
/// Looks at a version on a thread of its own, and goes on with [`judge`].
fn examine(up: &mut Update, version: &str, go: bool) {
    let Some(app) = up.app.clone().filter(|_| !up.looking) else {
        return;
    };
    up.looking = true;
    let version = version.to_string();
    std::thread::spawn(move || {
        let stamp = dir().and_then(|d| Seen::new(&d).stamp());
        let verdict = look(&version);
        app.update(move |s: &mut State, tx: &mut Tx| judge(s, (version, stamp, verdict), go, tx));
    });
}
fn judge(s: &mut State, seen: (String, Option<SystemTime>, Verdict), go: bool, tx: &mut Tx) {
    let up = &mut s.shell.update;
    up.looking = false;
    let verdict = seen.2.clone();
    up.judged = Some(seen);
    if go {
        if verdict == Verdict::Good {
            up.install = up.service.as_mut().map(UpdaterService::install);
        } else {
            s.shell.leave.share();
            let up = &mut s.shell.update;
            let words = if let Verdict::ByHand(why) = verdict {
                why
            } else {
                up.asked = up.service.as_mut().map(UpdaterService::check);
                "There is a newer version of Zack. Getting it now".into()
            };
            say(s, tx, words);
        }
    }
    poll(s, tx);
}
fn say(s: &mut State, tx: &mut Tx, text: impl Into<String>) {
    s.say(text, ToastAct::None);
    s.arm(tx);
}
/// The version that was here and did not start. Only one above it is news.
fn failed(last: Option<&FailedApply>) -> Option<&String> {
    let last = last.filter(|f| f.kind == ApplyFailureKind::ReplacementCrashed)?;
    let newer = compare_semver(&last.version, super::VERSION) == Some(Ordering::Greater);
    newer.then_some(&last.version)
}
/// What a check somebody asked for ended with, in words.
fn outcome(v: &View) -> Option<String> {
    Some(match v {
        View::UpToDate | View::Idle => format!("Zack {} is the newest version", super::VERSION),
        View::Downloading(v) => format!("Downloading Zack {v}"),
        // The button in the sidebar says what comes next, a restart or a download.
        View::Ready(v) | View::Installed(v) | View::DownloadRequired(v) => {
            format!("Zack {v} is ready")
        }
        View::Disabled => "This copy of Zack cannot look for updates".into(),
        View::Error(e) => {
            tracing::warn!("update check: {e}");
            "Could not check for updates. Try again later".into()
        }
        View::Starting | View::Checking | View::Installing(_) => return None,
    })
}

/// Takes the worker's news. True if the screen changed.
pub(super) fn poll(s: &mut State, tx: &mut Tx) -> bool {
    if std::mem::take(&mut s.shell.update.wanted) {
        check(s, tx);
    }
    let spoke = super::leave::spoke(s);
    let up = &mut s.shell.update;
    let Some(u) = &mut up.service else {
        return false;
    };
    u.poll();
    if proof() {
        println!("update: {:?}", u.snapshot().state);
    }
    let why = u.take_apply_error();
    let back = failed(u.failed_apply()).map(|v| {
        let here = super::VERSION;
        format!("Zack {v} did not start, so you still have {here}")
    });
    let mut words = why.and(back.clone());
    if let Some(Answer::Checked(v)) = up.asked.and_then(|t| u.take_answer(t)) {
        up.asked = None;
        words = back.filter(|_| v == View::UpToDate).or_else(|| outcome(&v));
    }
    if let Some(Answer::Installed(done)) = up.install.and_then(|t| u.take_answer(t)) {
        up.install = None;
        if let Err(e) = done {
            tracing::warn!("update not installed: {e}");
            tx.cancel_quit();
            s.shell.leave.share();
            // Unsent text is the reason, and the window just said so.
            if !spoke {
                words = Some("The update could not be installed. Zack keeps running".into());
            }
        }
    }
    let ready = match &u.snapshot().state {
        View::Ready(v) | View::Installing(v) => Some((v.clone(), true)),
        View::DownloadRequired(v) => Some((v.clone(), false)),
        _ => None,
    };
    let handing = u.take_handoff_quit();
    let relaunches = u.relaunches();
    let mut unknown = None;
    let offer = ready.and_then(|(v, here)| {
        // Another copy of Zack may have seen a higher one meanwhile.
        let stamp = dir().and_then(|d| Seen::new(&d).stamp());
        match &up.judged {
            Some((of, at, verdict)) if *of == v && *at == stamp => match verdict {
                Verdict::Old => None,
                Verdict::Good if here => Some(Offer::Restart(v)),
                _ => Some(Offer::Download(v)),
            },
            _ => {
                unknown = Some(v);
                None
            }
        }
    });
    if let Some(v) = unknown {
        examine(up, &v, false);
    }
    let changed = offer != up.offer;
    up.offer = offer;
    let fresh = proof() && changed && up.install.is_none();
    if fresh {
        println!("offer: {:?} {:?}", up.offer, up.why());
    }
    let fresh = fresh && matches!(up.offer, Some(Offer::Restart(_)));
    if handing {
        if relaunches {
            tx.relaunch();
        } else {
            tx.quit();
        }
    }
    if fresh {
        restart(s, tx);
    }
    let spoke = words.is_some();
    if let Some(words) = words {
        say(s, tx, words);
    }
    changed | spoke
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_32_bytes_or_none() {
        assert!(key(None).is_none() && key(Some("")).is_none() && key(Some("AAAA")).is_none());
        assert_eq!(
            key(Some(" BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc=\n")),
            Some([7; 32])
        );
    }
    /// An installed app can never be told another address.
    #[test]
    fn the_feed_belongs_to_no_version() {
        assert_eq!(
            FEED,
            "https://github.com/duozokker/zack/releases/download/app-updates/latest.json"
        );
    }
    #[test]
    fn a_build_without_a_key_says_so() {
        let mut s = State::mock();
        check(&mut s, &mut Tx::default());
        assert!(s.toast.unwrap().text.contains("does not update itself"));
        config().validate().unwrap();
    }
    /// The engine asks the store. The store must remember over a restart, for each kind of package,
    /// and must not be talked down by a second copy that read it earlier.
    #[test]
    fn an_older_release_never_counts_again() {
        use rune_update::trust::SequenceState;
        assert!(config().trust.enforce_monotonic_sequence);
        let dir = std::env::temp_dir().join(format!("zack-seen-{}", uuid::Uuid::new_v4()));
        let see = |n: u64, digest: &str| {
            let state = SequenceState {
                last_sequence: n,
                last_digest: digest.into(),
            };
            // A new store each time, as after a restart.
            Seen::new(&dir)
                .modify(&mut |d| d.record_channel_sequence(CHANNEL, CHANNEL, state.clone()))
        };
        let last = || {
            let all = Seen::new(&dir).load().unwrap().sequences_by_channel;
            all[CHANNEL].last_sequence
        };
        see(7, "aa").unwrap();
        let early = Seen::new(&dir).load().unwrap();
        // Once more is fine, higher is news.
        see(7, "aa").unwrap();
        see(9, "bb").unwrap();
        assert!(see(8, "cc").is_err(), "a lower sequence");
        assert!(see(9, "cc").is_err(), "the same sequence, another file");
        assert!(Seen::new(&dir).save(&early).is_err(), "an old copy");
        assert_eq!(last(), 9);
        // The rest of the state still moves.
        Seen::new(&dir).write_ready("2.0.0").unwrap();
        assert_eq!(last(), 9);
        // Many at once: whoever is late does not win.
        std::thread::scope(|all| {
            for n in 10..30 {
                all.spawn(move || see(n, "dd"));
            }
        });
        assert_eq!(last(), 29);
        // Another kind of package keeps its own count.
        let other = Seen::new(&dir.join("other")).load().unwrap();
        assert!(other.sequences_by_channel.is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }
    /// Two copies of Zack on one device, and a feed that goes back to an older version.
    #[test]
    fn a_version_counts_with_the_feed_that_named_it() {
        use rune_update::trust::SequenceState;
        let dir = std::env::temp_dir().join(format!("zack-named-{}", uuid::Uuid::new_v4()));
        // What the engine does once the signature of a feed was good.
        let accept = |of: &Seen, n: u64, version: &str| {
            *of.named.lock().unwrap() = Some((n, version.into()));
            let state = SequenceState {
                last_sequence: n,
                last_digest: version.into(),
            };
            of.modify(&mut |d| d.record_channel_sequence(CHANNEL, CHANNEL, state.clone()))
        };
        let (a, b) = (Seen::new(&dir), Seen::new(&dir));
        accept(&a, 7, "0.2.0").unwrap();
        assert!(a.still("0.2.0"));
        let before = a.stamp();
        // The other copy sees 0.3.0. Its download may fail or not, the version was there.
        accept(&b, 8, "0.3.0").unwrap();
        assert!(a.stamp() != before && !a.still("0.2.0") && a.still("0.3.0"));
        // After a restart, 0.2.0 is no news, not even with a higher number in a signed feed.
        let c = Seen::new(&dir);
        assert!(accept(&c, 9, "0.2.0").is_err());
        assert_eq!(
            c.load().unwrap().sequences_by_channel[CHANNEL].last_sequence,
            8
        );
        accept(&c, 9, "0.10.0").unwrap();
        assert!(!c.still("0.9.0") && !c.still("words"));
        // A feed whose signature was bad never gets as far as the store.
        *c.named.lock().unwrap() = Some((10, "9.0.0".into()));
        c.write_ready("0.10.0").unwrap();
        assert!(c.still("0.10.0"));
        // A damaged store costs the count, not the version.
        std::fs::write(c.file.path(), "{ not").unwrap();
        assert!(accept(&c, 11, "0.9.0").is_err() && accept(&c, 11, "0.11.0").is_ok());
        // Without the version it goes on all the same.
        std::fs::remove_file(c.newest()).unwrap();
        std::fs::create_dir(c.newest()).unwrap();
        assert!(accept(&c, 12, "0.12.0").is_ok() && !c.still("0.11.0"));
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn a_copy_that_was_not_installed_is_not_replaced() {
        let exe = std::env::current_exe().unwrap();
        assert!(!may_replace(&exe));
        assert!(page("0.3.0").ends_with("/releases/tag/v2-desktop-0.3.0"));
    }
    #[test]
    fn a_check_ends_in_plain_words() {
        for v in [
            View::UpToDate,
            View::DownloadRequired("2.0.0".into()),
            View::Ready("2.0.0".into()),
            View::Error("dns: 0x7f".into()),
        ] {
            let text = outcome(&v).unwrap();
            assert!(!text.contains("0x7f") && text.len() < 60, "{text}");
        }
        assert!(outcome(&View::Checking).is_none());
    }
}
