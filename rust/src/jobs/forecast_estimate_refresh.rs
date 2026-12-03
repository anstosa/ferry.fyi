//! Best-effort WSF forecast estimate admission, isolation, and live-cache application.

use std::collections::HashMap;

pub const FORECAST_ESTIMATE_REFRESH_INTERVAL_MS: i64 = 5 * 60 * 1_000;

/// Preserve job ownership without inventing a separate scheduler cadence.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ForecastEstimateRefreshJob {
    pub invocation: &'static str,
    pub job_id: &'static str,
    pub lease: &'static str,
    pub retry: &'static str,
    pub shutdown: &'static str,
}

pub const FORECAST_ESTIMATE_REFRESH: ForecastEstimateRefreshJob = ForecastEstimateRefreshJob {
    invocation: "nested after capacity in every eligible guarded WSF short refresh",
    job_id: "job.forecast-estimate-refresh",
    lease: "process-local overlap guard and five-minute start-rate guard",
    retry: "best effort; failure logged without retry",
    shutdown: "promise is untracked by BackgroundRegistry",
};

/// Select the source's production worker or all-other-environments direct path.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastEstimateRuntime {
    ProductionWorker,
    Direct,
}

/// Carry only the three forecast-owned slot fields across the worker boundary.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ForecastSlotFields<Estimate, Tide, Weather> {
    pub estimate: Option<Estimate>,
    pub tide: Option<Tide>,
    pub weather: Option<Weather>,
}

/// Represent one mutable live-cache slot without duplicating unrelated schedule fields.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ForecastSlot<Estimate, Tide, Weather> {
    pub forecast: ForecastSlotFields<Estimate, Tide, Weather>,
    pub time: i64,
}

/// Represent one live schedule and both source-revision markers.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ForecastSchedule<Estimate, Tide, Weather> {
    pub forecast_source_updated_at: Option<i64>,
    pub key: String,
    pub slots: Vec<ForecastSlot<Estimate, Tide, Weather>>,
    pub source_updated_at: Option<i64>,
}

/// Carry the worker's forecast-only result for one sailing.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ForecastSlotSnapshot<Estimate, Tide, Weather> {
    pub forecast: ForecastSlotFields<Estimate, Tide, Weather>,
    pub time: i64,
}

/// Carry the worker's source revision and forecast-only schedule result.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ForecastScheduleSnapshot<Estimate, Tide, Weather> {
    pub key: String,
    pub slots: Vec<ForecastSlotSnapshot<Estimate, Tide, Weather>>,
    pub source_updated_at: Option<i64>,
}

/// Name the child worker's complete forecast-only response.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ForecastWorkerResult<Estimate, Tide, Weather> {
    pub snapshots: Vec<ForecastScheduleSnapshot<Estimate, Tide, Weather>>,
}

impl<Estimate, Tide, Weather> AsRef<[ForecastScheduleSnapshot<Estimate, Tide, Weather>]>
    for ForecastWorkerResult<Estimate, Tide, Weather>
{
    /// Borrow the complete child response for guarded live-cache application.
    fn as_ref(&self) -> &[ForecastScheduleSnapshot<Estimate, Tide, Weather>] {
        &self.snapshots
    }
}

/// Merge only matching schedule revisions and sailing times into the live cache.
pub fn apply_forecast_snapshots<Estimate: Clone, Tide: Clone, Weather: Clone>(
    schedules: &mut [ForecastSchedule<Estimate, Tide, Weather>],
    snapshots: &[ForecastScheduleSnapshot<Estimate, Tide, Weather>],
) {
    let mut snapshots_by_key = HashMap::new();
    // JavaScript Map construction keeps the last value for a duplicate key
    for snapshot in snapshots {
        snapshots_by_key.insert(snapshot.key.as_str(), snapshot);
    }
    // each live schedule independently consults the worker snapshot map
    for schedule in schedules {
        let Some(snapshot) = snapshots_by_key.get(schedule.key.as_str()) else {
            continue;
        };
        // a concurrent source refresh fences every forecast mutation for the schedule
        if snapshot.source_updated_at != schedule.source_updated_at {
            continue;
        }
        let mut slots_by_time = HashMap::new();
        // duplicate snapshot times preserve the last Map value
        for slot in &snapshot.slots {
            slots_by_time.insert(slot.time, slot);
        }
        // missing sailing times leave their existing forecast fields unchanged
        for slot in &mut schedule.slots {
            let Some(forecast) = slots_by_time.get(&slot.time) else {
                continue;
            };
            slot.forecast = forecast.forecast.clone();
        }
    }
}

/// Identify fixed admission telemetry without including schedule or provider data.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastEstimateSkipReason {
    InFlight,
    Recent,
}

/// Fence one process-local promise owner.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ForecastEstimateToken(u64);

/// Track the module-level promise guard and last admitted start time.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ForecastEstimateRefreshState {
    active: Option<ForecastEstimateToken>,
    last_started_at_ms: i64,
    next_token: u64,
}

impl ForecastEstimateRefreshState {
    /// Construct the source's null promise, zero timestamp, and first local token.
    pub const fn new() -> Self {
        Self {
            active: None,
            last_started_at_ms: 0,
            next_token: 1,
        }
    }

    /// Report whether a best-effort promise currently owns admission.
    pub const fn is_in_flight(self) -> bool {
        self.active.is_some()
    }

    /// Expose the last admitted start for deterministic caller diagnostics.
    pub const fn last_started_at_ms(self) -> i64 {
        self.last_started_at_ms
    }

    /// Reserve the guard only after empty, overlap, and clock checks pass.
    fn reserve(
        &mut self,
        now_ms: i64,
    ) -> Result<ForecastEstimateToken, ForecastEstimateSkipReason> {
        // overlap is checked before the source reads its wall clock
        if self.active.is_some() {
            return Err(ForecastEstimateSkipReason::InFlight);
        }
        // clock rollback and an exact sub-five-minute age both remain recent
        if now_ms.saturating_sub(self.last_started_at_ms) < FORECAST_ESTIMATE_REFRESH_INTERVAL_MS {
            return Err(ForecastEstimateSkipReason::Recent);
        }
        let token = ForecastEstimateToken(self.next_token);
        self.next_token = self
            .next_token
            .checked_add(1)
            .expect("forecast estimate token space exhausted");
        self.active = Some(token);
        self.last_started_at_ms = now_ms;
        Ok(token)
    }

    /// Clear only the promise that still owns the process-local guard.
    fn finish(&mut self, token: ForecastEstimateToken) {
        // stale completion cannot release a later task owner
        if self.active == Some(token) {
            self.active = None;
        }
    }
}

impl Default for ForecastEstimateRefreshState {
    /// Preserve the module-level initial state.
    fn default() -> Self {
        Self::new()
    }
}

/// Keep clock, worker, direct compute, and logging dependencies inert and typed.
pub trait ForecastEstimateRefreshEffects {
    type Error;
    type Estimate: Clone;
    type Tide: Clone;
    type Weather: Clone;
    type WorkerOutput: AsRef<[ForecastScheduleSnapshot<Self::Estimate, Self::Tide, Self::Weather>]>;

    /// Read the wall clock only after empty and overlap admission pass.
    fn now_epoch_milliseconds(&mut self) -> i64;

    /// Log one fixed overlap or recent-start skip.
    fn log_skip(&mut self, reason: ForecastEstimateSkipReason);

    /// Run the production child boundary and return forecast-only snapshots.
    fn run_worker(
        &mut self,
        schedules: &[ForecastSchedule<Self::Estimate, Self::Tide, Self::Weather>],
    ) -> Result<Self::WorkerOutput, Self::Error>;

    /// Run the existing direct estimate compute against the live schedule objects.
    fn run_direct(
        &mut self,
        schedules: &mut [ForecastSchedule<Self::Estimate, Self::Tide, Self::Weather>],
    ) -> Result<(), Self::Error>;

    /// Log one best-effort failure through the existing error adapter.
    fn log_failure(&mut self, error: &Self::Error);
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct ForecastScheduleRevision {
    key: String,
    source_updated_at: Option<i64>,
}

/// Hold admitted start ownership and the immediately captured source revisions.
#[derive(Debug, Eq, PartialEq)]
#[must_use = "an admitted estimate refresh must be run to release its overlap guard"]
pub struct RunningForecastEstimateRefresh {
    revisions: Vec<ForecastScheduleRevision>,
    token: ForecastEstimateToken,
}

/// Return an exact skip or one untracked admitted task.
#[derive(Debug, Eq, PartialEq)]
pub enum ForecastEstimateRefreshStart {
    SkippedEmpty,
    SkippedInFlight,
    SkippedRecent,
    Running(RunningForecastEstimateRefresh),
}

/// Report the swallowed best-effort result without exposing dependency errors.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastEstimateRefreshCompletion {
    Completed,
    Failed,
}

/// Apply the source's empty, in-flight, and five-minute start admission.
pub fn start_forecast_estimate_refresh<E: ForecastEstimateRefreshEffects>(
    state: &mut ForecastEstimateRefreshState,
    schedules: &[ForecastSchedule<E::Estimate, E::Tide, E::Weather>],
    effects: &mut E,
) -> ForecastEstimateRefreshStart {
    // empty capacity output returns without a clock read or log
    if schedules.is_empty() {
        return ForecastEstimateRefreshStart::SkippedEmpty;
    }
    // in-flight admission wins before the wall clock call
    if state.active.is_some() {
        effects.log_skip(ForecastEstimateSkipReason::InFlight);
        return ForecastEstimateRefreshStart::SkippedInFlight;
    }
    let now_ms = effects.now_epoch_milliseconds();
    let token = match state.reserve(now_ms) {
        Ok(token) => token,
        Err(ForecastEstimateSkipReason::Recent) => {
            effects.log_skip(ForecastEstimateSkipReason::Recent);
            return ForecastEstimateRefreshStart::SkippedRecent;
        }
        Err(ForecastEstimateSkipReason::InFlight) => {
            unreachable!("overlap was checked before the clock read")
        }
    };
    let revisions = schedules
        .iter()
        .map(|schedule| ForecastScheduleRevision {
            key: schedule.key.clone(),
            source_updated_at: schedule.source_updated_at,
        })
        .collect();
    ForecastEstimateRefreshStart::Running(RunningForecastEstimateRefresh { revisions, token })
}

impl RunningForecastEstimateRefresh {
    /// Run the selected isolation boundary, stamp unchanged revisions, log, and release.
    pub fn run<E: ForecastEstimateRefreshEffects>(
        self,
        runtime: ForecastEstimateRuntime,
        state: &mut ForecastEstimateRefreshState,
        schedules: &mut [ForecastSchedule<E::Estimate, E::Tide, E::Weather>],
        effects: &mut E,
    ) -> ForecastEstimateRefreshCompletion {
        let result = match runtime {
            ForecastEstimateRuntime::ProductionWorker => effects
                .run_worker(schedules)
                .map(|worker| apply_forecast_snapshots(schedules, worker.as_ref())),
            ForecastEstimateRuntime::Direct => effects.run_direct(schedules),
        };
        // only successful compute reaches the source-revision stamp loop
        if let Err(error) = result {
            effects.log_failure(&error);
            state.finish(self.token);
            return ForecastEstimateRefreshCompletion::Failed;
        }
        // zip preserves the captured schedule-object order without key-based reassignment
        for (schedule, revision) in schedules.iter_mut().zip(self.revisions) {
            // a replacement or concurrently updated schedule is not marked current
            if schedule.key == revision.key
                && schedule.source_updated_at == revision.source_updated_at
            {
                schedule.forecast_source_updated_at = revision.source_updated_at;
            }
        }
        state.finish(self.token);
        ForecastEstimateRefreshCompletion::Completed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CANONICAL_OPERATIONS: &str =
        include_str!("../../../shared/contracts/backendOperations.ts");
    const FORECAST_SOURCE: &str = include_str!("../../../server/lib/forecastIsolation.ts");
    const WSF_SOURCE: &str = include_str!("../../../server/lib/wsf/index.ts");

    type TestSchedule = ForecastSchedule<&'static str, &'static str, &'static str>;
    type TestWorkerResult = ForecastWorkerResult<&'static str, &'static str, &'static str>;

    #[derive(Clone, Debug, Eq, PartialEq)]
    enum Call {
        Clock(i64),
        Direct,
        Failure(&'static str),
        Skip(ForecastEstimateSkipReason),
        Worker,
    }

    struct FakeEffects {
        calls: Vec<Call>,
        change_second_revision: bool,
        direct_result: Result<(), &'static str>,
        now_ms: i64,
        worker_result: Result<TestWorkerResult, &'static str>,
    }

    impl FakeEffects {
        /// Construct a successful inert direct and worker adapter.
        fn new(now_ms: i64) -> Self {
            Self {
                calls: vec![],
                change_second_revision: false,
                direct_result: Ok(()),
                now_ms,
                worker_result: Ok(ForecastWorkerResult { snapshots: vec![] }),
            }
        }
    }

    impl ForecastEstimateRefreshEffects for FakeEffects {
        type Error = &'static str;
        type Estimate = &'static str;
        type Tide = &'static str;
        type Weather = &'static str;
        type WorkerOutput = TestWorkerResult;

        /// Return and record the configured admission clock.
        fn now_epoch_milliseconds(&mut self) -> i64 {
            self.calls.push(Call::Clock(self.now_ms));
            self.now_ms
        }

        /// Record fixed skip telemetry.
        fn log_skip(&mut self, reason: ForecastEstimateSkipReason) {
            self.calls.push(Call::Skip(reason));
        }

        /// Return the configured child-process result.
        fn run_worker(
            &mut self,
            _schedules: &[TestSchedule],
        ) -> Result<Self::WorkerOutput, Self::Error> {
            self.calls.push(Call::Worker);
            self.worker_result.clone()
        }

        /// Mutate forecast fields like direct compute and optionally advance one revision.
        fn run_direct(&mut self, schedules: &mut [TestSchedule]) -> Result<(), Self::Error> {
            self.calls.push(Call::Direct);
            // direct compute mutates every supplied live schedule object
            for schedule in schedules.iter_mut() {
                schedule.slots[0].forecast = fields("direct", "direct-tide", "direct-weather");
            }
            // a concurrent source update prevents only the later revision stamp
            if self.change_second_revision {
                schedules[1].source_updated_at = Some(21);
            }
            self.direct_result
        }

        /// Record the same error that the source error adapter receives.
        fn log_failure(&mut self, error: &Self::Error) {
            self.calls.push(Call::Failure(error));
        }
    }

    /// Construct all three optional forecast-owned fields.
    fn fields(
        estimate: &'static str,
        tide: &'static str,
        weather: &'static str,
    ) -> ForecastSlotFields<&'static str, &'static str, &'static str> {
        ForecastSlotFields {
            estimate: Some(estimate),
            tide: Some(tide),
            weather: Some(weather),
        }
    }

    /// Construct one mutable schedule with a single forecast slot.
    fn schedule(key: &str, revision: Option<i64>, forecast: &'static str) -> TestSchedule {
        ForecastSchedule {
            forecast_source_updated_at: None,
            key: key.to_owned(),
            slots: vec![ForecastSlot {
                forecast: fields(forecast, forecast, forecast),
                time: 100,
            }],
            source_updated_at: revision,
        }
    }

    /// Extract an admitted running handle.
    fn running(start: ForecastEstimateRefreshStart) -> RunningForecastEstimateRefresh {
        let ForecastEstimateRefreshStart::Running(running) = start else {
            panic!("refresh must be admitted");
        };
        running
    }

    /// Bind the job to existing WSF callers without defining a new timer.
    #[test]
    fn metadata_matches_existing_nested_invocation() {
        assert!(CANONICAL_OPERATIONS.contains("id: \"job.forecast-estimate-refresh\""));
        assert!(CANONICAL_OPERATIONS.contains(
            "after each short WSF refresh when schedules exist and five minutes elapsed"
        ));
        assert!(WSF_SOURCE.contains("refreshEstimatesBestEffort(updatedSchedules);"));
        assert_eq!(
            FORECAST_ESTIMATE_REFRESH.lease,
            "process-local overlap guard and five-minute start-rate guard"
        );
        assert_eq!(FORECAST_ESTIMATE_REFRESH_INTERVAL_MS, 300_000);
    }

    /// Apply empty and overlap checks before clock reads, then enforce the exact boundary.
    #[test]
    fn admission_preserves_guard_order_and_five_minute_start_rate() {
        let mut state = ForecastEstimateRefreshState::new();
        let mut effects = FakeEffects::new(1_000_000);
        assert_eq!(
            start_forecast_estimate_refresh(&mut state, &[], &mut effects),
            ForecastEstimateRefreshStart::SkippedEmpty
        );
        assert!(effects.calls.is_empty());

        let mut schedules = vec![schedule("a", Some(10), "old")];
        let first = running(start_forecast_estimate_refresh(
            &mut state,
            &schedules,
            &mut effects,
        ));
        effects.calls.clear();
        assert_eq!(
            start_forecast_estimate_refresh(&mut state, &schedules, &mut effects),
            ForecastEstimateRefreshStart::SkippedInFlight
        );
        assert_eq!(
            effects.calls,
            vec![Call::Skip(ForecastEstimateSkipReason::InFlight)]
        );
        assert_eq!(
            first.run(
                ForecastEstimateRuntime::Direct,
                &mut state,
                &mut schedules,
                &mut effects,
            ),
            ForecastEstimateRefreshCompletion::Completed
        );

        effects.calls.clear();
        effects.now_ms = 1_299_999;
        assert_eq!(
            start_forecast_estimate_refresh(&mut state, &schedules, &mut effects),
            ForecastEstimateRefreshStart::SkippedRecent
        );
        assert_eq!(
            effects.calls,
            vec![
                Call::Clock(1_299_999),
                Call::Skip(ForecastEstimateSkipReason::Recent),
            ]
        );
        effects.calls.clear();
        effects.now_ms = 1_300_000;
        let exact = running(start_forecast_estimate_refresh(
            &mut state,
            &schedules,
            &mut effects,
        ));
        assert_eq!(state.last_started_at_ms(), 1_300_000);
        assert!(state.is_in_flight());
        assert_eq!(
            exact.run(
                ForecastEstimateRuntime::Direct,
                &mut state,
                &mut schedules,
                &mut effects,
            ),
            ForecastEstimateRefreshCompletion::Completed
        );
        assert!(!state.is_in_flight());
    }

    /// Use last-key and last-time worker values while fencing stale schedules.
    #[test]
    fn production_worker_applies_only_matching_revisions_and_times() {
        let mut state = ForecastEstimateRefreshState::new();
        let mut schedules = vec![
            schedule("a", Some(10), "old-a"),
            schedule("b", Some(20), "old-b"),
        ];
        schedules[0].slots.push(ForecastSlot {
            forecast: fields("unmatched", "unmatched", "unmatched"),
            time: 200,
        });
        let mut effects = FakeEffects::new(1_000_000);
        effects.worker_result = Ok(ForecastWorkerResult {
            snapshots: vec![
                ForecastScheduleSnapshot {
                    key: "a".to_owned(),
                    slots: vec![ForecastSlotSnapshot {
                        forecast: fields("superseded", "superseded", "superseded"),
                        time: 100,
                    }],
                    source_updated_at: Some(10),
                },
                ForecastScheduleSnapshot {
                    key: "a".to_owned(),
                    slots: vec![
                        ForecastSlotSnapshot {
                            forecast: fields("first-time", "first-time", "first-time"),
                            time: 100,
                        },
                        ForecastSlotSnapshot {
                            forecast: fields("worker-a", "tide-a", "weather-a"),
                            time: 100,
                        },
                    ],
                    source_updated_at: Some(10),
                },
                ForecastScheduleSnapshot {
                    key: "b".to_owned(),
                    slots: vec![ForecastSlotSnapshot {
                        forecast: fields("stale-b", "stale-b", "stale-b"),
                        time: 100,
                    }],
                    source_updated_at: Some(19),
                },
            ],
        });
        let refresh = running(start_forecast_estimate_refresh(
            &mut state,
            &schedules,
            &mut effects,
        ));
        assert_eq!(
            refresh.run(
                ForecastEstimateRuntime::ProductionWorker,
                &mut state,
                &mut schedules,
                &mut effects,
            ),
            ForecastEstimateRefreshCompletion::Completed
        );
        assert_eq!(schedules[0].slots[0].forecast.estimate, Some("worker-a"));
        assert_eq!(schedules[0].slots[1].forecast.estimate, Some("unmatched"));
        assert_eq!(schedules[1].slots[0].forecast.estimate, Some("old-b"));
        assert_eq!(schedules[0].forecast_source_updated_at, Some(10));
        assert_eq!(schedules[1].forecast_source_updated_at, Some(20));
        assert!(
            FORECAST_SOURCE.contains(
                "if (!snapshot || snapshot.sourceUpdatedAt !== schedule.sourceUpdatedAt)"
            )
        );
        assert!(FORECAST_SOURCE.contains("const forecast = slotsByTime.get(slot.time);"));
    }

    /// Stamp only captured objects whose source revision stayed unchanged during direct compute.
    #[test]
    fn direct_compute_preserves_revision_capture_guard() {
        let mut state = ForecastEstimateRefreshState::new();
        let mut schedules = vec![
            schedule("a", Some(10), "old-a"),
            schedule("b", Some(20), "old-b"),
        ];
        schedules[1].forecast_source_updated_at = Some(5);
        let mut effects = FakeEffects::new(1_000_000);
        effects.change_second_revision = true;
        let refresh = running(start_forecast_estimate_refresh(
            &mut state,
            &schedules,
            &mut effects,
        ));
        assert_eq!(
            refresh.run(
                ForecastEstimateRuntime::Direct,
                &mut state,
                &mut schedules,
                &mut effects,
            ),
            ForecastEstimateRefreshCompletion::Completed
        );
        assert_eq!(schedules[0].slots[0].forecast.estimate, Some("direct"));
        assert_eq!(schedules[1].slots[0].forecast.estimate, Some("direct"));
        assert_eq!(schedules[0].forecast_source_updated_at, Some(10));
        assert_eq!(schedules[1].forecast_source_updated_at, Some(5));
        assert_eq!(schedules[1].source_updated_at, Some(21));
        assert!(FORECAST_SOURCE.contains("if (process.env.NODE_ENV === \"production\")"));
        assert!(FORECAST_SOURCE.contains("schedule.forecastSourceUpdatedAt = sourceUpdatedAt;"));
    }

    /// Log and swallow compute failure, clear overlap, and retain the start-rate marker.
    #[test]
    fn failure_has_no_immediate_retry_or_revision_stamp() {
        let mut state = ForecastEstimateRefreshState::new();
        let mut schedules = vec![schedule("a", Some(10), "old")];
        let mut effects = FakeEffects::new(1_000_000);
        effects.worker_result = Err("worker failed");
        let refresh = running(start_forecast_estimate_refresh(
            &mut state,
            &schedules,
            &mut effects,
        ));
        assert_eq!(
            refresh.run(
                ForecastEstimateRuntime::ProductionWorker,
                &mut state,
                &mut schedules,
                &mut effects,
            ),
            ForecastEstimateRefreshCompletion::Failed
        );
        assert!(!state.is_in_flight());
        assert_eq!(schedules[0].forecast_source_updated_at, None);
        assert!(effects.calls.contains(&Call::Failure("worker failed")));

        effects.calls.clear();
        effects.now_ms = 1_000_001;
        assert_eq!(
            start_forecast_estimate_refresh(&mut state, &schedules, &mut effects),
            ForecastEstimateRefreshStart::SkippedRecent
        );
        assert_eq!(
            effects.calls,
            vec![
                Call::Clock(1_000_001),
                Call::Skip(ForecastEstimateSkipReason::Recent),
            ]
        );
        assert!(WSF_SOURCE.contains("Estimate refresh failed:"));
        assert!(WSF_SOURCE.contains("estimateRefreshPromise = null;"));
    }
}
