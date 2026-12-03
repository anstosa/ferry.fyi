//! Verify admitted demand-event bodies through sealed scheduler and SQL lifecycle boundaries.

use super::{
    AcquisitionInputs, LeaseDatabase, RecordingSubmission, acquire_owner_operation,
    active_scheduler, lifecycle_inputs, recurring_owner_operation, registered_sink,
};
use crate::{
    admin_operation::{LeaseOutcome, OperationStatus},
    admin_operation_acquisition::{AdminOperationAcquisition, acquire_admin_operation_lease},
    admin_operation_run::{AdminOperationRenewalOutcome, AdminOperationRun},
    admitted_demand_event_refresh::{
        AdmittedDemandEventCallback, AdmittedDemandEventManualSelection,
        AdmittedDemandEventObservation, AdmittedDemandEventOwnerObservation,
        AdmittedDemandEventPhase, AdmittedDemandEventProvenance, AdmittedDemandEventRefresh,
        AdmittedDemandEventSchedulerSelection, AdmittedDemandEventStart,
        AdmittedDemandEventTerminalTransition, CompletedDemandEventObservation,
    },
    api::admin_operations_route::AdminOperationName,
    current_scheduler_job_sink::CurrentSchedulerJobSource,
    current_scheduler_job_sink::{CurrentSchedulerOwnerOperationWork, CurrentSchedulerTrackedWork},
    current_scheduler_registrations::{RegistrationTiming, SchedulerMinute, SchedulerTask},
    current_scheduler_startup::CurrentSchedulerStartupExecution,
    demand_event_refresh::{
        DemandEventRefreshBranch, DemandEventRefreshEffects, DemandEventRefreshProgress,
        DemandEventRefreshState, DemandEventRefreshToken, DetachedDemandEventOutcome,
        MajorSportsRefreshResult, SchoolBreakRefreshResult,
    },
    ownership::{OwnerEpoch, SchedulerOwnership},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DemandCall {
    Sports(DemandEventRefreshToken),
    School(DemandEventRefreshToken),
}

#[derive(Default)]
struct DemandEffects {
    calls: Vec<DemandCall>,
}

impl DemandEffects {
    /// Return the exact source-ordered branch tokens after one start.
    fn tokens(&self) -> (DemandEventRefreshToken, DemandEventRefreshToken) {
        let [DemandCall::Sports(sports), DemandCall::School(school)] = self.calls.as_slice() else {
            panic!("demand fixture must start sports then school exactly once");
        };
        (*sports, *school)
    }
}

impl DemandEventRefreshEffects for DemandEffects {
    /// Record the sports provider initiation before school starts.
    fn start_major_sports(&mut self, token: DemandEventRefreshToken) {
        self.calls.push(DemandCall::Sports(token));
    }

    /// Record the school provider initiation second without awaiting sports.
    fn start_school_breaks(&mut self, token: DemandEventRefreshToken) {
        self.calls.push(DemandCall::School(token));
    }
}

/// Return the sealed deferred startup demand-event occurrence from the real source queue.
fn deferred_demand_operation(ownership: &SchedulerOwnership) -> CurrentSchedulerOwnerOperationWork {
    let (mut dispatch, mut sink, _) = registered_sink(ownership, None);
    // consume due deferred sources in canonical FIFO order until demand events is emitted
    loop {
        let registration = dispatch
            .dispatch_due_deferred(ownership, 60_000, &mut sink)
            .unwrap()
            .expect("demand deferred source must be armed at sixty seconds");
        if registration.name == "demand events" {
            break;
        }
    }
    let submission: RecordingSubmission = sink.into_submission();
    submission
        .tracked
        .into_iter()
        .find_map(|work| match work {
            CurrentSchedulerTrackedWork::OwnerOperation(work)
                if work.metadata().registration().name == "demand events" =>
            {
                Some(work)
            }
            CurrentSchedulerTrackedWork::Direct(_)
            | CurrentSchedulerTrackedWork::OwnerOperation(_) => None,
        })
        .expect("deferred demand event work must retain owner-operation custody")
}

/// Acquire one explicit manual operation through the real dedicated-row transaction.
fn acquire_manual_run(
    operation: AdminOperationName,
    ownership: &SchedulerOwnership,
    inputs: &mut AcquisitionInputs,
    database: &mut LeaseDatabase,
) -> AdminOperationRun {
    let acquisition = acquire_admin_operation_lease(ownership, operation, inputs, database)
        .expect("manual demand acquisition must complete");
    let AdminOperationAcquisition::Acquired(committed) = acquisition else {
        panic!("manual demand fixture must acquire its row");
    };
    committed
        .start(ownership, AdminOperationRun::from_permit)
        .expect("manual demand owner must remain active")
}

/// Deferred startup starts sports then school, awaits both, and finishes its dedicated row once.
#[test]
fn deferred_scheduler_success_awaits_both_branches_and_finishes_once() {
    let ownership = active_scheduler(140);
    let work = deferred_demand_operation(&ownership);
    let expected_metadata = work.metadata();
    let mut inputs = lifecycle_inputs(140_000, 0x8c);
    let mut database = LeaseDatabase::default();
    let admitted = acquire_owner_operation(work, &ownership, &mut inputs, &mut database);
    let AdmittedDemandEventSchedulerSelection::Accepted(mut body) =
        AdmittedDemandEventRefresh::select_scheduler(admitted)
    else {
        panic!("sealed deferred demand source must select its body");
    };
    assert_eq!(
        body.provenance(),
        AdmittedDemandEventProvenance::Scheduler(expected_metadata)
    );
    assert_eq!(body.scheduler_metadata(), Some(expected_metadata));
    let registration = expected_metadata.registration();
    assert_eq!(
        registration.task,
        SchedulerTask::OwnerOperation(AdminOperationName::DemandEventsRefresh)
    );
    assert!(matches!(
        registration.timing,
        RegistrationTiming::Deferred {
            delay_ms: 60_000,
            tracked: true,
            unref: true,
        }
    ));
    assert_eq!(
        expected_metadata.source(),
        CurrentSchedulerJobSource::Startup {
            execution: CurrentSchedulerStartupExecution::TrackedBackground,
        }
    );
    assert_eq!(
        body.run().requested_operation(),
        AdminOperationName::DemandEventsRefresh
    );
    assert_eq!(
        body.run().lease_operation(),
        AdminOperationName::DemandEventsRefresh
    );
    let mut state = DemandEventRefreshState::new();
    let mut effects = DemandEffects::default();
    assert_eq!(
        body.start(&ownership, &mut state, &mut effects),
        AdmittedDemandEventStart::Started
    );
    let (sports, school) = effects.tokens();
    assert_eq!(sports.branch(), DemandEventRefreshBranch::MajorSports);
    assert_eq!(school.branch(), DemandEventRefreshBranch::SchoolBreaks);
    assert!(matches!(
        body.observe_callback(
            &ownership,
            AdmittedDemandEventCallback::<&'static str>::SchoolBreaks {
                token: school,
                outcome: Ok(SchoolBreakRefreshResult {
                    events_written: 4,
                    official_events: 3,
                }),
            },
        ),
        AdmittedDemandEventObservation::Observed(DemandEventRefreshProgress::Pending)
    ));
    assert_eq!(body.phase(), AdmittedDemandEventPhase::Pending);
    assert!(matches!(
        body.observe_callback(
            &ownership,
            AdmittedDemandEventCallback::<&'static str>::MajorSports {
                token: sports,
                outcome: Ok(MajorSportsRefreshResult { events_written: 7 }),
            },
        ),
        AdmittedDemandEventObservation::Observed(DemandEventRefreshProgress::Completed(_))
    ));
    assert_eq!(body.terminal_outcome(), Some(LeaseOutcome::Succeeded));
    let AdmittedDemandEventTerminalTransition::Ready(mut completed) = body.into_terminal() else {
        panic!("successful demand barrier must expose terminal custody");
    };
    assert!(!completed.has_detached_callbacks());
    let finished = completed.finish(&mut inputs, &mut database).unwrap();
    assert!(finished.updated);
    assert_eq!(finished.state.status, OperationStatus::Succeeded);
    assert_eq!(database.mark_calls, 1);
    assert_eq!(database.finish_calls, 1);
}

/// Nightly first rejection finishes promptly while its started sibling remains observation-only.
#[test]
fn recurring_rejection_finishes_outer_run_without_cancelling_sibling_observation() {
    let ownership = active_scheduler(141);
    let work = recurring_owner_operation(&ownership, "daily demand event refresh");
    let mut inputs = lifecycle_inputs(141_000, 0x8d);
    let mut database = LeaseDatabase::default();
    let admitted = acquire_owner_operation(work, &ownership, &mut inputs, &mut database);
    let AdmittedDemandEventSchedulerSelection::Accepted(mut body) =
        AdmittedDemandEventRefresh::select_scheduler(admitted)
    else {
        panic!("nightly demand source must select its body");
    };
    let metadata = body
        .scheduler_metadata()
        .expect("nightly demand body must preserve scheduler metadata");
    let registration = metadata.registration();
    assert_eq!(
        registration.task,
        SchedulerTask::OwnerOperation(AdminOperationName::DemandEventsRefresh)
    );
    assert!(matches!(
        registration.timing,
        RegistrationTiming::Scheduled(calendar)
            if calendar.hour == Some(4)
                && calendar.minute == SchedulerMinute::Exact(20)
                && calendar.second == 0
    ));
    assert!(matches!(
        metadata.source(),
        CurrentSchedulerJobSource::Recurring { .. }
    ));
    let mut state = DemandEventRefreshState::new();
    let mut effects = DemandEffects::default();
    assert_eq!(
        body.start(&ownership, &mut state, &mut effects),
        AdmittedDemandEventStart::Started
    );
    let (sports, school) = effects.tokens();
    assert!(matches!(
        body.observe_callback(
            &ownership,
            AdmittedDemandEventCallback::MajorSports {
                token: sports,
                outcome: Err("sports unavailable"),
            },
        ),
        AdmittedDemandEventObservation::Observed(DemandEventRefreshProgress::Rejected(
            ref failure
        )) if failure.branch == DemandEventRefreshBranch::MajorSports
            && failure.remaining_branches == 1
    ));
    assert_eq!(body.terminal_outcome(), Some(LeaseOutcome::Failed));
    let AdmittedDemandEventTerminalTransition::Ready(mut completed) = body.into_terminal() else {
        panic!("first demand rejection must expose failed terminal custody");
    };
    assert!(completed.has_detached_callbacks());
    let finished = completed.finish(&mut inputs, &mut database).unwrap();
    assert!(finished.updated);
    assert_eq!(finished.state.status, OperationStatus::Failed);
    let starts_before_observation = effects.calls.len();
    assert!(matches!(
        completed.observe_detached_callback(
            AdmittedDemandEventCallback::<&'static str>::SchoolBreaks {
                token: school,
                outcome: Ok(SchoolBreakRefreshResult {
                    events_written: 2,
                    official_events: 1,
                }),
            },
        ),
        CompletedDemandEventObservation::Observed(DemandEventRefreshProgress::DetachedSettled {
            branch: DemandEventRefreshBranch::SchoolBreaks,
            outcome: DetachedDemandEventOutcome::Completed,
            remaining_branches: 0,
        })
    ));
    assert!(!completed.has_detached_callbacks());
    assert_eq!(effects.calls.len(), starts_before_observation);
}

/// Manual demand refresh keeps manual provenance while using the same two-branch actor.
#[test]
fn manual_refresh_has_no_scheduler_metadata_and_reuses_one_run() {
    let ownership = active_scheduler(142);
    let mut inputs = lifecycle_inputs(142_000, 0x8e);
    let mut database = LeaseDatabase::default();
    let run = acquire_manual_run(
        AdminOperationName::DemandEventsRefresh,
        &ownership,
        &mut inputs,
        &mut database,
    );
    let AdmittedDemandEventManualSelection::Accepted(mut body) =
        AdmittedDemandEventRefresh::select_manual(run)
    else {
        panic!("manual demand operation must select its body");
    };
    assert_eq!(
        body.provenance(),
        AdmittedDemandEventProvenance::ManualAdmin
    );
    assert_eq!(body.scheduler_metadata(), None);
    let mut state = DemandEventRefreshState::new();
    let mut effects = DemandEffects::default();
    assert_eq!(
        body.start(&ownership, &mut state, &mut effects),
        AdmittedDemandEventStart::Started
    );
    let (sports, school) = effects.tokens();
    assert!(matches!(
        body.observe_callback(
            &ownership,
            AdmittedDemandEventCallback::<&'static str>::MajorSports {
                token: sports,
                outcome: Ok(MajorSportsRefreshResult { events_written: 1 }),
            },
        ),
        AdmittedDemandEventObservation::Observed(DemandEventRefreshProgress::Pending)
    ));
    assert!(matches!(
        body.observe_callback(
            &ownership,
            AdmittedDemandEventCallback::<&'static str>::SchoolBreaks {
                token: school,
                outcome: Ok(SchoolBreakRefreshResult {
                    events_written: 1,
                    official_events: 1,
                }),
            },
        ),
        AdmittedDemandEventObservation::Observed(DemandEventRefreshProgress::Completed(_))
    ));
    assert_eq!(database.mark_calls, 1);
    assert_eq!(database.finish_calls, 0);
}

/// Observed owner loss starts no new provider and leaves both handed callbacks observable.
#[test]
fn owner_loss_stops_pending_body_without_discarding_callback_custody() {
    let mut ownership = active_scheduler(143);
    let mut inputs = lifecycle_inputs(143_000, 0x8f);
    let mut database = LeaseDatabase::default();
    let run = acquire_manual_run(
        AdminOperationName::DemandEventsRefresh,
        &ownership,
        &mut inputs,
        &mut database,
    );
    let AdmittedDemandEventManualSelection::Accepted(mut body) =
        AdmittedDemandEventRefresh::select_manual(run)
    else {
        panic!("manual demand operation must select its body");
    };
    let mut state = DemandEventRefreshState::new();
    let mut effects = DemandEffects::default();
    assert_eq!(
        body.start(&ownership, &mut state, &mut effects),
        AdmittedDemandEventStart::Started
    );
    let (sports, school) = effects.tokens();
    ownership.lose_owner(OwnerEpoch::new(143)).unwrap();
    assert!(matches!(
        body.observe_owner(&ownership),
        AdmittedDemandEventOwnerObservation::Lost(_)
    ));
    assert_eq!(effects.calls.len(), 2);
    let AdmittedDemandEventTerminalTransition::Ready(mut completed) = body.into_terminal() else {
        panic!("owner loss must expose failed terminal custody");
    };
    assert!(completed.has_detached_callbacks());
    assert!(matches!(
        completed.observe_detached_callback(
            AdmittedDemandEventCallback::<&'static str>::MajorSports {
                token: sports,
                outcome: Ok(MajorSportsRefreshResult { events_written: 3 }),
            },
        ),
        CompletedDemandEventObservation::Observed(DemandEventRefreshProgress::Pending)
    ));
    assert!(matches!(
        completed.observe_detached_callback(
            AdmittedDemandEventCallback::<&'static str>::SchoolBreaks {
                token: school,
                outcome: Ok(SchoolBreakRefreshResult {
                    events_written: 3,
                    official_events: 2,
                }),
            },
        ),
        CompletedDemandEventObservation::Observed(DemandEventRefreshProgress::Completed(_))
    ));
    assert!(!completed.has_detached_callbacks());
    assert_eq!(effects.calls.len(), 2);
}

/// Confirmed renewal fence loss stops the body and preserves observation-only callbacks.
#[test]
fn renewal_loss_closes_pending_body_without_provider_replay() {
    let ownership = active_scheduler(144);
    let mut inputs = lifecycle_inputs(144_000, 0x90);
    let mut database = LeaseDatabase::default();
    let run = acquire_manual_run(
        AdminOperationName::DemandEventsRefresh,
        &ownership,
        &mut inputs,
        &mut database,
    );
    let AdmittedDemandEventManualSelection::Accepted(mut body) =
        AdmittedDemandEventRefresh::select_manual(run)
    else {
        panic!("manual demand operation must select its body");
    };
    let mut state = DemandEventRefreshState::new();
    let mut effects = DemandEffects::default();
    assert_eq!(
        body.start(&ownership, &mut state, &mut effects),
        AdmittedDemandEventStart::Started
    );
    let renewal = body.begin_renewal().unwrap();
    database.row.as_mut().unwrap().lease_token = Some("stolen-demand-token".to_owned());
    let receipt = renewal.execute(&ownership, &mut inputs, &mut database);
    assert!(matches!(
        body.observe_renewal(receipt).unwrap(),
        AdminOperationRenewalOutcome::Lost(_)
    ));
    assert_eq!(body.terminal_outcome(), Some(LeaseOutcome::Failed));
    assert_eq!(effects.calls.len(), 2);
    let AdmittedDemandEventTerminalTransition::Ready(completed) = body.into_terminal() else {
        panic!("renewal loss must retain detached callback custody");
    };
    assert!(completed.has_detached_callbacks());
    assert_eq!(database.renew_calls, 1);
    assert_eq!(database.finish_calls, 0);
}

/// Wrong logical operations return exact scheduler and manual custody without effects.
#[test]
fn selector_mismatch_returns_intact_runs_without_provider_side_effects() {
    let ownership = active_scheduler(145);
    let work = recurring_owner_operation(&ownership, "long WSF refresh");
    let mut scheduled_inputs = lifecycle_inputs(145_000, 0x91);
    let mut scheduled_database = LeaseDatabase::default();
    let admitted = acquire_owner_operation(
        work,
        &ownership,
        &mut scheduled_inputs,
        &mut scheduled_database,
    );
    let AdmittedDemandEventSchedulerSelection::Rejected(admitted) =
        AdmittedDemandEventRefresh::select_scheduler(admitted)
    else {
        panic!("adjacent scheduler operation must retain its standalone actor");
    };
    assert_eq!(
        admitted.run().requested_operation(),
        AdminOperationName::WsfLongRefresh
    );
    assert_eq!(
        admitted.run().lease_operation(),
        AdminOperationName::WsfRefresh
    );

    let mut manual_inputs = lifecycle_inputs(145_100, 0x92);
    let mut manual_database = LeaseDatabase::default();
    let run = acquire_manual_run(
        AdminOperationName::FareCatalogRefresh,
        &ownership,
        &mut manual_inputs,
        &mut manual_database,
    );
    let AdmittedDemandEventManualSelection::Rejected(run) =
        AdmittedDemandEventRefresh::select_manual(run)
    else {
        panic!("adjacent manual operation must retain its standalone actor");
    };
    assert_eq!(
        run.requested_operation(),
        AdminOperationName::FareCatalogRefresh
    );
    assert_eq!(
        run.lease_operation(),
        AdminOperationName::FareCatalogRefresh
    );
    assert_eq!(scheduled_database.mark_calls, 1);
    assert_eq!(manual_database.mark_calls, 1);
    assert_eq!(scheduled_database.finish_calls, 0);
    assert_eq!(manual_database.finish_calls, 0);
}
