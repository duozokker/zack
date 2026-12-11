//! Takes over the sign-in that earlier builds kept in the system keyring under another identifier.
//! Which identifier that was is set at build time (`ZACK_CARRY_OVER_APP_ID`) by the release build
//! of a line of builds that has such installations. Without it there is nothing to take over and
//! no old entry is read or removed. This module stays as long as a release build sets the variable.
use std::sync::atomic::{AtomicBool, Ordering};

/// The identifier earlier builds used for their keyring service.
const OLD_ID: Option<&str> = match option_env!("ZACK_CARRY_OVER_APP_ID") {
    Some(id) if !id.is_empty() => Some(id),
    _ => None,
};

// A mistyped value fails the build instead of quietly carrying nothing over.
const _: () = assert!(
    match OLD_ID {
        Some(id) => valid_id(id),
        None => true,
    },
    "ZACK_CARRY_OVER_APP_ID must be a reverse-DNS identifier (letters, digits, '-', '_' in dot-separated parts) other than APP_ID in any case"
);

/// Reverse-DNS: two or more non-empty parts of ASCII letters, digits, `-` and `_`, joined by
/// dots, and not the app's own identifier in any case (Windows credential targets ignore case).
const fn valid_id(id: &str) -> bool {
    let (bytes, own) = (id.as_bytes(), crate::APP_ID.as_bytes());
    let mut same = bytes.len() == own.len();
    let (mut i, mut dots, mut part) = (0, 0, 0);
    while i < bytes.len() {
        let byte = bytes[i];
        if byte == b'.' {
            if part == 0 {
                return false;
            }
            dots += 1;
            part = 0;
        } else if byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_' {
            part += 1;
        } else {
            return false;
        }
        if same && byte.to_ascii_lowercase() != own[i].to_ascii_lowercase() {
            same = false;
        }
        i += 1;
    }
    dots > 0 && part > 0 && bytes.len() <= 255 && !same
}

/// Set by `main` once this process holds the app's single-instance claim. Only that process
/// takes the old entry over or removes it: every later launch hands off to it and exits before
/// it reads a session, so two processes never copy and delete the same entry at once (on
/// macOS, Launch Services keeps one process per bundle and the claim always succeeds). A process
/// without the claim (the tooling modes) leaves the old entry alone.
pub static CLAIMED: AtomicBool = AtomicBool::new(false);

/// Where earlier builds kept the desktop session, when this build knows their identifier and
/// this process holds the claim.
pub fn old_session() -> Option<keyring::Entry> {
    CLAIMED.load(Ordering::Relaxed).then(|| old_session_for(OLD_ID)).flatten()
}

fn old_session_for(old_id: Option<&str>) -> Option<keyring::Entry> {
    keyring::Entry::new(old_id?, "desktop-session").ok()
}

/// The session for this start. A readable `new` entry is used and `old` is never looked at.
/// A missing `new` entry: a readable `old` one signs this start in and moves to `new` (written,
/// read back, then the old one removed; a copy that fails either step is removed again and the
/// old one kept for the next start), an unreadable `old` one is an error and stays. An unreadable `new` entry is never written over: a
/// readable `old` one signs this start in, otherwise the new entry's error stands.
pub fn session(new: &keyring::Entry, old: Option<&keyring::Entry>) -> Result<Option<String>, keyring::Error> {
    let error = match new.get_password() {
        Ok(data) => return Ok(Some(data)),
        Err(error) => error,
    };
    let missing = matches!(error, keyring::Error::NoEntry);
    let (old, data) = match old.map(|old| (old, old.get_password())) {
        Some((old, Ok(data))) => (old, data),
        // Like an unreadable new entry: an error, so the person can retry, and nothing removed.
        Some((_, Err(old_error))) if missing && !matches!(old_error, keyring::Error::NoEntry) => {
            return Err(old_error);
        }
        _ => return if missing { Ok(None) } else { Err(error) },
    };
    if missing {
        if new.set_password(&data).is_ok() && new.get_password().is_ok_and(|copy| copy == data) {
            let _ = old.delete_credential();
        } else {
            let _ = new.delete_credential();
        }
    }
    Ok(Some(data))
}

/// Removes the old entry, if any, before a sign-in or sign-out, so it can never sign anyone in
/// again. Best effort: an absent or unremovable old entry doesn't fail the action.
pub fn forget(old: Option<&keyring::Entry>) {
    if let Some(old) = old {
        let _ = old.delete_credential();
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::{
        any::Any,
        sync::{Arc, Mutex},
    };

    /// A keyring entry in memory. `fail` makes the named operations answer a refused keyring.
    #[derive(Clone, Default)]
    pub(crate) struct Stand {
        value: Arc<Mutex<Option<String>>>,
        pub(crate) fail: &'static [&'static str],
        /// What a write stores instead of what it was given (a store that mangles it).
        pub(crate) stores: Option<&'static str>,
    }

    impl Stand {
        pub(crate) fn with(value: &str) -> Self {
            Self { value: Arc::new(Mutex::new(Some(value.into()))), ..Self::default() }
        }
        pub(crate) fn entry(&self) -> keyring::Entry {
            keyring::Entry::new_with_credential(Box::new(self.clone()))
        }
        pub(crate) fn value(&self) -> Option<String> {
            self.value.lock().unwrap().clone()
        }
        fn check(&self, operation: &str) -> keyring::Result<()> {
            if self.fail.contains(&operation) {
                return Err(keyring::Error::NoStorageAccess(Box::new(std::io::Error::from(
                    std::io::ErrorKind::PermissionDenied,
                ))));
            }
            Ok(())
        }
    }

    impl keyring::credential::CredentialApi for Stand {
        fn set_secret(&self, secret: &[u8]) -> keyring::Result<()> {
            self.check("set")?;
            let stored = self.stores.map_or_else(|| String::from_utf8(secret.to_vec()).unwrap(), str::to_owned);
            *self.value.lock().unwrap() = Some(stored);
            Ok(())
        }
        fn get_secret(&self) -> keyring::Result<Vec<u8>> {
            self.check("get")?;
            self.value().map(String::into_bytes).ok_or(keyring::Error::NoEntry)
        }
        fn delete_credential(&self) -> keyring::Result<()> {
            self.check("delete")?;
            self.value.lock().unwrap().take().map(drop).ok_or(keyring::Error::NoEntry)
        }
        fn as_any(&self) -> &dyn Any {
            self
        }
    }

    /// An invented earlier identifier; a release build sets the real one.
    pub(crate) const OLD: &str = "de.farnquadrat.zack";

    #[test]
    fn only_a_reverse_dns_identifier_other_than_the_own_is_taken() {
        for good in [OLD, "org.example.zack-desktop", "a.b", "com.example.Zack_2"] {
            assert!(valid_id(good), "{good}");
        }
        let shouted = crate::APP_ID.to_ascii_uppercase();
        for bad in ["", "zack", ".de.x", "de..x", "de.x.", "de.x zack", "de.x';rm", "de/x.y", "dé.x", crate::APP_ID, &shouted] {
            assert!(!valid_id(bad), "{bad}");
        }
    }

    #[test]
    fn without_an_earlier_identifier_or_the_claim_no_old_entry_is_read() {
        assert!(old_session_for(None).is_none());
        assert!(old_session_for(Some(OLD)).is_some());
        // Tests never claim the instance.
        assert!(old_session().is_none());
    }

    const SIGN_IN: &str = r#"{"url":"https://zack.example","token":"zk_old","id":"i","app":true}"#;

    #[test]
    fn a_readable_new_entry_is_used_and_the_old_one_never_looked_at() {
        let new = Stand::with("new");
        let old = Stand { fail: &["get", "set", "delete"], ..Stand::with(SIGN_IN) };
        assert_eq!(session(&new.entry(), Some(&old.entry())).unwrap().as_deref(), Some("new"));
        assert_eq!(old.value().as_deref(), Some(SIGN_IN));
    }

    #[test]
    fn a_missing_new_entry_takes_the_old_session_over() {
        let (new, old) = (Stand::default(), Stand::with(SIGN_IN));
        assert_eq!(session(&new.entry(), Some(&old.entry())).unwrap().as_deref(), Some(SIGN_IN));
        assert_eq!(new.value().as_deref(), Some(SIGN_IN));
        assert_eq!(old.value(), None);
        // The next start finds it in the new entry and leaves everything as it is.
        assert_eq!(session(&new.entry(), Some(&old.entry())).unwrap().as_deref(), Some(SIGN_IN));
    }

    #[test]
    fn neither_entry_or_no_old_identifier_means_signed_out() {
        assert_eq!(session(&Stand::default().entry(), Some(&Stand::default().entry())).unwrap(), None);
        assert_eq!(session(&Stand::default().entry(), None).unwrap(), None);
    }

    #[test]
    fn a_failed_write_keeps_the_old_entry_and_still_signs_in() {
        let (new, old) = (Stand { fail: &["set"], ..Stand::default() }, Stand::with(SIGN_IN));
        assert_eq!(session(&new.entry(), Some(&old.entry())).unwrap().as_deref(), Some(SIGN_IN));
        assert_eq!(old.value().as_deref(), Some(SIGN_IN));
        assert_eq!(new.value(), None);
    }

    #[test]
    fn a_copy_that_reads_back_wrong_is_removed_and_the_old_entry_kept() {
        let (new, old) = (Stand { stores: Some("garbled"), ..Stand::default() }, Stand::with(SIGN_IN));
        assert_eq!(session(&new.entry(), Some(&old.entry())).unwrap().as_deref(), Some(SIGN_IN));
        assert_eq!(new.value(), None);
        assert_eq!(old.value().as_deref(), Some(SIGN_IN));
    }

    #[test]
    fn an_unreadable_new_entry_uses_a_readable_old_one_and_writes_nothing() {
        let new = Stand { fail: &["get"], ..Stand::default() };
        let old = Stand::with(SIGN_IN);
        assert_eq!(session(&new.entry(), Some(&old.entry())).unwrap().as_deref(), Some(SIGN_IN));
        assert_eq!(new.value(), None);
        assert_eq!(old.value().as_deref(), Some(SIGN_IN));
    }

    #[test]
    fn an_unreadable_new_entry_without_a_readable_old_one_is_its_error() {
        let new = Stand { fail: &["get"], ..Stand::default() };
        for old in [Stand::default(), Stand { fail: &["get"], ..Stand::with(SIGN_IN) }] {
            assert!(matches!(session(&new.entry(), Some(&old.entry())), Err(keyring::Error::NoStorageAccess(_))));
        }
        assert!(matches!(session(&new.entry(), None), Err(keyring::Error::NoStorageAccess(_))));
    }

    #[test]
    fn an_unreadable_old_entry_with_a_missing_new_one_is_an_error_and_stays() {
        let (new, old) = (Stand::default(), Stand { fail: &["get"], ..Stand::with(SIGN_IN) });
        assert!(matches!(session(&new.entry(), Some(&old.entry())), Err(keyring::Error::NoStorageAccess(_))));
        assert_eq!(old.value().as_deref(), Some(SIGN_IN));
        assert_eq!(new.value(), None);
    }

    /// The system keyring itself (CI runs it in a throwaway Secret Service session).
    #[test]
    fn native_credential_store_carry_over() {
        if std::env::var("ZACK_TEST_KEYRING").as_deref() != Ok("1") {
            return;
        }
        let account = format!("carry-over-test-{}", std::process::id());
        let old = keyring::Entry::new(OLD, &account).unwrap();
        let new = keyring::Entry::new(crate::APP_ID, &account).unwrap();
        old.set_password("local-test").unwrap();
        let taken = session(&new, Some(&old));
        let copy = new.get_password();
        let left = old.get_password();
        let _ = new.delete_credential();
        let _ = old.delete_credential();
        assert_eq!(taken.unwrap().as_deref(), Some("local-test"));
        assert_eq!(copy.unwrap(), "local-test");
        assert!(matches!(left, Err(keyring::Error::NoEntry)));
    }
}
