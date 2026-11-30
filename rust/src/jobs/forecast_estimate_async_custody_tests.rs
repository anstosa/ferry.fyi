use super::*;

/// Public ownership has overlap but does not read or alter the WSF cadence clock.
#[test]
fn public_admission_uses_overlap_without_a_scheduled_timestamp() {
    let mut state = ForecastEstimateAsyncState::new();
    let first = state.try_admit_public().unwrap();
    assert!(state.is_in_flight());
    assert_eq!(state.last_started_at_ms(), 0);
    assert!(matches!(
        state.try_admit_public(),
        Err(ForecastEstimateSkipReason::InFlight)
    ));
    state.finish(first);
    let second = state.try_admit_public().unwrap();
    assert_ne!(first, second);
    assert_eq!(state.last_started_at_ms(), 0);
    state.finish(second);
    assert!(!state.is_in_flight());
}
use crate::jobs::forecast_estimate_refresh::{
    ForecastEstimateRuntime, ForecastSlot, ForecastSlotFields, ForecastSlotSnapshot,
};

type TestSchedule = ForecastSchedule<&'static str, &'static str, &'static str>;
type TestHandle = ForecastLiveScheduleHandle<&'static str, &'static str, &'static str>;
type TestOutcome = ForecastEstimateComputeOutcome<&'static str, &'static str, &'static str>;

struct Clock {
    calls: usize,
    values: Vec<i64>,
}

impl Clock {
    /// Construct an ordered deterministic admission clock.
    fn new(values: Vec<i64>) -> Self {
        Self { calls: 0, values }
    }
}

impl ForecastEstimateAsyncClock for Clock {
    /// Return one exact configured start time.
    fn now_epoch_milliseconds(&mut self) -> i64 {
        let value = self.values[self.calls];
        self.calls += 1;
        value
    }
}

/// Build all three forecast-owned slot fields.
fn fields(value: &'static str) -> ForecastSlotFields<&'static str, &'static str, &'static str> {
    ForecastSlotFields {
        estimate: Some(value),
        tide: Some(value),
        weather: Some(value),
    }
}

/// Build one live schedule with explicit sailing times.
fn schedule(key: &str, revision: Option<i64>, values: &[(i64, &'static str)]) -> TestSchedule {
    ForecastSchedule {
        forecast_source_updated_at: None,
        key: key.to_owned(),
        slots: values
            .iter()
            .map(|(time, value)| ForecastSlot {
                forecast: fields(value),
                time: *time,
            })
            .collect(),
        source_updated_at: revision,
    }
}

/// Build one worker snapshot with explicit sailing forecasts.
fn snapshot(
    key: &str,
    revision: Option<i64>,
    values: &[(i64, &'static str)],
) -> ForecastScheduleSnapshot<&'static str, &'static str, &'static str> {
    ForecastScheduleSnapshot {
        key: key.to_owned(),
        slots: values
            .iter()
            .map(|(time, value)| ForecastSlotSnapshot {
                forecast: fields(value),
                time: *time,
            })
            .collect(),
        source_updated_at: revision,
    }
}

/// Extract one admitted held task.
fn held(
    start: ForecastEstimateAsyncStart<&'static str, &'static str, &'static str>,
) -> HeldForecastEstimateAsyncTask<&'static str, &'static str, &'static str> {
    match start {
        ForecastEstimateAsyncStart::Held(task) => task,
        ForecastEstimateAsyncStart::SkippedEmpty => panic!("expected nonempty admission"),
        ForecastEstimateAsyncStart::Skipped(reason) => {
            panic!("unexpected forecast admission skip: {reason:?}")
        }
    }
}

/// Extract one exact terminal observation.
fn terminal(
    observation: ForecastEstimateAsyncObservation<&'static str, &'static str, &'static str>,
) -> ForecastEstimateAsyncTerminal {
    match observation {
        ForecastEstimateAsyncObservation::Terminal(terminal) => terminal,
        ForecastEstimateAsyncObservation::Quarantined(_) => {
            panic!("expected authoritative terminal observation")
        }
        ForecastEstimateAsyncObservation::Rejected { .. } => {
            panic!("expected exact async completion ownership")
        }
    }
}

/// Complete one task with a supplied already-observed outcome.
fn complete(
    state: &mut ForecastEstimateAsyncState,
    task: HeldForecastEstimateAsyncTask<&'static str, &'static str, &'static str>,
    outcome: TestOutcome,
) -> ForecastEstimateAsyncTerminal {
    let (request, custody) = task.split();
    let completion = request.observe(outcome);
    terminal(complete_forecast_estimate_async(state, custody, completion))
}

#[test]
fn admission_checks_empty_overlap_and_exact_five_minute_start_boundary() {
    let mut state = ForecastEstimateAsyncState::new();
    let handle = TestHandle::new(schedule("A", Some(10), &[(100, "old")]));
    let mut clock = Clock::new(vec![1_000_000, 1_299_999, 1_300_000]);
    assert!(matches!(
        start_forecast_estimate_async::<&str, &str, &str>(&mut state, &[], &mut clock),
        ForecastEstimateAsyncStart::SkippedEmpty
    ));
    assert_eq!(clock.calls, 0);

    let task = held(start_forecast_estimate_async(
        &mut state,
        std::slice::from_ref(&handle),
        &mut clock,
    ));
    assert!(state.is_in_flight());
    assert_eq!(state.last_started_at_ms(), 1_000_000);
    assert!(matches!(
        start_forecast_estimate_async(&mut state, std::slice::from_ref(&handle), &mut clock),
        ForecastEstimateAsyncStart::Skipped(ForecastEstimateSkipReason::InFlight)
    ));
    assert_eq!(clock.calls, 1);
    assert_eq!(
        complete(
            &mut state,
            task,
            TestOutcome::Failed(ForecastEstimateComputeFailure::Worker("failed".to_owned()))
        ),
        ForecastEstimateAsyncTerminal::Failed(ForecastEstimateComputeFailure::Worker(
            "failed".to_owned()
        ))
    );
    assert!(!state.is_in_flight());

    assert!(matches!(
        start_forecast_estimate_async(&mut state, std::slice::from_ref(&handle), &mut clock),
        ForecastEstimateAsyncStart::Skipped(ForecastEstimateSkipReason::Recent)
    ));
    let exact = held(start_forecast_estimate_async(
        &mut state,
        std::slice::from_ref(&handle),
        &mut clock,
    ));
    assert_eq!(state.last_started_at_ms(), 1_300_000);
    let _ = complete(
        &mut state,
        exact,
        TestOutcome::Failed(ForecastEstimateComputeFailure::Worker("stop".to_owned())),
    );
}

#[test]
fn success_uses_last_duplicate_key_and_time_then_stamps_omitted_schedule() {
    let a = TestHandle::new(schedule(
        "A",
        Some(10),
        &[(100, "old-a"), (200, "retained")],
    ));
    let b = TestHandle::new(schedule("B", Some(20), &[(100, "old-b")]));
    let mut state = ForecastEstimateAsyncState::new();
    let mut clock = Clock::new(vec![1_000_000]);
    let task = held(start_forecast_estimate_async(
        &mut state,
        &[a.clone(), b.clone()],
        &mut clock,
    ));
    let (request, custody) = task.split();
    assert_eq!(request.runtime(), ForecastEstimateRuntime::ProductionWorker);
    assert_eq!(request.schedules()[0].slots[0].forecast, fields("old-a"));
    let completion = request.observe(TestOutcome::Success(ForecastWorkerResult {
        snapshots: vec![
            snapshot("A", Some(10), &[(100, "superseded-key")]),
            snapshot(
                "A",
                Some(10),
                &[(100, "superseded-time"), (100, "final"), (300, "ignored")],
            ),
        ],
    }));
    b.mutate_same_object(|schedule| schedule.key = "B-renamed".to_owned());
    assert_eq!(
        terminal(complete_forecast_estimate_async(
            &mut state, custody, completion
        )),
        ForecastEstimateAsyncTerminal::Completed {
            stamped_schedules: 2
        }
    );
    a.read(|schedule| {
        assert_eq!(schedule.slots[0].forecast, fields("final"));
        assert_eq!(schedule.slots[1].forecast, fields("retained"));
        assert_eq!(schedule.slots[0].time, 100);
        assert_eq!(schedule.forecast_source_updated_at, Some(10));
    });
    b.read(|schedule| {
        assert_eq!(schedule.key, "B-renamed");
        assert_eq!(schedule.slots[0].forecast, fields("old-b"));
        assert_eq!(schedule.forecast_source_updated_at, Some(20));
    });
}

#[test]
fn detached_completion_mutates_original_object_not_same_key_revision_replacement() {
    let original = TestHandle::new(schedule("A", Some(10), &[(100, "original-old")]));
    let mut live_lookup = vec![original.clone()];
    let mut state = ForecastEstimateAsyncState::new();
    let mut clock = Clock::new(vec![1_000_000]);
    let task = held(start_forecast_estimate_async(
        &mut state,
        &live_lookup,
        &mut clock,
    ));
    let (request, custody) = task.split();
    assert_eq!(
        request.schedules()[0].slots[0].forecast,
        fields("original-old")
    );

    let replacement = TestHandle::new(schedule("A", Some(10), &[(100, "replacement-old")]));
    live_lookup[0] = replacement.clone();
    let completion = request.observe(TestOutcome::Success(ForecastWorkerResult {
        snapshots: vec![snapshot("A", Some(10), &[(100, "worker")])],
    }));
    let result = terminal(complete_forecast_estimate_async(
        &mut state, custody, completion,
    ));
    assert_eq!(
        result,
        ForecastEstimateAsyncTerminal::Completed {
            stamped_schedules: 1
        }
    );
    original.read(|schedule| {
        assert_eq!(schedule.slots[0].forecast, fields("worker"));
        assert_eq!(schedule.forecast_source_updated_at, Some(10));
    });
    replacement.read(|schedule| {
        assert_eq!(schedule.slots[0].forecast, fields("replacement-old"));
        assert_eq!(schedule.forecast_source_updated_at, None);
    });
}

#[test]
fn changed_revision_on_same_original_object_fences_merge_and_stamp() {
    let original = TestHandle::new(schedule("A", Some(10), &[(100, "old")]));
    let mut state = ForecastEstimateAsyncState::new();
    let mut clock = Clock::new(vec![1_000_000]);
    let task = held(start_forecast_estimate_async(
        &mut state,
        std::slice::from_ref(&original),
        &mut clock,
    ));
    original.mutate_same_object(|schedule| schedule.source_updated_at = Some(11));
    let result = complete(
        &mut state,
        task,
        TestOutcome::Success(ForecastWorkerResult {
            snapshots: vec![snapshot("A", Some(10), &[(100, "stale-worker")])],
        }),
    );
    assert_eq!(
        result,
        ForecastEstimateAsyncTerminal::Completed {
            stamped_schedules: 0
        }
    );
    original.read(|schedule| {
        assert_eq!(schedule.slots[0].forecast, fields("old"));
        assert_eq!(schedule.source_updated_at, Some(11));
        assert_eq!(schedule.forecast_source_updated_at, None);
    });
}

#[test]
fn wrong_state_preserves_both_halves_until_exact_owner_observes_completion() {
    let original = TestHandle::new(schedule("A", Some(10), &[(100, "old")]));
    let mut owner = ForecastEstimateAsyncState::new();
    let mut foreign = ForecastEstimateAsyncState::new();
    let mut clock = Clock::new(vec![1_000_000]);
    let task = held(start_forecast_estimate_async(
        &mut owner,
        std::slice::from_ref(&original),
        &mut clock,
    ));
    let (request, custody) = task.split();
    let completion = request.observe(TestOutcome::Success(ForecastWorkerResult {
        snapshots: vec![],
    }));
    let ForecastEstimateAsyncObservation::Rejected {
        completion,
        custody,
    } = complete_forecast_estimate_async(&mut foreign, custody, completion)
    else {
        panic!("foreign state must not consume async completion custody");
    };
    assert!(owner.is_in_flight());
    assert!(!foreign.is_in_flight());
    assert_eq!(
        terminal(complete_forecast_estimate_async(
            &mut owner, custody, completion
        )),
        ForecastEstimateAsyncTerminal::Completed {
            stamped_schedules: 1
        }
    );
    assert!(!owner.is_in_flight());
}

#[test]
fn unknown_quarantines_until_later_exact_authoritative_terminal_proof() {
    let original = TestHandle::new(schedule("A", Some(10), &[(100, "old")]));
    let mut state = ForecastEstimateAsyncState::new();
    let mut clock = Clock::new(vec![1_000_000, 1_300_000, 1_900_001]);
    let missing = held(start_forecast_estimate_async(
        &mut state,
        std::slice::from_ref(&original),
        &mut clock,
    ));
    assert_eq!(
        complete(
            &mut state,
            missing,
            TestOutcome::Failed(ForecastEstimateComputeFailure::MissingResponse { exit_code: 7 })
        ),
        ForecastEstimateAsyncTerminal::Failed(ForecastEstimateComputeFailure::MissingResponse {
            exit_code: 7
        })
    );
    assert!(!state.is_in_flight());
    original.read(|schedule| assert_eq!(schedule.forecast_source_updated_at, None));

    let unknown = held(start_forecast_estimate_async(
        &mut state,
        std::slice::from_ref(&original),
        &mut clock,
    ));
    let (request, custody) = unknown.split();
    let completion = request.observe(TestOutcome::Unknown("message channel closed".to_owned()));
    let ForecastEstimateAsyncObservation::Quarantined(quarantine) =
        complete_forecast_estimate_async(&mut state, custody, completion)
    else {
        panic!("unknown channel state must retain exact active custody");
    };
    assert_eq!(quarantine.reason(), "message channel closed");
    assert!(state.is_in_flight());
    original.read(|schedule| assert_eq!(schedule.forecast_source_updated_at, None));
    assert!(matches!(
        start_forecast_estimate_async(&mut state, std::slice::from_ref(&original), &mut clock),
        ForecastEstimateAsyncStart::Skipped(ForecastEstimateSkipReason::InFlight)
    ));
    assert_eq!(clock.calls, 2);

    let (custody, completion) =
        quarantine.observe_authoritative(ForecastEstimateAuthoritativeOutcome::Failed(
            ForecastEstimateComputeFailure::MissingResponse { exit_code: 9 },
        ));
    let mut foreign = ForecastEstimateAsyncState::new();
    let ForecastEstimateAsyncObservation::Rejected {
        completion,
        custody,
    } = complete_forecast_estimate_async(&mut foreign, custody, completion)
    else {
        panic!("foreign terminal proof must preserve quarantined custody");
    };
    assert!(state.is_in_flight());
    assert!(!foreign.is_in_flight());
    assert_eq!(
        terminal(complete_forecast_estimate_async(
            &mut state, custody, completion
        )),
        ForecastEstimateAsyncTerminal::Failed(ForecastEstimateComputeFailure::MissingResponse {
            exit_code: 9
        })
    );
    assert!(!state.is_in_flight());
}
