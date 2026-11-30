//! verify admitted capacity-observation retention lifecycle

use super::*;
use crate::{
    admin_operation::{LeaseToken, OperationStatus},
    admin_operation_acquisition::{
        AdminOperationAcquisition, AdminOperationAcquisitionDatabase,
        AdminOperationAcquisitionInputs, AdminOperationLeaseRow, MarkAdminOperationRunning,
        acquire_admin_operation_lease,
    },
    admin_operation_run::{
        AdminOperationRunDatabase, AdminOperationRunInputs, FinishAdminOperationLease,
        RenewAdminOperationLease,
    },
    capacity_observation_retention::{CapacityObservationRetentionStore, RetentionBatch},
    current_scheduler_clock::{
        SchedulerOffsetSpanPort, SchedulerOffsetSpanRequest, SchedulerUtcOffsetSpan,
    },
    current_scheduler_job_sink::{
        CurrentSchedulerDirectWork, CurrentSchedulerJobSink, CurrentSchedulerJobSubmission,
        CurrentSchedulerOwnerOperationStart, CurrentSchedulerTrackedWork,
    },
    current_scheduler_owner_dispatch::{
        CurrentSchedulerOwnerDispatch, CurrentSchedulerOwnerRegistrationStep,
        CurrentSchedulerRegistrationUtcClock,
    },
    current_scheduler_registrations::{
        CurrentSchedulerRegistration, GoogleMonitoringRegistrationConfig,
    },
    current_scheduler_startup::CurrentSchedulerStartupClock,
    ownership::{OwnerEpoch, SchedulerOwnership},
    persistence::admin_operation_sql::AdminOperationStatement,
};
use core::convert::Infallible;
use std::collections::VecDeque;

const CUTOFF_UTC_MS: i64 = 1_767_240_299_999;
const HORIZON_UTC_MS: i64 = CUTOFF_UTC_MS + 86_400_001;

#[derive(Default)]
struct Inputs {
    acquisition_now_ms: i64,
    lease_times: VecDeque<i64>,
    model_times: VecDeque<i64>,
    tokens: VecDeque<LeaseToken>,
}

impl AdminOperationAcquisitionInputs for Inputs {
    type Error = &'static str;

    /// return one execution clock
    fn acquisition_now_ms(&mut self) -> Result<i64, Self::Error> {
        Ok(self.acquisition_now_ms)
    }

    /// return one model clock
    fn model_now_ms(&mut self) -> Result<i64, Self::Error> {
        self.model_times.pop_front().ok_or("missing model clock")
    }

    /// return one opaque token
    fn new_lease_token(&mut self) -> Result<LeaseToken, Self::Error> {
        self.tokens.pop_front().ok_or("missing token")
    }
}

impl AdminOperationRunInputs for Inputs {
    type Error = &'static str;

    /// return one lease clock
    fn lease_now_ms(&mut self) -> Result<i64, Self::Error> {
        self.lease_times.pop_front().ok_or("missing lease clock")
    }

    /// return one terminal model clock
    fn model_now_ms(&mut self) -> Result<i64, Self::Error> {
        self.model_times.pop_front().ok_or("missing model clock")
    }
}

#[derive(Default)]
struct LeaseDatabase {
    finish_calls: usize,
    row: Option<AdminOperationLeaseRow>,
}

impl AdminOperationAcquisitionDatabase for LeaseDatabase {
    type Error = &'static str;

    /// accept begin
    fn begin(&mut self, _statement: AdminOperationStatement) -> Result<(), Self::Error> {
        Ok(())
    }

    /// reject unused failed-begin disposal
    fn discard_failed_begin(&mut self) -> Result<(), Self::Error> {
        Err("unexpected begin disposal")
    }

    /// return the current row
    fn lock_row(
        &mut self,
        _statement: AdminOperationStatement,
        _operation: &'static str,
    ) -> Result<Vec<AdminOperationLeaseRow>, Self::Error> {
        Ok(self.row.clone().into_iter().collect())
    }

    /// insert one idle row
    fn ensure_row(
        &mut self,
        _statement: AdminOperationStatement,
        operation: &'static str,
        at_ms: i64,
    ) -> Result<u64, Self::Error> {
        // only first use inserts
        if self.row.is_some() {
            return Ok(0);
        }
        self.row = Some(AdminOperationLeaseRow {
            created_at_ms: at_ms,
            ended_at_ms: None,
            error: None,
            lease_expires_at_ms: None,
            lease_token: None,
            operation: operation.to_owned(),
            result: None,
            started_at_ms: None,
            status: OperationStatus::Idle,
            updated_at_ms: at_ms,
        });
        Ok(1)
    }

    /// apply exact running state
    fn mark_running(
        &mut self,
        _statement: AdminOperationStatement,
        mutation: MarkAdminOperationRunning<'_>,
    ) -> Result<Vec<AdminOperationLeaseRow>, Self::Error> {
        let created_at_ms = self.row.as_ref().ok_or("missing row")?.created_at_ms;
        let row = AdminOperationLeaseRow {
            created_at_ms,
            ended_at_ms: None,
            error: None,
            lease_expires_at_ms: Some(mutation.lease_expires_at_ms),
            lease_token: Some(mutation.lease_token.to_owned()),
            operation: mutation.operation.to_owned(),
            result: None,
            started_at_ms: Some(mutation.started_at_ms),
            status: OperationStatus::Running,
            updated_at_ms: mutation.updated_at_ms,
        };
        self.row = Some(row.clone());
        Ok(vec![row])
    }

    /// accept commit
    fn commit(&mut self, _statement: AdminOperationStatement) -> Result<(), Self::Error> {
        Ok(())
    }

    /// reject unused commit disposal
    fn discard_failed_commit(&mut self) -> Result<(), Self::Error> {
        Err("unexpected commit disposal")
    }

    /// reject unused rollback
    fn rollback(&mut self, _statement: AdminOperationStatement) -> Result<(), Self::Error> {
        Err("unexpected rollback")
    }

    /// reject unused rollback disposal
    fn discard_failed_rollback(&mut self) -> Result<(), Self::Error> {
        Err("unexpected rollback disposal")
    }
}

impl AdminOperationRunDatabase for LeaseDatabase {
    type Error = &'static str;

    /// renew only the active token
    fn renew_lease(
        &mut self,
        _statement: AdminOperationStatement,
        mutation: RenewAdminOperationLease<'_>,
    ) -> Result<u64, Self::Error> {
        let Some(row) = self.row.as_mut() else {
            return Ok(0);
        };
        // terminal or stolen rows reject renewal
        if row.status != OperationStatus::Running
            || row.lease_token.as_deref() != Some(mutation.lease_token)
        {
            return Ok(0);
        }
        row.lease_expires_at_ms = Some(mutation.lease_expires_at_ms);
        row.updated_at_ms = mutation.updated_at_ms;
        Ok(1)
    }

    /// finish only the active token
    fn finish_operation(
        &mut self,
        _statement: AdminOperationStatement,
        mutation: FinishAdminOperationLease<'_>,
    ) -> Result<u64, Self::Error> {
        self.finish_calls += 1;
        let Some(row) = self.row.as_mut() else {
            return Ok(0);
        };
        // terminal or stolen rows reject finish
        if row.status != OperationStatus::Running
            || row.lease_token.as_deref() != Some(mutation.lease_token)
        {
            return Ok(0);
        }
        row.ended_at_ms = Some(mutation.ended_at_ms);
        row.error = mutation.error.map(str::to_owned);
        row.lease_expires_at_ms = None;
        row.lease_token = None;
        row.result = mutation.result.map(str::to_owned);
        row.status = mutation.status;
        row.updated_at_ms = mutation.updated_at_ms;
        Ok(1)
    }

    /// read the exact row
    fn read_state(
        &mut self,
        _statement: AdminOperationStatement,
        _operation: &'static str,
    ) -> Result<Vec<AdminOperationLeaseRow>, Self::Error> {
        Ok(self.row.clone().into_iter().collect())
    }
}

struct Effects {
    batches: Vec<RetentionBatch>,
    clock_calls: usize,
    results: VecDeque<Result<u32, &'static str>>,
}

#[derive(Default)]
struct StartupClock;

impl CurrentSchedulerStartupClock for StartupClock {
    type Error = Infallible;

    /// return one deterministic startup clock
    fn monotonic_millis(&mut self) -> Result<u64, Self::Error> {
        Ok(0)
    }
}

struct RegistrationClock;

impl CurrentSchedulerRegistrationUtcClock for RegistrationClock {
    type Error = Infallible;

    /// expose only the retention occurrence inside the bounded horizon
    fn utc_cutoff_millis(
        &mut self,
        registration: CurrentSchedulerRegistration,
    ) -> Result<i64, Self::Error> {
        // all other recurring registrations remain outside the horizon
        if registration.name == "capacity observation retention" {
            Ok(CUTOFF_UTC_MS)
        } else {
            Ok(HORIZON_UTC_MS - 2_000)
        }
    }
}

#[derive(Default)]
struct OffsetPort;

impl SchedulerOffsetSpanPort for OffsetPort {
    type Error = Infallible;

    /// provide one deterministic offset span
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
struct Submission {
    tracked: Vec<CurrentSchedulerTrackedWork>,
}

impl CurrentSchedulerJobSubmission for Submission {
    type Error = Infallible;

    /// accept inert startup seed work
    fn run_synchronous(&mut self, _work: CurrentSchedulerDirectWork) -> Result<(), Self::Error> {
        Ok(())
    }

    /// retain background work without executing a runtime
    fn submit_tracked(&mut self, work: CurrentSchedulerTrackedWork) -> Result<(), Self::Error> {
        self.tracked.push(work);
        Ok(())
    }

    /// accept inert deferred work
    fn submit_untracked_deferred(
        &mut self,
        _work: CurrentSchedulerDirectWork,
    ) -> Result<(), Self::Error> {
        Ok(())
    }
}

impl CapacityObservationRetentionStore for Effects {
    type Error = &'static str;

    /// record each bounded batch
    fn delete_expired_batch(&mut self, batch: RetentionBatch) -> Result<u32, Self::Error> {
        self.batches.push(batch);
        self.results.pop_front().unwrap_or(Ok(0))
    }
}

impl AdmittedCapacityObservationRetentionEffects for Effects {
    /// sample source time exactly once
    fn current_epoch_seconds(&mut self) -> Result<i64, Self::Error> {
        self.clock_calls += 1;
        Ok(2_000_000_000)
    }
}

/// prove two independent steps share one clock and production bounds
#[test]
fn manual_retention_runs_defaults_once_and_finishes() {
    let scheduler = active_scheduler(31);
    let (run, mut inputs, mut database) = manual_run(
        &scheduler,
        AdminOperationName::CapacityObservationRetention,
        31_000,
    );
    let AdmittedManualCapacityObservationRetentionSelection::Accepted(mut body) =
        select_admitted_manual_capacity_observation_retention(run)
    else {
        panic!("canonical manual retention must select");
    };
    let mut effects = Effects {
        batches: Vec::new(),
        clock_calls: 0,
        results: [Ok(2_000), Ok(3)].into(),
    };
    let AdmittedCapacityObservationRetentionStep::Advanced(progress) =
        body.step(&scheduler, &mut effects)
    else {
        panic!("first full batch must require another controlled step");
    };
    assert_eq!(progress.batch_index, 0);
    assert_eq!(progress.deleted, 2_000);
    assert_eq!(
        body.phase(),
        AdmittedCapacityObservationRetentionPhase::Running
    );
    assert_eq!(effects.clock_calls, 1);
    assert_eq!(effects.batches.len(), 1);
    let AdmittedCapacityObservationRetentionStep::Completed(result) =
        body.step(&scheduler, &mut effects)
    else {
        panic!("second short batch must complete");
    };
    assert_eq!(effects.clock_calls, 1);
    assert_eq!(effects.batches.len(), 2);
    assert_eq!(
        (
            effects.batches[0].batch_index,
            effects.batches[1].batch_index
        ),
        (0, 1)
    );
    assert_eq!(effects.batches[0].limit, 2_000);
    assert_eq!(effects.batches[0].cutoff_seconds, 1_965_440_000);
    assert_eq!(
        effects.batches[0].cutoff_seconds,
        effects.batches[1].cutoff_seconds
    );
    assert_eq!(result.deleted, 2_003);
    assert!(!result.exhausted_batch_budget);
    assert!(matches!(
        body.step(&scheduler, &mut effects),
        AdmittedCapacityObservationRetentionStep::NotReady { .. }
    ));
    assert_eq!(body.definite_progress().unwrap().deleted, 2_003);
    let AdmittedCapacityObservationRetentionTerminalTransition::Ready(mut completed) =
        body.into_terminal()
    else {
        panic!("completed retention must expose terminal custody");
    };
    let finished = completed.finish(&mut inputs, &mut database).unwrap();
    assert_eq!(finished.state.status, OperationStatus::Succeeded);
    assert_eq!(database.finish_calls, 1);
}

/// prove unknown batch outcome stops without another batch
#[test]
fn batch_failure_stops_without_retry() {
    let scheduler = active_scheduler(32);
    let (run, _inputs, _database) = manual_run(
        &scheduler,
        AdminOperationName::CapacityObservationRetention,
        32_000,
    );
    let AdmittedManualCapacityObservationRetentionSelection::Accepted(mut body) =
        select_admitted_manual_capacity_observation_retention(run)
    else {
        panic!("canonical manual retention must select");
    };
    let mut effects = Effects {
        batches: Vec::new(),
        clock_calls: 0,
        results: [Ok(2_000), Err("commit outcome unknown"), Ok(1)].into(),
    };
    assert!(matches!(
        body.step(&scheduler, &mut effects),
        AdmittedCapacityObservationRetentionStep::Advanced(_)
    ));
    assert!(matches!(
        body.step(&scheduler, &mut effects),
        AdmittedCapacityObservationRetentionStep::Failed(
            AdmittedCapacityObservationRetentionError::Retention(_)
        )
    ));
    assert_eq!(effects.batches.len(), 2);
    assert_eq!(body.definite_progress().unwrap().deleted, 2_000);
    assert!(matches!(
        body.step(&scheduler, &mut effects),
        AdmittedCapacityObservationRetentionStep::NotReady { .. }
    ));
    assert_eq!(effects.batches.len(), 2);
    let AdmittedCapacityObservationRetentionTerminalTransition::Ready(completed) =
        body.into_terminal()
    else {
        panic!("unknown batch outcome must expose terminal custody");
    };
    assert_eq!(completed.outcome(), LeaseOutcome::Failed);
    assert_eq!(completed.definite_progress().unwrap().deleted, 2_000);
}

/// prove owner loss between committed batches blocks the next transaction
#[test]
fn owner_loss_between_batches_blocks_next_transaction() {
    let mut scheduler = active_scheduler(39);
    let (run, _inputs, _database) = manual_run(
        &scheduler,
        AdminOperationName::CapacityObservationRetention,
        39_000,
    );
    let AdmittedManualCapacityObservationRetentionSelection::Accepted(mut body) =
        select_admitted_manual_capacity_observation_retention(run)
    else {
        panic!("canonical manual retention must select");
    };
    let mut effects = Effects {
        batches: Vec::new(),
        clock_calls: 0,
        results: [Ok(2_000), Ok(1)].into(),
    };
    assert!(matches!(
        body.step(&scheduler, &mut effects),
        AdmittedCapacityObservationRetentionStep::Advanced(_)
    ));
    scheduler.lose_owner(OwnerEpoch::new(39)).unwrap();
    assert!(matches!(
        body.step(&scheduler, &mut effects),
        AdmittedCapacityObservationRetentionStep::Failed(
            AdmittedCapacityObservationRetentionError::EffectAdmission(_)
        )
    ));
    assert_eq!((effects.clock_calls, effects.batches.len()), (1, 1));
    assert_eq!(
        body.phase(),
        AdmittedCapacityObservationRetentionPhase::Terminal
    );
    let AdmittedCapacityObservationRetentionTerminalTransition::Ready(completed) =
        body.into_terminal()
    else {
        panic!("failed retention must expose terminal custody");
    };
    assert_eq!(completed.outcome(), LeaseOutcome::Failed);
    assert_eq!(completed.definite_progress().unwrap().deleted, 2_000);
}

/// prove matched heartbeat loss between batches blocks the next transaction
#[test]
fn heartbeat_loss_between_batches_blocks_next_transaction() {
    let scheduler = active_scheduler(40);
    let (run, mut inputs, mut database) = manual_run(
        &scheduler,
        AdminOperationName::CapacityObservationRetention,
        40_000,
    );
    let AdmittedManualCapacityObservationRetentionSelection::Accepted(mut body) =
        select_admitted_manual_capacity_observation_retention(run)
    else {
        panic!("canonical manual retention must select");
    };
    let mut effects = Effects {
        batches: Vec::new(),
        clock_calls: 0,
        results: [Ok(2_000), Ok(1)].into(),
    };
    assert!(matches!(
        body.step(&scheduler, &mut effects),
        AdmittedCapacityObservationRetentionStep::Advanced(_)
    ));
    let renewal = body.begin_renewal().unwrap();
    database.row.as_mut().unwrap().lease_token = Some("replacement-token".to_owned());
    let receipt = renewal.execute(&scheduler, &mut inputs, &mut database);
    assert!(matches!(
        body.observe_renewal(receipt),
        Ok(AdminOperationRenewalOutcome::Lost(_))
    ));
    assert!(matches!(
        body.step(&scheduler, &mut effects),
        AdmittedCapacityObservationRetentionStep::NotReady {
            phase: AdmittedCapacityObservationRetentionPhase::Terminal
        }
    ));
    assert_eq!((effects.clock_calls, effects.batches.len()), (1, 1));
    let AdmittedCapacityObservationRetentionTerminalTransition::Ready(completed) =
        body.into_terminal()
    else {
        panic!("lost retention must expose terminal custody");
    };
    assert_eq!(completed.outcome(), LeaseOutcome::Failed);
    assert_eq!(completed.definite_progress().unwrap().deleted, 2_000);
}

/// prove late owner loss overrides optimistic cleanup success
#[test]
fn late_renewal_loss_forces_failed_terminal_outcome() {
    let mut scheduler = active_scheduler(33);
    let (run, mut inputs, mut database) = manual_run(
        &scheduler,
        AdminOperationName::CapacityObservationRetention,
        33_000,
    );
    let AdmittedManualCapacityObservationRetentionSelection::Accepted(mut body) =
        select_admitted_manual_capacity_observation_retention(run)
    else {
        panic!("canonical manual retention must select");
    };
    let renewal = body.begin_renewal().unwrap();
    let mut effects = Effects {
        batches: Vec::new(),
        clock_calls: 0,
        results: [Ok(0)].into(),
    };
    assert!(matches!(
        body.step(&scheduler, &mut effects),
        AdmittedCapacityObservationRetentionStep::Completed(_)
    ));
    let AdmittedCapacityObservationRetentionTerminalTransition::Ready(mut completed) =
        body.into_terminal()
    else {
        panic!("cleanup must expose terminal custody");
    };
    scheduler.lose_owner(OwnerEpoch::new(33)).unwrap();
    let receipt = renewal.execute(&scheduler, &mut inputs, &mut database);
    assert!(matches!(
        completed.observe_renewal(receipt),
        Ok(AdminOperationRenewalOutcome::Lost(_))
    ));
    assert_eq!(completed.outcome(), LeaseOutcome::Failed);
    let finished = completed.finish(&mut inputs, &mut database).unwrap();
    assert_eq!(finished.state.status, OperationStatus::Failed);
}

/// prove observed loss before execution suppresses the destructive store
#[test]
fn prework_renewal_loss_suppresses_retention() {
    let mut scheduler = active_scheduler(36);
    let (run, mut inputs, mut database) = manual_run(
        &scheduler,
        AdminOperationName::CapacityObservationRetention,
        36_000,
    );
    let AdmittedManualCapacityObservationRetentionSelection::Accepted(mut body) =
        select_admitted_manual_capacity_observation_retention(run)
    else {
        panic!("canonical manual retention must select");
    };
    let renewal = body.begin_renewal().unwrap();
    scheduler.lose_owner(OwnerEpoch::new(36)).unwrap();
    let receipt = renewal.execute(&scheduler, &mut inputs, &mut database);
    assert!(matches!(
        body.observe_renewal(receipt),
        Ok(AdminOperationRenewalOutcome::Lost(_))
    ));
    let mut effects = Effects {
        batches: Vec::new(),
        clock_calls: 0,
        results: [Ok(0)].into(),
    };
    assert!(matches!(
        body.step(&scheduler, &mut effects),
        AdmittedCapacityObservationRetentionStep::NotReady {
            phase: AdmittedCapacityObservationRetentionPhase::Terminal
        }
    ));
    assert_eq!((effects.clock_calls, effects.batches.len()), (0, 0));
}

/// prove terminal status remains fenced by the original token
#[test]
fn terminal_finish_cannot_overwrite_replacement_token() {
    let scheduler = active_scheduler(37);
    let (run, mut inputs, mut database) = manual_run(
        &scheduler,
        AdminOperationName::CapacityObservationRetention,
        37_000,
    );
    let AdmittedManualCapacityObservationRetentionSelection::Accepted(mut body) =
        select_admitted_manual_capacity_observation_retention(run)
    else {
        panic!("canonical manual retention must select");
    };
    let mut effects = Effects {
        batches: Vec::new(),
        clock_calls: 0,
        results: [Ok(0)].into(),
    };
    assert!(matches!(
        body.step(&scheduler, &mut effects),
        AdmittedCapacityObservationRetentionStep::Completed(_)
    ));
    let AdmittedCapacityObservationRetentionTerminalTransition::Ready(mut completed) =
        body.into_terminal()
    else {
        panic!("completed retention must expose terminal custody");
    };
    database.row.as_mut().unwrap().lease_token = Some("replacement-token".to_owned());
    let finished = completed.finish(&mut inputs, &mut database).unwrap();
    assert!(!finished.updated);
    assert_eq!(finished.state.status, OperationStatus::Running);
}

/// prove canonical manual custody carries no fake scheduler metadata
#[test]
fn canonical_manual_key_has_manual_provenance() {
    let scheduler = active_scheduler(34);
    let (run, _inputs, database) = manual_run(
        &scheduler,
        AdminOperationName::CapacityObservationRetention,
        34_000,
    );
    assert_eq!(
        run.lease_operation(),
        AdminOperationName::CapacityObservationRetention
    );
    let AdmittedManualCapacityObservationRetentionSelection::Accepted(body) =
        select_admitted_manual_capacity_observation_retention(run)
    else {
        panic!("canonical key must select");
    };
    assert_eq!(
        body.provenance(),
        AdmittedCapacityObservationRetentionProvenance::ManualAdmin
    );
    assert_eq!(body.scheduler_metadata(), None);
    assert_eq!(database.finish_calls, 0);
}

/// prove wrong manual keys return untouched custody
#[test]
fn wrong_manual_key_is_rejected_unchanged() {
    let scheduler = active_scheduler(35);
    let (run, _inputs, database) =
        manual_run(&scheduler, AdminOperationName::LeaderboardRebuild, 35_000);
    let AdmittedManualCapacityObservationRetentionSelection::Rejected(run) =
        select_admitted_manual_capacity_observation_retention(run)
    else {
        panic!("wrong manual key must remain rejected");
    };
    assert_eq!(
        run.requested_operation(),
        AdminOperationName::LeaderboardRebuild
    );
    assert_eq!(
        run.lease_operation(),
        AdminOperationName::LeaderboardRebuild
    );
    assert!(run.admission_open());
    assert_eq!(database.finish_calls, 0);
}

/// prove the source registry and job constant remain the same 04:35 Pacific contract
#[test]
fn scheduled_contract_is_exact_0435_pacific() {
    use crate::{
        current_scheduler_registrations::{
            GoogleMonitoringRegistrationConfig, RegistrationTiming, SchedulerMinute,
            SchedulerProcessRole, SchedulerTask, current_scheduler_registrations,
        },
        schedule::TimeZone,
    };

    let registrations = current_scheduler_registrations(
        SchedulerProcessRole::SchedulerOwner,
        GoogleMonitoringRegistrationConfig {
            monitoring_project_id: None,
            workload_identity_provider: None,
            aws_region: None,
        },
    );
    let registration = registrations
        .into_iter()
        .find(|registration| registration.name == "capacity observation retention")
        .expect("capacity retention registration must remain present");
    assert_eq!(
        registration.task,
        SchedulerTask::OwnerOperation(AdminOperationName::CapacityObservationRetention)
    );
    assert_eq!(
        registration.timing,
        RegistrationTiming::Scheduled(
            crate::current_scheduler_registrations::CalendarRegistration {
                hour: Some(CAPACITY_OBSERVATION_RETENTION.cadence.hour),
                minute: SchedulerMinute::Exact(CAPACITY_OBSERVATION_RETENTION.cadence.minute),
                second: CAPACITY_OBSERVATION_RETENTION.cadence.second,
                time_zone: TimeZone::AmericaLosAngeles,
            }
        )
    );
}

/// prove the real recurring source admits the canonical retention actor
#[test]
fn scheduled_occurrence_selects_with_real_metadata() {
    let scheduler = active_scheduler(38);
    let mut dispatch = CurrentSchedulerOwnerDispatch::prepare(
        &scheduler,
        GoogleMonitoringRegistrationConfig {
            monitoring_project_id: None,
            workload_identity_provider: None,
            aws_region: None,
        },
        HORIZON_UTC_MS,
    )
    .unwrap();
    let mut sink = CurrentSchedulerJobSink::new(Submission::default());
    let mut startup_clock = StartupClock;
    let mut utc_clock = RegistrationClock;
    let mut offsets = OffsetPort;
    // register the complete sealed roster before firing one occurrence
    loop {
        let step = dispatch
            .advance_registration(
                &scheduler,
                &mut startup_clock,
                &mut utc_clock,
                &mut offsets,
                &mut sink,
            )
            .unwrap();
        // the explicit complete step closes registration without work
        if step == CurrentSchedulerOwnerRegistrationStep::Complete {
            break;
        }
    }
    dispatch
        .dispatch_due_recurring(&scheduler, HORIZON_UTC_MS - 1, &mut offsets, &mut sink)
        .unwrap()
        .expect("capacity retention occurrence must be due");
    let mut submission = sink.into_submission();
    let work = submission
        .tracked
        .pop()
        .expect("recurring retention must be tracked");
    let CurrentSchedulerTrackedWork::OwnerOperation(work) = work else {
        panic!("capacity retention must retain owner-operation custody");
    };
    assert_eq!(
        work.operation(),
        AdminOperationName::CapacityObservationRetention
    );
    let mut inputs = Inputs {
        acquisition_now_ms: 38_000,
        lease_times: VecDeque::new(),
        model_times: [38_001, 38_002].into(),
        tokens: [LeaseToken([0x52; 16])].into(),
    };
    let mut database = LeaseDatabase::default();
    let CurrentSchedulerOwnerOperationStart::Admitted(admitted) =
        work.start(&scheduler, &mut inputs, &mut database).unwrap()
    else {
        panic!("fresh recurring retention row must admit");
    };
    let AdmittedCapacityObservationRetentionSelection::Accepted(body) =
        select_admitted_capacity_observation_retention(admitted)
    else {
        panic!("exact recurring retention metadata must select");
    };
    let AdmittedCapacityObservationRetentionProvenance::RecurringScheduler(metadata) =
        body.provenance()
    else {
        panic!("recurring source must retain real metadata");
    };
    assert_eq!(
        metadata.registration().name,
        "capacity observation retention"
    );
    assert!(metadata.scheduled_fire_utc_ms().is_some());
}

/// construct one active owner
fn active_scheduler(epoch: u64) -> SchedulerOwnership {
    let mut scheduler = SchedulerOwnership::booting();
    scheduler.mark_web_ready().unwrap();
    scheduler.activate(OwnerEpoch::new(epoch)).unwrap();
    scheduler
}

/// acquire one original manual run
fn manual_run(
    scheduler: &SchedulerOwnership,
    operation: AdminOperationName,
    now_ms: i64,
) -> (AdminOperationRun, Inputs, LeaseDatabase) {
    let mut inputs = Inputs {
        acquisition_now_ms: now_ms,
        lease_times: [now_ms + 3, now_ms + 5].into(),
        model_times: [now_ms + 1, now_ms + 2, now_ms + 4, now_ms + 6].into(),
        tokens: [LeaseToken([0x51; 16])].into(),
    };
    let mut database = LeaseDatabase::default();
    let acquisition =
        acquire_admin_operation_lease(scheduler, operation, &mut inputs, &mut database).unwrap();
    let AdminOperationAcquisition::Acquired(committed) = acquisition else {
        panic!("manual retention row must acquire");
    };
    let run = committed
        .start(scheduler, AdminOperationRun::from_permit)
        .unwrap();
    (run, inputs, database)
}
