use super::*;

use std::{
    convert::Infallible,
    future::Future,
    task::{Context, Waker},
};

use crate::jobs::{
    forecast_capacity_reporting::CapacityReportingGate,
    forecast_estimate_async_custody::{
        ForecastEstimateAsyncClock, ForecastEstimateAsyncState, ForecastEstimateAsyncTerminal,
        ForecastEstimateComputeFailure,
    },
    forecast_estimate_refresh::ForecastEstimateSkipReason,
    forecast_exact_async_custody::{
        ExactForecastAsyncObservation, ExactForecastLiveSchedule, ExactForecastLiveScheduleHandle,
    },
    forecast_postgres_exact_admission::{
        ExactPostgresForecastAdmission, ExactPostgresForecastControls, ExactPostgresForecastDetail,
        ExactPostgresForecastIdentityError, ExactPostgresForecastResult, ExactPostgresForecastWork,
        admit_exact_postgres_forecast, execute_exact_postgres_forecast_work,
        finish_exact_postgres_forecast, finish_exact_postgres_forecast_exit,
        quarantine_exact_postgres_forecast,
    },
    forecast_schedule_slot_mode::ForecastScheduleDemandShockMode,
    forecast_worker_input::{
        ForecastCapacityReportingStartedAtObservation, ForecastWorkerCrossingIdentity,
        ForecastWorkerPrivateCrossingObservation, ForecastWorkerPrivateCrossingPort,
        ForecastWorkerRawRouteId,
    },
    forecast_worker_postgres_reads::{ForecastPostgresWorkerError, ForecastPostgresWorkerPorts},
};

type ExactResult = ExactPostgresForecastResult<
    ForecastPostgresWorkerError<&'static str, Infallible, &'static str>,
>;

struct AdmissionClock {
    reads: usize,
}

impl ForecastEstimateAsyncClock for AdmissionClock {
    /// Count only clock reads that survive empty and overlap guards.
    fn now_epoch_milliseconds(&mut self) -> i64 {
        self.reads += 1;
        300_000
    }
}

#[derive(Default)]
struct AdmissionPrivate {
    reads: usize,
}

impl ForecastWorkerPrivateCrossingPort for AdmissionPrivate {
    /// Count exact normalization reads while preserving the route fixture IDs.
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

/// Retain one original generated schedule and a distinguishable old forecast stamp.
fn live(key: &str) -> ExactForecastLiveScheduleHandle {
    ExactForecastLiveScheduleHandle::new(ExactForecastLiveSchedule {
        schedule: schedule(key, vec![slot(FIRST)]),
        forecast_source_updated_at: Some(None),
    })
}

/// Freeze the same source controls used by the existing complete PostgreSQL fixture.
const fn controls() -> ExactPostgresForecastControls {
    ExactPostgresForecastControls {
        mode: ForecastScheduleDemandShockMode::Off,
        gate: CapacityReportingGate::On,
        now_milliseconds: NOW * 1000.0,
    }
}

/// Supply all route-query turns required by one complete source schedule.
fn success_route_turns() -> Vec<Vec<ForecastPostgresCompletion<&'static str>>> {
    vec![
        history_success(),
        vec![response(Kind::DemandEvents, Rows::DemandEvents(Vec::new()))],
        vec![response(Kind::Calibrations, Rows::Calibrations(Vec::new()))],
    ]
}

/// Await one complete detached source worker through every closed PostgreSQL boundary.
fn execute_success(work: ExactPostgresForecastWork, trace: Trace) -> ExactResult {
    let mut database = Postgres::new(trace.clone(), success_route_turns());
    let mut holidays = holidays::HolidayProvider::new(trace.clone());
    holidays.add(
        holidays::Calendar(2026),
        Ok(holidays::payload("2026-06-22")),
    );
    let mut environment = environment::success(trace.clone());
    settle(execute_exact_postgres_forecast_work(
        work,
        controls(),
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

/// Require detached payload and result shapes to be structurally sendable.
fn assert_send<T: Send>() {}

/// Keep overlap admission inert and reconcile only unchanged original objects after real I/O.
#[test]
fn pending_postgres_work_blocks_overlap_and_reconciles_current_not_stale_originals() {
    // structural sendability does not itself launch or supervise a worker thread
    assert_send::<ExactPostgresForecastWork>();
    assert_send::<ExactPostgresForecastResult<Infallible>>();
    let current = live("exact-current");
    let stale = live("exact-stale");
    let schedules = [current.clone(), stale.clone()];
    let mut state = ForecastEstimateAsyncState::new();
    let ExactPostgresForecastAdmission::Held {
        work,
        owner,
        exit_receipt: _,
    } = admit_exact_postgres_forecast(
        &mut state,
        &schedules,
        &mut AdmissionClock { reads: 0 },
        &mut AdmissionPrivate::default(),
    )
    else {
        panic!("first exact PostgreSQL fixture was not admitted");
    };
    let trace = Trace::default();
    let mut database = Postgres::new(
        trace.clone(),
        [success_route_turns(), success_route_turns()]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>(),
    );
    database.pending_once = true;
    let mut holidays = holidays::HolidayProvider::new(trace.clone());
    holidays.add(
        holidays::Calendar(2026),
        Ok(holidays::payload("2026-06-22")),
    );
    let mut environment = environment::success(trace.clone());
    environment
        .turns
        .extend(environment::success(trace.clone()).turns);
    let mut pacific = Pacific::default();
    let mut pow2 = Pow2;
    let mut terminal_cache = SourceTerminalCache;
    let mut future = Box::pin(execute_exact_postgres_forecast_work(
        work,
        controls(),
        ForecastPostgresWorkerPorts {
            local_calendar: ForecastLocalCalendarAuthority::new(ForecastServerLocalZone::Utc),
            yield_port: trace.clone(),
            pacific_calendar: &mut pacific,
            pow2: &mut pow2,
            terminal_cache: &mut terminal_cache,
            database: &mut database,
            holidays: &mut holidays,
            environment_database: &mut environment,
            diagnostic: |_| {},
        },
    ));
    assert!(
        future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
            .is_pending()
    );
    let before_overlap = trace.0.borrow().clone();
    let mut overlap_clock = AdmissionClock { reads: 0 };
    let mut overlap_private = AdmissionPrivate::default();
    assert!(matches!(
        admit_exact_postgres_forecast(
            &mut state,
            &schedules,
            &mut overlap_clock,
            &mut overlap_private,
        ),
        ExactPostgresForecastAdmission::Skipped(ForecastEstimateSkipReason::InFlight)
    ));
    assert_eq!(overlap_clock.reads, 0);
    assert_eq!(overlap_private.reads, 0);
    assert_eq!(*trace.0.borrow(), before_overlap);
    stale.mutate_same_object(|value| {
        value.schedule.source_updated_at = Some(Some(NOW + 99.0));
    });
    let completed = settle(future.as_mut());
    let report = match finish_exact_postgres_forecast(&mut state, owner, completed) {
        Ok(report) => report,
        Err(_) => panic!("matching completed work was rejected"),
    };
    assert!(matches!(
        report.observation,
        ExactForecastAsyncObservation::Terminal(ForecastEstimateAsyncTerminal::Completed {
            stamped_schedules: 1
        })
    ));
    assert!(matches!(
        report.detail,
        ExactPostgresForecastDetail::Telemetry(_)
    ));
    assert_eq!(
        current.read(|value| value.forecast_source_updated_at),
        Some(Some(NOW + 0.125))
    );
    current.read(|value| {
        assert_eq!(
            value.schedule.slots[0]
                .estimate
                .as_ref()
                .and_then(|estimate| estimate.source),
            Some(ForecastSource::Historical)
        );
    });
    stale.read(|value| {
        assert_eq!(value.forecast_source_updated_at, Some(None));
        assert_eq!(
            value.schedule.slots[0]
                .estimate
                .as_ref()
                .map(|estimate| estimate.drive_up_capacity),
            Some(91.0)
        );
    });
    assert!(!state.is_in_flight());
}

/// Keep owner custody active when a positively pending worker future is dropped.
#[test]
fn dropped_pending_worker_future_retains_guard_until_a_dispatch_bound_exit_is_reported() {
    let original = live("dropped-pending");
    let mut state = ForecastEstimateAsyncState::new();
    let ExactPostgresForecastAdmission::Held {
        work,
        owner,
        exit_receipt,
    } = admit_exact_postgres_forecast(
        &mut state,
        std::slice::from_ref(&original),
        &mut AdmissionClock { reads: 0 },
        &mut AdmissionPrivate::default(),
    )
    else {
        panic!("dropped pending fixture was not admitted");
    };
    let trace = Trace::default();
    let mut database = Postgres::new(trace.clone(), success_route_turns());
    database.pending_once = true;
    let mut holidays = holidays::HolidayProvider::new(trace.clone());
    holidays.add(
        holidays::Calendar(2026),
        Ok(holidays::payload("2026-06-22")),
    );
    let mut environment = environment::success(trace.clone());
    let mut pacific = Pacific::default();
    let mut pow2 = Pow2;
    let mut terminal_cache = SourceTerminalCache;
    let mut future = Box::pin(execute_exact_postgres_forecast_work(
        work,
        controls(),
        ForecastPostgresWorkerPorts {
            local_calendar: ForecastLocalCalendarAuthority::new(ForecastServerLocalZone::Utc),
            yield_port: trace,
            pacific_calendar: &mut pacific,
            pow2: &mut pow2,
            terminal_cache: &mut terminal_cache,
            database: &mut database,
            holidays: &mut holidays,
            environment_database: &mut environment,
            diagnostic: |_| {},
        },
    ));
    assert!(
        future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
            .is_pending()
    );
    drop(future);
    assert!(state.is_in_flight());
    original.read(|value| {
        assert_eq!(value.forecast_source_updated_at, Some(None));
        assert_eq!(
            value.schedule.slots[0]
                .estimate
                .as_ref()
                .map(|estimate| estimate.drive_up_capacity),
            Some(91.0)
        );
    });
    let mut overlap_clock = AdmissionClock { reads: 0 };
    let mut overlap_private = AdmissionPrivate::default();
    assert!(matches!(
        admit_exact_postgres_forecast(
            &mut state,
            std::slice::from_ref(&original),
            &mut overlap_clock,
            &mut overlap_private,
        ),
        ExactPostgresForecastAdmission::Skipped(ForecastEstimateSkipReason::InFlight)
    ));
    assert_eq!(overlap_clock.reads, 0);
    assert_eq!(overlap_private.reads, 0);
    // this synthetic report proves correlation and cleanup, not external process death
    let observation = match finish_exact_postgres_forecast_exit(
        &mut state,
        owner,
        exit_receipt.observe_terminal_exit(143),
    ) {
        Ok(observation) => observation,
        Err(_) => panic!("matching dispatch-bound exit was rejected"),
    };
    assert!(matches!(
        observation,
        ExactForecastAsyncObservation::Terminal(ForecastEstimateAsyncTerminal::Failed(
            ForecastEstimateComputeFailure::MissingResponse { exit_code: 143 }
        ))
    ));
    assert!(!state.is_in_flight());
}

/// Preserve a late typed rejection without publishing earlier completed schedule work.
#[test]
fn typed_postgres_failure_keeps_the_full_batch_unwritten_and_releases_admission() {
    let first = live("exact-failure-first");
    let failed = live("exact-failure-second");
    let schedules = [first.clone(), failed.clone()];
    let mut state = ForecastEstimateAsyncState::new();
    let ExactPostgresForecastAdmission::Held {
        work,
        owner,
        exit_receipt: _,
    } = admit_exact_postgres_forecast(
        &mut state,
        &schedules,
        &mut AdmissionClock { reads: 0 },
        &mut AdmissionPrivate::default(),
    )
    else {
        panic!("failure fixture was not admitted");
    };
    let trace = Trace::default();
    let mut database = Postgres::new(
        trace.clone(),
        [
            success_route_turns(),
            vec![vec![rejected(
                Kind::HistoricalCrossings,
                "exact database failure",
                Some("57014"),
            )]],
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>(),
    );
    let mut holidays = holidays::HolidayProvider::new(trace.clone());
    holidays.add(
        holidays::Calendar(2026),
        Ok(holidays::payload("2026-06-22")),
    );
    let mut environment = environment::success(trace.clone());
    let result = settle(execute_exact_postgres_forecast_work(
        work,
        controls(),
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
    ));
    let report = match finish_exact_postgres_forecast(&mut state, owner, result) {
        Ok(report) => report,
        Err(_) => panic!("matching failed work was rejected"),
    };
    assert!(matches!(
        report.detail,
        ExactPostgresForecastDetail::WorkerError(_)
    ));
    assert!(matches!(
        report.observation,
        ExactForecastAsyncObservation::Terminal(ForecastEstimateAsyncTerminal::Failed(
            ForecastEstimateComputeFailure::Worker(_)
        ))
    ));
    // the worker may finish the first schedule internally, but the owner publishes no partial batch
    for original in schedules {
        original.read(|value| {
            assert_eq!(value.forecast_source_updated_at, Some(None));
            assert_eq!(
                value.schedule.slots[0]
                    .estimate
                    .as_ref()
                    .map(|estimate| estimate.drive_up_capacity),
                Some(91.0)
            );
        });
    }
    assert!(!state.is_in_flight());
}

/// Retain unknown custody until a real result or dispatch-correlated exit report arrives.
#[test]
fn unknown_owner_releases_on_matching_real_result_or_reported_exit() {
    let completed_live = live("unknown-completed");
    let mut completed_state = ForecastEstimateAsyncState::new();
    let ExactPostgresForecastAdmission::Held {
        work,
        owner,
        exit_receipt: _,
    } = admit_exact_postgres_forecast(
        &mut completed_state,
        std::slice::from_ref(&completed_live),
        &mut AdmissionClock { reads: 0 },
        &mut AdmissionPrivate::default(),
    )
    else {
        panic!("unknown completion fixture was not admitted");
    };
    let completed = execute_success(work, Trace::default());
    let foreign_state = ForecastEstimateAsyncState::new();
    let owner = match quarantine_exact_postgres_forecast(
        &foreign_state,
        owner,
        "foreign state observation".to_owned(),
    ) {
        Err(owner) => owner,
        Ok(_) => panic!("foreign state quarantined another state's owner"),
    };
    let owner = match quarantine_exact_postgres_forecast(
        &completed_state,
        owner,
        "worker status unavailable".to_owned(),
    ) {
        Ok(owner) => owner,
        Err(_) => panic!("matching state rejected quarantine"),
    };
    assert_eq!(owner.unknown_reason(), Some("worker status unavailable"));
    assert!(completed_state.is_in_flight());
    let report = match finish_exact_postgres_forecast(&mut completed_state, owner, completed) {
        Ok(report) => report,
        Err(_) => panic!("matching real completion did not release quarantine"),
    };
    assert!(matches!(
        report.observation,
        ExactForecastAsyncObservation::Terminal(ForecastEstimateAsyncTerminal::Completed { .. })
    ));
    assert!(!completed_state.is_in_flight());

    let exited_live = live("unknown-exited");
    let mut exited_state = ForecastEstimateAsyncState::new();
    let ExactPostgresForecastAdmission::Held {
        work: _,
        owner,
        exit_receipt,
    } = admit_exact_postgres_forecast(
        &mut exited_state,
        std::slice::from_ref(&exited_live),
        &mut AdmissionClock { reads: 0 },
        &mut AdmissionPrivate::default(),
    )
    else {
        panic!("unknown exit fixture was not admitted");
    };
    let owner = match quarantine_exact_postgres_forecast(
        &exited_state,
        owner,
        "response channel closed".to_owned(),
    ) {
        Ok(owner) => owner,
        Err(_) => panic!("matching exit owner was not quarantined"),
    };
    assert!(exited_state.is_in_flight());
    // this synthetic report exercises identity binding without claiming runtime supervision
    let observation = match finish_exact_postgres_forecast_exit(
        &mut exited_state,
        owner,
        exit_receipt.observe_terminal_exit(37),
    ) {
        Ok(observation) => observation,
        Err(_) => panic!("matching terminal exit did not release quarantine"),
    };
    assert!(matches!(
        observation,
        ExactForecastAsyncObservation::Terminal(ForecastEstimateAsyncTerminal::Failed(
            ForecastEstimateComputeFailure::MissingResponse { exit_code: 37 }
        ))
    ));
    assert!(!exited_state.is_in_flight());
}

/// Return move-only result and exit tokens after every crossed provenance check.
#[test]
fn foreign_results_states_and_exits_return_tokens_for_correct_reconciliation() {
    let live_a = live("foreign-a");
    let live_b = live("foreign-b");
    let mut state_a = ForecastEstimateAsyncState::new();
    let mut state_b = ForecastEstimateAsyncState::new();
    let ExactPostgresForecastAdmission::Held {
        work: work_a,
        owner: owner_a,
        exit_receipt: _,
    } = admit_exact_postgres_forecast(
        &mut state_a,
        std::slice::from_ref(&live_a),
        &mut AdmissionClock { reads: 0 },
        &mut AdmissionPrivate::default(),
    )
    else {
        panic!("first foreign fixture was not admitted");
    };
    let ExactPostgresForecastAdmission::Held {
        work: _,
        owner: owner_b,
        exit_receipt: exit_b,
    } = admit_exact_postgres_forecast(
        &mut state_b,
        std::slice::from_ref(&live_b),
        &mut AdmissionClock { reads: 0 },
        &mut AdmissionPrivate::default(),
    )
    else {
        panic!("second foreign fixture was not admitted");
    };
    let completion_a = execute_success(work_a, Trace::default());
    let foreign_result = match finish_exact_postgres_forecast(&mut state_b, owner_b, completion_a) {
        Err(rejected) => *rejected,
        Ok(_) => panic!("foreign completed work was accepted"),
    };
    assert_eq!(
        foreign_result.reason,
        ExactPostgresForecastIdentityError::ForeignResult
    );
    assert!(state_a.is_in_flight() && state_b.is_in_flight());
    let foreign_state =
        match finish_exact_postgres_forecast(&mut state_b, owner_a, foreign_result.completion) {
            Err(rejected) => *rejected,
            Ok(_) => panic!("matching result was accepted by a foreign scheduler state"),
        };
    assert_eq!(
        foreign_state.reason,
        ExactPostgresForecastIdentityError::ForeignState
    );
    assert!(state_a.is_in_flight() && state_b.is_in_flight());
    let report_a = match finish_exact_postgres_forecast(
        &mut state_a,
        foreign_state.owner,
        foreign_state.completion,
    ) {
        Ok(report) => report,
        Err(_) => panic!("returned owner and completion no longer matched their true state"),
    };
    assert!(matches!(
        report_a.observation,
        ExactForecastAsyncObservation::Terminal(ForecastEstimateAsyncTerminal::Completed { .. })
    ));
    let observation_b = match finish_exact_postgres_forecast_exit(
        &mut state_b,
        foreign_result.owner,
        exit_b.observe_terminal_exit(19),
    ) {
        Ok(observation) => observation,
        Err(_) => panic!("returned owner no longer matched its keyed exit"),
    };
    assert!(matches!(
        observation_b,
        ExactForecastAsyncObservation::Terminal(ForecastEstimateAsyncTerminal::Failed(
            ForecastEstimateComputeFailure::MissingResponse { exit_code: 19 }
        ))
    ));
    assert!(!state_a.is_in_flight() && !state_b.is_in_flight());

    let live_c = live("foreign-exit-c");
    let live_d = live("foreign-exit-d");
    let mut state_c = ForecastEstimateAsyncState::new();
    let mut state_d = ForecastEstimateAsyncState::new();
    let ExactPostgresForecastAdmission::Held {
        work: _,
        owner: owner_c,
        exit_receipt: exit_c,
    } = admit_exact_postgres_forecast(
        &mut state_c,
        std::slice::from_ref(&live_c),
        &mut AdmissionClock { reads: 0 },
        &mut AdmissionPrivate::default(),
    )
    else {
        panic!("first crossed exit fixture was not admitted");
    };
    let ExactPostgresForecastAdmission::Held {
        work: _,
        owner: owner_d,
        exit_receipt: exit_d,
    } = admit_exact_postgres_forecast(
        &mut state_d,
        std::slice::from_ref(&live_d),
        &mut AdmissionClock { reads: 0 },
        &mut AdmissionPrivate::default(),
    )
    else {
        panic!("second crossed exit fixture was not admitted");
    };
    // synthetic exit reports prove dispatch correlation, not external process death
    let crossed_exit = match finish_exact_postgres_forecast_exit(
        &mut state_d,
        owner_d,
        exit_c.observe_terminal_exit(29),
    ) {
        Err(rejected) => rejected,
        Ok(_) => panic!("crossed exit report was accepted"),
    };
    assert_eq!(
        crossed_exit.reason,
        ExactPostgresForecastIdentityError::ForeignResult
    );
    assert!(state_c.is_in_flight() && state_d.is_in_flight());
    let observation_c =
        match finish_exact_postgres_forecast_exit(&mut state_c, owner_c, crossed_exit.completion) {
            Ok(observation) => observation,
            Err(_) => panic!("returned exit no longer matched its true owner"),
        };
    assert!(matches!(
        observation_c,
        ExactForecastAsyncObservation::Terminal(ForecastEstimateAsyncTerminal::Failed(
            ForecastEstimateComputeFailure::MissingResponse { exit_code: 29 }
        ))
    ));
    let observation_d = match finish_exact_postgres_forecast_exit(
        &mut state_d,
        crossed_exit.owner,
        exit_d.observe_terminal_exit(31),
    ) {
        Ok(observation) => observation,
        Err(_) => panic!("returned exit owner no longer matched its true receipt"),
    };
    assert!(matches!(
        observation_d,
        ExactForecastAsyncObservation::Terminal(ForecastEstimateAsyncTerminal::Failed(
            ForecastEstimateComputeFailure::MissingResponse { exit_code: 31 }
        ))
    ));
    assert!(!state_c.is_in_flight() && !state_d.is_in_flight());
}
