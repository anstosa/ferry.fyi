//! managed owner for authenticated native enrollment credential rotation

extern crate alloc;

use alloc::string::String;

use crate::contract::generated_native_checkin_policy::{
    AUTOMATIC_CHECKIN_NATIVE_SCOPES, AutomaticCheckinSchemaVersion,
    AutomaticEnrollmentCredentialV1, AutomaticNativeEndpointUrlsV1,
};

use super::{
    automatic_enrollment_cleanup::EnrollmentCleanupDateMilliseconds as Time,
    native_enrollment_admission::NativeEnrollmentDigest,
    native_enrollment_expiry::EnrollmentExpiryUpdate,
    native_enrollment_health_ack::NativeInstallationNonceHash,
    native_enrollment_revocation::{
        LockedNativePolicyGeneration, NativeEnrollmentId, NativeEnrollmentRevocationChanges,
        NativePolicyGeneration,
    },
    native_enrollment_rotate::{
        IssuedNativeEnrollmentDigest, LockedNativeEnrollmentRotationTransaction,
        NativeEnrollmentRotationChanges, NativeEnrollmentRotationError,
        NativeEnrollmentRotationIssuer, NativeEnrollmentRotationReadiness,
        NativeEnrollmentRotationRejection, PendingNativeEnrollmentRotation,
        ReadyNativeEnrollmentRotation, SubjectOwnedNativeEnrollmentRotation,
        prepare_native_enrollment_rotation, rotate_locked_native_enrollment_credential,
    },
    native_enrollment_token_timing::{EnrollmentCredentialTiming, EnrollmentTokenPolicy},
    native_subject_policy_transaction::{
        ManagedNativePolicyError, NativeSubjectEnrollmentIdentity, NativeSubjectPolicyDatabase,
        NativeSubjectPolicyLockError, lock_native_subject_policy, run_managed_native_policy,
    },
};

const CREDENTIAL_LENGTH: usize = 43;

/// complete locked-row projection used by the rotation transition
#[derive(Clone, Eq, PartialEq)]
pub struct NativeEnrollmentRotationRow {
    pub current_token_digest: String,
    pub enrollment_id: String,
    pub expiry_observed_at: Option<Time>,
    pub installation_nonce_hash: String,
    pub predecessor_acknowledged_at: Option<Time>,
    pub predecessor_token_digest: Option<String>,
    pub predecessor_valid_until: Option<Time>,
    pub revoked_at: Option<Time>,
    pub subject: String,
    pub token_expires_at: Time,
}

impl core::fmt::Debug for NativeEnrollmentRotationRow {
    /// redact every credential and installation identity
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter
            .debug_struct("NativeEnrollmentRotationRow")
            .field("enrollment_id", &self.enrollment_id)
            .field("expiry_observed_at", &self.expiry_observed_at)
            .field(
                "predecessor_acknowledged_at",
                &self.predecessor_acknowledged_at,
            )
            .field(
                "predecessor_token_digest_present",
                &self.predecessor_token_digest.is_some(),
            )
            .field("predecessor_valid_until", &self.predecessor_valid_until)
            .field("revoked_at", &self.revoked_at)
            .field("subject", &self.subject)
            .field("token_expires_at", &self.token_expires_at)
            .field("credential_material", &"<redacted>")
            .finish()
    }
}

impl NativeSubjectEnrollmentIdentity for NativeEnrollmentRotationRow {
    /// return the exact persisted subject
    fn subject(&self) -> &str {
        &self.subject
    }

    /// return the exact persisted enrollment identity
    fn enrollment_id(&self) -> &str {
        &self.enrollment_id
    }
}

/// add exact rotation mutations to the canonical subject-policy transaction
pub trait NativeEnrollmentRotationServiceDatabase:
    NativeSubjectPolicyDatabase<Enrollment = NativeEnrollmentRotationRow>
{
    /// revoke only the exact row held by the current subject transaction
    fn revoke_rotation_enrollment(
        &mut self,
        subject: &str,
        enrollment_id: &str,
        changes: NativeEnrollmentRevocationChanges,
    ) -> Result<(), Self::Error>;

    /// persist one digest-only rotation on the exact held row
    fn update_rotation_enrollment(
        &mut self,
        subject: &str,
        enrollment_id: &str,
        changes: NativeEnrollmentRotationChanges<'_>,
    ) -> Result<(), Self::Error>;
}

/// one canonical response bearer kept outside every persistence mutation
pub struct NativeEnrollmentRotationResponseCredential {
    bytes: [u8; CREDENTIAL_LENGTH],
}

impl NativeEnrollmentRotationResponseCredential {
    /// validate and take custody of one canonical 32-byte base64url credential
    pub fn parse(value: String) -> Option<Self> {
        let mut source = value.into_bytes();
        // reject malformed issuer output before it reaches callback custody
        if !is_canonical_base64url_32(&source) {
            source.fill(0);
            return None;
        }
        let mut bytes = [0; CREDENTIAL_LENGTH];
        bytes.copy_from_slice(&source);
        source.fill(0);
        Some(Self { bytes })
    }

    /// transfer one committed credential into its final private wire string
    fn into_string(mut self) -> String {
        let result = String::from_utf8(self.bytes.to_vec())
            .expect("validated base64url credential is ascii");
        self.bytes.fill(0);
        result
    }
}

impl core::fmt::Debug for NativeEnrollmentRotationResponseCredential {
    /// never render replayable credential bytes
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter.write_str("NativeEnrollmentRotationResponseCredential(<redacted>)")
    }
}

impl Drop for NativeEnrollmentRotationResponseCredential {
    /// clear attempt-local bytes when rollback, failed commit, or success releases custody
    fn drop(&mut self) {
        self.bytes.fill(0);
    }
}

/// one provider result with separate response and persistence custody
pub struct NativeEnrollmentRotationIssuedCredential {
    response: NativeEnrollmentRotationResponseCredential,
    digest: IssuedNativeEnrollmentDigest,
}

impl NativeEnrollmentRotationIssuedCredential {
    /// validate both exact issuer representations without logging either value
    pub fn new(bearer_token: String, current_token_digest: String) -> Option<Self> {
        Some(Self {
            response: NativeEnrollmentRotationResponseCredential::parse(bearer_token)?,
            digest: IssuedNativeEnrollmentDigest::parse(current_token_digest)?,
        })
    }
}

impl core::fmt::Debug for NativeEnrollmentRotationIssuedCredential {
    /// redact both issuer representations
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter.write_str("NativeEnrollmentRotationIssuedCredential(<redacted>)")
    }
}

/// issue one attempt-local response credential and its nonreplayable persisted identity
pub trait NativeEnrollmentRotationCredentialIssuer {
    type Error;

    /// generate one fresh pair for the current managed callback attempt
    fn issue_rotation_credential(
        &mut self,
    ) -> Result<
        NativeEnrollmentRotationIssuedCredential,
        NativeEnrollmentRotationCredentialIssueError<Self::Error>,
    >;
}

/// separate invalid credential material from an opaque issuer failure
pub enum NativeEnrollmentRotationCredentialIssueError<E> {
    ConfigurationUnavailable,
    Driver(E),
}

impl<E> core::fmt::Debug for NativeEnrollmentRotationCredentialIssueError<E> {
    /// preserve the failure class without rendering provider details
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::ConfigurationUnavailable => formatter.write_str("ConfigurationUnavailable"),
            Self::Driver(_) => formatter.write_str("Driver(<redacted>)"),
        }
    }
}

/// one result that becomes observable only after managed commit succeeds
#[derive(Debug, PartialEq)]
pub enum CommittedNativeEnrollmentRotation {
    Rotated(AutomaticEnrollmentCredentialV1),
    Rejected(NativeEnrollmentRotationRejection),
}

/// callback failures that always require rollback
pub enum NativeEnrollmentRotationServiceCallbackError<DatabaseError, IssuerError> {
    Lock(NativeSubjectPolicyLockError<DatabaseError>),
    IncoherentLockedRow,
    MissingAttemptCredential,
    Transition(NativeEnrollmentRotationError<DatabaseError, IssuerError>),
}

impl<DatabaseError: core::fmt::Debug, IssuerError> core::fmt::Debug
    for NativeEnrollmentRotationServiceCallbackError<DatabaseError, IssuerError>
{
    /// redact issuer details while retaining actionable persistence evidence
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Lock(error) => formatter.debug_tuple("Lock").field(error).finish(),
            Self::IncoherentLockedRow => formatter.write_str("IncoherentLockedRow"),
            Self::MissingAttemptCredential => formatter.write_str("MissingAttemptCredential"),
            Self::Transition(NativeEnrollmentRotationError::Issuer { phase, .. }) => formatter
                .debug_struct("TransitionIssuer")
                .field("phase", phase)
                .field("source", &"<redacted>")
                .finish(),
            Self::Transition(NativeEnrollmentRotationError::Transaction { phase, source }) => {
                formatter
                    .debug_struct("TransitionTransaction")
                    .field("phase", phase)
                    .field("source", source)
                    .finish()
            }
            Self::Transition(NativeEnrollmentRotationError::InvalidPolicyGeneration) => {
                formatter.write_str("Transition(InvalidPolicyGeneration)")
            }
            Self::Transition(NativeEnrollmentRotationError::PolicyGenerationExhausted) => {
                formatter.write_str("Transition(PolicyGenerationExhausted)")
            }
            Self::Transition(NativeEnrollmentRotationError::Timing(error)) => formatter
                .debug_tuple("TransitionTiming")
                .field(error)
                .finish(),
        }
    }
}

/// managed service failures retain attempt and cleanup evidence
pub type NativeEnrollmentRotationServiceError<DatabaseError, IssuerError> =
    ManagedNativePolicyError<
        DatabaseError,
        NativeEnrollmentRotationServiceCallbackError<DatabaseError, IssuerError>,
    >;

/// run readiness once, retry complete locked callbacks, and release a credential only after commit
#[expect(
    clippy::too_many_arguments,
    reason = "canonical rotation boundary carries exact validated request facts"
)]
pub fn rotate_managed_native_enrollment_credential<
    D: NativeEnrollmentRotationServiceDatabase,
    R: NativeEnrollmentRotationReadiness,
    I: NativeEnrollmentRotationCredentialIssuer,
>(
    database: &mut D,
    readiness: &mut R,
    issuer: &mut I,
    subject: &str,
    enrollment_id: NativeEnrollmentId<'_>,
    installation_nonce_hash: NativeInstallationNonceHash<'_>,
    now: Time,
    token_policy: EnrollmentTokenPolicy,
    urls: AutomaticNativeEndpointUrlsV1,
) -> Result<
    CommittedNativeEnrollmentRotation,
    NativeEnrollmentRotationServiceError<D::Error, I::Error>,
> {
    let ready = match prepare_native_enrollment_rotation(now, token_policy, readiness) {
        Ok(ready) => ready,
        Err(rejection) => return Ok(CommittedNativeEnrollmentRotation::Rejected(rejection)),
    };
    let attempt = run_managed_native_policy(
        database,
        |database| {
            rotation_attempt(
                database,
                issuer,
                &ready,
                subject,
                enrollment_id,
                installation_nonce_hash,
            )
        },
        callback_driver_error,
    )?;
    // only a callback value surviving commit can release response custody
    match attempt {
        AttemptNativeEnrollmentRotation::Rejected(rejection) => {
            Ok(CommittedNativeEnrollmentRotation::Rejected(rejection))
        }
        AttemptNativeEnrollmentRotation::Rotated {
            response_credential,
            server_policy_generation,
            timing,
        } => Ok(CommittedNativeEnrollmentRotation::Rotated(
            AutomaticEnrollmentCredentialV1 {
                bearer_token: response_credential.into_string(),
                enrollment_id: enrollment_id.as_str().into(),
                expires_at_ms: timing.expires_at.get() as f64,
                rotate_after_ms: timing.rotate_after.get() as f64,
                schema_version: AutomaticCheckinSchemaVersion,
                scopes: AUTOMATIC_CHECKIN_NATIVE_SCOPES.to_vec(),
                server_policy_generation: server_policy_generation.get() as f64,
                urls,
            },
        )),
    }
}

/// attempt-local callback value discarded automatically on rollback or failed commit
enum AttemptNativeEnrollmentRotation {
    Rotated {
        response_credential: NativeEnrollmentRotationResponseCredential,
        server_policy_generation: NativePolicyGeneration,
        timing: EnrollmentCredentialTiming,
    },
    Rejected(NativeEnrollmentRotationRejection),
}

/// execute one complete callback under fresh canonical locks
fn rotation_attempt<
    D: NativeEnrollmentRotationServiceDatabase,
    I: NativeEnrollmentRotationCredentialIssuer,
>(
    database: &mut D,
    issuer: &mut I,
    ready: &ReadyNativeEnrollmentRotation,
    subject: &str,
    enrollment_id: NativeEnrollmentId<'_>,
    installation_nonce_hash: NativeInstallationNonceHash<'_>,
) -> Result<
    AttemptNativeEnrollmentRotation,
    NativeEnrollmentRotationServiceCallbackError<D::Error, I::Error>,
> {
    let locked = lock_native_subject_policy(database, subject, enrollment_id.as_str())
        .map_err(NativeEnrollmentRotationServiceCallbackError::Lock)?;
    let enrollment = locked.enrollment.as_ref().map(transition_row).transpose()?;
    let mut transaction = RotationTransaction {
        database,
        subject,
        enrollment_id: enrollment_id.as_str(),
        generation: locked.generation,
    };
    let mut attempt_issuer = AttemptIssuer {
        issuer,
        response_credential: None,
    };
    let decision = match rotate_locked_native_enrollment_credential(
        ready,
        subject,
        enrollment_id,
        enrollment,
        installation_nonce_hash,
        &mut transaction,
        &mut attempt_issuer,
    ) {
        Ok(decision) => decision,
        Err(NativeEnrollmentRotationError::Issuer {
            source: NativeEnrollmentRotationCredentialIssueError::ConfigurationUnavailable,
            ..
        }) => {
            return Ok(AttemptNativeEnrollmentRotation::Rejected(
                NativeEnrollmentRotationRejection::CredentialConfigurationUnavailable,
            ));
        }
        Err(NativeEnrollmentRotationError::Issuer {
            phase,
            source: NativeEnrollmentRotationCredentialIssueError::Driver(source),
        }) => {
            return Err(NativeEnrollmentRotationServiceCallbackError::Transition(
                NativeEnrollmentRotationError::Issuer { phase, source },
            ));
        }
        Err(NativeEnrollmentRotationError::Transaction { phase, source }) => {
            return Err(NativeEnrollmentRotationServiceCallbackError::Transition(
                NativeEnrollmentRotationError::Transaction { phase, source },
            ));
        }
        Err(NativeEnrollmentRotationError::InvalidPolicyGeneration) => {
            return Err(NativeEnrollmentRotationServiceCallbackError::Transition(
                NativeEnrollmentRotationError::InvalidPolicyGeneration,
            ));
        }
        Err(NativeEnrollmentRotationError::PolicyGenerationExhausted) => {
            return Err(NativeEnrollmentRotationServiceCallbackError::Transition(
                NativeEnrollmentRotationError::PolicyGenerationExhausted,
            ));
        }
        Err(NativeEnrollmentRotationError::Timing(error)) => {
            return Err(NativeEnrollmentRotationServiceCallbackError::Transition(
                NativeEnrollmentRotationError::Timing(error),
            ));
        }
    };
    // fixed rejections remain callback success so mismatch and expiry mutations commit
    match decision {
        PendingNativeEnrollmentRotation::Rejected(rejection) => {
            Ok(AttemptNativeEnrollmentRotation::Rejected(rejection))
        }
        PendingNativeEnrollmentRotation::Rotated {
            timing,
            server_policy_generation,
        } => Ok(AttemptNativeEnrollmentRotation::Rotated {
            response_credential: attempt_issuer
                .response_credential
                .take()
                .ok_or(NativeEnrollmentRotationServiceCallbackError::MissingAttemptCredential)?,
            server_policy_generation,
            timing,
        }),
    }
}

/// parse one locked row into the pure transition without exposing its text in results
fn transition_row<DatabaseError, IssuerError>(
    row: &NativeEnrollmentRotationRow,
) -> Result<
    SubjectOwnedNativeEnrollmentRotation<'_>,
    NativeEnrollmentRotationServiceCallbackError<DatabaseError, IssuerError>,
> {
    let current_token_digest = NativeEnrollmentDigest::parse(&row.current_token_digest)
        .ok_or(NativeEnrollmentRotationServiceCallbackError::IncoherentLockedRow)?;
    let installation_nonce_hash = NativeInstallationNonceHash::parse(&row.installation_nonce_hash)
        .ok_or(NativeEnrollmentRotationServiceCallbackError::IncoherentLockedRow)?;
    Ok(SubjectOwnedNativeEnrollmentRotation {
        current_token_digest,
        enrollment_id: &row.enrollment_id,
        expiry_observed_at: row.expiry_observed_at,
        installation_nonce_hash,
        predecessor_acknowledged_at: row.predecessor_acknowledged_at,
        predecessor_token_digest_present: row.predecessor_token_digest.is_some(),
        predecessor_valid_until: row.predecessor_valid_until,
        revoked_at: row.revoked_at,
        subject: &row.subject,
        token_expires_at: row.token_expires_at,
    })
}

/// retain attempt-local response custody while lending only the digest to persistence
struct AttemptIssuer<'a, I> {
    issuer: &'a mut I,
    response_credential: Option<NativeEnrollmentRotationResponseCredential>,
}

impl<I: NativeEnrollmentRotationCredentialIssuer> NativeEnrollmentRotationIssuer
    for AttemptIssuer<'_, I>
{
    type Error = NativeEnrollmentRotationCredentialIssueError<I::Error>;

    /// issue exactly once for the current callback and separate custody immediately
    fn issue_rotation_digest(&mut self) -> Result<IssuedNativeEnrollmentDigest, Self::Error> {
        let issued = self.issuer.issue_rotation_credential()?;
        self.response_credential = Some(issued.response);
        Ok(issued.digest)
    }
}

/// carry attempt identity and generation into pure transition effects
struct RotationTransaction<'a, D> {
    database: &'a mut D,
    subject: &'a str,
    enrollment_id: &'a str,
    generation: LockedNativePolicyGeneration,
}

impl<D: NativeEnrollmentRotationServiceDatabase> LockedNativeEnrollmentRotationTransaction
    for RotationTransaction<'_, D>
{
    type Error = D::Error;

    /// return this attempt's locked generation
    fn locked_policy_generation(&self) -> LockedNativePolicyGeneration {
        self.generation
    }

    /// revoke only the exact subject-owned row held by this attempt
    fn revoke_enrollment(
        &mut self,
        changes: NativeEnrollmentRevocationChanges,
    ) -> Result<(), Self::Error> {
        self.database
            .revoke_rotation_enrollment(self.subject, self.enrollment_id, changes)
    }

    /// convert the shared expiry change into the canonical policy port
    fn observe_expiry(
        &mut self,
        changes: super::authenticated_enrollment_account::AuthenticatedEnrollmentExpiryChanges,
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

    /// update only the exact subject-owned row held by this attempt
    fn update_rotation(
        &mut self,
        changes: NativeEnrollmentRotationChanges<'_>,
    ) -> Result<(), Self::Error> {
        self.database
            .update_rotation_enrollment(self.subject, self.enrollment_id, changes)
    }

    /// advance and retain one generation inside this attempt
    fn advance_policy_generation(
        &mut self,
        next: NativePolicyGeneration,
    ) -> Result<(), Self::Error> {
        self.database.advance_generation(next)?;
        self.generation = LockedNativePolicyGeneration::Safe(next);
        Ok(())
    }
}

/// expose only proven database rollback errors to the managed retry owner
fn callback_driver_error<DatabaseError, IssuerError>(
    error: &NativeEnrollmentRotationServiceCallbackError<DatabaseError, IssuerError>,
) -> Option<&DatabaseError> {
    match error {
        NativeEnrollmentRotationServiceCallbackError::Lock(NativeSubjectPolicyLockError(
            _,
            source,
        )) => Some(source),
        NativeEnrollmentRotationServiceCallbackError::Transition(
            NativeEnrollmentRotationError::Transaction { source, .. },
        ) => Some(source),
        _ => None,
    }
}

/// validate canonical unpadded base64url encoding for exactly 32 bytes
fn is_canonical_base64url_32(value: &[u8]) -> bool {
    // the last character carries only four meaningful bits for a 32-byte value
    value.len() == CREDENTIAL_LENGTH
        && value
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        && base64url_value(value[CREDENTIAL_LENGTH - 1]).is_some_and(|last| last & 0b11 == 0)
}

/// decode one base64url alphabet byte for trailing-bit validation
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
#[path = "native_enrollment_rotate_service_tests.rs"]
pub(crate) mod tests;
