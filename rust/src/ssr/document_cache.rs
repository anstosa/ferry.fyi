//! Deterministic process-local SSR document cache matching the TypeScript owner.

use std::collections::{HashMap, VecDeque};
use std::hash::Hash;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum HostProfile {
    FerryFyi,
    HowManyBoatsToday,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum DocumentKind {
    Dynamic,
    Static,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CacheOutcome {
    CacheBypassed,
    Coalesced,
    Failed,
    Hit,
    Miss,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CacheFailure {
    Capacity,
    Invalidated,
    Load,
    Validation,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CandidateValidation {
    Invalidated,
    ValidatedCandidate { may_commit: bool },
    ValidationError,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DocumentCacheKey {
    pub ad_fingerprint: Option<String>,
    pub canonical_path: String,
    pub host_profile: HostProfile,
    pub kind: DocumentKind,
    pub normalized_query: String,
    pub refresh_window_id: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DocumentCacheOptions {
    pub max_dynamic_entries: Option<usize>,
    pub max_in_flight: Option<usize>,
    pub max_static_entries: Option<usize>,
}

impl Default for DocumentCacheOptions {
    /// Uses the same retained and in-flight defaults as the TypeScript cache.
    fn default() -> Self {
        Self {
            max_dynamic_entries: None,
            max_in_flight: None,
            max_static_entries: None,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct DocumentCacheRequest<'a> {
    pub cache_enabled: bool,
    pub enabled: bool,
    pub key: &'a DocumentCacheKey,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DocumentCacheResult<T> {
    pub document: Option<Arc<T>>,
    pub failure: Option<CacheFailure>,
    pub outcome: CacheOutcome,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CacheKeyError {
    InvalidNormalizedKey,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CacheSizes {
    pub dynamic: usize,
    pub in_flight: usize,
    pub static_entries: usize,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct CacheIdentity {
    ad_fingerprint: String,
    canonical_path: String,
    host_profile: HostProfile,
    kind: DocumentKind,
    normalized_query: String,
    refresh_window_id: String,
}

impl CacheIdentity {
    /// Validates and normalizes the exact cache identity fields.
    fn from_key(key: &DocumentCacheKey) -> Result<Self, CacheKeyError> {
        // route matching must already have produced an absolute canonical path
        if !key.canonical_path.starts_with('/') {
            return Err(CacheKeyError::InvalidNormalizedKey);
        }
        // every dynamic identity is pinned to a nonempty fixed refresh window
        if key.kind == DocumentKind::Dynamic
            && key.refresh_window_id.as_deref().is_none_or(str::is_empty)
        {
            return Err(CacheKeyError::InvalidNormalizedKey);
        }
        let dynamic = key.kind == DocumentKind::Dynamic;
        Ok(Self {
            ad_fingerprint: if dynamic {
                key.ad_fingerprint.clone().unwrap_or_default()
            } else {
                String::new()
            },
            canonical_path: key.canonical_path.clone(),
            host_profile: key.host_profile,
            kind: key.kind,
            normalized_query: key.normalized_query.clone(),
            refresh_window_id: if dynamic {
                key.refresh_window_id.clone().unwrap_or_default()
            } else {
                String::new()
            },
        })
    }

    /// Compares the route identity while excluding refresh and ad variants.
    fn has_same_base(&self, other: &Self) -> bool {
        self.kind == other.kind
            && self.host_profile == other.host_profile
            && self.canonical_path == other.canonical_path
            && self.normalized_query == other.normalized_query
    }
}

struct BoundedStore<T> {
    maximum: usize,
    order: VecDeque<CacheIdentity>,
    values: HashMap<CacheIdentity, Arc<T>>,
}

impl<T> BoundedStore<T> {
    /// Creates one insertion-ordered bounded cache partition.
    fn new(maximum: usize) -> Self {
        Self {
            maximum,
            order: VecDeque::new(),
            values: HashMap::new(),
        }
    }

    /// Returns a retained document without changing eviction order.
    fn get(&self, key: &CacheIdentity) -> Option<Arc<T>> {
        self.values.get(key).cloned()
    }

    /// Inserts one document and removes the oldest entries beyond capacity.
    fn insert(&mut self, key: CacheIdentity, document: Arc<T>) {
        let is_new = !self.values.contains_key(&key);
        self.values.insert(key.clone(), document);
        // Map.set preserves order for replacements and appends new keys
        if is_new {
            self.order.push_back(key);
        }
        // evict the oldest retained insertion until within the fixed limit
        while self.values.len() > self.maximum {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            self.values.remove(&oldest);
        }
    }

    /// Retains entries matching a dynamic pruning predicate.
    fn retain(&mut self, mut keep: impl FnMut(&CacheIdentity) -> bool) {
        self.values.retain(|key, _| keep(key));
        self.order.retain(|key| self.values.contains_key(key));
    }

    /// Removes every retained document in this partition.
    fn clear(&mut self) {
        self.values.clear();
        self.order.clear();
    }

    /// Reports the retained entry count.
    fn len(&self) -> usize {
        self.values.len()
    }
}

enum SharedResult<T> {
    Invalidated,
    LoadError,
    ValidatedCandidate { document: Arc<T>, may_commit: bool },
    ValidationError,
}

impl<T> Clone for SharedResult<T> {
    /// Clones only shared ownership of a candidate, never document bytes.
    fn clone(&self) -> Self {
        match self {
            Self::Invalidated => Self::Invalidated,
            Self::LoadError => Self::LoadError,
            Self::ValidatedCandidate {
                document,
                may_commit,
            } => Self::ValidatedCandidate {
                document: Arc::clone(document),
                may_commit: *may_commit,
            },
            Self::ValidationError => Self::ValidationError,
        }
    }
}

struct SharedInFlight<T> {
    ready: Condvar,
    result: Mutex<Option<SharedResult<T>>>,
    waiters: AtomicUsize,
}

impl<T> SharedInFlight<T> {
    /// Creates unresolved shared work for one cache identity.
    fn new() -> Self {
        Self {
            ready: Condvar::new(),
            result: Mutex::new(None),
            waiters: AtomicUsize::new(0),
        }
    }

    /// Publishes exactly one terminal fill result to every waiter.
    fn complete(&self, result: SharedResult<T>) {
        let mut slot = self.result.lock().expect("cache result lock poisoned");
        // only the owner can complete a shared fill
        if slot.is_none() {
            *slot = Some(result);
            self.ready.notify_all();
        }
    }

    /// Waits until the owner publishes a terminal fill result.
    fn wait(&self) -> SharedResult<T> {
        self.waiters.fetch_add(1, Ordering::AcqRel);
        let mut slot = self.result.lock().expect("cache result lock poisoned");
        // spurious wakeups never expose an unresolved candidate
        while slot.is_none() {
            slot = self
                .ready
                .wait(slot)
                .expect("cache result lock poisoned while waiting");
        }
        let result = slot.as_ref().expect("cache result exists").clone();
        self.waiters.fetch_sub(1, Ordering::AcqRel);
        result
    }
}

struct CacheState<T> {
    dynamic: BoundedStore<T>,
    generation: u64,
    in_flight: HashMap<CacheIdentity, Arc<SharedInFlight<T>>>,
    max_in_flight: usize,
    static_entries: BoundedStore<T>,
}

pub struct DocumentCache<T> {
    state: Mutex<CacheState<T>>,
}

struct OwnerRegistration<'a, T> {
    cache: &'a DocumentCache<T>,
    cache_enabled: bool,
    finalized: bool,
    generation: u64,
    identity: CacheIdentity,
    shared: Arc<SharedInFlight<T>>,
}

impl<'a, T> OwnerRegistration<'a, T> {
    /// Arms fallback publication and pointer-safe cleanup for one owner fill.
    fn new(
        cache: &'a DocumentCache<T>,
        cache_enabled: bool,
        generation: u64,
        identity: CacheIdentity,
        shared: Arc<SharedInFlight<T>>,
    ) -> Self {
        Self {
            cache,
            cache_enabled,
            finalized: false,
            generation,
            identity,
            shared,
        }
    }

    /// Publishes terminal state and removes the exact registration atomically.
    fn finalize(&mut self, result: SharedResult<T>) {
        // repeated finalization is an idempotent no-op
        if self.finalized {
            return;
        }
        let mut state = self
            .cache
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        // commit and terminal publication share the same cache-state lock
        if self.cache_enabled
            && self.generation == state.generation
            && let SharedResult::ValidatedCandidate {
                document,
                may_commit: true,
            } = &result
        {
            match self.identity.kind {
                DocumentKind::Dynamic => {
                    prune_dynamic_store(&mut state.dynamic, &self.identity);
                    state
                        .dynamic
                        .insert(self.identity.clone(), Arc::clone(document));
                }
                DocumentKind::Static => {
                    state
                        .static_entries
                        .insert(self.identity.clone(), Arc::clone(document));
                }
            }
        }
        self.shared.complete(result);
        // old-session cleanup cannot delete a replacement registration
        if state
            .in_flight
            .get(&self.identity)
            .is_some_and(|active| Arc::ptr_eq(active, &self.shared))
        {
            state.in_flight.remove(&self.identity);
        }
        self.finalized = true;
    }
}

impl<T> Drop for OwnerRegistration<'_, T> {
    /// Never strands waiters or removes another session's same-key owner.
    fn drop(&mut self) {
        // unexpected internal unwind converges on the same atomic finalization
        self.finalize(SharedResult::ValidationError);
    }
}

type Validator<'a, T> = dyn Fn(Option<&T>) -> Result<CandidateValidation, ()> + Send + Sync + 'a;

impl<T> DocumentCache<T> {
    /// Creates a bounded cache with nonpositive-equivalent values defaulted.
    pub fn new(options: DocumentCacheOptions) -> Self {
        Self {
            state: Mutex::new(CacheState {
                dynamic: BoundedStore::new(positive(options.max_dynamic_entries, 128)),
                generation: 0,
                in_flight: HashMap::new(),
                max_in_flight: positive(options.max_in_flight, 64),
                static_entries: BoundedStore::new(positive(options.max_static_entries, 128)),
            }),
        }
    }

    /// Begins a new session that cannot share or commit prior in-flight work.
    pub fn begin_session(&self) {
        let mut state = self.state.lock().expect("document cache lock poisoned");
        state.generation = state
            .generation
            .checked_add(1)
            .expect("document cache generation exhausted");
        state.static_entries.clear();
        state.dynamic.clear();
        state.in_flight.clear();
    }

    /// Invalidates retained and in-flight identities by beginning a new session.
    pub fn invalidate(&self) {
        self.begin_session();
    }

    /// Removes obsolete refresh windows and same-route ad variants.
    pub fn prune_dynamic(&self, current: &DocumentCacheKey) -> Result<(), CacheKeyError> {
        let current = CacheIdentity::from_key(current)?;
        let mut state = self.state.lock().expect("document cache lock poisoned");
        prune_dynamic_store(&mut state.dynamic, &current);
        Ok(())
    }

    /// Returns retained and active counts from one consistent state snapshot.
    pub fn sizes(&self) -> CacheSizes {
        let state = self.state.lock().expect("document cache lock poisoned");
        CacheSizes {
            dynamic: state.dynamic.len(),
            in_flight: state.in_flight.len(),
            static_entries: state.static_entries.len(),
        }
    }

    /// Reports attached waiters only for deterministic standalone tests.
    #[cfg(test)]
    #[allow(dead_code)]
    pub fn waiter_count_for_test(&self, key: &DocumentCacheKey) -> Result<usize, CacheKeyError> {
        let identity = CacheIdentity::from_key(key)?;
        let state = self.state.lock().expect("document cache lock poisoned");
        Ok(state
            .in_flight
            .get(&identity)
            .map_or(0, |shared| shared.waiters.load(Ordering::Acquire)))
    }

    /// Loads, validates, coalesces, and optionally persists one document.
    pub fn get_or_create<L>(
        &self,
        request: DocumentCacheRequest<'_>,
        load: L,
        validate: Option<&Validator<'_, T>>,
    ) -> Result<DocumentCacheResult<T>, CacheKeyError>
    where
        L: FnOnce() -> Result<T, ()>,
    {
        // disabled SSR never validates a key, loads, or shares a document
        if !request.enabled {
            return Ok(bypassed());
        }
        let identity = CacheIdentity::from_key(request.key)?;
        let (shared, generation, owner) = {
            let mut state = self.state.lock().expect("document cache lock poisoned");
            let cache = match identity.kind {
                DocumentKind::Dynamic => &state.dynamic,
                DocumentKind::Static => &state.static_entries,
            };
            // persistent reads remain optional while in-flight sharing does not
            if request.cache_enabled
                && let Some(document) = cache.get(&identity)
            {
                return Ok(DocumentCacheResult {
                    document: Some(document),
                    failure: None,
                    outcome: CacheOutcome::Hit,
                });
            }
            // an identical existing fill may join even at capacity
            if let Some(existing) = state.in_flight.get(&identity) {
                (Arc::clone(existing), state.generation, false)
            } else {
                // a unique fill never exceeds the configured active-work limit
                if state.in_flight.len() >= state.max_in_flight {
                    return Ok(failed(CacheFailure::Capacity));
                }
                let shared = Arc::new(SharedInFlight::new());
                state
                    .in_flight
                    .insert(identity.clone(), Arc::clone(&shared));
                (shared, state.generation, true)
            }
        };
        // waiters never invoke their own loader
        if !owner {
            return Ok(wait_for_shared(&shared, validate));
        }
        let mut registration = OwnerRegistration::new(
            self,
            request.cache_enabled,
            generation,
            identity.clone(),
            Arc::clone(&shared),
        );

        let fill = load_and_validate(load, validate);
        let response = match &fill {
            SharedResult::LoadError => failed(CacheFailure::Load),
            SharedResult::ValidationError => failed(CacheFailure::Validation),
            SharedResult::Invalidated => failed(CacheFailure::Invalidated),
            SharedResult::ValidatedCandidate { document, .. } => DocumentCacheResult {
                document: Some(Arc::clone(document)),
                failure: None,
                outcome: if request.cache_enabled {
                    CacheOutcome::Miss
                } else {
                    CacheOutcome::CacheBypassed
                },
            },
        };
        // owner commit/return eligibility is settled before waiters revalidate
        registration.finalize(fill);
        Ok(response)
    }
}

impl<T> Default for DocumentCache<T> {
    /// Creates a cache with TypeScript-compatible default bounds.
    fn default() -> Self {
        Self::new(DocumentCacheOptions::default())
    }
}

/// Contains one callback unwind while leaving host panic-hook policy untouched.
fn contain_callback_unwind<R>(callback: impl FnOnce() -> R) -> Result<R, ()> {
    catch_unwind(AssertUnwindSafe(callback)).map_err(|_| ())
}

/// Applies TypeScript's positive-integer fallback to usize configuration.
fn positive(value: Option<usize>, fallback: usize) -> usize {
    value.filter(|value| *value > 0).unwrap_or(fallback)
}

/// Builds a cache-bypassed response without a document or failure.
fn bypassed<T>() -> DocumentCacheResult<T> {
    DocumentCacheResult {
        document: None,
        failure: None,
        outcome: CacheOutcome::CacheBypassed,
    }
}

/// Builds a failed response without exposing rejected document bytes.
fn failed<T>(failure: CacheFailure) -> DocumentCacheResult<T> {
    DocumentCacheResult {
        document: None,
        failure: Some(failure),
        outcome: CacheOutcome::Failed,
    }
}

/// Runs owner loading and candidate validation outside the cache mutex.
fn load_and_validate<T, L>(load: L, validate: Option<&Validator<'_, T>>) -> SharedResult<T>
where
    L: FnOnce() -> Result<T, ()>,
{
    let document = match contain_callback_unwind(load) {
        Ok(Ok(document)) => document,
        Ok(Err(())) | Err(_) => return SharedResult::LoadError,
    };
    let document = Arc::new(document);
    let Some(validate) = validate else {
        return SharedResult::ValidatedCandidate {
            document,
            may_commit: true,
        };
    };
    match contain_callback_unwind(|| validate(Some(document.as_ref()))) {
        Ok(Ok(CandidateValidation::ValidatedCandidate { may_commit })) => {
            SharedResult::ValidatedCandidate {
                document,
                may_commit,
            }
        }
        Ok(Ok(CandidateValidation::Invalidated)) => SharedResult::Invalidated,
        Ok(Ok(CandidateValidation::ValidationError)) | Ok(Err(())) | Err(_) => {
            SharedResult::ValidationError
        }
    }
}

/// Resolves one coalesced caller with its own post-wait validation.
fn wait_for_shared<T>(
    shared: &SharedInFlight<T>,
    validate: Option<&Validator<'_, T>>,
) -> DocumentCacheResult<T> {
    let result = shared.wait();
    // shared loader and validation errors never trigger waiter requery
    match &result {
        SharedResult::LoadError => return failed(CacheFailure::Load),
        SharedResult::ValidationError => return failed(CacheFailure::Validation),
        SharedResult::Invalidated | SharedResult::ValidatedCandidate { .. } => {}
    }
    let waiter_validation = validate.map(|validate| {
        let document = match &result {
            SharedResult::ValidatedCandidate { document, .. } => Some(document.as_ref()),
            _ => None,
        };
        match contain_callback_unwind(|| validate(document)) {
            Ok(Ok(validation)) => validation,
            Ok(Err(())) | Err(_) => CandidateValidation::ValidationError,
        }
    });
    // waiter validation errors take precedence over invalidation
    if waiter_validation == Some(CandidateValidation::ValidationError) {
        return failed(CacheFailure::Validation);
    }
    // either the shared owner or this waiter may invalidate the candidate
    if matches!(result, SharedResult::Invalidated)
        || waiter_validation == Some(CandidateValidation::Invalidated)
    {
        return failed(CacheFailure::Invalidated);
    }
    let SharedResult::ValidatedCandidate { document, .. } = result else {
        unreachable!("terminal shared result handled above");
    };
    DocumentCacheResult {
        document: Some(document),
        failure: None,
        outcome: CacheOutcome::Coalesced,
    }
}

/// Prunes old refresh windows and obsolete same-route ad variants.
fn prune_dynamic_store<T>(cache: &mut BoundedStore<T>, current: &CacheIdentity) {
    cache.retain(|key| {
        // all dynamic documents from older fixed windows are obsolete
        if key.refresh_window_id != current.refresh_window_id {
            return false;
        }
        // unrelated routes remain while this route retains only its current variant
        !key.has_same_base(current) || key == current
    });
}
