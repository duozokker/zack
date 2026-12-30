//! Private profile files and the lock shared by the CLI, daemon and stdio MCP processes.
mod credentials;

use crate::{
    dir::{Access, Accounts, Dir},
    door::own,
    error::{Context, Error, Result},
    os,
    receipt::Receipt,
};
use serde::{Deserialize, Serialize};
use std::{
    fs::{File, TryLockError},
    path::{Path, PathBuf},
    time::Duration,
};
use tokio::time::Instant;
use zack_proto::{Id, Seq, Time, fork::Held};
use zeroize::{Zeroize, Zeroizing};

/// Longer than one refresh with its retries, so waiters outlast a slow winner.
const LOCK_WAIT: Duration = Duration::from_secs(90);

#[derive(Clone, Serialize, Deserialize)]
pub struct Profile {
    pub profile_id: String,
    pub origin: String,
    pub label: String,
    pub workspace_id: Id,
    pub actor_id: Id,
    pub connection_id: Id,
    /// Absent in profiles written before keyring support.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential_store: Option<zack_credentials::Storage>,
    pub access_token: String,
    pub refresh_token: String,
    pub token_expires_at: Time,
    pub proof_private_key_b64: String,
    pub proof_public_key_b64: String,
    /// Reserved for a local replica. Neither prime nor signal delivery moves it.
    pub replica_seq: Seq,
    pub briefing_seq: Seq,
    pub signal_seq: Seq,
    /// First attempt of a refresh whose outcome is still unknown. The server replays a lost
    /// reply only for a short time, so later processes need to know when it began.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_unknown_since: Option<Time>,
}
impl Drop for Profile {
    fn drop(&mut self) {
        self.access_token.zeroize();
        self.refresh_token.zeroize();
        self.proof_private_key_b64.zeroize();
    }
}
impl Profile {
    /// Legacy API tokens have no OAuth grant or installation key.
    pub fn api_token(&self) -> bool {
        self.refresh_token.is_empty() && self.access_token.starts_with("zk_")
    }
    pub fn signed_in(&self) -> bool {
        !self.refresh_token.is_empty()
    }
    /// Ends the sign-in at the server. The access token does it when there is no other.
    pub fn last_token(&self) -> Option<&str> {
        let tokens = [&*self.refresh_token, &*self.access_token];
        tokens.into_iter().find(|t| !t.is_empty())
    }
    pub fn clear_credentials(&mut self) {
        self.access_token.zeroize();
        self.refresh_token.zeroize();
        self.refresh_unknown_since = None;
    }
    /// Clears the old strings before their memory is released.
    pub fn replace_credentials(&mut self, access: String, refresh: String, expires_at: Time) {
        self.clear_credentials();
        self.access_token = access;
        self.refresh_token = refresh;
        self.token_expires_at = expires_at;
    }
}

/// Ids look like `zack-example-org-1a2b3c4d`.
pub fn new_profile_id(origin: &str) -> String {
    let host = origin.split("://").last().unwrap_or("zack");
    let mut slug: String = host
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .take(24)
        .collect();
    slug = slug.trim_matches('-').into();
    if slug.is_empty() {
        slug = "zack".into();
    }
    format!("{slug}-{:08x}", rand::random::<u32>())
}
pub fn valid_profile_id(id: &str) -> bool {
    id.len() <= 40
        && id.rsplit_once('-').is_some_and(|(slug, tail)| {
            !slug.is_empty()
                && slug
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
                && tail.len() == 8
                && tail
                    .bytes()
                    .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        })
}

/// Both directories are checked and opened once. Everything below goes through these handles,
/// so replacing a directory at their path later has no effect on this store.
#[derive(Clone)]
pub struct Store {
    root: Dir,
    profiles: Dir,
    closed: Vec<PathBuf>,
    made: Vec<PathBuf>,
    pub file_store: bool,
}
/// Released when dropped or when the process dies, so a crash never leaves it stale.
pub struct Lock {
    file: Held,
    dir: Dir,
}
impl Lock {
    /// The directory that holds the locked file.
    pub fn dir(&self) -> &Dir {
        &self.dir
    }
}
/// The right to change one profile. It reads and writes in the directory of its lock file,
/// whatever is at that path by now.
pub struct ProfileLock {
    lock: Lock,
    id: String,
    file_store: bool,
}
impl ProfileLock {
    pub fn dir(&self) -> &Dir {
        self.lock.dir()
    }
    pub fn load(&self) -> Result<Profile> {
        load(self.dir(), &self.id, zack_credentials::open)
    }
    pub(crate) fn load_for_setup(&self) -> Result<Profile> {
        load(self.dir(), &self.id, zack_credentials::open_for_setup)
    }
    pub fn save(&self, profile: &Profile) -> Result<()> {
        self.write(profile, true)
    }
    pub(crate) fn save_existing(&self, profile: &Profile) -> Result<()> {
        self.write(profile, false)
    }
    fn write(&self, profile: &Profile, new: bool) -> Result<()> {
        if profile.profile_id != self.id {
            return Err(Error::invalid("This lock belongs to another profile."));
        }
        save(self.dir(), profile, self.file_store, new)
    }
}

const PROFILE: &str = "profile.json";
fn unknown(id: &str) -> Error {
    Error::invalid(format!("Unknown profile {id:?}."))
}
/// The uninstaller checks the shape without needing to unlock the keyring again.
pub(crate) fn is_profile(bytes: &[u8]) -> bool {
    let Ok(mut value) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        return false;
    };
    if value["credential_store"]["keyring"].is_string() {
        for k in ["access_token", "refresh_token", "proof_private_key_b64"] {
            value[k] = "".into();
        }
    }
    serde_json::from_value::<Profile>(value).is_ok()
}
fn load(
    dir: &Dir,
    id: &str,
    open: fn(&mut serde_json::Value) -> Result<(), zack_credentials::Error>,
) -> Result<Profile> {
    let bytes = match dir.read_private(PROFILE) {
        Err(e) if e.is_not_found() => return Err(unknown(id)),
        bytes => bytes?,
    };
    let path = dir.path().join(PROFILE);
    let invalid = || Error::invalid(format!("{} is not a valid profile.", path.display()));
    let mut value: serde_json::Value = serde_json::from_slice(&bytes).map_err(|_| invalid())?;
    if value["profile_id"] != id {
        return Err(Error::invalid(format!(
            "{} belongs to another profile.",
            path.display()
        )));
    }
    open(&mut value).map_err(Error::invalid)?;
    serde_json::from_value(value).map_err(|_| invalid())
}
fn lingering_listener(dir: &Dir, lingers: impl FnOnce() -> bool) -> bool {
    let own = crate::road::trust::Own::load(dir).ok().flatten();
    own.is_some_and(|o| o.lingers || lingers())
}

#[test]
fn a_computer_that_already_lingered_keeps_its_file() {
    use crate::road::trust::{Own, new_secret};
    let own = Own::new(&new_secret(), Id::new_v4(), "https://example.org".into());
    let root = std::env::temp_dir().join(format!("zack-linger-{}", Id::new_v4()));
    let store = Store::open(&root).unwrap();
    let dir = store.home();
    assert!(!lingering_listener(dir, || true));
    assert!(!own.lingers);
    own.save(dir).unwrap();
    assert!(!lingering_listener(dir, || false));
    assert!(lingering_listener(dir, || true));
    std::fs::remove_dir_all(root).unwrap();
}

fn save(dir: &Dir, profile: &Profile, file: bool, new: bool) -> Result<()> {
    let replacing = profile.credential_store.is_none();
    let value = serde_json::json!(profile);
    let profile = if new || !replacing {
        zack_credentials::seal(value, file)
    } else {
        // A lingering listener must still start before anyone unlocks the keyring.
        let lingers = lingering_listener(dir, os::service::lingers);
        zack_credentials::seal_existing(&value, file || lingers)
    }
    .map_err(Error::invalid)?;
    // Sized up front, so growth leaves no stray copy of a token behind.
    let mut bytes = Zeroizing::new(Vec::with_capacity(16 * 1024));
    serde_json::to_writer(&mut *bytes, &profile).map_err(|_| Error::invalid("profile encoding"))?;
    credentials::publish(dir, &profile, &bytes, replacing)
}

/// A path from the environment, if there is one in it.
pub fn var(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}
/// Where the Zack files of this user are.
fn env_root() -> Result<PathBuf> {
    var("ZACK_HOME")
        .or_else(|| var("ZACK_TEST_HOME").map(|h| h.join(".config/zack")))
        .or_else(|| var("XDG_CONFIG_HOME").map(|h| h.join("zack")))
        .or_else(os::zack_folder)
        .ok_or_else(|| Error::invalid(format!("Set {} or ZACK_HOME.", os::HOME)))
}
impl Store {
    pub fn from_env() -> Result<Self> {
        let root = env_root()?;
        let home = [std::env::var_os("ZACK_TEST_HOME"), os::home()];
        match home.into_iter().flatten().find(|h| Path::new(h).is_dir()) {
            Some(home) => Self::open_at_home(root, Path::new(&home), &Accounts::here(), false),
            None => Self::open(root),
        }?
        .noted()
    }
    /// For `zack connect`, see `Dir::trusted_at_home`.
    pub fn from_env_for_setup(home: &Path) -> Result<Self> {
        Self::open_at_home(env_root()?, home, &Accounts::here(), true)?.noted()
    }
    /// Only whoever creates a folder knows that it was not there before.
    fn noted(self) -> Result<Self> {
        if !self.made.is_empty() {
            Receipt::of(&self)?;
        }
        Ok(self)
    }
    pub fn open_at_home(
        root: impl AsRef<Path>,
        home: &Path,
        accounts: &Accounts,
        close: bool,
    ) -> Result<Self> {
        Self::open_in(root.as_ref(), |above| {
            Dir::trusted_at_home(above, home, accounts, close)
        })
    }
    /// Nothing is created or repaired before every directory above has passed.
    pub fn open(root: impl AsRef<Path>) -> Result<Self> {
        Self::open_in(root.as_ref(), |above| Ok((Dir::trusted(above)?, vec![])))
    }
    fn open_in(
        root: &Path,
        walk: impl FnOnce(&Path) -> Result<(Dir, Vec<PathBuf>)>,
    ) -> Result<Self> {
        let path = std::path::absolute(root).at("profile directory")?;
        let (Some(above), Some(name)) = (path.parent(), path.file_name()) else {
            return Err(Error::invalid(format!(
                "{} cannot hold the Zack profiles.",
                path.display()
            )));
        };
        let missing = |p: &&Path| p.symlink_metadata().is_err();
        let made = path.ancestors().take_while(missing).map(Into::into);
        let made = made.collect();
        let (dir, closed) = walk(above)?;
        let root = dir.shown_as(above.into()).private_child(name)?;
        let profiles = root.private_child("profiles")?;
        Ok(Self {
            root,
            profiles,
            closed,
            made,
            file_store: zack_credentials::file_requested(),
        })
    }
    /// Folders above the store that only now nobody but the user can write to.
    pub fn closed(&self) -> &[PathBuf] {
        &self.closed
    }
    /// The store and the folders above it, as far as they were not there before.
    pub fn made(&self) -> &[PathBuf] {
        &self.made
    }
    pub fn root(&self) -> &Path {
        self.root.path()
    }
    /// The handle of the root directory.
    pub fn home(&self) -> &Dir {
        &self.root
    }
    /// For display. Files in there are reached through `profile_dir` or a lock.
    pub fn dir(&self, id: &str) -> Result<PathBuf> {
        if !valid_profile_id(id) {
            return Err(unknown(id));
        }
        Ok(self.profiles.path().join(id))
    }
    pub fn profile_dir(&self, id: &str) -> Result<Dir> {
        if !valid_profile_id(id) {
            return Err(unknown(id));
        }
        match self.profiles.own_child(id) {
            Err(e) if e.is_not_found() => Err(unknown(id)),
            dir => dir,
        }
    }
    fn make_profile_dir(&self, id: &str) -> Result<Dir> {
        if !valid_profile_id(id) {
            return Err(unknown(id));
        }
        self.profiles.private_child(id)
    }
    pub fn socket(&self, id: &str) -> PathBuf {
        self.root().join(format!("daemon-{id}.sock"))
    }
    pub fn list(&self) -> Result<Vec<String>> {
        let mut ids = vec![];
        for name in self.profiles.names()? {
            let Some(id) = name.to_str().filter(|id| valid_profile_id(id)) else {
                continue;
            };
            let found = match self.profiles.child(id) {
                Ok(dir) => dir.entry(PROFILE).is_ok(),
                // Listed, so that loading it says what is wrong.
                Err(_) => self.profiles.entry(id).is_ok_and(|m| m.is_symlink()),
            };
            if found {
                ids.push(id.to_owned());
            }
        }
        ids.sort();
        Ok(ids)
    }
    pub fn load(&self, id: &str) -> Result<Profile> {
        load(&self.profile_dir(id)?, id, zack_credentials::open)
    }
    pub(crate) fn load_for_setup(&self, id: &str) -> Result<Profile> {
        load(&self.profile_dir(id)?, id, zack_credentials::open_for_setup)
    }
    /// For a profile nobody else uses yet. Later changes go through `ProfileLock::save`.
    pub fn save(&self, profile: &Profile) -> Result<()> {
        save(
            &self.make_profile_dir(&profile.profile_id)?,
            profile,
            self.file_store,
            true,
        )
    }
    pub async fn lock(&self, id: &str) -> Result<ProfileLock> {
        loop {
            let dir = self.make_profile_dir(id)?;
            let lock = wait_lock(&dir, "profile.lock", LOCK_WAIT).await?;
            // A directory replaced while waiting would lock out nobody at the current path.
            if self.profiles.holds_dir(id, &dir) {
                return Ok(ProfileLock {
                    lock,
                    id: id.into(),
                    file_store: self.file_store,
                });
            }
        }
    }
    /// Serializes edits to client configs across concurrent `zack connect` runs.
    pub async fn lock_clients(&self) -> Result<Lock> {
        wait_lock(&self.root, "clients.lock", LOCK_WAIT).await
    }
    /// One computer works on one issue, whichever profile it came from. Git can take its time.
    pub async fn lock_runner(&self) -> Result<Lock> {
        let place = self.root.private_child("runner")?;
        wait_lock(&place, "runner.lock", 2 * LOCK_WAIT).await
    }
    /// One agent at a time has the screen of this computer, whichever profile let it in. `None`: another one has it.
    pub fn try_lock_screen(&self) -> Result<Option<Lock>> {
        let place = self.root.private_child("screen")?;
        let name = "desktop.lock";
        let lock = try_lock(&place, place.private_file(name, Access::Lock)?)?.ok();
        Ok(lock.filter(|lock| place.holds(name, &lock.file)))
    }
    /// `None` when another process holds the listener role.
    pub fn try_lock_daemon(&self, id: &str) -> Result<Option<Lock>> {
        let dir = self.make_profile_dir(id)?;
        let name = "daemon.lock";
        let lock = try_lock(&dir, dir.private_file(name, Access::Lock)?)?.ok();
        Ok(lock.filter(|lock| dir.holds(name, &lock.file) && self.profiles.holds_dir(id, &dir)))
    }
    /// Re-reads under the lock, so a cursor write cannot restore rotated tokens.
    pub async fn update(&self, id: &str, change: impl FnOnce(&mut Profile)) -> Result<Profile> {
        let lock = self.lock(id).await?;
        let mut profile = lock.load()?;
        change(&mut profile);
        lock.save_existing(&profile)?;
        Ok(profile)
    }
    pub fn set_default(&self, id: &str) -> Result<()> {
        own::write(&self.root, "default-profile", id.as_bytes())
    }
    pub fn select(&self, explicit: Option<&str>) -> Result<String> {
        if let Some(id) = explicit {
            return self.load(id).map(|p| p.profile_id.clone());
        }
        let ids = self.list()?;
        if let Ok(bytes) = self.root.read_private("default-profile")
            && let Ok(id) = std::str::from_utf8(&bytes)
            && ids.iter().any(|known| known == id)
        {
            return Ok(id.to_owned());
        }
        match ids.as_slice() {
            [] => Err(Error::invalid(
                "No profile yet. Run:\nzack connect --url <address of your Zack server>\nAlready have an API token or a v1 profile? Run zack login --help.",
            )),
            [id] => Ok(id.clone()),
            _ => Err(Error::invalid(format!(
                "Choose a profile with --profile: {}",
                ids.join(", ")
            ))),
        }
    }
}

fn try_lock(dir: &Dir, file: File) -> Result<Result<Lock, File>> {
    match file.try_lock() {
        Ok(()) => Ok(Ok(Lock {
            file: Held::new(file),
            dir: dir.clone(),
        })),
        Err(TryLockError::WouldBlock) => Ok(Err(file)),
        Err(TryLockError::Error(e)) => Err(e).at("profile lock"),
    }
}
/// The lock of a file in a folder of Zack, once whoever has it lets go.
pub async fn wait_lock(dir: &Dir, name: &str, wait: Duration) -> Result<Lock> {
    let mut file = dir.private_file(name, Access::Lock)?;
    let deadline = Instant::now() + wait;
    loop {
        file = match try_lock(dir, file)? {
            // A lock on a file that is no longer at its name excludes nobody.
            Ok(lock) if dir.holds(name, &lock.file) => return Ok(lock),
            Ok(_) => dir.private_file(name, Access::Lock)?,
            Err(file) => file,
        };
        if Instant::now() >= deadline {
            return Err(Error::invalid(format!(
                "Another zack process still holds {}.",
                dir.path().join(name).display()
            )));
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}
