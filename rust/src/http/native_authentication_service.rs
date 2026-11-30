//! Route scoped bearer verification through the exact bounded digest-discovery branches.

use std::future::Future;

use super::{
    body_policy::native_checkin_policy::AutomaticCheckinNativeScope,
    native_access::{
        NativeAuthenticationContext, NativeAuthenticationResult, NativeCredentialDenial,
        NativePlatform, valid_opaque_native_token,
    },
};
use crate::persistence::{
    automatic_enrollment_cleanup::EnrollmentCleanupDateMilliseconds,
    native_enrollment_admission::{
        NativeEnrollmentAdmissionOutcome, NativeEnrollmentDigest,
        NativeEnrollmentLimiterDigestPort, NativeEnrollmentPlatform,
    },
    native_enrollment_conflict::{
        NativeEnrollmentConflictDatabase, NativeEnrollmentConflictError,
        retire_native_enrollment_conflicts,
    },
    native_enrollment_revocation::NativePolicyGeneration,
    native_subject_policy_transaction::NativeSubjectPolicyDatabase,
    native_unique_enrollment_authentication::{
        UniqueNativeAuthenticationOutcome, UniqueNativeEnrollmentRow,
        verify_unique_native_enrollment,
    },
};

// share the same projected identity between unique discovery and conflict retirement
pub use crate::persistence::native_enrollment_conflict::DiscoveredNativeEnrollmentConflict as DiscoveredNativeEnrollment;

/// The existing discovery reads no more than two current-or-predecessor matches.
pub const NATIVE_CREDENTIAL_MATCH_LIMIT: u8 = 2;

/// Store only the dedicated HMAC-SHA256 result, never a replayable credential.
pub struct NativeCredentialDigest([u8; 32]);

impl NativeCredentialDigest {
    /// Retain a digest produced by the approved cryptographic adapter.
    pub const fn from_hmac(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// Borrow digest bytes for one bound storage lookup or locked recheck.
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// Match the current persistence format using one fixed stack buffer.
    fn lower_hex(&self) -> [u8; 64] {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut output = [0; 64];
        // each byte has exactly two lowercase ASCII digits
        for (byte, pair) in self.0.iter().zip(output.chunks_exact_mut(2)) {
            pair[0] = HEX[(byte >> 4) as usize];
            pair[1] = HEX[(byte & 15) as usize];
        }
        output
    }
}

/// Represent the bounded digest lookup without retaining unneeded private row data.
pub enum NativeCredentialMatch {
    None,
    Unique(DiscoveredNativeEnrollment),
    Conflict([DiscoveredNativeEnrollment; 2]),
}

/// Keep external cryptography, policy locks and transaction ownership in adapters.
pub trait NativeAuthenticationServiceEffects {
    type Error;

    /// Resolve runtime configuration once and compute the digest with its configured pepper.
    fn prepare_digest(
        &mut self,
        bearer: &str,
    ) -> Result<(NativeCredentialDigest, EnrollmentCleanupDateMilliseconds), Self::Error>;

    /// Query the current or predecessor digest using one parameter and the fixed cap.
    fn discover_digest(
        &mut self,
        digest: &NativeCredentialDigest,
        limit: u8,
    ) -> impl Future<Output = Result<NativeCredentialMatch, Self::Error>> + Send;

    /// Recheck exactly the discovered identity under policy locks before returning.
    fn verify_unique_match(
        &mut self,
        matched: DiscoveredNativeEnrollment,
        digest: &NativeCredentialDigest,
        required_scope: AutomaticCheckinNativeScope,
        now: EnrollmentCleanupDateMilliseconds,
    ) -> impl Future<Output = Result<NativeAuthenticationResult, Self::Error>> + Send;

    /// Retire ambiguous identities atomically and return only the committed generation.
    fn retire_conflicting_matches(
        &mut self,
        matches: [DiscoveredNativeEnrollment; 2],
        now: EnrollmentCleanupDateMilliseconds,
    ) -> impl Future<Output = Result<NativePolicyGeneration, Self::Error>> + Send;
}

/// Authenticate only the locked unique match or deny after exact conflict retirement.
pub async fn authenticate_native_enrollment(
    bearer: &str,
    required_scope: AutomaticCheckinNativeScope,
    effects: &mut impl NativeAuthenticationServiceEffects,
) -> NativeAuthenticationResult {
    // malformed credentials reach neither runtime configuration nor lookup
    if !valid_opaque_native_token(bearer) {
        return authentication_failed(None);
    }
    let Ok((digest, now)) = effects.prepare_digest(bearer) else {
        return NativeAuthenticationResult::Unavailable;
    };
    match effects
        .discover_digest(&digest, NATIVE_CREDENTIAL_MATCH_LIMIT)
        .await
    {
        Ok(NativeCredentialMatch::None) => authentication_failed(None),
        Ok(NativeCredentialMatch::Conflict(matches)) => {
            match effects.retire_conflicting_matches(matches, now).await {
                Ok(committed_generation) => authentication_failed(Some(committed_generation)),
                Err(_) => NativeAuthenticationResult::Unavailable,
            }
        }
        Ok(NativeCredentialMatch::Unique(matched)) => effects
            .verify_unique_match(matched, &digest, required_scope, now)
            .await
            .unwrap_or(NativeAuthenticationResult::Unavailable),
        Err(_) => NativeAuthenticationResult::Unavailable,
    }
}

/// Unknown or ambiguous credentials receive the same fixed public denial.
fn authentication_failed(generation: Option<NativePolicyGeneration>) -> NativeAuthenticationResult {
    NativeAuthenticationResult::Denied {
        reason: NativeCredentialDenial::AuthenticationFailed,
        server_policy_generation: generation.map(|value| value.get() as f64),
    }
}

/// Run the unique-match service on its database executor and release only committed facts.
pub fn verify_unique_native_service_match(
    database: &mut impl NativeSubjectPolicyDatabase<Enrollment = UniqueNativeEnrollmentRow>,
    limiter_digest: &mut impl NativeEnrollmentLimiterDigestPort,
    matched: DiscoveredNativeEnrollment,
    digest: &NativeCredentialDigest,
    required_scope: AutomaticCheckinNativeScope,
    now: EnrollmentCleanupDateMilliseconds,
) -> NativeAuthenticationResult {
    let hex = digest.lower_hex();
    let hex = std::str::from_utf8(&hex).expect("lookup digest uses only ASCII hex digits");
    let digest =
        NativeEnrollmentDigest::parse(hex).expect("lookup digest uses 64 lowercase digits");
    let result = verify_unique_native_enrollment(
        database,
        limiter_digest,
        &matched.subject,
        &matched.enrollment_id,
        digest,
        required_scope,
        now,
    );
    // database and crypto errors remain opaque and must not reach a handler
    let Ok(committed) = result else {
        return NativeAuthenticationResult::Unavailable;
    };
    match committed.into_outcome() {
        UniqueNativeAuthenticationOutcome::Authenticated {
            enrollment_id,
            subject,
            scopes,
            platform,
            limiter_digest,
            generation,
        } => NativeAuthenticationResult::Authenticated(NativeAuthenticationContext {
            enrollment_id,
            subject,
            scopes,
            platform: Some(match platform {
                NativeEnrollmentPlatform::Android => NativePlatform::Android,
                NativeEnrollmentPlatform::Ios => NativePlatform::Ios,
            }),
            limiter_digest: limiter_digest.into_string(),
            server_policy_generation: Some(generation.get() as f64),
        }),
        UniqueNativeAuthenticationOutcome::Denied(denial) => NativeAuthenticationResult::Denied {
            reason: match denial.outcome {
                NativeEnrollmentAdmissionOutcome::AuthenticationFailed => {
                    NativeCredentialDenial::AuthenticationFailed
                }
                NativeEnrollmentAdmissionOutcome::EnrollmentExpired => {
                    NativeCredentialDenial::Expired
                }
                NativeEnrollmentAdmissionOutcome::EnrollmentRevoked => {
                    NativeCredentialDenial::Revoked
                }
            },
            server_policy_generation: Some(denial.server_policy_generation.get() as f64),
        },
    }
}

/// Retire both discovered identities on a database executor before reporting a denial.
pub fn retire_conflicting_native_service_matches<D: NativeEnrollmentConflictDatabase>(
    database: &mut D,
    matches: [DiscoveredNativeEnrollment; 2],
    now: EnrollmentCleanupDateMilliseconds,
) -> Result<NativePolicyGeneration, NativeEnrollmentConflictError<D::Error>> {
    retire_native_enrollment_conflicts(database, &matches, now)
        .map(|committed| committed.policy_generation())
}

#[cfg(test)]
#[path = "native_authentication_service_tests.rs"]
mod tests;
