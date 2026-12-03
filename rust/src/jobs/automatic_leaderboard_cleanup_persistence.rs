//! compose one sealed cleanup handoff with the existing synchronous persistence helpers

use core::convert::Infallible;

use super::{
    automatic_leaderboard_cleanup_async::{
        AutomaticLeaderboardCleanupAsync, AutomaticLeaderboardCleanupAsyncObservation,
        AutomaticLeaderboardCleanupAsyncPhase, AutomaticLeaderboardCleanupAsyncSubmit,
        AutomaticLeaderboardCleanupUnit, AutomaticLeaderboardCleanupUnitOutcome,
    },
    ownership::{AdmissionError, SchedulerOwnership},
};
use crate::persistence::{
    automatic_enrollment_cleanup::{
        AUTOMATIC_ENROLLMENT_DEPENDENCY_RETENTION_MS, AutomaticEnrollmentCleanupDatabase,
        EnrollmentCleanupCandidate, EnrollmentCleanupCandidateOrder,
        EnrollmentCleanupDateMilliseconds, EnrollmentCleanupDiscovery,
        EnrollmentCleanupReceiptOrder, LockedEnrollmentCleanupRow, cleanup_automatic_enrollments,
    },
    automatic_leaderboard_cleanup_sql::{
        AutomaticLeaderboardCleanupDatabase, ReceiptDatabaseClock,
        prune_automatic_terminal_configs, prune_expired_automatic_receipts,
    },
};
use std::string::String;
use std::vec::Vec;

/// require receipt pruning to retain its transaction database clock
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AutomaticLeaderboardCleanupReceiptClockPolicy {
    TransactionDatabaseClock,
}

/// require config pruning to sample its retain-through time at its own handoff
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AutomaticLeaderboardCleanupConfigClockPolicy {
    HandoffClock,
}

/// expose the frozen inputs used by the current persistence composition
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AutomaticLeaderboardCleanupPersistencePolicy {
    pub config_clock: AutomaticLeaderboardCleanupConfigClockPolicy,
    pub enrollment_dependency_retention_ms: i64,
    pub receipt_clock: AutomaticLeaderboardCleanupReceiptClockPolicy,
}

pub const AUTOMATIC_LEADERBOARD_CLEANUP_PERSISTENCE_POLICY:
    AutomaticLeaderboardCleanupPersistencePolicy = AutomaticLeaderboardCleanupPersistencePolicy {
    config_clock: AutomaticLeaderboardCleanupConfigClockPolicy::HandoffClock,
    enrollment_dependency_retention_ms: AUTOMATIC_ENROLLMENT_DEPENDENCY_RETENTION_MS,
    receipt_clock: AutomaticLeaderboardCleanupReceiptClockPolicy::TransactionDatabaseClock,
};

/// name failed boundaries whose closure needs independent driver evidence
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AutomaticLeaderboardCleanupTransactionBoundary {
    Discovery,
    Begin,
    Commit,
}

/// certify that a failed boundary took no effect and left its session reusable
pub trait AutomaticLeaderboardCleanupTransactionEvidence {
    type Error;

    /// attest that this exact borrowed session starts closed and reusable
    fn session_is_confirmed_idle(&self) -> bool {
        false
    }

    /// prove exact no-effect closure or retain the default unknown disposition
    fn failed_boundary_is_closed(
        &self,
        _boundary: AutomaticLeaderboardCleanupTransactionBoundary,
        _error: &Self::Error,
    ) -> bool {
        false
    }
}

/// expose only confirmed-idle database sessions and the handoff-local cleanup clock
///
/// each borrowed database must own one session already known idle and reusable; this bridge does
/// not establish initial physical session, replication or pool custody.
pub trait AutomaticLeaderboardCleanupPersistencePorts {
    type ClockError;
    type EnrollmentDatabase: AutomaticEnrollmentCleanupDatabase
        + AutomaticLeaderboardCleanupTransactionEvidence<
            Error = <Self::EnrollmentDatabase as AutomaticEnrollmentCleanupDatabase>::Error,
        >;
    type ReceiptConfigDatabase: AutomaticLeaderboardCleanupDatabase
        + AutomaticLeaderboardCleanupTransactionEvidence<
            Error = <Self::ReceiptConfigDatabase as AutomaticLeaderboardCleanupDatabase>::Error,
        >;

    /// borrow the database used by receipt and terminal-config cleanup
    fn receipt_config_database(&mut self) -> &mut Self::ReceiptConfigDatabase;

    /// borrow the database used by enrollment policy transactions
    fn enrollment_database(&mut self) -> &mut Self::EnrollmentDatabase;

    /// sample one validated time only for the named enrollment or config handoff
    fn sample_cleanup_time(
        &mut self,
        unit: AutomaticLeaderboardCleanupUnit,
    ) -> Result<EnrollmentCleanupDateMilliseconds, Self::ClockError>;
}

/// preserve one actor observation or a finite pre-submission hold
#[must_use = "persistence advancement determines whether another cleanup unit is safe"]
pub enum AutomaticLeaderboardCleanupPersistenceAdvance {
    Observed(AutomaticLeaderboardCleanupAsyncObservation),
    AuthorityLost(AdmissionError),
    NotReady(AutomaticLeaderboardCleanupAsyncPhase),
    ResultIdentityExhausted {
        unit: AutomaticLeaderboardCleanupUnit,
    },
    SubmissionOutcomeUnknown {
        unit: AutomaticLeaderboardCleanupUnit,
    },
}

/// advance one already sealed actor handoff through the matching persistence helper
pub fn advance_automatic_leaderboard_cleanup_persistence<
    P: AutomaticLeaderboardCleanupPersistencePorts,
>(
    actor: &mut AutomaticLeaderboardCleanupAsync,
    ownership: &SchedulerOwnership,
    ports: &mut P,
) -> AutomaticLeaderboardCleanupPersistenceAdvance {
    let mut outcome = None;
    let submitted = actor.submit_next(ownership, |view| {
        outcome = Some(run_cleanup_unit(view.unit(), ports));
        Ok::<(), Infallible>(())
    });
    // only a submitted handle may join the synchronous persistence result
    match submitted {
        AutomaticLeaderboardCleanupAsyncSubmit::Submitted(submitted) => {
            let outcome = outcome.unwrap_or(AutomaticLeaderboardCleanupUnitOutcome::OutcomeUnknown);
            AutomaticLeaderboardCleanupPersistenceAdvance::Observed(
                actor.observe_result(ownership, submitted.complete(outcome)),
            )
        }
        AutomaticLeaderboardCleanupAsyncSubmit::AuthorityLost(source) => {
            AutomaticLeaderboardCleanupPersistenceAdvance::AuthorityLost(source)
        }
        AutomaticLeaderboardCleanupAsyncSubmit::NotReady(phase) => {
            AutomaticLeaderboardCleanupPersistenceAdvance::NotReady(phase)
        }
        AutomaticLeaderboardCleanupAsyncSubmit::ResultIdentityExhausted { unit } => {
            AutomaticLeaderboardCleanupPersistenceAdvance::ResultIdentityExhausted { unit }
        }
        AutomaticLeaderboardCleanupAsyncSubmit::DriverFailed { unit } => {
            AutomaticLeaderboardCleanupPersistenceAdvance::SubmissionOutcomeUnknown { unit }
        }
    }
}

/// run exactly one aggregate helper without claiming per-statement fencing
fn run_cleanup_unit<P: AutomaticLeaderboardCleanupPersistencePorts>(
    unit: AutomaticLeaderboardCleanupUnit,
    ports: &mut P,
) -> AutomaticLeaderboardCleanupUnitOutcome {
    // each actor unit maps to one existing owning persistence routine
    match unit {
        AutomaticLeaderboardCleanupUnit::Receipts => {
            run_receipt_cleanup(ports.receipt_config_database())
        }
        AutomaticLeaderboardCleanupUnit::Enrollments => {
            let now = match ports.sample_cleanup_time(unit) {
                Ok(now) => now,
                Err(_) => return AutomaticLeaderboardCleanupUnitOutcome::Failed,
            };
            run_enrollment_cleanup(ports.enrollment_database(), now)
        }
        AutomaticLeaderboardCleanupUnit::Configurations => {
            let now = match ports.sample_cleanup_time(unit) {
                Ok(now) => now,
                Err(_) => return AutomaticLeaderboardCleanupUnitOutcome::Failed,
            };
            run_config_cleanup(ports.receipt_config_database(), now)
        }
    }
}

/// execute receipt pruning with its own transaction database clock
fn run_receipt_cleanup<D>(database: &mut D) -> AutomaticLeaderboardCleanupUnitOutcome
where
    D: AutomaticLeaderboardCleanupDatabase
        + AutomaticLeaderboardCleanupTransactionEvidence<
            Error = <D as AutomaticLeaderboardCleanupDatabase>::Error,
        >,
{
    // plain mutable custody does not prove the physical session starts idle
    if !database.session_is_confirmed_idle() {
        return AutomaticLeaderboardCleanupUnitOutcome::OutcomeUnknown;
    }
    let mut guard = CleanupTransactionGuard::new(database);
    let result = prune_expired_automatic_receipts(&mut guard);
    project_cleanup_result(result, guard.is_certainly_closed())
}

/// execute enrollment pruning with the frozen dependency-retention policy
fn run_enrollment_cleanup<D>(
    database: &mut D,
    now: EnrollmentCleanupDateMilliseconds,
) -> AutomaticLeaderboardCleanupUnitOutcome
where
    D: AutomaticEnrollmentCleanupDatabase
        + AutomaticLeaderboardCleanupTransactionEvidence<
            Error = <D as AutomaticEnrollmentCleanupDatabase>::Error,
        >,
{
    // plain mutable custody does not prove the physical session starts idle
    if !database.session_is_confirmed_idle() {
        return AutomaticLeaderboardCleanupUnitOutcome::OutcomeUnknown;
    }
    let mut guard = CleanupTransactionGuard::new(database);
    let result = cleanup_automatic_enrollments(
        &mut guard,
        now,
        AUTOMATIC_LEADERBOARD_CLEANUP_PERSISTENCE_POLICY.enrollment_dependency_retention_ms,
    );
    project_cleanup_result(result, guard.is_certainly_closed())
}

/// execute config pruning with a time sampled at this handoff
fn run_config_cleanup<D>(
    database: &mut D,
    now: EnrollmentCleanupDateMilliseconds,
) -> AutomaticLeaderboardCleanupUnitOutcome
where
    D: AutomaticLeaderboardCleanupDatabase
        + AutomaticLeaderboardCleanupTransactionEvidence<
            Error = <D as AutomaticLeaderboardCleanupDatabase>::Error,
        >,
{
    // plain mutable custody does not prove the physical session starts idle
    if !database.session_is_confirmed_idle() {
        return AutomaticLeaderboardCleanupUnitOutcome::OutcomeUnknown;
    }
    let mut guard = CleanupTransactionGuard::new(database);
    let result = prune_automatic_terminal_configs(&mut guard, now.get());
    project_cleanup_result(result, guard.is_certainly_closed())
}

/// reduce helper output only after transaction closure is certain
fn project_cleanup_result<E>(
    result: Result<u64, E>,
    certainly_closed: bool,
) -> AutomaticLeaderboardCleanupUnitOutcome {
    // an open or unknown transaction can hide partial or committed effects
    if !certainly_closed {
        return AutomaticLeaderboardCleanupUnitOutcome::OutcomeUnknown;
    }
    // a closed helper error is a certain sanitized service failure
    match result {
        Ok(count) => AutomaticLeaderboardCleanupUnitOutcome::Completed(count),
        Err(_) => AutomaticLeaderboardCleanupUnitOutcome::Failed,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CleanupTransactionState {
    Idle,
    Active,
    OutcomeUnknown,
}

enum CleanupTransactionGuardError<E> {
    Driver(E),
    OutcomeUnknown,
}

/// retain transaction certainty while delegating to one existing helper
struct CleanupTransactionGuard<'a, D> {
    database: &'a mut D,
    state: CleanupTransactionState,
}

impl<'a, D> CleanupTransactionGuard<'a, D> {
    /// start one local guard around an initially closed database boundary
    const fn new(database: &'a mut D) -> Self {
        Self {
            database,
            state: CleanupTransactionState::Idle,
        }
    }

    /// report whether every started operation is certainly closed and reusable
    const fn is_certainly_closed(&self) -> bool {
        matches!(self.state, CleanupTransactionState::Idle)
    }

    /// execute discovery and classify failure through independent driver evidence
    fn discovery_call<T, E>(
        &mut self,
        call: impl FnOnce(&mut D) -> Result<T, E>,
        failed_boundary_is_closed: impl FnOnce(&D, &E) -> bool,
    ) -> Result<T, CleanupTransactionGuardError<E>> {
        // discovery cannot proceed beside an active or uncertain transaction
        if self.state != CleanupTransactionState::Idle {
            self.state = CleanupTransactionState::OutcomeUnknown;
            return Err(CleanupTransactionGuardError::OutcomeUnknown);
        }
        // failed discovery is certain only when the driver proves no effect and reuse
        match call(self.database) {
            Ok(value) => Ok(value),
            Err(source) => {
                // absent exact closure proof, discard the driver value and latch uncertainty
                if !failed_boundary_is_closed(self.database, &source) {
                    self.state = CleanupTransactionState::OutcomeUnknown;
                    return Err(CleanupTransactionGuardError::OutcomeUnknown);
                }
                Err(CleanupTransactionGuardError::Driver(source))
            }
        }
    }

    /// begin once and classify failure through independent driver evidence
    fn begin_transaction<E>(
        &mut self,
        begin: impl FnOnce(&mut D) -> Result<(), E>,
        failed_boundary_is_closed: impl FnOnce(&D, &E) -> bool,
    ) -> Result<(), CleanupTransactionGuardError<E>> {
        // a second physical begin is forbidden until closure is confirmed
        if self.state != CleanupTransactionState::Idle {
            self.state = CleanupTransactionState::OutcomeUnknown;
            return Err(CleanupTransactionGuardError::OutcomeUnknown);
        }
        // failed begin remains reusable only with exact no-effect driver proof
        match begin(self.database) {
            Ok(()) => {
                self.state = CleanupTransactionState::Active;
                Ok(())
            }
            Err(source) => {
                // absent exact closure proof, discard the driver value and latch uncertainty
                if !failed_boundary_is_closed(self.database, &source) {
                    self.state = CleanupTransactionState::OutcomeUnknown;
                    return Err(CleanupTransactionGuardError::OutcomeUnknown);
                }
                Err(CleanupTransactionGuardError::Driver(source))
            }
        }
    }

    /// forward one callback only while its transaction is certainly active
    fn active_call<T, E>(
        &mut self,
        call: impl FnOnce(&mut D) -> Result<T, E>,
    ) -> Result<T, CleanupTransactionGuardError<E>> {
        // no callback may run outside the one confirmed active transaction
        if self.state != CleanupTransactionState::Active {
            self.state = CleanupTransactionState::OutcomeUnknown;
            return Err(CleanupTransactionGuardError::OutcomeUnknown);
        }
        call(self.database).map_err(CleanupTransactionGuardError::Driver)
    }

    /// commit once and classify failure through independent driver evidence
    fn commit_transaction<E>(
        &mut self,
        commit: impl FnOnce(&mut D) -> Result<(), E>,
        failed_boundary_is_closed: impl FnOnce(&D, &E) -> bool,
    ) -> Result<(), CleanupTransactionGuardError<E>> {
        // commit is valid only for the confirmed active transaction
        if self.state != CleanupTransactionState::Active {
            self.state = CleanupTransactionState::OutcomeUnknown;
            return Err(CleanupTransactionGuardError::OutcomeUnknown);
        }
        // only success or exact no-effect closure makes the session reusable
        match commit(self.database) {
            Ok(()) => {
                self.state = CleanupTransactionState::Idle;
                Ok(())
            }
            Err(source) => {
                // absent exact closure proof, discard the driver value and latch uncertainty
                if failed_boundary_is_closed(self.database, &source) {
                    self.state = CleanupTransactionState::Idle;
                } else {
                    self.state = CleanupTransactionState::OutcomeUnknown;
                    return Err(CleanupTransactionGuardError::OutcomeUnknown);
                }
                Err(CleanupTransactionGuardError::Driver(source))
            }
        }
    }

    /// roll back once and permit retry only after confirmed closure
    fn rollback_transaction<E>(
        &mut self,
        rollback: impl FnOnce(&mut D) -> Result<(), E>,
    ) -> Result<(), CleanupTransactionGuardError<E>> {
        // rollback is valid only for the confirmed active transaction
        if self.state != CleanupTransactionState::Active {
            self.state = CleanupTransactionState::OutcomeUnknown;
            return Err(CleanupTransactionGuardError::OutcomeUnknown);
        }
        // failed rollback always poisons every later begin through this guard
        match rollback(self.database) {
            Ok(()) => {
                self.state = CleanupTransactionState::Idle;
                Ok(())
            }
            Err(source) => {
                self.state = CleanupTransactionState::OutcomeUnknown;
                Err(CleanupTransactionGuardError::Driver(source))
            }
        }
    }
}

impl<D> AutomaticLeaderboardCleanupDatabase for CleanupTransactionGuard<'_, D>
where
    D: AutomaticLeaderboardCleanupDatabase
        + AutomaticLeaderboardCleanupTransactionEvidence<
            Error = <D as AutomaticLeaderboardCleanupDatabase>::Error,
        >,
{
    type Error = CleanupTransactionGuardError<<D as AutomaticLeaderboardCleanupDatabase>::Error>;

    /// begin one guarded receipt or config transaction
    fn begin(&mut self) -> Result<(), Self::Error> {
        self.begin_transaction(D::begin, |database, source| {
            database.failed_boundary_is_closed(
                AutomaticLeaderboardCleanupTransactionBoundary::Begin,
                source,
            )
        })
    }

    /// read the receipt database clock inside the active transaction
    fn read_receipt_database_clock(&mut self) -> Result<ReceiptDatabaseClock, Self::Error> {
        self.active_call(D::read_receipt_database_clock)
    }

    /// delete receipts only inside the active transaction
    fn delete_receipts_expiring_at_or_before(
        &mut self,
        db_now_ms: i64,
    ) -> Result<u64, Self::Error> {
        self.active_call(|database| database.delete_receipts_expiring_at_or_before(db_now_ms))
    }

    /// lock terminal configs only inside the active transaction
    fn lock_terminal_configs_exclusive(&mut self) -> Result<(), Self::Error> {
        self.active_call(D::lock_terminal_configs_exclusive)
    }

    /// select the current config only inside the active transaction
    fn select_current_terminal_config_generation(&mut self) -> Result<Option<i64>, Self::Error> {
        self.active_call(D::select_current_terminal_config_generation)
    }

    /// delete retained configs only inside the active transaction
    fn delete_retained_terminal_configs_before_current(
        &mut self,
        current_generation: i64,
        retain_through_ms: i64,
    ) -> Result<u64, Self::Error> {
        self.active_call(|database| {
            database.delete_retained_terminal_configs_before_current(
                current_generation,
                retain_through_ms,
            )
        })
    }

    /// commit and prove closure before any later transaction
    fn commit(&mut self) -> Result<(), Self::Error> {
        self.commit_transaction(D::commit, |database, source| {
            database.failed_boundary_is_closed(
                AutomaticLeaderboardCleanupTransactionBoundary::Commit,
                source,
            )
        })
    }

    /// roll back and prove closure before any later transaction
    fn rollback(&mut self) -> Result<(), Self::Error> {
        self.rollback_transaction(D::rollback)
    }
}

impl<D> AutomaticEnrollmentCleanupDatabase for CleanupTransactionGuard<'_, D>
where
    D: AutomaticEnrollmentCleanupDatabase
        + AutomaticLeaderboardCleanupTransactionEvidence<
            Error = <D as AutomaticEnrollmentCleanupDatabase>::Error,
        >,
{
    type Error = CleanupTransactionGuardError<<D as AutomaticEnrollmentCleanupDatabase>::Error>;

    /// discover candidates only outside a held policy transaction
    fn discover_candidates(
        &mut self,
        discovery: EnrollmentCleanupDiscovery,
    ) -> Result<Vec<EnrollmentCleanupCandidate>, Self::Error> {
        self.discovery_call(
            |database| database.discover_candidates(discovery),
            |database, source| {
                database.failed_boundary_is_closed(
                    AutomaticLeaderboardCleanupTransactionBoundary::Discovery,
                    source,
                )
            },
        )
    }

    /// begin one guarded policy transaction attempt
    fn begin_policy_transaction(&mut self) -> Result<(), Self::Error> {
        self.begin_transaction(D::begin_policy_transaction, |database, source| {
            database.failed_boundary_is_closed(
                AutomaticLeaderboardCleanupTransactionBoundary::Begin,
                source,
            )
        })
    }

    /// lock the parent flag inside the active policy transaction
    fn lock_parent_flag(&mut self) -> Result<(), Self::Error> {
        self.active_call(D::lock_parent_flag)
    }

    /// lock the automatic flag inside the active policy transaction
    fn lock_automatic_flag(&mut self) -> Result<(), Self::Error> {
        self.active_call(D::lock_automatic_flag)
    }

    /// read parent admission inside the active policy transaction
    fn read_parent_allowlist(&mut self, subject: &str) -> Result<bool, Self::Error> {
        self.active_call(|database| database.read_parent_allowlist(subject))
    }

    /// read automatic admission inside the active policy transaction
    fn read_automatic_allowlist(&mut self, subject: &str) -> Result<bool, Self::Error> {
        self.active_call(|database| database.read_automatic_allowlist(subject))
    }

    /// lock the optional profile inside the active policy transaction
    fn lock_profile(&mut self, subject: &str) -> Result<bool, Self::Error> {
        self.active_call(|database| database.lock_profile(subject))
    }

    /// lock the requested enrollments inside the active policy transaction
    fn lock_enrollments(
        &mut self,
        subject: &str,
        enrollment_id: &str,
        order: EnrollmentCleanupCandidateOrder,
    ) -> Result<Vec<LockedEnrollmentCleanupRow>, Self::Error> {
        self.active_call(|database| database.lock_enrollments(subject, enrollment_id, order))
    }

    /// lock dependent receipts inside the active policy transaction
    fn lock_receipts(
        &mut self,
        enrollment_ids: &[String],
        order: EnrollmentCleanupReceiptOrder,
    ) -> Result<u64, Self::Error> {
        self.active_call(|database| database.lock_receipts(enrollment_ids, order))
    }

    /// delete the locked enrollment inside the active policy transaction
    fn delete_locked_enrollment(&mut self, enrollment_id: &str) -> Result<(), Self::Error> {
        self.active_call(|database| database.delete_locked_enrollment(enrollment_id))
    }

    /// commit and prove closure before any retry
    fn commit(&mut self) -> Result<(), Self::Error> {
        self.commit_transaction(D::commit, |database, source| {
            database.failed_boundary_is_closed(
                AutomaticLeaderboardCleanupTransactionBoundary::Commit,
                source,
            )
        })
    }

    /// roll back and prove closure before any retry
    fn rollback(&mut self) -> Result<(), Self::Error> {
        self.rollback_transaction(D::rollback)
    }

    /// preserve only the underlying driver's typed retry proof
    fn is_retryable_transaction_error(error: &Self::Error) -> bool {
        // synthetic uncertainty never authorizes another attempt
        match error {
            CleanupTransactionGuardError::Driver(source) => {
                D::is_retryable_transaction_error(source)
            }
            CleanupTransactionGuardError::OutcomeUnknown => false,
        }
    }
}
