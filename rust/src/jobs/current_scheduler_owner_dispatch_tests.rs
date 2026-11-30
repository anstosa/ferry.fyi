//! Verify the combined owner scheduler without starting clocks, timers, or effects.

use super::*;
use crate::{
    current_scheduler_clock::{SchedulerOffsetSpanRequest, SchedulerUtcOffsetSpan},
    current_scheduler_registrations::GoogleMonitoringRegistrationConfig,
    current_scheduler_startup::{CurrentSchedulerStartupClock, CurrentSchedulerStartupExecution},
    ownership::{OwnerEpoch, SchedulerState},
};
use alloc::{vec, vec::Vec};

const BOUNDARY: i64 = 1_767_240_300_000;
const GOOGLE_OFF: GoogleMonitoringRegistrationConfig<'static> =
    GoogleMonitoringRegistrationConfig {
        monitoring_project_id: None,
        workload_identity_provider: None,
        aws_region: None,
    };

#[derive(Default)]
struct StartupClock {
    calls: usize,
    now_ms: u64,
}

impl CurrentSchedulerStartupClock for StartupClock {
    type Error = &'static str;

    /// Return one stable monotonic value while counting only deferred registrations.
    fn monotonic_millis(&mut self) -> Result<u64, Self::Error> {
        self.calls += 1;
        Ok(self.now_ms)
    }
}

#[derive(Default)]
struct UtcClock {
    calls: Vec<&'static str>,
    fail_on_call: Option<usize>,
}

impl CurrentSchedulerRegistrationUtcClock for UtcClock {
    type Error = &'static str;

    /// Reproduce the exact frozen Node boundary between long and short registration.
    fn utc_cutoff_millis(
        &mut self,
        registration: CurrentSchedulerRegistration,
    ) -> Result<i64, Self::Error> {
        self.calls.push(registration.name);
        // fail exactly one requested source step without advancing the owner cursor
        if self.fail_on_call == Some(self.calls.len()) {
            return Err("utc clock unavailable");
        }
        Ok(match registration.name {
            "short WSF refresh"
            | "camera line detection refresh"
            | "OpenAI camera pipeline"
            | "daily in-memory cache purge"
            | "daily demand event refresh" => BOUNDARY,
            _ => BOUNDARY - 1,
        })
    }
}

#[derive(Default)]
struct OffsetPort {
    calls: usize,
    fail_on_call: Option<usize>,
}

impl SchedulerOffsetSpanPort for OffsetPort {
    type Error = &'static str;

    /// Supply exact UTC coverage or one deliberately injected projection fault.
    fn offset_spans(
        &mut self,
        request: SchedulerOffsetSpanRequest,
    ) -> Result<Vec<SchedulerUtcOffsetSpan>, Self::Error> {
        self.calls += 1;
        // fail before returning any partial evidence for the selected registration
        if self.fail_on_call == Some(self.calls) {
            return Err("offset unavailable");
        }
        Ok(vec![SchedulerUtcOffsetSpan {
            start_utc_ms: request.start_utc_ms,
            end_utc_ms: request.end_utc_ms,
            offset_minutes: 0,
        }])
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Invocation {
    Startup(&'static str, CurrentSchedulerStartupExecution),
    Recurring(&'static str, i64),
}

#[derive(Default)]
struct Sink {
    attempts: Vec<Invocation>,
    fail_next: bool,
}

impl CurrentSchedulerDispatchSink for Sink {
    type Error = &'static str;

    /// Record the exact consumed handoff and optionally return an unknown outcome.
    fn dispatch(&mut self, invocation: CurrentSchedulerOwnerInvocation) -> Result<(), Self::Error> {
        let observed = match invocation.source() {
            CurrentSchedulerOwnerInvocationSource::Startup(dispatch) => {
                Invocation::Startup(dispatch.registration().name, dispatch.execution())
            }
            CurrentSchedulerOwnerInvocationSource::Recurring {
                registration,
                fire_utc_ms,
            } => Invocation::Recurring(registration.name, *fire_utc_ms),
        };
        self.attempts.push(observed);
        // a sink error represents a consumed effect with an unknown external outcome
        if core::mem::take(&mut self.fail_next) {
            return Err("sink outcome unknown");
        }
        Ok(())
    }
}

/// Construct one active scheduler owner through every public lifecycle transition.
fn active(epoch: u64) -> SchedulerOwnership {
    let mut ownership = SchedulerOwnership::booting();
    ownership.mark_web_ready().unwrap();
    ownership.activate(OwnerEpoch::new(epoch)).unwrap();
    ownership
}

/// Prepare one bounded dispatcher with enough UTC evidence for the frozen boundary trace.
fn dispatcher(ownership: &SchedulerOwnership) -> CurrentSchedulerOwnerDispatch {
    CurrentSchedulerOwnerDispatch::prepare(ownership, GOOGLE_OFF, BOUNDARY + 120_001).unwrap()
}

/// Convert one registration result into its observable source-order token.
fn step_token(step: CurrentSchedulerOwnerRegistrationStep) -> (&'static str, &'static str) {
    match step {
        CurrentSchedulerOwnerRegistrationStep::Complete => ("complete", ""),
        CurrentSchedulerOwnerRegistrationStep::ImmediateDispatched(registration) => {
            ("immediate", registration.name)
        }
        CurrentSchedulerOwnerRegistrationStep::DeferredArmed(arming) => {
            ("deferred", arming.registration().name)
        }
        CurrentSchedulerOwnerRegistrationStep::RecurringRegistered(registration) => {
            ("recurring", registration.name)
        }
    }
}

/// Complete the exact source registration pass and return its observable step trace.
fn register_all(
    dispatch: &mut CurrentSchedulerOwnerDispatch,
    ownership: &SchedulerOwnership,
    startup_clock: &mut StartupClock,
    utc_clock: &mut UtcClock,
    offsets: &mut OffsetPort,
    sink: &mut Sink,
) -> Vec<(&'static str, &'static str)> {
    let mut steps = Vec::new();
    // stop only after the singleton reports its explicit terminal registration step
    loop {
        let step = dispatch
            .advance_registration(ownership, startup_clock, utc_clock, offsets, sink)
            .unwrap();
        let token = step_token(step);
        steps.push(token);
        // the complete step is stable and performs no more port work
        if token.0 == "complete" {
            break;
        }
    }
    steps
}

/// Preserve the exact owner stream while sampling each registration's own clock domain.
#[test]
fn full_owner_stream_keeps_source_order_and_the_actual_node_boundary() {
    let ownership = active(1);
    let mut dispatch = dispatcher(&ownership);
    let mut startup_clock = StartupClock::default();
    let mut utc_clock = UtcClock::default();
    let mut offsets = OffsetPort::default();
    let mut sink = Sink::default();

    let steps = register_all(
        &mut dispatch,
        &ownership,
        &mut startup_clock,
        &mut utc_clock,
        &mut offsets,
        &mut sink,
    );
    assert!(dispatch.registration_complete());
    assert_eq!(
        steps,
        vec![
            ("immediate", "initialize WSF seed"),
            ("recurring", "capacity observation retention"),
            ("recurring", "expired ad exposure cleanup"),
            ("deferred", "automatic leaderboard cleanup"),
            ("recurring", "automatic leaderboard cleanup"),
            ("recurring", "supporter reconciliation recovery"),
            ("recurring", "supporter action window cleanup"),
            ("immediate", "warm scheduler caches"),
            ("deferred", "fare catalog cache"),
            ("recurring", "daily fare catalog warmup"),
            ("deferred", "demand events"),
            ("deferred", "camera line detection"),
            ("recurring", "daily WSF route-vessel inference"),
            ("recurring", "hourly fare catalog cache refresh"),
            ("recurring", "daily WSF schedule refresh"),
            ("recurring", "long WSF refresh"),
            ("recurring", "short WSF refresh"),
            ("recurring", "camera line detection refresh"),
            ("recurring", "OpenAI camera pipeline"),
            ("recurring", "daily in-memory cache purge"),
            ("recurring", "daily demand event refresh"),
            ("complete", ""),
        ]
    );
    assert_eq!(startup_clock.calls, 4);
    assert_eq!(
        utc_clock.calls,
        [
            "capacity observation retention",
            "expired ad exposure cleanup",
            "automatic leaderboard cleanup",
            "supporter reconciliation recovery",
            "supporter action window cleanup",
            "daily fare catalog warmup",
            "daily WSF route-vessel inference",
            "hourly fare catalog cache refresh",
            "daily WSF schedule refresh",
            "long WSF refresh",
            "short WSF refresh",
            "camera line detection refresh",
            "OpenAI camera pipeline",
            "daily in-memory cache purge",
            "daily demand event refresh",
        ]
    );
    assert_eq!(offsets.calls, 15);
    assert_eq!(
        sink.attempts,
        vec![
            Invocation::Startup(
                "initialize WSF seed",
                CurrentSchedulerStartupExecution::Synchronous,
            ),
            Invocation::Startup(
                "warm scheduler caches",
                CurrentSchedulerStartupExecution::TrackedBackground,
            ),
        ]
    );

    // no callback may escape before every source registration has committed
    let mut partial = dispatcher(&ownership);
    let mut empty_startup_clock = StartupClock::default();
    let mut empty_utc_clock = UtcClock::default();
    let mut empty_offsets = OffsetPort::default();
    let mut empty_sink = Sink::default();
    partial
        .advance_registration(
            &ownership,
            &mut empty_startup_clock,
            &mut empty_utc_clock,
            &mut empty_offsets,
            &mut empty_sink,
        )
        .unwrap();
    assert!(!partial.registration_complete());
    assert!(matches!(
        partial.dispatch_due_deferred(&ownership, u64::MAX, &mut empty_sink),
        Err(CurrentSchedulerOwnerDueError::RegistrationIncomplete)
    ));
    assert!(matches!(
        partial.dispatch_due_recurring(&ownership, i64::MAX, &mut empty_offsets, &mut empty_sink,),
        Err(CurrentSchedulerOwnerDueError::RegistrationIncomplete)
    ));
}

/// A consumed immediate sink failure advances once and cannot replay the startup effect.
#[test]
fn immediate_sink_failure_is_consumed_before_the_next_registration() {
    let ownership = active(7);
    let mut dispatch = dispatcher(&ownership);
    let mut startup_clock = StartupClock::default();
    let mut utc_clock = UtcClock::default();
    let mut offsets = OffsetPort::default();
    let mut sink = Sink {
        fail_next: true,
        ..Sink::default()
    };

    assert_eq!(
        dispatch.advance_registration(
            &ownership,
            &mut startup_clock,
            &mut utc_clock,
            &mut offsets,
            &mut sink,
        ),
        Err(CurrentSchedulerOwnerAdvanceError::Sink(
            "sink outcome unknown"
        ))
    );
    assert_eq!(
        step_token(
            dispatch
                .advance_registration(
                    &ownership,
                    &mut startup_clock,
                    &mut utc_clock,
                    &mut offsets,
                    &mut sink,
                )
                .unwrap(),
        ),
        ("recurring", "capacity observation retention")
    );
    assert_eq!(
        sink.attempts,
        [Invocation::Startup(
            "initialize WSF seed",
            CurrentSchedulerStartupExecution::Synchronous,
        )]
    );
    assert_eq!(
        (startup_clock.calls, utc_clock.calls.len(), offsets.calls),
        (0, 1, 1)
    );
}

/// Keep monotonic deferred FIFO and UTC recurring LIFO separate at the dispatch boundary.
#[test]
fn due_domains_remain_independent_and_consumed_failures_never_replay() {
    let ownership = active(2);
    let mut dispatch = dispatcher(&ownership);
    let mut startup_clock = StartupClock::default();
    let mut utc_clock = UtcClock::default();
    let mut offsets = OffsetPort::default();
    let mut sink = Sink::default();
    register_all(
        &mut dispatch,
        &ownership,
        &mut startup_clock,
        &mut utc_clock,
        &mut offsets,
        &mut sink,
    );
    sink.attempts.clear();

    // the caller may service monotonic work first without changing the UTC queue
    sink.fail_next = true;
    assert_eq!(
        dispatch.dispatch_due_deferred(&ownership, 60_000, &mut sink),
        Err(CurrentSchedulerOwnerDueError::Sink("sink outcome unknown"))
    );
    assert_eq!(
        dispatch
            .dispatch_due_deferred(&ownership, 60_000, &mut sink)
            .unwrap()
            .unwrap()
            .name,
        "fare catalog cache"
    );

    // actual node-schedule inserts equal UTC deadlines newest-first: long then daily
    sink.fail_next = true;
    assert_eq!(
        dispatch.dispatch_due_recurring(&ownership, BOUNDARY, &mut offsets, &mut sink),
        Err(CurrentSchedulerOwnerDueError::Sink("sink outcome unknown"))
    );
    assert_eq!(
        dispatch
            .dispatch_due_recurring(&ownership, BOUNDARY, &mut offsets, &mut sink)
            .unwrap()
            .unwrap()
            .name,
        "daily WSF schedule refresh"
    );
    assert!(
        dispatch
            .dispatch_due_recurring(&ownership, BOUNDARY, &mut offsets, &mut sink)
            .unwrap()
            .is_none()
    );
    assert_eq!(
        sink.attempts,
        vec![
            Invocation::Startup(
                "automatic leaderboard cleanup",
                CurrentSchedulerStartupExecution::UntrackedDeferredCallback,
            ),
            Invocation::Startup(
                "fare catalog cache",
                CurrentSchedulerStartupExecution::TrackedBackground,
            ),
            Invocation::Recurring("long WSF refresh", BOUNDARY),
            Invocation::Recurring("daily WSF schedule refresh", BOUNDARY),
        ]
    );
}

/// A failed recurring step retries only itself and never repeats prior startup effects.
#[test]
fn precommit_clock_and_projection_failures_leave_only_the_current_step_retryable() {
    let ownership = active(3);
    let mut dispatch = dispatcher(&ownership);
    let mut startup_clock = StartupClock::default();
    let mut utc_clock = UtcClock {
        fail_on_call: Some(1),
        ..UtcClock::default()
    };
    let mut offsets = OffsetPort::default();
    let mut sink = Sink::default();

    assert_eq!(
        step_token(
            dispatch
                .advance_registration(
                    &ownership,
                    &mut startup_clock,
                    &mut utc_clock,
                    &mut offsets,
                    &mut sink,
                )
                .unwrap(),
        ),
        ("immediate", "initialize WSF seed")
    );
    assert!(matches!(
        dispatch.advance_registration(
            &ownership,
            &mut startup_clock,
            &mut utc_clock,
            &mut offsets,
            &mut sink,
        ),
        Err(CurrentSchedulerOwnerAdvanceError::UtcClock(
            "utc clock unavailable"
        ))
    ));
    assert_eq!(offsets.calls, 0);
    utc_clock.fail_on_call = None;
    assert_eq!(
        step_token(
            dispatch
                .advance_registration(
                    &ownership,
                    &mut startup_clock,
                    &mut utc_clock,
                    &mut offsets,
                    &mut sink,
                )
                .unwrap(),
        ),
        ("recurring", "capacity observation retention")
    );

    offsets.fail_on_call = Some(2);
    assert!(matches!(
        dispatch.advance_registration(
            &ownership,
            &mut startup_clock,
            &mut utc_clock,
            &mut offsets,
            &mut sink,
        ),
        Err(CurrentSchedulerOwnerAdvanceError::Recurring(
            CurrentSchedulerQueueError::Clock {
                registration: "expired ad exposure cleanup",
                error: crate::current_scheduler_clock::CurrentSchedulerClockError::OffsetSpanPort(
                    "offset unavailable"
                ),
            }
        ))
    ));
    offsets.fail_on_call = None;
    assert_eq!(
        step_token(
            dispatch
                .advance_registration(
                    &ownership,
                    &mut startup_clock,
                    &mut utc_clock,
                    &mut offsets,
                    &mut sink,
                )
                .unwrap(),
        ),
        ("recurring", "expired ad exposure cleanup")
    );
    assert_eq!(
        sink.attempts,
        [Invocation::Startup(
            "initialize WSF seed",
            CurrentSchedulerStartupExecution::Synchronous,
        )]
    );
    assert_eq!(
        utc_clock.calls[..4],
        [
            "capacity observation retention",
            "capacity observation retention",
            "expired ad exposure cleanup",
            "expired ad exposure cleanup",
        ]
    );
}

/// Every inactive or replaced owner rejects registration before consulting any port.
#[test]
fn lost_and_replaced_owners_fail_before_clocks_offsets_or_sink() {
    let mut ownership = active(4);
    let mut dispatch = dispatcher(&ownership);
    let mut startup_clock = StartupClock::default();
    let mut utc_clock = UtcClock::default();
    let mut offsets = OffsetPort::default();
    let mut sink = Sink::default();
    ownership.lose_owner(OwnerEpoch::new(4)).unwrap();

    assert_eq!(
        dispatch.advance_registration(
            &ownership,
            &mut startup_clock,
            &mut utc_clock,
            &mut offsets,
            &mut sink,
        ),
        Err(CurrentSchedulerOwnerAdvanceError::Ownership(
            AdmissionError::Closed(SchedulerState::SchedulerLost)
        ))
    );
    assert_eq!(
        (startup_clock.calls, utc_clock.calls.len(), offsets.calls),
        (0, 0, 0)
    );
    assert!(sink.attempts.is_empty());

    ownership
        .finish_takeover_quarantine(OwnerEpoch::new(4))
        .unwrap();
    ownership.activate(OwnerEpoch::new(5)).unwrap();
    assert_eq!(
        dispatch.advance_registration(
            &ownership,
            &mut startup_clock,
            &mut utc_clock,
            &mut offsets,
            &mut sink,
        ),
        Err(CurrentSchedulerOwnerAdvanceError::Ownership(
            AdmissionError::EpochMismatch {
                active: OwnerEpoch::new(5),
                ticket: OwnerEpoch::new(4),
            }
        ))
    );
    assert_eq!(
        (startup_clock.calls, utc_clock.calls.len(), offsets.calls),
        (0, 0, 0)
    );
    assert!(sink.attempts.is_empty());
}

/// Booting, passive, and draining processes cannot construct a composed dispatcher.
#[test]
fn prepare_rejects_every_inactive_lifecycle_state() {
    let booting = SchedulerOwnership::booting();
    assert!(matches!(
        CurrentSchedulerOwnerDispatch::prepare(&booting, GOOGLE_OFF, BOUNDARY + 1),
        Err(CurrentSchedulerOwnerPrepareError::Ownership(
            AdmissionError::Closed(SchedulerState::Booting)
        ))
    ));

    let mut passive = SchedulerOwnership::booting();
    passive.mark_web_ready().unwrap();
    assert!(matches!(
        CurrentSchedulerOwnerDispatch::prepare(&passive, GOOGLE_OFF, BOUNDARY + 1),
        Err(CurrentSchedulerOwnerPrepareError::Ownership(
            AdmissionError::Closed(SchedulerState::WebReadySchedulerPassive)
        ))
    ));

    let mut draining = active(8);
    draining.begin_draining(Some(OwnerEpoch::new(8))).unwrap();
    assert!(matches!(
        CurrentSchedulerOwnerDispatch::prepare(&draining, GOOGLE_OFF, BOUNDARY + 1),
        Err(CurrentSchedulerOwnerPrepareError::Ownership(
            AdmissionError::Closed(SchedulerState::Draining)
        ))
    ));
}

/// Draining closes both due domains before offsets or sink delivery are consulted.
#[test]
fn draining_owner_rejects_due_work_before_every_port() {
    let mut ownership = active(9);
    let mut dispatch = dispatcher(&ownership);
    let mut startup_clock = StartupClock::default();
    let mut utc_clock = UtcClock::default();
    let mut offsets = OffsetPort::default();
    let mut sink = Sink::default();
    register_all(
        &mut dispatch,
        &ownership,
        &mut startup_clock,
        &mut utc_clock,
        &mut offsets,
        &mut sink,
    );
    let offset_calls = offsets.calls;
    let sink_attempts = sink.attempts.len();
    ownership.begin_draining(Some(OwnerEpoch::new(9))).unwrap();

    assert_eq!(
        dispatch.dispatch_due_deferred(&ownership, u64::MAX, &mut sink),
        Err(CurrentSchedulerOwnerDueError::Ownership(
            AdmissionError::Closed(SchedulerState::Draining)
        ))
    );
    assert_eq!(
        dispatch.dispatch_due_recurring(&ownership, i64::MAX, &mut offsets, &mut sink),
        Err(CurrentSchedulerOwnerDueError::Ownership(
            AdmissionError::Closed(SchedulerState::Draining)
        ))
    );
    assert_eq!(offsets.calls, offset_calls);
    assert_eq!(sink.attempts.len(), sink_attempts);
}

/// Recurring evidence can grow after composition without consulting the monotonic clock.
#[test]
fn rolling_recurring_horizon_remains_independent_from_startup_time() {
    let ownership = active(6);
    let mut dispatch = dispatcher(&ownership);
    let mut startup_clock = StartupClock::default();
    let mut utc_clock = UtcClock::default();
    let mut offsets = OffsetPort::default();
    let mut sink = Sink::default();
    register_all(
        &mut dispatch,
        &ownership,
        &mut startup_clock,
        &mut utc_clock,
        &mut offsets,
        &mut sink,
    );
    let startup_calls = startup_clock.calls;
    let previous_calls = offsets.calls;
    let previous_deadline = dispatch.next_recurring_deadline(&ownership).unwrap();
    dispatch
        .extend_recurring_horizon(&ownership, BOUNDARY + 600_001, &mut offsets)
        .unwrap();
    assert_eq!(startup_clock.calls, startup_calls);
    assert_eq!(dispatch.recurring_horizon_end_utc_ms(), BOUNDARY + 600_001);
    assert_eq!(
        dispatch.next_recurring_deadline(&ownership).unwrap(),
        previous_deadline
    );
    assert!(offsets.calls > previous_calls);
}
