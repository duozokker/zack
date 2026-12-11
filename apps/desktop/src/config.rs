use crate::i18n::messages;
use reqwest::Url;
use serde::{Deserialize, Serialize};
use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

#[derive(Clone, Serialize, Deserialize)]
pub struct Config {
    pub url: String,
    pub token: String,
    pub id: String,
    /// The token is the app's own session (`token.app-session`), which may pair and approve
    /// agents. Sign-ins from before it hold a personal token: false.
    #[serde(default)]
    pub app: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Storage {
    Keyring,
    File(Config),
}

fn path() -> Result<PathBuf, String> {
    dir()
        .map(|p| p.join("desktop-session.json"))
        .map_err(|_| messages::desktop_app_credential_storage_failure().into())
}

/// Zack's own folder in the platform's configuration directory.
pub fn dir() -> io::Result<PathBuf> {
    let directory = if cfg!(target_os = "windows") {
        env::var_os("LOCALAPPDATA").map(PathBuf::from) // i18n-ignore: platform configuration path
    } else if cfg!(target_os = "macos") {
        env::var_os("HOME").map(|p| PathBuf::from(p).join("Library/Application Support")) // i18n-ignore: platform configuration path
    } else {
        env::var_os("XDG_CONFIG_HOME")
            .filter(|p| !p.is_empty())
            .map(PathBuf::from)
            .or_else(|| env::var_os("HOME").map(|p| PathBuf::from(p).join(".config"))) // i18n-ignore: platform configuration path
    };
    directory
        .map(|p| p.join("zack"))
        .ok_or(io::ErrorKind::NotFound.into())
}

fn keyring() -> Result<keyring::Entry, keyring::Error> {
    keyring::Entry::new(crate::APP_ID, "desktop-session")
}

fn storage(path: &Path) -> Result<Option<Storage>, String> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|_| messages::desktop_app_credential_storage_failure().into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(messages::desktop_app_credential_storage_failure().into()),
    }
}

/// Readable by this user only: 0600 on Linux and macOS. On Windows the file sits in the
/// user's own `%LOCALAPPDATA%`, whose ACL admits only that user (and SYSTEM), and holds
/// only the keyring marker: Windows always keeps the session in the Credential Manager.
fn write_private(path: &Path, storage: &Storage) -> io::Result<()> {
    let directory = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(directory)?;
    let mut file = tempfile::NamedTempFile::new_in(directory)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.as_file()
            .set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    serde_json::to_writer(&mut file, storage)?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    Ok(())
}

pub fn server_url(input: &str) -> Result<String, String> {
    let url = Url::parse(input.trim()).map_err(|_| messages::desktop_app_invalid_server_address())?;
    let loopback = url.host_str().is_some_and(|host| {
        host == "localhost"
            || host
                .trim_matches(['[', ']'])
                .parse::<std::net::IpAddr>()
                .is_ok_and(|ip| ip.is_loopback())
    });
    if (url.scheme() != "https" && !(url.scheme() == "http" && loopback))
        || url.host().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.path() != "/"
    {
        return Err(messages::desktop_app_server_address_help().into());
    }
    Ok(url.as_str().trim_end_matches('/').into())
}

pub fn default_url() -> String {
    env::var("ZACK_URL")
        .ok()
        .filter(|url| !url.trim().is_empty())
        .or_else(|| option_env!("ZACK_DEFAULT_URL").map(str::to_owned))
        .unwrap_or_default()
}

#[cfg(target_os = "linux")]
fn can_use_file(error: &keyring::Error) -> bool {
    match error {
        keyring::Error::PlatformFailure(_) => true,
        // keyring 3.6 wraps a missing default collection, a locked collection and a
        // dismissed prompt as NoStorageAccess. Only NoResult means no collection.
        keyring::Error::NoStorageAccess(cause) => matches!(
            cause.downcast_ref::<dbus_secret_service::Error>(),
            Some(dbus_secret_service::Error::NoResult)
        ),
        _ => false,
    }
}

impl Config {
    // Each also takes the entry an earlier build kept the session in (`carry_over`), if any.
    pub fn load() -> Result<Option<Self>, String> {
        Self::load_at(&path()?, keyring(), crate::carry_over::old_session())
    }

    pub fn save(&self) -> Result<(), String> {
        self.save_at(&path()?, keyring(), crate::carry_over::old_session())
    }

    pub fn remove(&self) -> Result<(), String> {
        Self::remove_at(&path()?, keyring(), crate::carry_over::old_session())
    }

    fn load_at(path: &Path, entry: keyring::Result<keyring::Entry>, old: Option<keyring::Entry>) -> Result<Option<Self>, String> {
        match storage(path)? {
            Some(Storage::File(config)) => Ok(Some(config)),
            Some(Storage::Keyring) => match entry.and_then(|entry| crate::carry_over::session(&entry, old.as_ref())) {
                Ok(Some(data)) => serde_json::from_str(&data)
                    .map(Some)
                    .map_err(|_| messages::desktop_app_credential_storage_failure().into()),
                Ok(None) | Err(keyring::Error::NoEntry) => Ok(None),
                Err(_) => Err(messages::desktop_app_credential_storage_failure().into()),
            },
            None => Ok(None),
        }
    }

    fn save_at(&self, path: &Path, entry: keyring::Result<keyring::Entry>, old: Option<keyring::Entry>) -> Result<(), String> {
        crate::carry_over::forget(old.as_ref());
        let data = serde_json::to_string(self).map_err(|_| messages::desktop_app_credential_storage_failure())?;
        let entry = entry.map_err(|_| messages::desktop_app_credential_storage_failure())?;
        match entry.set_password(&data) {
            Ok(()) => {
                if write_private(path, &Storage::Keyring).is_err() {
                    let _ = entry.delete_credential();
                    return Err(messages::desktop_app_credential_storage_failure().into());
                }
            }
            #[cfg(target_os = "linux")]
            Err(error) if can_use_file(&error) => {
                write_private(path, &Storage::File(self.clone())).map_err(|_| messages::desktop_app_credential_storage_failure())?;
            }
            Err(_) => return Err(messages::desktop_app_credential_storage_failure().into()),
        }
        Ok(())
    }

    fn remove_at(path: &Path, entry: keyring::Result<keyring::Entry>, old: Option<keyring::Entry>) -> Result<(), String> {
        crate::carry_over::forget(old.as_ref());
        if matches!(storage(path)?, Some(Storage::Keyring)) {
            match entry.and_then(|entry| entry.delete_credential()) {
                Ok(()) | Err(keyring::Error::NoEntry) => {}
                Err(_) => return Err(messages::desktop_app_credential_storage_failure().into()),
            }
        }
        match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(_) => Err(messages::desktop_app_credential_storage_failure().into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn file_fallback_distinguishes_missing_collection_from_denied_access() {
        use dbus_secret_service::Error;
        use keyring::secret_service::decode_error;

        assert!(can_use_file(&decode_error(Error::NoResult)));
        assert!(!can_use_file(&decode_error(Error::Locked)));
        assert!(!can_use_file(&decode_error(Error::Prompt)));
        assert!(can_use_file(&keyring::Error::PlatformFailure(Box::new(
            io::Error::from(io::ErrorKind::NotConnected),
        ))));
    }

    #[cfg(unix)]
    #[test]
    fn session_file_is_readable_by_the_user_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("zack").join("desktop-session.json");
        let config = Config {
            url: "https://zack.example".into(),
            token: "zk_test".into(),
            id: "t".into(),
            app: true,
        };
        write_private(&path, &Storage::File(config)).unwrap();
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn a_sign_in_from_before_the_app_session_holds_a_personal_token() {
        let old: Config =
            serde_json::from_str(r#"{"url":"https://zack.example","token":"zk_x","id":"i"}"#)
                .unwrap();
        assert!(!old.app);
    }

    #[test]
    fn native_credential_store_round_trip() {
        if std::env::var("ZACK_TEST_KEYRING").as_deref() != Ok("1") {
            return;
        }
        let account = format!("release-test-{}", std::process::id());
        let entry = keyring::Entry::new(crate::APP_ID, &account).unwrap();
        entry.set_password("local-test").unwrap();
        let password = entry.get_password();
        let deleted = entry.delete_credential();
        assert_eq!(password.unwrap(), "local-test");
        deleted.unwrap();
        assert!(matches!(entry.get_password(), Err(keyring::Error::NoEntry)));
    }

    fn signed_in(token: &str) -> Config {
        Config { url: "https://zack.example".into(), token: token.into(), id: "i".into(), app: true }
    }

    #[test]
    fn signing_out_removes_an_old_entry_too_and_the_next_start_is_signed_out() {
        use crate::carry_over::tests::Stand;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("desktop-session.json");
        let old_session = serde_json::to_string(&signed_in("zk_old")).unwrap();
        // A carry-over that couldn't remove the old entry left both behind.
        let (new, stuck) = (Stand::with(&old_session), Stand::with(&old_session));
        write_private(&path, &Storage::Keyring).unwrap();
        Config::remove_at(&path, Ok(new.entry()), Some(stuck.entry())).unwrap();
        assert_eq!((new.value(), stuck.value()), (None, None));
        assert!(Config::load_at(&path, Ok(new.entry()), Some(stuck.entry())).unwrap().is_none());
        // Without an old entry, signing out works as before.
        Config::remove_at(&path, Ok(new.entry()), Some(Stand::default().entry())).unwrap();
    }

    #[test]
    fn signing_in_removes_an_old_entry_first() {
        use crate::carry_over::tests::Stand;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("desktop-session.json");
        let (new, old) = (Stand::default(), Stand::with(&serde_json::to_string(&signed_in("zk_old")).unwrap()));
        signed_in("zk_new").save_at(&path, Ok(new.entry()), Some(old.entry())).unwrap();
        assert_eq!(old.value(), None);
        let loaded = Config::load_at(&path, Ok(new.entry()), Some(old.entry())).unwrap().unwrap();
        assert_eq!(loaded.token, "zk_new");
    }

    #[test]
    fn only_sends_credentials_over_https_or_loopback() {
        assert_eq!(
            server_url(" https://zack.example/ ").unwrap(),
            "https://zack.example"
        );
        assert!(server_url("http://[::1]:4325").is_ok());
        assert!(server_url("http://localhost:4325/").is_ok());
        assert!(server_url("http://localhost.example:4325").is_err());
        assert!(server_url("https://zack.example/?token=secret").is_err());
        assert!(server_url("https://user@zack.example").is_err());
    }
}
