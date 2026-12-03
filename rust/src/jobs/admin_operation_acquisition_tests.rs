use super::*;
use crate::{
    jobs::{
        admin_operation::{LeaseToken, OperationStatus},
        ownership::{AdmissionError, OwnerEpoch, SchedulerState},
    },
    persistence::admin_operation_sql::StatementRole,
};
use std::{cell::RefCell, collections::VecDeque, rc::Rc};

const ACQUISITION_NOW_MS: i64 = 1_767_240_300_000;
const FIRST_TOKEN: LeaseToken = LeaseToken([0x11; 16]);
const SECOND_TOKEN: LeaseToken = LeaseToken([0x22; 16]);
const FIRST_TOKEN_TEXT: &str = "11111111-1111-1111-1111-111111111111";
const SECOND_TOKEN_TEXT: &str = "22222222-2222-2222-2222-222222222222";
const OPERATIONS_SOURCE: &str = include_str!("../../../server/lib/admin/operations.ts");

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum FixtureError {
    Begin,
    Commit,
    Discard,
    Input,
    Mark,
    Rollback,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct MarkObservation {
    expires_at_ms: i64,
    operation: &'static str,
    started_at_ms: i64,
    token: String,
    updated_at_ms: i64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Event {
    AcquisitionClock,
    Begin(StatementRole),
    Commit(StatementRole),
    DiscardBegin,
    DiscardCommit,
    DiscardRollback,
    Effect,
    Ensure {
        at_ms: i64,
        operation: &'static str,
        role: StatementRole,
    },
    Lock {
        operation: &'static str,
        role: StatementRole,
    },
    Mark(MarkObservation),
    ModelClock(i64),
    Rollback(StatementRole),
    Token(LeaseToken),
}

type Trace = Rc<RefCell<Vec<Event>>>;

struct FixtureInputs {
    acquisition: Option<Result<i64, FixtureError>>,
    model_times: VecDeque<Result<i64, FixtureError>>,
    tokens: VecDeque<Result<LeaseToken, FixtureError>>,
    trace: Trace,
}

impl FixtureInputs {
    /// Build deterministic input sequences that fail when sampled unexpectedly.
    fn new(
        trace: Trace,
        acquisition: Result<i64, FixtureError>,
        model_times: impl IntoIterator<Item = Result<i64, FixtureError>>,
        tokens: impl IntoIterator<Item = Result<LeaseToken, FixtureError>>,
    ) -> Self {
        Self {
            acquisition: Some(acquisition),
            model_times: model_times.into_iter().collect(),
            tokens: tokens.into_iter().collect(),
            trace,
        }
    }
}

impl AdminOperationAcquisitionInputs for FixtureInputs {
    type Error = FixtureError;

    /// Return the single scheduled acquisition instant.
    fn acquisition_now_ms(&mut self) -> Result<i64, Self::Error> {
        self.trace.borrow_mut().push(Event::AcquisitionClock);
        self.acquisition
            .take()
            .expect("acquisition clock sampled more than once")
    }

    /// Return the next independent Sequelize model timestamp.
    fn model_now_ms(&mut self) -> Result<i64, Self::Error> {
        let sampled = self
            .model_times
            .pop_front()
            .expect("model clock sampled unexpectedly")?;
        self.trace.borrow_mut().push(Event::ModelClock(sampled));
        Ok(sampled)
    }

    /// Return the next deterministic opaque token.
    fn new_lease_token(&mut self) -> Result<LeaseToken, Self::Error> {
        let token = self
            .tokens
            .pop_front()
            .expect("token generator sampled unexpectedly")?;
        self.trace.borrow_mut().push(Event::Token(token));
        Ok(token)
    }
}

struct FixtureDatabase {
    begin_result: Option<Result<(), FixtureError>>,
    commit_result: Option<Result<(), FixtureError>>,
    discard_begin_result: Option<Result<(), FixtureError>>,
    discard_commit_result: Option<Result<(), FixtureError>>,
    discard_rollback_result: Option<Result<(), FixtureError>>,
    ensure_results: VecDeque<Result<u64, FixtureError>>,
    lock_results: VecDeque<Result<Vec<AdminOperationLeaseRow>, FixtureError>>,
    mark_results: VecDeque<Result<Vec<AdminOperationLeaseRow>, FixtureError>>,
    rollback_result: Option<Result<(), FixtureError>>,
    row: Option<AdminOperationLeaseRow>,
    trace: Trace,
}

impl FixtureDatabase {
    /// Build one in-memory status row with no external database resources.
    fn new(trace: Trace, row: Option<AdminOperationLeaseRow>) -> Self {
        Self {
            begin_result: None,
            commit_result: None,
            discard_begin_result: None,
            discard_commit_result: None,
            discard_rollback_result: None,
            ensure_results: VecDeque::new(),
            lock_results: VecDeque::new(),
            mark_results: VecDeque::new(),
            rollback_result: None,
            row,
            trace,
        }
    }

    /// Consume one configured unit outcome or return success.
    fn take_unit(result: &mut Option<Result<(), FixtureError>>) -> Result<(), FixtureError> {
        result.take().unwrap_or(Ok(()))
    }
}

impl AdminOperationAcquisitionDatabase for FixtureDatabase {
    type Error = FixtureError;

    /// Record one transaction start.
    fn begin(
        &mut self,
        statement: crate::persistence::admin_operation_sql::AdminOperationStatement,
    ) -> Result<(), Self::Error> {
        self.trace.borrow_mut().push(Event::Begin(statement.role));
        Self::take_unit(&mut self.begin_result)
    }

    /// Record retirement after an ambiguous begin failure.
    fn discard_failed_begin(&mut self) -> Result<(), Self::Error> {
        self.trace.borrow_mut().push(Event::DiscardBegin);
        Self::take_unit(&mut self.discard_begin_result)
    }

    /// Return a configured lock projection or the current in-memory row.
    fn lock_row(
        &mut self,
        statement: crate::persistence::admin_operation_sql::AdminOperationStatement,
        operation: &'static str,
    ) -> Result<Vec<AdminOperationLeaseRow>, Self::Error> {
        self.trace.borrow_mut().push(Event::Lock {
            operation,
            role: statement.role,
        });
        // explicit responses model cardinality, identity and conflict races
        if let Some(result) = self.lock_results.pop_front() {
            return result;
        }
        Ok(self.row.clone().into_iter().collect())
    }

    /// Model an idempotent first-use insert with shared timestamp fields.
    fn ensure_row(
        &mut self,
        statement: crate::persistence::admin_operation_sql::AdminOperationStatement,
        operation: &'static str,
        created_and_updated_at_ms: i64,
    ) -> Result<u64, Self::Error> {
        self.trace.borrow_mut().push(Event::Ensure {
            at_ms: created_and_updated_at_ms,
            operation,
            role: statement.role,
        });
        // explicit results model conflict and impossible cardinality responses
        if let Some(result) = self.ensure_results.pop_front() {
            return result;
        }
        // only an absent primary key inserts a new idle row
        if self.row.is_none() {
            self.row = Some(idle_row(operation, created_and_updated_at_ms));
            return Ok(1);
        }
        Ok(0)
    }

    /// Echo an exact running row unless a fault projection was configured.
    fn mark_running(
        &mut self,
        _statement: crate::persistence::admin_operation_sql::AdminOperationStatement,
        mutation: MarkAdminOperationRunning<'_>,
    ) -> Result<Vec<AdminOperationLeaseRow>, Self::Error> {
        self.trace.borrow_mut().push(Event::Mark(MarkObservation {
            expires_at_ms: mutation.lease_expires_at_ms,
            operation: mutation.operation,
            started_at_ms: mutation.started_at_ms,
            token: mutation.lease_token.to_owned(),
            updated_at_ms: mutation.updated_at_ms,
        }));
        // explicit responses exercise returned-row contract failures
        if let Some(result) = self.mark_results.pop_front() {
            return result;
        }
        let created_at_ms = self
            .row
            .as_ref()
            .expect("mark requires a locked row")
            .created_at_ms;
        let row = running_row(
            mutation.operation,
            created_at_ms,
            mutation.started_at_ms,
            mutation.lease_expires_at_ms,
            mutation.updated_at_ms,
            mutation.lease_token,
        );
        self.row = Some(row.clone());
        Ok(vec![row])
    }

    /// Record a commit and return its configured confirmation result.
    fn commit(
        &mut self,
        statement: crate::persistence::admin_operation_sql::AdminOperationStatement,
    ) -> Result<(), Self::Error> {
        self.trace.borrow_mut().push(Event::Commit(statement.role));
        Self::take_unit(&mut self.commit_result)
    }

    /// Record retirement of a commit-ambiguous session.
    fn discard_failed_commit(&mut self) -> Result<(), Self::Error> {
        self.trace.borrow_mut().push(Event::DiscardCommit);
        Self::take_unit(&mut self.discard_commit_result)
    }

    /// Record one confirmed-precommit rollback attempt.
    fn rollback(
        &mut self,
        statement: crate::persistence::admin_operation_sql::AdminOperationStatement,
    ) -> Result<(), Self::Error> {
        self.trace
            .borrow_mut()
            .push(Event::Rollback(statement.role));
        Self::take_unit(&mut self.rollback_result)
    }

    /// Record retirement after rollback did not confirm cleanup.
    fn discard_failed_rollback(&mut self) -> Result<(), Self::Error> {
        self.trace.borrow_mut().push(Event::DiscardRollback);
        Self::take_unit(&mut self.discard_rollback_result)
    }
}

/// Build an active scheduler owner at one exact epoch.
fn active_scheduler(epoch: u64) -> SchedulerOwnership {
    let mut scheduler = SchedulerOwnership::booting();
    scheduler.mark_web_ready().unwrap();
    scheduler.activate(OwnerEpoch::new(epoch)).unwrap();
    scheduler
}

/// Build an idle physical status row.
fn idle_row(operation: &str, model_now_ms: i64) -> AdminOperationLeaseRow {
    AdminOperationLeaseRow {
        created_at_ms: model_now_ms,
        ended_at_ms: None,
        error: None,
        lease_expires_at_ms: None,
        lease_token: None,
        operation: operation.to_owned(),
        result: None,
        started_at_ms: None,
        status: OperationStatus::Idle,
        updated_at_ms: model_now_ms,
    }
}

/// Build a status row with the exact fields needed for busy classification.
fn classified_row(
    operation: &str,
    status: OperationStatus,
    lease_expires_at_ms: Option<i64>,
) -> AdminOperationLeaseRow {
    AdminOperationLeaseRow {
        lease_expires_at_ms,
        lease_token: Some("incumbent-token".to_owned()),
        started_at_ms: Some(ACQUISITION_NOW_MS - 1_000),
        status,
        ..idle_row(operation, ACQUISITION_NOW_MS - 2_000)
    }
}

/// Build the exact row expected after a running mutation.
fn running_row(
    operation: &str,
    created_at_ms: i64,
    started_at_ms: i64,
    expires_at_ms: i64,
    updated_at_ms: i64,
    token: &str,
) -> AdminOperationLeaseRow {
    AdminOperationLeaseRow {
        created_at_ms,
        ended_at_ms: None,
        error: None,
        lease_expires_at_ms: Some(expires_at_ms),
        lease_token: Some(token.to_owned()),
        operation: operation.to_owned(),
        result: None,
        started_at_ms: Some(started_at_ms),
        status: OperationStatus::Running,
        updated_at_ms,
    }
}

/// Unwrap a failed acquisition while retaining the primary typed failure.
fn failure_of(
    result: Result<
        AdminOperationAcquisition,
        AdminOperationAcquisitionError<FixtureError, FixtureError>,
    >,
) -> AdminOperationAcquisitionError<FixtureError, FixtureError> {
    result.expect_err("fixture must fail")
}

/// Count one event kind without depending on unrelated trace details.
fn event_count(trace: &Trace, predicate: impl Fn(&Event) -> bool) -> usize {
    trace
        .borrow()
        .iter()
        .filter(|event| predicate(event))
        .count()
}

// prove all source keys and only the exact seven WSF keys collapse
#[test]
fn registry_policy_matches_all_nineteen_source_operations() {
    let expected = [
        (
            AdminOperationName::CapacityObservationRetention,
            AdminOperationName::CapacityObservationRetention,
        ),
        (
            AdminOperationName::GoogleRoutesUsageExport,
            AdminOperationName::GoogleRoutesUsageExport,
        ),
        (
            AdminOperationName::CameraLineDetectionRefresh,
            AdminOperationName::CameraLineDetectionRefresh,
        ),
        (
            AdminOperationName::OpenaiCameraLineDetectionRefresh,
            AdminOperationName::OpenaiCameraLineDetectionRefresh,
        ),
        (
            AdminOperationName::ClearWsfMemoryCache,
            AdminOperationName::ClearWsfMemoryCache,
        ),
        (
            AdminOperationName::DemandEventsRefresh,
            AdminOperationName::DemandEventsRefresh,
        ),
        (
            AdminOperationName::LeaderboardRebuild,
            AdminOperationName::LeaderboardRebuild,
        ),
        (
            AdminOperationName::FareCatalogRefresh,
            AdminOperationName::FareCatalogRefresh,
        ),
        (
            AdminOperationName::ScheduleRefresh,
            AdminOperationName::WsfRefresh,
        ),
        (
            AdminOperationName::SupporterEntitlementReconcile,
            AdminOperationName::SupporterEntitlementReconcile,
        ),
        (
            AdminOperationName::SupporterProviderActionWindowCleanup,
            AdminOperationName::SupporterProviderActionWindowCleanup,
        ),
        (
            AdminOperationName::TideForecastRefresh,
            AdminOperationName::TideForecastRefresh,
        ),
        (
            AdminOperationName::WeatherForecastRefresh,
            AdminOperationName::WeatherForecastRefresh,
        ),
        (
            AdminOperationName::WsfDailyRefresh,
            AdminOperationName::WsfRefresh,
        ),
        (
            AdminOperationName::WsfLongRefresh,
            AdminOperationName::WsfRefresh,
        ),
        (
            AdminOperationName::WsfRefresh,
            AdminOperationName::WsfRefresh,
        ),
        (
            AdminOperationName::WsfShortNotifyingRefresh,
            AdminOperationName::WsfRefresh,
        ),
        (
            AdminOperationName::WsfShortRefresh,
            AdminOperationName::WsfRefresh,
        ),
        (
            AdminOperationName::WsfNotifyingRefresh,
            AdminOperationName::WsfRefresh,
        ),
    ];
    assert_eq!(AdminOperationName::ALL.len(), expected.len());
    let mut collapsed = 0;
    // compare every typed registry key in source insertion order
    for ((actual, physical), (expected_logical, expected_physical)) in AdminOperationName::ALL
        .into_iter()
        .map(|logical| (logical, admin_operation_lease_operation(logical)))
        .zip(expected)
    {
        assert_eq!(actual, expected_logical);
        assert_eq!(physical, expected_physical);
        // count logical WSF members, including the physical composite itself
        if physical == AdminOperationName::WsfRefresh {
            collapsed += 1;
        }
    }
    assert_eq!(collapsed, 7);
    assert!(OPERATIONS_SOURCE.contains("const WSF_LEASE_OPERATIONS = new Set<AdminOperationName>"));
    assert!(
        OPERATIONS_SOURCE
            .contains("WSF_LEASE_OPERATIONS.has(operation) ? \"wsf-refresh\" : operation")
    );
}

// prove standard and fixed deadlines match the direct TypeScript oracle
#[test]
fn deadline_policy_matches_source_edges_and_all_operations() {
    // all non-camera registry entries retain the generic fifteen-minute deadline
    for operation in AdminOperationName::ALL {
        let expected = if operation == AdminOperationName::OpenaiCameraLineDetectionRefresh {
            ACQUISITION_NOW_MS + 290_000
        } else {
            ACQUISITION_NOW_MS + 900_000
        };
        assert_eq!(
            admin_operation_lease_expires_at(operation, ACQUISITION_NOW_MS),
            Some(expected),
            "{}",
            operation.as_str()
        );
    }
    let camera = AdminOperationName::OpenaiCameraLineDetectionRefresh;
    assert_eq!(
        admin_operation_lease_expires_at(camera, 289_999),
        Some(290_000)
    );
    assert_eq!(
        admin_operation_lease_expires_at(camera, 299_999),
        Some(290_000)
    );
    assert_eq!(
        admin_operation_lease_expires_at(camera, 300_000),
        Some(590_000)
    );
    assert_eq!(admin_operation_lease_expires_at(camera, -1), Some(-10_000));
    assert_eq!(
        admin_operation_lease_expires_at(
            AdminOperationName::WeatherForecastRefresh,
            ADMIN_OPERATION_JAVASCRIPT_DATE_LIMIT_MS - 900_000
        ),
        Some(ADMIN_OPERATION_JAVASCRIPT_DATE_LIMIT_MS)
    );
    assert_eq!(
        admin_operation_lease_expires_at(
            AdminOperationName::WeatherForecastRefresh,
            ADMIN_OPERATION_JAVASCRIPT_DATE_LIMIT_MS
        ),
        None
    );
    assert!(OPERATIONS_SOURCE.contains("Math.floor(now.getTime() / OPENAI_CAMERA_SLOT_MS)"));
    assert!(OPERATIONS_SOURCE.contains("OPENAI_CAMERA_SLOT_MS -\n          10_000"));
}

// prove strict greater-than busy semantics and no busy-path token or model clock
#[test]
fn busy_truth_table_matches_the_direct_source_oracle() {
    let cases = [
        (OperationStatus::Running, Some(ACQUISITION_NOW_MS + 1), true),
        (OperationStatus::Running, Some(ACQUISITION_NOW_MS), false),
        (OperationStatus::Running, None, false),
        (
            OperationStatus::Running,
            Some(ACQUISITION_NOW_MS - 1),
            false,
        ),
        (OperationStatus::Failed, Some(ACQUISITION_NOW_MS + 1), false),
    ];
    // isolate each source predicate branch behind the same locked row contract
    for (status, expiry, expected_busy) in cases {
        let trace = Rc::new(RefCell::new(Vec::new()));
        let scheduler = active_scheduler(1);
        let mut inputs = FixtureInputs::new(
            trace.clone(),
            Ok(ACQUISITION_NOW_MS),
            [Ok(ACQUISITION_NOW_MS + 5)],
            [Ok(FIRST_TOKEN)],
        );
        let mut database = FixtureDatabase::new(
            trace.clone(),
            Some(classified_row("weather-forecast-refresh", status, expiry)),
        );
        let result = acquire_admin_operation_lease(
            &scheduler,
            AdminOperationName::WeatherForecastRefresh,
            &mut inputs,
            &mut database,
        )
        .unwrap();
        // the expected busy branch alone may omit token and mutation clocks
        if expected_busy {
            let AdminOperationAcquisition::Busy(state) = result else {
                panic!("strictly live row must be busy");
            };
            assert_eq!(state.lease_expires_at_ms, expiry);
            assert_eq!(
                event_count(&trace, |event| matches!(event, Event::Token(_))),
                0
            );
            assert_eq!(
                event_count(&trace, |event| matches!(event, Event::ModelClock(_))),
                0
            );
        } else {
            assert!(matches!(result, AdminOperationAcquisition::Acquired(_)));
            assert_eq!(
                event_count(&trace, |event| matches!(event, Event::Token(_))),
                1
            );
            assert_eq!(
                event_count(&trace, |event| matches!(event, Event::ModelClock(_))),
                1
            );
        }
    }
    assert!(OPERATIONS_SOURCE.contains("row.leaseExpiresAt.getTime() > now.getTime()"));
}

// prove independently scheduled WSF jobs contend on the composite physical row
#[test]
fn scheduled_wsf_operations_contend_on_one_physical_lease() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let scheduler = active_scheduler(3);
    let mut database = FixtureDatabase::new(
        trace.clone(),
        Some(idle_row("wsf-refresh", ACQUISITION_NOW_MS - 10)),
    );
    let mut first_inputs = FixtureInputs::new(
        trace.clone(),
        Ok(ACQUISITION_NOW_MS),
        [Ok(ACQUISITION_NOW_MS + 2)],
        [Ok(FIRST_TOKEN)],
    );
    let first = acquire_admin_operation_lease(
        &scheduler,
        AdminOperationName::WsfLongRefresh,
        &mut first_inputs,
        &mut database,
    )
    .unwrap();
    let AdminOperationAcquisition::Acquired(committed) = first else {
        panic!("first WSF operation must acquire");
    };
    let permit = committed.start(&scheduler, |permit| permit).unwrap();
    assert_eq!(
        permit.requested_operation(),
        AdminOperationName::WsfLongRefresh
    );
    assert_eq!(permit.lease_operation(), AdminOperationName::WsfRefresh);

    let mut second_inputs = FixtureInputs::new(trace.clone(), Ok(ACQUISITION_NOW_MS + 1), [], []);
    let second = acquire_admin_operation_lease(
        &scheduler,
        AdminOperationName::WsfShortRefresh,
        &mut second_inputs,
        &mut database,
    )
    .unwrap();
    let AdminOperationAcquisition::Busy(state) = second else {
        panic!("second WSF operation must see the live composite lease");
    };
    assert_eq!(state.operation, AdminOperationName::WsfRefresh);
    assert_eq!(
        event_count(&trace, |event| matches!(event, Event::Token(_))),
        1
    );
    assert_eq!(
        event_count(&trace, |event| matches!(event, Event::Mark(_))),
        1
    );
    let lock_operations: Vec<_> = trace
        .borrow()
        .iter()
        .filter_map(|event| match event {
            Event::Lock { operation, .. } => Some(*operation),
            _ => None,
        })
        .collect();
    assert_eq!(lock_operations, ["wsf-refresh", "wsf-refresh"]);
}

// prove the existing-row paths are lock-first and never issue an insert
#[test]
fn hot_paths_skip_first_use_insert_and_unneeded_inputs() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let scheduler = active_scheduler(4);
    let mut inputs = FixtureInputs::new(
        trace.clone(),
        Ok(ACQUISITION_NOW_MS),
        [Ok(ACQUISITION_NOW_MS + 7)],
        [Ok(FIRST_TOKEN)],
    );
    let mut database = FixtureDatabase::new(
        trace.clone(),
        Some(idle_row("fare-catalog-refresh", ACQUISITION_NOW_MS - 20)),
    );
    let result = acquire_admin_operation_lease(
        &scheduler,
        AdminOperationName::FareCatalogRefresh,
        &mut inputs,
        &mut database,
    )
    .unwrap();
    assert!(matches!(result, AdminOperationAcquisition::Acquired(_)));
    assert_eq!(
        trace.borrow().as_slice(),
        [
            Event::AcquisitionClock,
            Event::Begin(StatementRole::Begin),
            Event::Lock {
                operation: "fare-catalog-refresh",
                role: StatementRole::LockRow,
            },
            Event::Token(FIRST_TOKEN),
            Event::ModelClock(ACQUISITION_NOW_MS + 7),
            Event::Mark(MarkObservation {
                expires_at_ms: ACQUISITION_NOW_MS + 900_000,
                operation: "fare-catalog-refresh",
                started_at_ms: ACQUISITION_NOW_MS,
                token: FIRST_TOKEN_TEXT.to_owned(),
                updated_at_ms: ACQUISITION_NOW_MS + 7,
            }),
            Event::Commit(StatementRole::Commit),
        ]
    );

    let busy_trace = Rc::new(RefCell::new(Vec::new()));
    let mut busy_inputs = FixtureInputs::new(busy_trace.clone(), Ok(ACQUISITION_NOW_MS), [], []);
    let mut busy_database = FixtureDatabase::new(
        busy_trace.clone(),
        Some(classified_row(
            "fare-catalog-refresh",
            OperationStatus::Running,
            Some(ACQUISITION_NOW_MS + 1),
        )),
    );
    let busy = acquire_admin_operation_lease(
        &scheduler,
        AdminOperationName::FareCatalogRefresh,
        &mut busy_inputs,
        &mut busy_database,
    )
    .unwrap();
    assert!(matches!(busy, AdminOperationAcquisition::Busy(_)));
    assert_eq!(
        busy_trace.borrow().as_slice(),
        [
            Event::AcquisitionClock,
            Event::Begin(StatementRole::Begin),
            Event::Lock {
                operation: "fare-catalog-refresh",
                role: StatementRole::LockRow,
            },
            Event::Commit(StatementRole::Commit),
        ]
    );
}

// prove first-use insert and conflict recovery re-lock the same exact key
#[test]
fn first_use_and_insert_conflict_relock_before_deciding() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let scheduler = active_scheduler(5);
    let mut inputs = FixtureInputs::new(
        trace.clone(),
        Ok(ACQUISITION_NOW_MS),
        [Ok(ACQUISITION_NOW_MS + 10), Ok(ACQUISITION_NOW_MS + 20)],
        [Ok(FIRST_TOKEN)],
    );
    let mut database = FixtureDatabase::new(trace.clone(), None);
    let acquired = acquire_admin_operation_lease(
        &scheduler,
        AdminOperationName::TideForecastRefresh,
        &mut inputs,
        &mut database,
    )
    .unwrap();
    assert!(matches!(acquired, AdminOperationAcquisition::Acquired(_)));
    let row = database.row.as_ref().unwrap();
    assert_eq!(row.created_at_ms, ACQUISITION_NOW_MS + 10);
    assert_eq!(row.started_at_ms, Some(ACQUISITION_NOW_MS));
    assert_eq!(row.updated_at_ms, ACQUISITION_NOW_MS + 20);
    assert_eq!(
        trace.borrow().as_slice(),
        [
            Event::AcquisitionClock,
            Event::Begin(StatementRole::Begin),
            Event::Lock {
                operation: "tide-forecast-refresh",
                role: StatementRole::LockRow,
            },
            Event::ModelClock(ACQUISITION_NOW_MS + 10),
            Event::Ensure {
                at_ms: ACQUISITION_NOW_MS + 10,
                operation: "tide-forecast-refresh",
                role: StatementRole::EnsureRow,
            },
            Event::Lock {
                operation: "tide-forecast-refresh",
                role: StatementRole::LockRow,
            },
            Event::Token(FIRST_TOKEN),
            Event::ModelClock(ACQUISITION_NOW_MS + 20),
            Event::Mark(MarkObservation {
                expires_at_ms: ACQUISITION_NOW_MS + 900_000,
                operation: "tide-forecast-refresh",
                started_at_ms: ACQUISITION_NOW_MS,
                token: FIRST_TOKEN_TEXT.to_owned(),
                updated_at_ms: ACQUISITION_NOW_MS + 20,
            }),
            Event::Commit(StatementRole::Commit),
        ]
    );

    let conflict_trace = Rc::new(RefCell::new(Vec::new()));
    let mut conflict_inputs = FixtureInputs::new(
        conflict_trace.clone(),
        Ok(ACQUISITION_NOW_MS),
        [Ok(ACQUISITION_NOW_MS + 30)],
        [],
    );
    let mut conflict_database = FixtureDatabase::new(conflict_trace.clone(), None);
    conflict_database.lock_results.push_back(Ok(Vec::new()));
    conflict_database
        .lock_results
        .push_back(Ok(vec![classified_row(
            "tide-forecast-refresh",
            OperationStatus::Running,
            Some(ACQUISITION_NOW_MS + 100),
        )]));
    conflict_database.ensure_results.push_back(Ok(0));
    let conflict = acquire_admin_operation_lease(
        &scheduler,
        AdminOperationName::TideForecastRefresh,
        &mut conflict_inputs,
        &mut conflict_database,
    )
    .unwrap();
    assert!(matches!(conflict, AdminOperationAcquisition::Busy(_)));
    let conflict_keys: Vec<_> = conflict_trace
        .borrow()
        .iter()
        .filter_map(|event| match event {
            Event::Lock { operation, .. } | Event::Ensure { operation, .. } => Some(*operation),
            _ => None,
        })
        .collect();
    assert_eq!(
        conflict_keys,
        [
            "tide-forecast-refresh",
            "tide-forecast-refresh",
            "tide-forecast-refresh"
        ]
    );
    assert_eq!(
        event_count(&conflict_trace, |event| matches!(event, Event::Token(_))),
        0
    );
}

// prove row cardinality faults fail closed and roll back once
#[test]
fn row_cardinality_faults_are_phase_specific() {
    let scheduler = active_scheduler(6);

    let trace = Rc::new(RefCell::new(Vec::new()));
    let mut inputs = FixtureInputs::new(trace.clone(), Ok(ACQUISITION_NOW_MS), [], []);
    let duplicate = idle_row("demand-events-refresh", 1);
    let mut database = FixtureDatabase::new(trace.clone(), None);
    database
        .lock_results
        .push_back(Ok(vec![duplicate.clone(), duplicate]));
    let error = failure_of(acquire_admin_operation_lease(
        &scheduler,
        AdminOperationName::DemandEventsRefresh,
        &mut inputs,
        &mut database,
    ));
    assert!(matches!(
        error.failure,
        AdminOperationAcquisitionFailure::Cardinality {
            expected: AdminOperationCardinality::ZeroOrOne,
            observed: 2,
            phase: AdminOperationAcquisitionPhase::ExistingLock,
        }
    ));
    assert_eq!(
        event_count(&trace, |event| matches!(event, Event::Rollback(_))),
        1
    );

    let relock_trace = Rc::new(RefCell::new(Vec::new()));
    let mut relock_inputs =
        FixtureInputs::new(relock_trace.clone(), Ok(ACQUISITION_NOW_MS), [Ok(2)], []);
    let mut relock_database = FixtureDatabase::new(relock_trace.clone(), None);
    relock_database.lock_results.push_back(Ok(Vec::new()));
    relock_database.lock_results.push_back(Ok(Vec::new()));
    relock_database.ensure_results.push_back(Ok(0));
    let relock_error = failure_of(acquire_admin_operation_lease(
        &scheduler,
        AdminOperationName::DemandEventsRefresh,
        &mut relock_inputs,
        &mut relock_database,
    ));
    assert!(matches!(
        relock_error.failure,
        AdminOperationAcquisitionFailure::Cardinality {
            expected: AdminOperationCardinality::ExactlyOne,
            observed: 0,
            phase: AdminOperationAcquisitionPhase::FirstUseRelock,
        }
    ));

    let mark_trace = Rc::new(RefCell::new(Vec::new()));
    let mut mark_inputs = FixtureInputs::new(
        mark_trace.clone(),
        Ok(ACQUISITION_NOW_MS),
        [Ok(ACQUISITION_NOW_MS + 1)],
        [Ok(FIRST_TOKEN)],
    );
    let mut mark_database =
        FixtureDatabase::new(mark_trace, Some(idle_row("demand-events-refresh", 1)));
    mark_database.mark_results.push_back(Ok(Vec::new()));
    let mark_error = failure_of(acquire_admin_operation_lease(
        &scheduler,
        AdminOperationName::DemandEventsRefresh,
        &mut mark_inputs,
        &mut mark_database,
    ));
    assert!(matches!(
        mark_error.failure,
        AdminOperationAcquisitionFailure::Cardinality {
            expected: AdminOperationCardinality::ExactlyOne,
            observed: 0,
            phase: AdminOperationAcquisitionPhase::MarkRunning,
        }
    ));
}

// prove every row-return boundary rejects a substituted primary key
#[test]
fn row_identity_is_checked_at_lock_relock_and_mark() {
    let scheduler = active_scheduler(7);
    let cases = [
        AdminOperationAcquisitionPhase::ExistingLock,
        AdminOperationAcquisitionPhase::FirstUseRelock,
        AdminOperationAcquisitionPhase::MarkRunning,
    ];
    // inject one wrong operation identity at each row-return phase
    for phase in cases {
        let trace = Rc::new(RefCell::new(Vec::new()));
        let mut inputs = FixtureInputs::new(
            trace.clone(),
            Ok(ACQUISITION_NOW_MS),
            [Ok(ACQUISITION_NOW_MS + 1), Ok(ACQUISITION_NOW_MS + 2)],
            [Ok(FIRST_TOKEN)],
        );
        let mut database =
            FixtureDatabase::new(trace, Some(idle_row("weather-forecast-refresh", 1)));
        let wrong = idle_row("fare-catalog-refresh", 1);
        // target only the phase under test while keeping earlier phases valid
        match phase {
            AdminOperationAcquisitionPhase::ExistingLock => {
                database.lock_results.push_back(Ok(vec![wrong]));
            }
            AdminOperationAcquisitionPhase::FirstUseRelock => {
                database.row = None;
                database.lock_results.push_back(Ok(Vec::new()));
                database.lock_results.push_back(Ok(vec![wrong]));
                database.ensure_results.push_back(Ok(0));
            }
            AdminOperationAcquisitionPhase::MarkRunning => {
                database.mark_results.push_back(Ok(vec![wrong]));
            }
            _ => unreachable!("fixture enumerates only row-return phases"),
        }
        let error = failure_of(acquire_admin_operation_lease(
            &scheduler,
            AdminOperationName::WeatherForecastRefresh,
            &mut inputs,
            &mut database,
        ));
        assert!(matches!(
            error.failure,
            AdminOperationAcquisitionFailure::RowMismatch {
                field: AdminOperationRowMismatch::Operation,
                phase: observed,
            } if observed == phase
        ));
    }
}

// prove the returned running row must echo every source-owned write field
#[test]
fn running_row_validation_rejects_each_mismatched_field() {
    let scheduler = active_scheduler(8);
    let fields = [
        AdminOperationRowMismatch::CreatedAt,
        AdminOperationRowMismatch::EndedAt,
        AdminOperationRowMismatch::Error,
        AdminOperationRowMismatch::LeaseExpiresAt,
        AdminOperationRowMismatch::LeaseToken,
        AdminOperationRowMismatch::Operation,
        AdminOperationRowMismatch::Result,
        AdminOperationRowMismatch::StartedAt,
        AdminOperationRowMismatch::Status,
        AdminOperationRowMismatch::UpdatedAt,
    ];
    // corrupt exactly one returned field per acquisition
    for field in fields {
        let trace = Rc::new(RefCell::new(Vec::new()));
        let mut inputs = FixtureInputs::new(
            trace.clone(),
            Ok(ACQUISITION_NOW_MS),
            [Ok(ACQUISITION_NOW_MS + 9)],
            [Ok(FIRST_TOKEN)],
        );
        let mut database =
            FixtureDatabase::new(trace, Some(idle_row("weather-forecast-refresh", 40)));
        let mut returned = running_row(
            "weather-forecast-refresh",
            40,
            ACQUISITION_NOW_MS,
            ACQUISITION_NOW_MS + 900_000,
            ACQUISITION_NOW_MS + 9,
            FIRST_TOKEN_TEXT,
        );
        // mutate only the field named by this table entry
        match field {
            AdminOperationRowMismatch::CreatedAt => returned.created_at_ms += 1,
            AdminOperationRowMismatch::EndedAt => returned.ended_at_ms = Some(1),
            AdminOperationRowMismatch::Error => returned.error = Some("old".to_owned()),
            AdminOperationRowMismatch::LeaseExpiresAt => {
                returned.lease_expires_at_ms = Some(ACQUISITION_NOW_MS + 899_999);
            }
            AdminOperationRowMismatch::LeaseToken => {
                returned.lease_token = Some(SECOND_TOKEN_TEXT.to_owned());
            }
            AdminOperationRowMismatch::Operation => {
                returned.operation = "fare-catalog-refresh".to_owned();
            }
            AdminOperationRowMismatch::Result => returned.result = Some("old".to_owned()),
            AdminOperationRowMismatch::StartedAt => {
                returned.started_at_ms = Some(ACQUISITION_NOW_MS - 1);
            }
            AdminOperationRowMismatch::Status => returned.status = OperationStatus::Failed,
            AdminOperationRowMismatch::UpdatedAt => returned.updated_at_ms += 1,
        }
        database.mark_results.push_back(Ok(vec![returned]));
        let error = failure_of(acquire_admin_operation_lease(
            &scheduler,
            AdminOperationName::WeatherForecastRefresh,
            &mut inputs,
            &mut database,
        ));
        assert!(matches!(
            error.failure,
            AdminOperationAcquisitionFailure::RowMismatch {
                field: observed,
                phase: AdminOperationAcquisitionPhase::MarkRunning,
            } if observed == field
        ));
    }
}

// prove no operation effect can start before commit confirmation
#[test]
fn effect_custody_exists_only_after_confirmed_commit_and_epoch_validation() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let scheduler = active_scheduler(9);
    let mut inputs = FixtureInputs::new(
        trace.clone(),
        Ok(ACQUISITION_NOW_MS),
        [Ok(ACQUISITION_NOW_MS + 1)],
        [Ok(FIRST_TOKEN)],
    );
    let mut database =
        FixtureDatabase::new(trace.clone(), Some(idle_row("leaderboard-rebuild", 1)));
    let acquired = acquire_admin_operation_lease(
        &scheduler,
        AdminOperationName::LeaderboardRebuild,
        &mut inputs,
        &mut database,
    )
    .unwrap();
    assert_eq!(
        event_count(&trace, |event| matches!(event, Event::Effect)),
        0
    );
    assert!(matches!(trace.borrow().last(), Some(Event::Commit(_))));
    let AdminOperationAcquisition::Acquired(committed) = acquired else {
        panic!("eligible row must return committed custody");
    };
    let effect_trace = trace.clone();
    let permit = committed
        .start(&scheduler, |permit| {
            effect_trace.borrow_mut().push(Event::Effect);
            permit
        })
        .unwrap();
    assert_eq!(permit.token(), FIRST_TOKEN);
    assert_eq!(
        permit.requested_operation(),
        AdminOperationName::LeaderboardRebuild
    );
    assert_eq!(
        event_count(&trace, |event| matches!(event, Event::Effect)),
        1
    );
}

// prove ambiguous commit discards once without rollback, replay or permit
#[test]
fn unknown_commit_outcome_discards_without_rollback_or_replay() {
    let trace = Rc::new(RefCell::new(Vec::new()));
    let scheduler = active_scheduler(10);
    let mut inputs = FixtureInputs::new(
        trace.clone(),
        Ok(ACQUISITION_NOW_MS),
        [Ok(ACQUISITION_NOW_MS + 1)],
        [Ok(FIRST_TOKEN)],
    );
    let mut database =
        FixtureDatabase::new(trace.clone(), Some(idle_row("leaderboard-rebuild", 1)));
    database.commit_result = Some(Err(FixtureError::Commit));
    database.discard_commit_result = Some(Err(FixtureError::Discard));
    let error = failure_of(acquire_admin_operation_lease(
        &scheduler,
        AdminOperationName::LeaderboardRebuild,
        &mut inputs,
        &mut database,
    ));
    assert!(matches!(
        error.failure,
        AdminOperationAcquisitionFailure::Database {
            phase: AdminOperationAcquisitionPhase::Commit,
            source: FixtureError::Commit,
        }
    ));
    assert_eq!(error.discard_failure, Some(FixtureError::Discard));
    assert_eq!(error.rollback_failure, None);
    assert_eq!(
        event_count(&trace, |event| matches!(event, Event::Begin(_))),
        1
    );
    assert_eq!(
        event_count(&trace, |event| matches!(event, Event::Commit(_))),
        1
    );
    assert_eq!(
        event_count(&trace, |event| matches!(event, Event::DiscardCommit)),
        1
    );
    assert_eq!(
        event_count(&trace, |event| matches!(event, Event::Rollback(_))),
        0
    );
    assert_eq!(
        event_count(&trace, |event| matches!(event, Event::Effect)),
        0
    );
}

// prove known precommit and begin failures preserve their cleanup evidence
#[test]
fn known_failures_roll_back_or_discard_at_the_correct_boundary() {
    let scheduler = active_scheduler(11);
    let trace = Rc::new(RefCell::new(Vec::new()));
    let mut inputs = FixtureInputs::new(
        trace.clone(),
        Ok(ACQUISITION_NOW_MS),
        [Ok(ACQUISITION_NOW_MS + 1)],
        [Ok(FIRST_TOKEN)],
    );
    let mut database =
        FixtureDatabase::new(trace.clone(), Some(idle_row("leaderboard-rebuild", 1)));
    database.mark_results.push_back(Err(FixtureError::Mark));
    database.rollback_result = Some(Err(FixtureError::Rollback));
    database.discard_rollback_result = Some(Err(FixtureError::Discard));
    let error = failure_of(acquire_admin_operation_lease(
        &scheduler,
        AdminOperationName::LeaderboardRebuild,
        &mut inputs,
        &mut database,
    ));
    assert!(matches!(
        error.failure,
        AdminOperationAcquisitionFailure::Database {
            phase: AdminOperationAcquisitionPhase::MarkRunning,
            source: FixtureError::Mark,
        }
    ));
    assert_eq!(error.rollback_failure, Some(FixtureError::Rollback));
    assert_eq!(error.discard_failure, Some(FixtureError::Discard));
    assert_eq!(
        event_count(&trace, |event| matches!(event, Event::Commit(_))),
        0
    );
    assert_eq!(
        event_count(&trace, |event| matches!(event, Event::Rollback(_))),
        1
    );
    assert_eq!(
        event_count(&trace, |event| matches!(event, Event::DiscardRollback)),
        1
    );

    let begin_trace = Rc::new(RefCell::new(Vec::new()));
    let mut begin_inputs = FixtureInputs::new(begin_trace.clone(), Ok(ACQUISITION_NOW_MS), [], []);
    let mut begin_database = FixtureDatabase::new(begin_trace.clone(), None);
    begin_database.begin_result = Some(Err(FixtureError::Begin));
    let begin_error = failure_of(acquire_admin_operation_lease(
        &scheduler,
        AdminOperationName::LeaderboardRebuild,
        &mut begin_inputs,
        &mut begin_database,
    ));
    assert!(matches!(
        begin_error.failure,
        AdminOperationAcquisitionFailure::Database {
            phase: AdminOperationAcquisitionPhase::Begin,
            source: FixtureError::Begin,
        }
    ));
    assert_eq!(
        event_count(&begin_trace, |event| matches!(event, Event::DiscardBegin)),
        1
    );
    assert_eq!(
        event_count(&begin_trace, |event| matches!(event, Event::Rollback(_))),
        0
    );
}

// prove inactive lifecycle states reject before any clock, entropy or transaction input
#[test]
fn stale_lost_and_draining_owners_reject_before_inputs() {
    let mut passive = SchedulerOwnership::booting();
    passive.mark_web_ready().unwrap();
    let mut lost = active_scheduler(12);
    lost.lose_owner(OwnerEpoch::new(12)).unwrap();
    let mut draining = active_scheduler(13);
    draining.begin_draining(Some(OwnerEpoch::new(13))).unwrap();
    let schedulers = [SchedulerOwnership::booting(), passive, lost, draining];
    // each closed lifecycle must fail before sampling any fixture input
    for scheduler in schedulers {
        let trace = Rc::new(RefCell::new(Vec::new()));
        let mut inputs = FixtureInputs::new(trace.clone(), Err(FixtureError::Input), [], []);
        let mut database = FixtureDatabase::new(trace.clone(), None);
        let error = failure_of(acquire_admin_operation_lease(
            &scheduler,
            AdminOperationName::WeatherForecastRefresh,
            &mut inputs,
            &mut database,
        ));
        assert!(matches!(
            error.failure,
            AdminOperationAcquisitionFailure::Admission(AdmissionError::Closed(_))
        ));
        assert!(trace.borrow().is_empty());
    }
}

// prove the final owner fence rejects loss, drain and newer-epoch replacement
#[test]
fn committed_custody_revalidates_loss_drain_and_epoch_replacement() {
    let scenarios = [SchedulerState::SchedulerLost, SchedulerState::Draining];
    // acquire separately because committed custody is consumed by final validation
    for (offset, terminal_state) in scenarios.into_iter().enumerate() {
        let epoch = 20 + offset as u64;
        let trace = Rc::new(RefCell::new(Vec::new()));
        let mut scheduler = active_scheduler(epoch);
        let mut inputs = FixtureInputs::new(
            trace.clone(),
            Ok(ACQUISITION_NOW_MS),
            [Ok(ACQUISITION_NOW_MS + 1)],
            [Ok(FIRST_TOKEN)],
        );
        let mut database =
            FixtureDatabase::new(trace.clone(), Some(idle_row("weather-forecast-refresh", 1)));
        let acquired = acquire_admin_operation_lease(
            &scheduler,
            AdminOperationName::WeatherForecastRefresh,
            &mut inputs,
            &mut database,
        )
        .unwrap();
        let AdminOperationAcquisition::Acquired(committed) = acquired else {
            panic!("fixture must acquire");
        };
        // transition to the selected closed state before invoking the callback
        match terminal_state {
            SchedulerState::SchedulerLost => scheduler.lose_owner(OwnerEpoch::new(epoch)).unwrap(),
            SchedulerState::Draining => scheduler
                .begin_draining(Some(OwnerEpoch::new(epoch)))
                .unwrap(),
            _ => unreachable!("fixture uses only final closed states"),
        }
        let effect_trace = trace.clone();
        let result = committed.start(&scheduler, |_| {
            effect_trace.borrow_mut().push(Event::Effect);
        });
        assert_eq!(result, Err(AdmissionError::Closed(terminal_state)));
        assert_eq!(
            event_count(&trace, |event| matches!(event, Event::Effect)),
            0
        );
    }

    let trace = Rc::new(RefCell::new(Vec::new()));
    let mut scheduler = active_scheduler(30);
    let mut inputs = FixtureInputs::new(
        trace.clone(),
        Ok(ACQUISITION_NOW_MS),
        [Ok(ACQUISITION_NOW_MS + 1)],
        [Ok(SECOND_TOKEN)],
    );
    let mut database =
        FixtureDatabase::new(trace.clone(), Some(idle_row("weather-forecast-refresh", 1)));
    let acquired = acquire_admin_operation_lease(
        &scheduler,
        AdminOperationName::WeatherForecastRefresh,
        &mut inputs,
        &mut database,
    )
    .unwrap();
    let AdminOperationAcquisition::Acquired(committed) = acquired else {
        panic!("fixture must acquire");
    };
    scheduler.stop_owner(OwnerEpoch::new(30)).unwrap();
    scheduler.activate(OwnerEpoch::new(31)).unwrap();
    let effect_trace = trace.clone();
    let result = committed.start(&scheduler, |_| {
        effect_trace.borrow_mut().push(Event::Effect);
    });
    assert_eq!(
        result,
        Err(AdmissionError::EpochMismatch {
            active: OwnerEpoch::new(31),
            ticket: OwnerEpoch::new(30),
        })
    );
    assert_eq!(
        event_count(&trace, |event| matches!(event, Event::Effect)),
        0
    );
}

// prove invalid clocks and deadlines fail at their typed transaction boundary
#[test]
fn date_and_deadline_failures_do_not_cross_later_inputs() {
    let scheduler = active_scheduler(40);
    let trace = Rc::new(RefCell::new(Vec::new()));
    let mut inputs = FixtureInputs::new(
        trace.clone(),
        Ok(ADMIN_OPERATION_JAVASCRIPT_DATE_LIMIT_MS + 1),
        [],
        [],
    );
    let mut database = FixtureDatabase::new(trace.clone(), None);
    let error = failure_of(acquire_admin_operation_lease(
        &scheduler,
        AdminOperationName::WeatherForecastRefresh,
        &mut inputs,
        &mut database,
    ));
    assert!(matches!(
        error.failure,
        AdminOperationAcquisitionFailure::InvalidDate {
            phase: AdminOperationAcquisitionPhase::AcquisitionClock,
        }
    ));
    assert_eq!(trace.borrow().as_slice(), [Event::AcquisitionClock]);

    let deadline_trace = Rc::new(RefCell::new(Vec::new()));
    let mut deadline_inputs = FixtureInputs::new(
        deadline_trace.clone(),
        Ok(ADMIN_OPERATION_JAVASCRIPT_DATE_LIMIT_MS),
        [],
        [Ok(FIRST_TOKEN)],
    );
    let mut deadline_database = FixtureDatabase::new(
        deadline_trace.clone(),
        Some(idle_row(
            "weather-forecast-refresh",
            ADMIN_OPERATION_JAVASCRIPT_DATE_LIMIT_MS,
        )),
    );
    let deadline_error = failure_of(acquire_admin_operation_lease(
        &scheduler,
        AdminOperationName::WeatherForecastRefresh,
        &mut deadline_inputs,
        &mut deadline_database,
    ));
    assert!(matches!(
        deadline_error.failure,
        AdminOperationAcquisitionFailure::InvalidLeaseDeadline
    ));
    assert_eq!(
        event_count(&deadline_trace, |event| matches!(event, Event::Token(_))),
        1
    );
    assert_eq!(
        event_count(&deadline_trace, |event| matches!(
            event,
            Event::ModelClock(_)
        )),
        0
    );
    assert_eq!(
        event_count(&deadline_trace, |event| matches!(event, Event::Rollback(_))),
        1
    );
}

// prove opaque incumbent and new tokens never appear in diagnostic formatting
#[test]
fn diagnostic_formatting_redacts_all_lease_tokens() {
    let row = classified_row(
        "weather-forecast-refresh",
        OperationStatus::Running,
        Some(ACQUISITION_NOW_MS + 1),
    );
    let row_debug = format!("{row:?}");
    assert!(row_debug.contains("<redacted>"));
    assert!(!row_debug.contains("incumbent-token"));

    let mutation = MarkAdminOperationRunning {
        lease_expires_at_ms: ACQUISITION_NOW_MS + 900_000,
        lease_token: FIRST_TOKEN_TEXT,
        operation: "weather-forecast-refresh",
        started_at_ms: ACQUISITION_NOW_MS,
        updated_at_ms: ACQUISITION_NOW_MS + 1,
    };
    let mutation_debug = format!("{mutation:?}");
    assert!(mutation_debug.contains("<redacted>"));
    assert!(!mutation_debug.contains(FIRST_TOKEN_TEXT));

    let trace = Rc::new(RefCell::new(Vec::new()));
    let scheduler = active_scheduler(50);
    let mut inputs = FixtureInputs::new(
        trace.clone(),
        Ok(ACQUISITION_NOW_MS),
        [Ok(ACQUISITION_NOW_MS + 1)],
        [Ok(FIRST_TOKEN)],
    );
    let mut database = FixtureDatabase::new(trace, Some(idle_row("weather-forecast-refresh", 1)));
    let acquired = acquire_admin_operation_lease(
        &scheduler,
        AdminOperationName::WeatherForecastRefresh,
        &mut inputs,
        &mut database,
    )
    .unwrap();
    let AdminOperationAcquisition::Acquired(committed) = acquired else {
        panic!("fixture must acquire");
    };
    let committed_debug = format!("{committed:?}");
    assert!(committed_debug.contains("<redacted>"));
    assert!(!committed_debug.contains(FIRST_TOKEN_TEXT));
    let permit = committed.start(&scheduler, |permit| permit).unwrap();
    let permit_debug = format!("{permit:?}");
    assert!(permit_debug.contains("<redacted>"));
    assert!(!permit_debug.contains(FIRST_TOKEN_TEXT));
}
