//! Exact native limiter and scoped authentication order after router admission.

use std::future::Future;

use super::{
    body_policy::native_checkin_policy::{AutomaticCheckinNativeScope, AutomaticCheckinOutcome},
    native_ingress_gate::{NativeBodyFreeEndpoint, NativeBodyFreePermit},
    rate_limit::{Draft8Headers, IpPartition, LimitHit, NativeLimit, draft8_headers},
};

#[path = "native_candidate_dispatch.rs"]
pub mod candidate;
#[path = "native_config_dispatch.rs"]
pub mod config;
#[path = "native_revoke_dispatch.rs"]
pub mod revoke;
#[path = "native_status_dispatch.rs"]
pub mod status;

const MAX_SAFE_GENERATION: u64 = (1 << 53) - 1;

/// An exact route operation owns a generated native credential scope.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeAccessOperation {
    Config,
    Status,
    Candidate,
    Revoke,
}

impl NativeAccessOperation {
    /// Return the exact scope passed by the current controller.
    pub const fn required_scope(self) -> AutomaticCheckinNativeScope {
        match self {
            Self::Config => AutomaticCheckinNativeScope::ConfigRead,
            Self::Status => AutomaticCheckinNativeScope::StatusRead,
            Self::Candidate => AutomaticCheckinNativeScope::CandidatesWrite,
            Self::Revoke => AutomaticCheckinNativeScope::EnrollmentRevoke,
        }
    }
}

/// Parsed adapter result; an invalid platform cannot become authenticated context.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativePlatform {
    Android,
    Ios,
}

/// Credentials stay in the verifier; this is only its subject-scoped result.
pub struct NativeAuthenticationContext {
    pub enrollment_id: String,
    pub limiter_digest: String,
    pub platform: Option<NativePlatform>,
    pub scopes: Vec<AutomaticCheckinNativeScope>,
    pub server_policy_generation: Option<f64>,
    pub subject: String,
}

/// Only the original three service denials cross this adapter.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeCredentialDenial {
    AuthenticationFailed,
    Expired,
    Revoked,
}

impl NativeCredentialDenial {
    /// Convert a verifier denial into its generated public outcome.
    const fn outcome(self) -> AutomaticCheckinOutcome {
        match self {
            Self::AuthenticationFailed => AutomaticCheckinOutcome::AuthenticationFailed,
            Self::Expired => AutomaticCheckinOutcome::EnrollmentExpired,
            Self::Revoked => AutomaticCheckinOutcome::EnrollmentRevoked,
        }
    }
}

/// Port result from the durable credential verifier, never a bearer echo.
pub enum NativeAuthenticationResult {
    Authenticated(NativeAuthenticationContext),
    Denied {
        reason: NativeCredentialDenial,
        server_policy_generation: Option<f64>,
    },
    Unavailable,
}

/// A trusted network partition or a verified enrollment limiter digest.
pub enum NativeRateKey<'a> {
    Ip(IpPartition),
    Enrollment(&'a str),
}

/// Return only data already needed by the existing draft-8 wire projection.
pub struct NativeRateObservation {
    pub hit: LimitHit,
    pub now_ms: u64,
    pub effective_window_ms: u64,
    pub key_digest_prefix: [u8; 6],
}

/// Adapters own limiter state, cryptography and database effects.
pub trait NativeAccessEffects {
    /// Consume exactly one slot for the selected stage and trusted key.
    fn take_slot(&mut self, stage: NativeLimit, key: NativeRateKey<'_>) -> NativeRateObservation;

    /// Verify opaque credentials for only the selected native scope.
    fn authenticate(
        &mut self,
        scope: AutomaticCheckinNativeScope,
        token: &str,
    ) -> impl Future<Output = NativeAuthenticationResult> + Send;
}

/// Fixed public denial code, separate from any hidden credential data.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeAccessCode {
    Candidate(AutomaticCheckinOutcome),
    NativeOutcome(AutomaticCheckinOutcome),
    NativeInternalError,
}

/// Preserve generation, envelope and the specific missing-bearer challenge.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeAccessRefusal {
    pub status: u16,
    pub code: NativeAccessCode,
    pub server_policy_generation: Option<u64>,
    pub bearer_challenge: bool,
}

/// Bound successful auth context cannot be constructed by a route handler.
pub struct AuthorizedNativeAccess {
    operation: NativeAccessOperation,
    context: NativeAuthenticationContext,
    generation: u64,
}

impl AuthorizedNativeAccess {
    /// Return the exact handler selection and verified policy generation.
    pub const fn operation(&self) -> NativeAccessOperation {
        self.operation
    }

    /// Return the safe nonnegative policy generation read by this authorization.
    pub const fn generation(&self) -> u64 {
        self.generation
    }

    /// Transfer the verified context to the selected handler.
    pub fn into_context(self) -> NativeAuthenticationContext {
        self.context
    }
}

/// Every actually reached limiter contributes one draft-8 header in source order.
pub struct NativeAccessResult {
    pub rate_headers: [Option<Draft8Headers>; 4],
    pub decision: Result<AuthorizedNativeAccess, NativeAccessRefusal>,
}

/// Authorize a body-free route only after its router issued the exact permit.
pub async fn authorize_native_body_free(
    permit: NativeBodyFreePermit,
    ip: IpPartition,
    authorization: Option<&str>,
    effects: &mut impl NativeAccessEffects,
) -> NativeAccessResult {
    let operation = match permit.endpoint() {
        NativeBodyFreeEndpoint::Config => NativeAccessOperation::Config,
        NativeBodyFreeEndpoint::Status => NativeAccessOperation::Status,
        NativeBodyFreeEndpoint::Revoke => NativeAccessOperation::Revoke,
    };
    authorize_access(operation, ip, authorization, effects).await
}

/// Perform IP, verifier and enrollment stages in order for one admitted operation.
async fn authorize_access(
    operation: NativeAccessOperation,
    ip: IpPartition,
    authorization: Option<&str>,
    effects: &mut impl NativeAccessEffects,
) -> NativeAccessResult {
    let mut rate_headers = std::array::from_fn(|_| None);
    let decision = decide_access(operation, ip, authorization, &mut rate_headers, effects).await;
    NativeAccessResult {
        rate_headers,
        decision,
    }
}

/// Stop on the first native refusal, leaving unreached counters untouched.
async fn decide_access(
    operation: NativeAccessOperation,
    ip: IpPartition,
    authorization: Option<&str>,
    rate_headers: &mut [Option<Draft8Headers>; 4],
    effects: &mut impl NativeAccessEffects,
) -> Result<AuthorizedNativeAccess, NativeAccessRefusal> {
    use AutomaticCheckinOutcome as Outcome;
    // IP limits apply even to missing or invalid credentials
    for (header, stage) in rate_headers[..2]
        .iter_mut()
        .zip([NativeLimit::IpBurst, NativeLimit::IpDaily])
    {
        if take_slot(effects, header, stage, NativeRateKey::Ip(ip)) {
            return Err(refusal(operation, 429, Outcome::RateLimited, None, false));
        }
    }
    let Some(token) = authorization.and_then(bearer_token) else {
        return Err(refusal(
            operation,
            401,
            Outcome::AuthenticationFailed,
            None,
            true,
        ));
    };
    let scope = operation.required_scope();
    let context = match effects.authenticate(scope, token).await {
        NativeAuthenticationResult::Authenticated(context) => context,
        NativeAuthenticationResult::Denied {
            reason,
            server_policy_generation,
        } => {
            return Err(refusal(
                operation,
                401,
                reason.outcome(),
                safe_generation(server_policy_generation),
                false,
            ));
        }
        NativeAuthenticationResult::Unavailable => {
            let mut unavailable =
                refusal(operation, 503, Outcome::TemporarilyUnavailable, None, false);
            // body-free route failures keep the original native internal error
            if operation != NativeAccessOperation::Candidate {
                unavailable.code = NativeAccessCode::NativeInternalError;
            }
            return Err(unavailable);
        }
    };
    let generation = context_generation(&context, scope)
        .ok_or_else(|| refusal(operation, 401, Outcome::AuthenticationFailed, None, false))?;
    // never create an enrollment limiter key from an unavailable or invalid context
    for (header, stage) in rate_headers[2..]
        .iter_mut()
        .zip([NativeLimit::EnrollmentBurst, NativeLimit::EnrollmentDaily])
    {
        if take_slot(
            effects,
            header,
            stage,
            NativeRateKey::Enrollment(&context.limiter_digest),
        ) {
            return Err(refusal(
                operation,
                429,
                Outcome::RateLimited,
                Some(generation),
                false,
            ));
        }
    }
    Ok(AuthorizedNativeAccess {
        operation,
        context,
        generation,
    })
}

/// Count the selected stage and compute exactly its draft-8 response contribution.
fn take_slot(
    effects: &mut impl NativeAccessEffects,
    header: &mut Option<Draft8Headers>,
    stage: NativeLimit,
    key: NativeRateKey<'_>,
) -> bool {
    let observed = effects.take_slot(stage, key);
    let mut policy = stage.policy();
    policy.window_ms = observed.effective_window_ms;
    *header = Some(draft8_headers(
        policy,
        observed.hit,
        observed.now_ms,
        observed.key_digest_prefix,
    ));
    observed.hit.is_blocked()
}

/// Use the canonical candidate envelope only for that operation.
const fn refusal(
    operation: NativeAccessOperation,
    status: u16,
    outcome: AutomaticCheckinOutcome,
    server_policy_generation: Option<u64>,
    bearer_challenge: bool,
) -> NativeAccessRefusal {
    let code = match operation {
        NativeAccessOperation::Candidate => NativeAccessCode::Candidate(outcome),
        _ => NativeAccessCode::NativeOutcome(outcome),
    };
    NativeAccessRefusal {
        status,
        code,
        server_policy_generation,
        bearer_challenge,
    }
}

/// Borrow only the exact opaque bearer token syntax accepted by the router.
fn bearer_token(header: &str) -> Option<&str> {
    let token = header.strip_prefix("Bearer ")?;
    valid_opaque_native_token(token).then_some(token)
}

/// Validate the shared router and service syntax without decoding credentials.
pub(crate) fn valid_opaque_native_token(token: &str) -> bool {
    token.len() == 43
        && token
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

/// Admit only the current nonnegative safe JavaScript policy generations.
fn safe_generation(generation: Option<f64>) -> Option<u64> {
    let value = generation?;
    (value >= 0.0 && value <= MAX_SAFE_GENERATION as f64 && value.fract() == 0.0)
        .then_some(value as u64)
}

/// Validate all facts used to authorize or disclose the context after verification.
fn context_generation(
    context: &NativeAuthenticationContext,
    scope: AutomaticCheckinNativeScope,
) -> Option<u64> {
    // enrollment keys are exactly 64 lowercase hexadecimal bytes
    if context.limiter_digest.len() != 64
        || !context
            .limiter_digest
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
        || context.enrollment_id.is_empty()
        || context.subject.is_empty()
        || context.platform.is_none()
        || !context.scopes.contains(&scope)
    {
        return None;
    }
    safe_generation(context.server_policy_generation)
}

#[cfg(test)]
#[path = "native_access_tests.rs"]
mod tests;
