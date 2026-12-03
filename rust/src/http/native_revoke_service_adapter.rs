//! Bind the guarded native revoke route to the transaction-owned service.

use super::{
    body_policy::native_checkin_policy::AUTOMATIC_CHECKIN_SCHEMA_VERSION,
    native_access::{
        AuthorizedNativeAccess, NativeAccessOperation,
        revoke::{NativeRevokeEffectFailure, NativeRevokeHandlerResponse},
    },
    native_candidate_response::{NativeResponseField, NativeResponseValue},
};
use crate::persistence::{
    automatic_enrollment_cleanup::EnrollmentCleanupDateMilliseconds,
    native_enrollment_revocation::{
        NativeEnrollmentRevocationDatabase, NativeEnrollmentRevocationError,
        NativeEnrollmentRevocationRejection, revoke_native_enrollment,
    },
};

/// A fixed response that can only be constructed after a committed revoke.
pub struct CommittedNativeRevokeResponse([NativeResponseField<'static>; 3]);

impl NativeRevokeHandlerResponse for CommittedNativeRevokeResponse {
    /// Borrow the exact three own fields for dispatch's existing output validation.
    fn as_response_value(&self) -> NativeResponseValue<'_> {
        NativeResponseValue::Object(&self.0)
    }
}

/// Execute a revoke on the transaction owner's executor using only verified identity.
pub fn revoke_authenticated_enrollment(
    database: &mut impl NativeEnrollmentRevocationDatabase,
    authorization: AuthorizedNativeAccess,
    now: EnrollmentCleanupDateMilliseconds,
) -> Result<CommittedNativeRevokeResponse, NativeRevokeEffectFailure> {
    // another authorized scope cannot select a revocation transaction
    if authorization.operation() != NativeAccessOperation::Revoke {
        return Err(NativeRevokeEffectFailure::Unavailable);
    }
    let context = authorization.into_context();
    let committed =
        revoke_native_enrollment(database, &context.subject, &context.enrollment_id, now)
            .map_err(classify_revoke_error)?;
    Ok(CommittedNativeRevokeResponse([
        NativeResponseField {
            key: "revoked",
            // already revoked is also a successful native self-revoke
            value: NativeResponseValue::Boolean(true),
        },
        NativeResponseField {
            key: "schemaVersion",
            value: NativeResponseValue::Number(f64::from(AUTOMATIC_CHECKIN_SCHEMA_VERSION)),
        },
        NativeResponseField {
            key: "serverPolicyGeneration",
            // the transaction result already guarantees JavaScript's safe range
            value: NativeResponseValue::Number(committed.server_policy_generation() as f64),
        },
    ]))
}

/// Map the public 400 only; missing rows and store failures stay opaque.
fn classify_revoke_error<E>(
    error: NativeEnrollmentRevocationError<E>,
) -> NativeRevokeEffectFailure {
    match error {
        NativeEnrollmentRevocationError::Rejected(
            NativeEnrollmentRevocationRejection::InvalidEnrollmentRequest,
        ) => NativeRevokeEffectFailure::MalformedPayload,
        _ => NativeRevokeEffectFailure::Unavailable,
    }
}

#[cfg(test)]
#[path = "native_revoke_service_adapter_tests.rs"]
mod tests;
