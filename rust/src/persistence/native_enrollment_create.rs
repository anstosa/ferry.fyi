//! Source-only state machine for one authenticated automatic enrollment creation.

use crate::contract::generated_native_checkin_policy::{
    AUTOMATIC_CHECKIN_CAPABILITY_VERSION, AUTOMATIC_CHECKIN_NATIVE_SCOPES,
    AutomaticCheckinNativeScope, AutomaticEnrollmentDeviceV1Health,
};

use super::{
    automatic_enrollment_cleanup::EnrollmentCleanupDateMilliseconds,
    native_enrollment_admission::{NativeEnrollmentDigest, NativeEnrollmentPlatform},
    native_enrollment_revocation::{
        LockedNativePolicyGeneration, NativeEnrollmentHealth, NativeEnrollmentId,
        NativeEnrollmentRevocationChanges, NativePolicyGeneration,
    },
    native_enrollment_token_timing::{
        EnrollmentCredentialTiming, EnrollmentTokenPolicy, EnrollmentTokenTimingError,
    },
};

const MINIMUM_ANDROID_SDK: u16 = 29;

/// Keep an installation SHA-256 binding distinct from bearer-token HMAC identities.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NativeEnrollmentCreateNonceHash(String);

impl NativeEnrollmentCreateNonceHash {
    /// Admit only the existing lowercase 32-byte digest representation.
    pub fn parse(value: String) -> Option<Self> {
        NativeEnrollmentDigest::parse(&value)?;
        Some(Self(value))
    }

    /// Borrow the nonreversible installation binding for persistence.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Strict parser output after hashing the canonical installation nonce.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NativeEnrollmentCreateInput {
    pub android_sdk_int: Option<u16>,
    pub installation_nonce_hash: NativeEnrollmentCreateNonceHash,
    pub platform: NativeEnrollmentPlatform,
    replaces_enrollment_id: Option<String>,
    pub token_policy: EnrollmentTokenPolicy,
}

impl NativeEnrollmentCreateInput {
    /// Retain an optional replacement only when it is one canonical enrollment UUID.
    pub fn new(
        platform: NativeEnrollmentPlatform,
        android_sdk_int: Option<u16>,
        installation_nonce_hash: NativeEnrollmentCreateNonceHash,
        replaces_enrollment_id: Option<String>,
        token_policy: EnrollmentTokenPolicy,
    ) -> Option<Self> {
        // reject malformed replacement identity before any service effect
        if replaces_enrollment_id
            .as_deref()
            .is_some_and(|value| NativeEnrollmentId::parse(value).is_none())
        {
            return None;
        }
        Some(Self {
            android_sdk_int,
            installation_nonce_hash,
            platform,
            replaces_enrollment_id,
            token_policy,
        })
    }

    /// Lend the exact optional identity selected by the authenticated request.
    pub fn replaces_enrollment_id(&self) -> Option<&str> {
        self.replaces_enrollment_id.as_deref()
    }
}

/// One feature flag and the authenticated subject's exact allowlist membership.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeEnrollmentCreateFlag {
    pub allowlisted: bool,
    pub enabled: bool,
    pub kill_switch: bool,
}

impl NativeEnrollmentCreateFlag {
    /// Preserve kill-before-global-before-allowlist precedence.
    const fn effective(self) -> bool {
        !self.kill_switch && (self.enabled || self.allowlisted)
    }
}

/// Profile facts needed by creation after the create-profile lock option.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeEnrollmentCreateProfile {
    pub opted_out: bool,
}

/// One existing row from the authenticated subject's ordered enrollment lock.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LockedNativeEnrollmentCreateRow {
    enrollment_id: String,
    installation_nonce_hash: NativeEnrollmentCreateNonceHash,
    pub revoked_at: Option<EnrollmentCleanupDateMilliseconds>,
    subject: String,
}

impl LockedNativeEnrollmentCreateRow {
    /// Construct only a canonical enrollment identity with one validated binding.
    pub fn new(
        enrollment_id: String,
        installation_nonce_hash: NativeEnrollmentCreateNonceHash,
        revoked_at: Option<EnrollmentCleanupDateMilliseconds>,
        subject: String,
    ) -> Option<Self> {
        NativeEnrollmentId::parse(&enrollment_id)?;
        Some(Self {
            enrollment_id,
            installation_nonce_hash,
            revoked_at,
            subject,
        })
    }

    /// Borrow the exact locked identity for a repeat-safe update.
    pub fn enrollment_id(&self) -> &str {
        &self.enrollment_id
    }
}

/// All creation facts obtained after the readiness check and subject policy locks.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LockedNativeEnrollmentCreatePolicy {
    pub automatic: NativeEnrollmentCreateFlag,
    pub enrollments: Vec<LockedNativeEnrollmentCreateRow>,
    pub generation: LockedNativePolicyGeneration,
    pub parent: NativeEnrollmentCreateFlag,
    pub profile: Option<NativeEnrollmentCreateProfile>,
}

/// A provider-issued bearer and its nonreplayable persistence identity.
#[derive(Eq, PartialEq)]
pub struct IssuedNativeEnrollmentCredential {
    bearer_token: String,
    current_token_digest: String,
}

impl IssuedNativeEnrollmentCredential {
    /// Accept only a canonical 32-byte base64url bearer and lowercase digest.
    pub fn new(bearer_token: String, current_token_digest: String) -> Option<Self> {
        // refuse malformed provider output before persistence
        if !is_canonical_base64url_32(&bearer_token)
            || NativeEnrollmentDigest::parse(&current_token_digest).is_none()
        {
            return None;
        }
        Some(Self {
            bearer_token,
            current_token_digest,
        })
    }

    /// Borrow the one-time bearer only for the final private response.
    pub fn bearer_token(&self) -> &str {
        &self.bearer_token
    }

    /// Borrow only the HMAC identity for persistence.
    fn current_token_digest(&self) -> &str {
        &self.current_token_digest
    }
}

impl core::fmt::Debug for IssuedNativeEnrollmentCredential {
    /// Never expose either credential representation in diagnostics.
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter.write_str("IssuedNativeEnrollmentCredential(<redacted>)")
    }
}

/// Exact privacy-minimal row passed to the persistence adapter.
pub struct NativeEnrollmentCreateRecord<'request> {
    pub capability_version: u32,
    pub current_token_digest: &'request str,
    pub detector_enabled: bool,
    pub expiry_observed_at: Option<EnrollmentCleanupDateMilliseconds>,
    pub health: AutomaticEnrollmentDeviceV1Health,
    pub health_updated_at: EnrollmentCleanupDateMilliseconds,
    pub installation_nonce_hash: &'request str,
    pub platform: NativeEnrollmentPlatform,
    pub predecessor_acknowledged_at: Option<EnrollmentCleanupDateMilliseconds>,
    pub predecessor_token_digest: Option<&'request str>,
    pub predecessor_valid_until: Option<EnrollmentCleanupDateMilliseconds>,
    pub revoked_at: Option<EnrollmentCleanupDateMilliseconds>,
    pub scopes: &'static [AutomaticCheckinNativeScope; 4],
    pub subject: &'request str,
    pub token_expires_at: EnrollmentCleanupDateMilliseconds,
    pub token_issued_at: EnrollmentCleanupDateMilliseconds,
    pub token_rotated_at: Option<EnrollmentCleanupDateMilliseconds>,
}

/// Fixed lifecycle failures without policy, credential, or driver details.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeEnrollmentCreateRejection {
    AutomaticPolicyDisabled,
    CredentialConfigurationUnavailable,
    EnrollmentNotFound,
    InvalidEnrollmentRequest,
    UnsupportedOs,
}

impl NativeEnrollmentCreateRejection {
    /// Return the canonical service error literal.
    pub const fn code(self) -> &'static str {
        match self {
            Self::AutomaticPolicyDisabled => "automatic_policy_disabled",
            Self::CredentialConfigurationUnavailable => "credential_configuration_unavailable",
            Self::EnrollmentNotFound => "enrollment_not_found",
            Self::InvalidEnrollmentRequest => "invalid_enrollment_request",
            Self::UnsupportedOs => "unsupported_os",
        }
    }

    /// Return the canonical HTTP status.
    pub const fn status(self) -> u16 {
        match self {
            Self::InvalidEnrollmentRequest => 400,
            Self::AutomaticPolicyDisabled => 403,
            Self::EnrollmentNotFound => 404,
            Self::CredentialConfigurationUnavailable => 503,
            Self::UnsupportedOs => 422,
        }
    }
}

/// Name each external phase after strict parsing.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeEnrollmentCreatePhase {
    RevokeEnrollment,
    IssueCredential,
    CreateEnrollment,
    AdvancePolicyGeneration,
}

/// Distinguish fixed service failures from rollback-requiring internal failures.
#[derive(Debug, Eq, PartialEq)]
pub enum NativeEnrollmentCreateError<E> {
    Rejected(NativeEnrollmentCreateRejection),
    Driver {
        phase: NativeEnrollmentCreatePhase,
        source: E,
    },
    IncoherentSubjectLock,
    InvalidCreatedEnrollmentId,
    InvalidPolicyGeneration,
    PolicyGenerationExhausted,
}

/// Normalize invalid entropy or HMAC output separately from a driver failure.
#[derive(Debug, Eq, PartialEq)]
pub enum NativeEnrollmentCredentialIssueError<E> {
    ConfigurationUnavailable,
    Driver(E),
}

/// Readiness effect that must complete before a managed transaction is opened.
pub trait NativeEnrollmentCreateReadiness {
    type Error;

    /// Verify durable terminal configuration without opening policy or issuing entropy.
    fn ensure_config_ready(
        &mut self,
        now: EnrollmentCleanupDateMilliseconds,
    ) -> Result<(), Self::Error>;
}

/// Unforgeable output of platform validation and durable readiness.
#[derive(Debug, Eq, PartialEq)]
pub struct PreparedNativeEnrollmentCreate {
    input: NativeEnrollmentCreateInput,
    now: EnrollmentCleanupDateMilliseconds,
}

/// Validate platform support and durable configuration before transaction ownership.
pub fn prepare_native_enrollment_create<R: NativeEnrollmentCreateReadiness>(
    readiness: &mut R,
    input: NativeEnrollmentCreateInput,
    now: EnrollmentCleanupDateMilliseconds,
) -> Result<PreparedNativeEnrollmentCreate, NativeEnrollmentCreateRejection> {
    validate_platform(input.platform, input.android_sdk_int)?;
    // erase readiness details while retaining the canonical fixed failure
    if readiness.ensure_config_ready(now).is_err() {
        return Err(NativeEnrollmentCreateRejection::CredentialConfigurationUnavailable);
    }
    Ok(PreparedNativeEnrollmentCreate { input, now })
}

/// Effects available only inside one managed, already-locked transaction callback.
pub trait LockedNativeEnrollmentCreateTransaction {
    type Error;

    /// Apply the existing repeat-safe revocation fields to one locked row.
    fn revoke_enrollment(
        &mut self,
        enrollment_id: &str,
        changes: NativeEnrollmentRevocationChanges,
    ) -> Result<(), Self::Error>;

    /// Issue one 32-byte credential only after policy and replacement checks.
    fn issue_credential(
        &mut self,
    ) -> Result<IssuedNativeEnrollmentCredential, NativeEnrollmentCredentialIssueError<Self::Error>>;

    /// Insert one row without receiving the one-time bearer token.
    fn create_enrollment(
        &mut self,
        record: NativeEnrollmentCreateRecord<'_>,
    ) -> Result<String, Self::Error>;

    /// Persist one exact next generation inside the same transaction.
    fn advance_policy_generation(
        &mut self,
        next: NativePolicyGeneration,
    ) -> Result<(), Self::Error>;
}

/// A successful callback result that must not be published before transaction commit.
#[derive(Eq, PartialEq)]
pub struct PendingNativeEnrollmentCreate {
    credential: IssuedNativeEnrollmentCredential,
    enrollment_id: String,
    server_policy_generation: NativePolicyGeneration,
    timing: EnrollmentCredentialTiming,
}

impl PendingNativeEnrollmentCreate {
    /// Transfer credential custody only after the managed transaction returns committed.
    pub(super) const fn into_committed(self) -> CommittedNativeEnrollmentCreate {
        CommittedNativeEnrollmentCreate(self)
    }
}

impl core::fmt::Debug for PendingNativeEnrollmentCreate {
    /// Keep one-time credential material out of diagnostics.
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter
            .debug_struct("PendingNativeEnrollmentCreate")
            .field("credential", &"<redacted>")
            .field("enrollment_id", &self.enrollment_id)
            .field("server_policy_generation", &self.server_policy_generation)
            .field("timing", &self.timing)
            .finish()
    }
}

/// A committed result is the only public surface that exposes the one-time bearer.
#[derive(Eq, PartialEq)]
pub struct CommittedNativeEnrollmentCreate(PendingNativeEnrollmentCreate);

impl CommittedNativeEnrollmentCreate {
    /// Borrow the one-time credential for the private response after commit.
    pub fn bearer_token(&self) -> &str {
        self.0.credential.bearer_token()
    }

    /// Borrow the newly committed opaque enrollment identity.
    pub fn enrollment_id(&self) -> &str {
        &self.0.enrollment_id
    }

    /// Return the exact credential expiry.
    pub const fn expires_at(&self) -> EnrollmentCleanupDateMilliseconds {
        self.0.timing.expires_at
    }

    /// Return the exact recommended rotation time.
    pub const fn rotate_after(&self) -> EnrollmentCleanupDateMilliseconds {
        self.0.timing.rotate_after
    }

    /// Return the policy generation advanced with this creation.
    pub const fn server_policy_generation(&self) -> u64 {
        self.0.server_policy_generation.get()
    }

    /// Return the closed canonical credential scopes.
    pub const fn scopes(&self) -> &'static [AutomaticCheckinNativeScope; 4] {
        &AUTOMATIC_CHECKIN_NATIVE_SCOPES
    }
}

impl core::fmt::Debug for CommittedNativeEnrollmentCreate {
    /// Keep one-time credential material out of committed diagnostics.
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter
            .debug_tuple("CommittedNativeEnrollmentCreate")
            .field(&self.0)
            .finish()
    }
}

/// Execute only the locked callback in replacement, issue, insert, generation order.
pub fn create_locked_native_enrollment<T: LockedNativeEnrollmentCreateTransaction>(
    transaction: &mut T,
    subject: &str,
    prepared: &PreparedNativeEnrollmentCreate,
    policy: LockedNativeEnrollmentCreatePolicy,
) -> Result<PendingNativeEnrollmentCreate, NativeEnrollmentCreateError<T::Error>> {
    let input = &prepared.input;
    let now = prepared.now;
    // refuse incoherent adapter output instead of mutating another subject
    if policy.enrollments.iter().any(|row| row.subject != subject) {
        return Err(NativeEnrollmentCreateError::IncoherentSubjectLock);
    }
    // require both feature boundaries and a participating profile
    if !policy.parent.effective()
        || !policy.automatic.effective()
        || policy.profile.is_none_or(|profile| profile.opted_out)
    {
        return Err(NativeEnrollmentCreateError::Rejected(
            NativeEnrollmentCreateRejection::AutomaticPolicyDisabled,
        ));
    }
    // an explicit replacement must select one row in the locked subject set
    if input.replaces_enrollment_id().is_some_and(|replacement| {
        !policy
            .enrollments
            .iter()
            .any(|row| row.enrollment_id == replacement)
    }) {
        return Err(NativeEnrollmentCreateError::Rejected(
            NativeEnrollmentCreateRejection::EnrollmentNotFound,
        ));
    }
    // revoke every replayed nonce and explicit replacement once before issuance
    for enrollment in &policy.enrollments {
        let matching_nonce = enrollment.installation_nonce_hash == input.installation_nonce_hash;
        let matching_replacement = input
            .replaces_enrollment_id()
            .is_some_and(|replacement| replacement == enrollment.enrollment_id);
        // preserve repeat-safe revocation without rewriting retired rows
        if (matching_nonce || matching_replacement) && enrollment.revoked_at.is_none() {
            transaction
                .revoke_enrollment(
                    &enrollment.enrollment_id,
                    NativeEnrollmentRevocationChanges {
                        detector_enabled: false,
                        health: NativeEnrollmentHealth::Disabled,
                        health_updated_at: now,
                        revoked_at: now,
                    },
                )
                .map_err(|source| NativeEnrollmentCreateError::Driver {
                    phase: NativeEnrollmentCreatePhase::RevokeEnrollment,
                    source,
                })?;
        }
    }
    let credential = transaction
        .issue_credential()
        .map_err(|error| match error {
            NativeEnrollmentCredentialIssueError::ConfigurationUnavailable => {
                NativeEnrollmentCreateError::Rejected(
                    NativeEnrollmentCreateRejection::CredentialConfigurationUnavailable,
                )
            }
            NativeEnrollmentCredentialIssueError::Driver(source) => {
                NativeEnrollmentCreateError::Driver {
                    phase: NativeEnrollmentCreatePhase::IssueCredential,
                    source,
                }
            }
        })?;
    // derive dates after issuance at the same callback point as the canonical service
    let timing = input.token_policy.issue_timing(now).map_err(|error| {
        debug_assert!(matches!(error, EnrollmentTokenTimingError::DateOutOfRange));
        NativeEnrollmentCreateError::Rejected(
            NativeEnrollmentCreateRejection::CredentialConfigurationUnavailable,
        )
    })?;
    let enrollment_id = transaction
        .create_enrollment(NativeEnrollmentCreateRecord {
            capability_version: AUTOMATIC_CHECKIN_CAPABILITY_VERSION,
            current_token_digest: credential.current_token_digest(),
            detector_enabled: false,
            expiry_observed_at: None,
            health: AutomaticEnrollmentDeviceV1Health::Pending,
            health_updated_at: now,
            installation_nonce_hash: input.installation_nonce_hash.as_str(),
            platform: input.platform,
            predecessor_acknowledged_at: None,
            predecessor_token_digest: None,
            predecessor_valid_until: None,
            revoked_at: None,
            scopes: &AUTOMATIC_CHECKIN_NATIVE_SCOPES,
            subject,
            token_expires_at: timing.expires_at,
            token_issued_at: timing.issued_at,
            token_rotated_at: None,
        })
        .map_err(|source| NativeEnrollmentCreateError::Driver {
            phase: NativeEnrollmentCreatePhase::CreateEnrollment,
            source,
        })?;
    // reject a malformed database-created identity before advancing generation
    if NativeEnrollmentId::parse(&enrollment_id).is_none() {
        return Err(NativeEnrollmentCreateError::InvalidCreatedEnrollmentId);
    }
    let current = match policy.generation {
        LockedNativePolicyGeneration::Safe(generation) => generation,
        LockedNativePolicyGeneration::Invalid => {
            return Err(NativeEnrollmentCreateError::InvalidPolicyGeneration);
        }
    };
    let next = current
        .get()
        .checked_add(1)
        .and_then(NativePolicyGeneration::new)
        .ok_or(NativeEnrollmentCreateError::PolicyGenerationExhausted)?;
    transaction
        .advance_policy_generation(next)
        .map_err(|source| NativeEnrollmentCreateError::Driver {
            phase: NativeEnrollmentCreatePhase::AdvancePolicyGeneration,
            source,
        })?;
    Ok(PendingNativeEnrollmentCreate {
        credential,
        enrollment_id,
        server_policy_generation: next,
        timing,
    })
}

/// Enforce parser invariants and the production Android API floor before readiness.
fn validate_platform(
    platform: NativeEnrollmentPlatform,
    android_sdk_int: Option<u16>,
) -> Result<(), NativeEnrollmentCreateRejection> {
    match (platform, android_sdk_int) {
        (NativeEnrollmentPlatform::Android, Some(value)) if value < MINIMUM_ANDROID_SDK => {
            Err(NativeEnrollmentCreateRejection::UnsupportedOs)
        }
        (NativeEnrollmentPlatform::Android, Some(_)) | (NativeEnrollmentPlatform::Ios, None) => {
            Ok(())
        }
        _ => Err(NativeEnrollmentCreateRejection::InvalidEnrollmentRequest),
    }
}

/// Validate canonical unpadded base64url encoding for exactly 32 bytes.
fn is_canonical_base64url_32(value: &str) -> bool {
    let bytes = value.as_bytes();
    // the last character carries only four meaningful bits for a 32-byte value
    bytes.len() == 43
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        && base64url_value(bytes[42]).is_some_and(|last| last & 0b11 == 0)
}

/// Decode one base64url alphabet byte for trailing-bit validation.
fn base64url_value(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'-' => Some(62),
        b'_' => Some(63),
        _ => None,
    }
}

#[cfg(test)]
#[path = "native_enrollment_create_tests.rs"]
mod tests;
