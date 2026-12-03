//! Authorize and validate the exact native self-revoke response before emission.

use std::future::Future;

use super::super::{
    body_policy::native_checkin_policy::{
        AUTOMATIC_CHECKIN_SCHEMA_VERSION, AutomaticCheckinOutcome,
    },
    native_candidate_response::NativeResponseValue,
    native_ingress_gate::{NativeBodyFreeEndpoint, NativeBodyFreePermit},
};
use super::{
    AuthorizedNativeAccess, Draft8Headers, IpPartition, NativeAccessCode, NativeAccessEffects,
    NativeAccessOperation, NativeAccessRefusal, authorize_native_body_free, safe_generation,
};

/// Preserve only the source's distinguished handler error classes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeRevokeEffectFailure {
    Unavailable,
    MalformedPayload,
    PayloadTooLarge,
}

/// Borrow the raw service result only inside this exact output validator.
pub trait NativeRevokeHandlerResponse {
    /// Expose a decoded own-field view without returning raw service bytes.
    fn as_response_value(&self) -> NativeResponseValue<'_>;
}

/// The single committed self-revoke effect remains owned by the storage adapter.
pub trait NativeRevokeEffects: NativeAccessEffects {
    type Output: NativeRevokeHandlerResponse;

    /// Apply the authorized context only, never a caller-provided enrollment ID.
    fn revoke(
        &mut self,
        authorization: AuthorizedNativeAccess,
    ) -> impl Future<Output = Result<Self::Output, NativeRevokeEffectFailure>> + Send;
}

/// Canonical successful payload tied to one validated service generation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeRevokeSuccess {
    pub schema_version: u32,
    pub server_policy_generation: u64,
}

impl NativeRevokeSuccess {
    /// A successful response always explicitly carries the true revoke literal.
    pub const fn revoked(self) -> bool {
        true
    }

    /// Exact successful HTTP status after validating all three fields.
    pub const fn status(self) -> u16 {
        200
    }
}

/// Keep the reached draft-8 headers through any later handler outcome.
pub struct NativeRevokeDispatch {
    result: Result<NativeRevokeSuccess, NativeAccessRefusal>,
    rate_headers: [Option<Draft8Headers>; 4],
}

impl NativeRevokeDispatch {
    /// Consume one sealed dispatch report into its validated result and reached limits.
    pub fn into_parts(
        self,
    ) -> (
        Result<NativeRevokeSuccess, NativeAccessRefusal>,
        [Option<Draft8Headers>; 4],
    ) {
        (self.result, self.rate_headers)
    }

    /// Construct an isolated report fixture without opening production construction.
    #[cfg(test)]
    pub(crate) fn test_report(
        result: Result<NativeRevokeSuccess, NativeAccessRefusal>,
        rate_headers: [Option<Draft8Headers>; 4],
    ) -> Self {
        Self {
            result,
            rate_headers,
        }
    }
}

/// An unrelated guard cannot create a revoke report or consume a limiter slot.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WrongNativeRevokeEndpoint;

/// Consume one scope-bound guard permit before performing a self-revoke.
pub async fn dispatch_native_revoke<E: NativeRevokeEffects>(
    permit: NativeBodyFreePermit,
    ip: IpPartition,
    authorization: Option<&str>,
    effects: &mut E,
) -> Result<NativeRevokeDispatch, WrongNativeRevokeEndpoint> {
    // a config or status guard grants no revoke or limiter effects here
    if permit.endpoint() != NativeBodyFreeEndpoint::Revoke {
        return Err(WrongNativeRevokeEndpoint);
    }
    let access = authorize_native_body_free(permit, ip, authorization, effects).await;
    let result = match access.decision {
        Err(refusal) => Err(refusal),
        Ok(context) => {
            debug_assert_eq!(context.operation(), NativeAccessOperation::Revoke);
            let generation = context.generation();
            match effects.revoke(context).await {
                // malformed returned data is an explicit 503, not an error-handler failure
                Ok(raw) => {
                    parse_revoke_result(raw.as_response_value()).ok_or(NativeAccessRefusal {
                        status: 503,
                        code: NativeAccessCode::NativeInternalError,
                        server_policy_generation: Some(generation),
                        bearer_challenge: false,
                    })
                }
                Err(reason) => Err(handler_failure(reason, generation)),
            }
        }
    };
    Ok(NativeRevokeDispatch {
        result,
        rate_headers: access.rate_headers,
    })
}

/// Verify the exact response key count, schema literal, and committed policy generation.
fn parse_revoke_result(raw: NativeResponseValue<'_>) -> Option<NativeRevokeSuccess> {
    let NativeResponseValue::Object(fields) = raw else {
        return None;
    };
    if fields.len() != 3 {
        return None;
    }
    let mut revoked = false;
    let mut schema = false;
    let mut generation = None;
    // a decoded own-property object contains each of the exact required keys only once
    for field in fields {
        match (field.key, field.value) {
            ("revoked", NativeResponseValue::Boolean(true)) if !revoked => revoked = true,
            ("schemaVersion", NativeResponseValue::Number(value))
                if !schema && value == f64::from(AUTOMATIC_CHECKIN_SCHEMA_VERSION) =>
            {
                schema = true
            }
            ("serverPolicyGeneration", NativeResponseValue::Number(value))
                if generation.is_none() =>
            {
                // JavaScript preserves negative zero internally but JSON represents it as zero
                generation = Some(safe_generation(Some(value))?);
            }
            _ => return None,
        }
    }
    if !revoked || !schema {
        return None;
    }
    Some(NativeRevokeSuccess {
        schema_version: AUTOMATIC_CHECKIN_SCHEMA_VERSION,
        server_policy_generation: generation?,
    })
}

/// Map only the known handler error classes without exposing store diagnostics.
fn handler_failure(reason: NativeRevokeEffectFailure, auth_generation: u64) -> NativeAccessRefusal {
    let (status, code, server_policy_generation) = match reason {
        NativeRevokeEffectFailure::Unavailable => (
            500,
            NativeAccessCode::NativeInternalError,
            Some(auth_generation),
        ),
        NativeRevokeEffectFailure::MalformedPayload => (
            400,
            NativeAccessCode::NativeOutcome(AutomaticCheckinOutcome::MalformedPayload),
            None,
        ),
        NativeRevokeEffectFailure::PayloadTooLarge => (
            413,
            NativeAccessCode::NativeOutcome(AutomaticCheckinOutcome::PayloadTooLarge),
            None,
        ),
    };
    NativeAccessRefusal {
        status,
        code,
        server_policy_generation,
        bearer_challenge: false,
    }
}
