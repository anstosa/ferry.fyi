//! Keep candidate JSON and semantics ahead of every limiter and verifier effect.

use std::future::Future;

use super::super::{
    body_policy::BodyProfile,
    bounded_body_buffer::AcceptedBodyRepresentation,
    framed_request_body::DrainedBodyOutput,
    ingress_body_handoff::{BodyErrorBoundary, BodyParserOwner},
    native_candidate_response::{
        NativeCandidateHandlerFailure, NativeCandidateHttpResponse, NativeResponseValue,
        parse_automatic_checkin_response_v1, project_native_candidate_handler_failure,
        project_native_candidate_response,
    },
    native_candidate_semantics::{
        NativeCandidateValue, NativeCheckinCandidate, parse_automatic_checkin_candidate_v1,
    },
};
use super::{
    AuthorizedNativeAccess, AutomaticCheckinOutcome, Draft8Headers, IpPartition,
    NativeAccessEffects, NativeAccessOperation, NativeAccessRefusal, authorize_access, refusal,
};

/// Project only an already decoded candidate object without copying its field values.
pub trait NativeDecodedCandidate {
    /// Borrow the JSON value or a field view held by the parser adapter.
    fn as_value(&self) -> NativeCandidateValue<'_>;
}

/// Fixed parser failure classifications without syntax details or raw input.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeCandidateDecodeFailure {
    MalformedPayload,
    Unavailable,
}

/// carry exact admitted bytes and the effective label to the selected text decoder
pub struct NativeCandidateJsonInput<'body> {
    pub bytes: &'body [u8],
    pub charset: &'body str,
}

/// The selected JSON adapter owns strict parsing, decoding and parser allocations.
pub trait NativeCandidateDecoder {
    type Decoded<'body>: NativeDecodedCandidate
    where
        Self: 'body;

    /// decode the complete bytes using the case-insensitive body-parser charset
    ///
    /// treat decoded empty text as an empty object and unsupported charsets as unavailable
    fn decode<'body>(
        &'body mut self,
        input: NativeCandidateJsonInput<'body>,
    ) -> Result<Self::Decoded<'body>, NativeCandidateDecodeFailure>;
}

/// Expose one handler-owned response as a borrowed typed value for validation.
pub trait NativeCandidateHandlerResponse {
    /// Borrow the raw service response without transferring effect ownership.
    fn as_response_value(&self) -> NativeResponseValue<'_>;
}

/// An authorized handler still owns storage, scheduling and external effects.
pub trait NativeCandidateEffects: NativeAccessEffects {
    type Output: NativeCandidateHandlerResponse;

    /// Handle only the exact candidate validated before this authorization.
    fn handle_candidate(
        &mut self,
        authorization: AuthorizedNativeAccess,
        candidate: NativeCheckinCandidate<'_>,
    ) -> impl Future<Output = Result<Self::Output, NativeCandidateHandlerFailure>> + Send;
}

/// Seal every candidate dispatch outcome behind canonical construction.
pub struct NativeCandidateDispatch {
    outcome: NativeCandidateDispatchOutcome,
}

/// Preserve the distinction between unowned input, pre-access rejection and later outcomes.
pub enum NativeCandidateDispatchOutcome {
    UnownedBody(AcceptedBodyRepresentation),
    InvalidBody(NativeAccessRefusal),
    AccessDenied {
        refusal: NativeAccessRefusal,
        rate_headers: [Option<Draft8Headers>; 4],
    },
    Handled {
        response: NativeCandidateHttpResponse,
        rate_headers: [Option<Draft8Headers>; 4],
    },
}

impl NativeCandidateDispatch {
    /// Construct the sole safe public outcome for a body outside native custody.
    pub const fn unowned(body: AcceptedBodyRepresentation) -> Self {
        Self {
            outcome: NativeCandidateDispatchOutcome::UnownedBody(body),
        }
    }

    /// Consume the sealed dispatch into its canonically constructed outcome.
    pub fn into_outcome(self) -> NativeCandidateDispatchOutcome {
        self.outcome
    }

    /// Construct an isolated fixture without opening production selected construction.
    #[cfg(test)]
    pub(crate) fn test_report(outcome: NativeCandidateDispatchOutcome) -> Self {
        Self { outcome }
    }
}

/// Seal a canonical candidate route outcome before it leaves dispatch.
fn selected(outcome: NativeCandidateDispatchOutcome) -> NativeCandidateDispatch {
    NativeCandidateDispatch { outcome }
}

/// run a drained guarded candidate through strict json before access and effects
pub async fn dispatch_native_candidate<E: NativeCandidateEffects>(
    _drained: DrainedBodyOutput,
    body: AcceptedBodyRepresentation,
    charset: Option<&str>,
    ip: IpPartition,
    authorization: Option<&str>,
    decoder: &mut impl NativeCandidateDecoder,
    effects: &mut E,
) -> NativeCandidateDispatch {
    use AutomaticCheckinOutcome as Outcome;
    let owner = body.accepted();
    // an ordinary app body can never be interpreted as a native candidate
    if owner.profile != BodyProfile::NativeCandidate
        || owner.parser_owner != BodyParserOwner::NativeRoute
        || owner.error_boundary != BodyErrorBoundary::NativeRoute
    {
        return NativeCandidateDispatch::unowned(body);
    }
    let (_, bytes) = body.into_parts();
    const OPERATION: NativeAccessOperation = NativeAccessOperation::Candidate;
    let charset = charset.filter(|label| !label.is_empty()).unwrap_or("utf-8");
    // express supplies an empty object to semantics for empty utf-8
    let parsed = if bytes.is_empty() && charset.eq_ignore_ascii_case("utf-8") {
        None
    } else {
        // other labels still use the decoder even for an empty representation
        match decoder.decode(NativeCandidateJsonInput {
            bytes: &bytes,
            charset,
        }) {
            Ok(parsed) => Some(parsed),
            Err(failure) => {
                let (status, outcome) = match failure {
                    NativeCandidateDecodeFailure::MalformedPayload => {
                        (400, Outcome::MalformedPayload)
                    }
                    NativeCandidateDecodeFailure::Unavailable => {
                        (503, Outcome::TemporarilyUnavailable)
                    }
                };
                return selected(NativeCandidateDispatchOutcome::InvalidBody(refusal(
                    OPERATION, status, outcome, None, false,
                )));
            }
        }
    };
    let view = parsed.as_ref().map_or(
        NativeCandidateValue::Object(&[]),
        NativeDecodedCandidate::as_value,
    );
    let Some(candidate) = parse_automatic_checkin_candidate_v1(&view) else {
        return selected(NativeCandidateDispatchOutcome::InvalidBody(refusal(
            OPERATION,
            422,
            Outcome::InvalidCandidate,
            None,
            false,
        )));
    };
    let access = authorize_access(OPERATION, ip, authorization, effects).await;
    match access.decision {
        Ok(authorized) => {
            // retain the verified generation before the handler consumes authorization
            let authentication_generation = authorized.generation() as f64;
            // project returned data and classified handler faults through their exact source paths
            let response = match effects.handle_candidate(authorized, candidate).await {
                Ok(output) => {
                    let response_view = output.as_response_value();
                    project_native_candidate_response(
                        parse_automatic_checkin_response_v1(&response_view),
                        authentication_generation,
                    )
                }
                Err(failure) => {
                    project_native_candidate_handler_failure(failure, authentication_generation)
                }
            };
            selected(NativeCandidateDispatchOutcome::Handled {
                response,
                rate_headers: access.rate_headers,
            })
        }
        Err(refusal) => selected(NativeCandidateDispatchOutcome::AccessDenied {
            refusal,
            rate_headers: access.rate_headers,
        }),
    }
}

#[cfg(test)]
#[path = "native_candidate_dispatch_tests.rs"]
mod tests;
