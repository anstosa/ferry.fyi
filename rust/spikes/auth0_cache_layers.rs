//! P3 outer cache lifetime and admission, separate from the inner remote set.

use std::collections::VecDeque;

const MAX_ENTRIES: usize = 100;
const TTL_MS: i64 = 600_000;
const MAX_DATE_MS: i64 = 8_640_000_000_000_000;

/// Synthetic wall time in the same integer range as JavaScript Date.
#[derive(Clone, Copy)]
pub struct WallTime(i64);

impl WallTime {
    // keep deadline addition exact for every admitted reading
    pub fn new(ms: i64) -> Option<Self> {
        (-MAX_DATE_MS..=MAX_DATE_MS)
            .contains(&ms)
            .then_some(Self(ms))
    }
}

struct Entry<T> {
    cache_key: String,
    value: T,
    expires: i64,
}

struct Lru<T> {
    // oldest accessed to newest accessed, with capacity capped at 100
    entries: VecDeque<Entry<T>>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum DiscoveryRejection {
    Evicted,
    Absent,
    ReplacementUnverified,
}

impl<T> Lru<T> {
    // allocate only when a value is published into this lane
    fn new() -> Self {
        Self {
            entries: VecDeque::new(),
        }
    }

    // find the exact supplied key without copying it on a hit
    fn position(&self, key: &str) -> Option<usize> {
        self.entries.iter().position(|entry| entry.cache_key == key)
    }

    // touch live entries without sliding their insertion deadline
    fn select(&mut self, key: &str, now: WallTime, create: impl FnOnce() -> (WallTime, T)) -> &T {
        let current = self.position(key).and_then(|i| self.entries.remove(i));
        // expiry equality is live in the wrapper LRU, not in the inner set
        let entry = match current.filter(|entry| now.0 <= entry.expires) {
            Some(hit) => hit,
            None => {
                let (inserted, value) = create();
                // expire on lookup only; capacity removes the least recently used
                if self.entries.len() == MAX_ENTRIES {
                    self.entries.pop_front();
                }
                Entry {
                    cache_key: key.to_owned(),
                    value,
                    expires: inserted.0 + TTL_MS,
                }
            }
        };
        self.entries.push_back(entry);
        &self.entries.back().expect("just admitted an entry").value
    }

    // discard only the current failed discovery value supplied by the caller
    fn discard_if(&mut self, key: &str, is_current: impl FnOnce(&T) -> bool) -> DiscoveryRejection {
        use DiscoveryRejection::*;
        let Some(i) = self.position(key) else {
            return Absent;
        };
        // asynchronous replacement is not treated as a normal current failure
        if !is_current(&self.entries[i].value) {
            return ReplacementUnverified;
        }
        self.entries.remove(i);
        Evicted
    }
}

/// Own one independent pair per middleware instance.
/// The opaque values are handles: callers may retain a selected value after
/// eviction so their outstanding request can still finish on that generation.
pub struct Auth0Caches<D, R> {
    discovery: Lru<D>,
    resolvers: Lru<R>,
}

impl<D, R> Auth0Caches<D, R> {
    // do not share cache entries between required and optional middleware
    pub fn new() -> Self {
        Self {
            discovery: Lru::new(),
            resolvers: Lru::new(),
        }
    }

    // remember discovery at promise insertion, before a response arrives
    pub fn discovery(
        &mut self,
        issuer: &str,
        now: WallTime,
        start: impl FnOnce() -> (WallTime, D),
    ) -> &D {
        self.discovery.select(issuer, now, start)
    }

    // release the current generation after an ordinary discovery rejection
    pub fn discard_failed_discovery(
        &mut self,
        issuer: &str,
        is_current: impl FnOnce(&D) -> bool,
    ) -> DiscoveryRejection {
        self.discovery.discard_if(issuer, is_current)
    }

    // reuse one resolver handle for this exact URI inside this instance
    pub fn resolver(
        &mut self,
        uri: &str,
        now: WallTime,
        create: impl FnOnce() -> (WallTime, R),
    ) -> &R {
        self.resolvers.select(uri, now, create)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // create an integer wall reading for cache decisions
    fn at(ms: i64) -> WallTime {
        WallTime::new(ms).unwrap()
    }

    // preserve distinct discovery lanes and resolve by exact verified URI
    #[test]
    fn stores_are_independent_and_keys_use_exact_identity() {
        let mut required = Auth0Caches::new();
        let mut optional = Auth0Caches::new();
        assert_eq!(*required.discovery("same", at(0), || (at(0), 1)), 1);
        assert_eq!(*optional.discovery("same", at(0), || (at(0), 8)), 8);
        assert_eq!(*required.resolver("same", at(0), || (at(0), 2)), 2);
        assert_eq!(*optional.resolver("same", at(0), || (at(0), 3)), 3);
        assert_eq!(*required.resolver("same", at(0), || panic!("hit")), 2);
        assert_eq!(*required.resolver("Same", at(0), || (at(0), 4)), 4);
        assert_eq!(
            required.discard_failed_discovery("same", |entry| *entry == 1),
            DiscoveryRejection::Evicted
        );
        assert_eq!(
            required.discard_failed_discovery("same", |_| true),
            DiscoveryRejection::Absent
        );
        assert_eq!(*required.resolver("same", at(0), || panic!("hit")), 2);
    }

    // touch recency at capacity without lengthening the fixed deadline
    #[test]
    fn bounded_lru_touches_but_does_not_slide() {
        let mut cache = Lru::new();
        // fill the exact default capacity with distinct synthetic keys
        for i in 0..MAX_ENTRIES {
            cache.select(&i.to_string(), at(0), || (at(0), i));
        }
        assert_eq!(
            *cache.select("0", at(TTL_MS), || panic!("inclusive hit")),
            0
        );
        cache.select("new", at(TTL_MS), || (at(TTL_MS), MAX_ENTRIES));
        assert_eq!(cache.entries.len(), MAX_ENTRIES);
        assert_eq!(cache.position("1"), None);
        assert!(cache.position("0").is_some());
        assert_eq!(
            *cache.select("0", at(TTL_MS + 1), || (at(TTL_MS + 1), MAX_ENTRIES + 1)),
            MAX_ENTRIES + 1
        );
        assert_eq!(cache.entries.len(), MAX_ENTRIES);
    }

    // keep issuance and observation clock samples separate
    #[test]
    fn deadline_starts_at_insertion() {
        let mut cache = Lru::new();
        cache.select("key", at(0), || (at(9), "first"));
        assert_eq!(
            *cache.select("key", at(TTL_MS + 9), || panic!("hit")),
            "first"
        );
        assert_eq!(
            *cache.select("key", at(TTL_MS + 10), || (at(TTL_MS + 10), "second")),
            "second"
        );
    }
}
