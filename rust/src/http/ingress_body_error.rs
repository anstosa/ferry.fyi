//! Project bounded body failures through the already selected early response owner.

use super::{
    api_policy::{
        ApiError, ChallengeHint, ErrorHints, ResponseStage, api_error, classify_api_request,
    },
    body_decode_stream::BodyStreamFailure,
    body_policy::NativeWireFailure,
    ingress_body_handoff::{BodyErrorBoundary, IngressBodyRefusal},
};

/// Distinguish the actual early responder from an ordinary post-wrapper API result.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EarlyBodyError {
    Api(ApiError<'static>),
    Native(NativeWireFailure),
    OuterDefault { status: u16 },
    InconsistentDecoderBoundary,
}

/// Normalize only fixed failures; never pass request data or codec errors as messages.
pub fn plan_early_body_error(
    method: &str,
    target: &str,
    failure: BodyStreamFailure,
) -> EarlyBodyError {
    let (boundary, status) = match failure {
        BodyStreamFailure::LimitOrLength(refusal) => {
            return plan_early_body_refusal(method, target, refusal);
        }
        BodyStreamFailure::InvalidEncoding(boundary) => (boundary, 400),
        BodyStreamFailure::DecoderUnavailable(boundary) => (boundary, 500),
    };
    plan_status(method, target, boundary, status)
}

/// Apply the same selected policy to metadata or stream-budget refusals.
pub fn plan_early_body_refusal(
    method: &str,
    target: &str,
    refusal: IngressBodyRefusal,
) -> EarlyBodyError {
    // only the exact guarded native candidate has a native body parser
    if refusal.error_boundary == BodyErrorBoundary::NativeRoute {
        return EarlyBodyError::Native(refusal.reason.native_wire_failure("POST", "/candidates"));
    }
    plan_status(
        method,
        target,
        refusal.error_boundary,
        refusal.reason.component_status(),
    )
}

/// Preserve the API error wrapper stage and leave other responders with their status.
fn plan_status(
    method: &str,
    target: &str,
    boundary: BodyErrorBoundary,
    status: u16,
) -> EarlyBodyError {
    match boundary {
        BodyErrorBoundary::OrdinaryApi => EarlyBodyError::Api(api_error(
            classify_api_request(method, target, ""),
            ResponseStage::BeforeApiWrapper,
            ErrorHints {
                status: Some(f64::from(status)),
                status_code: None,
                canonical_challenge: ChallengeHint::Nullish,
                lowercase_challenge: ChallengeHint::Nullish,
            },
        )),
        BodyErrorBoundary::OuterDefault => EarlyBodyError::OuterDefault { status },
        // native guards admit only identity so codec failures cannot be native
        BodyErrorBoundary::NativeRoute => EarlyBodyError::InconsistentDecoderBoundary,
    }
}

#[cfg(test)]
#[path = "ingress_body_error_tests.rs"]
mod tests;
