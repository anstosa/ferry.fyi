//! deterministic renewal and terminal lifecycle for one committed admin-operation lease.

extern crate alloc;

use alloc::vec::Vec;
use core::fmt;

use super::{
    admin_operation::{
        ADMIN_OPERATION_LEASE_MS, ADMIN_OPERATION_LEASE_RENEWAL_MS, LeaseOutcome, LeaseToken,
        OperationStatus,
    },
    admin_operation_acquisition::{
        AdminOperationCardinality, AdminOperationLeaseRow, AdminOperationLeaseState,
        AdminOperationRowMismatch, AdminOperationRunPermit, encode_lease_token, is_javascript_date,
        state_from_row,
    },
    ownership::{AdmissionError, AdmissionTicket, SchedulerOwnership},
};
use crate::{
    api::admin_operations_route::AdminOperationName,
    persistence::admin_operation_sql::{AdminOperationStatement, FINISH, READ_STATE, RENEW},
};

/// the source runner only schedules heartbeats for ordinary fifteen-minute leases.
pub const ADMIN_OPERATION_HEARTBEAT_MS: i64 = ADMIN_OPERATION_LEASE_RENEWAL_MS;

/// supply separate business and model timestamps for every attempted write.
pub trait AdminOperationRunInputs {
    type Error;

    /// sample the instant used by lease or terminal business fields.
    fn lease_now_ms(&mut self) -> Result<i64, Self::Error>;

    /// sample the independent sequelize-style model update timestamp.
    fn model_now_ms(&mut self) -> Result<i64, Self::Error>;
}

/// execute exact token-fenced lifecycle sql without choosing a driver crate.
pub trait AdminOperationRunDatabase {
    type Error;

    /// extend one running row and return its known affected-row count.
    fn renew_lease(
        &mut self,
        statement: AdminOperationStatement,
        mutation: RenewAdminOperationLease<'_>,
    ) -> Result<u64, Self::Error>;

    /// finish one running row and return its known affected-row count.
    fn finish_operation(
        &mut self,
        statement: AdminOperationStatement,
        mutation: FinishAdminOperationLease<'_>,
    ) -> Result<u64, Self::Error>;

    /// read the authoritative physical row after a known finish acknowledgement.
    fn read_state(
        &mut self,
        statement: AdminOperationStatement,
        operation: &'static str,
    ) -> Result<Vec<AdminOperationLeaseRow>, Self::Error>;
}

/// bind all values used by one exact renewal mutation.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct RenewAdminOperationLease<'a> {
    pub lease_expires_at_ms: i64,
    pub lease_token: &'a str,
    pub operation: &'static str,
    pub updated_at_ms: i64,
}

impl fmt::Debug for RenewAdminOperationLease<'_> {
    /// redact the token while retaining non-secret bind evidence.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RenewAdminOperationLease")
            .field("lease_expires_at_ms", &self.lease_expires_at_ms)
            .field("lease_token", &"<redacted>")
            .field("operation", &self.operation)
            .field("updated_at_ms", &self.updated_at_ms)
            .finish()
    }
}

/// bind exact source literals and separate timestamps for one terminal mutation.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct FinishAdminOperationLease<'a> {
    pub ended_at_ms: i64,
    pub error: Option<&'static str>,
    pub lease_token: &'a str,
    pub operation: &'static str,
    pub result: Option<&'static str>,
    pub status: OperationStatus,
    pub updated_at_ms: i64,
}

impl fmt::Debug for FinishAdminOperationLease<'_> {
    /// redact the token while retaining exact public outcome evidence.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("FinishAdminOperationLease")
            .field("ended_at_ms", &self.ended_at_ms)
            .field("error", &self.error)
            .field("lease_token", &"<redacted>")
            .field("operation", &self.operation)
            .field("result", &self.result)
            .field("status", &self.status)
            .field("updated_at_ms", &self.updated_at_ms)
            .finish()
    }
}

/// name the lifecycle boundary that failed closed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminOperationRunPhase {
    RenewalClock,
    RenewalDeadline,
    RenewalModelClock,
    Renew,
    FinishClock,
    FinishModelClock,
    Finish,
    ReadState,
}

/// preserve adapter failures without making their details diagnostic output.
pub enum AdminOperationRunFailure<I, D> {
    Admission(AdmissionError),
    Input {
        phase: AdminOperationRunPhase,
        source: I,
    },
    InvalidDate {
        phase: AdminOperationRunPhase,
    },
    LeaseDeadlineOverflow,
    Database {
        phase: AdminOperationRunPhase,
        source: D,
    },
    FenceLost {
        phase: AdminOperationRunPhase,
    },
    Cardinality {
        expected: AdminOperationCardinality,
        observed: u64,
        phase: AdminOperationRunPhase,
    },
    RowMismatch {
        field: AdminOperationRowMismatch,
        phase: AdminOperationRunPhase,
    },
}

impl<I, D> fmt::Debug for AdminOperationRunFailure<I, D> {
    /// format contracts while redacting clock, database and token-adjacent sources.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        // source-bearing branches never delegate formatting to adapters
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
            Self::LeaseDeadlineOverflow => formatter.write_str("LeaseDeadlineOverflow"),
            Self::Database { phase, .. } => formatter
                .debug_struct("Database")
                .field("phase", phase)
                .field("source", &"<redacted>")
                .finish(),
            Self::FenceLost { phase } => formatter
                .debug_struct("FenceLost")
                .field("phase", phase)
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

/// reject a heartbeat tick before it can create overlapping or unsupported work.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminOperationRenewalStartError {
    FixedLease,
    Closed,
    InFlight,
    SequenceExhausted,
}

/// reject a receipt that cannot prove it belongs to the outstanding command.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminOperationRenewalObservationError {
    NoRenewalInFlight,
    BindingMismatch,
    SequenceMismatch,
}

/// report the observed renewal result after clearing its in-flight slot.
pub enum AdminOperationRenewalOutcome<I, D> {
    Renewed { lease_expires_at_ms: i64 },
    Lost(AdminOperationRunFailure<I, D>),
}

impl<I, D> fmt::Debug for AdminOperationRenewalOutcome<I, D> {
    /// reuse the redacted failure formatter for renewal evidence.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        // distinguish a confirmed extension from every fail-closed result
        match self {
            Self::Renewed {
                lease_expires_at_ms,
            } => formatter
                .debug_struct("Renewed")
                .field("lease_expires_at_ms", lease_expires_at_ms)
                .finish(),
            Self::Lost(failure) => formatter.debug_tuple("Lost").field(failure).finish(),
        }
    }
}

/// reject new provider work after stop, uncertainty or owner loss.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminOperationEffectAdmissionError {
    Closed,
    Admission(AdmissionError),
}

/// reject terminalization until stop and join ordering is proven.
pub enum AdminOperationFinishError<I, D> {
    NotStopped,
    RenewalOutstanding,
    AlreadyAttempted,
    Failure(AdminOperationRunFailure<I, D>),
}

impl<I, D> fmt::Debug for AdminOperationFinishError<I, D> {
    /// keep terminal adapter failures redacted through the shared formatter.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        // control-state failures contain no adapter sources
        match self {
            Self::NotStopped => formatter.write_str("NotStopped"),
            Self::RenewalOutstanding => formatter.write_str("RenewalOutstanding"),
            Self::AlreadyAttempted => formatter.write_str("AlreadyAttempted"),
            Self::Failure(failure) => formatter.debug_tuple("Failure").field(failure).finish(),
        }
    }
}

/// return the authoritative row and whether this token performed the update.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminOperationFinish {
    pub state: AdminOperationLeaseState,
    pub updated: bool,
}

/// keep receipt identity private and raw token bytes redacted.
#[derive(Clone, Copy, Eq, PartialEq)]
struct AdminOperationRunBinding {
    lease_operation: AdminOperationName,
    ticket: AdmissionTicket,
    token: LeaseToken,
}

impl fmt::Debug for AdminOperationRunBinding {
    /// expose row and epoch identity without token bytes.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AdminOperationRunBinding")
            .field("lease_operation", &self.lease_operation)
            .field("ticket", &self.ticket)
            .field("token", &"<redacted>")
            .finish()
    }
}

/// own one committed lease after its acquisition permit was owner-revalidated.
pub struct AdminOperationRun {
    admission_open: bool,
    binding: AdminOperationRunBinding,
    finish_attempted: bool,
    heartbeat_interval_ms: Option<i64>,
    next_renewal_sequence: u64,
    outstanding_renewal: Option<u64>,
    requested_operation: AdminOperationName,
    state: AdminOperationLeaseState,
    stopped: bool,
}

impl fmt::Debug for AdminOperationRun {
    /// report lifecycle flags while delegating token redaction to the binding.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AdminOperationRun")
            .field("admission_open", &self.admission_open)
            .field("binding", &self.binding)
            .field("finish_attempted", &self.finish_attempted)
            .field("heartbeat_interval_ms", &self.heartbeat_interval_ms)
            .field("next_renewal_sequence", &self.next_renewal_sequence)
            .field("outstanding_renewal", &self.outstanding_renewal)
            .field("requested_operation", &self.requested_operation)
            .field("state", &self.state)
            .field("stopped", &self.stopped)
            .finish()
    }
}

impl AdminOperationRun {
    /// consume the only constructible post-commit permit into an inert controller.
    pub fn from_permit(permit: AdminOperationRunPermit) -> Self {
        let heartbeat_interval_ms = (permit.requested_operation()
            != AdminOperationName::OpenaiCameraLineDetectionRefresh)
            .then_some(ADMIN_OPERATION_HEARTBEAT_MS);
        Self {
            admission_open: true,
            binding: AdminOperationRunBinding {
                lease_operation: permit.lease_operation(),
                ticket: permit.ticket(),
                token: permit.token(),
            },
            finish_attempted: false,
            heartbeat_interval_ms,
            next_renewal_sequence: 0,
            outstanding_renewal: None,
            requested_operation: permit.requested_operation(),
            state: permit.state().clone(),
            stopped: false,
        }
    }

    /// return the committed token-free acquisition state.
    pub const fn state(&self) -> &AdminOperationLeaseState {
        &self.state
    }

    /// return the logical registry entry whose body owns this controller.
    pub const fn requested_operation(&self) -> AdminOperationName {
        self.requested_operation
    }

    /// return the exact physical row key guarded by the token.
    pub const fn lease_operation(&self) -> AdminOperationName {
        self.binding.lease_operation
    }

    /// declare the ordinary cadence or no heartbeat for a fixed lease.
    pub const fn heartbeat_interval_ms(&self) -> Option<i64> {
        self.heartbeat_interval_ms
    }

    /// report whether one issued renewal still needs observation.
    pub const fn renewal_in_flight(&self) -> bool {
        self.outstanding_renewal.is_some()
    }

    /// report the local gate while requiring start_new_effect for live-owner proof.
    pub const fn admission_open(&self) -> bool {
        self.admission_open
    }

    /// report whether heartbeat and new-effect admission was stopped.
    pub const fn is_stopped(&self) -> bool {
        self.stopped
    }

    /// report whether a terminal database write was already attempted.
    pub const fn finish_attempted(&self) -> bool {
        self.finish_attempted
    }

    /// issue one non-replayable inert renewal command without overlap.
    pub fn begin_renewal(
        &mut self,
    ) -> Result<AdminOperationRenewal, AdminOperationRenewalStartError> {
        // fixed openai slot leases must never cross their boundary
        if self.heartbeat_interval_ms.is_none() {
            return Err(AdminOperationRenewalStartError::FixedLease);
        }
        // stop or prior uncertainty permanently closes heartbeats
        if !self.admission_open || self.stopped || self.finish_attempted {
            return Err(AdminOperationRenewalStartError::Closed);
        }
        // suppress ticks while one renewal is outstanding
        if self.outstanding_renewal.is_some() {
            return Err(AdminOperationRenewalStartError::InFlight);
        }
        let Some(next_sequence) = self.next_renewal_sequence.checked_add(1) else {
            self.admission_open = false;
            return Err(AdminOperationRenewalStartError::SequenceExhausted);
        };
        let sequence = self.next_renewal_sequence;
        self.next_renewal_sequence = next_sequence;
        self.outstanding_renewal = Some(sequence);
        Ok(AdminOperationRenewal {
            binding: self.binding,
            sequence,
        })
    }

    /// observe only the exact outstanding receipt, closing on uncertainty.
    pub fn observe_renewal<I, D>(
        &mut self,
        receipt: AdminOperationRenewalReceipt<I, D>,
    ) -> Result<AdminOperationRenewalOutcome<I, D>, AdminOperationRenewalObservationError> {
        let Some(sequence) = self.outstanding_renewal else {
            return Err(AdminOperationRenewalObservationError::NoRenewalInFlight);
        };
        // another physical lease cannot clear this join slot
        if receipt.binding != self.binding {
            return Err(AdminOperationRenewalObservationError::BindingMismatch);
        }
        // delayed or replayed receipts cannot clear a later renewal
        if receipt.sequence != sequence {
            return Err(AdminOperationRenewalObservationError::SequenceMismatch);
        }
        self.outstanding_renewal = None;
        // every non-confirmed extension permanently closes later effects
        if matches!(receipt.outcome, AdminOperationRenewalOutcome::Lost(_)) {
            self.admission_open = false;
        }
        Ok(receipt.outcome)
    }

    /// revalidate the original owner at an immediate new-effect boundary.
    pub fn start_new_effect<T>(
        &mut self,
        scheduler: &SchedulerOwnership,
        start: impl FnOnce() -> T,
    ) -> Result<T, AdminOperationEffectAdmissionError> {
        // stopped, lost or terminalizing runs never admit more external work
        if !self.admission_open || self.stopped || self.finish_attempted {
            return Err(AdminOperationEffectAdmissionError::Closed);
        }
        // an owner transition closes the run before invoking the closure
        if let Err(source) = scheduler.validate(self.binding.ticket) {
            self.admission_open = false;
            return Err(AdminOperationEffectAdmissionError::Admission(source));
        }
        Ok(start())
    }

    /// stop heartbeat and provider admission while retaining an outstanding join.
    pub fn stop_heartbeat(&mut self) {
        self.admission_open = false;
        self.stopped = true;
    }

    /// perform one irreversible token-fenced finish and authoritative readback.
    pub fn finish<I, D>(
        &mut self,
        inputs: &mut I,
        database: &mut D,
        outcome: LeaseOutcome,
    ) -> Result<AdminOperationFinish, AdminOperationFinishError<I::Error, D::Error>>
    where
        I: AdminOperationRunInputs,
        D: AdminOperationRunDatabase,
    {
        // clear heartbeat admission before terminal work
        if !self.stopped {
            return Err(AdminOperationFinishError::NotStopped);
        }
        // terminal writes never race an admitted renewal
        if self.outstanding_renewal.is_some() {
            return Err(AdminOperationFinishError::RenewalOutstanding);
        }
        // any attempted write or acknowledgement verification is non-replayable
        if self.finish_attempted {
            return Err(AdminOperationFinishError::AlreadyAttempted);
        }
        let ended_at_ms = inputs.lease_now_ms().map_err(|source| {
            AdminOperationFinishError::Failure(AdminOperationRunFailure::Input {
                phase: AdminOperationRunPhase::FinishClock,
                source,
            })
        })?;
        // invalid date cannot reach the timestamptz bind
        if !is_javascript_date(ended_at_ms) {
            return Err(AdminOperationFinishError::Failure(
                AdminOperationRunFailure::InvalidDate {
                    phase: AdminOperationRunPhase::FinishClock,
                },
            ));
        }
        let updated_at_ms = inputs.model_now_ms().map_err(|source| {
            AdminOperationFinishError::Failure(AdminOperationRunFailure::Input {
                phase: AdminOperationRunPhase::FinishModelClock,
                source,
            })
        })?;
        // model time has an independent timeclip check
        if !is_javascript_date(updated_at_ms) {
            return Err(AdminOperationFinishError::Failure(
                AdminOperationRunFailure::InvalidDate {
                    phase: AdminOperationRunPhase::FinishModelClock,
                },
            ));
        }
        // preserve exact source-visible terminal literals
        let (error, result, status) = match outcome {
            LeaseOutcome::Succeeded => (None, Some("Completed"), OperationStatus::Succeeded),
            LeaseOutcome::Failed => (Some("Operation failed"), None, OperationStatus::Failed),
        };
        let encoded_token = encode_lease_token(self.binding.token);
        let mutation = FinishAdminOperationLease {
            ended_at_ms,
            error,
            lease_token: &encoded_token,
            operation: self.binding.lease_operation.as_str(),
            result,
            status,
            updated_at_ms,
        };
        // the first database call begins the irreversible boundary
        self.finish_attempted = true;
        let updated = database
            .finish_operation(FINISH, mutation)
            .map_err(|source| {
                AdminOperationFinishError::Failure(AdminOperationRunFailure::Database {
                    phase: AdminOperationRunPhase::Finish,
                    source,
                })
            })?;
        // an exact primary-key update acknowledges zero or one row
        if updated > 1 {
            return Err(AdminOperationFinishError::Failure(
                AdminOperationRunFailure::Cardinality {
                    expected: AdminOperationCardinality::ZeroOrOne,
                    observed: updated,
                    phase: AdminOperationRunPhase::Finish,
                },
            ));
        }
        let rows = database
            .read_state(READ_STATE, self.binding.lease_operation.as_str())
            .map_err(|source| {
                AdminOperationFinishError::Failure(AdminOperationRunFailure::Database {
                    phase: AdminOperationRunPhase::ReadState,
                    source,
                })
            })?;
        let row =
            exact_state_row::<I::Error, D::Error>(rows, self.binding.lease_operation.as_str())
                .map_err(AdminOperationFinishError::Failure)?;
        Ok(AdminOperationFinish {
            state: state_from_row(self.binding.lease_operation, &row),
            updated: updated == 1,
        })
    }
}

/// carry one issued renewal without clone or direct token access.
#[must_use = "execute and observe every issued renewal before finishing"]
#[derive(Eq, PartialEq)]
pub struct AdminOperationRenewal {
    binding: AdminOperationRunBinding,
    sequence: u64,
}

impl fmt::Debug for AdminOperationRenewal {
    /// show command identity while redacting its lease token.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AdminOperationRenewal")
            .field("binding", &self.binding)
            .field("sequence", &self.sequence)
            .finish()
    }
}

impl AdminOperationRenewal {
    /// revalidate ownership at effect start and execute one renewal.
    pub fn execute<I, D>(
        self,
        scheduler: &SchedulerOwnership,
        inputs: &mut I,
        database: &mut D,
    ) -> AdminOperationRenewalReceipt<I::Error, D::Error>
    where
        I: AdminOperationRunInputs,
        D: AdminOperationRunDatabase,
    {
        let outcome = execute_renewal(self.binding, scheduler, inputs, database);
        AdminOperationRenewalReceipt {
            binding: self.binding,
            outcome,
            sequence: self.sequence,
        }
    }
}

/// return one consumed command's result for exact controller observation.
#[must_use = "observe every renewal receipt to clear the in-flight join"]
pub struct AdminOperationRenewalReceipt<I, D> {
    binding: AdminOperationRunBinding,
    outcome: AdminOperationRenewalOutcome<I, D>,
    sequence: u64,
}

impl<I, D> fmt::Debug for AdminOperationRenewalReceipt<I, D> {
    /// show redacted binding and outcome evidence without adapter details.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AdminOperationRenewalReceipt")
            .field("binding", &self.binding)
            .field("outcome", &self.outcome)
            .field("sequence", &self.sequence)
            .finish()
    }
}

/// execute renewal after exact owner validation and two clock samples.
fn execute_renewal<I, D>(
    binding: AdminOperationRunBinding,
    scheduler: &SchedulerOwnership,
    inputs: &mut I,
    database: &mut D,
) -> AdminOperationRenewalOutcome<I::Error, D::Error>
where
    I: AdminOperationRunInputs,
    D: AdminOperationRunDatabase,
{
    // queued heartbeat work belongs only to its still-active owner
    if let Err(source) = scheduler.validate(binding.ticket) {
        return AdminOperationRenewalOutcome::Lost(AdminOperationRunFailure::Admission(source));
    }
    let lease_now_ms = match inputs.lease_now_ms() {
        Ok(value) => value,
        Err(source) => {
            return AdminOperationRenewalOutcome::Lost(AdminOperationRunFailure::Input {
                phase: AdminOperationRunPhase::RenewalClock,
                source,
            });
        }
    };
    // invalid business time closes this run without a database call
    if !is_javascript_date(lease_now_ms) {
        return AdminOperationRenewalOutcome::Lost(AdminOperationRunFailure::InvalidDate {
            phase: AdminOperationRunPhase::RenewalClock,
        });
    }
    let Some(lease_expires_at_ms) = lease_now_ms.checked_add(ADMIN_OPERATION_LEASE_MS) else {
        return AdminOperationRenewalOutcome::Lost(AdminOperationRunFailure::LeaseDeadlineOverflow);
    };
    // lease arithmetic must survive timeclip
    if !is_javascript_date(lease_expires_at_ms) {
        return AdminOperationRenewalOutcome::Lost(AdminOperationRunFailure::InvalidDate {
            phase: AdminOperationRunPhase::RenewalDeadline,
        });
    }
    let updated_at_ms = match inputs.model_now_ms() {
        Ok(value) => value,
        Err(source) => {
            return AdminOperationRenewalOutcome::Lost(AdminOperationRunFailure::Input {
                phase: AdminOperationRunPhase::RenewalModelClock,
                source,
            });
        }
    };
    // model time remains independently timeclip-valid
    if !is_javascript_date(updated_at_ms) {
        return AdminOperationRenewalOutcome::Lost(AdminOperationRunFailure::InvalidDate {
            phase: AdminOperationRunPhase::RenewalModelClock,
        });
    }
    let encoded_token = encode_lease_token(binding.token);
    let mutation = RenewAdminOperationLease {
        lease_expires_at_ms,
        lease_token: &encoded_token,
        operation: binding.lease_operation.as_str(),
        updated_at_ms,
    };
    let updated = match database.renew_lease(RENEW, mutation) {
        Ok(updated) => updated,
        Err(source) => {
            return AdminOperationRenewalOutcome::Lost(AdminOperationRunFailure::Database {
                phase: AdminOperationRunPhase::Renew,
                source,
            });
        }
    };
    // exactly one affected row confirms the token fence
    if updated == 1 {
        return AdminOperationRenewalOutcome::Renewed {
            lease_expires_at_ms,
        };
    }
    // zero rows is the source runner's explicit lost result
    if updated == 0 {
        return AdminOperationRenewalOutcome::Lost(AdminOperationRunFailure::FenceLost {
            phase: AdminOperationRunPhase::Renew,
        });
    }
    AdminOperationRenewalOutcome::Lost(AdminOperationRunFailure::Cardinality {
        expected: AdminOperationCardinality::ZeroOrOne,
        observed: updated,
        phase: AdminOperationRunPhase::Renew,
    })
}

/// require exactly one current row with the requested physical identity.
fn exact_state_row<I, D>(
    rows: Vec<AdminOperationLeaseRow>,
    operation: &'static str,
) -> Result<AdminOperationLeaseRow, AdminOperationRunFailure<I, D>> {
    // a primary-key readback returns exactly one authoritative row
    if rows.len() != 1 {
        return Err(AdminOperationRunFailure::Cardinality {
            expected: AdminOperationCardinality::ExactlyOne,
            observed: rows.len() as u64,
            phase: AdminOperationRunPhase::ReadState,
        });
    }
    let Some(row) = rows.into_iter().next() else {
        return Err(AdminOperationRunFailure::Cardinality {
            expected: AdminOperationCardinality::ExactlyOne,
            observed: 0,
            phase: AdminOperationRunPhase::ReadState,
        });
    };
    // a driver cannot substitute another operation after the fenced write
    if row.operation != operation {
        return Err(AdminOperationRunFailure::RowMismatch {
            field: AdminOperationRowMismatch::Operation,
            phase: AdminOperationRunPhase::ReadState,
        });
    }
    Ok(row)
}

#[cfg(test)]
#[path = "admin_operation_run_tests.rs"]
mod tests;
