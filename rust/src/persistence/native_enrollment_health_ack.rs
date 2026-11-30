//! Pure locked-row transitions for native enrollment health and rotation acknowledgement.

use super::{
    authenticated_enrollment_account::{
        AuthenticatedEnrollmentExpiryChanges, AuthenticatedEnrollmentHealth,
    },
    automatic_enrollment_cleanup::EnrollmentCleanupDateMilliseconds,
    native_enrollment_admission::NativeEnrollmentDigest,
    native_enrollment_revocation::{
        LockedNativePolicyGeneration, NativeEnrollmentHealth, NativeEnrollmentId,
        NativeEnrollmentRevocationChanges, NativePolicyGeneration,
    },
};

/// A SHA-256 installation binding kept distinct from bearer-token HMAC identities.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeInstallationNonceHash<'a>(NativeEnrollmentDigest<'a>);

impl<'a> NativeInstallationNonceHash<'a> {
    /// Admit only the existing exact lowercase 32-byte digest representation.
    pub fn parse(value: &'a str) -> Option<Self> {
        Some(Self(NativeEnrollmentDigest::parse(value)?))
    }
}

/// One row already locked under the parent policy, subject, and enrollment identity.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SubjectOwnedHealthAckEnrollment<'a> {
    pub detector_enabled: bool,
    pub enrollment_id: &'a str,
    pub expiry_observed_at: Option<EnrollmentCleanupDateMilliseconds>,
    pub health: AuthenticatedEnrollmentHealth,
    pub installation_nonce_hash: NativeInstallationNonceHash<'a>,
    pub predecessor_acknowledged_at: Option<EnrollmentCleanupDateMilliseconds>,
    pub predecessor_token_digest_present: bool,
    pub predecessor_valid_until: Option<EnrollmentCleanupDateMilliseconds>,
    pub revoked_at: Option<EnrollmentCleanupDateMilliseconds>,
    pub subject: &'a str,
    pub token_expires_at: EnrollmentCleanupDateMilliseconds,
    pub token_rotated_at: Option<EnrollmentCleanupDateMilliseconds>,
}

/// One validated health request after the parser and nonce hasher have completed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeEnrollmentHealthInput<'a> {
    pub detector_enabled: bool,
    pub health: AuthenticatedEnrollmentHealth,
    pub installation_nonce_hash: NativeInstallationNonceHash<'a>,
}

/// Exact row changes performed for every accepted health report.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeEnrollmentHealthChanges {
    pub detector_enabled: bool,
    pub health: AuthenticatedEnrollmentHealth,
    pub health_updated_at: EnrollmentCleanupDateMilliseconds,
}

/// Exact first-acknowledgement changes that end predecessor overlap.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeEnrollmentRotationAcknowledgement {
    pub predecessor_acknowledged_at: EnrollmentCleanupDateMilliseconds,
    pub predecessor_valid_until: EnrollmentCleanupDateMilliseconds,
}

/// Fixed lifecycle rejections without enrollment or credential details.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeEnrollmentHealthAckRejection {
    EnrollmentExpired,
    EnrollmentNotFound,
    EnrollmentRevoked,
    InstallationMismatch,
    RotationNotPending,
}

impl NativeEnrollmentHealthAckRejection {
    /// Return the canonical service error literal.
    pub const fn code(self) -> &'static str {
        // map every closed rejection without including row data
        match self {
            Self::EnrollmentExpired => "enrollment_expired",
            Self::EnrollmentNotFound => "enrollment_not_found",
            Self::EnrollmentRevoked => "enrollment_revoked",
            Self::InstallationMismatch => "installation_mismatch",
            Self::RotationNotPending => "rotation_not_pending",
        }
    }

    /// Return the canonical HTTP status.
    pub const fn status(self) -> u16 {
        // preserve source status grouping for fixed lifecycle failures
        match self {
            Self::EnrollmentNotFound => 404,
            Self::EnrollmentExpired | Self::EnrollmentRevoked => 410,
            Self::InstallationMismatch | Self::RotationNotPending => 409,
        }
    }
}

/// A health callback result pending commit by the enclosing managed transaction.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PendingNativeEnrollmentHealth {
    Updated {
        changed: bool,
        server_policy_generation: NativePolicyGeneration,
    },
    Rejected(NativeEnrollmentHealthAckRejection),
}

/// An acknowledgement callback result pending commit by the enclosing transaction.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PendingNativeEnrollmentAcknowledgement {
    Acknowledged {
        changed: bool,
        server_policy_generation: NativePolicyGeneration,
    },
    Rejected(NativeEnrollmentHealthAckRejection),
}

/// Name every fallible mutation phase inside the already locked callback.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeEnrollmentHealthAckPhase {
    RevokeEnrollment,
    ObserveExpiry,
    UpdateHealth,
    AcknowledgeRotation,
    AdvancePolicyGeneration,
}

/// Keep driver and generation failures out of fixed public lifecycle errors.
#[derive(Debug, Eq, PartialEq)]
pub enum NativeEnrollmentHealthAckError<E> {
    Driver {
        phase: NativeEnrollmentHealthAckPhase,
        source: E,
    },
    InvalidPolicyGeneration,
    PolicyGenerationExhausted,
}

/// Mutate only the exact row and policy generation already locked by the caller.
pub trait LockedNativeEnrollmentHealthAckTransaction {
    type Error;

    /// Read the original bigint-backed policy generation.
    fn locked_policy_generation(&self) -> LockedNativePolicyGeneration;

    /// Apply repeat-safe revocation fields to the selected locked row.
    fn revoke_enrollment(
        &mut self,
        changes: NativeEnrollmentRevocationChanges,
    ) -> Result<(), Self::Error>;

    /// Record one first observation of inclusive credential expiry.
    fn observe_expiry(
        &mut self,
        changes: AuthenticatedEnrollmentExpiryChanges,
    ) -> Result<(), Self::Error>;

    /// Persist one accepted health report, including its observation time.
    fn update_health(&mut self, changes: NativeEnrollmentHealthChanges) -> Result<(), Self::Error>;

    /// End predecessor overlap after the first valid acknowledgement.
    fn acknowledge_rotation(
        &mut self,
        changes: NativeEnrollmentRotationAcknowledgement,
    ) -> Result<(), Self::Error>;

    /// Persist one exact next policy generation in the same transaction.
    fn advance_policy_generation(
        &mut self,
        next: NativePolicyGeneration,
    ) -> Result<(), Self::Error>;
}

/// Update one subject-owned enrollment after strict request parsing and nonce hashing.
pub fn update_locked_native_enrollment_health<T: LockedNativeEnrollmentHealthAckTransaction>(
    expected_subject: &str,
    expected_enrollment_id: NativeEnrollmentId<'_>,
    enrollment: Option<SubjectOwnedHealthAckEnrollment<'_>>,
    input: NativeEnrollmentHealthInput<'_>,
    now: EnrollmentCleanupDateMilliseconds,
    transaction: &mut T,
) -> Result<PendingNativeEnrollmentHealth, NativeEnrollmentHealthAckError<T::Error>> {
    let Some(enrollment) = bound_enrollment(expected_subject, expected_enrollment_id, enrollment)
    else {
        return Ok(PendingNativeEnrollmentHealth::Rejected(
            NativeEnrollmentHealthAckRejection::EnrollmentNotFound,
        ));
    };
    // a nonce mismatch revokes before every credential-state decision
    if enrollment.installation_nonce_hash != input.installation_nonce_hash {
        revoke_mismatched_installation(enrollment, now, transaction)?;
        advance_generation(transaction)?;
        return Ok(PendingNativeEnrollmentHealth::Rejected(
            NativeEnrollmentHealthAckRejection::InstallationMismatch,
        ));
    }
    // committed revocation precedes inclusive expiry
    if enrollment.revoked_at.is_some() {
        return Ok(PendingNativeEnrollmentHealth::Rejected(
            NativeEnrollmentHealthAckRejection::EnrollmentRevoked,
        ));
    }
    // equality is expired and its first observation advances policy generation
    if enrollment.token_expires_at <= now {
        observe_expiry_if_new(enrollment, now, transaction)?;
        return Ok(PendingNativeEnrollmentHealth::Rejected(
            NativeEnrollmentHealthAckRejection::EnrollmentExpired,
        ));
    }

    let changed =
        enrollment.detector_enabled != input.detector_enabled || enrollment.health != input.health;
    transaction
        .update_health(NativeEnrollmentHealthChanges {
            detector_enabled: input.detector_enabled,
            health: input.health,
            health_updated_at: now,
        })
        .map_err(|source| NativeEnrollmentHealthAckError::Driver {
            phase: NativeEnrollmentHealthAckPhase::UpdateHealth,
            source,
        })?;
    // changed health advances once, while identical reports retain generation
    let server_policy_generation = if changed {
        advance_generation(transaction)?
    } else {
        current_generation(transaction)?
    };
    Ok(PendingNativeEnrollmentHealth::Updated {
        changed,
        server_policy_generation,
    })
}

/// Acknowledge predecessor overlap after strict request parsing and nonce hashing.
pub fn acknowledge_locked_native_enrollment_rotation<
    T: LockedNativeEnrollmentHealthAckTransaction,
>(
    expected_subject: &str,
    expected_enrollment_id: NativeEnrollmentId<'_>,
    enrollment: Option<SubjectOwnedHealthAckEnrollment<'_>>,
    installation_nonce_hash: NativeInstallationNonceHash<'_>,
    now: EnrollmentCleanupDateMilliseconds,
    transaction: &mut T,
) -> Result<PendingNativeEnrollmentAcknowledgement, NativeEnrollmentHealthAckError<T::Error>> {
    let Some(enrollment) = bound_enrollment(expected_subject, expected_enrollment_id, enrollment)
    else {
        return Ok(PendingNativeEnrollmentAcknowledgement::Rejected(
            NativeEnrollmentHealthAckRejection::EnrollmentNotFound,
        ));
    };
    // mismatch revocation and generation advancement precede rotation-state disclosure
    if enrollment.installation_nonce_hash != installation_nonce_hash {
        revoke_mismatched_installation(enrollment, now, transaction)?;
        advance_generation(transaction)?;
        return Ok(PendingNativeEnrollmentAcknowledgement::Rejected(
            NativeEnrollmentHealthAckRejection::InstallationMismatch,
        ));
    }
    // all three persisted rotation fields are required together
    if !enrollment.predecessor_token_digest_present
        || enrollment.predecessor_valid_until.is_none()
        || enrollment.token_rotated_at.is_none()
    {
        return Ok(PendingNativeEnrollmentAcknowledgement::Rejected(
            NativeEnrollmentHealthAckRejection::RotationNotPending,
        ));
    }

    let changed = enrollment.predecessor_acknowledged_at.is_none();
    // only the first acknowledgement ends the predecessor window
    if changed {
        transaction
            .acknowledge_rotation(NativeEnrollmentRotationAcknowledgement {
                predecessor_acknowledged_at: now,
                predecessor_valid_until: now,
            })
            .map_err(|source| NativeEnrollmentHealthAckError::Driver {
                phase: NativeEnrollmentHealthAckPhase::AcknowledgeRotation,
                source,
            })?;
    }
    let server_policy_generation = current_generation(transaction)?;
    Ok(PendingNativeEnrollmentAcknowledgement::Acknowledged {
        changed,
        server_policy_generation,
    })
}

/// Retain only the exact row selected inside the expected subject transaction.
fn bound_enrollment<'a>(
    expected_subject: &str,
    expected_enrollment_id: NativeEnrollmentId<'_>,
    enrollment: Option<SubjectOwnedHealthAckEnrollment<'a>>,
) -> Option<SubjectOwnedHealthAckEnrollment<'a>> {
    let enrollment = enrollment?;
    // a driver identity mismatch is indistinguishable from a removal race
    if enrollment.subject != expected_subject
        || enrollment.enrollment_id != expected_enrollment_id.as_str()
    {
        return None;
    }
    Some(enrollment)
}

/// Revoke a mismatched installation once without examining other credential fields.
fn revoke_mismatched_installation<T: LockedNativeEnrollmentHealthAckTransaction>(
    enrollment: SubjectOwnedHealthAckEnrollment<'_>,
    now: EnrollmentCleanupDateMilliseconds,
    transaction: &mut T,
) -> Result<(), NativeEnrollmentHealthAckError<T::Error>> {
    // repeat mismatches still advance policy but do not rewrite an existing revocation
    if enrollment.revoked_at.is_none() {
        transaction
            .revoke_enrollment(NativeEnrollmentRevocationChanges {
                detector_enabled: false,
                health: NativeEnrollmentHealth::Disabled,
                health_updated_at: now,
                revoked_at: now,
            })
            .map_err(|source| NativeEnrollmentHealthAckError::Driver {
                phase: NativeEnrollmentHealthAckPhase::RevokeEnrollment,
                source,
            })?;
    }
    Ok(())
}

/// Observe inclusive expiry once while retaining the source's generation read on repeats.
fn observe_expiry_if_new<T: LockedNativeEnrollmentHealthAckTransaction>(
    enrollment: SubjectOwnedHealthAckEnrollment<'_>,
    now: EnrollmentCleanupDateMilliseconds,
    transaction: &mut T,
) -> Result<(), NativeEnrollmentHealthAckError<T::Error>> {
    // only the first expired observation mutates row state and generation
    if enrollment.expiry_observed_at.is_none() {
        transaction
            .observe_expiry(AuthenticatedEnrollmentExpiryChanges {
                detector_enabled: false,
                expiry_observed_at: now,
                health: NativeEnrollmentHealth::Disabled,
                health_updated_at: now,
            })
            .map_err(|source| NativeEnrollmentHealthAckError::Driver {
                phase: NativeEnrollmentHealthAckPhase::ObserveExpiry,
                source,
            })?;
        advance_generation(transaction)?;
    } else {
        current_generation(transaction)?;
    }
    Ok(())
}

/// Read one safe generation without mutating it.
fn current_generation<T: LockedNativeEnrollmentHealthAckTransaction>(
    transaction: &T,
) -> Result<NativePolicyGeneration, NativeEnrollmentHealthAckError<T::Error>> {
    // fail closed on a bigint value outside the JavaScript-safe range
    match transaction.locked_policy_generation() {
        LockedNativePolicyGeneration::Safe(generation) => Ok(generation),
        LockedNativePolicyGeneration::Invalid => {
            Err(NativeEnrollmentHealthAckError::InvalidPolicyGeneration)
        }
    }
}

/// Advance one safe generation after its owning row mutation.
fn advance_generation<T: LockedNativeEnrollmentHealthAckTransaction>(
    transaction: &mut T,
) -> Result<NativePolicyGeneration, NativeEnrollmentHealthAckError<T::Error>> {
    let current = current_generation(transaction)?;
    let next = current
        .get()
        .checked_add(1)
        .and_then(NativePolicyGeneration::new)
        .ok_or(NativeEnrollmentHealthAckError::PolicyGenerationExhausted)?;
    transaction
        .advance_policy_generation(next)
        .map_err(|source| NativeEnrollmentHealthAckError::Driver {
            phase: NativeEnrollmentHealthAckPhase::AdvancePolicyGeneration,
            source,
        })?;
    Ok(next)
}

#[cfg(test)]
#[path = "native_enrollment_health_ack_tests.rs"]
mod tests;
