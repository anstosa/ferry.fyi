use super::*;
use crate::{
    api::admin_operations_route::AdminOperationName,
    jobs::{
        admin_operation::{LeaseOutcome, LeaseToken, OperationStatus},
        admin_operation_acquisition::{
            AdminOperationAcquisition, AdminOperationAcquisitionDatabase,
            AdminOperationAcquisitionInputs, AdminOperationLeaseRow, MarkAdminOperationRunning,
            acquire_admin_operation_lease,
        },
        ownership::{OwnerEpoch, SchedulerOwnership},
    },
    persistence::admin_operation_sql::{AdminOperationStatement, StatementRole},
};
use std::collections::VecDeque;

const ACQUIRED_AT_MS: i64 = 1_767_240_300_000;
const ACQUISITION_UPDATED_AT_MS: i64 = ACQUIRED_AT_MS + 7;
const TOKEN: LeaseToken = LeaseToken([0x41; 16]);
const TOKEN_TEXT: &str = "41414141-4141-4141-4141-414141414141";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum FixtureError {
    Clock,
    Database,
}

struct AcquisitionInputs {
    model_now_ms: Option<i64>,
}

impl AdminOperationAcquisitionInputs for AcquisitionInputs {
    type Error = FixtureError;

    /// Return the one deterministic operation start instant.
    fn acquisition_now_ms(&mut self) -> Result<i64, Self::Error> {
        Ok(ACQUIRED_AT_MS)
    }

    /// Return the separately sampled Sequelize update timestamp.
    fn model_now_ms(&mut self) -> Result<i64, Self::Error> {
        self.model_now_ms.take().ok_or(FixtureError::Clock)
    }

    /// Return one deterministic opaque token.
    fn new_lease_token(&mut self) -> Result<LeaseToken, Self::Error> {
        Ok(TOKEN)
    }
}

struct AcquisitionDatabase {
    row: AdminOperationLeaseRow,
}

struct RunInputs {
    lease_times: VecDeque<Result<i64, FixtureError>>,
    model_times: VecDeque<Result<i64, FixtureError>>,
}

impl RunInputs {
    /// Build independent source-date and Sequelize timestamp sequences.
    fn new(
        lease_times: impl IntoIterator<Item = Result<i64, FixtureError>>,
        model_times: impl IntoIterator<Item = Result<i64, FixtureError>>,
    ) -> Self {
        Self {
            lease_times: lease_times.into_iter().collect(),
            model_times: model_times.into_iter().collect(),
        }
    }
}

impl AdminOperationRunInputs for RunInputs {
    type Error = FixtureError;

    /// Return the next business timestamp without substituting model time.
    fn lease_now_ms(&mut self) -> Result<i64, Self::Error> {
        self.lease_times
            .pop_front()
            .expect("lease clock sampled unexpectedly")
    }

    /// Return the next independent Sequelize model timestamp.
    fn model_now_ms(&mut self) -> Result<i64, Self::Error> {
        self.model_times
            .pop_front()
            .expect("model clock sampled unexpectedly")
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum RunEvent {
    Renew {
        expires_at_ms: i64,
        operation: &'static str,
        role: StatementRole,
        token: String,
        updated_at_ms: i64,
    },
    Finish {
        ended_at_ms: i64,
        error: Option<&'static str>,
        operation: &'static str,
        result: Option<&'static str>,
        role: StatementRole,
        status: OperationStatus,
        token: String,
        updated_at_ms: i64,
    },
    Read {
        operation: &'static str,
        role: StatementRole,
    },
}

struct RunDatabase {
    events: Vec<RunEvent>,
    finish_results: VecDeque<Result<u64, FixtureError>>,
    read_results: VecDeque<Result<Vec<AdminOperationLeaseRow>, FixtureError>>,
    renew_results: VecDeque<Result<u64, FixtureError>>,
}

impl RunDatabase {
    /// Build a no-I/O database adapter that fails on unconfigured calls.
    fn new() -> Self {
        Self {
            events: Vec::new(),
            finish_results: VecDeque::new(),
            read_results: VecDeque::new(),
            renew_results: VecDeque::new(),
        }
    }
}

impl AdminOperationRunDatabase for RunDatabase {
    type Error = FixtureError;

    /// Record every strict renewal bind before returning its configured count.
    fn renew_lease(
        &mut self,
        statement: AdminOperationStatement,
        mutation: RenewAdminOperationLease<'_>,
    ) -> Result<u64, Self::Error> {
        self.events.push(RunEvent::Renew {
            expires_at_ms: mutation.lease_expires_at_ms,
            operation: mutation.operation,
            role: statement.role,
            token: mutation.lease_token.to_owned(),
            updated_at_ms: mutation.updated_at_ms,
        });
        self.renew_results
            .pop_front()
            .expect("renew called without a configured result")
    }

    /// Record every strict terminal bind before returning its configured count.
    fn finish_operation(
        &mut self,
        statement: AdminOperationStatement,
        mutation: FinishAdminOperationLease<'_>,
    ) -> Result<u64, Self::Error> {
        self.events.push(RunEvent::Finish {
            ended_at_ms: mutation.ended_at_ms,
            error: mutation.error,
            operation: mutation.operation,
            result: mutation.result,
            role: statement.role,
            status: mutation.status,
            token: mutation.lease_token.to_owned(),
            updated_at_ms: mutation.updated_at_ms,
        });
        self.finish_results
            .pop_front()
            .expect("finish called without a configured result")
    }

    /// Return one configured authoritative projection after recording its key.
    fn read_state(
        &mut self,
        statement: AdminOperationStatement,
        operation: &'static str,
    ) -> Result<Vec<AdminOperationLeaseRow>, Self::Error> {
        self.events.push(RunEvent::Read {
            operation,
            role: statement.role,
        });
        self.read_results
            .pop_front()
            .expect("read called without a configured result")
    }
}

impl AdminOperationAcquisitionDatabase for AcquisitionDatabase {
    type Error = FixtureError;

    /// Accept the expected transaction begin.
    fn begin(&mut self, statement: AdminOperationStatement) -> Result<(), Self::Error> {
        assert_eq!(statement.role, StatementRole::Begin);
        Ok(())
    }

    /// Reject an unexpected failed-begin disposal.
    fn discard_failed_begin(&mut self) -> Result<(), Self::Error> {
        Err(FixtureError::Database)
    }

    /// Return the one existing physical status row.
    fn lock_row(
        &mut self,
        statement: AdminOperationStatement,
        operation: &'static str,
    ) -> Result<Vec<AdminOperationLeaseRow>, Self::Error> {
        assert_eq!(statement.role, StatementRole::LockRow);
        assert_eq!(operation, self.row.operation);
        Ok(vec![self.row.clone()])
    }

    /// Reject first-use insertion because every fixture begins with a row.
    fn ensure_row(
        &mut self,
        _statement: AdminOperationStatement,
        _operation: &'static str,
        _created_and_updated_at_ms: i64,
    ) -> Result<u64, Self::Error> {
        Err(FixtureError::Database)
    }

    /// Materialize the exact source running-state mutation.
    fn mark_running(
        &mut self,
        statement: AdminOperationStatement,
        mutation: MarkAdminOperationRunning<'_>,
    ) -> Result<Vec<AdminOperationLeaseRow>, Self::Error> {
        assert_eq!(statement.role, StatementRole::MarkRunning);
        assert_eq!(mutation.operation, self.row.operation);
        self.row.ended_at_ms = None;
        self.row.error = None;
        self.row.lease_expires_at_ms = Some(mutation.lease_expires_at_ms);
        self.row.lease_token = Some(mutation.lease_token.to_owned());
        self.row.result = None;
        self.row.started_at_ms = Some(mutation.started_at_ms);
        self.row.status = OperationStatus::Running;
        self.row.updated_at_ms = mutation.updated_at_ms;
        Ok(vec![self.row.clone()])
    }

    /// Confirm the expected acquisition commit.
    fn commit(&mut self, statement: AdminOperationStatement) -> Result<(), Self::Error> {
        assert_eq!(statement.role, StatementRole::Commit);
        Ok(())
    }

    /// Reject an unexpected failed-commit disposal.
    fn discard_failed_commit(&mut self) -> Result<(), Self::Error> {
        Err(FixtureError::Database)
    }

    /// Reject rollback because the happy acquisition fixture must commit.
    fn rollback(&mut self, _statement: AdminOperationStatement) -> Result<(), Self::Error> {
        Err(FixtureError::Database)
    }

    /// Reject an unexpected failed-rollback disposal.
    fn discard_failed_rollback(&mut self) -> Result<(), Self::Error> {
        Err(FixtureError::Database)
    }
}

/// Construct an active owner through the public lifecycle transitions.
fn active_scheduler(epoch: u64) -> SchedulerOwnership {
    let mut scheduler = SchedulerOwnership::booting();
    scheduler.mark_web_ready().unwrap();
    scheduler.activate(OwnerEpoch::new(epoch)).unwrap();
    scheduler
}

/// Acquire, commit and owner-revalidate one real run permit.
fn acquired_permit(
    scheduler: &SchedulerOwnership,
    requested_operation: AdminOperationName,
) -> AdminOperationRunPermit {
    let lease_operation = match requested_operation {
        AdminOperationName::ScheduleRefresh
        | AdminOperationName::WsfDailyRefresh
        | AdminOperationName::WsfLongRefresh
        | AdminOperationName::WsfNotifyingRefresh
        | AdminOperationName::WsfRefresh
        | AdminOperationName::WsfShortNotifyingRefresh
        | AdminOperationName::WsfShortRefresh => AdminOperationName::WsfRefresh,
        other => other,
    };
    let mut inputs = AcquisitionInputs {
        model_now_ms: Some(ACQUISITION_UPDATED_AT_MS),
    };
    let mut database = AcquisitionDatabase {
        row: idle_row(lease_operation.as_str()),
    };
    let acquisition =
        acquire_admin_operation_lease(scheduler, requested_operation, &mut inputs, &mut database)
            .unwrap();
    let AdminOperationAcquisition::Acquired(committed) = acquisition else {
        panic!("idle fixture must acquire");
    };
    committed.start(scheduler, |permit| permit).unwrap()
}

/// Build one current-schema idle row for the acquisition boundary.
fn idle_row(operation: &str) -> AdminOperationLeaseRow {
    AdminOperationLeaseRow {
        created_at_ms: ACQUIRED_AT_MS - 1_000,
        ended_at_ms: None,
        error: None,
        lease_expires_at_ms: None,
        lease_token: None,
        operation: operation.to_owned(),
        result: None,
        started_at_ms: None,
        status: OperationStatus::Idle,
        updated_at_ms: ACQUIRED_AT_MS - 1_000,
    }
}

/// Build one returned row without coupling its token to the running owner.
fn state_row(
    operation: AdminOperationName,
    status: OperationStatus,
    updated_at_ms: i64,
) -> AdminOperationLeaseRow {
    let terminal = status != OperationStatus::Running;
    AdminOperationLeaseRow {
        created_at_ms: ACQUIRED_AT_MS - 1_000,
        ended_at_ms: terminal.then_some(updated_at_ms - 1),
        error: (status == OperationStatus::Failed).then(|| "replacement failure".to_owned()),
        lease_expires_at_ms: (!terminal).then_some(updated_at_ms + 900_000),
        lease_token: (!terminal).then(|| "replacement-token".to_owned()),
        operation: operation.as_str().to_owned(),
        result: (status == OperationStatus::Succeeded).then(|| "replacement result".to_owned()),
        started_at_ms: Some(ACQUIRED_AT_MS),
        status,
        updated_at_ms,
    }
}

// prove a logical WSF job retains its shared physical row and canonical heartbeat
#[test]
fn committed_wsf_permit_binds_shared_row_and_ordinary_heartbeat() {
    let scheduler = active_scheduler(31);
    let permit = acquired_permit(&scheduler, AdminOperationName::WsfLongRefresh);
    let permit_debug = format!("{permit:?}");
    assert!(!permit_debug.contains(TOKEN_TEXT));

    let run = AdminOperationRun::from_permit(permit);
    assert_eq!(
        run.requested_operation(),
        AdminOperationName::WsfLongRefresh
    );
    assert_eq!(run.lease_operation(), AdminOperationName::WsfRefresh);
    assert_eq!(run.state().operation, AdminOperationName::WsfRefresh);
    assert_eq!(
        run.heartbeat_interval_ms(),
        Some(ADMIN_OPERATION_LEASE_RENEWAL_MS)
    );
    assert!(run.admission_open());
    assert!(!run.renewal_in_flight());
    assert!(!run.is_stopped());
    assert!(!run.finish_attempted());
}

// prove fixed-slot OpenAI work never arms the ordinary renewal cadence
#[test]
fn openai_fixed_slot_has_no_heartbeat() {
    let scheduler = active_scheduler(32);
    let permit = acquired_permit(
        &scheduler,
        AdminOperationName::OpenaiCameraLineDetectionRefresh,
    );
    let run = AdminOperationRun::from_permit(permit);

    assert_eq!(run.heartbeat_interval_ms(), None);
    assert_eq!(
        run.requested_operation(),
        AdminOperationName::OpenaiCameraLineDetectionRefresh
    );
    assert_eq!(
        run.lease_operation(),
        AdminOperationName::OpenaiCameraLineDetectionRefresh
    );
}

// prove one in-flight heartbeat suppresses ticks and must join after stop before finish
#[test]
fn ordinary_renewal_has_no_overlap_and_stop_join_precedes_terminal_write() {
    let scheduler = active_scheduler(33);
    let permit = acquired_permit(&scheduler, AdminOperationName::WsfLongRefresh);
    let mut run = AdminOperationRun::from_permit(permit);
    let mut inputs = RunInputs::new(
        [Ok(ACQUIRED_AT_MS + 450_000), Ok(ACQUIRED_AT_MS + 460_000)],
        [Ok(ACQUIRED_AT_MS + 450_007), Ok(ACQUIRED_AT_MS + 460_009)],
    );
    let mut database = RunDatabase::new();
    database.renew_results.push_back(Ok(1));
    database.finish_results.push_back(Ok(1));
    database.read_results.push_back(Ok(vec![state_row(
        AdminOperationName::WsfRefresh,
        OperationStatus::Succeeded,
        ACQUIRED_AT_MS + 460_009,
    )]));

    let renewal = run.begin_renewal().unwrap();
    assert_eq!(
        run.begin_renewal(),
        Err(AdminOperationRenewalStartError::InFlight)
    );
    let mut effect_started = false;
    run.start_new_effect(&scheduler, || effect_started = true)
        .unwrap();
    assert!(effect_started);
    let receipt = renewal.execute(&scheduler, &mut inputs, &mut database);
    run.stop_heartbeat();
    assert!(matches!(
        run.finish(&mut inputs, &mut database, LeaseOutcome::Succeeded),
        Err(AdminOperationFinishError::RenewalOutstanding)
    ));
    assert!(matches!(
        run.observe_renewal(receipt).unwrap(),
        AdminOperationRenewalOutcome::Renewed {
            lease_expires_at_ms: 1_767_241_650_000
        }
    ));

    let finished = run
        .finish(&mut inputs, &mut database, LeaseOutcome::Succeeded)
        .unwrap();
    assert!(finished.updated);
    assert_eq!(finished.state.status, OperationStatus::Succeeded);
    assert_eq!(finished.state.result.as_deref(), Some("replacement result"));
    assert_eq!(
        database.events,
        vec![
            RunEvent::Renew {
                expires_at_ms: ACQUIRED_AT_MS + 1_350_000,
                operation: "wsf-refresh",
                role: StatementRole::Renew,
                token: TOKEN_TEXT.to_owned(),
                updated_at_ms: ACQUIRED_AT_MS + 450_007,
            },
            RunEvent::Finish {
                ended_at_ms: ACQUIRED_AT_MS + 460_000,
                error: None,
                operation: "wsf-refresh",
                result: Some("Completed"),
                role: StatementRole::Finish,
                status: OperationStatus::Succeeded,
                token: TOKEN_TEXT.to_owned(),
                updated_at_ms: ACQUIRED_AT_MS + 460_009,
            },
            RunEvent::Read {
                operation: "wsf-refresh",
                role: StatementRole::ReadState,
            },
        ]
    );
}

// prove a zero renewal closes new effects but the old token still attempts safe cleanup
#[test]
fn lost_renewal_finishes_without_overwriting_and_returns_replacement_state() {
    let scheduler = active_scheduler(34);
    let permit = acquired_permit(&scheduler, AdminOperationName::WeatherForecastRefresh);
    let mut run = AdminOperationRun::from_permit(permit);
    let mut inputs = RunInputs::new(
        [Ok(ACQUIRED_AT_MS + 450_000), Ok(ACQUIRED_AT_MS + 470_000)],
        [Ok(ACQUIRED_AT_MS + 450_003), Ok(ACQUIRED_AT_MS + 470_005)],
    );
    let mut database = RunDatabase::new();
    database.renew_results.push_back(Ok(0));
    database.finish_results.push_back(Ok(0));
    let replacement_updated_at_ms = ACQUIRED_AT_MS + 480_000;
    database.read_results.push_back(Ok(vec![state_row(
        AdminOperationName::WeatherForecastRefresh,
        OperationStatus::Running,
        replacement_updated_at_ms,
    )]));

    let receipt = run
        .begin_renewal()
        .unwrap()
        .execute(&scheduler, &mut inputs, &mut database);
    assert!(matches!(
        run.observe_renewal(receipt).unwrap(),
        AdminOperationRenewalOutcome::Lost(AdminOperationRunFailure::FenceLost {
            phase: AdminOperationRunPhase::Renew
        })
    ));
    assert!(!run.admission_open());
    assert_eq!(
        run.begin_renewal(),
        Err(AdminOperationRenewalStartError::Closed)
    );
    let mut effect_started = false;
    assert_eq!(
        run.start_new_effect(&scheduler, || effect_started = true),
        Err(AdminOperationEffectAdmissionError::Closed)
    );
    assert!(!effect_started);

    run.stop_heartbeat();
    let finished = run
        .finish(&mut inputs, &mut database, LeaseOutcome::Failed)
        .unwrap();
    assert!(!finished.updated);
    assert_eq!(finished.state.status, OperationStatus::Running);
    assert_eq!(
        finished.state.lease_expires_at_ms,
        Some(replacement_updated_at_ms + 900_000)
    );
    assert_eq!(database.events.len(), 3);
    assert!(matches!(
        &database.events[1],
        RunEvent::Finish {
            error: Some("Operation failed"),
            operation: "weather-forecast-refresh",
            result: None,
            status: OperationStatus::Failed,
            token,
            ..
        } if token == TOKEN_TEXT
    ));
    assert_eq!(
        database.events[2],
        RunEvent::Read {
            operation: "weather-forecast-refresh",
            role: StatementRole::ReadState,
        }
    );
}

// prove owner loss suppresses queued renewal I/O and future provider effects but not cleanup
#[test]
fn exact_owner_loss_blocks_effects_and_allows_token_fenced_finish() {
    let mut scheduler = active_scheduler(35);
    let permit = acquired_permit(&scheduler, AdminOperationName::DemandEventsRefresh);
    let mut run = AdminOperationRun::from_permit(permit);
    let renewal = run.begin_renewal().unwrap();
    scheduler.lose_owner(OwnerEpoch::new(35)).unwrap();
    let mut inputs = RunInputs::new(
        [Ok(ACQUIRED_AT_MS + 500_000)],
        [Ok(ACQUIRED_AT_MS + 500_004)],
    );
    let mut database = RunDatabase::new();
    database.finish_results.push_back(Ok(1));
    database.read_results.push_back(Ok(vec![state_row(
        AdminOperationName::DemandEventsRefresh,
        OperationStatus::Succeeded,
        ACQUIRED_AT_MS + 500_004,
    )]));

    let receipt = renewal.execute(&scheduler, &mut inputs, &mut database);
    assert!(matches!(
        run.observe_renewal(receipt).unwrap(),
        AdminOperationRenewalOutcome::Lost(AdminOperationRunFailure::Admission(_))
    ));
    assert!(database.events.is_empty());
    let mut effect_started = false;
    assert_eq!(
        run.start_new_effect(&scheduler, || effect_started = true),
        Err(AdminOperationEffectAdmissionError::Closed)
    );
    assert!(!effect_started);

    run.stop_heartbeat();
    let finished = run
        .finish(&mut inputs, &mut database, LeaseOutcome::Succeeded)
        .unwrap();
    assert!(finished.updated);
    assert_eq!(database.events.len(), 2);
}

// prove a renewal store error is observed once and never replayed automatically
#[test]
fn renewal_error_closes_future_renewals_without_retry() {
    let scheduler = active_scheduler(36);
    let permit = acquired_permit(&scheduler, AdminOperationName::FareCatalogRefresh);
    let mut run = AdminOperationRun::from_permit(permit);
    let mut inputs = RunInputs::new(
        [Ok(ACQUIRED_AT_MS + 450_000)],
        [Ok(ACQUIRED_AT_MS + 450_001)],
    );
    let mut database = RunDatabase::new();
    database
        .renew_results
        .push_back(Err(FixtureError::Database));

    let receipt = run
        .begin_renewal()
        .unwrap()
        .execute(&scheduler, &mut inputs, &mut database);
    assert!(matches!(
        run.observe_renewal(receipt).unwrap(),
        AdminOperationRenewalOutcome::Lost(AdminOperationRunFailure::Database {
            phase: AdminOperationRunPhase::Renew,
            ..
        })
    ));
    assert_eq!(database.events.len(), 1);
    assert_eq!(
        run.begin_renewal(),
        Err(AdminOperationRenewalStartError::Closed)
    );
    assert_eq!(database.events.len(), 1);
}

// prove an impossible renewal count is uncertain and closes all later admission
#[test]
fn renewal_cardinality_mismatch_fails_closed() {
    let scheduler = active_scheduler(42);
    let permit = acquired_permit(&scheduler, AdminOperationName::FareCatalogRefresh);
    let mut run = AdminOperationRun::from_permit(permit);
    let mut inputs = RunInputs::new(
        [Ok(ACQUIRED_AT_MS + 450_000)],
        [Ok(ACQUIRED_AT_MS + 450_001)],
    );
    let mut database = RunDatabase::new();
    database.renew_results.push_back(Ok(2));

    let receipt = run
        .begin_renewal()
        .unwrap()
        .execute(&scheduler, &mut inputs, &mut database);
    assert!(matches!(
        run.observe_renewal(receipt).unwrap(),
        AdminOperationRenewalOutcome::Lost(AdminOperationRunFailure::Cardinality {
            observed: 2,
            phase: AdminOperationRunPhase::Renew,
            ..
        })
    ));
    assert!(!run.admission_open());
    assert_eq!(database.events.len(), 1);
}

// prove renewal clock failure closes admission without any database effect
#[test]
fn renewal_clock_failure_has_zero_database_calls() {
    let scheduler = active_scheduler(45);
    let permit = acquired_permit(&scheduler, AdminOperationName::FareCatalogRefresh);
    let mut run = AdminOperationRun::from_permit(permit);
    let mut inputs = RunInputs::new([Err(FixtureError::Clock)], []);
    let mut database = RunDatabase::new();

    let receipt = run
        .begin_renewal()
        .unwrap()
        .execute(&scheduler, &mut inputs, &mut database);
    assert!(matches!(
        run.observe_renewal(receipt).unwrap(),
        AdminOperationRenewalOutcome::Lost(AdminOperationRunFailure::Input {
            phase: AdminOperationRunPhase::RenewalClock,
            ..
        })
    ));
    assert!(!run.admission_open());
    assert!(database.events.is_empty());
}

// prove fixed-slot failure uses exact source literals and still performs authoritative readback
#[test]
fn failed_openai_finish_uses_source_literals_and_separate_updated_at() {
    let scheduler = active_scheduler(37);
    let permit = acquired_permit(
        &scheduler,
        AdminOperationName::OpenaiCameraLineDetectionRefresh,
    );
    let mut run = AdminOperationRun::from_permit(permit);
    assert_eq!(
        run.begin_renewal(),
        Err(AdminOperationRenewalStartError::FixedLease)
    );
    run.stop_heartbeat();
    let ended_at_ms = ACQUIRED_AT_MS + 10_000;
    let updated_at_ms = ended_at_ms + 17;
    let mut inputs = RunInputs::new([Ok(ended_at_ms)], [Ok(updated_at_ms)]);
    let mut database = RunDatabase::new();
    database.finish_results.push_back(Ok(1));
    let mut failed_row = state_row(
        AdminOperationName::OpenaiCameraLineDetectionRefresh,
        OperationStatus::Failed,
        updated_at_ms,
    );
    failed_row.ended_at_ms = Some(ended_at_ms);
    failed_row.error = Some("Operation failed".to_owned());
    database.read_results.push_back(Ok(vec![failed_row]));

    let finished = run
        .finish(&mut inputs, &mut database, LeaseOutcome::Failed)
        .unwrap();
    assert_eq!(finished.state.error.as_deref(), Some("Operation failed"));
    assert!(matches!(
        &database.events[0],
        RunEvent::Finish {
            ended_at_ms: observed_end,
            error: Some("Operation failed"),
            result: None,
            status: OperationStatus::Failed,
            updated_at_ms: observed_update,
            ..
        } if *observed_end == ended_at_ms && *observed_update == updated_at_ms
    ));
}

// prove ambiguous finish failure is attempted once without readback or automatic replay
#[test]
fn finish_database_error_is_never_replayed_or_read_back() {
    let scheduler = active_scheduler(38);
    let permit = acquired_permit(&scheduler, AdminOperationName::LeaderboardRebuild);
    let mut run = AdminOperationRun::from_permit(permit);
    run.stop_heartbeat();
    let mut inputs = RunInputs::new([Ok(ACQUIRED_AT_MS + 12_000)], [Ok(ACQUIRED_AT_MS + 12_003)]);
    let mut database = RunDatabase::new();
    database
        .finish_results
        .push_back(Err(FixtureError::Database));

    assert!(matches!(
        run.finish(&mut inputs, &mut database, LeaseOutcome::Succeeded),
        Err(AdminOperationFinishError::Failure(
            AdminOperationRunFailure::Database {
                phase: AdminOperationRunPhase::Finish,
                ..
            }
        ))
    ));
    assert!(run.finish_attempted());
    assert_eq!(database.events.len(), 1);
    assert!(matches!(
        run.finish(&mut inputs, &mut database, LeaseOutcome::Succeeded),
        Err(AdminOperationFinishError::AlreadyAttempted)
    ));
    assert_eq!(database.events.len(), 1);
}

// prove readback uncertainty after a known write acknowledgement is never replayed
#[test]
fn finish_readback_error_is_never_replayed() {
    let scheduler = active_scheduler(39);
    let permit = acquired_permit(&scheduler, AdminOperationName::LeaderboardRebuild);
    let mut run = AdminOperationRun::from_permit(permit);
    run.stop_heartbeat();
    let mut inputs = RunInputs::new([Ok(ACQUIRED_AT_MS + 13_000)], [Ok(ACQUIRED_AT_MS + 13_004)]);
    let mut database = RunDatabase::new();
    database.finish_results.push_back(Ok(1));
    database.read_results.push_back(Err(FixtureError::Database));

    assert!(matches!(
        run.finish(&mut inputs, &mut database, LeaseOutcome::Succeeded),
        Err(AdminOperationFinishError::Failure(
            AdminOperationRunFailure::Database {
                phase: AdminOperationRunPhase::ReadState,
                ..
            }
        ))
    ));
    assert_eq!(database.events.len(), 2);
    assert!(matches!(
        run.finish(&mut inputs, &mut database, LeaseOutcome::Succeeded),
        Err(AdminOperationFinishError::AlreadyAttempted)
    ));
    assert_eq!(database.events.len(), 2);
}

// prove impossible affected-row counts fail before an untrusted readback
#[test]
fn terminal_update_cardinality_mismatch_fails_closed() {
    let scheduler = active_scheduler(40);
    let permit = acquired_permit(&scheduler, AdminOperationName::TideForecastRefresh);
    let mut run = AdminOperationRun::from_permit(permit);
    run.stop_heartbeat();
    let mut inputs = RunInputs::new([Ok(ACQUIRED_AT_MS + 14_000)], [Ok(ACQUIRED_AT_MS + 14_001)]);
    let mut database = RunDatabase::new();
    database.finish_results.push_back(Ok(2));
    assert!(matches!(
        run.finish(&mut inputs, &mut database, LeaseOutcome::Succeeded),
        Err(AdminOperationFinishError::Failure(
            AdminOperationRunFailure::Cardinality {
                observed: 2,
                phase: AdminOperationRunPhase::Finish,
                ..
            }
        ))
    ));
    assert_eq!(database.events.len(), 1);
}

// prove a missing authoritative row fails after a known zero-row update
#[test]
fn missing_terminal_readback_fails_closed() {
    let scheduler = active_scheduler(43);
    let permit = acquired_permit(&scheduler, AdminOperationName::TideForecastRefresh);
    let mut run = AdminOperationRun::from_permit(permit);
    run.stop_heartbeat();
    let mut inputs = RunInputs::new([Ok(ACQUIRED_AT_MS + 15_000)], [Ok(ACQUIRED_AT_MS + 15_001)]);
    let mut database = RunDatabase::new();
    database.finish_results.push_back(Ok(0));
    database.read_results.push_back(Ok(vec![]));
    assert!(matches!(
        run.finish(&mut inputs, &mut database, LeaseOutcome::Succeeded),
        Err(AdminOperationFinishError::Failure(
            AdminOperationRunFailure::Cardinality {
                observed: 0,
                phase: AdminOperationRunPhase::ReadState,
                ..
            }
        ))
    ));
}

// prove readback cannot substitute another physical operation identity
#[test]
fn wrong_terminal_readback_identity_fails_closed() {
    let scheduler = active_scheduler(44);
    let permit = acquired_permit(&scheduler, AdminOperationName::TideForecastRefresh);
    let mut run = AdminOperationRun::from_permit(permit);
    run.stop_heartbeat();
    let mut inputs = RunInputs::new([Ok(ACQUIRED_AT_MS + 16_000)], [Ok(ACQUIRED_AT_MS + 16_001)]);
    let mut database = RunDatabase::new();
    database.finish_results.push_back(Ok(0));
    database.read_results.push_back(Ok(vec![state_row(
        AdminOperationName::WeatherForecastRefresh,
        OperationStatus::Running,
        ACQUIRED_AT_MS + 16_001,
    )]));
    assert!(matches!(
        run.finish(&mut inputs, &mut database, LeaseOutcome::Succeeded),
        Err(AdminOperationFinishError::Failure(
            AdminOperationRunFailure::RowMismatch {
                field: AdminOperationRowMismatch::Operation,
                phase: AdminOperationRunPhase::ReadState,
            }
        ))
    ));
}

struct SecretError(&'static str);

impl core::fmt::Debug for SecretError {
    /// Demonstrate that the source itself would reveal its token if delegated.
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter.write_str(self.0)
    }
}

// prove every run-layer debug surface redacts lease tokens and adapter details
#[test]
fn debug_surfaces_redact_tokens_and_sources() {
    let scheduler = active_scheduler(41);
    let permit = acquired_permit(&scheduler, AdminOperationName::ScheduleRefresh);
    let mut run = AdminOperationRun::from_permit(permit);
    assert!(!format!("{run:?}").contains(TOKEN_TEXT));
    let renewal = run.begin_renewal().unwrap();
    assert!(!format!("{renewal:?}").contains(TOKEN_TEXT));
    let renew_mutation = RenewAdminOperationLease {
        lease_expires_at_ms: ACQUIRED_AT_MS + 900_000,
        lease_token: TOKEN_TEXT,
        operation: "wsf-refresh",
        updated_at_ms: ACQUIRED_AT_MS + 1,
    };
    let finish_mutation = FinishAdminOperationLease {
        ended_at_ms: ACQUIRED_AT_MS + 2,
        error: None,
        lease_token: TOKEN_TEXT,
        operation: "wsf-refresh",
        result: Some("Completed"),
        status: OperationStatus::Succeeded,
        updated_at_ms: ACQUIRED_AT_MS + 3,
    };
    assert!(!format!("{renew_mutation:?}").contains(TOKEN_TEXT));
    assert!(!format!("{finish_mutation:?}").contains(TOKEN_TEXT));
    let failure = AdminOperationRunFailure::<SecretError, SecretError>::Database {
        phase: AdminOperationRunPhase::Renew,
        source: SecretError(TOKEN_TEXT),
    };
    assert!(!format!("{failure:?}").contains(TOKEN_TEXT));
}
