//! Short-lived private memory: offloaded results and rate limits.
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use zack_proto::{ErrorCode, Id};

/// Everything a private entry is bound to. A bumped epoch orphans it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Owner {
    pub workspace: Id,
    pub actor: Id,
    pub connection: Id,
    pub epoch: i64,
}
struct Entry<T> {
    owner: Owner,
    session: Option<Id>,
    until: Instant,
    bytes: usize,
    value: Arc<T>,
}
pub struct Store<T> {
    ttl: Duration,
    each: usize,
    total: usize,
    items: Mutex<HashMap<Id, Entry<T>>>,
}
impl<T> Store<T> {
    pub fn new(ttl: Duration, each: usize, total: usize) -> Self {
        Self {
            ttl,
            each,
            total,
            items: Mutex::default(),
        }
    }
    pub fn put(
        &self,
        owner: Owner,
        session: Option<Id>,
        value: T,
        bytes: usize,
    ) -> Result<Id, ErrorCode> {
        if bytes > self.each {
            return Err(ErrorCode::TooLarge);
        }
        let mut items = crate::lock(&self.items);
        let now = Instant::now();
        items.retain(|_, e| e.until > now);
        // Evict the entries closest to expiry until the new one fits.
        while items.values().map(|e| e.bytes).sum::<usize>() + bytes > self.total {
            let Some(oldest) = items.iter().min_by_key(|(_, e)| e.until).map(|(id, _)| *id) else {
                break;
            };
            items.remove(&oldest);
        }
        let id = Id::new_v4();
        items.insert(
            id,
            Entry {
                owner,
                session,
                until: now + self.ttl,
                bytes,
                value: Arc::new(value),
            },
        );
        Ok(id)
    }
    /// Missing, expired and foreign entries are indistinguishable.
    pub fn get(&self, id: Id, owner: Owner, session: Option<Id>) -> Option<Arc<T>> {
        let mut items = crate::lock(&self.items);
        let now = Instant::now();
        items.retain(|_, e| e.until > now);
        items
            .get(&id)
            .filter(|e| e.owner == owner && e.session == session)
            .map(|e| e.value.clone())
    }
    pub fn forget(&self, id: Id) {
        crate::lock(&self.items).remove(&id);
    }
    pub fn forget_connection(&self, connection: Id) {
        crate::lock(&self.items).retain(|_, e| e.owner.connection != connection);
    }
    pub fn forget_session(&self, session: Id) {
        crate::lock(&self.items).retain(|_, e| e.session != Some(session));
    }
}

#[derive(Default)]
pub struct Limiter(Mutex<HashMap<String, (Instant, u32)>>);
impl Limiter {
    /// Whether a key was hit in its current window.
    pub fn knows(&self, key: &str) -> bool {
        let map = self.0.lock().expect("limiter");
        map.get(key)
            .is_some_and(|(until, _)| *until > Instant::now())
    }
    pub fn hit(&self, key: String, max: u32, window: Duration) -> Result<(), ErrorCode> {
        let mut map = crate::lock(&self.0);
        let now = Instant::now();
        if map.len() > 10_000 {
            map.retain(|_, (until, _)| *until > now);
        }
        let entry = map.entry(key).or_insert((now + window, 0));
        if entry.0 <= now {
            *entry = (now + window, 0);
        }
        entry.1 = entry.1.saturating_add(1);
        if entry.1 > max {
            Err(ErrorCode::RateLimited)
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panic_does_not_disable_subsequent_requests_or_reset_limits() {
        let limiter = Limiter::default();
        let hit = || limiter.hit("x".into(), 1, Duration::from_secs(60));
        hit().unwrap();
        let panic = std::panic::catch_unwind(|| {
            let _guard = limiter.0.lock().unwrap();
            panic!("interrupted request")
        });
        assert!(panic.is_err());
        assert_eq!(hit(), Err(ErrorCode::RateLimited));
        limiter.hit("y".into(), 1, Duration::from_secs(60)).unwrap();
    }

    #[test]
    fn entries_are_bound_bounded_and_expire() {
        let owner = Owner {
            workspace: Id::new_v4(),
            actor: Id::new_v4(),
            connection: Id::new_v4(),
            epoch: 1,
        };
        let store = Store::new(Duration::from_secs(60), 10, 15);
        assert_eq!(store.put(owner, None, 0, 11), Err(ErrorCode::TooLarge));
        let first = store.put(owner, None, 1, 10).unwrap();
        assert_eq!(store.get(first, owner, None).as_deref(), Some(&1));
        for foreign in [
            Owner {
                actor: Id::new_v4(),
                ..owner
            },
            Owner {
                connection: Id::new_v4(),
                ..owner
            },
            Owner {
                workspace: Id::new_v4(),
                ..owner
            },
            Owner { epoch: 2, ..owner },
        ] {
            assert!(store.get(first, foreign, None).is_none());
        }
        assert!(store.get(first, owner, Some(Id::new_v4())).is_none());
        let second = store.put(owner, None, 2, 10).unwrap();
        assert!(store.get(first, owner, None).is_none());
        assert!(store.get(second, owner, None).is_some());
        store.forget_connection(owner.connection);
        assert!(store.get(second, owner, None).is_none());
        let brief = Store::new(Duration::ZERO, 10, 10);
        let id = brief.put(owner, None, 1, 1).unwrap();
        assert!(brief.get(id, owner, None).is_none());
    }
    #[test]
    fn limiter_counts_per_window() {
        let limiter = Limiter::default();
        for _ in 0..2 {
            limiter.hit("a".into(), 2, Duration::from_secs(9)).unwrap();
        }
        assert!(limiter.hit("a".into(), 2, Duration::from_secs(9)).is_err());
        assert!(limiter.hit("b".into(), 2, Duration::from_secs(9)).is_ok());
        for _ in 0..3 {
            limiter.hit("c".into(), 1, Duration::ZERO).unwrap();
        }
    }
}
