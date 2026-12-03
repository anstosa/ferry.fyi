use super::*;

use std::{
    cell::{Cell, RefCell},
    convert::Infallible,
    future::Future,
    rc::Rc,
    task::{Context, Waker},
};

use crate::jobs::{
    forecast_capacity_reporting::CapacityReportingGate,
    forecast_estimate_async_custody::{
        ForecastEstimateAsyncTerminal, ForecastEstimateComputeFailure,
    },
    forecast_exact_async_custody::{ExactForecastLiveSchedule, ExactForecastLiveScheduleHandle},
    forecast_live_crossing::{ForecastEstimateCapacity, LiveCrossingValue},
    forecast_postgres_exact_admission::{
        ExactPostgresForecastControls, ExactPostgresForecastIdentityError,
        ExactPostgresForecastResult, ExactPostgresForecastWork,
        execute_exact_postgres_forecast_work,
    },
    forecast_public_background_refresh::{
        PublicForecastBackgroundRefreshes, PublicForecastRejection, PublicForecastSettlement,
        PublicForecastWorkerStart,
    },
    forecast_public_named_zone::{PublicForecastNamedZoneError, PublicForecastNamedZones},
    forecast_public_readiness::ForecastPublicReadinessError,
    forecast_public_request::{
        PublicForecastReadPlan, PublicForecastReadStatus, PublicForecastRequestWait,
        PublicForecastTimerPort, plan_public_forecast_read,
        plan_public_forecast_read_with_named_zones, wait_for_public_forecast,
    },
    forecast_public_wait::{PUBLIC_FORECAST_WAIT_MILLIS, PublicForecastTimeout},
    forecast_schedule_slot_mode::ForecastScheduleDemandShockMode,
    forecast_worker_input::{
        ForecastCapacityReportingStartedAtObservation, ForecastWorkerCrossingIdentity,
        ForecastWorkerPrivateCrossingObservation, ForecastWorkerPrivateCrossingPort,
        ForecastWorkerRawRouteId,
    },
    forecast_worker_postgres_reads::{ForecastPostgresWorkerError, ForecastPostgresWorkerPorts},
    wsf_owned_schedule_crossing::WsfOwnedScheduleCrossing,
    wsf_public_schedule_cache::WsfPublicScheduleCache,
    wsf_schedule_pair_refresh::{WsfSchedulePairData, WsfSchedulePairSlot, WsfScheduleSlotVessel},
    wsf_scheduled_forecast::{
        WsfScheduledForecastRejection, WsfScheduledForecastSettlement,
        tests::launch_scheduled_fixture,
    },
};

const REQUEST_NOW_MILLISECONDS: f64 = (NOW - 86_400.0) * 1000.0;

type PublicWorkerResult = ExactPostgresForecastResult<
    ForecastPostgresWorkerError<&'static str, Infallible, &'static str>,
>;

#[derive(Default)]
struct PublicPrivate {
    reads: usize,
}

impl ForecastWorkerPrivateCrossingPort for PublicPrivate {
    /// Count only newly admitted worker normalization while retaining the source route IDs.
    fn observe_private_crossing(
        &mut self,
        _identity: ForecastWorkerCrossingIdentity<'_>,
    ) -> ForecastWorkerPrivateCrossingObservation {
        self.reads += 1;
        ForecastWorkerPrivateCrossingObservation {
            arrival_id: ForecastWorkerRawRouteId::Int4(14),
            capacity_reporting_started_at: ForecastCapacityReportingStartedAtObservation::Number(
                NOW - 7200.0,
            ),
            departure_id: ForecastWorkerRawRouteId::Int4(5),
        }
    }
}

struct PublicTimer {
    delay_milliseconds: Rc<Cell<Option<u64>>>,
    timeout: Rc<RefCell<Option<PublicForecastTimeout>>>,
}

type PublicTimerFixture = (
    PublicTimer,
    Rc<Cell<Option<u64>>>,
    Rc<RefCell<Option<PublicForecastTimeout>>>,
);

impl PublicTimer {
    /// Expose independent timer evidence without borrowing the request future's timer port.
    fn new() -> PublicTimerFixture {
        let delay_milliseconds = Rc::new(Cell::new(None));
        let timeout = Rc::new(RefCell::new(None));
        (
            Self {
                delay_milliseconds: Rc::clone(&delay_milliseconds),
                timeout: Rc::clone(&timeout),
            },
            delay_milliseconds,
            timeout,
        )
    }
}

impl PublicForecastTimerPort for PublicTimer {
    type Handle = ();

    /// Retain the exact synthetic callback that the fixture explicitly delivers.
    fn start_public_forecast_timer(
        &mut self,
        delay_milliseconds: u64,
        notify: PublicForecastTimeout,
    ) {
        self.delay_milliseconds.set(Some(delay_milliseconds));
        *self.timeout.borrow_mut() = Some(notify);
    }
}

/// Build one future public schedule whose vehicle sailing still needs an estimate.
fn cold_live(key: &str) -> ExactForecastLiveScheduleHandle {
    let mut value = schedule(key, vec![slot(FIRST)]);
    value.slots[0].estimate = None;
    ExactForecastLiveScheduleHandle::new(ExactForecastLiveSchedule {
        schedule: value,
        forecast_source_updated_at: Some(None),
    })
}

/// Extract one public wait while rejecting every unrelated planning branch.
fn plan_waiting(
    background: &mut PublicForecastBackgroundRefreshes,
    original: ExactForecastLiveScheduleHandle,
    private: &mut PublicPrivate,
) -> (PublicForecastRequestWait, Option<PublicForecastWorkerStart>) {
    match plan_public_forecast_read(background, original, REQUEST_NOW_MILLISECONDS, private) {
        Ok(PublicForecastReadPlan::Waiting { observer, worker }) => (observer, worker),
        Ok(_) => panic!("cold public fixture did not enter its wait plan"),
        Err(error) => panic!("cold public fixture readiness failed: {error:?}"),
    }
}

/// Freeze the same worker controls used by the complete PostgreSQL fixture ancestry.
const fn public_controls() -> ExactPostgresForecastControls {
    ExactPostgresForecastControls {
        mode: ForecastScheduleDemandShockMode::Off,
        gate: CapacityReportingGate::On,
        now_milliseconds: NOW * 1000.0,
    }
}

/// Supply all route query turns required by one complete public source worker.
fn public_success_route_turns() -> Vec<Vec<ForecastPostgresCompletion<&'static str>>> {
    vec![
        history_success(),
        vec![response(Kind::DemandEvents, Rows::DemandEvents(Vec::new()))],
        vec![response(Kind::Calibrations, Rows::Calibrations(Vec::new()))],
    ]
}

/// Execute one detached public worker through the real held PostgreSQL pipeline.
fn execute_public_worker(
    work: ExactPostgresForecastWork,
    turns: Vec<Vec<ForecastPostgresCompletion<&'static str>>>,
) -> PublicWorkerResult {
    let trace = Trace::default();
    let mut database = Postgres::new(trace.clone(), turns);
    let mut holidays = holidays::HolidayProvider::new(trace.clone());
    holidays.add(
        holidays::Calendar(2026),
        Ok(holidays::payload("2026-06-22")),
    );
    let mut environment = environment::success(trace.clone());
    settle(execute_exact_postgres_forecast_work(
        work,
        public_controls(),
        ForecastPostgresWorkerPorts {
            local_calendar: ForecastLocalCalendarAuthority::new(ForecastServerLocalZone::Utc),
            yield_port: trace,
            pacific_calendar: &mut Pacific::default(),
            pow2: &mut Pow2,
            terminal_cache: &mut SourceTerminalCache,
            database: &mut database,
            holidays: &mut holidays,
            environment_database: &mut environment,
            diagnostic: |_| {},
        },
    ))
}

/// Require one immediately ready public result and expose its retained schedule.
fn available(status: PublicForecastReadStatus) -> ExactForecastLiveScheduleHandle {
    match status {
        PublicForecastReadStatus::Available(original) => original,
        PublicForecastReadStatus::Refreshing => panic!("public forecast remained refreshing"),
    }
}

struct ParisServiceDate;

impl PublicForecastNamedZones for ParisServiceDate {
    /// Resolve the actual standard-time offset retained for the fixture dates.
    fn offset_seconds(
        &mut self,
        name: &str,
        _utc_millis: i64,
    ) -> Result<Option<i32>, PublicForecastNamedZoneError> {
        // the fixture owns only the indicated paris standard-time comparison
        if name == "Europe/Paris" {
            return Ok(Some(3_600));
        }
        Err(PublicForecastNamedZoneError::UnsupportedNamedTimeZone)
    }
}

/// Verify real admission uses the caller's wider date evidence before capturing work.
#[test]
fn public_named_zone_authority_gates_worker_admission() {
    const NOVEMBER_24: f64 = 1_795_521_600_000.0;
    let original = cold_live("public-named-zone");
    let mut private = PublicPrivate::default();
    let mut background = PublicForecastBackgroundRefreshes::default();
    original.mutate_same_object(|value| {
        value.schedule.date = "2026-11-25T08:30[Europe/Paris]".to_owned();
    });
    assert!(matches!(
        plan_public_forecast_read(&mut background, original.clone(), NOVEMBER_24, &mut private),
        Err(ForecastPublicReadinessError::UnsupportedNamedTimeZone)
    ));
    assert!(matches!(
        plan_public_forecast_read_with_named_zones(
            &mut background,
            original.clone(),
            NOVEMBER_24,
            &mut private,
            &mut ParisServiceDate,
        ),
        Ok(PublicForecastReadPlan::Available(_))
    ));
    assert_eq!(private.reads, 0);
    original.mutate_same_object(|value| {
        value.schedule.date = "2026-11-25T09:30[Europe/Paris]".to_owned();
    });
    assert!(matches!(
        plan_public_forecast_read_with_named_zones(
            &mut background,
            original,
            NOVEMBER_24,
            &mut private,
            &mut ParisServiceDate,
        ),
        Ok(PublicForecastReadPlan::Waiting {
            worker: Some(_),
            ..
        })
    ));
    assert_eq!(private.reads, 1);
}

/// Prove an elapsed 800 ms callback remains first even when the worker completes before repoll.
#[test]
fn public_timeout_wins_before_repoll_without_cancelling_the_active_worker() {
    let original = cold_live("public-timeout");
    let mut private = PublicPrivate::default();
    let mut background = PublicForecastBackgroundRefreshes::default();
    let (observer, worker) = plan_waiting(&mut background, original.clone(), &mut private);
    let PublicForecastWorkerStart {
        job,
        work,
        exit_receipt: _,
    } = worker.expect("first public request starts its detached worker");
    let (mut timer, delay, timeout) = PublicTimer::new();
    let mut waiting = Box::pin(wait_for_public_forecast(observer, &mut timer));
    assert!(
        waiting
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
            .is_pending()
    );
    assert_eq!(delay.get(), Some(PUBLIC_FORECAST_WAIT_MILLIS));
    // this explicitly delivered callback models elapsed request time, not a worker or process exit
    timeout
        .borrow_mut()
        .take()
        .expect("polling registers the synthetic timeout callback")
        .report_elapsed();
    // this independent supervisor observation is unrelated to request timeout or disconnection
    background
        .quarantine(&job, "worker response status unknown".to_owned())
        .expect("the matching live worker enters unknown custody");
    let (joined, joined_worker) = plan_waiting(&mut background, original.clone(), &mut private);
    assert!(joined_worker.is_none());
    assert_eq!(private.reads, 1);
    let result = execute_public_worker(work, public_success_route_turns());
    let settlement = match background.finish(&job, result) {
        Ok(settlement) => settlement,
        Err(_) => panic!("matching public worker result was rejected"),
    };
    assert!(matches!(
        settlement,
        PublicForecastSettlement::Finished {
            terminal: ForecastEstimateAsyncTerminal::Completed {
                stamped_schedules: 1
            },
            ..
        }
    ));
    assert!(matches!(
        settle(waiting.as_mut()),
        PublicForecastReadStatus::Refreshing
    ));
    original.read(|value| assert!(value.schedule.slots[0].estimate.is_some()));
    let (mut joined_timer, joined_delay, _) = PublicTimer::new();
    let joined = available(settle(wait_for_public_forecast(joined, &mut joined_timer)));
    assert_eq!(joined_delay.get(), Some(PUBLIC_FORECAST_WAIT_MILLIS));
    joined.read(|value| assert!(value.schedule.slots[0].estimate.is_some()));
}

/// Prove keyed joining, independent keys and per-caller rereads over one real worker result.
#[test]
fn public_registry_coalesces_only_same_keys_and_rereads_each_original_after_success() {
    let captured = cold_live("public-shared");
    let replacement = cold_live("public-shared");
    let distinct = cold_live("public-distinct");
    let mut private = PublicPrivate::default();
    let mut background = PublicForecastBackgroundRefreshes::default();
    let (captured_observer, captured_worker) =
        plan_waiting(&mut background, captured.clone(), &mut private);
    let (replacement_observer, replacement_worker) =
        plan_waiting(&mut background, replacement.clone(), &mut private);
    let (distinct_observer, distinct_worker) =
        plan_waiting(&mut background, distinct, &mut private);
    assert!(replacement_worker.is_none());
    assert_eq!(private.reads, 2);
    let PublicForecastWorkerStart {
        job,
        work,
        exit_receipt: _,
    } = captured_worker.expect("first shared-key request starts one worker");
    let PublicForecastWorkerStart {
        job: distinct_job,
        work: _,
        exit_receipt: distinct_exit,
    } = distinct_worker.expect("a distinct key starts an independent worker");
    let (mut captured_timer, captured_delay, _) = PublicTimer::new();
    let (mut replacement_timer, replacement_delay, _) = PublicTimer::new();
    let mut captured_wait = Box::pin(wait_for_public_forecast(
        captured_observer,
        &mut captured_timer,
    ));
    let mut replacement_wait = Box::pin(wait_for_public_forecast(
        replacement_observer,
        &mut replacement_timer,
    ));
    assert!(
        captured_wait
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
            .is_pending()
    );
    assert!(
        replacement_wait
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
            .is_pending()
    );
    let result = execute_public_worker(work, public_success_route_turns());
    assert!(matches!(
        background.finish(&job, result),
        Ok(PublicForecastSettlement::Finished {
            terminal: ForecastEstimateAsyncTerminal::Completed {
                stamped_schedules: 1
            },
            ..
        })
    ));
    let captured_result = available(settle(captured_wait.as_mut()));
    assert!(matches!(
        settle(replacement_wait.as_mut()),
        PublicForecastReadStatus::Refreshing
    ));
    assert_eq!(captured_delay.get(), Some(PUBLIC_FORECAST_WAIT_MILLIS));
    assert_eq!(replacement_delay.get(), Some(PUBLIC_FORECAST_WAIT_MILLIS));
    captured_result.read(|value| assert!(value.schedule.slots[0].estimate.is_some()));
    replacement.read(|value| assert!(value.schedule.slots[0].estimate.is_none()));
    // this synthetic terminal exit is only cleanup evidence for the independent fixture worker
    assert!(matches!(
        background.finish_exit(&distinct_job, distinct_exit.observe_terminal_exit(143)),
        Ok(PublicForecastSettlement::Finished {
            terminal: ForecastEstimateAsyncTerminal::Failed(
                ForecastEstimateComputeFailure::MissingResponse { exit_code: 143 }
            ),
            ..
        })
    ));
    let (mut distinct_timer, distinct_delay, _) = PublicTimer::new();
    assert!(matches!(
        settle(wait_for_public_forecast(
            distinct_observer,
            &mut distinct_timer
        )),
        PublicForecastReadStatus::Refreshing
    ));
    assert_eq!(distinct_delay.get(), Some(PUBLIC_FORECAST_WAIT_MILLIS));
}

/// Publish the source-owned fallback shape with the real worker fixture's route and clock.
fn wsf_pair(revision: f64) -> WsfSchedulePairData<Crossing, crate::contract::Vessel> {
    WsfSchedulePairData {
        date: "2026-06-22".to_owned(),
        forecast_source_updated_at: None,
        key: "5-14-2026-06-22".to_owned(),
        mate_id: "14".to_owned(),
        slots: vec![WsfSchedulePairSlot {
            allows_passengers: true,
            allows_vehicles: true,
            arrival_time: None,
            cancellation_reason: None,
            crossing: slot(FIRST).crossing,
            has_passed: false,
            mate_id: "14".to_owned(),
            time: FIRST,
            vessel: WsfScheduleSlotVessel::Fallback {
                abbreviation: "WSF".to_owned(),
                id: "75".to_owned(),
                name: "WSF source".to_owned(),
                speed: 0.0,
                tall_vehicle_capacity: 0.0,
                vehicle_capacity: 0.0,
                vessel_watch_url: String::new(),
            },
            vessel_position: Some(-3.0),
            wuid: "source-slot".to_owned(),
        }],
        source_updated_at: revision,
        terminal_id: "5".to_owned(),
        valid_range: None,
    }
}

/// Return a real, authenticated compute result for the captured WSF cache object.
fn execute_wsf_public_refresh(
    background: &mut PublicForecastBackgroundRefreshes,
    original: &crate::jobs::wsf_public_schedule_cache::WsfPublicScheduleHandle,
    private: &mut PublicPrivate,
) -> (
    crate::jobs::forecast_public_background_refresh::PublicForecastJob,
    PublicWorkerResult,
) {
    // reject a projection-only or cache-ready path where there must be a worker
    let Ok(PublicForecastReadPlan::Waiting {
        worker: Some(worker),
        ..
    }) = plan_public_forecast_read(
        background,
        original.clone(),
        REQUEST_NOW_MILLISECONDS,
        private,
    )
    else {
        panic!("the unforecasted WSF owner must dispatch its held worker");
    };
    (
        worker.job,
        execute_public_worker(worker.work, public_success_route_turns()),
    )
}

/// A late worker must not change the replacement revision or any already held response.
#[test]
fn actual_wsf_worker_discards_stale_patch_and_publishes_only_exact_fields() {
    let cache = WsfPublicScheduleCache::default();
    let mut private = PublicPrivate::default();
    let mut background = PublicForecastBackgroundRefreshes::default();
    let initial = cache.publish(wsf_pair(NOW + 0.125)).schedule;
    let before = initial.snapshot();
    let (job, stale) = execute_wsf_public_refresh(&mut background, &initial, &mut private);

    let replacement = NOW + 0.25;
    let refreshed = cache.publish(wsf_pair(replacement));
    assert!(!refreshed.was_created);
    assert!(initial.same_object(&refreshed.schedule));
    let untouched = refreshed.schedule.snapshot();
    assert!(matches!(
        background.finish(&job, stale),
        Ok(PublicForecastSettlement::Finished {
            terminal: ForecastEstimateAsyncTerminal::Completed {
                stamped_schedules: 0
            },
            ..
        })
    ));
    assert!(Rc::ptr_eq(&untouched, &initial.snapshot()));
    assert_eq!(untouched.forecast_source_updated_at, Some(None));
    assert!(untouched.slots[0].estimate.is_none());

    let (job, current) = execute_wsf_public_refresh(&mut background, &initial, &mut private);
    assert!(matches!(
        background.finish(&job, current),
        Ok(PublicForecastSettlement::Finished {
            terminal: ForecastEstimateAsyncTerminal::Completed {
                stamped_schedules: 1
            },
            ..
        })
    ));
    let indexed = cache.get("5-14-2026-06-22").unwrap().snapshot();
    assert!(!Rc::ptr_eq(&untouched, &indexed));
    assert_eq!(indexed.forecast_source_updated_at, Some(Some(replacement)));
    assert!(indexed.slots[0].estimate.is_some());
    assert!(indexed.slots[0].weather.is_some());
    assert!(indexed.slots[0].tide.is_some());
    assert!(matches!(
        &indexed.slots[0].vessel,
        WsfScheduleSlotVessel::Fallback { .. }
    ));
    let mut expected = (*untouched).clone();
    expected.forecast_source_updated_at = Some(Some(replacement));
    expected.slots[0].estimate = indexed.slots[0].estimate.clone();
    expected.slots[0].weather = indexed.slots[0].weather.clone();
    expected.slots[0].tide = indexed.slots[0].tide.clone();
    assert_eq!(*indexed, expected);
    assert!(before.slots[0].estimate.is_none());
    assert!(untouched.slots[0].estimate.is_none());
    assert_eq!(private.reads, 2);
}

/// Settle actual detached compute only on its owning scheduled WSF invocation.
#[test]
fn scheduled_wsf_worker_rejects_crossed_results_and_updates_its_own_cache() {
    let first_cache = WsfPublicScheduleCache::default();
    let second_cache = WsfPublicScheduleCache::default();
    let first_revision = NOW + 0.125;
    let second_revision = NOW + 0.25;
    let first = first_cache.publish(wsf_pair(first_revision)).schedule;
    let second = second_cache.publish(wsf_pair(second_revision)).schedule;
    let (mut first_owner, first_worker) = launch_scheduled_fixture(first.clone());
    let (mut second_owner, second_worker) = launch_scheduled_fixture(second.clone());
    let first_result = execute_public_worker(first_worker.work, public_success_route_turns());
    let second_result = execute_public_worker(second_worker.work, public_success_route_turns());

    // a real valid result still cannot complete a different dispatch
    let Err(foreign) = first_owner.finish(&first_worker.job, second_result) else {
        panic!("crossed scheduled worker results must not settle");
    };
    assert_eq!(
        foreign.reason,
        WsfScheduledForecastRejection::Exact(ExactPostgresForecastIdentityError::ForeignResult)
    );
    assert_eq!(first.snapshot().forecast_source_updated_at, Some(None));
    assert_eq!(second.snapshot().forecast_source_updated_at, Some(None));

    for report in [
        first_owner.finish(&first_worker.job, first_result),
        second_owner.finish(&second_worker.job, foreign.completion),
    ] {
        assert!(matches!(
            report,
            Ok(WsfScheduledForecastSettlement::Finished {
                terminal: ForecastEstimateAsyncTerminal::Completed {
                    stamped_schedules: 1
                },
                ..
            })
        ));
    }
    assert_eq!(
        first.snapshot().forecast_source_updated_at,
        Some(Some(first_revision))
    );
    assert_eq!(
        second.snapshot().forecast_source_updated_at,
        Some(Some(second_revision))
    );
    assert!(first.snapshot().slots[0].estimate.is_some());
    assert!(second.snapshot().slots[0].estimate.is_some());
}

/// Retain the worker's captured cancellation capacity even if the current slot changed.
#[test]
fn scheduled_wsf_worker_keeps_captured_null_and_missing_cancelled_estimate() {
    let cache = WsfPublicScheduleCache::default();
    let revision = NOW + 0.125;
    let source = cache.publish(wsf_pair(revision)).schedule;
    let (target, mut crossing) = source.with_capacity_slot(FIRST, |_, matched| {
        let (target, slot, _) = matched.expect("published source slot");
        (target, slot.crossing.clone().expect("published crossing"))
    });
    let private = ForecastWorkerPrivateCrossingObservation {
        arrival_id: ForecastWorkerRawRouteId::Int4(14),
        departure_id: ForecastWorkerRawRouteId::Int4(5),
        capacity_reporting_started_at: ForecastCapacityReportingStartedAtObservation::Number(
            NOW - 7_200.0,
        ),
    };
    crossing.is_cancelled = LiveCrossingValue::Value(true);
    crossing.drive_up_capacity = LiveCrossingValue::Null;
    crossing.reservable_capacity = LiveCrossingValue::Missing;
    assert!(target.publish_committed_crossing(
        &WsfOwnedScheduleCrossing::from_live(crossing.clone(), private.clone()).unwrap(),
        None,
    ));
    let (mut owner, worker) = launch_scheduled_fixture(source.clone());

    // a capacity commit may change live values without changing schedule freshness
    crossing.drive_up_capacity = LiveCrossingValue::Value(27.0);
    crossing.reservable_capacity = LiveCrossingValue::Value(9.0);
    assert!(target.publish_committed_crossing(
        &WsfOwnedScheduleCrossing::from_live(crossing.clone(), private.clone()).unwrap(),
        None,
    ));
    let before = source.snapshot();
    let output = execute_public_worker(worker.work, public_success_route_turns());
    assert!(matches!(
        owner.finish(&worker.job, output),
        Ok(WsfScheduledForecastSettlement::Finished {
            terminal: ForecastEstimateAsyncTerminal::Completed {
                stamped_schedules: 1
            },
            ..
        })
    ));
    let after = source.snapshot();
    assert_eq!(after.source_updated_at, Some(Some(revision)));
    assert_eq!(after.slots[0].crossing.as_ref(), Some(&crossing));
    assert_eq!(
        after.slots[0].estimate_capacity,
        Some(ForecastEstimateCapacity {
            drive_up: LiveCrossingValue::Null,
            reservable: LiveCrossingValue::Missing,
        })
    );
    assert!(after.slots[0].estimate.is_some());
    assert!(before.slots[0].estimate.is_none());
    assert!(before.slots[0].estimate_capacity.is_none());
}

/// Prove real terminal failure releases admission and stale generations fail closed.
#[test]
fn public_worker_failure_allows_immediate_retry_and_rejects_the_stale_job() {
    let original = cold_live("public-retry");
    let mut private = PublicPrivate::default();
    let mut background = PublicForecastBackgroundRefreshes::default();
    let (failed_observer, failed_worker) =
        plan_waiting(&mut background, original.clone(), &mut private);
    let PublicForecastWorkerStart {
        job: failed_job,
        work: failed_work,
        exit_receipt: _,
    } = failed_worker.expect("first retry fixture starts a worker");
    let failed_result = execute_public_worker(
        failed_work,
        vec![vec![rejected(
            Kind::HistoricalCrossings,
            "public database failure",
            Some("57014"),
        )]],
    );
    assert!(matches!(
        background.finish(&failed_job, failed_result),
        Ok(PublicForecastSettlement::Finished {
            terminal: ForecastEstimateAsyncTerminal::Failed(
                ForecastEstimateComputeFailure::Worker(_)
            ),
            ..
        })
    ));
    let (mut failed_timer, _, _) = PublicTimer::new();
    assert!(matches!(
        settle(wait_for_public_forecast(failed_observer, &mut failed_timer)),
        PublicForecastReadStatus::Refreshing
    ));
    let (_retry_observer, retry_worker) = plan_waiting(&mut background, original, &mut private);
    let PublicForecastWorkerStart {
        job: retry_job,
        work: _,
        exit_receipt: retry_exit,
    } = retry_worker.expect("terminal failure permits an immediate unthrottled retry");
    assert_eq!(private.reads, 2);
    assert_eq!(
        background.quarantine(&failed_job, "stale callback".to_owned()),
        Err(PublicForecastRejection::WrongJob)
    );
    // this synthetic terminal exit carries retry custody through a rejected stale callback
    let retry_exit = retry_exit.observe_terminal_exit(143);
    let retry_exit = match background.finish_exit(&failed_job, retry_exit) {
        Err(rejected) => {
            assert_eq!(rejected.reason, PublicForecastRejection::WrongJob);
            rejected.completion
        }
        Ok(_) => panic!("stale public job settled the newer same-key generation"),
    };
    // finishing the same retained receipt proves the stale callback left retry ownership intact
    assert!(matches!(
        background.finish_exit(&retry_job, retry_exit),
        Ok(PublicForecastSettlement::Finished {
            terminal: ForecastEstimateAsyncTerminal::Failed(
                ForecastEstimateComputeFailure::MissingResponse { exit_code: 143 }
            ),
            ..
        })
    ));
}
