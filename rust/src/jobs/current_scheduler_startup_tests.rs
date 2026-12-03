//! Verify owner-only one-shot startup sequencing without timers or effects.

use super::*;
use crate::{
    current_scheduler_registrations::{GoogleMonitoringRegistrationConfig, SchedulerTask},
    ownership::{OwnerEpoch, SchedulerState},
};
use alloc::{collections::VecDeque, vec, vec::Vec};

const GOOGLE_OFF: GoogleMonitoringRegistrationConfig<'static> =
    GoogleMonitoringRegistrationConfig {
        monitoring_project_id: None,
        workload_identity_provider: None,
        aws_region: None,
    };

struct Clock {
    calls: usize,
    samples: VecDeque<Result<u64, &'static str>>,
}

impl Clock {
    /// Build one deterministic elapsed-time source with no ambient clock access.
    fn new(samples: impl IntoIterator<Item = Result<u64, &'static str>>) -> Self {
        Self {
            calls: 0,
            samples: samples.into_iter().collect(),
        }
    }
}

impl CurrentSchedulerStartupClock for Clock {
    type Error = &'static str;

    /// Return only the next explicit fixture sample.
    fn monotonic_millis(&mut self) -> Result<u64, Self::Error> {
        self.calls += 1;
        self.samples
            .pop_front()
            .expect("fixture supplies every requested clock sample")
    }
}

/// Construct one scheduler owner through the public lifecycle transitions.
fn active(epoch: u64) -> SchedulerOwnership {
    let mut ownership = SchedulerOwnership::booting();
    ownership.mark_web_ready().unwrap();
    ownership.activate(OwnerEpoch::new(epoch)).unwrap();
    ownership
}

/// Consume one immediate handoff under the same owner and return its observable metadata.
fn immediate(
    registration: CurrentSchedulerStartupRegistration,
    ownership: &SchedulerOwnership,
) -> (
    &'static str,
    SchedulerTask,
    CurrentSchedulerStartupExecution,
) {
    let CurrentSchedulerStartupRegistration::Immediate(handoff) = registration else {
        panic!("expected immediate startup handoff");
    };
    let dispatch = handoff.into_dispatch(ownership).unwrap();
    (
        dispatch.registration().name,
        dispatch.registration().task,
        dispatch.execution(),
    )
}

/// Advance every canonical one-shot record and preserve its observable registration order.
#[test]
fn active_owner_registers_exact_one_shot_source_order() {
    let ownership = active(4);
    let mut startup = CurrentSchedulerStartup::prepare(&ownership, GOOGLE_OFF).unwrap();
    let mut clock = Clock::new([Ok(1_000), Ok(1_000), Ok(1_000), Ok(1_001)]);
    let mut observed = Vec::new();

    // consume the finite startup-registration pass without executing any task
    while let Some(registration) = startup.advance(&ownership, &mut clock).unwrap() {
        match registration {
            CurrentSchedulerStartupRegistration::Immediate(handoff) => {
                let dispatch = handoff.into_dispatch(&ownership).unwrap();
                observed.push((dispatch.registration().name, dispatch.execution(), None));
            }
            CurrentSchedulerStartupRegistration::DeferredArmed(arming) => {
                observed.push((
                    arming.registration().name,
                    match arming.registration().task {
                        SchedulerTask::Direct(_) => {
                            CurrentSchedulerStartupExecution::UntrackedDeferredCallback
                        }
                        SchedulerTask::OwnerOperation(_) => {
                            CurrentSchedulerStartupExecution::TrackedBackground
                        }
                    },
                    Some((
                        arming.armed_at_ms(),
                        arming.due_at_ms(),
                        arming.sequence(),
                        arming.timer_tracked(),
                        arming.timer_unref(),
                    )),
                ));
            }
        }
    }

    assert!(startup.registration_complete());
    assert_eq!(clock.calls, 4);
    assert_eq!(
        observed,
        vec![
            (
                "initialize WSF seed",
                CurrentSchedulerStartupExecution::Synchronous,
                None,
            ),
            (
                "automatic leaderboard cleanup",
                CurrentSchedulerStartupExecution::UntrackedDeferredCallback,
                Some((1_000, 61_000, 1, true, true)),
            ),
            (
                "warm scheduler caches",
                CurrentSchedulerStartupExecution::TrackedBackground,
                None,
            ),
            (
                "fare catalog cache",
                CurrentSchedulerStartupExecution::TrackedBackground,
                Some((1_000, 61_000, 2, true, true)),
            ),
            (
                "demand events",
                CurrentSchedulerStartupExecution::TrackedBackground,
                Some((1_000, 61_000, 3, true, true)),
            ),
            (
                "camera line detection",
                CurrentSchedulerStartupExecution::TrackedBackground,
                Some((1_001, 61_001, 4, true, true)),
            ),
        ]
    );
}

/// Deferred callbacks wait for registration completion, then preserve timer FIFO ties.
#[test]
fn deferred_callbacks_wait_and_fire_once_in_deadline_fifo_order() {
    let ownership = active(8);
    let mut startup = CurrentSchedulerStartup::prepare(&ownership, GOOGLE_OFF).unwrap();
    let mut clock = Clock::new([Ok(2_000); 4]);

    let seed = startup.advance(&ownership, &mut clock).unwrap().unwrap();
    assert_eq!(immediate(seed, &ownership).0, "initialize WSF seed");
    let cleanup = startup.advance(&ownership, &mut clock).unwrap().unwrap();
    assert!(matches!(
        cleanup,
        CurrentSchedulerStartupRegistration::DeferredArmed(_)
    ));
    assert!(matches!(
        startup.pop_due(&ownership, u64::MAX),
        Err(CurrentSchedulerStartupError::RegistrationIncomplete)
    ));

    // finish registration before any due timer can escape
    while startup.advance(&ownership, &mut clock).unwrap().is_some() {}
    assert!(startup.pop_due(&ownership, 61_999).unwrap().is_none());

    let mut names = Vec::new();
    // drain all four equal deadlines exactly once in source FIFO order
    while let Some(handoff) = startup.pop_due(&ownership, 62_000).unwrap() {
        let dispatch = handoff.into_dispatch(&ownership).unwrap();
        names.push((dispatch.registration().name, dispatch.execution()));
    }
    assert_eq!(
        names,
        vec![
            (
                "automatic leaderboard cleanup",
                CurrentSchedulerStartupExecution::UntrackedDeferredCallback,
            ),
            (
                "fare catalog cache",
                CurrentSchedulerStartupExecution::TrackedBackground,
            ),
            (
                "demand events",
                CurrentSchedulerStartupExecution::TrackedBackground,
            ),
            (
                "camera line detection",
                CurrentSchedulerStartupExecution::TrackedBackground,
            ),
        ]
    );
    assert!(startup.pop_due(&ownership, u64::MAX).unwrap().is_none());
}

/// Passive, booting, lost, draining, and stale owners cannot start or inspect work.
#[test]
fn every_nonactive_or_replaced_owner_fails_before_clock_or_dispatch() {
    let booting = SchedulerOwnership::booting();
    assert!(matches!(
        CurrentSchedulerStartup::prepare(&booting, GOOGLE_OFF),
        Err(CurrentSchedulerStartupPrepareError::Ownership(
            AdmissionError::Closed(SchedulerState::Booting)
        ))
    ));

    let mut passive = SchedulerOwnership::booting();
    passive.mark_web_ready().unwrap();
    assert!(matches!(
        CurrentSchedulerStartup::prepare(&passive, GOOGLE_OFF),
        Err(CurrentSchedulerStartupPrepareError::Ownership(
            AdmissionError::Closed(SchedulerState::WebReadySchedulerPassive)
        ))
    ));

    let mut ownership = active(10);
    let mut startup = CurrentSchedulerStartup::prepare(&ownership, GOOGLE_OFF).unwrap();
    let mut clock = Clock::new([Ok(0); 4]);
    let seed = startup.advance(&ownership, &mut clock).unwrap().unwrap();
    ownership.lose_owner(OwnerEpoch::new(10)).unwrap();
    assert!(matches!(
        startup.advance(&ownership, &mut clock),
        Err(CurrentSchedulerStartupError::Ownership(
            AdmissionError::Closed(SchedulerState::SchedulerLost)
        ))
    ));
    assert_eq!(clock.calls, 0);
    let CurrentSchedulerStartupRegistration::Immediate(handoff) = seed else {
        panic!("seed is immediate");
    };
    assert_eq!(
        handoff.into_dispatch(&ownership),
        Err(AdmissionError::Closed(SchedulerState::SchedulerLost))
    );

    ownership
        .finish_takeover_quarantine(OwnerEpoch::new(10))
        .unwrap();
    ownership.activate(OwnerEpoch::new(11)).unwrap();
    let stale = AdmissionError::EpochMismatch {
        active: OwnerEpoch::new(11),
        ticket: OwnerEpoch::new(10),
    };
    assert_eq!(
        startup.advance(&ownership, &mut clock),
        Err(CurrentSchedulerStartupError::Ownership(stale))
    );
    assert_eq!(
        startup.pop_due(&ownership, u64::MAX),
        Err(CurrentSchedulerStartupError::Ownership(stale))
    );
    assert_eq!(clock.calls, 0);

    let mut draining = active(20);
    draining.begin_draining(Some(OwnerEpoch::new(20))).unwrap();
    assert!(matches!(
        CurrentSchedulerStartup::prepare(&draining, GOOGLE_OFF),
        Err(CurrentSchedulerStartupPrepareError::Ownership(
            AdmissionError::Closed(SchedulerState::Draining)
        ))
    ));
}

/// A timer removed from the queue still requires the original owner at the effect boundary.
#[test]
fn popped_deferred_handoff_rechecks_the_exact_owner_epoch() {
    let mut ownership = active(25);
    let mut startup = CurrentSchedulerStartup::prepare(&ownership, GOOGLE_OFF).unwrap();
    let mut clock = Clock::new([Ok(0); 4]);

    // finish registration while validating immediate effects under the admitting owner
    while let Some(registration) = startup.advance(&ownership, &mut clock).unwrap() {
        if let CurrentSchedulerStartupRegistration::Immediate(handoff) = registration {
            handoff.into_dispatch(&ownership).unwrap();
        }
    }
    let deferred = startup.pop_due(&ownership, 60_000).unwrap().unwrap();
    ownership.lose_owner(OwnerEpoch::new(25)).unwrap();
    assert_eq!(
        deferred.into_dispatch(&ownership),
        Err(AdmissionError::Closed(SchedulerState::SchedulerLost))
    );

    ownership
        .finish_takeover_quarantine(OwnerEpoch::new(25))
        .unwrap();
    ownership.activate(OwnerEpoch::new(26)).unwrap();
    assert_eq!(
        startup.pop_due(&ownership, u64::MAX),
        Err(CurrentSchedulerStartupError::Ownership(
            AdmissionError::EpochMismatch {
                active: OwnerEpoch::new(26),
                ticket: OwnerEpoch::new(25),
            }
        ))
    );
}

/// Clock faults leave the current deferred record unarmed for one explicit caller retry.
#[test]
fn deferred_clock_failures_do_not_publish_or_skip_a_registration() {
    let ownership = active(30);
    let mut startup = CurrentSchedulerStartup::prepare(&ownership, GOOGLE_OFF).unwrap();
    let mut clock = Clock::new([
        Err("clock unavailable"),
        Ok(u64::MAX - 59_999),
        Ok(10),
        Ok(9),
        Ok(11),
        Ok(11),
        Ok(11),
    ]);
    let seed = startup.advance(&ownership, &mut clock).unwrap().unwrap();
    assert_eq!(immediate(seed, &ownership).0, "initialize WSF seed");

    assert_eq!(
        startup.advance(&ownership, &mut clock),
        Err(CurrentSchedulerStartupError::Clock("clock unavailable"))
    );
    assert_eq!(
        startup.advance(&ownership, &mut clock),
        Err(CurrentSchedulerStartupError::DeadlineOverflow)
    );
    let cleanup = startup.advance(&ownership, &mut clock).unwrap().unwrap();
    let CurrentSchedulerStartupRegistration::DeferredArmed(cleanup) = cleanup else {
        panic!("cleanup is deferred");
    };
    assert_eq!(cleanup.registration().name, "automatic leaderboard cleanup");
    assert_eq!((cleanup.armed_at_ms(), cleanup.sequence()), (10, 1));

    let warm = startup.advance(&ownership, &mut clock).unwrap().unwrap();
    assert_eq!(immediate(warm, &ownership).0, "warm scheduler caches");
    assert_eq!(
        startup.advance(&ownership, &mut clock),
        Err(CurrentSchedulerStartupError::ClockRegressed {
            previous: 10,
            observed: 9,
        })
    );
    let fare = startup.advance(&ownership, &mut clock).unwrap().unwrap();
    let CurrentSchedulerStartupRegistration::DeferredArmed(fare) = fare else {
        panic!("fare catalog is deferred");
    };
    assert_eq!(fare.registration().name, "fare catalog cache");
    assert_eq!((fare.armed_at_ms(), fare.sequence()), (11, 2));

    let demand = startup.advance(&ownership, &mut clock).unwrap().unwrap();
    let CurrentSchedulerStartupRegistration::DeferredArmed(demand) = demand else {
        panic!("demand events are deferred");
    };
    let camera = startup.advance(&ownership, &mut clock).unwrap().unwrap();
    let CurrentSchedulerStartupRegistration::DeferredArmed(camera) = camera else {
        panic!("camera detection is deferred");
    };
    assert!(startup.advance(&ownership, &mut clock).unwrap().is_none());
    assert_eq!(clock.calls, 7);
    assert_eq!(
        [
            cleanup.sequence(),
            fare.sequence(),
            demand.sequence(),
            camera.sequence(),
        ],
        [1, 2, 3, 4]
    );
}

/// Optional Google recurring schedules never alter the active one-shot plan.
#[test]
fn google_configuration_does_not_change_one_shot_startup() {
    let ownership = active(40);
    let configured = GoogleMonitoringRegistrationConfig {
        monitoring_project_id: Some("project"),
        workload_identity_provider: Some("provider"),
        aws_region: Some("region"),
    };
    let mut absent = CurrentSchedulerStartup::prepare(&ownership, GOOGLE_OFF).unwrap();
    let mut enabled = CurrentSchedulerStartup::prepare(&ownership, configured).unwrap();
    let mut absent_clock = Clock::new([Ok(100); 4]);
    let mut enabled_clock = Clock::new([Ok(100); 4]);
    let mut absent_names = Vec::new();
    let mut enabled_names = Vec::new();

    // compare every emitted one-shot registration while consuming immediate tickets
    loop {
        let left = absent.advance(&ownership, &mut absent_clock).unwrap();
        let right = enabled.advance(&ownership, &mut enabled_clock).unwrap();
        match (left, right) {
            (None, None) => break,
            (
                Some(CurrentSchedulerStartupRegistration::Immediate(left)),
                Some(CurrentSchedulerStartupRegistration::Immediate(right)),
            ) => {
                absent_names.push(left.into_dispatch(&ownership).unwrap().registration().name);
                enabled_names.push(right.into_dispatch(&ownership).unwrap().registration().name);
            }
            (
                Some(CurrentSchedulerStartupRegistration::DeferredArmed(left)),
                Some(CurrentSchedulerStartupRegistration::DeferredArmed(right)),
            ) => {
                absent_names.push(left.registration().name);
                enabled_names.push(right.registration().name);
            }
            _ => panic!("Google configuration changed one-shot registration shape"),
        }
    }
    assert_eq!(absent_names, enabled_names);
    assert_eq!(absent_clock.calls, 4);
    assert_eq!(enabled_clock.calls, 4);
    assert!(absent_names.contains(&"warm scheduler caches"));
    assert!(!absent_names.contains(&"warm web caches"));
}
