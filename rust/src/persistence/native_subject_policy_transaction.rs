//! One managed policy-lock order for subject-owned native enrollment operations.

use super::{
    automatic_enrollment_cleanup::{
        AUTOMATIC_ENROLLMENT_POLICY_TRANSACTION_MAX_ATTEMPTS, EnrollmentCleanupCandidateOrder,
        EnrollmentCleanupDateMilliseconds as Time,
    },
    native_enrollment_expiry::{
        EnrollmentExpiryObservationError, EnrollmentExpiryUpdate, LockedEnrollmentExpiry,
        LockedEnrollmentExpiryTransaction, PendingEnrollmentExpiryObservation,
        observe_locked_enrollment_expiry,
    },
    native_enrollment_revocation::{LockedNativePolicyGeneration, NativePolicyGeneration},
};

/// Narrow transaction lifecycle used by the shared source retry policy.
pub trait NativeManagedPolicyDatabase {
    type Error;

    /// Start one fresh managed attempt.
    fn begin(&mut self) -> Result<(), Self::Error>;

    /// Settle or discard any connection/transaction state owned by a failed begin.
    fn discard_failed_begin(&mut self) -> Result<(), Self::Error>;

    /// Return success only once the transaction is committed.
    fn commit(&mut self) -> Result<(), Self::Error>;

    /// Retire a failed commit attempt without issuing a blind follow-up rollback.
    fn discard_failed_commit(&mut self) -> Result<(), Self::Error>;

    /// Roll back a callback failure before retry can be considered.
    fn rollback(&mut self) -> Result<(), Self::Error>;

    /// Recognize PostgreSQL serialization/deadlock rollback, not ambiguous connection errors.
    fn is_retryable_rollback(error: &Self::Error) -> bool;
}

/// Separate before-callback, in-callback, and terminal commit outcomes.
#[derive(Debug)]
pub enum ManagedNativePolicyFailure<E, C> {
    Begin(E),
    Callback(C),
    Commit(E),
}

/// Retain failure details for the adapter but never produce a provisional public result.
#[derive(Debug)]
pub struct ManagedNativePolicyError<E, C> {
    pub attempt: u8,
    pub failure: ManagedNativePolicyFailure<E, C>,
    pub cleanup_failure: Option<E>,
}

/// Run the exact three-attempt managed transaction policy.
pub fn run_managed_native_policy<D, T, C>(
    database: &mut D,
    mut callback: impl FnMut(&mut D) -> Result<T, C>,
    callback_driver_error: impl Fn(&C) -> Option<&D::Error>,
) -> Result<T, ManagedNativePolicyError<D::Error, C>>
where
    D: NativeManagedPolicyDatabase,
{
    // every accepted retry reopens and runs the whole callback under fresh locks
    for attempt in 1..=AUTOMATIC_ENROLLMENT_POLICY_TRANSACTION_MAX_ATTEMPTS {
        let (failure, cleanup_failure) = match database.begin() {
            Err(error) => (
                ManagedNativePolicyFailure::Begin(error),
                database.discard_failed_begin().err(),
            ),
            Ok(()) => match callback(database) {
                Ok(result) => match database.commit() {
                    Ok(()) => return Ok(result),
                    // a failed commit must not be followed by a blind client rollback
                    Err(error) => (
                        ManagedNativePolicyFailure::Commit(error),
                        database.discard_failed_commit().err(),
                    ),
                },
                Err(error) => (
                    ManagedNativePolicyFailure::Callback(error),
                    database.rollback().err(),
                ),
            },
        };
        let driver_error = match &failure {
            ManagedNativePolicyFailure::Begin(error)
            | ManagedNativePolicyFailure::Commit(error) => Some(error),
            ManagedNativePolicyFailure::Callback(error) => callback_driver_error(error),
        };
        // policy faults, failed cleanup and unknown commit cannot be replayed
        if attempt == AUTOMATIC_ENROLLMENT_POLICY_TRANSACTION_MAX_ATTEMPTS
            || cleanup_failure.is_some()
            || !driver_error.is_some_and(D::is_retryable_rollback)
        {
            return Err(ManagedNativePolicyError {
                attempt,
                failure,
                cleanup_failure,
            });
        }
    }
    unreachable!("the fixed positive attempt bound always returns")
}

/// Lock-only feature fields, before adding the subject's allowlist membership.
#[derive(Clone, Copy)]
pub struct NativePolicyFlagFacts {
    pub enabled: bool,
    pub kill_switch: bool,
}

/// Profile preferences read without creating new accounts.
#[derive(Clone, Copy)]
pub struct NativePolicyProfileFacts {
    pub opted_out: bool,
    pub automatic_checkins_enabled: bool,
}

/// Lend the two identity fields that bind projected evidence to this transaction.
pub trait NativeSubjectEnrollmentIdentity {
    /// Return the exact persisted subject.
    fn subject(&self) -> &str;

    /// Return the exact persisted enrollment identity.
    fn enrollment_id(&self) -> &str;
}

/// Use a purpose-sized row projection while preserving the same policy lock sequence.
pub trait NativeSubjectPolicyDatabase: NativeManagedPolicyDatabase {
    type Enrollment: NativeSubjectEnrollmentIdentity;

    /// Ensure the parent feature row exists and take the first global lock.
    fn lock_parent_flag(&mut self) -> Result<NativePolicyFlagFacts, Self::Error>;

    /// Ensure and lock the automatic flag without failing early on an invalid generation.
    fn lock_automatic_flag(
        &mut self,
    ) -> Result<(NativePolicyFlagFacts, LockedNativePolicyGeneration), Self::Error>;

    /// Read the exact parent's allowlist entry under both global locks.
    fn read_parent_allowlist(&mut self, subject: &str) -> Result<bool, Self::Error>;

    /// Read the automatic allowlist entry after the parent one.
    fn read_automatic_allowlist(&mut self, subject: &str) -> Result<bool, Self::Error>;

    /// Lock an existing profile without creating it.
    fn lock_profile(
        &mut self,
        subject: &str,
    ) -> Result<Option<NativePolicyProfileFacts>, Self::Error>;

    /// Lock the exact subject-owned row using the ordered policy query.
    fn lock_enrollment(
        &mut self,
        subject: &str,
        enrollment_id: &str,
        order: EnrollmentCleanupCandidateOrder,
    ) -> Result<Option<Self::Enrollment>, Self::Error>;

    /// Update the same held enrollment and fail if exactly one row was not updated.
    fn mark_expiry(
        &mut self,
        subject: &str,
        enrollment_id: &str,
        update: EnrollmentExpiryUpdate,
    ) -> Result<(), Self::Error>;

    /// Advance the current locked automatic flag within the enclosing attempt.
    fn advance_generation(&mut self, generation: NativePolicyGeneration)
    -> Result<(), Self::Error>;
}

/// Describe the precise failing lock without exposing the enrolled identity.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeSubjectPolicyPhase {
    Parent,
    Automatic,
    ParentAllowlist,
    AutomaticAllowlist,
    Profile,
    Enrollment,
}

/// Keep enough internal driver evidence to classify a proven rollback.
#[derive(Debug)]
pub struct NativeSubjectPolicyLockError<E>(pub NativeSubjectPolicyPhase, pub E);

/// Capture all policy facts from one set of transaction locks.
pub struct LockedNativeSubjectPolicy<R> {
    pub parent: NativePolicyFlagFacts,
    pub automatic: NativePolicyFlagFacts,
    pub parent_allowlisted: bool,
    pub automatic_allowlisted: bool,
    pub profile: Option<NativePolicyProfileFacts>,
    pub enrollment: Option<R>,
    pub generation: LockedNativePolicyGeneration,
}

/// Reestablish the canonical policy lock order for each fresh attempt.
pub fn lock_native_subject_policy<D: NativeSubjectPolicyDatabase>(
    database: &mut D,
    subject: &str,
    enrollment_id: &str,
) -> Result<LockedNativeSubjectPolicy<D::Enrollment>, NativeSubjectPolicyLockError<D::Error>> {
    use NativeSubjectPolicyPhase as Phase;
    let parent = database
        .lock_parent_flag()
        .map_err(|error| NativeSubjectPolicyLockError(Phase::Parent, error))?;
    let (automatic, generation) = database
        .lock_automatic_flag()
        .map_err(|error| NativeSubjectPolicyLockError(Phase::Automatic, error))?;
    // an empty subject skips the subject-scoped source effects entirely
    let (parent_allowlisted, automatic_allowlisted, profile, enrollment) = if subject.is_empty() {
        (false, false, None, None)
    } else {
        let parent_allowed = database
            .read_parent_allowlist(subject)
            .map_err(|error| NativeSubjectPolicyLockError(Phase::ParentAllowlist, error))?;
        let automatic_allowed = database
            .read_automatic_allowlist(subject)
            .map_err(|error| NativeSubjectPolicyLockError(Phase::AutomaticAllowlist, error))?;
        let profile = database
            .lock_profile(subject)
            .map_err(|error| NativeSubjectPolicyLockError(Phase::Profile, error))?;
        let enrollment = database
            .lock_enrollment(
                subject,
                enrollment_id,
                EnrollmentCleanupCandidateOrder::EnrollmentIdAscending,
            )
            .map_err(|error| NativeSubjectPolicyLockError(Phase::Enrollment, error))?
            .filter(|row| row.subject() == subject && row.enrollment_id() == enrollment_id);
        (parent_allowed, automatic_allowed, profile, enrollment)
    };
    Ok(LockedNativeSubjectPolicy {
        parent,
        automatic,
        parent_allowlisted,
        automatic_allowlisted,
        profile,
        enrollment,
        generation,
    })
}

/// Apply the reusable expiry helper to the exact row identity and locked generation.
pub fn observe_subject_policy_expiry<D: NativeSubjectPolicyDatabase>(
    database: &mut D,
    subject: &str,
    enrollment_id: &str,
    row: LockedEnrollmentExpiry,
    now: Time,
    generation: LockedNativePolicyGeneration,
) -> Result<PendingEnrollmentExpiryObservation, EnrollmentExpiryObservationError<D::Error>> {
    let mut transaction = SubjectPolicyExpiry {
        database,
        subject,
        enrollment_id,
        generation,
    };
    observe_locked_enrollment_expiry(row, now, &mut transaction)
}

/// Safely extract only actual driver errors for managed transaction classification.
pub fn expiry_driver_error<E>(error: &EnrollmentExpiryObservationError<E>) -> Option<&E> {
    match error {
        EnrollmentExpiryObservationError::EnrollmentUpdate(source)
        | EnrollmentExpiryObservationError::GenerationUpdate(source) => Some(source),
        _ => None,
    }
}

/// Keep caller-held row and generation custody across an expiry update.
struct SubjectPolicyExpiry<'a, D> {
    database: &'a mut D,
    subject: &'a str,
    enrollment_id: &'a str,
    generation: LockedNativePolicyGeneration,
}

impl<D: NativeSubjectPolicyDatabase> LockedEnrollmentExpiryTransaction
    for SubjectPolicyExpiry<'_, D>
{
    type Error = D::Error;

    /// Address only the locked row.
    fn mark_expiry_observed(&mut self, update: EnrollmentExpiryUpdate) -> Result<(), Self::Error> {
        self.database
            .mark_expiry(self.subject, self.enrollment_id, update)
    }

    /// Read the current attempt's generation.
    fn locked_policy_generation(&self) -> LockedNativePolicyGeneration {
        self.generation
    }

    /// Write into the same transaction.
    fn advance_policy_generation(
        &mut self,
        next: NativePolicyGeneration,
    ) -> Result<(), Self::Error> {
        self.database.advance_generation(next)
    }
}
