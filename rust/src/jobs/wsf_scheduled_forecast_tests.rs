use super::*;

use crate::{
    contract::{Crossing, Vessel},
    jobs::{
        forecast_estimate_async_custody::{
            ForecastEstimateAsyncState, ForecastEstimateAsyncTerminal,
            ForecastEstimateComputeFailure,
        },
        forecast_exact_async_custody::{
            ExactForecastAsyncStart, start_exact_public_forecast_async,
        },
        forecast_live_crossing::LiveCrossingValue,
        forecast_postgres_crossing::ForecastPostgresCrossingRow,
        forecast_postgres_exact_admission::ExactPostgresForecastIdentityError,
        forecast_worker_input::{
            ForecastCapacityReportingStartedAtObservation, ForecastWorkerCrossingIdentity,
            ForecastWorkerPrivateCrossingObservation, ForecastWorkerPrivateCrossingPort,
            ForecastWorkerRawRouteId, ForecastWorkerRouteIdRef,
        },
        ownership::{OwnerEpoch, SchedulerOwnership},
        wsf_owned_schedule_crossing::WsfOwnedScheduleCrossing,
        wsf_public_schedule_cache::{WsfPublicScheduleCache, WsfPublicScheduleHandle},
        wsf_schedule_pair_refresh::{
            WsfSchedulePairData, WsfSchedulePairSlot, WsfScheduleSlotVessel,
        },
        wsf_short_refresh::{
            WSF_ESTIMATE_REFRESH_INTERVAL_MS, WsfBackgroundDecision, WsfBackgroundRefresh,
            WsfBackgroundStart, WsfBackgroundToken, WsfShortRefreshInvocation,
            WsfShortRefreshProviderEffects,
        },
    },
};

const FIRST: f64 = 1_782_158_400.25;
const FIRST_START: i64 = 1_800_000_000_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Call {
    Vessel,
    Capacity,
    EstimateClock,
    Private,
    Launch,
    Reject,
    TideClock,
    Tide,
    WeatherClock,
    Weather,
}

struct Effects {
    calls: Vec<Call>,
    estimate_now: i64,
    fail_capacity: bool,
    private_ids: (i32, i32),
    schedules: Vec<WsfPublicScheduleHandle>,
    start: Option<WsfScheduledForecastStart>,
}

impl Effects {
    /// Bind one affected source schedule to deterministic provider effects.
    fn new(schedule: WsfPublicScheduleHandle) -> Self {
        Self {
            calls: Vec::new(),
            estimate_now: FIRST_START,
            fail_capacity: false,
            private_ids: (5, 14),
            schedules: vec![schedule],
            start: None,
        }
    }

    /// Require exactly one newly transferred detached worker.
    fn take_start(&mut self) -> WsfScheduledForecastStart {
        self.start
            .take()
            .expect("scheduled forecast was not launched")
    }
}

impl WsfShortRefreshProviderEffects for Effects {
    type Error = &'static str;
    type Schedules = Vec<WsfPublicScheduleHandle>;

    /// Preserve foreground order without performing provider work.
    fn update_vessel_status(&mut self) -> Result<(), Self::Error> {
        self.calls.push(Call::Vessel);
        Ok(())
    }

    /// Return the exact affected source objects from the capacity boundary.
    fn update_capacity(&mut self) -> Result<Self::Schedules, Self::Error> {
        self.calls.push(Call::Capacity);
        // foreground rejection must still execute the environment finally path
        if self.fail_capacity {
            return Err("capacity failed");
        }
        Ok(self.schedules.clone())
    }

    /// Apply the source array empty guard before either clock or normalization.
    fn schedules_are_empty(schedules: &Self::Schedules) -> bool {
        schedules.is_empty()
    }

    /// Expose separately countable clocks for the three best-effort groups.
    fn now_ms(&mut self, kind: WsfBackgroundRefresh) -> i64 {
        self.calls.push(match kind {
            WsfBackgroundRefresh::Estimates => Call::EstimateClock,
            WsfBackgroundRefresh::Tide => Call::TideClock,
            WsfBackgroundRefresh::Weather => Call::WeatherClock,
        });
        self.estimate_now
    }

    /// Notifications are disabled in these non-notifying integration fixtures.
    fn load_notification_senders(&mut self) -> Result<(), Self::Error> {
        panic!("non-notifying scheduled fixture loaded notification senders")
    }

    /// Notifications are disabled in these non-notifying integration fixtures.
    fn send_cancellation_notifications(&mut self) -> Result<(), Self::Error> {
        panic!("non-notifying scheduled fixture sent cancellation notifications")
    }

    /// Notifications are disabled in these non-notifying integration fixtures.
    fn send_delay_notifications(&mut self) -> Result<(), Self::Error> {
        panic!("non-notifying scheduled fixture sent delay notifications")
    }

    /// Notifications are disabled in these non-notifying integration fixtures.
    fn send_sailing_lifecycle_notifications(&mut self) -> Result<(), Self::Error> {
        panic!("non-notifying scheduled fixture sent lifecycle notifications")
    }

    /// Complete inert tide initiation synchronously.
    fn start_tide(
        &mut self,
        _token: WsfBackgroundToken,
    ) -> Result<WsfBackgroundStart, Self::Error> {
        self.calls.push(Call::Tide);
        Ok(WsfBackgroundStart::Completed)
    }

    /// Complete inert weather initiation synchronously.
    fn start_weather(
        &mut self,
        _token: WsfBackgroundToken,
    ) -> Result<WsfBackgroundStart, Self::Error> {
        self.calls.push(Call::Weather);
        Ok(WsfBackgroundStart::Completed)
    }
}

impl ForecastWorkerPrivateCrossingPort for Effects {
    /// Return the exact private route fields only after outer forecast admission.
    fn observe_private_crossing(
        &mut self,
        _identity: ForecastWorkerCrossingIdentity<'_>,
    ) -> ForecastWorkerPrivateCrossingObservation {
        self.calls.push(Call::Private);
        ForecastWorkerPrivateCrossingObservation {
            arrival_id: ForecastWorkerRawRouteId::Int4(self.private_ids.1),
            capacity_reporting_started_at: ForecastCapacityReportingStartedAtObservation::Number(
                FIRST - 7_200.0,
            ),
            departure_id: ForecastWorkerRawRouteId::Int4(self.private_ids.0),
        }
    }
}

impl WsfScheduledForecastEffects for Effects {
    /// Transfer the admitted worker once; the foreground never joins it.
    fn launch_estimates(&mut self, start: WsfScheduledForecastStart) {
        self.calls.push(Call::Launch);
        assert!(self.start.replace(start).is_none());
    }

    /// Record a typed input/admission failure without manufacturing a worker.
    fn reject_estimates(&mut self, _fault: &WsfScheduledForecastAdmissionFault) {
        self.calls.push(Call::Reject);
    }
}

/// Construct one active scheduler owner without a runtime or lease database.
fn active_scheduler(epoch: u64) -> SchedulerOwnership {
    let mut scheduler = SchedulerOwnership::booting();
    scheduler.mark_web_ready().unwrap();
    scheduler.activate(OwnerEpoch::new(epoch)).unwrap();
    scheduler
}

/// Launch one valid scheduled worker for the shared authenticated-PG integration fixture.
pub(crate) fn launch_scheduled_fixture(
    schedule: WsfPublicScheduleHandle,
) -> (WsfScheduledForecasts, WsfScheduledForecastStart) {
    let mut effects = Effects::new(schedule);
    let mut scheduled = WsfScheduledForecasts::new();
    let report = scheduled
        .run_short(
            &active_scheduler(100),
            WsfShortRefreshInvocation::SchedulerFallbackNonNotifying,
            &mut effects,
        )
        .expect("fixture scheduler is active")
        .expect("fixture short refresh is not overlapping");
    assert!(matches!(
        report.estimates,
        WsfBackgroundDecision::StartedPending(_)
    ));
    (scheduled, effects.take_start())
}

/// Publish one actual partial-vessel WSF source object for scheduled capture.
fn published_schedule() -> WsfPublicScheduleHandle {
    let cache = WsfPublicScheduleCache::default();
    cache
        .publish(WsfSchedulePairData::<Crossing, Vessel> {
            date: "2026-06-22".to_owned(),
            forecast_source_updated_at: None,
            key: "5-14-2026-06-22".to_owned(),
            mate_id: "14".to_owned(),
            slots: vec![WsfSchedulePairSlot {
                allows_passengers: true,
                allows_vehicles: true,
                arrival_time: None,
                cancellation_reason: None,
                crossing: Some(Crossing {
                    arrival_id: "14".to_owned(),
                    departure_delta: Some(30.0),
                    departure_id: "5".to_owned(),
                    departure_time: FIRST,
                    drive_up_capacity: 80.0,
                    capacity_report_updated_at: Some(Some(FIRST - 30.0)),
                    has_drive_up: true,
                    has_reservations: true,
                    is_cancelled: false,
                    reservable_capacity: 20.0,
                    total_capacity: 100.0,
                    vessel_id: Some(Some("144".to_owned())),
                    vessel_name: Some(Some("Partial".to_owned())),
                }),
                has_passed: false,
                mate_id: "14".to_owned(),
                time: FIRST,
                vessel: WsfScheduleSlotVessel::Fallback {
                    abbreviation: "Partial".to_owned(),
                    id: "144".to_owned(),
                    name: "Partial Vessel".to_owned(),
                    speed: 0.0,
                    tall_vehicle_capacity: 20.0,
                    vehicle_capacity: 100.0,
                    vessel_watch_url: "https://example.test/partial".to_owned(),
                },
                vessel_position: Some(-3.0),
                wuid: "partial-source".to_owned(),
            }],
            source_updated_at: FIRST - 0.125,
            terminal_id: "5".to_owned(),
            valid_range: None,
        })
        .schedule
}

/// Publish one initial provider crossing with its raw model observation still attached.
fn published_owned_schedule() -> WsfPublicScheduleHandle {
    let cache = WsfPublicScheduleCache::default();
    let crossing = WsfOwnedScheduleCrossing::from_postgres_row(ForecastPostgresCrossingRow {
        id: 101,
        arrival_id: Some(14),
        departure_delta: None,
        departure_id: Some(5),
        departure_time: Some(FIRST as i32),
        drive_up_capacity: None,
        capacity_report_updated_at: None,
        capacity_reporting_started_at: None,
        has_drive_up: None,
        has_reservations: None,
        is_cancelled: Some(false),
        reservable_capacity: None,
        total_capacity: Some(120),
        vessel_id: None,
        vessel_name: None,
    })
    .expect("bounded PostgreSQL row contains every required route field");
    cache
        .publish_owned(WsfSchedulePairData::<WsfOwnedScheduleCrossing, Vessel> {
            date: "2026-06-22".to_owned(),
            forecast_source_updated_at: None,
            key: "5-14-2026-06-22".to_owned(),
            mate_id: "14".to_owned(),
            slots: vec![WsfSchedulePairSlot {
                allows_passengers: true,
                allows_vehicles: true,
                arrival_time: None,
                cancellation_reason: None,
                crossing: Some(crossing),
                has_passed: false,
                mate_id: "14".to_owned(),
                time: f64::from(FIRST as i32),
                vessel: WsfScheduleSlotVessel::Fallback {
                    abbreviation: "Partial".to_owned(),
                    id: "144".to_owned(),
                    name: "Partial Vessel".to_owned(),
                    speed: 0.0,
                    tall_vehicle_capacity: 20.0,
                    vehicle_capacity: 120.0,
                    vessel_watch_url: "https://example.test/partial".to_owned(),
                },
                vessel_position: Some(-3.0),
                wuid: "owned-source".to_owned(),
            }],
            source_updated_at: FIRST - 0.125,
            terminal_id: "5".to_owned(),
            valid_range: None,
        })
        .schedule
}

/// Initial WSF publication must carry the same-row private shape into detached work.
#[test]
fn initial_owned_crossing_reaches_scheduled_worker_without_private_fallback() {
    let source = published_owned_schedule();
    let mut effects = Effects::new(source.clone());
    let mut scheduled = WsfScheduledForecasts::new();
    let report = scheduled
        .run_short(
            &active_scheduler(101),
            WsfShortRefreshInvocation::SchedulerFallbackNonNotifying,
            &mut effects,
        )
        .unwrap()
        .expect("owned initial schedule is not an overlap");
    assert!(matches!(
        report.estimates,
        WsfBackgroundDecision::StartedPending(_)
    ));
    assert!(!effects.calls.contains(&Call::Private));

    let mut exact = ForecastEstimateAsyncState::new();
    let held = match start_exact_public_forecast_async(&mut exact, &source, &mut effects) {
        ExactForecastAsyncStart::Held(held) => held,
        _ => panic!("owned initial crossing must produce exact worker input"),
    };
    let (request, _custody) = held.split();
    let (worker, _receipt) = request.into_parts();
    let slot = worker.schedules()[0]
        .slots()
        .next()
        .expect("provider schedule retains its initial slot");
    let crossing = slot
        .crossing()
        .expect("provider slot retains its initial crossing");
    assert_eq!(crossing.shared().drive_up_capacity, LiveCrossingValue::Null);
    assert_eq!(
        crossing.shared().reservable_capacity,
        LiveCrossingValue::Null
    );
    assert_eq!(crossing.shared().has_reservations, LiveCrossingValue::Null);
    assert_eq!(crossing.arrival_id(), ForecastWorkerRouteIdRef::Int4(14));
    assert_eq!(crossing.departure_id(), ForecastWorkerRouteIdRef::Int4(5));
    assert_eq!(
        crossing.capacity_reporting_started_at(),
        &crate::jobs::forecast_worker_input::ForecastWorkerCapacityReportingStartedAt::Null
    );
    assert!(!effects.calls.contains(&Call::Private));
}

/// Start one detached worker and prove foreground return retains its source custody.
#[test]
fn admitted_short_launches_once_with_one_estimate_clock_and_retained_source() {
    let source = published_schedule();
    let held_response = source.snapshot();
    let mut effects = Effects::new(source.clone());
    let mut scheduled = WsfScheduledForecasts::new();
    let report = scheduled
        .run_short(
            &active_scheduler(1),
            WsfShortRefreshInvocation::SchedulerFallbackNonNotifying,
            &mut effects,
        )
        .unwrap()
        .expect("first short refresh is not an overlap");

    assert!(matches!(
        report.estimates,
        WsfBackgroundDecision::StartedPending(_)
    ));
    assert_eq!(
        effects
            .calls
            .iter()
            .filter(|call| **call == Call::EstimateClock)
            .count(),
        1
    );
    assert_eq!(
        effects
            .calls
            .iter()
            .filter(|call| **call == Call::Private)
            .count(),
        1
    );
    assert!(
        effects
            .calls
            .windows(2)
            .any(|calls| calls == [Call::Private, Call::Launch])
    );
    assert!(source.same_object(&effects.schedules[0]));
    assert!(std::rc::Rc::ptr_eq(&held_response, &source.snapshot()));
    assert!(held_response.slots[0].estimate.is_none());
}

/// An active detached worker wins before another estimate clock or private read.
#[test]
fn in_flight_worker_skips_repeated_normalization_even_after_five_minutes() {
    let mut effects = Effects::new(published_schedule());
    let mut scheduled = WsfScheduledForecasts::new();
    let scheduler = active_scheduler(2);
    let first = scheduled
        .run_short(
            &scheduler,
            WsfShortRefreshInvocation::SchedulerFallbackNonNotifying,
            &mut effects,
        )
        .unwrap()
        .unwrap();
    assert!(matches!(
        first.estimates,
        WsfBackgroundDecision::StartedPending(_)
    ));
    effects.estimate_now += WSF_ESTIMATE_REFRESH_INTERVAL_MS;
    let second = scheduled
        .run_short(
            &scheduler,
            WsfShortRefreshInvocation::SchedulerFallbackNonNotifying,
            &mut effects,
        )
        .unwrap()
        .unwrap();

    assert_eq!(second.estimates, WsfBackgroundDecision::SkippedInFlight);
    assert_eq!(
        effects
            .calls
            .iter()
            .filter(|call| **call == Call::EstimateClock)
            .count(),
        1
    );
    assert_eq!(
        effects
            .calls
            .iter()
            .filter(|call| **call == Call::Private)
            .count(),
        1
    );
}

/// Empty capacity fanout skips before forecast clock, normalization and launch.
#[test]
fn empty_affected_schedule_batch_skips_every_forecast_effect() {
    let mut effects = Effects::new(published_schedule());
    effects.schedules.clear();
    let mut scheduled = WsfScheduledForecasts::new();
    let report = scheduled
        .run_short(
            &active_scheduler(3),
            WsfShortRefreshInvocation::SchedulerFallbackNonNotifying,
            &mut effects,
        )
        .unwrap()
        .unwrap();

    assert_eq!(report.estimates, WsfBackgroundDecision::SkippedEmpty);
    assert!(!effects.calls.contains(&Call::EstimateClock));
    assert!(!effects.calls.contains(&Call::Private));
    assert!(!effects.calls.contains(&Call::Launch));
}

/// A rejecting capacity boundary still runs tide and weather without forecast admission.
#[test]
fn capacity_failure_runs_environment_finally_without_forecast_admission() {
    let mut effects = Effects::new(published_schedule());
    effects.fail_capacity = true;
    let mut scheduled = WsfScheduledForecasts::new();
    assert!(
        scheduled
            .run_short(
                &active_scheduler(31),
                WsfShortRefreshInvocation::SchedulerFallbackNonNotifying,
                &mut effects,
            )
            .is_err()
    );

    assert_eq!(
        effects.calls,
        vec![
            Call::Vessel,
            Call::Capacity,
            Call::TideClock,
            Call::Tide,
            Call::WeatherClock,
            Call::Weather,
        ]
    );
    assert!(effects.start.is_none());
}

/// A known private-route mismatch fails this estimate attempt and releases its guard.
#[test]
fn rejected_input_reports_failure_and_allows_exact_boundary_retry() {
    let mut effects = Effects::new(published_schedule());
    effects.private_ids = (5, 99);
    let mut scheduled = WsfScheduledForecasts::new();
    let scheduler = active_scheduler(4);
    let rejected = scheduled
        .run_short(
            &scheduler,
            WsfShortRefreshInvocation::SchedulerFallbackNonNotifying,
            &mut effects,
        )
        .unwrap()
        .unwrap();
    assert_eq!(rejected.estimates, WsfBackgroundDecision::Failed);
    assert_eq!(
        effects
            .calls
            .iter()
            .filter(|call| **call == Call::Reject)
            .count(),
        1
    );
    effects.private_ids = (5, 14);
    effects.estimate_now += WSF_ESTIMATE_REFRESH_INTERVAL_MS;

    let retry = scheduled
        .run_short(
            &scheduler,
            WsfShortRefreshInvocation::SchedulerFallbackNonNotifying,
            &mut effects,
        )
        .unwrap()
        .unwrap();
    assert!(matches!(
        retry.estimates,
        WsfBackgroundDecision::StartedPending(_)
    ));
}

/// Quarantine is nonterminal; only authoritative exit releases the outer estimate guard.
#[test]
fn unknown_observation_retains_both_guards_until_authoritative_exit() {
    let mut effects = Effects::new(published_schedule());
    let mut scheduled = WsfScheduledForecasts::new();
    let scheduler = active_scheduler(5);
    scheduled
        .run_short(
            &scheduler,
            WsfShortRefreshInvocation::SchedulerFallbackNonNotifying,
            &mut effects,
        )
        .unwrap();
    let start = effects.take_start();
    scheduled
        .quarantine(&start.job, "worker state unknown".to_owned())
        .unwrap();
    effects.estimate_now += WSF_ESTIMATE_REFRESH_INTERVAL_MS;
    let held = scheduled
        .run_short(
            &scheduler,
            WsfShortRefreshInvocation::SchedulerFallbackNonNotifying,
            &mut effects,
        )
        .unwrap()
        .unwrap();
    assert_eq!(held.estimates, WsfBackgroundDecision::SkippedInFlight);

    let terminal =
        match scheduled.finish_exit(&start.job, start.exit_receipt.observe_terminal_exit(143)) {
            Ok(terminal) => terminal,
            Err(_) => panic!("the original listener exit must be authoritative"),
        };
    assert!(matches!(
        terminal,
        WsfScheduledForecastSettlement::Finished {
            terminal: ForecastEstimateAsyncTerminal::Failed(
                ForecastEstimateComputeFailure::MissingResponse { exit_code: 143 }
            ),
            detail: ()
        }
    ));
    let retry = scheduled
        .run_short(
            &scheduler,
            WsfShortRefreshInvocation::SchedulerFallbackNonNotifying,
            &mut effects,
        )
        .unwrap()
        .unwrap();
    assert!(matches!(
        retry.estimates,
        WsfBackgroundDecision::StartedPending(_)
    ));
}

/// Equal local sequences from different owners cannot cross-release either WSF state.
#[test]
fn foreign_job_is_rejected_and_returned_exit_still_settles_its_real_owner() {
    let scheduler = active_scheduler(6);
    let mut left_effects = Effects::new(published_schedule());
    let mut right_effects = Effects::new(published_schedule());
    let mut left = WsfScheduledForecasts::new();
    let mut right = WsfScheduledForecasts::new();
    left.run_short(
        &scheduler,
        WsfShortRefreshInvocation::SchedulerFallbackNonNotifying,
        &mut left_effects,
    )
    .unwrap();
    right
        .run_short(
            &scheduler,
            WsfShortRefreshInvocation::SchedulerFallbackNonNotifying,
            &mut right_effects,
        )
        .unwrap();
    let left_start = left_effects.take_start();
    let right_start = right_effects.take_start();

    let rejected = match left.finish_exit(
        &right_start.job,
        left_start.exit_receipt.observe_terminal_exit(143),
    ) {
        Err(rejected) => rejected,
        Ok(_) => panic!("a job issued by another WSF state released this one"),
    };
    assert_eq!(rejected.reason, WsfScheduledForecastRejection::ForeignJob);
    assert!(
        left.finish_exit(&left_start.job, rejected.completion)
            .is_ok()
    );
    assert!(
        right
            .finish_exit(
                &right_start.job,
                right_start.exit_receipt.observe_terminal_exit(143)
            )
            .is_ok()
    );
}

/// A valid outer job cannot authenticate a terminal observation from another worker.
#[test]
fn foreign_exit_is_returned_and_both_original_workers_remain_settleable() {
    let scheduler = active_scheduler(7);
    let mut left_effects = Effects::new(published_schedule());
    let mut right_effects = Effects::new(published_schedule());
    let mut left = WsfScheduledForecasts::new();
    let mut right = WsfScheduledForecasts::new();
    left.run_short(
        &scheduler,
        WsfShortRefreshInvocation::SchedulerFallbackNonNotifying,
        &mut left_effects,
    )
    .unwrap();
    right
        .run_short(
            &scheduler,
            WsfShortRefreshInvocation::SchedulerFallbackNonNotifying,
            &mut right_effects,
        )
        .unwrap();
    let left_start = left_effects.take_start();
    let right_start = right_effects.take_start();

    let rejected = match left.finish_exit(
        &left_start.job,
        right_start.exit_receipt.observe_terminal_exit(143),
    ) {
        Err(rejected) => rejected,
        Ok(_) => panic!("the right listener settled the left exact owner"),
    };
    assert_eq!(
        rejected.reason,
        WsfScheduledForecastRejection::Exact(ExactPostgresForecastIdentityError::ForeignResult)
    );
    assert!(
        right
            .finish_exit(&right_start.job, rejected.completion)
            .is_ok()
    );
    assert!(
        left.finish_exit(
            &left_start.job,
            left_start.exit_receipt.observe_terminal_exit(143)
        )
        .is_ok()
    );
}
