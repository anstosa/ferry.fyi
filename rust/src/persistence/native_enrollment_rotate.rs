//! pure authenticated enrollment credential rotation with abstract issuance and persistence.

extern crate alloc;

use alloc::string::String;

use super::{
    authenticated_enrollment_account::AuthenticatedEnrollmentExpiryChanges,
    automatic_enrollment_cleanup::EnrollmentCleanupDateMilliseconds,
    native_enrollment_admission::NativeEnrollmentDigest,
    native_enrollment_health_ack::NativeInstallationNonceHash,
    native_enrollment_revocation::{
        LockedNativePolicyGeneration, NativeEnrollmentHealth, NativeEnrollmentId,
        NativeEnrollmentRevocationChanges, NativePolicyGeneration,
    },
    native_enrollment_token_timing::{
        EnrollmentCredentialTiming, EnrollmentTokenPolicy, EnrollmentTokenTimingError,
    },
};

/// one subject-owned row already selected under the canonical policy locks.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct SubjectOwnedNativeEnrollmentRotation<'a> {
    pub current_token_digest: NativeEnrollmentDigest<'a>,
    pub enrollment_id: &'a str,
    pub expiry_observed_at: Option<EnrollmentCleanupDateMilliseconds>,
    pub installation_nonce_hash: NativeInstallationNonceHash<'a>,
    pub predecessor_acknowledged_at: Option<EnrollmentCleanupDateMilliseconds>,
    pub predecessor_token_digest_present: bool,
    pub predecessor_valid_until: Option<EnrollmentCleanupDateMilliseconds>,
    pub revoked_at: Option<EnrollmentCleanupDateMilliseconds>,
    pub subject: &'a str,
    pub token_expires_at: EnrollmentCleanupDateMilliseconds,
}

impl core::fmt::Debug for SubjectOwnedNativeEnrollmentRotation<'_> {
    /// redact every persisted credential and installation identity.
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter
            .debug_struct("SubjectOwnedNativeEnrollmentRotation")
            .field("enrollment_id", &self.enrollment_id)
            .field("expiry_observed_at", &self.expiry_observed_at)
            .field(
                "predecessor_acknowledged_at",
                &self.predecessor_acknowledged_at,
            )
            .field(
                "predecessor_token_digest_present",
                &self.predecessor_token_digest_present,
            )
            .field("predecessor_valid_until", &self.predecessor_valid_until)
            .field("revoked_at", &self.revoked_at)
            .field("subject", &self.subject)
            .field("token_expires_at", &self.token_expires_at)
            .field("credential_material", &"<redacted>")
            .finish()
    }
}

/// one newly issued digest that contains no bearer credential bytes.
#[derive(Clone, Eq, PartialEq)]
pub struct IssuedNativeEnrollmentDigest(String);

impl IssuedNativeEnrollmentDigest {
    /// admit only the existing lowercase 32-byte digest representation.
    pub fn parse(value: String) -> Option<Self> {
        NativeEnrollmentDigest::parse(&value)?;
        Some(Self(value))
    }

    /// borrow the digest for an inert persistence adapter.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// transfer the digest without copying it or exposing a bearer token.
    pub fn into_string(self) -> String {
        self.0
    }
}

impl core::fmt::Debug for IssuedNativeEnrollmentDigest {
    /// never render a persisted credential identity in diagnostics.
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter.write_str("IssuedNativeEnrollmentDigest(<redacted>)")
    }
}

/// exact row changes for an accepted credential rotation.
#[derive(Eq, PartialEq)]
pub struct NativeEnrollmentRotationChanges<'a> {
    pub current_token_digest: IssuedNativeEnrollmentDigest,
    pub expiry_observed_at: Option<EnrollmentCleanupDateMilliseconds>,
    pub predecessor_acknowledged_at: Option<EnrollmentCleanupDateMilliseconds>,
    pub predecessor_token_digest: NativeEnrollmentDigest<'a>,
    pub predecessor_valid_until: EnrollmentCleanupDateMilliseconds,
    pub token_expires_at: EnrollmentCleanupDateMilliseconds,
    pub token_issued_at: EnrollmentCleanupDateMilliseconds,
    pub token_rotated_at: EnrollmentCleanupDateMilliseconds,
}

impl core::fmt::Debug for NativeEnrollmentRotationChanges<'_> {
    /// redact current and predecessor credential identities from diagnostics
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter
            .debug_struct("NativeEnrollmentRotationChanges")
            .field("expiry_observed_at", &self.expiry_observed_at)
            .field(
                "predecessor_acknowledged_at",
                &self.predecessor_acknowledged_at,
            )
            .field("predecessor_valid_until", &self.predecessor_valid_until)
            .field("token_expires_at", &self.token_expires_at)
            .field("token_issued_at", &self.token_issued_at)
            .field("token_rotated_at", &self.token_rotated_at)
            .field("credential_material", &"<redacted>")
            .finish()
    }
}

/// fixed, detail-free lifecycle rejections.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeEnrollmentRotationRejection {
    CredentialConfigurationUnavailable,
    EnrollmentExpired,
    EnrollmentNotFound,
    EnrollmentRevoked,
    InstallationMismatch,
    RotationInProgress,
    RotationNotDue,
}

impl NativeEnrollmentRotationRejection {
    /// return the canonical service error literal.
    pub const fn code(self) -> &'static str {
        // map every closed rejection without credential or row details.
        match self {
            Self::CredentialConfigurationUnavailable => "credential_configuration_unavailable",
            Self::EnrollmentExpired => "enrollment_expired",
            Self::EnrollmentNotFound => "enrollment_not_found",
            Self::EnrollmentRevoked => "enrollment_revoked",
            Self::InstallationMismatch => "installation_mismatch",
            Self::RotationInProgress => "rotation_in_progress",
            Self::RotationNotDue => "rotation_not_due",
        }
    }

    /// return the canonical HTTP status.
    pub const fn status(self) -> u16 {
        // preserve the canonical status grouping.
        match self {
            Self::CredentialConfigurationUnavailable => 503,
            Self::EnrollmentNotFound => 404,
            Self::EnrollmentExpired | Self::EnrollmentRevoked => 410,
            Self::InstallationMismatch | Self::RotationInProgress | Self::RotationNotDue => 409,
        }
    }
}

/// a readiness witness that cannot be constructed without the configured preflight.
pub struct ReadyNativeEnrollmentRotation {
    now: EnrollmentCleanupDateMilliseconds,
    token_policy: EnrollmentTokenPolicy,
}

/// validate durable configuration before a caller opens the enrollment transaction.
pub trait NativeEnrollmentRotationReadiness {
    type Error;

    /// check the current durable terminal configuration without exposing its failure.
    fn ensure_rotation_ready(
        &mut self,
        now: EnrollmentCleanupDateMilliseconds,
    ) -> Result<(), Self::Error>;
}

/// normalize every readiness failure to the canonical fixed service rejection.
pub fn prepare_native_enrollment_rotation<R: NativeEnrollmentRotationReadiness>(
    now: EnrollmentCleanupDateMilliseconds,
    token_policy: EnrollmentTokenPolicy,
    readiness: &mut R,
) -> Result<ReadyNativeEnrollmentRotation, NativeEnrollmentRotationRejection> {
    readiness
        .ensure_rotation_ready(now)
        .map_err(|_| NativeEnrollmentRotationRejection::CredentialConfigurationUnavailable)?;
    Ok(ReadyNativeEnrollmentRotation { now, token_policy })
}

/// produce only a digest after all locked state has admitted rotation.
pub trait NativeEnrollmentRotationIssuer {
    type Error;

    /// issue one credential through an external approved source and retain only its digest here.
    fn issue_rotation_digest(&mut self) -> Result<IssuedNativeEnrollmentDigest, Self::Error>;
}

/// mutate only the exact row and generation already locked by the caller.
pub trait LockedNativeEnrollmentRotationTransaction {
    type Error;

    /// read the original bigint-backed policy generation.
    fn locked_policy_generation(&self) -> LockedNativePolicyGeneration;

    /// apply repeat-safe revocation fields to the selected row.
    fn revoke_enrollment(
        &mut self,
        changes: NativeEnrollmentRevocationChanges,
    ) -> Result<(), Self::Error>;

    /// record one first observation of inclusive credential expiry.
    fn observe_expiry(
        &mut self,
        changes: AuthenticatedEnrollmentExpiryChanges,
    ) -> Result<(), Self::Error>;

    /// persist the admitted rotation without changing policy generation.
    fn update_rotation(
        &mut self,
        changes: NativeEnrollmentRotationChanges<'_>,
    ) -> Result<(), Self::Error>;

    /// persist one exact next policy generation for mismatch or expiry handling.
    fn advance_policy_generation(
        &mut self,
        next: NativePolicyGeneration,
    ) -> Result<(), Self::Error>;
}

/// name every fallible operation after readiness and policy locking.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeEnrollmentRotationPhase {
    RevokeEnrollment,
    ObserveExpiry,
    IssueCredential,
    UpdateRotation,
    AdvancePolicyGeneration,
}

/// retain internal failures without converting them to public row details.
#[derive(Debug, Eq, PartialEq)]
pub enum NativeEnrollmentRotationError<TransactionError, IssuerError> {
    Transaction {
        phase: NativeEnrollmentRotationPhase,
        source: TransactionError,
    },
    Issuer {
        phase: NativeEnrollmentRotationPhase,
        source: IssuerError,
    },
    InvalidPolicyGeneration,
    PolicyGenerationExhausted,
    Timing(EnrollmentTokenTimingError),
}

/// a locked callback result that remains pending until the transaction commits.
#[derive(Debug, Eq, PartialEq)]
pub enum PendingNativeEnrollmentRotation {
    Rotated {
        timing: EnrollmentCredentialTiming,
        server_policy_generation: NativePolicyGeneration,
    },
    Rejected(NativeEnrollmentRotationRejection),
}

/// rotate one ready, subject-owned enrollment without receiving raw credential bytes.
pub fn rotate_locked_native_enrollment_credential<
    T: LockedNativeEnrollmentRotationTransaction,
    I: NativeEnrollmentRotationIssuer,
>(
    ready: &ReadyNativeEnrollmentRotation,
    expected_subject: &str,
    expected_enrollment_id: NativeEnrollmentId<'_>,
    enrollment: Option<SubjectOwnedNativeEnrollmentRotation<'_>>,
    installation_nonce_hash: NativeInstallationNonceHash<'_>,
    transaction: &mut T,
    issuer: &mut I,
) -> Result<PendingNativeEnrollmentRotation, NativeEnrollmentRotationError<T::Error, I::Error>> {
    let Some(enrollment) = bound_enrollment(expected_subject, expected_enrollment_id, enrollment)
    else {
        return Ok(PendingNativeEnrollmentRotation::Rejected(
            NativeEnrollmentRotationRejection::EnrollmentNotFound,
        ));
    };
    // a nonce mismatch revokes before every credential-state decision.
    if enrollment.installation_nonce_hash != installation_nonce_hash {
        revoke_mismatched_installation(enrollment, ready.now, transaction)?;
        advance_generation(transaction)?;
        return Ok(PendingNativeEnrollmentRotation::Rejected(
            NativeEnrollmentRotationRejection::InstallationMismatch,
        ));
    }
    // committed revocation precedes inclusive expiry.
    if enrollment.revoked_at.is_some() {
        return Ok(PendingNativeEnrollmentRotation::Rejected(
            NativeEnrollmentRotationRejection::EnrollmentRevoked,
        ));
    }
    // equality is expired and its first observation advances policy generation.
    if enrollment.token_expires_at <= ready.now {
        observe_expiry_if_new(enrollment, ready.now, transaction)?;
        return Ok(PendingNativeEnrollmentRotation::Rejected(
            NativeEnrollmentRotationRejection::EnrollmentExpired,
        ));
    }
    let predecessor_still_active = enrollment.predecessor_token_digest_present
        && enrollment.predecessor_acknowledged_at.is_none()
        && enrollment
            .predecessor_valid_until
            .is_some_and(|valid_until| valid_until > ready.now);
    // preserve an unacknowledged predecessor only while its overlap remains active.
    if predecessor_still_active {
        return Ok(PendingNativeEnrollmentRotation::Rejected(
            NativeEnrollmentRotationRejection::RotationInProgress,
        ));
    }
    // reject active credentials before the inclusive rotate-before window opens.
    if !ready
        .token_policy
        .should_rotate(false, enrollment.token_expires_at, ready.now)
    {
        return Ok(PendingNativeEnrollmentRotation::Rejected(
            NativeEnrollmentRotationRejection::RotationNotDue,
        ));
    }

    let issued_digest =
        issuer
            .issue_rotation_digest()
            .map_err(|source| NativeEnrollmentRotationError::Issuer {
                phase: NativeEnrollmentRotationPhase::IssueCredential,
                source,
            })?;
    let timing = ready
        .token_policy
        .issue_timing(ready.now)
        .map_err(NativeEnrollmentRotationError::Timing)?;
    let predecessor_valid_until = ready
        .token_policy
        .predecessor_valid_until(enrollment.token_expires_at, timing)
        .map_err(NativeEnrollmentRotationError::Timing)?;
    transaction
        .update_rotation(NativeEnrollmentRotationChanges {
            current_token_digest: issued_digest,
            expiry_observed_at: None,
            predecessor_acknowledged_at: None,
            predecessor_token_digest: enrollment.current_token_digest,
            predecessor_valid_until,
            token_expires_at: timing.expires_at,
            token_issued_at: ready.now,
            token_rotated_at: ready.now,
        })
        .map_err(|source| NativeEnrollmentRotationError::Transaction {
            phase: NativeEnrollmentRotationPhase::UpdateRotation,
            source,
        })?;
    // accepted rotation retains the locked generation without incrementing it.
    let server_policy_generation = current_generation(transaction)?;
    Ok(PendingNativeEnrollmentRotation::Rotated {
        timing,
        server_policy_generation,
    })
}

/// retain only the exact row selected inside the expected subject transaction.
fn bound_enrollment<'a>(
    expected_subject: &str,
    expected_enrollment_id: NativeEnrollmentId<'_>,
    enrollment: Option<SubjectOwnedNativeEnrollmentRotation<'a>>,
) -> Option<SubjectOwnedNativeEnrollmentRotation<'a>> {
    let enrollment = enrollment?;
    // treat a driver identity mismatch as the same removal race as a missing row.
    if enrollment.subject != expected_subject
        || enrollment.enrollment_id != expected_enrollment_id.as_str()
    {
        return None;
    }
    Some(enrollment)
}

/// revoke one mismatched installation without rewriting a prior revocation.
fn revoke_mismatched_installation<T: LockedNativeEnrollmentRotationTransaction, IssuerError>(
    enrollment: SubjectOwnedNativeEnrollmentRotation<'_>,
    now: EnrollmentCleanupDateMilliseconds,
    transaction: &mut T,
) -> Result<(), NativeEnrollmentRotationError<T::Error, IssuerError>> {
    // repeated mismatches still advance generation but do not rewrite revocation fields.
    if enrollment.revoked_at.is_none() {
        transaction
            .revoke_enrollment(NativeEnrollmentRevocationChanges {
                detector_enabled: false,
                health: NativeEnrollmentHealth::Disabled,
                health_updated_at: now,
                revoked_at: now,
            })
            .map_err(|source| NativeEnrollmentRotationError::Transaction {
                phase: NativeEnrollmentRotationPhase::RevokeEnrollment,
                source,
            })?;
    }
    Ok(())
}

/// observe inclusive expiry once while retaining generation on repeated observation.
fn observe_expiry_if_new<T: LockedNativeEnrollmentRotationTransaction, IssuerError>(
    enrollment: SubjectOwnedNativeEnrollmentRotation<'_>,
    now: EnrollmentCleanupDateMilliseconds,
    transaction: &mut T,
) -> Result<(), NativeEnrollmentRotationError<T::Error, IssuerError>> {
    // only the first observation changes row state and policy generation.
    if enrollment.expiry_observed_at.is_none() {
        transaction
            .observe_expiry(AuthenticatedEnrollmentExpiryChanges {
                detector_enabled: false,
                expiry_observed_at: now,
                health: NativeEnrollmentHealth::Disabled,
                health_updated_at: now,
            })
            .map_err(|source| NativeEnrollmentRotationError::Transaction {
                phase: NativeEnrollmentRotationPhase::ObserveExpiry,
                source,
            })?;
        advance_generation(transaction)?;
    } else {
        current_generation(transaction)?;
    }
    Ok(())
}

/// read one valid generation without changing it.
fn current_generation<T: LockedNativeEnrollmentRotationTransaction, IssuerError>(
    transaction: &T,
) -> Result<NativePolicyGeneration, NativeEnrollmentRotationError<T::Error, IssuerError>> {
    // fail closed on a persisted bigint outside JavaScript's safe range.
    match transaction.locked_policy_generation() {
        LockedNativePolicyGeneration::Safe(generation) => Ok(generation),
        LockedNativePolicyGeneration::Invalid => {
            Err(NativeEnrollmentRotationError::InvalidPolicyGeneration)
        }
    }
}

/// advance exactly one valid policy generation.
fn advance_generation<T: LockedNativeEnrollmentRotationTransaction, IssuerError>(
    transaction: &mut T,
) -> Result<NativePolicyGeneration, NativeEnrollmentRotationError<T::Error, IssuerError>> {
    let current = current_generation(transaction)?;
    let next = current
        .get()
        .checked_add(1)
        .and_then(NativePolicyGeneration::new)
        .ok_or(NativeEnrollmentRotationError::PolicyGenerationExhausted)?;
    transaction
        .advance_policy_generation(next)
        .map_err(|source| NativeEnrollmentRotationError::Transaction {
            phase: NativeEnrollmentRotationPhase::AdvancePolicyGeneration,
            source,
        })?;
    Ok(next)
}

#[cfg(test)]
#[path = "native_enrollment_rotate_tests.rs"]
mod tests;
