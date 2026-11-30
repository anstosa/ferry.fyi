//! Durable owner-epoch-bound acquisition of the shared admin-operation row.

extern crate alloc;

use alloc::{format, string::String, vec::Vec};
use core::fmt;

use super::{
    admin_operation::{ADMIN_OPERATION_LEASE_MS, LeaseToken, OperationStatus},
    openai_camera_refresh::{OPENAI_CAMERA_LEASE_RELEASE_EARLY_MS, OPENAI_CAMERA_SLOT_MS},
    ownership::{AdmissionError, AdmissionTicket, SchedulerOwnership},
};
use crate::{
    api::admin_operations_route::AdminOperationName,
    persistence::admin_operation_sql::{
        AdminOperationStatement, BEGIN, COMMIT, ENSURE_ROW, LOCK_ROW, MARK_RUNNING, ROLLBACK,
    },
};

/// Match ECMAScript Date TimeClip bounds used by the TypeScript source.
pub const ADMIN_OPERATION_JAVASCRIPT_DATE_LIMIT_MS: i64 = 8_640_000_000_000_000;

/// Collapse the exact seven WSF registry entries onto their existing shared row.
pub const fn admin_operation_lease_operation(operation: AdminOperationName) -> AdminOperationName {
    // only the source WSF set shares the composite refresh row
    match operation {
        AdminOperationName::ScheduleRefresh
        | AdminOperationName::WsfDailyRefresh
        | AdminOperationName::WsfLongRefresh
        | AdminOperationName::WsfNotifyingRefresh
        | AdminOperationName::WsfRefresh
        | AdminOperationName::WsfShortNotifyingRefresh
        | AdminOperationName::WsfShortRefresh => AdminOperationName::WsfRefresh,
        other => other,
    }
}

/// Derive the source registry deadline from acquisition time, including signed dates.
pub fn admin_operation_lease_expires_at(
    operation: AdminOperationName,
    acquisition_now_ms: i64,
) -> Option<i64> {
    // invalid JavaScript dates must never reach a timestamptz bind
    if !is_javascript_date(acquisition_now_ms) {
        return None;
    }
    // the OpenAI registry entry uses JavaScript Math.floor slot arithmetic
    let expires_at_ms = if operation == AdminOperationName::OpenaiCameraLineDetectionRefresh {
        let slot_start_ms = acquisition_now_ms
            .div_euclid(OPENAI_CAMERA_SLOT_MS)
            .checked_mul(OPENAI_CAMERA_SLOT_MS)?;
        slot_start_ms.checked_add(OPENAI_CAMERA_SLOT_MS - OPENAI_CAMERA_LEASE_RELEASE_EARLY_MS)?
    } else {
        acquisition_now_ms.checked_add(ADMIN_OPERATION_LEASE_MS)?
    };
    // constructing an out-of-range Date would produce Invalid Date in Node
    is_javascript_date(expires_at_ms).then_some(expires_at_ms)
}

/// One decoded row returned by the exact operation-status SQL projection.
#[derive(Clone, Eq, PartialEq)]
pub struct AdminOperationLeaseRow {
    pub created_at_ms: i64,
    pub ended_at_ms: Option<i64>,
    pub error: Option<String>,
    pub lease_expires_at_ms: Option<i64>,
    pub lease_token: Option<String>,
    pub operation: String,
    pub result: Option<String>,
    pub started_at_ms: Option<i64>,
    pub status: OperationStatus,
    pub updated_at_ms: i64,
}

impl fmt::Debug for AdminOperationLeaseRow {
    /// Redact the opaque incumbent token from diagnostic formatting.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AdminOperationLeaseRow")
            .field("created_at_ms", &self.created_at_ms)
            .field("ended_at_ms", &self.ended_at_ms)
            .field("error", &self.error)
            .field("lease_expires_at_ms", &self.lease_expires_at_ms)
            .field(
                "lease_token",
                &self.lease_token.as_ref().map(|_| "<redacted>"),
            )
            .field("operation", &self.operation)
            .field("result", &self.result)
            .field("started_at_ms", &self.started_at_ms)
            .field("status", &self.status)
            .field("updated_at_ms", &self.updated_at_ms)
            .finish()
    }
}

/// The public operation state, deliberately excluding the opaque lease token.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminOperationLeaseState {
    pub ended_at_ms: Option<i64>,
    pub error: Option<String>,
    pub lease_expires_at_ms: Option<i64>,
    pub operation: AdminOperationName,
    pub result: Option<String>,
    pub started_at_ms: Option<i64>,
    pub status: OperationStatus,
}

/// Bind all values used by the single running-state mutation.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct MarkAdminOperationRunning<'a> {
    pub lease_expires_at_ms: i64,
    pub lease_token: &'a str,
    pub operation: &'static str,
    pub started_at_ms: i64,
    pub updated_at_ms: i64,
}

impl fmt::Debug for MarkAdminOperationRunning<'_> {
    /// Redact the new token while retaining all non-secret bind evidence.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("MarkAdminOperationRunning")
            .field("lease_expires_at_ms", &self.lease_expires_at_ms)
            .field("lease_token", &"<redacted>")
            .field("operation", &self.operation)
            .field("started_at_ms", &self.started_at_ms)
            .field("updated_at_ms", &self.updated_at_ms)
            .finish()
    }
}

/// Supply clocks and entropy without granting them transaction ownership.
pub trait AdminOperationAcquisitionInputs {
    type Error;

    /// Sample the acquisition start instant before opening a transaction.
    fn acquisition_now_ms(&mut self) -> Result<i64, Self::Error>;

    /// Sample a model timestamp only immediately before a possible mutation.
    fn model_now_ms(&mut self) -> Result<i64, Self::Error>;

    /// Generate a token only after a locked row is proven available.
    fn new_lease_token(&mut self) -> Result<LeaseToken, Self::Error>;
}

/// Execute only the prepared acquisition SQL and own suspect-session disposal.
pub trait AdminOperationAcquisitionDatabase {
    type Error;

    /// Start one transaction with the declared begin statement.
    fn begin(&mut self, statement: AdminOperationStatement) -> Result<(), Self::Error>;

    /// Retire connection state after begin may have partially succeeded.
    fn discard_failed_begin(&mut self) -> Result<(), Self::Error>;

    /// Lock zero or one exact physical operation row.
    fn lock_row(
        &mut self,
        statement: AdminOperationStatement,
        operation: &'static str,
    ) -> Result<Vec<AdminOperationLeaseRow>, Self::Error>;

    /// Attempt the first-use idle insert and report affected-row cardinality.
    fn ensure_row(
        &mut self,
        statement: AdminOperationStatement,
        operation: &'static str,
        created_and_updated_at_ms: i64,
    ) -> Result<u64, Self::Error>;

    /// Mark the held row running and return its exact post-mutation projection.
    fn mark_running(
        &mut self,
        statement: AdminOperationStatement,
        mutation: MarkAdminOperationRunning<'_>,
    ) -> Result<Vec<AdminOperationLeaseRow>, Self::Error>;

    /// Return success only after PostgreSQL confirms commit.
    fn commit(&mut self, statement: AdminOperationStatement) -> Result<(), Self::Error>;

    /// Retire an ambiguously committed transaction without blind rollback.
    fn discard_failed_commit(&mut self) -> Result<(), Self::Error>;

    /// Roll back one confirmed precommit failure exactly once.
    fn rollback(&mut self, statement: AdminOperationStatement) -> Result<(), Self::Error>;

    /// Retire a session whose rollback did not complete successfully.
    fn discard_failed_rollback(&mut self) -> Result<(), Self::Error>;
}

/// Name the exact acquisition step that failed closed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminOperationAcquisitionPhase {
    Admission,
    AcquisitionClock,
    LeaseDeadline,
    Begin,
    ExistingLock,
    FirstUseClock,
    FirstUseInsert,
    FirstUseRelock,
    Token,
    MutationClock,
    MarkRunning,
    Commit,
}

/// State the row-count contract enforced at every database boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminOperationCardinality {
    ZeroOrOne,
    ExactlyOne,
}

/// Identify one invalid returned-field contract without accepting partial state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminOperationRowMismatch {
    CreatedAt,
    EndedAt,
    Error,
    LeaseExpiresAt,
    LeaseToken,
    Operation,
    Result,
    StartedAt,
    Status,
    UpdatedAt,
}

/// Preserve the primary failure separately from transaction cleanup evidence.
pub enum AdminOperationAcquisitionFailure<I, D> {
    Admission(AdmissionError),
    Input {
        phase: AdminOperationAcquisitionPhase,
        source: I,
    },
    InvalidDate {
        phase: AdminOperationAcquisitionPhase,
    },
    InvalidLeaseDeadline,
    Database {
        phase: AdminOperationAcquisitionPhase,
        source: D,
    },
    Cardinality {
        expected: AdminOperationCardinality,
        observed: u64,
        phase: AdminOperationAcquisitionPhase,
    },
    RowMismatch {
        field: AdminOperationRowMismatch,
        phase: AdminOperationAcquisitionPhase,
    },
}

impl<I, D> fmt::Debug for AdminOperationAcquisitionFailure<I, D> {
    /// Format phases and contracts without echoing clock, driver or token-adjacent errors.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        // every source-bearing branch is deliberately redacted
        match self {
            Self::Admission(source) => formatter.debug_tuple("Admission").field(source).finish(),
            Self::Input { phase, .. } => formatter
                .debug_struct("Input")
                .field("phase", phase)
                .field("source", &"<redacted>")
                .finish(),
            Self::InvalidDate { phase } => formatter
                .debug_struct("InvalidDate")
                .field("phase", phase)
                .finish(),
            Self::InvalidLeaseDeadline => formatter.write_str("InvalidLeaseDeadline"),
            Self::Database { phase, .. } => formatter
                .debug_struct("Database")
                .field("phase", phase)
                .field("source", &"<redacted>")
                .finish(),
            Self::Cardinality {
                expected,
                observed,
                phase,
            } => formatter
                .debug_struct("Cardinality")
                .field("expected", expected)
                .field("observed", observed)
                .field("phase", phase)
                .finish(),
            Self::RowMismatch { field, phase } => formatter
                .debug_struct("RowMismatch")
                .field("field", field)
                .field("phase", phase)
                .finish(),
        }
    }
}

/// Report rollback and retirement failures without replacing the primary cause.
pub struct AdminOperationAcquisitionError<I, D> {
    pub discard_failure: Option<D>,
    pub failure: AdminOperationAcquisitionFailure<I, D>,
    pub rollback_failure: Option<D>,
}

impl<I, D> fmt::Debug for AdminOperationAcquisitionError<I, D> {
    /// Expose cleanup presence while redacting adapter-owned error details.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AdminOperationAcquisitionError")
            .field("failure", &self.failure)
            .field("rollback_failed", &self.rollback_failure.is_some())
            .field("discard_failed", &self.discard_failure.is_some())
            .finish()
    }
}

/// Return either an unexpired incumbent or a known-committed guarded lease.
#[derive(Debug, Eq, PartialEq)]
#[must_use = "a committed lease must be owner-revalidated before starting its operation"]
pub enum AdminOperationAcquisition {
    Busy(AdminOperationLeaseState),
    Acquired(CommittedAdminOperationLease),
}

/// Hold known-committed custody while withholding the raw token until revalidation.
#[derive(Eq, PartialEq)]
#[must_use = "call start to revalidate the scheduler epoch before the downstream effect"]
pub struct CommittedAdminOperationLease {
    lease_operation: AdminOperationName,
    requested_operation: AdminOperationName,
    state: AdminOperationLeaseState,
    ticket: AdmissionTicket,
    token: LeaseToken,
}

impl fmt::Debug for CommittedAdminOperationLease {
    /// Redact committed token bytes from pre-effect diagnostics.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CommittedAdminOperationLease")
            .field("lease_operation", &self.lease_operation)
            .field("requested_operation", &self.requested_operation)
            .field("state", &self.state)
            .field("ticket", &self.ticket)
            .field("token", &"<redacted>")
            .finish()
    }
}

impl CommittedAdminOperationLease {
    /// Read the committed token-free state for logging or response projection.
    pub const fn state(&self) -> &AdminOperationLeaseState {
        &self.state
    }

    /// Revalidate the exact owner epoch and invoke the downstream start boundary immediately.
    pub fn start<T>(
        self,
        scheduler: &SchedulerOwnership,
        start: impl FnOnce(AdminOperationRunPermit) -> T,
    ) -> Result<T, AdmissionError> {
        scheduler.validate(self.ticket)?;
        Ok(start(AdminOperationRunPermit {
            lease_operation: self.lease_operation,
            requested_operation: self.requested_operation,
            state: self.state,
            ticket: self.ticket,
            token: self.token,
        }))
    }
}

/// Carry effect custody only after the committed owner ticket was revalidated.
#[derive(Eq, PartialEq)]
pub struct AdminOperationRunPermit {
    lease_operation: AdminOperationName,
    requested_operation: AdminOperationName,
    state: AdminOperationLeaseState,
    ticket: AdmissionTicket,
    token: LeaseToken,
}

impl fmt::Debug for AdminOperationRunPermit {
    /// Redact committed token bytes from post-admission diagnostics.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AdminOperationRunPermit")
            .field("lease_operation", &self.lease_operation)
            .field("requested_operation", &self.requested_operation)
            .field("state", &self.state)
            .field("ticket", &self.ticket)
            .field("token", &"<redacted>")
            .finish()
    }
}

impl AdminOperationRunPermit {
    /// Return the physical row key needed by later token-fenced writes.
    pub const fn lease_operation(&self) -> AdminOperationName {
        self.lease_operation
    }

    /// Return the logical registry entry whose body may now start.
    pub const fn requested_operation(&self) -> AdminOperationName {
        self.requested_operation
    }

    /// Return the committed token for later heartbeat and finalization custody.
    pub const fn token(&self) -> LeaseToken {
        self.token
    }

    /// Return the exact committed running state without its encoded token.
    pub const fn state(&self) -> &AdminOperationLeaseState {
        &self.state
    }

    /// retain the exact admitted owner epoch for sibling lifecycle revalidation.
    pub(super) const fn ticket(&self) -> AdmissionTicket {
        self.ticket
    }
}

/// Acquire one shared operation row without running, renewing or finishing the job.
pub fn acquire_admin_operation_lease<I, D>(
    scheduler: &SchedulerOwnership,
    requested_operation: AdminOperationName,
    inputs: &mut I,
    database: &mut D,
) -> Result<AdminOperationAcquisition, AdminOperationAcquisitionError<I::Error, D::Error>>
where
    I: AdminOperationAcquisitionInputs,
    D: AdminOperationAcquisitionDatabase,
{
    let ticket = scheduler
        .admit()
        .map_err(|source| acquisition_error(AdminOperationAcquisitionFailure::Admission(source)))?;
    let acquisition_now_ms = inputs.acquisition_now_ms().map_err(|source| {
        acquisition_error(AdminOperationAcquisitionFailure::Input {
            phase: AdminOperationAcquisitionPhase::AcquisitionClock,
            source,
        })
    })?;
    // acquisition cannot persist a timestamp that Node would reject as Invalid Date
    if !is_javascript_date(acquisition_now_ms) {
        return Err(acquisition_error(
            AdminOperationAcquisitionFailure::InvalidDate {
                phase: AdminOperationAcquisitionPhase::AcquisitionClock,
            },
        ));
    }
    let lease_operation = admin_operation_lease_operation(requested_operation);

    // a failed begin may have changed connection state, so always retire it
    if let Err(source) = database.begin(BEGIN) {
        return Err(AdminOperationAcquisitionError {
            discard_failure: database.discard_failed_begin().err(),
            failure: AdminOperationAcquisitionFailure::Database {
                phase: AdminOperationAcquisitionPhase::Begin,
                source,
            },
            rollback_failure: None,
        });
    }

    let pending = acquire_in_transaction(
        ticket,
        requested_operation,
        lease_operation,
        acquisition_now_ms,
        inputs,
        database,
    );
    // confirmed precommit failures receive one rollback and no retry
    let pending = match pending {
        Ok(pending) => pending,
        Err(failure) => {
            return Err(rollback_after_failure(database, failure));
        }
    };

    // commit failure is ambiguous, so discard without rollback or granting a permit
    if let Err(source) = database.commit(COMMIT) {
        return Err(AdminOperationAcquisitionError {
            discard_failure: database.discard_failed_commit().err(),
            failure: AdminOperationAcquisitionFailure::Database {
                phase: AdminOperationAcquisitionPhase::Commit,
                source,
            },
            rollback_failure: None,
        });
    }
    Ok(pending)
}

/// Execute the lock-first acquisition body while the caller owns the transaction.
fn acquire_in_transaction<I, D>(
    ticket: AdmissionTicket,
    requested_operation: AdminOperationName,
    lease_operation: AdminOperationName,
    acquisition_now_ms: i64,
    inputs: &mut I,
    database: &mut D,
) -> Result<AdminOperationAcquisition, AdminOperationAcquisitionFailure<I::Error, D::Error>>
where
    I: AdminOperationAcquisitionInputs,
    D: AdminOperationAcquisitionDatabase,
{
    let operation_key = lease_operation.as_str();
    // source audit found no supported deletes, so the held primary-key row is stable
    let rows = database
        .lock_row(LOCK_ROW, operation_key)
        .map_err(|source| AdminOperationAcquisitionFailure::Database {
            phase: AdminOperationAcquisitionPhase::ExistingLock,
            source,
        })?;
    let mut row = optional_locked_row(
        rows,
        operation_key,
        AdminOperationAcquisitionPhase::ExistingLock,
    )?;

    // only absence pays the insert clock and conflict-safe insert round trips
    if row.is_none() {
        let created_at_ms =
            inputs
                .model_now_ms()
                .map_err(|source| AdminOperationAcquisitionFailure::Input {
                    phase: AdminOperationAcquisitionPhase::FirstUseClock,
                    source,
                })?;
        // first-use Sequelize timestamps share one valid model instant
        if !is_javascript_date(created_at_ms) {
            return Err(AdminOperationAcquisitionFailure::InvalidDate {
                phase: AdminOperationAcquisitionPhase::FirstUseClock,
            });
        }
        let inserted = database
            .ensure_row(ENSURE_ROW, operation_key, created_at_ms)
            .map_err(|source| AdminOperationAcquisitionFailure::Database {
                phase: AdminOperationAcquisitionPhase::FirstUseInsert,
                source,
            })?;
        // one exact primary key can insert at most one row
        if inserted > 1 {
            return Err(AdminOperationAcquisitionFailure::Cardinality {
                expected: AdminOperationCardinality::ZeroOrOne,
                observed: inserted,
                phase: AdminOperationAcquisitionPhase::FirstUseInsert,
            });
        }
        let relocked = database
            .lock_row(LOCK_ROW, operation_key)
            .map_err(|source| AdminOperationAcquisitionFailure::Database {
                phase: AdminOperationAcquisitionPhase::FirstUseRelock,
                source,
            })?;
        let relocked = exactly_one_locked_row(
            relocked,
            operation_key,
            AdminOperationAcquisitionPhase::FirstUseRelock,
        )?;
        // a successful local insert must retain its one sampled model timestamp
        if inserted == 1 && relocked.created_at_ms != created_at_ms {
            return Err(AdminOperationAcquisitionFailure::RowMismatch {
                field: AdminOperationRowMismatch::CreatedAt,
                phase: AdminOperationAcquisitionPhase::FirstUseRelock,
            });
        }
        // insertion initializes both non-null Sequelize timestamps identically
        if inserted == 1 && relocked.updated_at_ms != created_at_ms {
            return Err(AdminOperationAcquisitionFailure::RowMismatch {
                field: AdminOperationRowMismatch::UpdatedAt,
                phase: AdminOperationAcquisitionPhase::FirstUseRelock,
            });
        }
        row = Some(relocked);
    }
    // the absence branch always replaces the option with its exact re-lock
    let Some(row) = row else {
        return Err(AdminOperationAcquisitionFailure::Cardinality {
            expected: AdminOperationCardinality::ExactlyOne,
            observed: 0,
            phase: AdminOperationAcquisitionPhase::FirstUseRelock,
        });
    };

    // exactly mirror running + non-null expiry strictly after acquisition time
    if row.status == OperationStatus::Running
        && row
            .lease_expires_at_ms
            .is_some_and(|expires_at_ms| expires_at_ms > acquisition_now_ms)
    {
        return Ok(AdminOperationAcquisition::Busy(state_from_row(
            lease_operation,
            &row,
        )));
    }

    let token =
        inputs
            .new_lease_token()
            .map_err(|source| AdminOperationAcquisitionFailure::Input {
                phase: AdminOperationAcquisitionPhase::Token,
                source,
            })?;
    let encoded_token = encode_lease_token(token);
    let lease_expires_at_ms = admin_operation_lease_expires_at(lease_operation, acquisition_now_ms)
        .ok_or(AdminOperationAcquisitionFailure::InvalidLeaseDeadline)?;
    let updated_at_ms =
        inputs
            .model_now_ms()
            .map_err(|source| AdminOperationAcquisitionFailure::Input {
                phase: AdminOperationAcquisitionPhase::MutationClock,
                source,
            })?;
    // each running mutation carries its own valid Sequelize model timestamp
    if !is_javascript_date(updated_at_ms) {
        return Err(AdminOperationAcquisitionFailure::InvalidDate {
            phase: AdminOperationAcquisitionPhase::MutationClock,
        });
    }
    let mutation = MarkAdminOperationRunning {
        lease_expires_at_ms,
        lease_token: &encoded_token,
        operation: operation_key,
        started_at_ms: acquisition_now_ms,
        updated_at_ms,
    };
    let updated = database
        .mark_running(MARK_RUNNING, mutation)
        .map_err(|source| AdminOperationAcquisitionFailure::Database {
            phase: AdminOperationAcquisitionPhase::MarkRunning,
            source,
        })?;
    let updated = exactly_one_locked_row(
        updated,
        operation_key,
        AdminOperationAcquisitionPhase::MarkRunning,
    )?;
    validate_running_row(
        &updated,
        row.created_at_ms,
        acquisition_now_ms,
        lease_expires_at_ms,
        updated_at_ms,
        &encoded_token,
    )?;
    let state = state_from_row(lease_operation, &updated);
    Ok(AdminOperationAcquisition::Acquired(
        CommittedAdminOperationLease {
            lease_operation,
            requested_operation,
            state,
            ticket,
            token,
        },
    ))
}

/// Accept zero or one locked row and reject a mismatched physical identity.
fn optional_locked_row<I, D>(
    mut rows: Vec<AdminOperationLeaseRow>,
    operation: &'static str,
    phase: AdminOperationAcquisitionPhase,
) -> Result<Option<AdminOperationLeaseRow>, AdminOperationAcquisitionFailure<I, D>> {
    // the primary-key lookup can only be absent or singular
    if rows.len() > 1 {
        return Err(AdminOperationAcquisitionFailure::Cardinality {
            expected: AdminOperationCardinality::ZeroOrOne,
            observed: rows.len() as u64,
            phase,
        });
    }
    let row = rows.pop();
    // a driver must not substitute another operation row
    if row.as_ref().is_some_and(|row| row.operation != operation) {
        return Err(AdminOperationAcquisitionFailure::RowMismatch {
            field: AdminOperationRowMismatch::Operation,
            phase,
        });
    }
    Ok(row)
}

/// Require exactly one locked row after insert or running update.
fn exactly_one_locked_row<I, D>(
    rows: Vec<AdminOperationLeaseRow>,
    operation: &'static str,
    phase: AdminOperationAcquisitionPhase,
) -> Result<AdminOperationLeaseRow, AdminOperationAcquisitionFailure<I, D>> {
    // retain the observed count before consuming the vector
    if rows.len() != 1 {
        return Err(AdminOperationAcquisitionFailure::Cardinality {
            expected: AdminOperationCardinality::ExactlyOne,
            observed: rows.len() as u64,
            phase,
        });
    }
    // the checked single-element vector must still fail closed if consumption disagrees
    let Some(row) = rows.into_iter().next() else {
        return Err(AdminOperationAcquisitionFailure::Cardinality {
            expected: AdminOperationCardinality::ExactlyOne,
            observed: 0,
            phase,
        });
    };
    // the database adapter must retain the requested primary key
    if row.operation != operation {
        return Err(AdminOperationAcquisitionFailure::RowMismatch {
            field: AdminOperationRowMismatch::Operation,
            phase,
        });
    }
    Ok(row)
}

/// Verify the running update reset and returned every source-owned field exactly.
fn validate_running_row<I, D>(
    row: &AdminOperationLeaseRow,
    expected_created_at_ms: i64,
    expected_started_at_ms: i64,
    expected_expires_at_ms: i64,
    expected_updated_at_ms: i64,
    expected_token: &str,
) -> Result<(), AdminOperationAcquisitionFailure<I, D>> {
    let phase = AdminOperationAcquisitionPhase::MarkRunning;
    // running updates never rewrite the original creation instant
    if row.created_at_ms != expected_created_at_ms {
        return Err(AdminOperationAcquisitionFailure::RowMismatch {
            field: AdminOperationRowMismatch::CreatedAt,
            phase,
        });
    }
    // a takeover clears the prior terminal instant
    if row.ended_at_ms.is_some() {
        return Err(AdminOperationAcquisitionFailure::RowMismatch {
            field: AdminOperationRowMismatch::EndedAt,
            phase,
        });
    }
    // a takeover clears the prior error detail
    if row.error.is_some() {
        return Err(AdminOperationAcquisitionFailure::RowMismatch {
            field: AdminOperationRowMismatch::Error,
            phase,
        });
    }
    // the fixed or standard deadline must be returned without adjustment
    if row.lease_expires_at_ms != Some(expected_expires_at_ms) {
        return Err(AdminOperationAcquisitionFailure::RowMismatch {
            field: AdminOperationRowMismatch::LeaseExpiresAt,
            phase,
        });
    }
    // only the newly generated token can own the returned row
    if row.lease_token.as_deref() != Some(expected_token) {
        return Err(AdminOperationAcquisitionFailure::RowMismatch {
            field: AdminOperationRowMismatch::LeaseToken,
            phase,
        });
    }
    // a takeover clears the prior result detail
    if row.result.is_some() {
        return Err(AdminOperationAcquisitionFailure::RowMismatch {
            field: AdminOperationRowMismatch::Result,
            phase,
        });
    }
    // startedAt is the acquisition instant, not a scheduled fire date
    if row.started_at_ms != Some(expected_started_at_ms) {
        return Err(AdminOperationAcquisitionFailure::RowMismatch {
            field: AdminOperationRowMismatch::StartedAt,
            phase,
        });
    }
    // only the running status grants post-commit custody
    if row.status != OperationStatus::Running {
        return Err(AdminOperationAcquisitionFailure::RowMismatch {
            field: AdminOperationRowMismatch::Status,
            phase,
        });
    }
    // Sequelize updatedAt is sampled separately from startedAt
    if row.updated_at_ms != expected_updated_at_ms {
        return Err(AdminOperationAcquisitionFailure::RowMismatch {
            field: AdminOperationRowMismatch::UpdatedAt,
            phase,
        });
    }
    Ok(())
}

/// Project source-visible state without reading or validating an incumbent token.
pub(super) fn state_from_row(
    operation: AdminOperationName,
    row: &AdminOperationLeaseRow,
) -> AdminOperationLeaseState {
    AdminOperationLeaseState {
        ended_at_ms: row.ended_at_ms,
        error: row.error.clone(),
        lease_expires_at_ms: row.lease_expires_at_ms,
        operation,
        result: row.result.clone(),
        started_at_ms: row.started_at_ms,
        status: row.status,
    }
}

/// Encode the package-free opaque bytes with the source UUID text layout.
pub(super) fn encode_lease_token(token: LeaseToken) -> String {
    let bytes = token.0;
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0],
        bytes[1],
        bytes[2],
        bytes[3],
        bytes[4],
        bytes[5],
        bytes[6],
        bytes[7],
        bytes[8],
        bytes[9],
        bytes[10],
        bytes[11],
        bytes[12],
        bytes[13],
        bytes[14],
        bytes[15]
    )
}

/// Recognize the inclusive ECMAScript Date TimeClip range.
pub(super) const fn is_javascript_date(value_ms: i64) -> bool {
    value_ms >= -ADMIN_OPERATION_JAVASCRIPT_DATE_LIMIT_MS
        && value_ms <= ADMIN_OPERATION_JAVASCRIPT_DATE_LIMIT_MS
}

/// Roll back one precommit failure and retire the session if rollback fails.
fn rollback_after_failure<I, D>(
    database: &mut D,
    failure: AdminOperationAcquisitionFailure<I, D::Error>,
) -> AdminOperationAcquisitionError<I, D::Error>
where
    D: AdminOperationAcquisitionDatabase,
{
    // a failed rollback makes the connection state suspect and unusable
    match database.rollback(ROLLBACK) {
        Ok(()) => AdminOperationAcquisitionError {
            discard_failure: None,
            failure,
            rollback_failure: None,
        },
        Err(rollback_failure) => AdminOperationAcquisitionError {
            discard_failure: database.discard_failed_rollback().err(),
            failure,
            rollback_failure: Some(rollback_failure),
        },
    }
}

/// Construct an error that occurred before a transaction was opened.
fn acquisition_error<I, D>(
    failure: AdminOperationAcquisitionFailure<I, D>,
) -> AdminOperationAcquisitionError<I, D> {
    AdminOperationAcquisitionError {
        discard_failure: None,
        failure,
        rollback_failure: None,
    }
}

#[cfg(test)]
#[path = "admin_operation_acquisition_tests.rs"]
mod tests;
