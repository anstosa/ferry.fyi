//! Verify lock-aware scheduler ownership without a physical session, timer, or effect.

use super::*;
use crate::{
    current_scheduler_clock::{
        SchedulerOffsetSpanPort, SchedulerOffsetSpanRequest, SchedulerUtcOffsetSpan,
    },
    current_scheduler_owner_dispatch::{
        CurrentSchedulerDispatchSink, CurrentSchedulerOwnerInvocation,
        CurrentSchedulerOwnerRegistrationStep,
    },
    current_scheduler_registrations::{
        CurrentSchedulerRegistration, GoogleMonitoringRegistrationConfig,
    },
    current_scheduler_startup::CurrentSchedulerStartupClock,
};
use std::{vec, vec::Vec};

const BOUNDARY: i64 = 1_767_240_300_000;
const GOOGLE_OFF: GoogleMonitoringRegistrationConfig<'static> =
    GoogleMonitoringRegistrationConfig {
        monitoring_project_id: None,
        workload_identity_provider: None,
        aws_region: None,
    };

struct LockPort {
    next: Option<SchedulerOwnerLockAcquisition<u64>>,
    observation: Result<SchedulerOwnerLockObservation, &'static str>,
    observed: Vec<(u64, OwnerEpoch)>,
    release_error: Option<&'static str>,
    released: Vec<(u64, OwnerEpoch)>,
    try_calls: usize,
}

impl LockPort {
    /// Construct one inert lock adapter with a caller-selected acquisition result.
    fn new(next: SchedulerOwnerLockAcquisition<u64>) -> Self {
        Self {
            next: Some(next),
            observation: Ok(SchedulerOwnerLockObservation::Held),
            observed: Vec::new(),
            release_error: None,
            released: Vec::new(),
            try_calls: 0,
        }
    }
}

impl SchedulerOwnerLockPort<u64> for LockPort {
    type Error = &'static str;

    /// Return the single configured observation without claiming a physical lock.
    fn try_acquire_owner(&mut self) -> Result<SchedulerOwnerLockAcquisition<u64>, Self::Error> {
        self.try_calls += 1;
        Ok(self
            .next
            .take()
            .unwrap_or(SchedulerOwnerLockAcquisition::NotAcquired))
    }

    /// Record the exact opaque session-generation pair checked at this boundary.
    fn observe_owner(
        &mut self,
        owner: SchedulerOwnerSession<'_, u64>,
    ) -> Result<SchedulerOwnerLockObservation, Self::Error> {
        self.observed.push((*owner.session(), owner.epoch()));
        self.observation
    }

    /// Record an explicit release or return the configured unknown release outcome.
    fn release_owner(&mut self, owner: SchedulerOwnerSession<'_, u64>) -> Result<(), Self::Error> {
        self.released.push((*owner.session(), owner.epoch()));
        // preserve a release failure so the controller can retain the handle
        if let Some(error) = self.release_error {
            return Err(error);
        }
        Ok(())
    }
}

struct QuarantinePort {
    observation: Result<SchedulerEffectQuarantineObservation, &'static str>,
    observed: Vec<(u64, OwnerEpoch, Option<OwnerEpoch>)>,
}

impl QuarantinePort {
    /// Construct explicit effect-family evidence for one test step.
    fn new(observation: SchedulerEffectQuarantineObservation) -> Self {
        Self {
            observation: Ok(observation),
            observed: Vec::new(),
        }
    }
}

impl SchedulerEffectQuarantinePort<u64> for QuarantinePort {
    type Error = &'static str;

    /// Record the candidate and previous generation covered by inert evidence.
    fn observe_effect_quarantine(
        &mut self,
        owner: SchedulerOwnerSession<'_, u64>,
        previous_owner_epoch: Option<OwnerEpoch>,
    ) -> Result<SchedulerEffectQuarantineObservation, Self::Error> {
        self.observed
            .push((*owner.session(), owner.epoch(), previous_owner_epoch));
        self.observation
    }
}

#[derive(Default)]
struct StartupClock;

impl CurrentSchedulerStartupClock for StartupClock {
    type Error = &'static str;

    /// Supply a deterministic monotonic value without reading a clock.
    fn monotonic_millis(&mut self) -> Result<u64, Self::Error> {
        Ok(0)
    }
}

#[derive(Default)]
struct UtcClock;

impl crate::current_scheduler_owner_dispatch::CurrentSchedulerRegistrationUtcClock for UtcClock {
    type Error = &'static str;

    /// Supply a deterministic UTC cutoff without reading a clock.
    fn utc_cutoff_millis(
        &mut self,
        _registration: CurrentSchedulerRegistration,
    ) -> Result<i64, Self::Error> {
        Ok(BOUNDARY)
    }
}

#[derive(Default)]
struct OffsetPort;

impl SchedulerOffsetSpanPort for OffsetPort {
    type Error = &'static str;

    /// Cover one requested range without consulting timezone infrastructure.
    fn offset_spans(
        &mut self,
        request: SchedulerOffsetSpanRequest,
    ) -> Result<Vec<SchedulerUtcOffsetSpan>, Self::Error> {
        Ok(vec![SchedulerUtcOffsetSpan {
            start_utc_ms: request.start_utc_ms,
            end_utc_ms: request.end_utc_ms,
            offset_minutes: 0,
        }])
    }
}

#[derive(Default)]
struct Sink {
    registrations: Vec<CurrentSchedulerRegistration>,
}

impl CurrentSchedulerDispatchSink for Sink {
    type Error = &'static str;

    /// Record one sealed invocation without performing its external effect.
    fn dispatch(&mut self, invocation: CurrentSchedulerOwnerInvocation) -> Result<(), Self::Error> {
        self.registrations.push(invocation.registration());
        Ok(())
    }
}

/// Construct a passive web controller without acquiring or preparing scheduler work.
fn passive() -> SchedulerOwnerControl<u64> {
    let mut control = SchedulerOwnerControl::booting();
    control.mark_web_ready().unwrap();
    control
}

/// Acquire one inert session through the same explicit port boundary as production.
fn acquire(control: &mut SchedulerOwnerControl<u64>, lock: &mut LockPort, epoch: u64) {
    assert_eq!(
        control.observe_acquisition(lock).unwrap(),
        SchedulerOwnerAcquisitionOutcome::AwaitingQuarantine {
            epoch: OwnerEpoch::new(epoch),
        }
    );
}

/// Complete explicit quarantine and prepare one active generation.
fn activate(
    control: &mut SchedulerOwnerControl<u64>,
    lock: &mut LockPort,
    quarantine: &mut QuarantinePort,
    epoch: u64,
) {
    assert_eq!(
        control
            .activate_after_quarantine(lock, quarantine, GOOGLE_OFF, BOUNDARY + 120_001)
            .unwrap(),
        SchedulerOwnerActivationOutcome::Activated {
            epoch: OwnerEpoch::new(epoch),
        }
    );
}

/// Passive web readiness never consults ownership, clock, quarantine, or effect ports.
#[test]
fn passive_web_ready_has_no_scheduler_side_effects() {
    let mut control = passive();
    let mut lock = LockPort::new(SchedulerOwnerLockAcquisition::Acquired {
        session: 11,
        epoch: OwnerEpoch::new(1),
    });
    let mut close_calls = 0;

    assert_eq!(control.state(), SchedulerState::WebReadySchedulerPassive);
    assert_eq!(control.active_epoch(), None);
    assert!(matches!(
        control.with_observed_dispatch(
            &mut lock,
            |_| close_calls += 1,
            |_, _| unreachable!("passive dispatch cannot run"),
        ),
        Err(SchedulerOwnerBoundaryError::Inactive(
            SchedulerState::WebReadySchedulerPassive
        ))
    ));
    assert_eq!(
        (lock.try_calls, lock.observed.len(), close_calls),
        (0, 0, 0)
    );
}

/// A failed acquisition leaves passive readiness and all source registration closed.
#[test]
fn not_acquired_stays_passive_without_quarantine() {
    let mut control = passive();
    let mut lock = LockPort::new(SchedulerOwnerLockAcquisition::NotAcquired);

    assert_eq!(
        control.observe_acquisition(&mut lock).unwrap(),
        SchedulerOwnerAcquisitionOutcome::NotAcquired
    );
    assert_eq!(control.state(), SchedulerState::WebReadySchedulerPassive);
    assert_eq!(control.bound_owner_epoch(), None);
    assert_eq!(lock.try_calls, 1);
}

/// Effect-specific pending evidence cannot activate or prepare the scheduler roster.
#[test]
fn pending_quarantine_retains_only_the_observed_session() {
    let mut control = passive();
    let mut lock = LockPort::new(SchedulerOwnerLockAcquisition::Acquired {
        session: 21,
        epoch: OwnerEpoch::new(2),
    });
    let mut quarantine = QuarantinePort::new(SchedulerEffectQuarantineObservation::Pending {
        effect_family: "provider outcome unknown",
    });
    acquire(&mut control, &mut lock, 2);

    assert_eq!(
        control
            .activate_after_quarantine(&mut lock, &mut quarantine, GOOGLE_OFF, BOUNDARY + 120_001,)
            .unwrap(),
        SchedulerOwnerActivationOutcome::QuarantinePending {
            effect_family: "provider outcome unknown",
        }
    );
    assert_eq!(control.state(), SchedulerState::WebReadySchedulerPassive);
    assert_eq!(control.active_epoch(), None);
    assert_eq!(control.bound_owner_epoch(), Some(OwnerEpoch::new(2)));
    assert_eq!(quarantine.observed, [(21, OwnerEpoch::new(2), None)]);
}

/// Activation binds the canonical dispatcher and reobserves before registration.
#[test]
fn active_generation_reobserves_before_canonical_registration() {
    let mut control = passive();
    let mut lock = LockPort::new(SchedulerOwnerLockAcquisition::Acquired {
        session: 31,
        epoch: OwnerEpoch::new(3),
    });
    let mut quarantine = QuarantinePort::new(SchedulerEffectQuarantineObservation::Complete);
    acquire(&mut control, &mut lock, 3);
    activate(&mut control, &mut lock, &mut quarantine, 3);
    let mut startup_clock = StartupClock;
    let mut utc_clock = UtcClock;
    let mut offsets = OffsetPort;
    let mut sink = Sink::default();

    let step = control
        .with_observed_dispatch(
            &mut lock,
            |_| unreachable!("held owner cannot close its generation"),
            |ownership, dispatch| {
                dispatch.advance_registration(
                    ownership,
                    &mut startup_clock,
                    &mut utc_clock,
                    &mut offsets,
                    &mut sink,
                )
            },
        )
        .unwrap()
        .unwrap();
    assert!(matches!(
        step,
        CurrentSchedulerOwnerRegistrationStep::ImmediateDispatched(registration)
            if registration.name == "initialize WSF seed"
    ));
    assert_eq!(sink.registrations[0].name, "initialize WSF seed");
    assert_eq!(lock.observed.len(), 2);
    assert_eq!(control.active_epoch(), Some(OwnerEpoch::new(3)));
}

/// Observed loss closes ownership and its generation gate before old deadlines disappear.
#[test]
fn observed_loss_fails_closed_without_automatic_reacquisition() {
    let mut control = passive();
    let mut lock = LockPort::new(SchedulerOwnerLockAcquisition::Acquired {
        session: 41,
        epoch: OwnerEpoch::new(4),
    });
    let mut quarantine = QuarantinePort::new(SchedulerEffectQuarantineObservation::Complete);
    acquire(&mut control, &mut lock, 4);
    activate(&mut control, &mut lock, &mut quarantine, 4);
    lock.observation = Ok(SchedulerOwnerLockObservation::Lost);
    let mut closed_states = Vec::new();

    assert!(matches!(
        control.with_observed_ownership(
            &mut lock,
            |ownership| closed_states.push(ownership.state()),
            |_| unreachable!("lost owner cannot admit work"),
        ),
        Err(SchedulerOwnerBoundaryError::OwnerLost { epoch })
            if epoch == OwnerEpoch::new(4)
    ));
    assert_eq!(closed_states, [SchedulerState::SchedulerLost]);
    assert_eq!(control.state(), SchedulerState::SchedulerLost);
    assert_eq!(control.bound_owner_epoch(), None);
    assert_eq!(lock.try_calls, 1);
}

/// Planned stop retains its session until bounded drain reaches explicit release.
#[test]
fn planned_stop_requires_new_acquisition_and_quarantine() {
    let mut control = passive();
    let mut lock = LockPort::new(SchedulerOwnerLockAcquisition::Acquired {
        session: 51,
        epoch: OwnerEpoch::new(5),
    });
    let mut quarantine = QuarantinePort::new(SchedulerEffectQuarantineObservation::Complete);
    acquire(&mut control, &mut lock, 5);
    activate(&mut control, &mut lock, &mut quarantine, 5);
    let mut stopped_states = Vec::new();

    control
        .begin_owner_stop(OwnerEpoch::new(5), |ownership| {
            stopped_states.push(ownership.state());
        })
        .unwrap();
    assert_eq!(stopped_states, [SchedulerState::WebReadySchedulerPassive]);
    assert!(lock.released.is_empty());
    assert_eq!(control.bound_owner_epoch(), Some(OwnerEpoch::new(5)));
    assert_eq!(lock.try_calls, 1);

    assert!(control.release_bound_owner(&mut lock).unwrap());
    assert_eq!(lock.released, [(51, OwnerEpoch::new(5))]);
    assert_eq!(control.bound_owner_epoch(), None);

    lock.next = Some(SchedulerOwnerLockAcquisition::Acquired {
        session: 52,
        epoch: OwnerEpoch::new(6),
    });
    acquire(&mut control, &mut lock, 6);
    quarantine.observed.clear();
    activate(&mut control, &mut lock, &mut quarantine, 6);
    assert_eq!(
        quarantine.observed,
        [(52, OwnerEpoch::new(6), Some(OwnerEpoch::new(5)))]
    );
}

/// Unplanned takeover remains lost until a new session completes explicit quarantine.
#[test]
fn lost_takeover_never_uses_lock_availability_as_quarantine() {
    let mut control = passive();
    let mut lock = LockPort::new(SchedulerOwnerLockAcquisition::Acquired {
        session: 61,
        epoch: OwnerEpoch::new(6),
    });
    let mut quarantine = QuarantinePort::new(SchedulerEffectQuarantineObservation::Complete);
    acquire(&mut control, &mut lock, 6);
    activate(&mut control, &mut lock, &mut quarantine, 6);
    let mut close_calls = 0;
    control
        .record_owner_loss(OwnerEpoch::new(6), |_| close_calls += 1)
        .unwrap();

    lock.next = Some(SchedulerOwnerLockAcquisition::Acquired {
        session: 62,
        epoch: OwnerEpoch::new(7),
    });
    acquire(&mut control, &mut lock, 7);
    quarantine.observation = Ok(SchedulerEffectQuarantineObservation::Pending {
        effect_family: "notification transport",
    });
    assert!(matches!(
        control
            .activate_after_quarantine(&mut lock, &mut quarantine, GOOGLE_OFF, BOUNDARY + 120_001,)
            .unwrap(),
        SchedulerOwnerActivationOutcome::QuarantinePending { .. }
    ));
    assert_eq!(control.state(), SchedulerState::SchedulerLost);

    quarantine.observation = Ok(SchedulerEffectQuarantineObservation::Complete);
    activate(&mut control, &mut lock, &mut quarantine, 7);
    assert_eq!(control.active_epoch(), Some(OwnerEpoch::new(7)));
    assert_eq!(close_calls, 1);
}

/// Drain closes admission before deadline removal and retains the session for release.
#[test]
fn drain_orders_generation_close_before_explicit_release() {
    let mut control = passive();
    let mut lock = LockPort::new(SchedulerOwnerLockAcquisition::Acquired {
        session: 71,
        epoch: OwnerEpoch::new(8),
    });
    let mut quarantine = QuarantinePort::new(SchedulerEffectQuarantineObservation::Complete);
    acquire(&mut control, &mut lock, 8);
    activate(&mut control, &mut lock, &mut quarantine, 8);
    let mut drained_states = Vec::new();

    control
        .begin_draining(|ownership| drained_states.push(ownership.state()))
        .unwrap();
    assert_eq!(drained_states, [SchedulerState::Draining]);
    assert_eq!(control.bound_owner_epoch(), Some(OwnerEpoch::new(8)));
    assert!(control.release_bound_owner(&mut lock).unwrap());
    assert_eq!(lock.released, [(71, OwnerEpoch::new(8))]);
    assert_eq!(control.bound_owner_epoch(), None);
}

/// Desired activation without an acquired session never consults quarantine evidence.
#[test]
fn activation_requires_an_observed_acquired_session() {
    let mut control = passive();
    let mut lock = LockPort::new(SchedulerOwnerLockAcquisition::NotAcquired);
    let mut quarantine = QuarantinePort::new(SchedulerEffectQuarantineObservation::Complete);

    assert_eq!(
        control.activate_after_quarantine(
            &mut lock,
            &mut quarantine,
            GOOGLE_OFF,
            BOUNDARY + 120_001,
        ),
        Err(SchedulerOwnerActivationError::NoObservedOwner)
    );
    assert_eq!((lock.try_calls, lock.observed.len()), (0, 0));
    assert!(quarantine.observed.is_empty());
    assert_eq!(control.state(), SchedulerState::WebReadySchedulerPassive);
}

/// Unknown lock status closes the generation instead of admitting on stale authority.
#[test]
fn lock_observation_error_fails_closed_before_generation_close() {
    let mut control = passive();
    let mut lock = LockPort::new(SchedulerOwnerLockAcquisition::Acquired {
        session: 81,
        epoch: OwnerEpoch::new(9),
    });
    let mut quarantine = QuarantinePort::new(SchedulerEffectQuarantineObservation::Complete);
    acquire(&mut control, &mut lock, 9);
    activate(&mut control, &mut lock, &mut quarantine, 9);
    lock.observation = Err("lock session unavailable");
    let mut closed_states = Vec::new();

    assert_eq!(
        control.with_observed_ownership(
            &mut lock,
            |ownership| closed_states.push(ownership.state()),
            |_| unreachable!("unknown lock status cannot admit work"),
        ),
        Err(SchedulerOwnerBoundaryError::Lock(
            "lock session unavailable"
        ))
    );
    assert_eq!(closed_states, [SchedulerState::SchedulerLost]);
    assert_eq!(control.state(), SchedulerState::SchedulerLost);
    assert_eq!(control.bound_owner_epoch(), None);
}
