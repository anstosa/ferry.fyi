//! Compose admitted schedule custody with prepared rows and the owned public cache.

use std::{
    cell::Cell,
    collections::VecDeque,
    future::{Future, ready},
    pin::{Pin, pin},
    rc::Rc,
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    contract::Vessel,
    forecast_live_crossing::LiveCrossingValue,
    forecast_postgres_crossing::ForecastPostgresCrossingRow,
    forecast_postgres_query::ForecastPostgresBind,
    ownership::OwnerEpoch,
    wsf_admitted_startup_children::{
        AdmittedWsfManualChildrenSelection, AdmittedWsfSchedulerChildrenSelection,
        AdmittedWsfStartupChildren, AdmittedWsfStartupChildrenTerminalTransition,
        WsfSchedulePairFollowUpError, WsfStartupSchedulePairObservation,
        WsfStartupScheduleRetirement, WsfStartupScheduleStart,
    },
    wsf_owned_schedule_crossing::WsfOwnedScheduleCrossing,
    wsf_prepared_schedule_pool::{
        WsfPreparedSchedulePairCompletion, WsfPreparedSchedulePairError,
        WsfPreparedSchedulePairLookupObservation, WsfPreparedSchedulePairRunning,
        WsfPreparedSchedulePairStart, WsfPreparedSchedulePairTidalReady,
        WsfPreparedSchedulePairTidalStart, WsfPreparedScheduleTidalTransport,
        start_wsf_prepared_schedule_pair,
    },
    wsf_public_schedule_cache::WsfPublicScheduleCache,
    wsf_schedule_pair_refresh::{
        WsfScheduleCancellationReason, WsfScheduleCrossingToken, WsfScheduleLoadingRule,
        WsfSchedulePairData, WsfSchedulePairEffects, WsfSchedulePairSlot, WsfScheduleResponse,
        WsfScheduleTime, WsfTerminalSchedule,
    },
    wsf_schedule_provider_postgres::{
        WsfScheduleProviderPostgresQuery, WsfScheduleProviderPostgresStart,
        WsfScheduleProviderPostgresTransport, finish_wsf_schedule_provider_postgres_lookup,
    },
    wsf_schedule_tidal_merge::{WsfScheduleTidalMergePort, WsfTidalCancellation},
};

type PreparedError = WsfPreparedSchedulePairError<&'static str, &'static str>;
type PreparedCompletion = WsfPreparedSchedulePairCompletion<&'static str, &'static str>;
type PreparedTidalReady = WsfPreparedSchedulePairTidalReady<&'static str, &'static str>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PreparedTidalError {
    Start(&'static str),
    Await(&'static str),
}

struct PreparedTidalTransport {
    release: Rc<Cell<bool>>,
    replies: Vec<Option<Result<Vec<WsfTidalCancellation>, PreparedTidalError>>>,
    starts: Vec<(String, String, String)>,
}

impl PreparedTidalTransport {
    /// Construct one immediate parsed tide result without external I/O.
    fn immediate(reply: Result<Vec<WsfTidalCancellation>, PreparedTidalError>) -> Self {
        Self {
            release: Rc::new(Cell::new(true)),
            replies: vec![Some(reply)],
            starts: Vec::new(),
        }
    }

    /// Construct one parsed tide result held behind an explicit polling latch.
    fn pending(reply: Result<Vec<WsfTidalCancellation>, PreparedTidalError>) -> Self {
        Self {
            release: Rc::new(Cell::new(false)),
            replies: vec![Some(reply)],
            starts: Vec::new(),
        }
    }

    /// Share only the deterministic release latch across an outstanding borrow.
    fn release_handle(&self) -> Rc<Cell<bool>> {
        Rc::clone(&self.release)
    }
}

struct PreparedTidalRead<'a> {
    release: Rc<Cell<bool>>,
    reply: &'a mut Option<Result<Vec<WsfTidalCancellation>, PreparedTidalError>>,
}

impl Future for PreparedTidalRead<'_> {
    type Output = Result<Vec<WsfTidalCancellation>, PreparedTidalError>;

    /// Stay genuinely pending until the fixture explicitly releases this exact read.
    fn poll(self: Pin<&mut Self>, _context: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        // the latch makes suspension independent from timers and executor scheduling
        if !this.release.get() {
            return Poll::Pending;
        }
        Poll::Ready(
            this.reply
                .take()
                .expect("each tidal fixture read completes once"),
        )
    }
}

impl WsfPreparedScheduleTidalTransport for PreparedTidalTransport {
    type Pending = usize;
    type Error = PreparedTidalError;

    /// Record one route-scoped tide submission and return its inert fixture handle.
    fn start_wsf_schedule_tidal_read(
        &mut self,
        date: &str,
        terminal_id: &str,
        mate_id: &str,
    ) -> Result<Self::Pending, Self::Error> {
        let handle = self.starts.len();
        self.starts
            .push((date.to_owned(), terminal_id.to_owned(), mate_id.to_owned()));
        Ok(handle)
    }

    /// Finish one submitted tide read only after its deterministic latch opens.
    fn finish_wsf_schedule_tidal_read<'a>(
        &'a mut self,
        pending: Self::Pending,
    ) -> impl Future<Output = Result<Vec<WsfTidalCancellation>, Self::Error>> + 'a
    where
        Self::Pending: 'a,
    {
        PreparedTidalRead {
            release: Rc::clone(&self.release),
            reply: &mut self.replies[pending],
        }
    }
}

#[derive(Default)]
struct PreparedTransport {
    queries: Vec<WsfScheduleProviderPostgresQuery>,
    replies: Vec<Option<Result<Option<ForecastPostgresCrossingRow>, &'static str>>>,
}

impl WsfScheduleProviderPostgresTransport for PreparedTransport {
    type Pending = usize;
    type Error = &'static str;

    /// Retain one real prepared query and return its stable fixture handle.
    fn start_wsf_schedule_crossing(
        &mut self,
        query: WsfScheduleProviderPostgresQuery,
    ) -> Result<Self::Pending, Self::Error> {
        let handle = self.queries.len();
        self.queries.push(query);
        Ok(handle)
    }

    /// Finish one inert prepared lookup without contacting a database.
    fn finish_wsf_schedule_crossing<'a>(
        &'a mut self,
        pending: Self::Pending,
    ) -> impl Future<Output = Result<Option<ForecastPostgresCrossingRow>, Self::Error>> + 'a
    where
        Self::Pending: 'a,
    {
        ready(
            self.replies[pending]
                .take()
                .expect("each prepared fixture lookup completes once"),
        )
    }
}

struct PreparedPair {
    lookups: Vec<WsfScheduleProviderPostgresStart<usize, &'static str>>,
    running: WsfPreparedSchedulePairRunning,
}

struct PreparedEffects {
    clock_samples: usize,
    pairs: Vec<WsfSchedulePair>,
    pending: Vec<PreparedPair>,
    ready: Vec<PreparedCompletion>,
    tidal_ready: Vec<PreparedTidalReady>,
    responses: VecDeque<WsfScheduleResponse>,
    legacy_tidal_merges: usize,
    timing_updates: usize,
    transport: PreparedTransport,
}

impl PreparedEffects {
    /// Construct one actual prepared-row pair with a distinguishable capacity value.
    fn single(total_capacity: i32) -> Self {
        Self {
            clock_samples: 0,
            pairs: vec![WsfSchedulePair {
                mate_id: "11".to_owned(),
                terminal_id: "17".to_owned(),
            }],
            pending: Vec::new(),
            ready: Vec::new(),
            tidal_ready: Vec::new(),
            responses: VecDeque::from([schedule_response()]),
            legacy_tidal_merges: 0,
            timing_updates: 0,
            transport: PreparedTransport {
                replies: vec![Some(Ok(Some(crossing_row(total_capacity))))],
                ..PreparedTransport::default()
            },
        }
    }

    /// Construct two real lookups whose first driver rejection leaves one inner survivor.
    fn rejecting_pair() -> Self {
        Self {
            clock_samples: 0,
            pairs: vec![WsfSchedulePair {
                mate_id: "11".to_owned(),
                terminal_id: "17".to_owned(),
            }],
            pending: Vec::new(),
            ready: Vec::new(),
            tidal_ready: Vec::new(),
            responses: VecDeque::from([two_sailing_response()]),
            legacy_tidal_merges: 0,
            timing_updates: 0,
            transport: PreparedTransport {
                replies: vec![
                    Some(Err("prepared driver rejected")),
                    Some(Ok(Some(crossing_row_at(200, 288)))),
                ],
                ..PreparedTransport::default()
            },
        }
    }

    /// Finish the only real query and drive its typed result through the inner barrier.
    fn finish_pair(&mut self) -> PreparedTidalReady {
        let PreparedPair {
            mut lookups,
            mut running,
        } = self.pending.remove(0);
        let started = lookups.remove(0);
        assert!(lookups.is_empty());
        let completion = block_on(finish_wsf_schedule_provider_postgres_lookup(
            &mut self.transport,
            started,
        ));
        let WsfPreparedSchedulePairLookupObservation::AwaitingTidal(completion) =
            running.complete_lookup(completion, self)
        else {
            panic!("one fulfilled lookup must await its admitted tidal read");
        };
        completion
    }

    /// Return the current public capacity without starting another provider read.
    fn published_capacity(&self, cache: &WsfPublicScheduleCache) -> Option<f64> {
        cache.get("17-11-2026-11-24").and_then(|schedule| {
            schedule
                .snapshot()
                .slots
                .first()
                .and_then(|slot| slot.crossing.as_ref())
                .and_then(|crossing| match &crossing.total_capacity {
                    LiveCrossingValue::Value(value) => Some(*value),
                    LiveCrossingValue::Null | LiveCrossingValue::Missing => None,
                })
        })
    }

    /// Return whether the first published slot carries the production tidal marker.
    fn published_tidal(&self, cache: &WsfPublicScheduleCache) -> bool {
        cache
            .get("17-11-2026-11-24")
            .and_then(|schedule| schedule.snapshot().slots.first().cloned())
            .is_some_and(|slot| {
                slot.cancellation_reason == Some(WsfScheduleCancellationReason::Tidal.into())
            })
    }
}

impl WsfScheduleRefreshEffects for PreparedEffects {
    type Error = PreparedError;

    /// Return a changed flush marker so the actual all-pairs pool starts.
    fn fetch_cache_flush_date(&mut self) -> Result<f64, Self::Error> {
        Ok(101.0)
    }

    /// Reject the unreachable explicit-target cache path.
    fn has_explicit_schedule(&mut self, _terminal_id: &str, _mate_id: &str, _date: &str) -> bool {
        panic!("manual all-pairs work cannot use explicit cache lookup");
    }

    /// Force one full pair refresh regardless of a prior publication.
    fn has_fetched_date(&mut self, _date: &str) -> bool {
        false
    }

    /// Reject the unreachable unchanged-flush tidal branch.
    fn refresh_cached_tidal_cancellations(
        &mut self,
        _target: &WsfScheduleRefreshTarget,
    ) -> Result<(), Self::Error> {
        panic!("changed flush marker cannot use cached tidal refresh");
    }

    /// Preserve an absent provider validity interval.
    fn fetch_valid_range(&mut self) -> Result<Option<WsfScheduleValidRange>, Self::Error> {
        Ok(None)
    }

    /// Return the real directed-pair inventory in provider order.
    fn all_schedule_pairs(&mut self) -> Vec<WsfSchedulePair> {
        self.pairs.clone()
    }

    /// Start the actual prepared pair bridge under the opaque outer token.
    fn start_schedule_pair(
        &mut self,
        _worker_index: usize,
        _pair_index: usize,
        pair: &WsfSchedulePair,
        date: &str,
        valid_range: Option<WsfScheduleValidRange>,
        token: WsfSchedulePairToken,
    ) {
        let mut transport = std::mem::take(&mut self.transport);
        let started = start_wsf_prepared_schedule_pair(
            token,
            &pair.terminal_id,
            &pair.mate_id,
            date,
            valid_range,
            self,
            &mut transport,
        );
        self.transport = transport;
        // every test supplies one response with one real crossing lookup
        match started {
            WsfPreparedSchedulePairStart::Running { pair, lookups } => {
                self.pending.push(PreparedPair {
                    lookups,
                    running: pair,
                });
            }
            WsfPreparedSchedulePairStart::AwaitingTidal(ready) => self.tidal_ready.push(ready),
            WsfPreparedSchedulePairStart::Completed(completion) => self.ready.push(completion),
        }
    }

    /// Record the successful outer barrier timing update.
    fn update_timing(&mut self) -> Result<(), Self::Error> {
        self.timing_updates += 1;
        Ok(())
    }
}

impl WsfAdmittedScheduleEffects for PreparedEffects {
    /// Supply the source service date used by the prepared schedule key.
    fn current_wsf_service_date(&mut self) -> Result<String, Self::Error> {
        Ok("2026-11-24".to_owned())
    }
}

impl WsfSchedulePairEffects for PreparedEffects {
    type Crossing = WsfOwnedScheduleCrossing;
    type Error = PreparedError;
    type Schedule = ();
    type Vessel = Vessel;

    /// Return the next real provider response for this outer pair launch.
    fn fetch_schedule(
        &mut self,
        _terminal_id: &str,
        _mate_id: &str,
        _date: &str,
    ) -> Result<Option<WsfScheduleResponse>, Self::Error> {
        Ok(self.responses.pop_front())
    }

    /// Reject bypass of the prepared PostgreSQL bridge.
    fn start_crossing_lookup(
        &mut self,
        _time_index: usize,
        _terminal_id: &str,
        _mate_id: &str,
        _departure_time: f64,
        _token: WsfScheduleCrossingToken,
    ) {
        panic!("prepared pairs must inject their typed PostgreSQL launch");
    }

    /// Read the nullable vessel ID from the public projection of the same row.
    fn crossing_vessel_id<'a>(&mut self, crossing: &'a Self::Crossing) -> Option<&'a str> {
        crossing
            .public()
            .vessel_id
            .as_ref()
            .and_then(Option::as_deref)
    }

    /// Read the nullable vessel name from the public projection of the same row.
    fn crossing_vessel_name<'a>(&mut self, crossing: &'a Self::Crossing) -> Option<&'a str> {
        crossing
            .public()
            .vessel_name
            .as_ref()
            .and_then(Option::as_deref)
    }

    /// Keep the fixture on the source's partial-vessel path.
    fn cached_vessel(&mut self, _vessel_id: &str) -> Option<Self::Vessel> {
        None
    }

    /// Supply the canonical arrival fallback for the one directed route.
    fn route_crossing_time_minutes(&mut self, _terminal_id: &str, _mate_id: &str) -> Option<f64> {
        Some(35.0)
    }

    /// Return a distinguishable source time and count every materialization sample.
    fn local_now_seconds(&mut self) -> f64 {
        self.clock_samples += 1;
        1_000.0 + self.clock_samples as f64
    }

    /// Format one deterministic provider WUID.
    fn format_wuid(&mut self, departure_time: f64) -> String {
        format!("wuid-{departure_time:.0}")
    }

    /// Record the final tidal stage while retaining the provider slots unchanged.
    fn merge_tidal_cancellations(
        &mut self,
        _date: &str,
        _terminal_id: &str,
        _mate_id: &str,
        slots: Vec<WsfSchedulePairSlot<Self::Crossing, Self::Vessel>>,
    ) -> Vec<WsfSchedulePairSlot<Self::Crossing, Self::Vessel>> {
        self.legacy_tidal_merges += 1;
        slots
    }

    /// Reject legacy persistence outside the owned public cache.
    fn get_or_create_schedule(
        &mut self,
        _key: &str,
        _data: &WsfSchedulePairData<Self::Crossing, Self::Vessel>,
    ) -> Result<(Self::Schedule, bool), Self::Error> {
        panic!("prepared ready data must publish through WsfPublicScheduleCache");
    }

    /// Reject legacy update outside the owned public cache.
    fn update_existing_schedule(
        &mut self,
        _schedule: &mut Self::Schedule,
        _data: &WsfSchedulePairData<Self::Crossing, Self::Vessel>,
    ) -> Result<(), Self::Error> {
        panic!("prepared ready data must publish through WsfPublicScheduleCache");
    }

    /// Reject legacy save outside the owned public cache.
    fn save_schedule(&mut self, _schedule: &mut Self::Schedule) -> Result<(), Self::Error> {
        panic!("prepared ready data must publish through WsfPublicScheduleCache");
    }
}

impl WsfScheduleTidalMergePort for PreparedEffects {
    /// Keep the inert fixture on the source's missing-ID vessel path.
    fn cached_vessel_by_id(&mut self, _vessel_id: &str) -> Option<Vessel> {
        None
    }

    /// Return no name-matched vessels for the partial tidal fallback.
    fn cached_vessels_in_value_order(&mut self) -> Vec<Vessel> {
        Vec::new()
    }

    /// Supply the canonical arrival fallback for inserted tidal rows.
    fn route_crossing_time_minutes(&mut self, _terminal_id: &str, _mate_id: &str) -> Option<f64> {
        Some(35.0)
    }

    /// Count a local-time sample only if the real tidal merge inserts a new slot.
    fn local_now_seconds(&mut self) -> f64 {
        self.clock_samples += 1;
        1_000.0 + self.clock_samples as f64
    }

    /// Format one deterministic WUID for a newly inserted tidal row.
    fn format_wuid(&mut self, departure_time: f64) -> String {
        format!("wuid-{departure_time:.0}")
    }
}

/// Start and finish one immediately-ready tidal read through normal actor custody.
fn finish_tidal_startup(
    ready: PreparedTidalReady,
    children: &mut AdmittedWsfStartupChildren,
    ownership: &SchedulerOwnership,
    state: &WsfScheduleRefreshState,
    transport: &mut PreparedTidalTransport,
) -> (PreparedCompletion, Option<PreparedTidalError>) {
    let WsfPreparedSchedulePairTidalStart::Started(pending) =
        ready.start_tidal_startup(children, ownership, state, transport)
    else {
        panic!("the live exact pair must admit its tidal read");
    };
    block_on(pending.finish(transport)).into_parts()
}

/// Poll one pinned fixture future exactly once without an executor.
fn poll_once<F: Future>(future: Pin<&mut F>) -> Poll<F::Output> {
    let waker = Waker::noop();
    let mut context = Context::from_waker(waker);
    future.poll(&mut context)
}

/// Poll one immediately-ready fixture without adding an executor dependency.
fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    // the inert transport has no pending external state
    match poll_once(future.as_mut()) {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("immediate fixture cannot suspend"),
    }
}

/// Build one provider response that initiates one exact prepared lookup.
fn schedule_response() -> WsfScheduleResponse {
    WsfScheduleResponse {
        terminal_combos: vec![WsfTerminalSchedule {
            times: vec![WsfScheduleTime {
                arriving_time: None,
                departing_time: "/Date(100000-0000)/".to_owned(),
                loading_rule: WsfScheduleLoadingRule::Both,
                vessel_id: 1,
                vessel_name: Some("Prepared row".to_owned()),
                vessel_position: Some(1.0),
            }],
        }],
    }
}

/// Build two source sailings so one rejected lookup retains a real inner survivor.
fn two_sailing_response() -> WsfScheduleResponse {
    WsfScheduleResponse {
        terminal_combos: vec![WsfTerminalSchedule {
            times: vec![
                WsfScheduleTime {
                    arriving_time: None,
                    departing_time: "/Date(100000-0000)/".to_owned(),
                    loading_rule: WsfScheduleLoadingRule::Both,
                    vessel_id: 1,
                    vessel_name: Some("Rejected row".to_owned()),
                    vessel_position: Some(1.0),
                },
                WsfScheduleTime {
                    arriving_time: None,
                    departing_time: "/Date(200000-0000)/".to_owned(),
                    loading_rule: WsfScheduleLoadingRule::Both,
                    vessel_id: 2,
                    vessel_name: Some("Draining row".to_owned()),
                    vessel_position: Some(2.0),
                },
            ],
        }],
    }
}

/// Build one actual prepared row with private observation data intact.
fn crossing_row(total_capacity: i32) -> ForecastPostgresCrossingRow {
    crossing_row_at(100, total_capacity)
}

/// Build one actual prepared row for the requested provider sailing.
fn crossing_row_at(departure_time: i32, total_capacity: i32) -> ForecastPostgresCrossingRow {
    ForecastPostgresCrossingRow {
        id: total_capacity,
        arrival_id: Some(11),
        departure_delta: None,
        departure_id: Some(17),
        departure_time: Some(departure_time),
        drive_up_capacity: Some(10),
        capacity_report_updated_at: None,
        capacity_reporting_started_at: Some(77),
        has_drive_up: Some(true),
        has_reservations: Some(false),
        is_cancelled: Some(false),
        reservable_capacity: Some(0),
        total_capacity: Some(total_capacity),
        vessel_id: None,
        vessel_name: None,
    }
}

/// Build one parsed cancellation that replaces the fixture's prepared sailing.
fn tidal_cancellation() -> WsfTidalCancellation {
    WsfTidalCancellation {
        arrival_id: "11".to_owned(),
        departure_id: "17".to_owned(),
        departure_time: 100.0,
        vessel_id: None,
        vessel_name: Some("Tidal fallback".to_owned()),
        vessel_position: Some(1.0),
    }
}

/// Acquire one real manual schedule-only actor and start its prepared outer pool.
fn start_manual_prepared(
    epoch: u64,
    token_byte: u8,
    effects: &mut PreparedEffects,
) -> (
    SchedulerOwnership,
    AcquisitionInputs,
    LeaseDatabase,
    AdmittedWsfStartupChildren,
    WsfScheduleRefreshState,
) {
    let ownership = active_scheduler(epoch);
    let mut inputs = lifecycle_inputs((epoch as i64) * 1_000, token_byte);
    let mut database = LeaseDatabase::default();
    let run = acquire_manual_run(
        AdminOperationName::ScheduleRefresh,
        &ownership,
        &mut inputs,
        &mut database,
    );
    let AdmittedWsfManualChildrenSelection::Accepted(mut children) =
        AdmittedWsfStartupChildren::select_manual_operation(run)
    else {
        panic!("manual schedule refresh must select the admitted child actor");
    };
    let mut state = WsfScheduleRefreshState::new();
    assert!(matches!(
        children.start_schedule(&ownership, &mut state, effects),
        WsfStartupScheduleStart::AwaitingPairBarrier
    ));
    assert_eq!(effects.pending.len(), 1);
    assert!(!effects.transport.queries.is_empty());
    assert_eq!(
        effects.transport.queries[0].binds,
        [
            ForecastPostgresBind::Text("17".to_owned()),
            ForecastPostgresBind::Text("11".to_owned()),
            ForecastPostgresBind::Int4(100),
        ]
    );
    (ownership, inputs, database, children, state)
}

/// Acquire one real scheduled schedule-only actor and start its prepared outer pool.
fn start_scheduled_prepared(
    epoch: u64,
    token_byte: u8,
    effects: &mut PreparedEffects,
) -> (
    SchedulerOwnership,
    AcquisitionInputs,
    LeaseDatabase,
    AdmittedWsfStartupChildren,
    WsfScheduleRefreshState,
) {
    let ownership = active_scheduler(epoch);
    let work = recurring_owner_operation(&ownership, "daily WSF schedule refresh");
    let mut inputs = lifecycle_inputs((epoch as i64) * 1_000, token_byte);
    let mut database = LeaseDatabase::default();
    let admitted = acquire_owner_operation(work, &ownership, &mut inputs, &mut database);
    let AdmittedWsfSchedulerChildrenSelection::Accepted(mut children) =
        AdmittedWsfStartupChildren::select_scheduler_operation(admitted)
    else {
        panic!("scheduled schedule refresh must select the admitted child actor");
    };
    let mut state = WsfScheduleRefreshState::new();
    assert!(matches!(
        children.start_schedule(&ownership, &mut state, effects),
        WsfStartupScheduleStart::AwaitingPairBarrier
    ));
    assert_eq!(effects.pending.len(), 1);
    (ownership, inputs, database, children, state)
}

/// A real row remains unpublished until its exact admitted outer callback succeeds.
#[test]
fn prepared_schedule_pool_publishes_real_row_only_inside_exact_callback_gate() {
    let cache = WsfPublicScheduleCache::default();
    let mut effects = PreparedEffects::single(144);
    let (ownership, mut inputs, mut database, mut children, mut state) =
        start_manual_prepared(201, 0x91, &mut effects);
    let ready = effects.finish_pair();
    let mut tidal = PreparedTidalTransport::immediate(Ok(vec![tidal_cancellation()]));
    assert_eq!(effects.published_capacity(&cache), None);
    assert_eq!(effects.legacy_tidal_merges, 0);
    assert_eq!(effects.clock_samples, 1);
    let (completion, diagnostic) =
        finish_tidal_startup(ready, &mut children, &ownership, &state, &mut tidal);
    assert_eq!(diagnostic, None);
    assert_eq!(
        tidal.starts,
        [("2026-11-24".to_owned(), "17".to_owned(), "11".to_owned())]
    );
    assert_eq!(effects.published_capacity(&cache), None);

    assert!(matches!(
        completion.observe_startup(
            &mut children,
            &ownership,
            &mut state,
            &cache,
            &mut effects,
        ),
        WsfStartupSchedulePairObservation::Completed { ref result, .. }
            if result.slot_counts == [1]
    ));
    assert_eq!(effects.published_capacity(&cache), Some(0.0));
    assert!(effects.published_tidal(&cache));
    assert_eq!(effects.legacy_tidal_merges, 0);
    assert_eq!(effects.clock_samples, 2);
    assert_eq!(effects.timing_updates, 1);

    let AdmittedWsfStartupChildrenTerminalTransition::Ready(mut completed) =
        children.into_terminal()
    else {
        panic!("accepted prepared completion must expose terminal lease custody");
    };
    let finished = completed
        .finish(&mut inputs, &mut database, &mut state)
        .expect("accepted prepared completion must finish its original row");
    assert!(finished.updated);
    assert_eq!(finished.state.status, OperationStatus::Succeeded);
    assert_eq!(database.mark_calls, 1);
    assert_eq!(database.finish_calls, 1);
}

/// Best-effort tidal failure remains typed while baseline rows wait for revalidation.
#[test]
fn prepared_schedule_pool_tidal_failure_diagnostic_keeps_baseline_behind_callback_gate() {
    let cache = WsfPublicScheduleCache::default();
    let mut effects = PreparedEffects::single(222);
    let (ownership, mut inputs, mut database, mut children, mut state) =
        start_manual_prepared(208, 0x98, &mut effects);
    let ready = effects.finish_pair();
    let mut tidal =
        PreparedTidalTransport::immediate(Err(PreparedTidalError::Await("tidal fixture rejected")));
    let WsfPreparedSchedulePairTidalStart::Started(pending) =
        ready.start_tidal_startup(&mut children, &ownership, &state, &mut tidal)
    else {
        panic!("live baseline cargo must admit its best-effort tidal read");
    };
    let receipt = block_on(pending.finish(&mut tidal));
    assert_eq!(
        receipt.diagnostic(),
        Some(&PreparedTidalError::Await("tidal fixture rejected"))
    );
    assert_eq!(effects.published_capacity(&cache), None);
    let (completion, diagnostic) = receipt.into_parts();
    assert_eq!(
        diagnostic,
        Some(PreparedTidalError::Await("tidal fixture rejected"))
    );

    assert!(matches!(
        completion.observe_startup(
            &mut children,
            &ownership,
            &mut state,
            &cache,
            &mut effects,
        ),
        WsfStartupSchedulePairObservation::Completed { ref result, .. }
            if result.slot_counts == [1]
    ));
    assert_eq!(effects.published_capacity(&cache), Some(222.0));
    assert!(!effects.published_tidal(&cache));
    assert_eq!(effects.legacy_tidal_merges, 0);

    let AdmittedWsfStartupChildrenTerminalTransition::Ready(mut completed) =
        children.into_terminal()
    else {
        panic!("revalidated baseline completion must expose terminal custody");
    };
    let finished = completed
        .finish(&mut inputs, &mut database, &mut state)
        .expect("revalidated baseline completion must finish its original row");
    assert!(finished.updated);
    assert_eq!(finished.state.status, OperationStatus::Succeeded);
}

/// The first nested rejection publishes once while its prepared sibling only drains.
#[test]
fn prepared_schedule_pool_nested_rejection_never_publishes_or_recompletes_outer_pair() {
    let cache = WsfPublicScheduleCache::default();
    let mut effects = PreparedEffects::rejecting_pair();
    let (ownership, mut inputs, mut database, mut children, mut state) =
        start_manual_prepared(207, 0x97, &mut effects);
    let PreparedPair {
        mut lookups,
        mut running,
    } = effects.pending.remove(0);
    assert_eq!(lookups.len(), 2);

    let rejected = block_on(finish_wsf_schedule_provider_postgres_lookup(
        &mut effects.transport,
        lookups.remove(0),
    ));
    let WsfPreparedSchedulePairLookupObservation::Completed(rejected) =
        running.complete_lookup(rejected, &mut effects)
    else {
        panic!("first nested rejection must complete its outer pair once");
    };
    assert!(matches!(
        rejected.observe_startup(&mut children, &ownership, &mut state, &cache, &mut effects,),
        WsfStartupSchedulePairObservation::Rejected {
            background_settled: true,
            ..
        }
    ));

    let survivor = block_on(finish_wsf_schedule_provider_postgres_lookup(
        &mut effects.transport,
        lookups.remove(0),
    ));
    assert!(matches!(
        running.complete_lookup(survivor, &mut effects),
        WsfPreparedSchedulePairLookupObservation::SettledAfterFailure
    ));
    assert!(lookups.is_empty());
    assert_eq!(effects.published_capacity(&cache), None);
    assert_eq!(effects.legacy_tidal_merges, 0);
    assert_eq!(effects.timing_updates, 0);

    let AdmittedWsfStartupChildrenTerminalTransition::Ready(mut completed) =
        children.into_terminal()
    else {
        panic!("rejected prepared pair must expose failed terminal custody");
    };
    let finished = completed
        .finish(&mut inputs, &mut database, &mut state)
        .expect("rejected prepared pair must finish its original lease");
    assert!(finished.updated);
    assert_eq!(finished.state.status, OperationStatus::Failed);
}

/// Lease loss returns and repeatedly rejects a late real row without materialization.
#[test]
fn prepared_schedule_pool_late_row_after_lease_loss_never_replaces_cache() {
    let cache = WsfPublicScheduleCache::default();
    let mut seed_effects = PreparedEffects::single(144);
    let (seed_owner, mut seed_inputs, mut seed_database, mut seed_children, mut seed_state) =
        start_manual_prepared(202, 0x92, &mut seed_effects);
    let seed_ready = seed_effects.finish_pair();
    let mut seed_tidal = PreparedTidalTransport::immediate(Ok(Vec::new()));
    let (seed_completion, seed_diagnostic) = finish_tidal_startup(
        seed_ready,
        &mut seed_children,
        &seed_owner,
        &seed_state,
        &mut seed_tidal,
    );
    assert_eq!(seed_diagnostic, None);
    assert!(matches!(
        seed_completion.observe_startup(
            &mut seed_children,
            &seed_owner,
            &mut seed_state,
            &cache,
            &mut seed_effects,
        ),
        WsfStartupSchedulePairObservation::Completed { .. }
    ));
    let held_snapshot = cache
        .get("17-11-2026-11-24")
        .expect("seed publication must exist")
        .snapshot();
    let AdmittedWsfStartupChildrenTerminalTransition::Ready(mut seed_completed) =
        seed_children.into_terminal()
    else {
        panic!("seed publication must reach terminal custody");
    };
    assert!(
        seed_completed
            .finish(&mut seed_inputs, &mut seed_database, &mut seed_state)
            .expect("seed lease finish must complete")
            .updated
    );

    let mut effects = PreparedEffects::single(288);
    let (ownership, mut inputs, mut database, mut children, mut state) =
        start_manual_prepared(203, 0x93, &mut effects);
    let ready = effects.finish_pair();
    let mut tidal = PreparedTidalTransport::pending(Ok(vec![tidal_cancellation()]));
    let release = tidal.release_handle();
    let WsfPreparedSchedulePairTidalStart::Started(pending) =
        ready.start_tidal_startup(&mut children, &ownership, &state, &mut tidal)
    else {
        panic!("live prepared custody must submit the held tidal read");
    };
    let clock_before_denial = effects.clock_samples;
    let completion = {
        let mut future = pin!(pending.finish(&mut tidal));
        assert!(matches!(poll_once(future.as_mut()), Poll::Pending));
        let renewal = children
            .begin_renewal()
            .expect("running prepared pool must retain renewal custody");
        database.row.as_mut().unwrap().lease_token = Some("replacement-token".to_owned());
        let receipt = renewal.execute(&ownership, &mut inputs, &mut database);
        assert!(matches!(
            children.observe_renewal(receipt).unwrap(),
            AdminOperationRenewalOutcome::Lost(_)
        ));
        release.set(true);
        let Poll::Ready(receipt) = poll_once(future.as_mut()) else {
            panic!("released tidal fixture must complete on its next poll");
        };
        assert_eq!(receipt.diagnostic(), None);
        receipt.into_parts().0
    };
    assert_eq!(tidal.starts.len(), 1);

    let returned = match completion.observe_startup(
        &mut children,
        &ownership,
        &mut state,
        &cache,
        &mut effects,
    ) {
        WsfStartupSchedulePairObservation::NotRunning { outcome, .. } => outcome,
        _ => panic!("lease-lost actor must return the unpublished completion"),
    };
    let returned =
        match returned.observe_startup(&mut children, &ownership, &mut state, &cache, &mut effects)
        {
            WsfStartupSchedulePairObservation::NotRunning { outcome, .. } => outcome,
            _ => panic!("replayed late completion must remain unpublished"),
        };
    drop(returned);
    assert_eq!(effects.legacy_tidal_merges, 0);
    assert_eq!(effects.clock_samples, clock_before_denial);
    assert_eq!(effects.timing_updates, 0);
    assert_eq!(effects.published_capacity(&cache), Some(144.0));
    assert!(std::rc::Rc::ptr_eq(
        &held_snapshot,
        &cache
            .get("17-11-2026-11-24")
            .expect("lost completion cannot remove the seed publication")
            .snapshot(),
    ));
    assert!(matches!(
        children.retire_schedule_after_authority_loss(&mut state),
        WsfStartupScheduleRetirement::Retired { .. }
    ));

    let AdmittedWsfStartupChildrenTerminalTransition::Ready(mut completed) =
        children.into_terminal()
    else {
        panic!("retired lease loss must expose failed terminal custody");
    };
    inputs.lease_times.push_back(203_005);
    inputs.model_times.push_back(203_006);
    let fenced = completed
        .finish(&mut inputs, &mut database, &mut state)
        .expect("lost lease finish must return its authoritative row");
    assert!(!fenced.updated);
    assert_eq!(fenced.state.status, OperationStatus::Running);
}

/// A live scheduler epoch handoff rejects its held real row at the run gate.
#[test]
fn prepared_schedule_pool_scheduler_epoch_loss_blocks_held_real_row() {
    let cache = WsfPublicScheduleCache::default();
    let mut effects = PreparedEffects::single(377);
    let (mut ownership, mut inputs, mut database, mut children, mut state) =
        start_scheduled_prepared(206, 0x96, &mut effects);
    let ready = effects.finish_pair();
    let mut tidal = PreparedTidalTransport::pending(Ok(vec![tidal_cancellation()]));
    let release = tidal.release_handle();
    let WsfPreparedSchedulePairTidalStart::Started(pending) =
        ready.start_tidal_startup(&mut children, &ownership, &state, &mut tidal)
    else {
        panic!("live scheduled custody must submit its held tidal read");
    };
    let clock_before_denial = effects.clock_samples;
    let completion = {
        let mut future = pin!(pending.finish(&mut tidal));
        assert!(matches!(poll_once(future.as_mut()), Poll::Pending));
        ownership.lose_owner(OwnerEpoch::new(206)).unwrap();
        release.set(true);
        let Poll::Ready(receipt) = poll_once(future.as_mut()) else {
            panic!("released tidal fixture must complete after the owner handoff");
        };
        assert_eq!(receipt.diagnostic(), None);
        receipt.into_parts().0
    };

    assert!(matches!(
        completion.observe_startup(&mut children, &ownership, &mut state, &cache, &mut effects,),
        WsfStartupSchedulePairObservation::AuthorityLost { .. }
    ));
    assert_eq!(effects.published_capacity(&cache), None);
    assert_eq!(effects.legacy_tidal_merges, 0);
    assert_eq!(effects.clock_samples, clock_before_denial);
    assert_eq!(effects.timing_updates, 0);

    let AdmittedWsfStartupChildrenTerminalTransition::Ready(mut completed) =
        children.into_terminal()
    else {
        panic!("epoch-lost callback must expose failed terminal custody");
    };
    let finished = completed
        .finish(&mut inputs, &mut database, &mut state)
        .expect("epoch-lost callback must finish the originally held row");
    assert!(finished.updated);
    assert_eq!(finished.state.status, OperationStatus::Failed);
}

/// Equal-order tokens from another refresh state cannot publish or consume this pool.
#[test]
fn prepared_schedule_pool_foreign_equal_order_token_cannot_publish() {
    let cache = WsfPublicScheduleCache::default();
    let mut foreign_effects = PreparedEffects::single(333);
    let (
        foreign_owner,
        mut foreign_inputs,
        mut foreign_database,
        mut foreign_children,
        mut foreign_state,
    ) = start_manual_prepared(204, 0x94, &mut foreign_effects);
    let foreign_ready = foreign_effects.finish_pair();

    let mut local_effects = PreparedEffects::single(444);
    let (local_owner, mut local_inputs, mut local_database, mut local_children, mut local_state) =
        start_manual_prepared(205, 0x95, &mut local_effects);
    let mut denied_tidal = PreparedTidalTransport::immediate(Ok(Vec::new()));
    let WsfPreparedSchedulePairTidalStart::Denied(denied) = foreign_ready.start_tidal_startup(
        &mut local_children,
        &local_owner,
        &local_state,
        &mut denied_tidal,
    ) else {
        panic!("foreign equal-order cargo must be denied before tide submission");
    };
    assert_eq!(
        denied.source(),
        &WsfSchedulePairFollowUpError::ForeignCallback
    );
    let (source, foreign_ready) = denied.into_parts();
    assert_eq!(source, WsfSchedulePairFollowUpError::ForeignCallback);
    assert!(denied_tidal.starts.is_empty());
    assert_eq!(local_effects.legacy_tidal_merges, 0);
    assert_eq!(local_effects.published_capacity(&cache), None);

    let local_ready = local_effects.finish_pair();
    let mut local_tidal = PreparedTidalTransport::immediate(Ok(Vec::new()));
    let (local_completion, local_diagnostic) = finish_tidal_startup(
        local_ready,
        &mut local_children,
        &local_owner,
        &local_state,
        &mut local_tidal,
    );
    assert_eq!(local_diagnostic, None);
    assert!(matches!(
        local_completion.observe_startup(
            &mut local_children,
            &local_owner,
            &mut local_state,
            &cache,
            &mut local_effects,
        ),
        WsfStartupSchedulePairObservation::Completed { .. }
    ));
    assert_eq!(local_effects.published_capacity(&cache), Some(444.0));
    assert_eq!(local_effects.legacy_tidal_merges, 0);
    let AdmittedWsfStartupChildrenTerminalTransition::Ready(mut local_completed) =
        local_children.into_terminal()
    else {
        panic!("local exact completion must retain terminal custody");
    };
    assert!(
        local_completed
            .finish(&mut local_inputs, &mut local_database, &mut local_state,)
            .expect("local lease finish must succeed")
            .updated
    );

    let mut foreign_tidal = PreparedTidalTransport::immediate(Ok(Vec::new()));
    let (foreign_completion, foreign_diagnostic) = finish_tidal_startup(
        foreign_ready,
        &mut foreign_children,
        &foreign_owner,
        &foreign_state,
        &mut foreign_tidal,
    );
    assert_eq!(foreign_diagnostic, None);
    assert!(matches!(
        foreign_completion.observe_startup(
            &mut foreign_children,
            &foreign_owner,
            &mut foreign_state,
            &cache,
            &mut foreign_effects,
        ),
        WsfStartupSchedulePairObservation::Completed { .. }
    ));
    assert_eq!(foreign_effects.published_capacity(&cache), Some(333.0));
    let AdmittedWsfStartupChildrenTerminalTransition::Ready(mut foreign_completed) =
        foreign_children.into_terminal()
    else {
        panic!("foreign exact actor must expose terminal custody");
    };
    assert!(
        foreign_completed
            .finish(
                &mut foreign_inputs,
                &mut foreign_database,
                &mut foreign_state,
            )
            .expect("foreign exact lease finish must succeed")
            .updated
    );
}
