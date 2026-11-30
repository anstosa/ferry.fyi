//! Record the recurring delivery and owner boundaries without starting any jobs.

use super::*;
use crate::{
    current_scheduler_clock::{SchedulerOffsetSpanRequest, SchedulerUtcOffsetSpan},
    current_scheduler_registrations::{
        CalendarRegistration, DirectSchedulerTask, SchedulerMinute, SchedulerTask,
    },
    ownership::{OwnerEpoch, SchedulerState},
    schedule::TimeZone,
};

const BASE: i64 = 1_767_225_600_000;
const GOOGLE_OFF: GoogleMonitoringRegistrationConfig<'static> =
    GoogleMonitoringRegistrationConfig {
        monitoring_project_id: None,
        workload_identity_provider: None,
        aws_region: None,
    };

#[derive(Default)]
struct OffsetPort {
    calls: usize,
    fail: bool,
    fail_on_call: Option<usize>,
    requests: Vec<SchedulerOffsetSpanRequest>,
}

impl SchedulerOffsetSpanPort for OffsetPort {
    type Error = &'static str;

    // return only the requested UTC interval
    fn offset_spans(
        &mut self,
        request: SchedulerOffsetSpanRequest,
    ) -> Result<Vec<SchedulerUtcOffsetSpan>, Self::Error> {
        self.calls += 1;
        self.requests.push(request);
        // fail at either the broad or precisely injected evidence boundary
        if self.fail || self.fail_on_call == Some(self.calls) {
            return Err("offset provider unavailable");
        }
        Ok(vec![SchedulerUtcOffsetSpan {
            start_utc_ms: request.start_utc_ms,
            end_utc_ms: request.end_utc_ms,
            offset_minutes: 0,
        }])
    }
}

/// Activate a single fixture owner after passive web readiness.
fn active() -> SchedulerOwnership {
    let mut ownership = SchedulerOwnership::booting();
    ownership.mark_web_ready().unwrap();
    ownership.activate(OwnerEpoch::new(1)).unwrap();
    ownership
}

/// Use one distinguishable registration of the current recurring shape.
fn sample(name: &'static str, second: u8) -> CurrentSchedulerRegistration {
    CurrentSchedulerRegistration {
        name,
        task: SchedulerTask::Direct(DirectSchedulerTask::AdExposureCleanup),
        timing: RegistrationTiming::Scheduled(CalendarRegistration {
            hour: None,
            minute: SchedulerMinute::Any,
            second,
            time_zone: TimeZone::ServerLocal,
        }),
    }
}

/// Only the active scheduler can prepare recurring work; one-shot records never enter the heap.
#[test]
fn production_registrations_only_prepare_owner_recurrences() {
    let mut ownership = SchedulerOwnership::booting();
    let mut port = OffsetPort::default();
    ownership.mark_web_ready().unwrap();
    assert!(matches!(
        CurrentSchedulerQueue::prepare(&ownership, GOOGLE_OFF, BASE, BASE + 100_000, &mut port),
        Err(CurrentSchedulerQueueError::Ownership(
            AdmissionError::Closed(SchedulerState::WebReadySchedulerPassive)
        ))
    ));
    assert_eq!(port.calls, 0);
    ownership.activate(OwnerEpoch::new(1)).unwrap();
    let end = BASE + 86_400_001;
    let queue =
        CurrentSchedulerQueue::prepare(&ownership, GOOGLE_OFF, BASE, end, &mut port).unwrap();
    let expected: Vec<_> =
        current_scheduler_registrations(SchedulerProcessRole::SchedulerOwner, GOOGLE_OFF)
            .into_iter()
            .filter(|record| matches!(record.timing, RegistrationTiming::Scheduled(_)))
            .collect();
    assert_eq!(queue.registrations, expected);
    assert_eq!(queue.deadlines.len(), expected.len());
    assert_eq!(queue.horizon_end_utc_ms(), end);
    assert_eq!(port.calls, expected.len());
}

/// Match actual node-schedule late wakeup, LIFO ties, and pre-dispatch recurrence.
#[test]
fn node_schedule_differential_trace() {
    let owner = active();
    let mut port = OffsetPort::default();
    let mut queue = CurrentSchedulerQueue::prepare_registrations(
        owner.admit().unwrap(),
        vec![sample("A", 0), sample("B", 0), sample("C", 30)],
        BASE,
        BASE + 30_001,
        &mut port,
    )
    .unwrap();
    let mut trace = Vec::new();
    // stop at the first not-yet-due event instead of pulling future work forward
    while let Some(due) = queue.pop_due(&owner, BASE + 125_000, &mut port).unwrap() {
        let date = due.fire_utc_ms() - BASE;
        let record = due.into_registration(&owner).unwrap();
        // grow only when the next Node-visible deadline crosses the current proof window
        match (record.name, date) {
            ("C", 30_000) => queue
                .extend_horizon(&owner, BASE + 60_001, &mut port)
                .unwrap(),
            ("A", 60_000) => queue
                .extend_horizon(&owner, BASE + 90_001, &mut port)
                .unwrap(),
            ("C", 90_000) => queue
                .extend_horizon(&owner, BASE + 120_001, &mut port)
                .unwrap(),
            ("B", 120_000) => queue
                .extend_horizon(&owner, BASE + 150_001, &mut port)
                .unwrap(),
            _ => {}
        }
        let next = queue.next_deadline(&owner).unwrap().unwrap() - BASE;
        trace.push((record.name, date, next));
    }
    assert_eq!(
        trace,
        [
            ("C", 30_000, 60_000),
            ("B", 60_000, 60_000),
            ("A", 60_000, 90_000),
            ("C", 90_000, 120_000),
            ("A", 120_000, 120_000),
            ("B", 120_000, 150_000),
        ]
    );
    let next = queue.next_deadline(&owner).unwrap().unwrap() - BASE;
    assert_eq!(next, 150_000);
    // expose only deterministic evidence for the isolated Node differential checker
    if std::env::var_os("CURRENT_SCHEDULER_QUEUE_EMIT_ORACLE").is_some() {
        println!("current scheduler queue oracle begin");
        println!("BASE,{BASE}");
        // compare both delivered dates and the next deadline visible during dispatch
        for (name, date, next) in trace {
            println!("{name},{date},{next}");
        }
        println!("NEXT,{next}");
        println!("current scheduler queue oracle end");
    }
}

/// Preserve exact-boundary dates and pending successors across subsecond window growth.
#[test]
fn exclusive_boundary_and_subsecond_growth_keep_the_next_occurrence() {
    let owner = active();
    let mut port = OffsetPort::default();
    let mut queue = CurrentSchedulerQueue::prepare_registrations(
        owner.admit().unwrap(),
        vec![sample("A", 30)],
        BASE + 20_000,
        BASE + 30_000,
        &mut port,
    )
    .unwrap();
    assert_eq!(queue.next_deadline(&owner), Ok(None));
    assert_eq!(port.calls, 1);

    queue
        .extend_horizon(&owner, BASE + 30_001, &mut port)
        .unwrap();
    assert_eq!(queue.next_deadline(&owner), Ok(Some(BASE + 30_000)));
    assert_eq!(port.calls, 2);
    let due = queue
        .pop_due(&owner, BASE + 30_000, &mut port)
        .unwrap()
        .unwrap();
    assert_eq!(due.fire_utc_ms(), BASE + 30_000);
    assert_eq!(due.into_registration(&owner).unwrap().name, "A");
    assert_eq!(queue.next_deadline(&owner), Ok(None));

    queue
        .extend_horizon(&owner, BASE + 30_500, &mut port)
        .unwrap();
    assert_eq!(queue.horizon_end_utc_ms(), BASE + 30_500);
    assert_eq!(queue.next_deadline(&owner), Ok(None));
    assert_eq!(port.calls, 2);

    queue
        .extend_horizon(&owner, BASE + 90_001, &mut port)
        .unwrap();
    assert_eq!(queue.next_deadline(&owner), Ok(Some(BASE + 90_000)));
    assert_eq!(port.calls, 3);
    assert_eq!(
        port.requests[1],
        SchedulerOffsetSpanRequest {
            time_zone: TimeZone::ServerLocal,
            start_utc_ms: BASE + 30_000,
            end_utc_ms: BASE + 30_001,
        }
    );
    assert_eq!(
        port.requests[2],
        SchedulerOffsetSpanRequest {
            time_zone: TimeZone::ServerLocal,
            start_utc_ms: BASE + 30_500,
            end_utc_ms: BASE + 90_001,
        }
    );
}

/// A failed multi-registration extension is atomic and retains original tie sequence.
#[test]
fn failed_extension_does_not_partially_publish_deadlines_or_order() {
    let owner = active();
    let mut port = OffsetPort::default();
    let mut queue = CurrentSchedulerQueue::prepare_registrations(
        owner.admit().unwrap(),
        vec![sample("A", 0), sample("B", 0), sample("C", 30)],
        BASE,
        BASE + 10_000,
        &mut port,
    )
    .unwrap();
    assert_eq!(port.calls, 3);
    port.fail_on_call = Some(5);
    assert!(matches!(
        queue.extend_horizon(&owner, BASE + 60_001, &mut port),
        Err(CurrentSchedulerQueueError::Clock {
            registration: "B",
            error: CurrentSchedulerClockError::OffsetSpanPort("offset provider unavailable"),
        })
    ));
    assert_eq!(queue.horizon_end_utc_ms(), BASE + 10_000);
    assert_eq!(queue.next_deadline(&owner), Ok(None));

    port.fail_on_call = None;
    queue
        .extend_horizon(&owner, BASE + 60_001, &mut port)
        .unwrap();
    let mut observed = Vec::new();
    // drain the retried window to observe original registration and successor ordering
    while let Some(due) = queue.pop_due(&owner, BASE + 60_000, &mut port).unwrap() {
        let fire_utc_ms = due.fire_utc_ms();
        let registration = due.into_registration(&owner).unwrap();
        observed.push((registration.name, fire_utc_ms - BASE));
    }
    assert_eq!(observed, [("C", 30_000), ("B", 60_000), ("A", 60_000)]);
}

/// Already certified registrations need no additional timezone evidence on extension.
#[test]
fn extension_skips_certified_registrations() {
    let owner = active();
    let mut port = OffsetPort::default();
    let mut queue = CurrentSchedulerQueue::prepare_registrations(
        owner.admit().unwrap(),
        vec![sample("A", 30)],
        BASE,
        BASE + 31_000,
        &mut port,
    )
    .unwrap();
    assert_eq!(queue.next_deadline(&owner), Ok(Some(BASE + 30_000)));
    assert_eq!(port.calls, 1);
    queue
        .extend_horizon(&owner, JAVASCRIPT_DATE_LIMIT_MS, &mut port)
        .unwrap();
    assert_eq!(queue.horizon_end_utc_ms(), JAVASCRIPT_DATE_LIMIT_MS);
    assert_eq!(queue.next_deadline(&owner), Ok(Some(BASE + 30_000)));
    assert_eq!(port.calls, 1);
    assert!(matches!(
        queue.extend_horizon(&owner, JAVASCRIPT_DATE_LIMIT_MS + 1, &mut port),
        Err(CurrentSchedulerQueueError::InvalidHorizonExtension)
    ));
    assert_eq!(port.calls, 1);
    assert_eq!(queue.horizon_end_utc_ms(), JAVASCRIPT_DATE_LIMIT_MS);
}

/// Euclidean rounding retains a negative whole-second boundary exactly once.
#[test]
fn negative_fractional_extension_includes_its_exact_boundary() {
    let owner = active();
    let mut port = OffsetPort::default();
    let mut queue = CurrentSchedulerQueue::prepare_registrations(
        owner.admit().unwrap(),
        vec![sample("negative", 59)],
        -2_500,
        -1_000,
        &mut port,
    )
    .unwrap();
    assert_eq!(queue.next_deadline(&owner), Ok(None));
    queue.extend_horizon(&owner, -999, &mut port).unwrap();
    assert_eq!(queue.next_deadline(&owner), Ok(Some(-1_000)));
    assert_eq!(
        port.requests[1],
        SchedulerOffsetSpanRequest {
            time_zone: TimeZone::ServerLocal,
            start_utc_ms: -1_000,
            end_utc_ms: -999,
        }
    );
    let due = queue.pop_due(&owner, -999, &mut port).unwrap().unwrap();
    assert_eq!(due.fire_utc_ms(), -1_000);
    assert_eq!(due.into_registration(&owner).unwrap().name, "negative");
    assert_eq!(queue.next_deadline(&owner), Ok(None));
}

/// Invalid windows and stale owners fail before consulting timezone evidence.
#[test]
fn invalid_or_stale_extension_cannot_change_queue_evidence() {
    let mut owner = active();
    let mut port = OffsetPort::default();
    let mut queue = CurrentSchedulerQueue::prepare_registrations(
        owner.admit().unwrap(),
        vec![sample("A", 30)],
        BASE,
        BASE + 31_000,
        &mut port,
    )
    .unwrap();
    let calls = port.calls;
    assert!(matches!(
        queue.extend_horizon(&owner, BASE + 31_000, &mut port),
        Err(CurrentSchedulerQueueError::InvalidHorizonExtension)
    ));
    assert_eq!(port.calls, calls);
    assert_eq!(queue.horizon_end_utc_ms(), BASE + 31_000);
    assert!(matches!(
        queue.extend_horizon(&owner, JAVASCRIPT_DATE_LIMIT_MS + 1, &mut port),
        Err(CurrentSchedulerQueueError::InvalidHorizonExtension)
    ));
    assert_eq!(port.calls, calls);
    assert_eq!(queue.horizon_end_utc_ms(), BASE + 31_000);

    owner.lose_owner(OwnerEpoch::new(1)).unwrap();
    assert!(matches!(
        queue.extend_horizon(&owner, BASE + 90_001, &mut port),
        Err(CurrentSchedulerQueueError::Ownership(
            AdmissionError::Closed(SchedulerState::SchedulerLost)
        ))
    ));
    assert_eq!(port.calls, calls);
    assert_eq!(queue.horizon_end_utc_ms(), BASE + 31_000);
    owner
        .finish_takeover_quarantine(OwnerEpoch::new(1))
        .unwrap();
    owner.activate(OwnerEpoch::new(2)).unwrap();
    assert_eq!(
        queue.extend_horizon(&owner, BASE + 90_001, &mut port),
        Err(CurrentSchedulerQueueError::Ownership(
            AdmissionError::EpochMismatch {
                active: OwnerEpoch::new(2),
                ticket: OwnerEpoch::new(1),
            }
        ))
    );
    assert_eq!(port.calls, calls);
    assert_eq!(queue.horizon_end_utc_ms(), BASE + 31_000);
}

/// A short window never drops its last valid fire date or projects one at its exclusive end.
#[test]
fn final_second_delivers_without_rearmer_and_preserves_the_horizon() {
    let owner = active();
    let mut port = OffsetPort::default();
    let mut queue = CurrentSchedulerQueue::prepare_registrations(
        owner.admit().unwrap(),
        vec![sample("A", 30), sample("excluded", 31)],
        BASE + 20_000,
        BASE + 31_000,
        &mut port,
    )
    .unwrap();
    assert_eq!(queue.next_deadline(&owner), Ok(Some(BASE + 30_000)));
    assert!(
        queue
            .pop_due(&owner, BASE + 29_999, &mut port)
            .unwrap()
            .is_none()
    );
    assert_eq!(port.calls, 2);
    let final_due = queue
        .pop_due(&owner, BASE + 45_000, &mut port)
        .unwrap()
        .unwrap();
    assert_eq!(final_due.fire_utc_ms(), BASE + 30_000);
    assert_eq!(final_due.into_registration(&owner).unwrap().name, "A");
    assert_eq!(queue.next_deadline(&owner), Ok(None));
    assert_eq!(queue.horizon_end_utc_ms(), BASE + 31_000);
    assert_eq!(port.calls, 2);
}

/// A failed rearm must leave the old occurrence available once valid evidence returns.
#[test]
fn invalid_timezone_evidence_does_not_mutate_the_queue() {
    let owner = active();
    let mut port = OffsetPort::default();
    let mut queue = CurrentSchedulerQueue::prepare_registrations(
        owner.admit().unwrap(),
        vec![sample("A", 30)],
        BASE,
        BASE + 180_000,
        &mut port,
    )
    .unwrap();
    port.fail = true;
    assert!(matches!(
        queue.pop_due(&owner, BASE + 30_000, &mut port),
        Err(CurrentSchedulerQueueError::Clock {
            registration: "A",
            error: CurrentSchedulerClockError::OffsetSpanPort("offset provider unavailable"),
        })
    ));
    assert_eq!(queue.next_deadline(&owner), Ok(Some(BASE + 30_000)));
    assert_eq!(queue.sequence, 1);
    port.fail = false;
    assert_eq!(
        queue
            .pop_due(&owner, BASE + 30_000, &mut port)
            .unwrap()
            .unwrap()
            .fire_utc_ms(),
        BASE + 30_000,
    );
    assert_eq!(queue.next_deadline(&owner), Ok(Some(BASE + 90_000)));
}

/// Owner loss blocks both heap access and use of already dequeued work after takeover.
#[test]
fn lost_owner_cannot_release_queued_or_already_popped_work() {
    let mut owner = active();
    let mut port = OffsetPort::default();
    let mut queue = CurrentSchedulerQueue::prepare_registrations(
        owner.admit().unwrap(),
        vec![sample("A", 30)],
        BASE,
        BASE + 180_000,
        &mut port,
    )
    .unwrap();
    let popped = queue
        .pop_due(&owner, BASE + 30_000, &mut port)
        .unwrap()
        .unwrap();
    let prior_calls = port.calls;
    owner.lose_owner(OwnerEpoch::new(1)).unwrap();
    assert!(matches!(
        queue.pop_due(&owner, BASE + 90_000, &mut port),
        Err(CurrentSchedulerQueueError::Ownership(
            AdmissionError::Closed(SchedulerState::SchedulerLost)
        ))
    ));
    assert_eq!(port.calls, prior_calls);
    owner
        .finish_takeover_quarantine(OwnerEpoch::new(1))
        .unwrap();
    owner.activate(OwnerEpoch::new(2)).unwrap();
    let mismatch = AdmissionError::EpochMismatch {
        active: OwnerEpoch::new(2),
        ticket: OwnerEpoch::new(1),
    };
    assert_eq!(queue.next_deadline(&owner), Err(mismatch));
    assert_eq!(popped.into_registration(&owner), Err(mismatch));
    assert_eq!(port.calls, prior_calls);
}
