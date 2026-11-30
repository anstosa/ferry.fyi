//! Recheck a uniquely discovered credential inside one managed policy transaction.

use crate::native_checkin_policy::AutomaticCheckinNativeScope;

use super::{
    automatic_enrollment_cleanup::EnrollmentCleanupDateMilliseconds as Time,
    native_enrollment_admission::{
        AdmittedNativeEnrollment, LockedNativeEnrollmentAdmission, NativeEnrollmentAdmission,
        NativeEnrollmentAdmissionDenial, NativeEnrollmentAdmissionError,
        NativeEnrollmentAdmissionOutcome, NativeEnrollmentDigest, NativeEnrollmentLimiterDigest,
        NativeEnrollmentLimiterDigestPort, NativeEnrollmentPlatform,
        decide_locked_native_enrollment_admission,
    },
    native_enrollment_expiry::{EnrollmentExpiryObservationError, LockedEnrollmentExpiry},
    native_enrollment_revocation::NativePolicyGeneration,
    native_subject_policy_transaction::{
        ManagedNativePolicyError, NativeSubjectEnrollmentIdentity, NativeSubjectPolicyDatabase,
        NativeSubjectPolicyLockError, expiry_driver_error, lock_native_subject_policy,
        observe_subject_policy_expiry, run_managed_native_policy,
    },
};

/// A projected locked enrollment contains only the fields used by authentication.
pub struct UniqueNativeEnrollmentRow {
    pub enrollment_id: String,
    pub subject: String,
    pub platform: NativeEnrollmentPlatform,
    pub scopes: Vec<AutomaticCheckinNativeScope>,
    pub current_token_digest: String,
    pub predecessor_token_digest: Option<String>,
    pub predecessor_acknowledged_at: Option<Time>,
    pub predecessor_valid_until: Option<Time>,
    pub token_expires_at: Time,
    pub revoked_at: Option<Time>,
    pub expiry_observed_at: Option<Time>,
}

impl UniqueNativeEnrollmentRow {
    /// Lend the exact immutable admission snapshot for the duration of this attempt.
    fn admission(&self) -> LockedNativeEnrollmentAdmission<'_> {
        LockedNativeEnrollmentAdmission {
            enrollment_id: &self.enrollment_id,
            subject: &self.subject,
            platform: self.platform,
            scopes: &self.scopes,
            current_token_digest: &self.current_token_digest,
            predecessor_token_digest: self.predecessor_token_digest.as_deref(),
            predecessor_acknowledged_at: self.predecessor_acknowledged_at,
            predecessor_valid_until: self.predecessor_valid_until,
            token_expires_at: self.token_expires_at,
            revoked_at: self.revoked_at,
        }
    }
}

impl NativeSubjectEnrollmentIdentity for UniqueNativeEnrollmentRow {
    /// Return the exact persisted subject for the common lock ownership check.
    fn subject(&self) -> &str {
        &self.subject
    }

    /// Return the exact persisted enrollment identity.
    fn enrollment_id(&self) -> &str {
        &self.enrollment_id
    }
}

/// The enclosed result can be released only after the transaction commits.
pub struct CommittedUniqueNativeAuthentication(UniqueNativeAuthenticationOutcome);

impl CommittedUniqueNativeAuthentication {
    /// Transfer an authenticated identity or denial to the service adapter.
    pub fn into_outcome(self) -> UniqueNativeAuthenticationOutcome {
        self.0
    }
}

/// Carry no presented token or stored digest outside the transaction.
pub enum UniqueNativeAuthenticationOutcome {
    Authenticated {
        enrollment_id: String,
        subject: String,
        scopes: Vec<AutomaticCheckinNativeScope>,
        platform: NativeEnrollmentPlatform,
        limiter_digest: NativeEnrollmentLimiterDigest,
        generation: NativePolicyGeneration,
    },
    Denied(NativeEnrollmentAdmissionDenial),
}

/// Keep authentication callback and infrastructure failures internal.
#[derive(Debug)]
pub enum UniqueEnrollmentFailure<E, L> {
    Lock(NativeSubjectPolicyLockError<E>),
    Admission(NativeEnrollmentAdmissionError<L>),
    Expiry(EnrollmentExpiryObservationError<E>),
}

pub type UniqueEnrollmentTransactionError<E, L> =
    ManagedNativePolicyError<E, UniqueEnrollmentFailure<E, L>>;

/// Verify the same discovered identity, retrying only confirmed transaction rollbacks.
pub fn verify_unique_native_enrollment<D, P>(
    database: &mut D,
    limiter_digest: &mut P,
    subject: &str,
    enrollment_id: &str,
    digest: NativeEnrollmentDigest<'_>,
    scope: AutomaticCheckinNativeScope,
    now: Time,
) -> Result<CommittedUniqueNativeAuthentication, UniqueEnrollmentTransactionError<D::Error, P::Error>>
where
    D: NativeSubjectPolicyDatabase<Enrollment = UniqueNativeEnrollmentRow>,
    P: NativeEnrollmentLimiterDigestPort,
{
    let input = UniqueEnrollmentInput {
        subject,
        enrollment_id,
        digest,
        scope,
        now,
    };
    run_managed_native_policy(
        database,
        |db| authenticated_inside_lock(db, limiter_digest, &input),
        // only actual driver errors may opt into the managed retry
        |error| match error {
            UniqueEnrollmentFailure::Lock(NativeSubjectPolicyLockError(_, source)) => Some(source),
            UniqueEnrollmentFailure::Expiry(error) => expiry_driver_error(error),
            UniqueEnrollmentFailure::Admission(_) => None,
        },
    )
    .map(CommittedUniqueNativeAuthentication)
}

/// Scope one complete callback attempt to the originally discovered identity and clock.
struct UniqueEnrollmentInput<'a> {
    subject: &'a str,
    enrollment_id: &'a str,
    digest: NativeEnrollmentDigest<'a>,
    scope: AutomaticCheckinNativeScope,
    now: Time,
}

/// Hold the exact shared policy lock order and run the reusable locked admission.
fn authenticated_inside_lock<D, P>(
    database: &mut D,
    limiter_digest: &mut P,
    input: &UniqueEnrollmentInput<'_>,
) -> Result<UniqueNativeAuthenticationOutcome, UniqueEnrollmentFailure<D::Error, P::Error>>
where
    D: NativeSubjectPolicyDatabase<Enrollment = UniqueNativeEnrollmentRow>,
    P: NativeEnrollmentLimiterDigestPort,
{
    let locked = lock_native_subject_policy(database, input.subject, input.enrollment_id)
        .map_err(UniqueEnrollmentFailure::Lock)?;
    let admission = locked
        .enrollment
        .as_ref()
        .map(UniqueNativeEnrollmentRow::admission);
    let result = decide_locked_native_enrollment_admission(
        admission.as_ref(),
        input.digest,
        input.scope,
        input.now,
        locked.generation,
        limiter_digest,
    )
    .map_err(UniqueEnrollmentFailure::Admission)?;
    match result {
        NativeEnrollmentAdmission::Authenticated(context) => Ok(own_context(context)),
        NativeEnrollmentAdmission::Denied(denial) => {
            Ok(UniqueNativeAuthenticationOutcome::Denied(denial))
        }
        NativeEnrollmentAdmission::ObserveExpiry(command) => {
            // an expiry command is minted only from the already matched locked row
            let row = locked
                .enrollment
                .as_ref()
                .expect("expiry decision requires its locked enrollment");
            let result = observe_subject_policy_expiry(
                database,
                input.subject,
                command.enrollment_id,
                LockedEnrollmentExpiry {
                    token_expires_at: command.expected_token_expires_at,
                    expiry_observed_at: row.expiry_observed_at,
                },
                command.observed_at,
                locked.generation,
            )
            .map_err(UniqueEnrollmentFailure::Expiry)?;
            Ok(UniqueNativeAuthenticationOutcome::Denied(
                NativeEnrollmentAdmissionDenial {
                    outcome: NativeEnrollmentAdmissionOutcome::EnrollmentExpired,
                    server_policy_generation: result.server_policy_generation,
                },
            ))
        }
    }
}

/// Copy the exact admitted facts so database row custody ends before COMMIT.
fn own_context(context: AdmittedNativeEnrollment<'_>) -> UniqueNativeAuthenticationOutcome {
    UniqueNativeAuthenticationOutcome::Authenticated {
        enrollment_id: context.enrollment_id.into(),
        subject: context.subject.into(),
        scopes: context.scopes.to_vec(),
        platform: context.platform,
        limiter_digest: context.enrollment_limiter_digest,
        generation: context.server_policy_generation,
    }
}

#[cfg(test)]
#[path = "native_unique_enrollment_authentication_tests.rs"]
mod tests;
