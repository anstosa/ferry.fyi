//! Read committed native status and bootstrap policy under the exact shared locks.

use super::{
    native_access::{
        AuthorizedNativeAccess, NativeAccessOperation, status::NativeStatusHandlerResponse,
    },
    native_locked_policy_view::{
        InvalidLockedNativePolicyGeneration, LockedNativeFlag, LockedNativePolicyEnrollment,
        LockedNativePolicyProfile, LockedNativePolicyView, NativeEnrollmentBootstrapPolicy,
    },
    native_policy_status::{
        NativePolicyStatusField, NativePolicyStatusHandlerFailure, NativePolicyStatusString,
        NativePolicyStatusValue, ValidatedNativePolicyStatus,
    },
};
use crate::{
    native_checkin_policy::AutomaticCheckinNativeScope,
    persistence::{
        automatic_enrollment_cleanup::EnrollmentCleanupDateMilliseconds as Time,
        native_enrollment_expiry::{EnrollmentExpiryObservationError, LockedEnrollmentExpiry},
        native_enrollment_revocation::LockedNativePolicyGeneration,
        native_subject_policy_transaction::{
            NativeSubjectEnrollmentIdentity, NativeSubjectPolicyDatabase,
            NativeSubjectPolicyLockError, expiry_driver_error, lock_native_subject_policy,
            observe_subject_policy_expiry, run_managed_native_policy,
        },
    },
};

/// Project only the locked fields used by native status and bootstrap.
pub struct NativePolicyEnrollmentRow {
    pub subject: String,
    pub enrollment_id: String,
    pub health_is_healthy: bool,
    pub detector_enabled: bool,
    pub revoked_at: Option<Time>,
    pub token_expires_at: Time,
    pub expiry_observed_at: Option<Time>,
    pub scopes: Vec<AutomaticCheckinNativeScope>,
}

impl NativeSubjectEnrollmentIdentity for NativePolicyEnrollmentRow {
    /// Bind the returned row to the exact authorized subject.
    fn subject(&self) -> &str {
        &self.subject
    }

    /// Bind the returned row to the exact authorized enrollment.
    fn enrollment_id(&self) -> &str {
        &self.enrollment_id
    }
}

/// Hold the exact status response fields only after transaction commit.
pub struct CommittedNativeStatusResponse([NativePolicyStatusField<'static>; 5]);

impl NativeStatusHandlerResponse for CommittedNativeStatusResponse {
    /// Lend the own-field representation to the existing route validator.
    fn as_status_value(&self) -> NativePolicyStatusValue<'_> {
        NativePolicyStatusValue::Object(&self.0)
    }
}

/// Wrap a bootstrap decision so callers cannot accidentally publish an uncommitted view.
pub struct CommittedNativeBootstrapPolicy(NativeEnrollmentBootstrapPolicy);

impl CommittedNativeBootstrapPolicy {
    /// Transfer only the readout from the successful transaction.
    pub const fn into_policy(self) -> NativeEnrollmentBootstrapPolicy {
        self.0
    }
}

/// Keep callback failures detail-free at the service boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeBootstrapPolicyUnavailable;

/// Open a policy read only for one already-authenticated status request.
pub fn read_authorized_native_status(
    database: &mut impl NativeSubjectPolicyDatabase<Enrollment = NativePolicyEnrollmentRow>,
    authorization: AuthorizedNativeAccess,
    now: Time,
) -> Result<CommittedNativeStatusResponse, NativePolicyStatusHandlerFailure> {
    // another authenticated operation cannot grant this service's effects
    if authorization.operation() != NativeAccessOperation::Status {
        return Err(NativePolicyStatusHandlerFailure::Unavailable);
    }
    let context = authorization.into_context();
    read_policy(
        database,
        &context.subject,
        &context.enrollment_id,
        now,
        |view| view.status(now),
    )
    .map(status_response)
    .map_err(|()| NativePolicyStatusHandlerFailure::Unavailable)
}

/// Open a policy read only for the config branch and one controller-sampled clock.
pub fn read_authorized_native_bootstrap_policy(
    database: &mut impl NativeSubjectPolicyDatabase<Enrollment = NativePolicyEnrollmentRow>,
    authorization: AuthorizedNativeAccess,
    now: Time,
) -> Result<CommittedNativeBootstrapPolicy, NativeBootstrapPolicyUnavailable> {
    // an unrelated authorized context cannot enter config storage
    if authorization.operation() != NativeAccessOperation::Config {
        return Err(NativeBootstrapPolicyUnavailable);
    }
    let context = authorization.into_context();
    read_policy(
        database,
        &context.subject,
        &context.enrollment_id,
        now,
        |view| view.bootstrap(now),
    )
    .map(CommittedNativeBootstrapPolicy)
    .map_err(|()| NativeBootstrapPolicyUnavailable)
}

/// Distinguish lock and expiry driver errors from policy and missing-identity failures.
enum ReadNativePolicyError<E> {
    Lock(NativeSubjectPolicyLockError<E>),
    EnrollmentNotFound,
    Expiry(EnrollmentExpiryObservationError<E>),
    InvalidGeneration,
}

/// Do not expose either response before the managed transaction commits.
fn read_policy<D, T>(
    database: &mut D,
    subject: &str,
    enrollment_id: &str,
    now: Time,
    project: impl Fn(LockedNativePolicyView<'_>) -> Result<T, InvalidLockedNativePolicyGeneration>,
) -> Result<T, ()>
where
    D: NativeSubjectPolicyDatabase<Enrollment = NativePolicyEnrollmentRow>,
{
    run_managed_native_policy(
        database,
        |database| project_locked_policy(database, subject, enrollment_id, now, &project),
        // only actual store failures may be classified as confirmed rollback
        |error| match error {
            ReadNativePolicyError::Lock(NativeSubjectPolicyLockError(_, source)) => Some(source),
            ReadNativePolicyError::Expiry(error) => expiry_driver_error(error),
            _ => None,
        },
    )
    .map_err(|_| ())
}

/// Project one locked row after linearizing any expiry crossed since authentication.
fn project_locked_policy<D, T>(
    database: &mut D,
    subject: &str,
    enrollment_id: &str,
    now: Time,
    project: impl Fn(LockedNativePolicyView<'_>) -> Result<T, InvalidLockedNativePolicyGeneration>,
) -> Result<T, ReadNativePolicyError<D::Error>>
where
    D: NativeSubjectPolicyDatabase<Enrollment = NativePolicyEnrollmentRow>,
{
    let locked = lock_native_subject_policy(database, subject, enrollment_id)
        .map_err(ReadNativePolicyError::Lock)?;
    let Some(mut enrollment) = locked.enrollment else {
        return Err(ReadNativePolicyError::EnrollmentNotFound);
    };
    let mut generation = locked.generation;
    // these two callers observe expiry only on an enrollment not yet revoked
    if enrollment.revoked_at.is_none() && enrollment.token_expires_at <= now {
        let observed = observe_subject_policy_expiry(
            database,
            subject,
            enrollment_id,
            LockedEnrollmentExpiry {
                token_expires_at: enrollment.token_expires_at,
                expiry_observed_at: enrollment.expiry_observed_at,
            },
            now,
            generation,
        )
        .map_err(ReadNativePolicyError::Expiry)?;
        generation = LockedNativePolicyGeneration::Safe(observed.server_policy_generation);
        // retain the same post-update facts that the current model serializer reads
        if observed.observed {
            enrollment.health_is_healthy = false;
            enrollment.detector_enabled = false;
        }
    }
    project(LockedNativePolicyView {
        parent: LockedNativeFlag {
            enabled: locked.parent.enabled,
            kill_switch: locked.parent.kill_switch,
            allowlisted: locked.parent_allowlisted,
        },
        automatic: LockedNativeFlag {
            enabled: locked.automatic.enabled,
            kill_switch: locked.automatic.kill_switch,
            allowlisted: locked.automatic_allowlisted,
        },
        profile: locked.profile.map(|profile| LockedNativePolicyProfile {
            opted_out: profile.opted_out,
            automatic_checkins_enabled: profile.automatic_checkins_enabled,
        }),
        enrollment: LockedNativePolicyEnrollment {
            health_is_healthy: enrollment.health_is_healthy,
            detector_enabled: enrollment.detector_enabled,
            revoked_at: enrollment.revoked_at,
            token_expires_at: enrollment.token_expires_at,
            scopes: &enrollment.scopes,
        },
        generation,
    })
    .map_err(|_| ReadNativePolicyError::InvalidGeneration)
}

/// Preserve all five fields for the existing fail-closed HTTP output validator.
fn status_response(status: ValidatedNativePolicyStatus) -> CommittedNativeStatusResponse {
    CommittedNativeStatusResponse([
        NativePolicyStatusField {
            key: "automaticEnabled",
            value: NativePolicyStatusValue::Boolean(status.automatic_enabled),
        },
        NativePolicyStatusField {
            key: "credentialExpiryBucket",
            value: NativePolicyStatusValue::String(NativePolicyStatusString::Utf8(
                status.credential_expiry_bucket.as_str(),
            )),
        },
        NativePolicyStatusField {
            key: "rotateRecommended",
            value: NativePolicyStatusValue::Boolean(status.rotate_recommended),
        },
        NativePolicyStatusField {
            key: "schemaVersion",
            value: NativePolicyStatusValue::Number(f64::from(status.schema_version)),
        },
        NativePolicyStatusField {
            key: "serverPolicyGeneration",
            value: NativePolicyStatusValue::Number(status.server_policy_generation),
        },
    ])
}

#[cfg(test)]
#[path = "native_policy_service_adapter_tests.rs"]
mod tests;
