//! WSF schedule freshness admission and bounded directed-pair refresh orchestration.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

pub const WSF_SCHEDULE_REFRESH_CONCURRENCY: usize = 4;

/// Identify one public schedule refresh target without collapsing empty strings into absence.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WsfScheduleRefreshTarget {
    pub date: String,
    pub mate_id: Option<String>,
    pub terminal_id: Option<String>,
}

impl WsfScheduleRefreshTarget {
    /// Build the exact JavaScript nullish-coalescing single-flight key.
    pub fn key(&self) -> String {
        format!(
            "{}:{}:{}",
            self.date,
            self.terminal_id.as_deref().unwrap_or("*"),
            self.mate_id.as_deref().unwrap_or("*")
        )
    }

    /// Preserve JavaScript string truthiness for schedule lookup and pair selection.
    fn explicit_terminal_id(&self) -> Option<&str> {
        self.terminal_id
            .as_deref()
            .filter(|value| !value.is_empty())
    }

    /// Preserve JavaScript string truthiness for explicit pair selection.
    fn explicit_mate_id(&self) -> Option<&str> {
        self.mate_id.as_deref().filter(|value| !value.is_empty())
    }
}

/// Carry one directed schedule pair in provider enumeration order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WsfSchedulePair {
    pub mate_id: String,
    pub terminal_id: String,
}

/// Preserve the provider's nullable parsed schedule validity interval.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WsfScheduleValidRange {
    pub from: f64,
    pub to: f64,
}

/// Fence one asynchronous pair callback to the launch that owns it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WsfSchedulePairToken {
    generation: WsfScheduleRefreshGeneration,
    sequence: u64,
}

/// Fence one target admission so stale cleanup cannot release a replacement refresh.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WsfScheduleRefreshGeneration {
    sequence: u64,
    state_id: u64,
}

static NEXT_WSF_SCHEDULE_REFRESH_STATE_ID: AtomicU64 = AtomicU64::new(1);

/// Keep cache, pair discovery, timing, and asynchronous pair initiation injectable.
pub trait WsfScheduleRefreshEffects {
    type Error;

    /// Fetch and parse the WSF schedule cache-flush timestamp.
    fn fetch_cache_flush_date(&mut self) -> Result<f64, Self::Error>;

    /// Check one explicit generated schedule key in the current memory cache.
    fn has_explicit_schedule(&mut self, terminal_id: &str, mate_id: &str, date: &str) -> bool;

    /// Check whether any cached schedule has already fetched the selected date.
    fn has_fetched_date(&mut self, date: &str) -> bool;

    /// Refresh cached tidal cancellation slots on the unchanged-cache branch.
    fn refresh_cached_tidal_cancellations(
        &mut self,
        target: &WsfScheduleRefreshTarget,
    ) -> Result<(), Self::Error>;

    /// Fetch and parse the provider's optional valid schedule range.
    fn fetch_valid_range(&mut self) -> Result<Option<WsfScheduleValidRange>, Self::Error>;

    /// Enumerate every cached terminal mate pair in its current stable order.
    fn all_schedule_pairs(&mut self) -> Vec<WsfSchedulePair>;

    /// Initiate one pair update without awaiting its result.
    fn start_schedule_pair(
        &mut self,
        worker_index: usize,
        pair_index: usize,
        pair: &WsfSchedulePair,
        date: &str,
        valid_range: Option<WsfScheduleValidRange>,
        token: WsfSchedulePairToken,
    );

    /// Reconcile cached crossing timing after a skipped or completed refresh.
    fn update_timing(&mut self) -> Result<(), Self::Error>;
}

/// Name each rejecting boundary before the pair worker pool is returned.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfScheduleRefreshPhase {
    FetchCacheFlushDate,
    RefreshCachedTidalCancellations,
    FetchValidRange,
    UpdateTiming,
}

/// Preserve one outer refresh failure without retrying or changing the flush marker.
#[derive(Debug, Eq, PartialEq)]
pub struct WsfScheduleRefreshError<E> {
    pub phase: WsfScheduleRefreshPhase,
    pub source: E,
}

/// Track the process-local flush marker and exact active target generations.
pub struct WsfScheduleRefreshState {
    active_targets: HashMap<String, WsfScheduleRefreshGeneration>,
    last_flush_date: Option<f64>,
    next_generation: u64,
    state_id: u64,
}

impl Default for WsfScheduleRefreshState {
    /// Preserve the same first generation as explicit construction.
    fn default() -> Self {
        Self::new()
    }
}

impl WsfScheduleRefreshState {
    /// Construct empty process-local state with the first nonzero generation ready.
    pub fn new() -> Self {
        Self {
            active_targets: HashMap::new(),
            last_flush_date: None,
            next_generation: 1,
            state_id: next_wsf_schedule_refresh_state_id(),
        }
    }

    /// Construct state around a previously observed provider flush timestamp.
    pub fn with_last_flush_date(last_flush_date: f64) -> Self {
        Self {
            last_flush_date: Some(last_flush_date),
            ..Self::new()
        }
    }

    /// Expose the current flush marker for health projection and tests.
    pub const fn last_flush_date(&self) -> Option<f64> {
        self.last_flush_date
    }

    /// Report whether one exact nullish target key currently owns the single flight.
    pub fn is_active(&self, target: &WsfScheduleRefreshTarget) -> bool {
        self.active_targets.contains_key(&target.key())
    }

    /// Claim one target or return its existing generation for promise-style joining.
    fn claim(
        &mut self,
        key: &str,
    ) -> Result<WsfScheduleRefreshGeneration, WsfScheduleRefreshGeneration> {
        // identical target calls share the already-running promise
        if let Some(generation) = self.active_targets.get(key) {
            return Err(*generation);
        }
        let generation = WsfScheduleRefreshGeneration {
            sequence: self.next_generation,
            state_id: self.state_id,
        };
        self.next_generation = self
            .next_generation
            .checked_add(1)
            .expect("WSF schedule refresh generation space exhausted");
        self.active_targets.insert(key.to_owned(), generation);
        Ok(generation)
    }

    /// Release only the exact generation that originally claimed the target.
    fn release(&mut self, key: &str, generation: WsfScheduleRefreshGeneration) -> bool {
        // a stale callback cannot delete a replacement target owner
        if self.active_targets.get(key) != Some(&generation) {
            return false;
        }
        self.active_targets.remove(key);
        true
    }

    /// Prove the exact state and active target still own one admitted generation.
    fn owns(&self, key: &str, generation: WsfScheduleRefreshGeneration) -> bool {
        generation.state_id == self.state_id && self.active_targets.get(key) == Some(&generation)
    }

    /// Prove one rejected pool still belongs to this state after target release.
    fn owns_state(&self, generation: WsfScheduleRefreshGeneration) -> bool {
        generation.state_id == self.state_id
    }
}

/// Allocate one process-unique state identity without wrapping into foreign authority.
fn next_wsf_schedule_refresh_state_id() -> u64 {
    NEXT_WSF_SCHEDULE_REFRESH_STATE_ID
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
            current.checked_add(1)
        })
        .expect("WSF schedule refresh state id space exhausted")
}

/// Report admission, unchanged-cache completion, or an active full refresh.
pub enum WsfScheduleRefreshStart {
    Joined {
        generation: WsfScheduleRefreshGeneration,
    },
    SkippedFresh,
    CompletedEmpty(WsfScheduleRefreshResult),
    Running(Box<RunningWsfScheduleRefresh>),
}

/// Preserve aggregate completion fields without schedule or provider contents.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WsfScheduleRefreshResult {
    pub schedule_pairs: usize,
    pub slot_counts: Vec<usize>,
    pub total_slots: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct ActiveScheduleWorker {
    pair_index: usize,
    token: WsfSchedulePairToken,
}

/// Report one pair callback while preserving non-cancelling Promise-all failure behavior.
#[derive(Debug, Eq, PartialEq)]
pub enum WsfSchedulePairPoolEvent<E> {
    Ignored,
    Running,
    Succeeded,
    Failure {
        background_settled: bool,
        first: bool,
        source: E,
    },
    SettledAfterFailure,
}

/// Model the shared-index four-worker queue and ordered slot-count projection.
pub struct WsfSchedulePairPool {
    active_workers: [Option<ActiveScheduleWorker>; WSF_SCHEDULE_REFRESH_CONCURRENCY],
    barrier_failed: bool,
    date: String,
    next_pair_index: usize,
    next_token: u64,
    pairs: Vec<WsfSchedulePair>,
    slot_counts: Vec<Option<usize>>,
    valid_range: Option<WsfScheduleValidRange>,
}

impl WsfSchedulePairPool {
    /// Launch up to four initial workers before returning to the outer refresh.
    fn start<E: WsfScheduleRefreshEffects>(
        generation: WsfScheduleRefreshGeneration,
        pairs: Vec<WsfSchedulePair>,
        date: String,
        valid_range: Option<WsfScheduleValidRange>,
        effects: &mut E,
    ) -> Self {
        let slot_counts = (0..pairs.len()).map(|_| None).collect();
        let mut pool = Self {
            active_workers: [None; WSF_SCHEDULE_REFRESH_CONCURRENCY],
            barrier_failed: false,
            date,
            next_pair_index: 0,
            next_token: 1,
            pairs,
            slot_counts,
            valid_range,
        };
        let worker_count = WSF_SCHEDULE_REFRESH_CONCURRENCY.min(pool.pairs.len());
        // Array.from starts workers in ascending order until each reaches its first await
        for worker_index in 0..worker_count {
            pool.launch_next(generation, worker_index, effects);
        }
        pool
    }

    /// Report whether the outer Promise-all has already rejected.
    pub const fn barrier_failed(&self) -> bool {
        self.barrier_failed
    }

    /// Report whether every surviving worker has exhausted or failed its queue.
    pub fn background_settled(&self) -> bool {
        self.active_workers.iter().all(Option::is_none)
    }

    /// report whether one exact callback token still owns an active worker slot.
    fn accepts(&self, token: WsfSchedulePairToken) -> bool {
        self.active_workers
            .iter()
            .any(|worker| worker.map(|active| active.token) == Some(token))
    }

    /// Materialize one owned payload only after its exact active token is located.
    fn complete_with<E: WsfScheduleRefreshEffects, P>(
        &mut self,
        token: WsfSchedulePairToken,
        payload: P,
        effects: &mut E,
        materialize: impl FnOnce(P, &mut E) -> Result<usize, E::Error>,
    ) -> WsfSchedulePairPoolEvent<E::Error> {
        let Some(worker_index) = self
            .active_workers
            .iter()
            .position(|worker| worker.map(|active| active.token) == Some(token))
        else {
            return WsfSchedulePairPoolEvent::Ignored;
        };
        let active = self.active_workers[worker_index]
            .take()
            .expect("located WSF schedule worker remains active");
        let outcome = materialize(payload, effects);
        // one rejected async worker exits its loop while the other workers continue
        let slot_count = match outcome {
            Ok(slot_count) => slot_count,
            Err(source) => {
                let first = !self.barrier_failed;
                self.barrier_failed = true;
                return WsfSchedulePairPoolEvent::Failure {
                    background_settled: self.background_settled(),
                    first,
                    source,
                };
            }
        };
        self.slot_counts[active.pair_index] = Some(slot_count);
        // successful workers immediately claim the next pair before checking the barrier
        if self.next_pair_index < self.pairs.len() {
            self.launch_next(token.generation, worker_index, effects);
        }
        // surviving workers continue after Promise-all has rejected
        if self.barrier_failed {
            return if self.background_settled() {
                WsfSchedulePairPoolEvent::SettledAfterFailure
            } else {
                WsfSchedulePairPoolEvent::Running
            };
        }
        // successful Promise-all resolves only after every worker has settled
        if self.background_settled() {
            WsfSchedulePairPoolEvent::Succeeded
        } else {
            WsfSchedulePairPoolEvent::Running
        }
    }

    /// Consume ordered counts only after every pair fulfills without rejection.
    fn into_successful_slot_counts(self) -> Option<Vec<usize>> {
        // partial, active, or failed pools cannot produce completion telemetry
        if self.barrier_failed
            || !self.background_settled()
            || self.next_pair_index < self.pairs.len()
        {
            return None;
        }
        self.slot_counts.into_iter().collect()
    }

    /// Claim one shared pair index and initiate it for the chosen worker.
    fn launch_next<E: WsfScheduleRefreshEffects>(
        &mut self,
        generation: WsfScheduleRefreshGeneration,
        worker_index: usize,
        effects: &mut E,
    ) {
        let pair_index = self.next_pair_index;
        self.next_pair_index += 1;
        let token = WsfSchedulePairToken {
            generation,
            sequence: self.next_token,
        };
        self.next_token = self
            .next_token
            .checked_add(1)
            .expect("WSF schedule pair token space exhausted");
        self.active_workers[worker_index] = Some(ActiveScheduleWorker { pair_index, token });
        effects.start_schedule_pair(
            worker_index,
            pair_index,
            &self.pairs[pair_index],
            &self.date,
            self.valid_range,
            token,
        );
    }
}

/// Hold one admitted full refresh until its pair barrier succeeds or rejects.
pub struct RunningWsfScheduleRefresh {
    generation: WsfScheduleRefreshGeneration,
    pool: WsfSchedulePairPool,
    target_key: String,
}

impl RunningWsfScheduleRefresh {
    /// return the exact owned generation
    pub const fn generation(&self) -> WsfScheduleRefreshGeneration {
        self.generation
    }

    /// prove a callback is live in this exact state before any authority side effect.
    pub(super) fn accepts_pair_callback(
        &self,
        state: &WsfScheduleRefreshState,
        token: WsfSchedulePairToken,
    ) -> bool {
        let owns_outer =
            self.pool.barrier_failed() || state.owns(&self.target_key, self.generation);
        token.generation == self.generation
            && state.owns_state(self.generation)
            && owns_outer
            && self.pool.accepts(token)
    }

    /// Forward one pair completion and release the outer single flight on first rejection.
    pub fn complete_pair<E: WsfScheduleRefreshEffects>(
        &mut self,
        token: WsfSchedulePairToken,
        outcome: Result<usize, E::Error>,
        state: &mut WsfScheduleRefreshState,
        effects: &mut E,
    ) -> WsfSchedulePairPoolEvent<E::Error> {
        self.complete_pair_with(token, outcome, state, effects, |outcome, _effects| outcome)
    }

    /// Materialize one callback only after exact state, generation, and token ownership.
    pub(super) fn complete_pair_with<E: WsfScheduleRefreshEffects, P>(
        &mut self,
        token: WsfSchedulePairToken,
        payload: P,
        state: &mut WsfScheduleRefreshState,
        effects: &mut E,
        materialize: impl FnOnce(P, &mut E) -> Result<usize, E::Error>,
    ) -> WsfSchedulePairPoolEvent<E::Error> {
        // rejected survivors retain state-bound custody after the target claim is released
        if !self.accepts_pair_callback(state, token) {
            return WsfSchedulePairPoolEvent::Ignored;
        }
        let event = self
            .pool
            .complete_with(token, payload, effects, materialize);
        // the outer promise rejects and runs finally on the first worker rejection
        if matches!(event, WsfSchedulePairPoolEvent::Failure { first: true, .. }) {
            state.release(&self.target_key, self.generation);
        }
        event
    }

    /// Reconcile timing and release the target only after the successful pair barrier.
    pub fn finish<E: WsfScheduleRefreshEffects>(
        self,
        state: &mut WsfScheduleRefreshState,
        effects: &mut E,
    ) -> Result<WsfScheduleRefreshResult, WsfScheduleRefreshFinishError<E::Error>> {
        let Some(slot_counts) = self.pool.into_successful_slot_counts() else {
            return Err(WsfScheduleRefreshFinishError::PoolNotSuccessful);
        };
        let total_slots = slot_counts.iter().sum();
        // updateTiming runs after completion logging and before outer finally cleanup
        if let Err(source) = effects.update_timing() {
            state.release(&self.target_key, self.generation);
            return Err(WsfScheduleRefreshFinishError::UpdateTiming(source));
        }
        state.release(&self.target_key, self.generation);
        Ok(WsfScheduleRefreshResult {
            schedule_pairs: slot_counts.len(),
            slot_counts,
            total_slots,
        })
    }

    /// release the exact local generation
    pub fn abandon(self, state: &mut WsfScheduleRefreshState) -> bool {
        state.release(&self.target_key, self.generation)
    }
}

/// Reject premature completion while preserving a real final timing failure.
#[derive(Debug, Eq, PartialEq)]
pub enum WsfScheduleRefreshFinishError<E> {
    PoolNotSuccessful,
    UpdateTiming(E),
}

/// Admit one exact target, apply the cache guard, and start its bounded pair pool.
pub fn start_wsf_schedule_refresh<E: WsfScheduleRefreshEffects>(
    state: &mut WsfScheduleRefreshState,
    target: WsfScheduleRefreshTarget,
    effects: &mut E,
) -> Result<WsfScheduleRefreshStart, WsfScheduleRefreshError<E::Error>> {
    let target_key = target.key();
    let generation = match state.claim(&target_key) {
        Ok(generation) => generation,
        Err(generation) => return Ok(WsfScheduleRefreshStart::Joined { generation }),
    };
    let cleanup_key = target_key.clone();
    let result = start_claimed_wsf_schedule_refresh(state, target, target_key, generation, effects);
    // synchronous outer failures run the same exact-generation finally cleanup
    if result.is_err() {
        state.release(&cleanup_key, generation);
    }
    result
}

/// Execute the admitted synchronous prefix before handing off its asynchronous pool.
fn start_claimed_wsf_schedule_refresh<E: WsfScheduleRefreshEffects>(
    state: &mut WsfScheduleRefreshState,
    target: WsfScheduleRefreshTarget,
    target_key: String,
    generation: WsfScheduleRefreshGeneration,
    effects: &mut E,
) -> Result<WsfScheduleRefreshStart, WsfScheduleRefreshError<E::Error>> {
    let cache_flush_date =
        effects
            .fetch_cache_flush_date()
            .map_err(|source| WsfScheduleRefreshError {
                phase: WsfScheduleRefreshPhase::FetchCacheFlushDate,
                source,
            })?;
    let has_target_schedule = if let Some(terminal_id) = target.explicit_terminal_id() {
        effects.has_explicit_schedule(
            terminal_id,
            target.mate_id.as_deref().unwrap_or(""),
            &target.date,
        )
    } else {
        effects.has_fetched_date(&target.date)
    };
    // JavaScript strict numeric equality treats NaN as changed and signed zero as equal
    if state.last_flush_date == Some(cache_flush_date) && has_target_schedule {
        effects
            .refresh_cached_tidal_cancellations(&target)
            .map_err(|source| WsfScheduleRefreshError {
                phase: WsfScheduleRefreshPhase::RefreshCachedTidalCancellations,
                source,
            })?;
        effects
            .update_timing()
            .map_err(|source| WsfScheduleRefreshError {
                phase: WsfScheduleRefreshPhase::UpdateTiming,
                source,
            })?;
        state.release(&target_key, generation);
        return Ok(WsfScheduleRefreshStart::SkippedFresh);
    }
    // the source advances its marker before valid-range or pair work can fail
    state.last_flush_date = Some(cache_flush_date);
    let valid_range = effects
        .fetch_valid_range()
        .map_err(|source| WsfScheduleRefreshError {
            phase: WsfScheduleRefreshPhase::FetchValidRange,
            source,
        })?;
    let pairs = match (target.explicit_terminal_id(), target.explicit_mate_id()) {
        (Some(terminal_id), Some(mate_id)) => vec![WsfSchedulePair {
            mate_id: mate_id.to_owned(),
            terminal_id: terminal_id.to_owned(),
        }],
        _ => effects.all_schedule_pairs(),
    };
    // an empty worker array resolves immediately before final timing reconciliation
    if pairs.is_empty() {
        effects
            .update_timing()
            .map_err(|source| WsfScheduleRefreshError {
                phase: WsfScheduleRefreshPhase::UpdateTiming,
                source,
            })?;
        state.release(&target_key, generation);
        return Ok(WsfScheduleRefreshStart::CompletedEmpty(
            WsfScheduleRefreshResult {
                schedule_pairs: 0,
                slot_counts: Vec::new(),
                total_slots: 0,
            },
        ));
    }
    let pool = WsfSchedulePairPool::start(generation, pairs, target.date, valid_range, effects);
    Ok(WsfScheduleRefreshStart::Running(Box::new(
        RunningWsfScheduleRefresh {
            generation,
            pool,
            target_key,
        },
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    const NODE_SOURCE: &str = include_str!("../../../server/lib/wsf/updateSchedules.ts");

    // prove identical targets join while distinct nullish keys own independent work
    #[test]
    fn identical_target_joins_without_duplicate_effects() {
        let target = explicit_target("2026-06-27", "17", "11");
        let mut state = WsfScheduleRefreshState::new();
        let mut effects = Effects::with_pairs(vec![pair("17", "11"), pair("11", "17")]);
        let WsfScheduleRefreshStart::Running(_running) =
            start_wsf_schedule_refresh(&mut state, target.clone(), &mut effects).unwrap()
        else {
            panic!("first target must start");
        };
        let first_calls = effects.calls.clone();
        assert!(matches!(
            start_wsf_schedule_refresh(&mut state, target.clone(), &mut effects).unwrap(),
            WsfScheduleRefreshStart::Joined { .. }
        ));
        assert_eq!(effects.calls, first_calls);
        let distinct = explicit_target("2026-06-27", "17", "");
        assert!(matches!(
            start_wsf_schedule_refresh(&mut state, distinct.clone(), &mut effects).unwrap(),
            WsfScheduleRefreshStart::Running(_)
        ));
        assert_ne!(target.key(), distinct.key());
        assert!(
            NODE_SOURCE.contains("const inProgressSchedules = new Map<string, Promise<void>>()")
        );
        assert!(NODE_SOURCE.contains("`${date}:${terminalId ?? \"*\"}:${mateId ?? \"*\"}`"));
    }

    // prove callback tokens cannot cross refresh generations
    #[test]
    fn pair_tokens_bind_their_refresh_generation() {
        let mut state = WsfScheduleRefreshState::new();
        let mut first_effects = Effects::with_pairs(vec![pair("1", "2")]);
        let mut second_effects = Effects::with_pairs(vec![pair("3", "4")]);
        let WsfScheduleRefreshStart::Running(_first) = start_wsf_schedule_refresh(
            &mut state,
            explicit_target("2026-06-27", "1", "2"),
            &mut first_effects,
        )
        .unwrap() else {
            panic!("first generation must start");
        };
        let WsfScheduleRefreshStart::Running(mut second) = start_wsf_schedule_refresh(
            &mut state,
            explicit_target("2026-06-27", "3", "4"),
            &mut second_effects,
        )
        .unwrap() else {
            panic!("second generation must start");
        };
        assert_ne!(first_effects.tokens()[0], second_effects.tokens()[0]);
        assert_eq!(
            second.complete_pair(
                first_effects.tokens()[0],
                Ok(1),
                &mut state,
                &mut second_effects,
            ),
            WsfSchedulePairPoolEvent::Ignored
        );
        assert!(!second_effects.calls.contains(&Call::Timing));
    }

    // prove the unchanged marker still refreshes cached tides and timing only when data exists
    #[test]
    fn unchanged_present_target_runs_only_cached_refresh_and_timing() {
        let target = explicit_target("2026-06-27", "17", "11");
        let mut state = WsfScheduleRefreshState::with_last_flush_date(100.0);
        let mut effects = Effects::with_pairs(Vec::new());
        effects.flush_date = 100.0;
        effects.explicit_present = true;
        assert!(matches!(
            start_wsf_schedule_refresh(&mut state, target.clone(), &mut effects).unwrap(),
            WsfScheduleRefreshStart::SkippedFresh
        ));
        assert_eq!(
            effects.calls,
            vec![
                Call::FetchFlush,
                Call::HasExplicit("17".to_owned(), "11".to_owned(), "2026-06-27".to_owned(),),
                Call::RefreshTides(target),
                Call::Timing,
            ]
        );
        assert!(!state.is_active(&explicit_target("2026-06-27", "17", "11")));
        assert!(NODE_SOURCE.contains("cacheFlushDate === lastFlushDate && hasTargetSchedule"));
        assert!(NODE_SOURCE.contains("await refreshCachedTidalCancellations"));
    }

    // prove missing target data forces a refresh despite an unchanged provider marker
    #[test]
    fn unchanged_missing_target_forces_full_refresh() {
        let target = explicit_target("2026-06-27", "17", "11");
        let mut state = WsfScheduleRefreshState::with_last_flush_date(100.0);
        let mut effects = Effects::with_pairs(Vec::new());
        effects.flush_date = 100.0;
        assert!(matches!(
            start_wsf_schedule_refresh(&mut state, target, &mut effects).unwrap(),
            WsfScheduleRefreshStart::Running(_)
        ));
        assert_eq!(effects.starts.len(), 1);
        assert_eq!(effects.starts[0].pair, pair("17", "11"));
        assert_eq!(effects.starts[0].date, "2026-06-27");
        assert_eq!(
            effects.starts[0].valid_range,
            Some(WsfScheduleValidRange { from: 1.0, to: 2.0 })
        );
        assert!(!effects.calls.contains(&Call::RefreshTides(explicit_target(
            "2026-06-27",
            "17",
            "11"
        ))));
    }

    // prove falsey explicit IDs use date freshness and all cached pairs
    #[test]
    fn empty_id_uses_date_cache_and_all_pair_enumeration() {
        let target = WsfScheduleRefreshTarget {
            date: "2026-06-27".to_owned(),
            mate_id: Some("11".to_owned()),
            terminal_id: Some(String::new()),
        };
        let mut state = WsfScheduleRefreshState::new();
        let mut effects = Effects::with_pairs(vec![pair("14", "5")]);
        let WsfScheduleRefreshStart::Running(_running) =
            start_wsf_schedule_refresh(&mut state, target.clone(), &mut effects).unwrap()
        else {
            panic!("falsey terminal must start all pairs");
        };
        assert_eq!(target.key(), "2026-06-27::11");
        assert!(
            effects
                .calls
                .contains(&Call::HasDate("2026-06-27".to_owned()))
        );
        assert!(effects.calls.contains(&Call::AllPairs));
        assert_eq!(effects.starts[0].pair, pair("14", "5"));
        assert!(NODE_SOURCE.contains("if (terminalId && mateId)"));
    }

    // prove NaN never passes the JavaScript strict-equality freshness check
    #[test]
    fn nan_flush_marker_always_runs_full_refresh() {
        let mut state = WsfScheduleRefreshState::with_last_flush_date(f64::NAN);
        let mut effects = Effects::with_pairs(Vec::new());
        effects.flush_date = f64::NAN;
        effects.explicit_present = true;
        assert!(matches!(
            start_wsf_schedule_refresh(
                &mut state,
                explicit_target("2026-06-27", "17", "11"),
                &mut effects
            )
            .unwrap(),
            WsfScheduleRefreshStart::Running(_)
        ));
        assert!(state.last_flush_date().is_some_and(f64::is_nan));
        assert!(
            !effects
                .calls
                .iter()
                .any(|call| matches!(call, Call::RefreshTides(_)))
        );
    }

    // prove an empty cached pair inventory resolves before starting any worker
    #[test]
    fn empty_all_pairs_refresh_updates_timing_and_releases_admission() {
        let target = WsfScheduleRefreshTarget {
            date: "2026-06-27".to_owned(),
            mate_id: None,
            terminal_id: None,
        };
        let mut state = WsfScheduleRefreshState::default();
        let mut effects = Effects::with_pairs(Vec::new());
        let WsfScheduleRefreshStart::CompletedEmpty(result) =
            start_wsf_schedule_refresh(&mut state, target.clone(), &mut effects).unwrap()
        else {
            panic!("empty pair inventory must complete synchronously");
        };
        assert_eq!(
            result,
            WsfScheduleRefreshResult {
                schedule_pairs: 0,
                slot_counts: Vec::new(),
                total_slots: 0,
            }
        );
        assert_eq!(
            effects.calls,
            vec![
                Call::FetchFlush,
                Call::HasDate("2026-06-27".to_owned()),
                Call::FetchRange,
                Call::AllPairs,
                Call::Timing,
            ]
        );
        assert!(effects.starts.is_empty());
        assert!(!state.is_active(&target));
    }

    // prove the worker queue is bounded and count telemetry retains pair-index order
    #[test]
    fn worker_pool_claims_by_completion_and_preserves_count_order() {
        let pairs = (0..6)
            .map(|index| pair(&index.to_string(), &(index + 1).to_string()))
            .collect();
        let mut state = WsfScheduleRefreshState::new();
        let target = WsfScheduleRefreshTarget {
            date: "2026-06-27".to_owned(),
            mate_id: None,
            terminal_id: None,
        };
        let mut effects = Effects::with_pairs(pairs);
        let WsfScheduleRefreshStart::Running(mut running) =
            start_wsf_schedule_refresh(&mut state, target.clone(), &mut effects).unwrap()
        else {
            panic!("all-pairs target must start");
        };
        assert_eq!(
            effects
                .starts
                .iter()
                .map(|start| (start.worker, start.pair_index))
                .collect::<Vec<_>>(),
            vec![(0, 0), (1, 1), (2, 2), (3, 3)]
        );
        let initial = effects.tokens();
        assert_eq!(
            running.complete_pair(initial[2], Ok(12), &mut state, &mut effects),
            WsfSchedulePairPoolEvent::Running
        );
        assert_eq!(
            effects
                .starts
                .last()
                .map(|start| (start.worker, start.pair_index)),
            Some((2, 4))
        );
        assert_eq!(
            running.complete_pair(initial[0], Ok(10), &mut state, &mut effects),
            WsfSchedulePairPoolEvent::Running
        );
        assert_eq!(
            effects
                .starts
                .last()
                .map(|start| (start.worker, start.pair_index)),
            Some((0, 5))
        );
        let later = [effects.starts[4].token, effects.starts[5].token];
        assert_eq!(
            running.complete_pair(initial[1], Ok(11), &mut state, &mut effects),
            WsfSchedulePairPoolEvent::Running
        );
        assert_eq!(
            running.complete_pair(initial[3], Ok(13), &mut state, &mut effects),
            WsfSchedulePairPoolEvent::Running
        );
        assert_eq!(
            running.complete_pair(later[0], Ok(14), &mut state, &mut effects),
            WsfSchedulePairPoolEvent::Running
        );
        assert_eq!(
            running.complete_pair(later[1], Ok(15), &mut state, &mut effects),
            WsfSchedulePairPoolEvent::Succeeded
        );
        assert!(!effects.calls.contains(&Call::Timing));
        assert_eq!(
            running.finish(&mut state, &mut effects).unwrap(),
            WsfScheduleRefreshResult {
                schedule_pairs: 6,
                slot_counts: vec![10, 11, 12, 13, 14, 15],
                total_slots: 75,
            }
        );
        assert!(!state.is_active(&target));
        assert_eq!(effects.calls.last(), Some(&Call::Timing));
        assert!(NODE_SOURCE.contains("const SCHEDULE_REFRESH_CONCURRENCY = 4;"));
        assert!(NODE_SOURCE.contains("slotCounts[pairIndex] = slotCount"));
    }

    // prove a rejected worker releases admission while survivors keep draining without timing
    #[test]
    fn failed_worker_releases_target_and_does_not_cancel_survivors() {
        let pairs = (0..5)
            .map(|index| pair(&index.to_string(), &(index + 1).to_string()))
            .collect();
        let mut state = WsfScheduleRefreshState::new();
        let target = WsfScheduleRefreshTarget {
            date: "2026-06-27".to_owned(),
            mate_id: None,
            terminal_id: None,
        };
        let mut effects = Effects::with_pairs(pairs);
        let WsfScheduleRefreshStart::Running(mut running) =
            start_wsf_schedule_refresh(&mut state, target.clone(), &mut effects).unwrap()
        else {
            panic!("all-pairs target must start");
        };
        let initial = effects.tokens();
        assert_eq!(
            running.complete_pair(initial[1], Err("pair failed"), &mut state, &mut effects),
            WsfSchedulePairPoolEvent::Failure {
                background_settled: false,
                first: true,
                source: "pair failed",
            }
        );
        assert!(!state.is_active(&target));
        assert_eq!(
            running.complete_pair(initial[0], Ok(1), &mut state, &mut effects),
            WsfSchedulePairPoolEvent::Running
        );
        assert_eq!(effects.starts.len(), 5);
        assert!(!effects.calls.contains(&Call::Timing));
        assert!(NODE_SOURCE.contains("await Promise.all(workers)"));
        assert!(NODE_SOURCE.contains("finally"));
    }

    // prove foreign state and replay checks precede lazy materialization
    #[test]
    fn lazy_completion_requires_exact_state_and_active_pair_token() {
        let mut state = WsfScheduleRefreshState::new();
        let mut foreign_state = WsfScheduleRefreshState::new();
        let target = WsfScheduleRefreshTarget {
            date: "2026-06-27".to_owned(),
            mate_id: None,
            terminal_id: None,
        };
        let mut effects = Effects::with_pairs(vec![pair("1", "2")]);
        let WsfScheduleRefreshStart::Running(mut running) =
            start_wsf_schedule_refresh(&mut state, target.clone(), &mut effects).unwrap()
        else {
            panic!("one pair must start");
        };
        let token = effects.tokens()[0];
        let mut materializations = 0;
        let foreign = running.complete_pair_with(
            token,
            (),
            &mut foreign_state,
            &mut effects,
            |(), _effects| {
                materializations += 1;
                Ok(7)
            },
        );
        assert_eq!(foreign, WsfSchedulePairPoolEvent::Ignored);
        assert_eq!(materializations, 0);
        assert!(state.is_active(&target));
        let accepted =
            running.complete_pair_with(token, (), &mut state, &mut effects, |(), _effects| {
                materializations += 1;
                Ok(7)
            });
        assert_eq!(accepted, WsfSchedulePairPoolEvent::Succeeded);
        assert_eq!(materializations, 1);
        let replay =
            running.complete_pair_with(token, (), &mut state, &mut effects, |(), _effects| {
                materializations += 1;
                Ok(7)
            });
        assert_eq!(replay, WsfSchedulePairPoolEvent::Ignored);
        assert_eq!(materializations, 1);
    }

    // prove post-marker setup failure retains the marker but releases exact admission
    #[test]
    fn valid_range_failure_keeps_advanced_marker_and_releases_target() {
        let target = explicit_target("2026-06-27", "17", "11");
        let mut state = WsfScheduleRefreshState::new();
        let mut effects = Effects::with_pairs(Vec::new());
        effects.flush_date = 321.0;
        effects.fail_range = true;
        let error = match start_wsf_schedule_refresh(&mut state, target.clone(), &mut effects) {
            Err(error) => error,
            Ok(_) => panic!("configured range failure must reject"),
        };
        assert_eq!(
            error,
            WsfScheduleRefreshError {
                phase: WsfScheduleRefreshPhase::FetchValidRange,
                source: "range failed",
            }
        );
        assert_eq!(state.last_flush_date(), Some(321.0));
        assert!(!state.is_active(&target));
        assert!(NODE_SOURCE.contains("lastFlushDate = cacheFlushDate;"));
        assert!(NODE_SOURCE.contains("const validRange = await getValidRange();"));
    }

    #[derive(Clone, Debug, PartialEq)]
    enum Call {
        AllPairs,
        FetchFlush,
        FetchRange,
        HasDate(String),
        HasExplicit(String, String, String),
        RefreshTides(WsfScheduleRefreshTarget),
        Timing,
    }

    #[derive(Clone, Debug)]
    struct Start {
        date: String,
        pair: WsfSchedulePair,
        pair_index: usize,
        token: WsfSchedulePairToken,
        valid_range: Option<WsfScheduleValidRange>,
        worker: usize,
    }

    struct Effects {
        all_pairs: Vec<WsfSchedulePair>,
        calls: Vec<Call>,
        explicit_present: bool,
        fail_range: bool,
        flush_date: f64,
        starts: Vec<Start>,
    }

    impl Effects {
        /// Construct an inert effect double around one ordered pair fixture.
        fn with_pairs(all_pairs: Vec<WsfSchedulePair>) -> Self {
            Self {
                all_pairs,
                calls: Vec::new(),
                explicit_present: false,
                fail_range: false,
                flush_date: 101.0,
                starts: Vec::new(),
            }
        }

        /// Snapshot launch tokens in initiation order.
        fn tokens(&self) -> Vec<WsfSchedulePairToken> {
            self.starts.iter().map(|start| start.token).collect()
        }
    }

    impl WsfScheduleRefreshEffects for Effects {
        type Error = &'static str;

        /// Return the configured synthetic cache marker.
        fn fetch_cache_flush_date(&mut self) -> Result<f64, Self::Error> {
            self.calls.push(Call::FetchFlush);
            Ok(self.flush_date)
        }

        /// Record the explicit schedule lookup without importing a model.
        fn has_explicit_schedule(&mut self, terminal_id: &str, mate_id: &str, date: &str) -> bool {
            self.calls.push(Call::HasExplicit(
                terminal_id.to_owned(),
                mate_id.to_owned(),
                date.to_owned(),
            ));
            self.explicit_present
        }

        /// Record the date-level cache lookup without importing a model.
        fn has_fetched_date(&mut self, date: &str) -> bool {
            self.calls.push(Call::HasDate(date.to_owned()));
            self.explicit_present
        }

        /// Record cached-tidal ordering without performing storage work.
        fn refresh_cached_tidal_cancellations(
            &mut self,
            target: &WsfScheduleRefreshTarget,
        ) -> Result<(), Self::Error> {
            self.calls.push(Call::RefreshTides(target.clone()));
            Ok(())
        }

        /// Return a bounded typed range or the configured synthetic failure.
        fn fetch_valid_range(&mut self) -> Result<Option<WsfScheduleValidRange>, Self::Error> {
            self.calls.push(Call::FetchRange);
            // selected fixture rejects after the flush marker advances
            if self.fail_range {
                return Err("range failed");
            }
            Ok(Some(WsfScheduleValidRange { from: 1.0, to: 2.0 }))
        }

        /// Return the configured ordered cache projection.
        fn all_schedule_pairs(&mut self) -> Vec<WsfSchedulePair> {
            self.calls.push(Call::AllPairs);
            self.all_pairs.clone()
        }

        /// Capture asynchronous initiation without provider or database access.
        fn start_schedule_pair(
            &mut self,
            worker_index: usize,
            pair_index: usize,
            pair: &WsfSchedulePair,
            date: &str,
            valid_range: Option<WsfScheduleValidRange>,
            token: WsfSchedulePairToken,
        ) {
            self.starts.push(Start {
                date: date.to_owned(),
                pair: pair.clone(),
                pair_index,
                token,
                valid_range,
                worker: worker_index,
            });
        }

        /// Record timing only after its source-defined barrier.
        fn update_timing(&mut self) -> Result<(), Self::Error> {
            self.calls.push(Call::Timing);
            Ok(())
        }
    }

    /// Construct one explicit target fixture.
    fn explicit_target(date: &str, terminal_id: &str, mate_id: &str) -> WsfScheduleRefreshTarget {
        WsfScheduleRefreshTarget {
            date: date.to_owned(),
            mate_id: Some(mate_id.to_owned()),
            terminal_id: Some(terminal_id.to_owned()),
        }
    }

    /// Construct one directed pair fixture.
    fn pair(terminal_id: &str, mate_id: &str) -> WsfSchedulePair {
        WsfSchedulePair {
            mate_id: mate_id.to_owned(),
            terminal_id: terminal_id.to_owned(),
        }
    }
}
