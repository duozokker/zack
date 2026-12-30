//! No fallback store. In particular, never accept a library's in-memory mock on an unsupported OS.
use super::{Error, Unavailable};
use std::time::Duration;

const LIMIT: Duration = Duration::from_secs(2);

enum Action<'a> {
    Check,
    Read,
    Write(&'a [u8]),
    Delete,
}
const SERVICE: &str = "zack-profile";

#[cfg(target_os = "linux")]
fn apply(account: &str, action: Action) -> Result<Option<Vec<u8>>, ()> {
    // Drop the operation on timeout. A detached writer could resume after the lock is gone.
    async_io::block_on(futures_lite::future::or(
        async { request(account, action).await.map_err(|_| ()) },
        async {
            async_io::Timer::after(LIMIT).await;
            Err(())
        },
    ))
}

#[cfg(target_os = "linux")]
async fn request(
    account: &str,
    action: Action<'_>,
) -> Result<Option<Vec<u8>>, secret_service::Error> {
    use secret_service::{EncryptionType, Error, SecretService};
    use std::collections::HashMap;

    // Use the persistent default collection only. Never ask a headless caller to unlock it.
    let service = SecretService::connect(EncryptionType::Dh).await?;
    let collection = service.get_default_collection().await?;
    collection.ensure_unlocked().await?;
    let attrs = HashMap::from([("service", SERVICE), ("account", account)]);
    match action {
        Action::Check => {}
        Action::Write(bytes) => {
            collection
                .create_item(
                    zack_i18n::t!("credentials.label"),
                    attrs,
                    bytes,
                    true,
                    "application/json",
                )
                .await?;
        }
        Action::Read | Action::Delete => {
            let items = collection.search_items(attrs).await?;
            if items.is_empty() {
                // Only an empty search on an unlocked collection proves absence.
                collection.ensure_unlocked().await?;
                return Ok(None);
            }
            let [item] = items.as_slice() else {
                return Err(Error::NoResult);
            };
            item.ensure_unlocked().await?;
            if matches!(action, Action::Read) {
                return item.get_secret().await.map(Some);
            }
            item.delete().await?;
        }
    }
    Ok(Some(vec![]))
}

#[cfg(any(target_os = "macos", windows))]
fn apply(account: &str, action: Action) -> Result<Option<Vec<u8>>, ()> {
    use zeroize::Zeroizing;
    let account = account.to_owned();
    let action = match action {
        Action::Check => Action::Check,
        Action::Read => Action::Read,
        Action::Delete => Action::Delete,
        Action::Write(bytes) => {
            let bytes = Zeroizing::new(bytes.to_vec());
            return bounded(move || native(&account, Action::Write(&bytes)));
        }
    };
    bounded(move || native(&account, action))
}

#[cfg(any(target_os = "macos", windows))]
fn bounded(
    run: impl FnOnce() -> Result<Option<Vec<u8>>, keyring::Error> + Send + 'static,
) -> Result<Option<Vec<u8>>, ()> {
    use std::sync::{Mutex, mpsc};
    // Native APIs are synchronous. Never start another call behind a stalled one after its deadline.
    static ACCESS: Mutex<()> = Mutex::new(());
    let (tx, rx) = mpsc::channel();
    let started = std::time::Instant::now();
    std::thread::Builder::new()
        .spawn(move || {
            while started.elapsed() < LIMIT {
                if let Ok(_guard) = ACCESS.try_lock() {
                    let _ = tx.send(run().map_err(|_| ()));
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        })
        .map_err(|_| ())?;
    rx.recv_timeout(LIMIT).map_err(|_| ())?
}

#[cfg(any(target_os = "macos", windows))]
fn native(account: &str, action: Action) -> Result<Option<Vec<u8>>, keyring::Error> {
    let entry = keyring::Entry::new(SERVICE, account)?;
    match action {
        Action::Check => match entry.get_secret() {
            Err(keyring::Error::NoEntry) | Ok(_) => {}
            Err(error) => return Err(error),
        },
        Action::Read => {
            return match entry.get_secret() {
                Err(keyring::Error::NoEntry) => Ok(None),
                result => result.map(Some),
            };
        }
        Action::Write(bytes) => entry.set_secret(bytes)?,
        Action::Delete => match entry.delete_credential() {
            Err(keyring::Error::NoEntry) => return Ok(None),
            result => result?,
        },
    }
    Ok(Some(vec![]))
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn apply(_: &str, _: Action) -> Result<Option<Vec<u8>>, ()> {
    Err(())
}

pub fn check() -> Result<(), Error> {
    apply("availability", Action::Check)
        .map(|_| ())
        .map_err(|_| super::Setup)
}
pub fn get(account: &str) -> Result<Vec<u8>, Error> {
    apply(account, Action::Read)
        .map_err(|_| Unavailable)?
        .ok_or(super::Missing)
}
pub fn put(account: &str, bytes: &[u8]) -> Result<(), Error> {
    apply(account, Action::Write(bytes))
        .map(|_| ())
        .map_err(|_| Unavailable)
}
pub fn delete(account: &str) -> Result<(), Error> {
    apply(account, Action::Delete)
        .map(|_| ())
        .map_err(|_| Unavailable)
}
