//! Pure locked-enrollment credential admission without transaction or bearer ownership.

extern crate alloc;

use alloc::string::String;

use crate::native_checkin_policy::AutomaticCheckinNativeScope;

use super::{
    automatic_enrollment_cleanup::EnrollmentCleanupDateMilliseconds,
    native_enrollment_revocation::{LockedNativePolicyGeneration, NativePolicyGeneration},
};

/// Carry one presented lowercase SHA-256/HMAC digest without exposing credential bytes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeEnrollmentDigest<'a>(&'a str);

impl<'a> NativeEnrollmentDigest<'a> {
    /// Admit only the exact 32-byte lowercase hexadecimal digest representation.
    pub fn parse(value: &'a str) -> Option<Self> {
        // cryptographic adapters produce exactly 64 lowercase hexadecimal bytes
        if value.len() != 64
            || !value
                .bytes()
                .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
        {
            return None;
        }
        Some(Self(value))
    }

    /// Borrow the opaque digest only for locked-row equality.
    pub const fn as_str(self) -> &'a str {
        self.0
    }
}

/// Own one validated rotation-stable limiter digest after successful scope admission.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NativeEnrollmentLimiterDigest(String);

impl NativeEnrollmentLimiterDigest {
    /// Admit an owned exact lowercase SHA-256/HMAC digest from the cryptographic adapter.
    pub fn parse(value: String) -> Option<Self> {
        // reject a malformed adapter result before it reaches limiter custody
        NativeEnrollmentDigest::parse(&value)?;
        Some(Self(value))
    }

    /// Borrow the nonreversible limiter identity.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Transfer the validated identifier without allocating another string.
    pub fn into_string(self) -> String {
        self.0
    }
}

/// Derive the nonreversible limiter identity only after credential and scope admission.
pub trait NativeEnrollmentLimiterDigestPort {
    type Error;

    /// Derive the exact rotation-stable identity without receiving a raw bearer.
    fn derive_enrollment_limiter_digest(
        &mut self,
        enrollment_id: &str,
    ) -> Result<NativeEnrollmentLimiterDigest, Self::Error>;
}

/// Preserve the only two enrolled native platforms.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeEnrollmentPlatform {
    Android,
    Ios,
}

impl NativeEnrollmentPlatform {
    /// Return the exact shared contract platform literal.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Android => "android",
            Self::Ios => "ios",
        }
    }
}

/// Borrow only locked fields read by credential admission.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LockedNativeEnrollmentAdmission<'a> {
    pub enrollment_id: &'a str,
    pub subject: &'a str,
    pub platform: NativeEnrollmentPlatform,
    pub scopes: &'a [AutomaticCheckinNativeScope],
    pub current_token_digest: &'a str,
    pub predecessor_token_digest: Option<&'a str>,
    pub predecessor_acknowledged_at: Option<EnrollmentCleanupDateMilliseconds>,
    pub predecessor_valid_until: Option<EnrollmentCleanupDateMilliseconds>,
    pub token_expires_at: EnrollmentCleanupDateMilliseconds,
    pub revoked_at: Option<EnrollmentCleanupDateMilliseconds>,
}

/// Name fixed detail-free locked credential denials.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeEnrollmentAdmissionOutcome {
    AuthenticationFailed,
    EnrollmentExpired,
    EnrollmentRevoked,
}

impl NativeEnrollmentAdmissionOutcome {
    /// Return the exact service outcome literal.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AuthenticationFailed => "authentication_failed",
            Self::EnrollmentExpired => "enrollment_expired",
            Self::EnrollmentRevoked => "enrollment_revoked",
        }
    }
}

/// Return a fixed denial with its already-validated locked policy generation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeEnrollmentAdmissionDenial {
    pub outcome: NativeEnrollmentAdmissionOutcome,
    pub server_policy_generation: NativePolicyGeneration,
}

/// Own the exact authenticated application identity without a raw bearer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdmittedNativeEnrollment<'a> {
    pub enrollment_id: &'a str,
    pub enrollment_limiter_digest: NativeEnrollmentLimiterDigest,
    pub platform: NativeEnrollmentPlatform,
    pub scopes: &'a [AutomaticCheckinNativeScope],
    pub server_policy_generation: NativePolicyGeneration,
    pub subject: &'a str,
}

/// Command the transaction owner to run exact expiry observation before any generation read.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeEnrollmentExpiryObservation<'a> {
    pub enrollment_id: &'a str,
    pub expected_token_expires_at: EnrollmentCleanupDateMilliseconds,
    pub observed_at: EnrollmentCleanupDateMilliseconds,
}

/// Distinguish persisted policy corruption from cryptographic adapter failure.
#[derive(Debug, Eq, PartialEq)]
pub enum NativeEnrollmentAdmissionError<E> {
    InvalidServerPolicyGeneration,
    LimiterDigest(E),
}

/// Pure locked-row result before any database mutation or wire projection.
#[derive(Debug, Eq, PartialEq)]
pub enum NativeEnrollmentAdmission<'a> {
    Authenticated(AdmittedNativeEnrollment<'a>),
    Denied(NativeEnrollmentAdmissionDenial),
    ObserveExpiry(NativeEnrollmentExpiryObservation<'a>),
}

/// Decide one locked enrollment after unique digest discovery and policy locking.
pub fn decide_locked_native_enrollment_admission<'a, P: NativeEnrollmentLimiterDigestPort>(
    enrollment: Option<&'a LockedNativeEnrollmentAdmission<'a>>,
    presented_digest: NativeEnrollmentDigest<'_>,
    required_scope: AutomaticCheckinNativeScope,
    now: EnrollmentCleanupDateMilliseconds,
    server_policy_generation: LockedNativePolicyGeneration,
    limiter_digest: &mut P,
) -> Result<NativeEnrollmentAdmission<'a>, NativeEnrollmentAdmissionError<P::Error>> {
    // removal races disclose only the already-locked generation
    let Some(enrollment) = enrollment else {
        return Ok(denied(
            NativeEnrollmentAdmissionOutcome::AuthenticationFailed,
            normalize_generation(server_policy_generation)?,
        ));
    };
    // committed revocation precedes every current or predecessor digest check
    if enrollment.revoked_at.is_some() {
        return Ok(denied(
            NativeEnrollmentAdmissionOutcome::EnrollmentRevoked,
            normalize_generation(server_policy_generation)?,
        ));
    }

    let presented = presented_digest.as_str();
    let current_match = enrollment.current_token_digest == presented;
    let predecessor_match = enrollment.predecessor_token_digest == Some(presented);
    // current expiry wins even when corrupted rotation state also matches predecessor
    if current_match && enrollment.token_expires_at <= now {
        return Ok(NativeEnrollmentAdmission::ObserveExpiry(
            NativeEnrollmentExpiryObservation {
                enrollment_id: enrollment.enrollment_id,
                expected_token_expires_at: enrollment.token_expires_at,
                observed_at: now,
            },
        ));
    }

    let predecessor_active = predecessor_match
        && enrollment.predecessor_acknowledged_at.is_none()
        && enrollment
            .predecessor_valid_until
            .is_some_and(|valid_until| valid_until > now);
    // an inactive known predecessor is expired while a changed digest remains anonymous
    if !current_match && !predecessor_active {
        let outcome = match predecessor_match {
            true => NativeEnrollmentAdmissionOutcome::EnrollmentExpired,
            false => NativeEnrollmentAdmissionOutcome::AuthenticationFailed,
        };
        return Ok(denied(
            outcome,
            normalize_generation(server_policy_generation)?,
        ));
    }
    // exact least-privilege scope admission follows credential activity
    if !enrollment.scopes.contains(&required_scope) {
        return Ok(denied(
            NativeEnrollmentAdmissionOutcome::AuthenticationFailed,
            normalize_generation(server_policy_generation)?,
        ));
    }

    let enrollment_limiter_digest = limiter_digest
        .derive_enrollment_limiter_digest(enrollment.enrollment_id)
        .map_err(NativeEnrollmentAdmissionError::LimiterDigest)?;
    // the source derives the limiter identity before reading the successful generation
    let generation = normalize_generation(server_policy_generation)?;
    Ok(NativeEnrollmentAdmission::Authenticated(
        AdmittedNativeEnrollment {
            enrollment_id: enrollment.enrollment_id,
            enrollment_limiter_digest,
            platform: enrollment.platform,
            scopes: enrollment.scopes,
            server_policy_generation: generation,
            subject: enrollment.subject,
        },
    ))
}

/// Normalize generation only on branches where the source reads the locked policy value.
fn normalize_generation<E>(
    value: LockedNativePolicyGeneration,
) -> Result<NativePolicyGeneration, NativeEnrollmentAdmissionError<E>> {
    // retain the shared safe-or-invalid database classification
    match value {
        LockedNativePolicyGeneration::Safe(generation) => Ok(generation),
        LockedNativePolicyGeneration::Invalid => {
            Err(NativeEnrollmentAdmissionError::InvalidServerPolicyGeneration)
        }
    }
}

/// Construct one fixed denial without duplicating generation custody.
const fn denied(
    outcome: NativeEnrollmentAdmissionOutcome,
    server_policy_generation: NativePolicyGeneration,
) -> NativeEnrollmentAdmission<'static> {
    NativeEnrollmentAdmission::Denied(NativeEnrollmentAdmissionDenial {
        outcome,
        server_policy_generation,
    })
}

#[cfg(test)]
#[path = "native_enrollment_admission_tests.rs"]
mod tests;
