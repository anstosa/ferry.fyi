//! Managed transaction adapter for native enrollment health and rotation acknowledgement.

extern crate alloc;

use alloc::{string::String, vec::Vec};

use crate::{
    contract::generated_native_checkin_policy::{
        AutomaticCheckinCapabilityVersion, AutomaticCheckinNativeScope,
        AutomaticCheckinSchemaVersion, AutomaticEnrollmentDeviceV1,
        AutomaticEnrollmentDeviceV1Health, AutomaticEnrollmentHealthResultV1,
        AutomaticEnrollmentPlatform, AutomaticNativePolicyStatusV1, NullableValue,
    },
    http::native_locked_policy_view::{
        InvalidLockedNativePolicyGeneration, LockedNativeFlag, LockedNativePolicyEnrollment,
        LockedNativePolicyProfile, LockedNativePolicyView,
    },
};

use super::{
    authenticated_enrollment_account::{
        AuthenticatedEnrollmentExpiryChanges, AuthenticatedEnrollmentHealth,
    },
    automatic_enrollment_cleanup::EnrollmentCleanupDateMilliseconds as Time,
    native_enrollment_expiry::EnrollmentExpiryUpdate,
    native_enrollment_health_ack::{
        LockedNativeEnrollmentHealthAckTransaction, NativeEnrollmentHealthAckError,
        NativeEnrollmentHealthAckRejection, NativeEnrollmentHealthChanges,
        NativeEnrollmentHealthInput, NativeEnrollmentRotationAcknowledgement,
        NativeInstallationNonceHash, PendingNativeEnrollmentAcknowledgement,
        PendingNativeEnrollmentHealth, SubjectOwnedHealthAckEnrollment,
        acknowledge_locked_native_enrollment_rotation, update_locked_native_enrollment_health,
    },
    native_enrollment_revocation::{
        LockedNativePolicyGeneration, NativeEnrollmentId, NativeEnrollmentRevocationChanges,
        NativePolicyGeneration,
    },
    native_subject_policy_transaction::{
        LockedNativeSubjectPolicy, ManagedNativePolicyError, NativeSubjectEnrollmentIdentity,
        NativeSubjectPolicyDatabase, NativeSubjectPolicyLockError, lock_native_subject_policy,
        run_managed_native_policy,
    },
};

/// Complete privacy-minimal row projection required by both managed operations.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NativeEnrollmentHealthAckRow {
    pub detector_enabled: bool,
    pub enrollment_id: String,
    pub expiry_observed_at: Option<Time>,
    pub health: AuthenticatedEnrollmentHealth,
    pub installation_nonce_hash: String,
    pub platform: AutomaticEnrollmentPlatform,
    pub predecessor_acknowledged_at: Option<Time>,
    pub predecessor_token_digest_present: bool,
    pub predecessor_valid_until: Option<Time>,
    pub revoked_at: Option<Time>,
    pub scopes: Vec<AutomaticCheckinNativeScope>,
    pub subject: String,
    pub token_expires_at: Time,
    pub token_rotated_at: Option<Time>,
}

impl NativeSubjectEnrollmentIdentity for NativeEnrollmentHealthAckRow {
    /// Bind the row to the subject used by the canonical policy locks.
    fn subject(&self) -> &str {
        &self.subject
    }

    /// Bind the row to the validated route enrollment identity.
    fn enrollment_id(&self) -> &str {
        &self.enrollment_id
    }
}

/// Add exact row mutations to the existing canonical subject-policy transaction.
pub trait NativeEnrollmentHealthAckServiceDatabase:
    NativeSubjectPolicyDatabase<Enrollment = NativeEnrollmentHealthAckRow>
{
    /// Revoke only the exact row held by the current subject transaction.
    fn revoke_health_ack_enrollment(
        &mut self,
        subject: &str,
        enrollment_id: &str,
        changes: NativeEnrollmentRevocationChanges,
    ) -> Result<(), Self::Error>;

    /// Persist one accepted health observation on the exact held row.
    fn update_health_ack_enrollment(
        &mut self,
        subject: &str,
        enrollment_id: &str,
        changes: NativeEnrollmentHealthChanges,
    ) -> Result<(), Self::Error>;

    /// End predecessor overlap on the exact held row.
    fn acknowledge_health_ack_rotation(
        &mut self,
        subject: &str,
        enrollment_id: &str,
        changes: NativeEnrollmentRotationAcknowledgement,
    ) -> Result<(), Self::Error>;
}

/// One committed public health result or committed fixed lifecycle rejection.
#[derive(Clone, Debug, PartialEq)]
pub enum CommittedNativeEnrollmentHealth {
    Updated(AutomaticEnrollmentHealthResultV1),
    Rejected(NativeEnrollmentHealthAckRejection),
}

/// One committed public status result or committed fixed lifecycle rejection.
#[derive(Clone, Debug, PartialEq)]
pub enum CommittedNativeEnrollmentAcknowledgement {
    Acknowledged(AutomaticNativePolicyStatusV1),
    Rejected(NativeEnrollmentHealthAckRejection),
}

/// Callback failures that require rollback rather than a fixed committed rejection.
#[derive(Debug)]
pub enum NativeEnrollmentHealthAckServiceCallbackError<E> {
    Lock(NativeSubjectPolicyLockError<E>),
    IncoherentLockedRow,
    Transition(NativeEnrollmentHealthAckError<E>),
    InvalidPolicyView(InvalidLockedNativePolicyGeneration),
}

/// Exact managed health service failure with attempt and cleanup evidence.
pub type NativeEnrollmentHealthServiceError<E> =
    ManagedNativePolicyError<E, NativeEnrollmentHealthAckServiceCallbackError<E>>;

/// Exact managed acknowledgement service failure with attempt and cleanup evidence.
pub type NativeEnrollmentAcknowledgementServiceError<E> =
    ManagedNativePolicyError<E, NativeEnrollmentHealthAckServiceCallbackError<E>>;

/// Run one health update under fresh canonical locks and publish only after commit.
pub fn update_managed_native_enrollment_health<D: NativeEnrollmentHealthAckServiceDatabase>(
    database: &mut D,
    subject: &str,
    enrollment_id: NativeEnrollmentId<'_>,
    input: NativeEnrollmentHealthInput<'_>,
    now: Time,
) -> Result<CommittedNativeEnrollmentHealth, NativeEnrollmentHealthServiceError<D::Error>> {
    run_managed_native_policy(
        database,
        |database| health_attempt(database, subject, enrollment_id, input, now),
        callback_driver_error,
    )
}

/// Run one rotation acknowledgement under fresh locks and publish only after commit.
pub fn acknowledge_managed_native_enrollment_rotation<
    D: NativeEnrollmentHealthAckServiceDatabase,
>(
    database: &mut D,
    subject: &str,
    enrollment_id: NativeEnrollmentId<'_>,
    installation_nonce_hash: NativeInstallationNonceHash<'_>,
    now: Time,
) -> Result<
    CommittedNativeEnrollmentAcknowledgement,
    NativeEnrollmentAcknowledgementServiceError<D::Error>,
> {
    run_managed_native_policy(
        database,
        |database| {
            acknowledgement_attempt(
                database,
                subject,
                enrollment_id,
                installation_nonce_hash,
                now,
            )
        },
        callback_driver_error,
    )
}

/// Complete one health callback while retaining locked policy facts for projection.
fn health_attempt<D: NativeEnrollmentHealthAckServiceDatabase>(
    database: &mut D,
    subject: &str,
    enrollment_id: NativeEnrollmentId<'_>,
    input: NativeEnrollmentHealthInput<'_>,
    now: Time,
) -> Result<CommittedNativeEnrollmentHealth, NativeEnrollmentHealthAckServiceCallbackError<D::Error>>
{
    let locked = lock_native_subject_policy(database, subject, enrollment_id.as_str())
        .map_err(NativeEnrollmentHealthAckServiceCallbackError::Lock)?;
    let nonce_hash = match locked.enrollment.as_ref() {
        Some(row) => Some(
            NativeInstallationNonceHash::parse(&row.installation_nonce_hash)
                .ok_or(NativeEnrollmentHealthAckServiceCallbackError::IncoherentLockedRow)?,
        ),
        None => None,
    };
    let enrollment = locked
        .enrollment
        .as_ref()
        .zip(nonce_hash)
        .map(|(row, hash)| transition_row(row, hash));
    let mut transaction = HealthAckTransaction {
        database,
        subject,
        enrollment_id: enrollment_id.as_str(),
        generation: locked.generation,
    };
    let decision = update_locked_native_enrollment_health(
        subject,
        enrollment_id,
        enrollment,
        input,
        now,
        &mut transaction,
    )
    .map_err(NativeEnrollmentHealthAckServiceCallbackError::Transition)?;
    // fixed lifecycle rejections remain successful callback values so they commit
    match decision {
        PendingNativeEnrollmentHealth::Rejected(rejection) => {
            Ok(CommittedNativeEnrollmentHealth::Rejected(rejection))
        }
        PendingNativeEnrollmentHealth::Updated {
            server_policy_generation,
            ..
        } => {
            let row = locked
                .enrollment
                .as_ref()
                .ok_or(NativeEnrollmentHealthAckServiceCallbackError::IncoherentLockedRow)?;
            Ok(CommittedNativeEnrollmentHealth::Updated(health_result(
                row,
                input,
                now,
                server_policy_generation,
            )))
        }
    }
}

/// Complete one acknowledgement callback and project status from the same locks.
fn acknowledgement_attempt<D: NativeEnrollmentHealthAckServiceDatabase>(
    database: &mut D,
    subject: &str,
    enrollment_id: NativeEnrollmentId<'_>,
    installation_nonce_hash: NativeInstallationNonceHash<'_>,
    now: Time,
) -> Result<
    CommittedNativeEnrollmentAcknowledgement,
    NativeEnrollmentHealthAckServiceCallbackError<D::Error>,
> {
    let locked = lock_native_subject_policy(database, subject, enrollment_id.as_str())
        .map_err(NativeEnrollmentHealthAckServiceCallbackError::Lock)?;
    let nonce_hash = match locked.enrollment.as_ref() {
        Some(row) => Some(
            NativeInstallationNonceHash::parse(&row.installation_nonce_hash)
                .ok_or(NativeEnrollmentHealthAckServiceCallbackError::IncoherentLockedRow)?,
        ),
        None => None,
    };
    let enrollment = locked
        .enrollment
        .as_ref()
        .zip(nonce_hash)
        .map(|(row, hash)| transition_row(row, hash));
    let mut transaction = HealthAckTransaction {
        database,
        subject,
        enrollment_id: enrollment_id.as_str(),
        generation: locked.generation,
    };
    let decision = acknowledge_locked_native_enrollment_rotation(
        subject,
        enrollment_id,
        enrollment,
        installation_nonce_hash,
        now,
        &mut transaction,
    )
    .map_err(NativeEnrollmentHealthAckServiceCallbackError::Transition)?;
    // fixed lifecycle rejections remain successful callback values so they commit
    match decision {
        PendingNativeEnrollmentAcknowledgement::Rejected(rejection) => Ok(
            CommittedNativeEnrollmentAcknowledgement::Rejected(rejection),
        ),
        PendingNativeEnrollmentAcknowledgement::Acknowledged {
            server_policy_generation,
            ..
        } => {
            let row = locked
                .enrollment
                .as_ref()
                .ok_or(NativeEnrollmentHealthAckServiceCallbackError::IncoherentLockedRow)?;
            let status = locked_policy_view(&locked, row, server_policy_generation)
                .status(now)
                .map_err(NativeEnrollmentHealthAckServiceCallbackError::InvalidPolicyView)?;
            Ok(CommittedNativeEnrollmentAcknowledgement::Acknowledged(
                AutomaticNativePolicyStatusV1 {
                    automatic_enabled: status.automatic_enabled,
                    credential_expiry_bucket: status.credential_expiry_bucket,
                    rotate_recommended: status.rotate_recommended,
                    schema_version: AutomaticCheckinSchemaVersion,
                    server_policy_generation: status.server_policy_generation,
                },
            ))
        }
    }
}

/// Borrow one validated transition view without exposing digest text in results.
fn transition_row<'a>(
    row: &'a NativeEnrollmentHealthAckRow,
    installation_nonce_hash: NativeInstallationNonceHash<'a>,
) -> SubjectOwnedHealthAckEnrollment<'a> {
    SubjectOwnedHealthAckEnrollment {
        detector_enabled: row.detector_enabled,
        enrollment_id: &row.enrollment_id,
        expiry_observed_at: row.expiry_observed_at,
        health: row.health,
        installation_nonce_hash,
        predecessor_acknowledged_at: row.predecessor_acknowledged_at,
        predecessor_token_digest_present: row.predecessor_token_digest_present,
        predecessor_valid_until: row.predecessor_valid_until,
        revoked_at: row.revoked_at,
        subject: &row.subject,
        token_expires_at: row.token_expires_at,
        token_rotated_at: row.token_rotated_at,
    }
}

/// Project one committed health response from the locked row plus accepted changes.
fn health_result(
    row: &NativeEnrollmentHealthAckRow,
    input: NativeEnrollmentHealthInput<'_>,
    now: Time,
    generation: NativePolicyGeneration,
) -> AutomaticEnrollmentHealthResultV1 {
    AutomaticEnrollmentHealthResultV1 {
        enrollment: AutomaticEnrollmentDeviceV1 {
            active: row.revoked_at.is_none() && row.token_expires_at > now,
            capability_version: AutomaticCheckinCapabilityVersion,
            detector_enabled: input.detector_enabled,
            enrollment_id: row.enrollment_id.clone(),
            expires_at_ms: row.token_expires_at.get() as f64,
            health: generated_health(input.health),
            platform: row.platform,
            revoked_at_ms: match row.revoked_at {
                Some(revoked_at) => NullableValue::Value(revoked_at.get() as f64),
                None => NullableValue::Null,
            },
        },
        schema_version: AutomaticCheckinSchemaVersion,
        server_policy_generation: generation.get() as f64,
    }
}

/// Reuse the shared locked policy projection for acknowledgement status.
fn locked_policy_view<'a>(
    locked: &LockedNativeSubjectPolicy<NativeEnrollmentHealthAckRow>,
    row: &'a NativeEnrollmentHealthAckRow,
    generation: NativePolicyGeneration,
) -> LockedNativePolicyView<'a> {
    LockedNativePolicyView {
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
            health_is_healthy: row.health == AuthenticatedEnrollmentHealth::Healthy,
            detector_enabled: row.detector_enabled,
            revoked_at: row.revoked_at,
            token_expires_at: row.token_expires_at,
            scopes: &row.scopes,
        },
        generation: LockedNativePolicyGeneration::Safe(generation),
    }
}

/// Map persistence health vocabulary into the compiler-generated contract enum.
const fn generated_health(
    value: AuthenticatedEnrollmentHealth,
) -> AutomaticEnrollmentDeviceV1Health {
    match value {
        AuthenticatedEnrollmentHealth::Degraded => AutomaticEnrollmentDeviceV1Health::Degraded,
        AuthenticatedEnrollmentHealth::Disabled => AutomaticEnrollmentDeviceV1Health::Disabled,
        AuthenticatedEnrollmentHealth::Healthy => AutomaticEnrollmentDeviceV1Health::Healthy,
        AuthenticatedEnrollmentHealth::Pending => AutomaticEnrollmentDeviceV1Health::Pending,
    }
}

/// Extract only real driver errors for proven-rollback retry classification.
fn callback_driver_error<E>(
    error: &NativeEnrollmentHealthAckServiceCallbackError<E>,
) -> Option<&E> {
    match error {
        NativeEnrollmentHealthAckServiceCallbackError::Lock(NativeSubjectPolicyLockError(
            _,
            source,
        )) => Some(source),
        NativeEnrollmentHealthAckServiceCallbackError::Transition(
            NativeEnrollmentHealthAckError::Driver { source, .. },
        ) => Some(source),
        _ => None,
    }
}

/// Carry attempt-local identity and generation into the pure transition effects.
struct HealthAckTransaction<'a, D> {
    database: &'a mut D,
    subject: &'a str,
    enrollment_id: &'a str,
    generation: LockedNativePolicyGeneration,
}

impl<D: NativeEnrollmentHealthAckServiceDatabase> LockedNativeEnrollmentHealthAckTransaction
    for HealthAckTransaction<'_, D>
{
    type Error = D::Error;

    /// Read this attempt's locked policy generation.
    fn locked_policy_generation(&self) -> LockedNativePolicyGeneration {
        self.generation
    }

    /// Revoke only the exact subject-owned row held by this attempt.
    fn revoke_enrollment(
        &mut self,
        changes: NativeEnrollmentRevocationChanges,
    ) -> Result<(), Self::Error> {
        self.database
            .revoke_health_ack_enrollment(self.subject, self.enrollment_id, changes)
    }

    /// Convert the shared expiry update into the existing policy database port.
    fn observe_expiry(
        &mut self,
        changes: AuthenticatedEnrollmentExpiryChanges,
    ) -> Result<(), Self::Error> {
        self.database.mark_expiry(
            self.subject,
            self.enrollment_id,
            EnrollmentExpiryUpdate {
                detector_enabled: changes.detector_enabled,
                expiry_observed_at: changes.expiry_observed_at,
                health: changes.health,
                health_updated_at: changes.health_updated_at,
            },
        )
    }

    /// Update only the exact subject-owned row held by this attempt.
    fn update_health(&mut self, changes: NativeEnrollmentHealthChanges) -> Result<(), Self::Error> {
        self.database
            .update_health_ack_enrollment(self.subject, self.enrollment_id, changes)
    }

    /// Acknowledge only the exact subject-owned row held by this attempt.
    fn acknowledge_rotation(
        &mut self,
        changes: NativeEnrollmentRotationAcknowledgement,
    ) -> Result<(), Self::Error> {
        self.database
            .acknowledge_health_ack_rotation(self.subject, self.enrollment_id, changes)
    }

    /// Advance and retain one generation inside this attempt.
    fn advance_policy_generation(
        &mut self,
        next: NativePolicyGeneration,
    ) -> Result<(), Self::Error> {
        self.database.advance_generation(next)?;
        self.generation = LockedNativePolicyGeneration::Safe(next);
        Ok(())
    }
}

#[cfg(test)]
#[path = "native_enrollment_health_ack_service_tests.rs"]
pub(crate) mod tests;
