use super::*;
use crate::jobs::{
    current_scheduler_clock::{SchedulerOffsetSpanRequest, SchedulerUtcOffsetSpan},
    current_scheduler_registrations::{
        GoogleMonitoringRegistrationConfig, SchedulerProcessRole, current_scheduler_registrations,
    },
    ownership::OwnerEpoch,
};

const UTC: i64 = 1_767_240_300_000;
const GOOGLE_OFF: GoogleMonitoringRegistrationConfig<'static> =
    GoogleMonitoringRegistrationConfig {
        monitoring_project_id: None,
        workload_identity_provider: None,
        aws_region: None,
    };

#[derive(Default)]
struct Clock {
    startup_calls: usize,
    utc_calls: usize,
    offset_calls: usize,
}
impl CurrentSchedulerStartupClock for Clock {
    type Error = Infallible;
    /// supply the independent inert monotonic clock
    fn monotonic_millis(&mut self) -> Result<u64, Self::Error> {
        self.startup_calls += 1;
        Ok(10)
    }
}
impl CurrentSchedulerRegistrationUtcClock for Clock {
    type Error = Infallible;
    /// supply the independent registration wall clock
    fn utc_cutoff_millis(&mut self, _: CurrentSchedulerRegistration) -> Result<i64, Self::Error> {
        self.utc_calls += 1;
        Ok(UTC)
    }
}
impl SchedulerOffsetSpanPort for Clock {
    type Error = Infallible;
    /// supply one source fixture coverage span without host timezone state
    fn offset_spans(
        &mut self,
        request: SchedulerOffsetSpanRequest,
    ) -> Result<Vec<SchedulerUtcOffsetSpan>, Self::Error> {
        self.offset_calls += 1;
        Ok(vec![SchedulerUtcOffsetSpan {
            start_utc_ms: request.start_utc_ms,
            end_utc_ms: request.end_utc_ms,
            offset_minutes: 0,
        }])
    }
}

#[derive(Default)]
struct Submission {
    calls: Vec<(&'static str, &'static str)>,
}
impl CurrentSchedulerJobSubmission for Submission {
    type Error = Infallible;
    /// record the sealed synchronous source registration
    fn run_synchronous(&mut self, work: CurrentSchedulerDirectWork) -> Result<(), Self::Error> {
        self.calls
            .push(("synchronous", work.metadata().registration().name));
        Ok(())
    }
    /// record the sealed tracked source registration
    fn submit_tracked(&mut self, work: CurrentSchedulerTrackedWork) -> Result<(), Self::Error> {
        self.calls
            .push(("tracked", work.metadata().registration().name));
        Ok(())
    }
    /// record the distinct untracked deferred source registration
    fn submit_untracked_deferred(
        &mut self,
        work: CurrentSchedulerDirectWork,
    ) -> Result<(), Self::Error> {
        self.calls
            .push(("untracked", work.metadata().registration().name));
        Ok(())
    }
}

/// exercise the real source dispatch and job sink through the active drive coordinator
#[test]
fn active_drive_walks_source_registration_and_due_events_without_replay() {
    let epoch = OwnerEpoch::new(9);
    let mut owner = SchedulerOwnership::booting();
    owner.mark_web_ready().unwrap();
    owner.activate(epoch).unwrap();
    let mut dispatch =
        CurrentSchedulerOwnerDispatch::prepare(&owner, GOOGLE_OFF, UTC + 86_400_001).unwrap();
    let mut startup = Clock::default();
    let mut utc = Clock::default();
    let mut offsets = Clock::default();
    let mut submission = Submission::default();
    let mut drive =
        |owner: &SchedulerOwnership, dispatch: &mut CurrentSchedulerOwnerDispatch, event| {
            drive_current_scheduler_step(
                owner,
                dispatch,
                CurrentSchedulerDriveClocks {
                    startup: &mut startup,
                    utc: &mut utc,
                    offsets: &mut offsets,
                },
                &mut submission,
                event,
            )
        };
    assert!(matches!(
        drive(
            &owner,
            &mut dispatch,
            CurrentSchedulerDriveEvent::DueDeferred {
                now_monotonic_ms: u64::MAX
            }
        ),
        Err(CurrentSchedulerDriveError::Deferred(
            CurrentSchedulerOwnerDueError::RegistrationIncomplete
        ))
    ));
    let mut committed = Vec::new();
    let mut armed = 0;
    // one fresh source step per registration before any due callback is eligible
    loop {
        let step = drive(
            &owner,
            &mut dispatch,
            CurrentSchedulerDriveEvent::RegisterNext,
        )
        .unwrap();
        match step {
            CurrentSchedulerDriveStep::Registration(
                CurrentSchedulerOwnerRegistrationStep::Complete,
            ) => break,
            CurrentSchedulerDriveStep::Registration(
                CurrentSchedulerOwnerRegistrationStep::ImmediateDispatched(registration)
                | CurrentSchedulerOwnerRegistrationStep::RecurringRegistered(registration),
            ) => committed.push(registration),
            CurrentSchedulerDriveStep::Registration(
                CurrentSchedulerOwnerRegistrationStep::DeferredArmed(arming),
            ) => {
                armed += 1;
                committed.push(arming.registration());
            }
            _ => panic!("registration event must emit registration evidence"),
        }
    }
    assert_eq!(
        committed,
        current_scheduler_registrations(SchedulerProcessRole::SchedulerOwner, GOOGLE_OFF)
    );
    let mut dispatched = 0;
    // drain each due deferred occurrence exactly once and then observe absence
    loop {
        match drive(
            &owner,
            &mut dispatch,
            CurrentSchedulerDriveEvent::DueDeferred {
                now_monotonic_ms: u64::MAX,
            },
        )
        .unwrap()
        {
            CurrentSchedulerDriveStep::Deferred(Some(_)) => dispatched += 1,
            CurrentSchedulerDriveStep::Deferred(None) => break,
            _ => panic!("deferred event must emit deferred evidence"),
        }
    }
    assert_eq!(dispatched, armed);
    let CurrentSchedulerDriveStep::RecurringDeadline(Some(deadline)) = drive(
        &owner,
        &mut dispatch,
        CurrentSchedulerDriveEvent::NextRecurringDeadline,
    )
    .unwrap() else {
        panic!("source recurring deadline must exist")
    };
    assert!(matches!(
        drive(
            &owner,
            &mut dispatch,
            CurrentSchedulerDriveEvent::DueRecurring {
                now_utc_ms: deadline
            }
        )
        .unwrap(),
        CurrentSchedulerDriveStep::Recurring(Some(_))
    ));
    owner.lose_owner(epoch).unwrap();
    assert!(matches!(
        drive(
            &owner,
            &mut dispatch,
            CurrentSchedulerDriveEvent::DueRecurring {
                now_utc_ms: deadline
            }
        ),
        Err(CurrentSchedulerDriveError::Recurring(
            CurrentSchedulerOwnerDueError::Ownership(_)
        ))
    ));
    // inspect the original submission after the last source drive event
    assert!(
        submission
            .calls
            .iter()
            .any(|(kind, _)| *kind == "synchronous")
    );
    assert!(
        submission
            .calls
            .iter()
            .any(|(kind, _)| *kind == "untracked")
    );
    assert!(submission.calls.iter().any(|(kind, _)| *kind == "tracked"));
    assert_eq!(startup.startup_calls, armed);
}
