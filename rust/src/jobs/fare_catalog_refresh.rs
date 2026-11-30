//! Fare catalog daily hydration, due selection, and detached warm coalescing.

use std::collections::{HashMap, HashSet};

pub const FARE_CATALOG_ADMIN_OPERATION: &str = "fare-catalog-refresh";
pub const FARE_CATALOG_DEFERRED_STARTUP_DELAY_MS: i64 = 60_000;
pub const FARE_CATALOG_DUE_AGE_SECONDS: i64 = 6 * 60 * 60;
pub const FARE_CATALOG_DUE_LIMIT: usize = 12;
pub const FARE_CATALOG_LEASE_MS: i64 = 15 * 60 * 1_000;
pub const FARE_CATALOG_LEASE_RENEWAL_MS: i64 = FARE_CATALOG_LEASE_MS / 2;
pub const FARE_CATALOG_TODAY_CONCURRENCY: usize = 3;

/// Preserve the daily Pacific schedule and hourly scheduler cadence.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FareCatalogRefreshCadence {
    pub daily_hour: u8,
    pub daily_minute: u8,
    pub daily_second: u8,
    pub daily_time_zone: &'static str,
    pub hourly_minute: u8,
    pub hourly_second: u8,
}

pub const FARE_CATALOG_REFRESH_CADENCE: FareCatalogRefreshCadence = FareCatalogRefreshCadence {
    daily_hour: 0,
    daily_minute: 5,
    daily_second: 0,
    daily_time_zone: "America/Los_Angeles",
    hourly_minute: 15,
    hourly_second: 0,
};

/// Keep the audited fare-collection directions in canonical policy order.
pub const FARE_COLLECTION_DIRECTIONS: [(&str, &str); 31] = [
    ("1", "10"),
    ("1", "13"),
    ("1", "15"),
    ("1", "18"),
    ("3", "7"),
    ("4", "7"),
    ("5", "14"),
    ("7", "3"),
    ("7", "4"),
    ("8", "12"),
    ("9", "20"),
    ("9", "22"),
    ("10", "13"),
    ("10", "15"),
    ("10", "18"),
    ("11", "17"),
    ("12", "8"),
    ("13", "10"),
    ("13", "15"),
    ("13", "18"),
    ("14", "5"),
    ("15", "10"),
    ("15", "13"),
    ("15", "18"),
    ("16", "21"),
    ("17", "11"),
    ("18", "10"),
    ("18", "13"),
    ("18", "15"),
    ("20", "9"),
    ("20", "22"),
];

/// Carry the directional/date inputs shared by provider and catalog store.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct FareCatalogRequest {
    pub arriving_terminal_id: String,
    pub departing_terminal_id: String,
    pub round_trip: bool,
    pub trip_date: String,
}

impl FareCatalogRequest {
    /// Construct the exact process-local catalog coalescing key.
    pub fn warm_key(&self) -> String {
        format!(
            "catalog:{}:{}:{}",
            self.departing_terminal_id, self.arriving_terminal_id, self.trip_date
        )
    }
}

/// Build all audited fare-collection requests for one Pacific service date.
pub fn fare_catalog_requests_for_date(trip_date: &str) -> Vec<FareCatalogRequest> {
    FARE_COLLECTION_DIRECTIONS
        .iter()
        .map(
            |(departing_terminal_id, arriving_terminal_id)| FareCatalogRequest {
                arriving_terminal_id: (*arriving_terminal_id).to_owned(),
                departing_terminal_id: (*departing_terminal_id).to_owned(),
                round_trip: true,
                trip_date: trip_date.to_owned(),
            },
        )
        .collect()
}

/// Fence provider and store callbacks to one admitted key owner.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct FareCatalogWarmToken(u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum FareCatalogWarmStage {
    Provider,
    Store,
}

#[derive(Debug)]
struct ActiveFareCatalogWarm {
    key: String,
    stage: FareCatalogWarmStage,
}

/// Track every process-local in-flight catalog key and its exact callback token.
pub struct FareCatalogWarmState {
    active_by_token: HashMap<FareCatalogWarmToken, ActiveFareCatalogWarm>,
    key_owners: HashMap<String, FareCatalogWarmToken>,
    next_token: u64,
}

impl FareCatalogWarmState {
    /// Construct empty process-local warm state with a nonzero first token.
    pub fn new() -> Self {
        Self {
            active_by_token: HashMap::new(),
            key_owners: HashMap::new(),
            next_token: 1,
        }
    }

    /// Report whether one exact directional/date key is already admitted.
    pub fn is_in_flight(&self, request: &FareCatalogRequest) -> bool {
        self.key_owners.contains_key(&request.warm_key())
    }

    /// prove one exact token is still awaiting its provider callback
    pub(super) fn is_provider_token(&self, token: FareCatalogWarmToken) -> bool {
        self.active_by_token
            .get(&token)
            .is_some_and(|active| active.stage == FareCatalogWarmStage::Provider)
    }

    /// prove one exact token is still awaiting its store callback
    pub(super) fn is_store_token(&self, token: FareCatalogWarmToken) -> bool {
        self.active_by_token
            .get(&token)
            .is_some_and(|active| active.stage == FareCatalogWarmStage::Store)
    }

    /// Admit one provider fetch or return the source's immediate coalesced success.
    pub fn start<E: FareCatalogRefreshEffects>(
        &mut self,
        request: &FareCatalogRequest,
        effects: &mut E,
    ) -> FareCatalogWarmAdmission {
        let key = request.warm_key();
        // a busy key resolves immediately without joining or starting another provider call
        if self.key_owners.contains_key(&key) {
            return FareCatalogWarmAdmission::Coalesced;
        }
        let token = FareCatalogWarmToken(self.next_token);
        self.next_token = self
            .next_token
            .checked_add(1)
            .expect("fare catalog warm token space exhausted");
        self.key_owners.insert(key.clone(), token);
        self.active_by_token.insert(
            token,
            ActiveFareCatalogWarm {
                key,
                stage: FareCatalogWarmStage::Provider,
            },
        );
        effects.start_catalog_provider(request, token);
        FareCatalogWarmAdmission::Started(token)
    }

    /// Accept a provider callback, optionally starting the exact catalog store save.
    pub fn complete_provider<E: FareCatalogRefreshEffects>(
        &mut self,
        token: FareCatalogWarmToken,
        outcome: Result<FareCatalogProviderResult<E::Catalog>, E::Error>,
        effects: &mut E,
    ) -> FareCatalogWarmEvent {
        let Some(active) = self.active_by_token.get_mut(&token) else {
            return FareCatalogWarmEvent::Ignored;
        };
        // stale or duplicated provider callbacks cannot cross the store boundary
        if active.stage != FareCatalogWarmStage::Provider {
            return FareCatalogWarmEvent::Ignored;
        }
        match outcome {
            Ok(FareCatalogProviderResult::Cacheable(catalog)) => {
                active.stage = FareCatalogWarmStage::Store;
                effects.start_catalog_store(catalog, token);
                FareCatalogWarmEvent::Saving { token }
            }
            Ok(FareCatalogProviderResult::Unavailable) => {
                self.release(token);
                FareCatalogWarmEvent::Finished {
                    outcome: FareCatalogWarmOutcome::Unavailable,
                    token,
                }
            }
            Err(_) => {
                self.release(token);
                FareCatalogWarmEvent::Finished {
                    outcome: FareCatalogWarmOutcome::ProviderFailed,
                    token,
                }
            }
        }
    }

    /// Accept the exact save callback and swallow either outcome after cleanup.
    pub fn complete_store<E>(
        &mut self,
        token: FareCatalogWarmToken,
        outcome: Result<(), E>,
    ) -> FareCatalogWarmEvent {
        let Some(active) = self.active_by_token.get(&token) else {
            return FareCatalogWarmEvent::Ignored;
        };
        // provider-stage or stale callbacks cannot release the active fetch owner
        if active.stage != FareCatalogWarmStage::Store {
            return FareCatalogWarmEvent::Ignored;
        }
        self.release(token);
        FareCatalogWarmEvent::Finished {
            // both save outcomes resolve the best-effort warm promise
            outcome: if outcome.is_ok() {
                FareCatalogWarmOutcome::Stored
            } else {
                FareCatalogWarmOutcome::StoreFailed
            },
            token,
        }
    }

    /// Release only the exact token owner from both process-local indexes.
    fn release(&mut self, token: FareCatalogWarmToken) {
        let Some(active) = self.active_by_token.remove(&token) else {
            return;
        };
        // a defensive token check prevents stale cleanup from deleting a replacement owner
        if self.key_owners.get(&active.key) == Some(&token) {
            self.key_owners.remove(&active.key);
        }
    }

    /// retire one exact local reservation without claiming provider cancellation
    pub(super) fn retire_exact(&mut self, token: FareCatalogWarmToken) {
        self.release(token);
    }
}

impl Default for FareCatalogWarmState {
    /// Preserve the same nonzero first token as explicit construction.
    fn default() -> Self {
        Self::new()
    }
}

/// Keep provider, store, Pacific clock, and due-candidate I/O injectable.
pub trait FareCatalogRefreshEffects {
    type Catalog;
    type Error;

    /// Return the current WSF/Pacific calendar date as `yyyy-MM-dd`.
    fn current_pacific_trip_date(&mut self) -> String;

    /// Initiate one provider catalog promise without awaiting it.
    fn start_catalog_provider(&mut self, request: &FareCatalogRequest, token: FareCatalogWarmToken);

    /// Initiate one cache save for an official catalog or policy no-fare result.
    fn start_catalog_store(&mut self, catalog: Self::Catalog, token: FareCatalogWarmToken);

    /// Read wall-clock milliseconds when the due phase begins.
    fn now_epoch_milliseconds(&mut self) -> i64;

    /// Select the oldest due, nonpast catalog requests in store order.
    fn find_refresh_candidates(
        &mut self,
        before_epoch_seconds: i64,
        limit: usize,
    ) -> Result<Vec<FareCatalogRequest>, Self::Error>;
}

/// Distinguish a cacheable official result from the adapter's safe unavailable state.
pub enum FareCatalogProviderResult<C> {
    Cacheable(C),
    Unavailable,
}

/// Report whether a warm started or coalesced to immediate success.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FareCatalogWarmAdmission {
    Coalesced,
    Started(FareCatalogWarmToken),
}

/// Reduce swallowed provider/store failures to fixed internal outcomes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FareCatalogWarmOutcome {
    Stored,
    Unavailable,
    ProviderFailed,
    StoreFailed,
}

/// Report one provider or store callback without exposing swallowed error details.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FareCatalogWarmEvent {
    Ignored,
    Saving {
        token: FareCatalogWarmToken,
    },
    Finished {
        outcome: FareCatalogWarmOutcome,
        token: FareCatalogWarmToken,
    },
}

/// Count daily batch outcomes without provider or fare contents.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct FareCatalogTodayResult {
    pub coalesced: usize,
    pub provider_failed: usize,
    pub started: usize,
    pub store_failed: usize,
    pub stored: usize,
    pub unavailable: usize,
}

/// Report the required due selection and detached dispatch boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FareCatalogDueDispatch {
    pub before_epoch_seconds: i64,
    pub coalesced: usize,
    pub selected: usize,
    pub started: usize,
}

/// Return the completed admin-operation composition without detached outcomes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FareCatalogRefreshResult {
    pub due: FareCatalogDueDispatch,
    pub today: FareCatalogTodayResult,
}

/// Only due-candidate selection is an awaited operation-level failure.
#[derive(Debug, Eq, PartialEq)]
pub enum FareCatalogRefreshError<E> {
    FindDueCandidates(E),
}

/// Return an active daily barrier or a synchronously completed coalesced run.
pub enum FareCatalogRefreshStart {
    Running(RunningFareCatalogRefresh),
    Completed(FareCatalogRefreshResult),
}

/// Report callback progress through daily batches and the final due dispatch.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FareCatalogRefreshProgress {
    Running,
    Completed(FareCatalogRefreshResult),
}

/// Own the current three-request daily barrier until due selection may begin.
pub struct RunningFareCatalogRefresh {
    active_batch: HashSet<FareCatalogWarmToken>,
    next_request_index: usize,
    requests: Vec<FareCatalogRequest>,
    today: FareCatalogTodayResult,
}

impl RunningFareCatalogRefresh {
    /// report exact membership before any callback can cross an effect boundary
    pub(super) fn owns_active_token(&self, token: FareCatalogWarmToken) -> bool {
        self.active_batch.contains(&token)
    }

    /// retire only this barrier's exact local reservations after authority loss
    pub(super) fn retire_active_reservations(&mut self, state: &mut FareCatalogWarmState) -> usize {
        let tokens: Vec<_> = self.active_batch.drain().collect();
        // callbacks already handed to providers are not cancelled by local retirement
        for token in &tokens {
            state.retire_exact(*token);
        }
        tokens.len()
    }

    /// Forward a provider callback, then advance only if its daily warm became terminal.
    pub fn complete_provider<E: FareCatalogRefreshEffects>(
        &mut self,
        token: FareCatalogWarmToken,
        outcome: Result<FareCatalogProviderResult<E::Catalog>, E::Error>,
        state: &mut FareCatalogWarmState,
        effects: &mut E,
    ) -> Result<FareCatalogRefreshProgress, FareCatalogRefreshError<E::Error>> {
        // detached or stale callbacks cannot start a store before barrier membership proof
        if !self.active_batch.contains(&token) || !state.is_provider_token(token) {
            return Ok(FareCatalogRefreshProgress::Running);
        }
        let event = state.complete_provider(token, outcome, effects);
        self.accept_event(event, state, effects)
    }

    /// Forward a store callback, then advance only if its daily warm became terminal.
    pub fn complete_store<E: FareCatalogRefreshEffects>(
        &mut self,
        token: FareCatalogWarmToken,
        outcome: Result<(), E::Error>,
        state: &mut FareCatalogWarmState,
        effects: &mut E,
    ) -> Result<FareCatalogRefreshProgress, FareCatalogRefreshError<E::Error>> {
        // premature or stale store callbacks cannot release the current barrier token
        if !self.active_batch.contains(&token) || !state.is_store_token(token) {
            return Ok(FareCatalogRefreshProgress::Running);
        }
        let event = state.complete_store(token, outcome);
        self.accept_event(event, state, effects)
    }

    /// Apply one terminal event and launch the next three-request batch when empty.
    fn accept_event<E: FareCatalogRefreshEffects>(
        &mut self,
        event: FareCatalogWarmEvent,
        state: &mut FareCatalogWarmState,
        effects: &mut E,
    ) -> Result<FareCatalogRefreshProgress, FareCatalogRefreshError<E::Error>> {
        let FareCatalogWarmEvent::Finished { outcome, token } = event else {
            return Ok(FareCatalogRefreshProgress::Running);
        };
        // detached or stale callbacks cannot advance this run's current batch
        if !self.active_batch.remove(&token) {
            return Ok(FareCatalogRefreshProgress::Running);
        }
        match outcome {
            FareCatalogWarmOutcome::Stored => self.today.stored += 1,
            FareCatalogWarmOutcome::Unavailable => self.today.unavailable += 1,
            FareCatalogWarmOutcome::ProviderFailed => self.today.provider_failed += 1,
            FareCatalogWarmOutcome::StoreFailed => self.today.store_failed += 1,
        }
        // Promise.all keeps the next slice closed until every started warm settles
        if !self.active_batch.is_empty() {
            return Ok(FareCatalogRefreshProgress::Running);
        }
        self.launch_until_waiting_or_complete(state, effects)
    }

    /// Launch source-order slices until one has active work or every request coalesces.
    fn launch_until_waiting_or_complete<E: FareCatalogRefreshEffects>(
        &mut self,
        state: &mut FareCatalogWarmState,
        effects: &mut E,
    ) -> Result<FareCatalogRefreshProgress, FareCatalogRefreshError<E::Error>> {
        // fully coalesced slices resolve immediately and permit the next slice
        while self.next_request_index < self.requests.len() {
            let batch_end =
                (self.next_request_index + FARE_CATALOG_TODAY_CONCURRENCY).min(self.requests.len());
            // slice map preserves canonical direction order within each barrier
            for request_index in self.next_request_index..batch_end {
                match state.start(&self.requests[request_index], effects) {
                    FareCatalogWarmAdmission::Coalesced => self.today.coalesced += 1,
                    FareCatalogWarmAdmission::Started(token) => {
                        self.today.started += 1;
                        self.active_batch.insert(token);
                    }
                }
            }
            self.next_request_index = batch_end;
            // a nonempty Promise.all barrier must settle before the next slice
            if !self.active_batch.is_empty() {
                return Ok(FareCatalogRefreshProgress::Running);
            }
        }
        let due = dispatch_due_fare_catalogs(state, effects)?;
        Ok(FareCatalogRefreshProgress::Completed(
            FareCatalogRefreshResult {
                due,
                today: self.today,
            },
        ))
    }
}

/// Start the admin operation's awaited today phase before due selection.
pub fn start_fare_catalog_refresh<E: FareCatalogRefreshEffects>(
    state: &mut FareCatalogWarmState,
    effects: &mut E,
) -> Result<FareCatalogRefreshStart, FareCatalogRefreshError<E::Error>> {
    let trip_date = effects.current_pacific_trip_date();
    let mut running = RunningFareCatalogRefresh {
        active_batch: HashSet::new(),
        next_request_index: 0,
        requests: fare_catalog_requests_for_date(&trip_date),
        today: FareCatalogTodayResult::default(),
    };
    match running.launch_until_waiting_or_complete(state, effects)? {
        FareCatalogRefreshProgress::Running => Ok(FareCatalogRefreshStart::Running(running)),
        FareCatalogRefreshProgress::Completed(result) => {
            Ok(FareCatalogRefreshStart::Completed(result))
        }
    }
}

/// Select a required bounded due batch, then start every entry without awaiting it.
fn dispatch_due_fare_catalogs<E: FareCatalogRefreshEffects>(
    state: &mut FareCatalogWarmState,
    effects: &mut E,
) -> Result<FareCatalogDueDispatch, FareCatalogRefreshError<E::Error>> {
    let now_epoch_milliseconds = effects.now_epoch_milliseconds();
    let before_epoch_seconds =
        now_epoch_milliseconds.div_euclid(1_000) - FARE_CATALOG_DUE_AGE_SECONDS;
    let requests = effects
        .find_refresh_candidates(before_epoch_seconds, FARE_CATALOG_DUE_LIMIT)
        .map_err(FareCatalogRefreshError::FindDueCandidates)?;
    let selected = requests.len();
    let mut started = 0;
    let mut coalesced = 0;
    // due entries are intentionally launched as untracked background warms
    for request in &requests {
        match state.start(request, effects) {
            FareCatalogWarmAdmission::Coalesced => coalesced += 1,
            FareCatalogWarmAdmission::Started(_) => started += 1,
        }
    }
    Ok(FareCatalogDueDispatch {
        before_epoch_seconds,
        coalesced,
        selected,
        started,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ADMIN_SOURCE: &str = include_str!("../../../server/lib/admin/operations.ts");
    const CONTRACT_SOURCE: &str = include_str!("../../../shared/contracts/backendOperations.ts");
    const FARE_SOURCE: &str = include_str!("../../../server/lib/fareCache.ts");
    const POLICY_SOURCE: &str = include_str!("../../../shared/lib/fareCollectionPolicy.ts");
    const SERVER_SOURCE: &str = include_str!("../../../server/server.ts");

    // prove canonical direction order, date projection, and directional key identity
    #[test]
    fn canonical_today_requests_preserve_audited_directionality() {
        let requests = fare_catalog_requests_for_date("2026-07-20");
        assert_eq!(requests.len(), 31);
        assert_eq!(requests[0], request("1", "10", "2026-07-20"));
        assert_eq!(requests[1], request("1", "13", "2026-07-20"));
        assert_eq!(requests.last(), Some(&request("20", "22", "2026-07-20")));
        assert!(requests.iter().all(|request| request.round_trip));
        assert!(!requests.iter().any(|request| {
            request.departing_terminal_id == "13" && request.arriving_terminal_id == "1"
        }));
        assert_eq!(requests[1].warm_key(), "catalog:1:13:2026-07-20");
        assert!(POLICY_SOURCE.contains("const FARE_COLLECTED_DIRECTIONS = ["));
        assert!(FARE_SOURCE.contains("FARE_COLLECTION_POLICY.filter(({ fareCollected })"));
    }

    // prove admission coalesces, unavailable skips store, and terminal cleanup permits retry
    #[test]
    fn per_key_warm_coalesces_and_releases_after_unavailable_or_failure() {
        let request = request("16", "21", "2026-07-20");
        let mut state = FareCatalogWarmState::new();
        let mut effects = Effects::new();
        let FareCatalogWarmAdmission::Started(first) = state.start(&request, &mut effects) else {
            panic!("first warm must own the key");
        };
        assert_eq!(
            state.start(&request, &mut effects),
            FareCatalogWarmAdmission::Coalesced
        );
        assert_eq!(effects.fetches.len(), 1);
        assert_eq!(
            state.complete_provider(
                first,
                Ok::<_, &'static str>(FareCatalogProviderResult::Unavailable),
                &mut effects,
            ),
            FareCatalogWarmEvent::Finished {
                outcome: FareCatalogWarmOutcome::Unavailable,
                token: first,
            }
        );
        assert!(!state.is_in_flight(&request));

        let FareCatalogWarmAdmission::Started(second) = state.start(&request, &mut effects) else {
            panic!("released key must be retryable");
        };
        assert_eq!(
            state.complete_provider::<Effects>(second, Err("provider failed"), &mut effects),
            FareCatalogWarmEvent::Finished {
                outcome: FareCatalogWarmOutcome::ProviderFailed,
                token: second,
            }
        );
        assert!(effects.saves.is_empty());
        assert!(FARE_SOURCE.contains("if (inFlight.has(key))"));
        assert!(FARE_SOURCE.contains(".catch(() =>"));
    }

    // prove cacheable results save before release and store failures are swallowed
    #[test]
    fn cacheable_warm_holds_key_through_store_and_swallows_store_failure() {
        let request = request("1", "13", "2026-07-20");
        let mut state = FareCatalogWarmState::new();
        let mut effects = Effects::new();
        let FareCatalogWarmAdmission::Started(token) = state.start(&request, &mut effects) else {
            panic!("warm must start");
        };
        assert_eq!(
            state.complete_provider(
                token,
                Ok::<_, &'static str>(FareCatalogProviderResult::Cacheable("catalog-a")),
                &mut effects,
            ),
            FareCatalogWarmEvent::Saving { token }
        );
        assert!(state.is_in_flight(&request));
        assert_eq!(effects.saves, vec![(token, "catalog-a")]);
        assert_eq!(
            state.complete_store(token, Err("store failed")),
            FareCatalogWarmEvent::Finished {
                outcome: FareCatalogWarmOutcome::StoreFailed,
                token,
            }
        );
        assert!(!state.is_in_flight(&request));

        let FareCatalogWarmAdmission::Started(retry) = state.start(&request, &mut effects) else {
            panic!("store failure cleanup must permit retry");
        };
        assert_eq!(
            state.complete_provider(
                retry,
                Ok::<_, &'static str>(FareCatalogProviderResult::Cacheable("catalog-b")),
                &mut effects,
            ),
            FareCatalogWarmEvent::Saving { token: retry }
        );
        assert_eq!(
            state.complete_store::<&'static str>(retry, Ok(())),
            FareCatalogWarmEvent::Finished {
                outcome: FareCatalogWarmOutcome::Stored,
                token: retry,
            }
        );
        assert!(!state.is_in_flight(&request));
    }

    // prove daily three-wide barriers finish before required due selection and detached dispatch
    #[test]
    fn admin_composition_batches_today_then_selects_and_detaches_due_entries() {
        let mut state = FareCatalogWarmState::new();
        let mut effects = Effects::new();
        effects.due_requests = vec![
            request("16", "21", "2026-07-21"),
            request("16", "21", "2026-07-21"),
        ];
        let FareCatalogRefreshStart::Running(mut running) =
            start_fare_catalog_refresh(&mut state, &mut effects).unwrap()
        else {
            panic!("first today batch must be running");
        };
        assert_eq!(effects.fetches.len(), FARE_CATALOG_TODAY_CONCURRENCY);
        assert_eq!(effects.fetches[0].request, request("1", "10", "2026-07-20"));
        let first_batch = effects.fetch_tokens();
        assert_eq!(
            running
                .complete_provider(
                    first_batch[0],
                    Ok(FareCatalogProviderResult::Cacheable("catalog-first")),
                    &mut state,
                    &mut effects,
                )
                .unwrap(),
            FareCatalogRefreshProgress::Running
        );
        assert_eq!(
            running
                .complete_store(first_batch[0], Err("save failed"), &mut state, &mut effects)
                .unwrap(),
            FareCatalogRefreshProgress::Running
        );
        assert_eq!(
            running
                .complete_provider(
                    first_batch[1],
                    Ok(FareCatalogProviderResult::Unavailable),
                    &mut state,
                    &mut effects,
                )
                .unwrap(),
            FareCatalogRefreshProgress::Running
        );
        assert_eq!(effects.fetches.len(), 3);
        assert_eq!(
            running
                .complete_provider::<Effects>(
                    first_batch[2],
                    Err("provider failed"),
                    &mut state,
                    &mut effects,
                )
                .unwrap(),
            FareCatalogRefreshProgress::Running
        );
        assert_eq!(effects.fetches.len(), 6);

        let result = finish_today_with_unavailable(&mut running, &mut state, &mut effects);
        assert_eq!(
            result.today,
            FareCatalogTodayResult {
                coalesced: 0,
                provider_failed: 1,
                started: 31,
                store_failed: 1,
                stored: 0,
                unavailable: 29,
            }
        );
        assert_eq!(result.due.selected, 2);
        assert_eq!(result.due.started, 1);
        assert_eq!(result.due.coalesced, 1);
        assert_eq!(result.due.before_epoch_seconds, 1_778_000_000 - 21_600);
        assert_eq!(effects.find_calls, vec![(1_777_978_400, 12)]);
        assert_eq!(effects.fetches.len(), 32);
        assert!(state.is_in_flight(&request("16", "21", "2026-07-21")));
        assert!(ADMIN_SOURCE.contains("await warmTodayFareCatalogs();"));
        assert!(ADMIN_SOURCE.contains("await warmDueFareCatalogs();"));
        assert!(FARE_SOURCE.contains("const FARE_WARM_CONCURRENCY = 3;"));
    }

    // prove due selection failure remains operation-level while per-entry failures do not
    #[test]
    fn due_selection_failure_rejects_only_after_today_finishes() {
        let mut state = FareCatalogWarmState::new();
        let mut effects = Effects::new();
        effects.fail_find = true;
        let FareCatalogRefreshStart::Running(mut running) =
            start_fare_catalog_refresh(&mut state, &mut effects).unwrap()
        else {
            panic!("today hydration must start");
        };
        let error = finish_today(&mut running, &mut state, &mut effects)
            .expect_err("due selection must fail");
        assert_eq!(
            error,
            FareCatalogRefreshError::FindDueCandidates("find failed")
        );
        assert_eq!(effects.fetches.len(), 31);
        assert_eq!(effects.find_calls.len(), 1);
    }

    // prove registry lease, preserved cadence, retry, and untracked shutdown contracts
    #[test]
    fn metadata_matches_admin_registry_and_canonical_operation_contract() {
        assert_eq!(FARE_CATALOG_ADMIN_OPERATION, "fare-catalog-refresh");
        assert_eq!(FARE_CATALOG_LEASE_MS, 900_000);
        assert_eq!(FARE_CATALOG_LEASE_RENEWAL_MS, 450_000);
        assert_eq!(FARE_CATALOG_DEFERRED_STARTUP_DELAY_MS, 60_000);
        assert_eq!(FARE_CATALOG_DUE_LIMIT, 12);
        assert_eq!(FARE_CATALOG_REFRESH_CADENCE.daily_hour, 0);
        assert_eq!(FARE_CATALOG_REFRESH_CADENCE.daily_minute, 5);
        assert_eq!(FARE_CATALOG_REFRESH_CADENCE.hourly_minute, 15);
        assert!(CONTRACT_SOURCE.contains("id: \"job.fare-catalog-refresh\""));
        assert!(CONTRACT_SOURCE.contains("per-entry warm failures are swallowed"));
        assert!(CONTRACT_SOURCE.contains("inner due-entry background warms are untracked"));
        assert!(
            SERVER_SOURCE
                .contains("{ hour: 0, minute: 5, second: 0, tz: \"America/Los_Angeles\" }")
        );
        assert!(SERVER_SOURCE.contains("{ minute: 15, second: 0 }"));
    }

    #[derive(Clone, Debug)]
    struct FetchStart {
        request: FareCatalogRequest,
        token: FareCatalogWarmToken,
    }

    struct Effects {
        due_requests: Vec<FareCatalogRequest>,
        fail_find: bool,
        fetches: Vec<FetchStart>,
        find_calls: Vec<(i64, usize)>,
        saves: Vec<(FareCatalogWarmToken, &'static str)>,
    }

    impl Effects {
        /// Construct the fixed Pacific-date and clock effect fixture.
        fn new() -> Self {
            Self {
                due_requests: Vec::new(),
                fail_find: false,
                fetches: Vec::new(),
                find_calls: Vec::new(),
                saves: Vec::new(),
            }
        }

        /// Snapshot provider tokens in initiation order.
        fn fetch_tokens(&self) -> Vec<FareCatalogWarmToken> {
            self.fetches.iter().map(|fetch| fetch.token).collect()
        }
    }

    impl FareCatalogRefreshEffects for Effects {
        type Catalog = &'static str;
        type Error = &'static str;

        /// Return the fixed Pacific service date without a clock package.
        fn current_pacific_trip_date(&mut self) -> String {
            "2026-07-20".to_owned()
        }

        /// Capture one provider start without network access.
        fn start_catalog_provider(
            &mut self,
            request: &FareCatalogRequest,
            token: FareCatalogWarmToken,
        ) {
            self.fetches.push(FetchStart {
                request: request.clone(),
                token,
            });
        }

        /// Capture one cache save start without database access.
        fn start_catalog_store(&mut self, catalog: Self::Catalog, token: FareCatalogWarmToken) {
            self.saves.push((token, catalog));
        }

        /// Return a clock with discarded milliseconds to prove Math.floor behavior.
        fn now_epoch_milliseconds(&mut self) -> i64 {
            1_778_000_000_999
        }

        /// Return or reject the configured bounded candidate selection.
        fn find_refresh_candidates(
            &mut self,
            before_epoch_seconds: i64,
            limit: usize,
        ) -> Result<Vec<FareCatalogRequest>, Self::Error> {
            self.find_calls.push((before_epoch_seconds, limit));
            // required candidate selection failure rejects the registry operation
            if self.fail_find {
                return Err("find failed");
            }
            Ok(self.due_requests.clone())
        }
    }

    /// Finish every remaining daily provider call as unavailable.
    fn finish_today_with_unavailable(
        running: &mut RunningFareCatalogRefresh,
        state: &mut FareCatalogWarmState,
        effects: &mut Effects,
    ) -> FareCatalogRefreshResult {
        let mut processed = 3;
        // each callback may synchronously launch the next three-request slice
        loop {
            let tokens = effects.fetch_tokens();
            // settle every newly launched daily token before inspecting progress
            while processed < tokens.len().min(31) {
                let progress = running
                    .complete_provider(
                        tokens[processed],
                        Ok(FareCatalogProviderResult::Unavailable),
                        state,
                        effects,
                    )
                    .expect("due selection succeeds");
                processed += 1;
                // only the final daily callback may complete the operation
                if let FareCatalogRefreshProgress::Completed(result) = progress {
                    return result;
                }
            }
        }
    }

    /// Finish today as unavailable and preserve a possible required due error.
    fn finish_today(
        running: &mut RunningFareCatalogRefresh,
        state: &mut FareCatalogWarmState,
        effects: &mut Effects,
    ) -> Result<FareCatalogRefreshResult, FareCatalogRefreshError<&'static str>> {
        let mut processed = 0;
        // daily slices remain bounded even when every provider returns unavailable
        loop {
            let tokens = effects.fetch_tokens();
            // settle all currently initiated daily tokens in order
            while processed < tokens.len().min(31) {
                match running.complete_provider(
                    tokens[processed],
                    Ok(FareCatalogProviderResult::Unavailable),
                    state,
                    effects,
                ) {
                    Ok(FareCatalogRefreshProgress::Running) => processed += 1,
                    Ok(FareCatalogRefreshProgress::Completed(result)) => return Ok(result),
                    Err(error) => return Err(error),
                }
            }
        }
    }

    /// Construct one directional catalog request fixture.
    fn request(departing: &str, arriving: &str, trip_date: &str) -> FareCatalogRequest {
        FareCatalogRequest {
            arriving_terminal_id: arriving.to_owned(),
            departing_terminal_id: departing.to_owned(),
            round_trip: true,
            trip_date: trip_date.to_owned(),
        }
    }
}
