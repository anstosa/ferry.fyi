//! P3 remote JWKS cache transitions; no transport, parsing, or cryptography.

const COOLDOWN_MS: i64 = 30_000;
const FRESH_MS: i64 = 600_000;
const DATE_LIMIT_MS: i64 = 8_640_000_000_000_000;

/// A finite integer wall-clock sample in the JavaScript Date domain.
#[derive(Clone, Copy, Debug)]
pub struct WallMillis(i64);

impl WallMillis {
    // retain wall-clock and exact integer addition semantics
    pub fn new(value: i64) -> Option<Self> {
        (-DATE_LIMIT_MS..=DATE_LIMIT_MS)
            .contains(&value)
            .then_some(Self(value))
    }
}

/// A flight identity local to one remote cache instance.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Flight(u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Admission {
    Start,
    Join,
}

#[derive(Clone, Copy)]
enum Miss {
    RecheckCooldown,
    Final,
}

/// A request waiting for a reload of this instance.
#[derive(Clone, Copy)]
pub struct Reload {
    pub flight: Flight,
    pub admission: Admission,
    on_miss: Miss,
}

/// The job's immutable outcome is shared by its waiters, outside this spike.
#[derive(Clone, Copy)]
pub struct Completion {
    flight: Flight,
    published: bool,
}

/// Select from an already published set, or wait for one fetch.
pub enum Lookup<'a, T> {
    Inspect(Inspection<'a, T>),
    Reload(Reload),
}

/// Passing a set to selection does not imply that a key matches or verifies.
pub struct Inspection<'a, T> {
    pub keys: &'a T,
    pub no_match: NoMatch,
}

/// Use only when selection returns the reference's NoMatchingKey result.
pub struct NoMatch(Miss);

struct Published<T> {
    keys: T,
    at: WallMillis,
}

/// Inner remote-set state, scoped to one middleware's URI resolver instance.
/// A caller must serialize these decisions and keep tickets with this instance.
pub struct RemoteCache<T> {
    current: Option<Published<T>>,
    flights: FlightSlot,
}

#[derive(Default)]
struct FlightSlot {
    pending: Option<Flight>,
    next: u64,
}

impl<T> RemoteCache<T> {
    // start without a published set or a pending reload
    pub fn new() -> Self {
        Self {
            current: None,
            flights: FlightSlot::default(),
        }
    }

    // reuse a fresh set even while a miss-triggered reload is pending
    pub fn lookup(&mut self, now: WallMillis) -> Lookup<'_, T> {
        // expiry equality forces a reload before selection
        if let Some(current) = &self.current
            && now.0 < current.at.0 + FRESH_MS
        {
            return Lookup::Inspect(Inspection {
                keys: &current.keys,
                no_match: NoMatch(Miss::RecheckCooldown),
            });
        }
        Lookup::Reload(self.flights.reload(Miss::RecheckCooldown))
    }

    // base a miss decision on a new clock read and the latest publication
    pub fn no_matching_key(&mut self, miss: NoMatch, now: WallMillis) -> Option<Reload> {
        // key selection after a miss-triggered reload cannot retry again
        if matches!(miss.0, Miss::Final) {
            return None;
        }
        // hold a miss only strictly before the cooldown deadline
        if self
            .current
            .as_ref()
            .is_some_and(|set| now.0 < set.at.0 + COOLDOWN_MS)
        {
            return None;
        }
        Some(self.flights.reload(Miss::Final))
    }

    // publish valid sets (including empty) only on the current flight's success
    pub fn complete(
        &mut self,
        flight: Flight,
        valid_set: Option<T>,
        now: WallMillis,
    ) -> Option<Completion> {
        // an unrelated completion must not change the pending flight
        if self.flights.pending != Some(flight) {
            return None;
        }
        self.flights.pending = None;
        let published = valid_set.is_some();
        // a transport or validation failure leaves set and timestamp unchanged
        if let Some(keys) = valid_set {
            self.current = Some(Published { keys, at: now });
        }
        Some(Completion { flight, published })
    }

    // continue the original request without a second freshness check
    pub fn resume(&self, wait: Reload, done: Completion) -> Option<Inspection<'_, T>> {
        // a failed flight must not fall back to previously published data
        if wait.flight != done.flight || !done.published {
            return None;
        }
        self.current.as_ref().map(|set| Inspection {
            keys: &set.keys,
            no_match: NoMatch(wait.on_miss),
        })
    }
}

impl FlightSlot {
    // keep only one in-flight reload for this instance
    fn reload(&mut self, on_miss: Miss) -> Reload {
        // share an existing fetch without suppressing a caller's own continuation
        if let Some(flight) = self.pending {
            return Reload {
                flight,
                admission: Admission::Join,
                on_miss,
            };
        }
        let flight = Flight(self.next);
        self.next = self.next.checked_add(1).expect("flight identity exhausted");
        self.pending = Some(flight);
        Reload {
            flight,
            admission: Admission::Start,
            on_miss,
        }
    }
}

impl<T> Default for RemoteCache<T> {
    // give each resolver instance independent state
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // build one local fake clock sample
    fn at(value: i64) -> WallMillis {
        WallMillis::new(value).unwrap()
    }

    // extract the expected reload from the current transition
    fn must_reload<T>(lookup: Lookup<'_, T>) -> Reload {
        let Lookup::Reload(reload) = lookup else {
            panic!("expected reload");
        };
        reload
    }

    // reject stale flight completion without poisoning a successor
    #[test]
    fn stale_completion_does_not_publish() {
        let mut cache = RemoteCache::<u8>::new();
        let first = must_reload(cache.lookup(at(0)));
        let failed = cache.complete(first.flight, None, at(0)).unwrap();
        assert!(cache.resume(first, failed).is_none());
        let second = must_reload(cache.lookup(at(1)));
        assert_ne!(first.flight, second.flight);
        assert!(cache.resume(second, failed).is_none());
        assert!(cache.complete(first.flight, Some(99), at(1)).is_none());
        let join = must_reload(cache.lookup(at(1)));
        assert_eq!(join.admission, Admission::Join);
        assert_eq!(join.flight, second.flight);
        let done = cache.complete(second.flight, Some(2), at(1)).unwrap();
        assert_eq!(*cache.resume(join, done).unwrap().keys, 2);
        assert!(cache.resume(first, done).is_none());
    }

    // read cooldown against the latest publication on a delayed first miss
    #[test]
    fn delayed_first_miss_rechecks_cooldown_but_final_miss_cannot_retry() {
        let mut cache = RemoteCache::new();
        let first = must_reload(cache.lookup(at(0)));
        let done = cache.complete(first.flight, Some(1), at(0)).unwrap();
        let earlier = cache.resume(first, done).unwrap().no_match;
        let later = cache.resume(first, done).unwrap().no_match;
        let retry = cache.no_matching_key(later, at(COOLDOWN_MS)).unwrap();
        let done = cache
            .complete(retry.flight, Some(2), at(COOLDOWN_MS))
            .unwrap();
        assert!(cache.no_matching_key(earlier, at(COOLDOWN_MS)).is_none());
        let final_miss = cache.resume(retry, done).unwrap().no_match;
        assert!(cache.no_matching_key(final_miss, at(FRESH_MS)).is_none());
    }

    // stay in integer-exact deadline arithmetic throughout the supported domain
    #[test]
    fn bounded_wall_samples_allow_exact_deadlines() {
        assert!(WallMillis::new(DATE_LIMIT_MS + 1).is_none());
        assert!(WallMillis::new(-DATE_LIMIT_MS - 1).is_none());
        let mut cache = RemoteCache::new();
        let first = must_reload(cache.lookup(at(-DATE_LIMIT_MS)));
        cache
            .complete(first.flight, Some(1), at(-DATE_LIMIT_MS))
            .unwrap();
        assert!(matches!(
            cache.lookup(at(-DATE_LIMIT_MS + FRESH_MS - 1)),
            Lookup::Inspect(_)
        ));
        let second = must_reload(cache.lookup(at(-DATE_LIMIT_MS + FRESH_MS)));
        cache
            .complete(second.flight, Some(2), at(DATE_LIMIT_MS))
            .unwrap();
        assert!(matches!(
            cache.lookup(at(DATE_LIMIT_MS)),
            Lookup::Inspect(_)
        ));
    }
}
