//! Retain a sealed ordinary request through framing, JSON decoding and outer admission.
//!
//! This is the source-only application boundary. The physical codec, JSON parser and
//! transport are supplied by existing held owners; no partial body or substituted head
//! reaches an ordinary handler.

use crate::{
    api::{
        ordinary_api_dispatch::{
            OrdinaryApiResolution, OrdinaryRuntimeEnvironment, resolve_ordinary_api,
        },
        ordinary_ingress_policy_wire::{
            OrdinaryIngressPolicyResponse, OrdinaryIngressPolicyWire,
            finalize_ordinary_before_wrapper, finalize_ordinary_ingress_policy,
        },
        public_schedule_json::ScheduleWireError,
    },
    contract::WsfStatus,
};

use super::{
    api_policy::{
        ApiClass, ApiError, ChallengeHint, CorsResponse, ErrorHints, OriginGuardOutcome,
        ResponseStage, api_error,
    },
    body_decode_stream::{BodyDecoder, DecodeFailure},
    body_policy::{BodyMeta, BodyProfile, ContentCoding},
    bounded_body_buffer::AcceptedBodyRepresentation,
    framed_request_body::{
        DrainedBodyOutput, FramedRequestBody, RequestBodyFailure, RequestBodyFrame,
    },
    ingress_body_error::{EarlyBodyError, plan_early_body_refusal},
    ingress_body_handoff::{
        BodyErrorBoundary, BodyParserOwner, IngressBodyAdmission, IngressBodyPlan, prepare_body,
    },
    ingress_dispatch::{BoundIngress, IngressMount},
    ordinary_ingress_policy::{
        OrdinaryApiOriginInput, OrdinaryApiRateInput, OrdinaryApiRateLimits,
        OrdinaryIngressAdmission, OrdinaryOptionsAdmission, admit_ordinary_with_options,
    },
    rate_limit::Draft8Headers,
};

/// The selected common body parser disposition before any route-local effects.
pub enum OrdinaryBodyPreparation<'request, D> {
    NotOrdinary(BoundIngress<'request>),
    PaidOwner(BoundIngress<'request>),
    Read(BoundOrdinaryReader<'request, D>),
    Complete(BoundOrdinaryRepresentation<'request>),
    Refused {
        ingress: BoundIngress<'request>,
        refusal: EarlyBodyError,
    },
    ReaderFailed {
        ingress: BoundIngress<'request>,
        failure: RequestBodyFailure,
    },
    InconsistentSelection(BoundIngress<'request>),
}

/// One selected body reader owns the original head until clean EOF.
pub struct BoundOrdinaryReader<'request, D> {
    ingress: BoundIngress<'request>,
    reader: FramedRequestBody<D>,
}

/// Only the selected parser can produce a complete representation or proven fallthrough.
pub struct BoundOrdinaryRepresentation<'request> {
    ingress: BoundIngress<'request>,
    representation: Option<AcceptedBodyRepresentation>,
}

/// Bind the actual common parser to the nonpaid ordinary request head.
pub fn prepare_ordinary_request_body<'request, D: BodyDecoder>(
    ingress: BoundIngress<'request>,
    meta: BodyMeta<'_>,
    make_decoder: impl FnOnce(ContentCoding) -> Result<D, DecodeFailure>,
) -> OrdinaryBodyPreparation<'request, D> {
    let IngressMount::OrdinaryApi(class) = ingress.selection().mount else {
        return OrdinaryBodyPreparation::NotOrdinary(ingress);
    };
    // the paid owner already composes the admitted body, JSON parsing and paid quotas
    if class == ApiClass::PaidProvider && ingress.request().method != "OPTIONS" {
        return OrdinaryBodyPreparation::PaidOwner(ingress);
    }
    let IngressBodyPlan::Immediate(capability) = prepare_body(ingress.selection()) else {
        return OrdinaryBodyPreparation::InconsistentSelection(ingress);
    };
    // the selected ordinary parser is common JSON or the independently bounded ads JSON
    if capability.parser_owner() != BodyParserOwner::Global
        || capability.error_boundary() != BodyErrorBoundary::OrdinaryApi
        || !matches!(
            capability.profile(),
            BodyProfile::CommonJson | BodyProfile::AdsJson | BodyProfile::NotificationsJson
        )
    {
        return OrdinaryBodyPreparation::InconsistentSelection(ingress);
    }
    match capability.admit(meta) {
        IngressBodyAdmission::Unselected { .. } => {
            OrdinaryBodyPreparation::Complete(BoundOrdinaryRepresentation {
                ingress,
                representation: None,
            })
        }
        IngressBodyAdmission::Read(budget) => match FramedRequestBody::new(budget, make_decoder) {
            Ok(reader) => OrdinaryBodyPreparation::Read(BoundOrdinaryReader { ingress, reader }),
            Err(failure) => OrdinaryBodyPreparation::ReaderFailed { ingress, failure },
        },
        IngressBodyAdmission::Refused(refusal) => {
            let request = ingress.request();
            let refusal = plan_early_body_refusal(request.method, request.target, refusal);
            OrdinaryBodyPreparation::Refused { ingress, refusal }
        }
    }
}

impl<'request, D: BodyDecoder> BoundOrdinaryReader<'request, D> {
    /// Feed only transport-delimited frames through the existing bounded reader.
    pub fn frame(&mut self, frame: RequestBodyFrame<'_>) -> Result<(), RequestBodyFailure> {
        self.reader.frame(frame)
    }

    /// Clean EOF releases the complete representation and the same original head.
    pub fn end(
        self,
    ) -> Result<BoundOrdinaryRepresentation<'request>, BoundOrdinaryReadFailure<'request>> {
        let Self { ingress, reader } = self;
        match reader.end() {
            Ok(representation) => Ok(BoundOrdinaryRepresentation {
                ingress,
                representation: Some(representation),
            }),
            Err(failure) => Err(BoundOrdinaryReadFailure {
                ingress: Box::new(ingress),
                failure,
            }),
        }
    }

    /// Interrupting the transport never produces a decoded request.
    pub fn interrupted(self) -> BoundOrdinaryReadFailure<'request> {
        BoundOrdinaryReadFailure {
            ingress: Box::new(self.ingress),
            failure: self.reader.interrupted(),
        }
    }
}

/// Retain the owning error stage without exposing partial representation data.
pub struct BoundOrdinaryReadFailure<'request> {
    // allocate the retained head only on the error path
    pub ingress: Box<BoundIngress<'request>>,
    pub failure: RequestBodyFailure,
}

/// Fixed common JSON parse outcomes, without parser diagnostics or request bytes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OrdinaryJsonDecodeFailure {
    InvalidRequest,
    InternalError,
}

/// The approved physical common JSON parser owns its decoded value.
pub trait OrdinaryCommonJsonDecoder {
    type Decoded;

    /// Decode one complete representation exactly once using source parser semantics.
    fn decode(&mut self, bytes: &[u8]) -> Result<Self::Decoded, OrdinaryJsonDecodeFailure>;
}

/// A decoded request retains its original head and optional decoded JSON value.
pub struct BoundOrdinaryDecoded<'request, T> {
    ingress: BoundIngress<'request>,
    body: Option<T>,
}

/// A parser failure before the ordinary wrapper retains its original API error.
pub struct BoundOrdinaryParseFailure<'request> {
    // allocate the retained head only on the error path
    pub ingress: Box<BoundIngress<'request>>,
    pub error: ApiError<'static>,
}

impl<'request> BoundOrdinaryParseFailure<'request> {
    /// finalize a drained parser failure before any ordinary middleware runs
    pub fn finalize(
        self,
        drained: DrainedBodyOutput,
        wsf_status: impl FnOnce() -> WsfStatus,
    ) -> Result<
        (
            Box<BoundIngress<'request>>,
            OrdinaryIngressPolicyResponse<'request>,
        ),
        ScheduleWireError,
    > {
        let response =
            finalize_ordinary_before_wrapper(drained, &self.ingress, self.error, wsf_status)?;
        Ok((self.ingress, response))
    }
}

impl<'request> BoundOrdinaryRepresentation<'request> {
    /// Decode only proven complete JSON bytes, or retain actual parser fallthrough.
    pub fn decode<P: OrdinaryCommonJsonDecoder>(
        self,
        parser: &mut P,
    ) -> Result<BoundOrdinaryDecoded<'request, P::Decoded>, BoundOrdinaryParseFailure<'request>>
    {
        let Self {
            ingress,
            representation,
        } = self;
        let body = match representation {
            None => None,
            Some(representation) => match parser.decode(representation.bytes()) {
                Ok(body) => Some(body),
                Err(failure) => {
                    let IngressMount::OrdinaryApi(class) = ingress.selection().mount else {
                        unreachable!("complete ordinary body retains ordinary ingress");
                    };
                    let status = match failure {
                        OrdinaryJsonDecodeFailure::InvalidRequest => 400.0,
                        OrdinaryJsonDecodeFailure::InternalError => 500.0,
                    };
                    let error = api_error(
                        class,
                        ResponseStage::BeforeApiWrapper,
                        ErrorHints {
                            status: Some(status),
                            status_code: None,
                            canonical_challenge: ChallengeHint::Nullish,
                            lowercase_challenge: ChallengeHint::Nullish,
                        },
                    );
                    return Err(BoundOrdinaryParseFailure {
                        ingress: Box::new(ingress),
                        error,
                    });
                }
            },
        };
        Ok(BoundOrdinaryDecoded { ingress, body })
    }
}

/// One nonpaid ordinary request whose common parsing and outer quotas have completed.
pub struct BoundOrdinaryApplicationRequest<'request, T> {
    ingress: BoundIngress<'request>,
    body: Option<T>,
    pub class: ApiClass,
    pub cors: CorsResponse<'request>,
    pub rate_headers: Option<Draft8Headers>,
}

impl<'request, T> BoundOrdinaryApplicationRequest<'request, T> {
    /// Lend the actual decoded body without reparsing or copying it.
    pub fn body(&self) -> Option<&T> {
        self.body.as_ref()
    }

    /// Consume only the decoded body while preserving the sealed admitted request metadata.
    pub fn map_body<U>(
        self,
        map: impl FnOnce(T) -> U,
    ) -> BoundOrdinaryApplicationRequest<'request, U> {
        BoundOrdinaryApplicationRequest {
            ingress: self.ingress,
            body: self.body.map(map),
            class: self.class,
            cors: self.cors,
            rate_headers: self.rate_headers,
        }
    }

    /// Select the canonical application from the same admitted head.
    pub fn resolution(
        &self,
        environment: OrdinaryRuntimeEnvironment,
    ) -> OrdinaryApiResolution<'_, 'request> {
        resolve_ordinary_api(&self.ingress, environment)
    }

    /// Preserve the exact admitted request for the final response writer.
    pub const fn ingress(&self) -> &BoundIngress<'request> {
        &self.ingress
    }
}

/// Consume parser ownership once, including any held automatic OPTIONS decision.
pub enum OrdinaryParsedDispatch<'request, T> {
    Admitted(BoundOrdinaryApplicationRequest<'request, T>),
    Terminal {
        ingress: BoundIngress<'request>,
        response: OrdinaryIngressPolicyResponse<'request>,
    },
    PreflightHeld {
        request: BoundOrdinaryDecoded<'request, T>,
        cors: CorsResponse<'request>,
        outcome: OriginGuardOutcome,
    },
    InconsistentSelection(BoundOrdinaryDecoded<'request, T>),
}

impl<'request, T> BoundOrdinaryDecoded<'request, T> {
    /// lend the same parsed head to the preflight terminal
    pub(super) const fn ingress(&self) -> &BoundIngress<'request> {
        &self.ingress
    }

    /// Run the installed origin and nonpaid quota owner once after common JSON decoding.
    pub fn admit(
        self,
        origin: OrdinaryApiOriginInput<'request>,
        rate: OrdinaryApiRateInput,
        limits: &OrdinaryApiRateLimits,
        wsf_status: impl FnOnce() -> WsfStatus,
    ) -> Result<OrdinaryParsedDispatch<'request, T>, ScheduleWireError> {
        self.admit_with_options(
            origin,
            rate,
            limits,
            OrdinaryOptionsAdmission::Hold,
            wsf_status,
        )
    }

    /// Classify once and carry the parsed value through the selected options boundary.
    pub(super) fn admit_with_options(
        self,
        origin: OrdinaryApiOriginInput<'request>,
        rate: OrdinaryApiRateInput,
        limits: &OrdinaryApiRateLimits,
        options: OrdinaryOptionsAdmission,
        wsf_status: impl FnOnce() -> WsfStatus,
    ) -> Result<OrdinaryParsedDispatch<'request, T>, ScheduleWireError> {
        let admission = admit_ordinary_with_options(&self.ingress, origin, rate, limits, options);
        let wire = finalize_ordinary_ingress_policy(&self.ingress, admission, wsf_status)?;
        match wire {
            OrdinaryIngressPolicyWire::Terminal(response) => Ok(OrdinaryParsedDispatch::Terminal {
                ingress: self.ingress,
                response,
            }),
            OrdinaryIngressPolicyWire::Handoff(OrdinaryIngressAdmission::Admitted(admitted)) => {
                let class = admitted.class;
                let cors = admitted.cors;
                let rate_headers = admitted.rate_headers;
                Ok(OrdinaryParsedDispatch::Admitted(
                    BoundOrdinaryApplicationRequest {
                        ingress: self.ingress,
                        body: self.body,
                        class,
                        cors,
                        rate_headers,
                    },
                ))
            }
            OrdinaryIngressPolicyWire::Handoff(OrdinaryIngressAdmission::PreflightHeld {
                cors,
                outcome,
            }) => Ok(OrdinaryParsedDispatch::PreflightHeld {
                request: self,
                cors,
                outcome,
            }),
            // paid and unrelated ownership were excluded before common parser admission
            OrdinaryIngressPolicyWire::Handoff(_) => {
                Ok(OrdinaryParsedDispatch::InconsistentSelection(self))
            }
        }
    }
}

#[cfg(test)]
#[path = "ordinary_request_body_tests.rs"]
mod tests;
