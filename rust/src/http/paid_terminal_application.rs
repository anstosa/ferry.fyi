//! Frame and deliver one sealed paid ordinary request through its existing owners.
//!
//! The selected ingress stays attached to the common JSON representation from body admission
//! through paid dispatch and output. No caller can supply a route separately from its body.

use crate::{
    api::{
        ordinary_ingress_policy_wire::finalize_ordinary_before_wrapper,
        ordinary_intake_terminal::OrdinaryTerminalError,
        paid_public_routes::{AddressSuggestionRouteEffects, PaidPublicRouteStatus},
        sailing_recommendation_service::SailingRecommendationServiceEffects,
    },
    contract::WsfStatus,
};

use super::{
    api_policy::RequestOrigin,
    body_decode_stream::{BodyDecoder, DecodeFailure},
    body_policy::{BodyMeta, ContentCoding},
    buffered_response_writer::BufferedResponseSink,
    framed_request_body::{
        BodyErrorOutput, BodyOutputReadiness, DrainedBodyOutput, FramedRequestBody,
        RequestBodyFailure, RequestBodyFrame,
    },
    ingress_body_error::{EarlyBodyError, plan_early_body_error, plan_early_body_refusal},
    ingress_body_handoff::{IngressBodyAdmission, IngressBodyPlan, prepare_body},
    ingress_dispatch::BoundIngress,
    ordinary_preflight_output::write_cors_preflight,
    paid_ingress::{
        PaidAddressClock, PaidIngressBody, PaidIngressBodyBindError, PaidIngressClock,
        PaidIngressDispatch, PaidIngressJsonParser, PaidIngressOriginInput, PaidIngressRoute,
        PaidIngressRuntime, bind_paid_ingress_body, dispatch_paid_address_ingress,
        dispatch_paid_ingress, prepare_unselected_paid_ingress_body,
    },
    rate_limit::IpPartition,
    router_options::{RouterOptionsMethods, RouterOptionsPrivacy, write_router_options},
};

/// Trusted adapter metadata fixed before paid route selection or body framing.
pub struct PaidTerminalRequestMetadata<'request> {
    pub body: BodyMeta<'request>,
    pub origin: RequestOrigin<'request>,
    pub requested_method: Option<&'request str>,
    pub requested_headers: Option<&'request str>,
    pub trusted_partition: IpPartition,
    pub partition_digest: [u8; 6],
}

/// Seal one ingress together with every trusted value consumed by paid dispatch.
pub struct PaidTerminalIntake<'request> {
    ingress: BoundIngress<'request>,
    body: BodyMeta<'request>,
    origin: RequestOrigin<'request>,
    requested_method: Option<&'request str>,
    requested_headers: Option<&'request str>,
    trusted_partition: IpPartition,
    partition_digest: [u8; 6],
}

/// Establish the trusted paid boundary before selecting a route or body reader.
pub fn assemble_paid_terminal_intake<'request>(
    ingress: BoundIngress<'request>,
    metadata: PaidTerminalRequestMetadata<'request>,
) -> PaidTerminalIntake<'request> {
    PaidTerminalIntake {
        ingress,
        body: metadata.body,
        origin: metadata.origin,
        requested_method: metadata.requested_method,
        requested_headers: metadata.requested_headers,
        trusted_partition: metadata.trusted_partition,
        partition_digest: metadata.partition_digest,
    }
}

impl<'request> PaidTerminalIntake<'request> {
    /// borrow the head without shortening the lifetime of its request fields
    pub const fn ingress(&self) -> &BoundIngress<'request> {
        &self.ingress
    }

    /// Return the trusted body metadata fixed at intake assembly.
    pub const fn body(&self) -> BodyMeta<'_> {
        self.body
    }

    /// Return the trusted origin inputs fixed at intake assembly.
    pub const fn origin(&self) -> RequestOrigin<'_> {
        self.origin
    }

    /// Return the trusted limiter partition fixed at intake assembly.
    pub const fn trusted_partition(&self) -> IpPartition {
        self.trusted_partition
    }

    /// Return the privacy-safe limiter digest fixed at intake assembly.
    pub const fn partition_digest(&self) -> [u8; 6] {
        self.partition_digest
    }
}

/// Preserve paid selection, refusal, and framing outcomes before any paid effect can run.
pub enum PaidTerminalPreparation<'request, D> {
    Handoff(PaidTerminalIntake<'request>),
    Inconsistent(PaidTerminalIntake<'request>),
    Refused(BoundPaidTerminalBodyFailure<'request>),
    Read(BoundPaidTerminalReader<'request, D>),
    Complete(BoundPaidTerminalRequest<'request>),
}

/// Keep the existing refusal or framing failure attached to its original ingress.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PaidTerminalBodyFailure {
    Bind(PaidIngressBodyBindError),
    Read(RequestBodyFailure),
}

/// Retain one outer-owned body failure without manufacturing a paid response.
pub struct BoundPaidTerminalBodyFailure<'request> {
    intake: PaidTerminalIntake<'request>,
    failure: PaidTerminalBodyFailure,
}

impl BoundPaidTerminalBodyFailure<'_> {
    /// Observe the exact ingress whose outer body owner must handle the failure.
    pub const fn ingress(&self) -> &BoundIngress<'_> {
        self.intake.ingress()
    }

    /// Observe every trusted input without releasing the failure from outer custody.
    pub const fn intake(&self) -> &PaidTerminalIntake<'_> {
        &self.intake
    }

    /// observe the original failure without permitting reclassification
    pub const fn failure(&self) -> PaidTerminalBodyFailure {
        self.failure
    }

    /// write only the pre-wrapper global parser error after a writable drain
    pub fn settle<S: BufferedResponseSink>(
        self,
        readiness: BodyOutputReadiness,
        wsf_status: impl FnOnce() -> WsfStatus,
        output: &mut S,
    ) -> Result<BodyErrorOutput<Self>, OrdinaryTerminalError<S::Error>> {
        // lost output drops the reply without status, cors or quota work
        if readiness == BodyOutputReadiness::TransportUnowned {
            return Ok(BodyErrorOutput::TransportUnowned);
        }
        let ingress = self.intake.ingress();
        let request = ingress.request();
        let error = match self.failure {
            PaidTerminalBodyFailure::Bind(PaidIngressBodyBindError::Refused(refusal)) => {
                plan_early_body_refusal(request.method, request.target, refusal)
            }
            PaidTerminalBodyFailure::Read(RequestBodyFailure::Decode(failure)) => {
                plan_early_body_error(request.method, request.target, failure)
            }
            _ => return Ok(BodyErrorOutput::Handoff(self)),
        };
        let EarlyBodyError::Api(error) = error else {
            return Ok(BodyErrorOutput::Handoff(self));
        };
        let Some(drained) = readiness.drained() else {
            return Ok(BodyErrorOutput::AwaitDrain(self));
        };
        let response = finalize_ordinary_before_wrapper(drained, ingress, error, wsf_status)
            .map_err(OrdinaryTerminalError::Wire)?;
        response
            .write(ingress.selection().strict_transport_security, output)
            .map_err(OrdinaryTerminalError::Output)?;
        Ok(BodyErrorOutput::Written)
    }
}

/// Retain the selected paid ingress while its common JSON reader owns transport frames.
pub struct BoundPaidTerminalReader<'request, D> {
    intake: PaidTerminalIntake<'request>,
    reader: FramedRequestBody<D>,
}

impl<'request, D: BodyDecoder> BoundPaidTerminalReader<'request, D> {
    /// Observe the exact selected ingress without releasing its reader.
    pub const fn ingress(&self) -> &BoundIngress<'_> {
        self.intake.ingress()
    }

    /// Observe every trusted input without releasing the selected reader.
    pub const fn intake(&self) -> &PaidTerminalIntake<'_> {
        &self.intake
    }

    /// charge one frame and consume the reader on its first rejection
    #[expect(
        clippy::result_large_err,
        reason = "a refused frame keeps the original paid intake without another allocation"
    )]
    pub fn frame(
        mut self,
        frame: RequestBodyFrame<'_>,
    ) -> Result<Self, BoundPaidTerminalBodyFailure<'request>> {
        // preserve the sticky framing or codec failure when discarding the reader
        if self.reader.frame(frame).is_err() {
            return Err(self.interrupted());
        }
        Ok(self)
    }

    /// Complete framing before binding the representation to this exact paid route.
    #[expect(
        clippy::result_large_err,
        reason = "a failed frame retains the original paid intake and limiter metadata inline"
    )]
    pub fn end(
        self,
    ) -> Result<BoundPaidTerminalRequest<'request>, BoundPaidTerminalBodyFailure<'request>> {
        let Self { intake, reader } = self;
        // retain the exact ingress when EOF or decoder completion rejects the body
        let representation = match reader.end() {
            Ok(representation) => representation,
            Err(failure) => {
                return Err(BoundPaidTerminalBodyFailure {
                    intake,
                    failure: PaidTerminalBodyFailure::Read(failure),
                });
            }
        };
        // the existing binder seals complete bytes to the route selected by this ingress
        match bind_paid_ingress_body(intake.ingress(), representation) {
            Ok(body) => Ok(BoundPaidTerminalRequest { intake, body }),
            Err(failure) => Err(BoundPaidTerminalBodyFailure {
                intake,
                failure: PaidTerminalBodyFailure::Bind(failure),
            }),
        }
    }

    /// Preserve transport interruption without opening JSON or paid route effects.
    pub fn interrupted(self) -> BoundPaidTerminalBodyFailure<'request> {
        BoundPaidTerminalBodyFailure {
            intake: self.intake,
            failure: PaidTerminalBodyFailure::Read(self.reader.interrupted()),
        }
    }
}

/// One route-bound paid body or parser fallthrough attached to its original ingress.
pub struct BoundPaidTerminalRequest<'request> {
    intake: PaidTerminalIntake<'request>,
    body: PaidIngressBody<'request>,
}

impl BoundPaidTerminalRequest<'_> {
    /// Observe the exact ingress without exposing its sealed body for substitution.
    pub const fn ingress(&self) -> &BoundIngress<'_> {
        self.intake.ingress()
    }

    /// Observe every trusted input without exposing the route-bound body.
    pub const fn intake(&self) -> &PaidTerminalIntake<'_> {
        &self.intake
    }
}

/// Preserve impossible or newly unowned dispatch states instead of synthesizing a response.
pub enum PaidTerminalExecution<'request> {
    Responded(PaidIngressRoute),
    Handoff(BoundPaidTerminalRequest<'request>),
    Inconsistent(PaidTerminalIntake<'request>),
}

/// Keep physical output failure separate from paid parser and middleware responses.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PaidTerminalOutputError<E> {
    Output(E),
}

/// Select paid ownership before admitting a common JSON body or parser fallthrough.
pub fn prepare_paid_terminal_application<'request, D: BodyDecoder>(
    intake: PaidTerminalIntake<'request>,
    make_decoder: impl FnOnce(ContentCoding) -> Result<D, DecodeFailure>,
) -> PaidTerminalPreparation<'request, D> {
    let meta = intake.body;
    // the existing binder proves the exact paid route before framing can consume bytes
    match prepare_unselected_paid_ingress_body(intake.ingress(), meta) {
        Ok(body) => PaidTerminalPreparation::Complete(BoundPaidTerminalRequest { intake, body }),
        Err(PaidIngressBodyBindError::NotSelected) => PaidTerminalPreparation::Handoff(intake),
        Err(PaidIngressBodyBindError::InconsistentSelection) => {
            PaidTerminalPreparation::Inconsistent(intake)
        }
        Err(PaidIngressBodyBindError::Refused(refusal)) => {
            PaidTerminalPreparation::Refused(BoundPaidTerminalBodyFailure {
                intake,
                failure: PaidTerminalBodyFailure::Bind(PaidIngressBodyBindError::Refused(refusal)),
            })
        }
        Err(PaidIngressBodyBindError::RepresentationRequired) => {
            // reopen only the same pure capability to obtain its already-proven reader budget
            let IngressBodyPlan::Immediate(capability) = prepare_body(intake.ingress.selection())
            else {
                return PaidTerminalPreparation::Inconsistent(intake);
            };
            // only a read can follow the representation-required proof above
            let IngressBodyAdmission::Read(budget) = capability.admit(meta) else {
                return PaidTerminalPreparation::Inconsistent(intake);
            };
            // retain the paid ingress even when physical decoder initialization fails
            match FramedRequestBody::new(budget, make_decoder) {
                Ok(reader) => {
                    PaidTerminalPreparation::Read(BoundPaidTerminalReader { intake, reader })
                }
                Err(failure) => PaidTerminalPreparation::Refused(BoundPaidTerminalBodyFailure {
                    intake,
                    failure: PaidTerminalBodyFailure::Read(failure),
                }),
            }
        }
    }
}

impl<'request> BoundPaidTerminalRequest<'request> {
    /// Run only the installed address continuation and leave every other paid route unopened.
    pub async fn execute_address<P, R, S>(
        self,
        drained: DrainedBodyOutput,
        parser: &mut P,
        runtime: &mut PaidIngressRuntime<R>,
        output: &mut S,
    ) -> Result<PaidTerminalExecution<'request>, PaidTerminalOutputError<S::Error>>
    where
        P: PaidIngressJsonParser,
        R: AddressSuggestionRouteEffects + PaidIngressClock + PaidAddressClock,
        S: BufferedResponseSink,
    {
        let Self { intake, body } = self;
        let strict_transport_security = intake.ingress.selection().strict_transport_security;
        // the narrow dispatcher cannot invoke sailing recommendation effects
        match dispatch_paid_address_ingress(
            drained,
            &intake.ingress,
            body,
            parser,
            PaidIngressOriginInput {
                origin: intake.origin,
                requested_method: intake.requested_method,
                requested_headers: intake.requested_headers,
            },
            intake.trusted_partition,
            intake.partition_digest,
            runtime,
        )
        .await
        {
            PaidIngressDispatch::NotSelected(body) => {
                Ok(PaidTerminalExecution::Handoff(BoundPaidTerminalRequest {
                    intake,
                    body,
                }))
            }
            PaidIngressDispatch::InconsistentBody => {
                Ok(PaidTerminalExecution::Inconsistent(intake))
            }
            PaidIngressDispatch::CorsPreflight {
                route,
                cors,
                preflight,
            } => {
                // preserve the retained cors package if the exact endpoint later admits options
                write_cors_preflight(&intake.ingress, cors, preflight, output)
                    .map_err(PaidTerminalOutputError::Output)?;
                Ok(PaidTerminalExecution::Responded(route))
            }
            PaidIngressDispatch::RouterOptions {
                family,
                minute,
                private,
            } => {
                // retain this impossible branch as an inconsistency-safe writer
                write_router_options(
                    &intake.ingress,
                    RouterOptionsMethods::Post,
                    Some(&minute),
                    if private {
                        RouterOptionsPrivacy::NoArchive
                    } else {
                        RouterOptionsPrivacy::Inherit
                    },
                    output,
                )
                .map_err(PaidTerminalOutputError::Output)?;
                Ok(PaidTerminalExecution::Responded(
                    PaidIngressRoute::AutomaticOptions { family, private },
                ))
            }
            PaidIngressDispatch::Terminal(terminal) => {
                let route = terminal.route();
                let response = terminal.finalize(|| runtime.wsf_status());
                response
                    .write(strict_transport_security, output)
                    .map_err(PaidTerminalOutputError::Output)?;
                Ok(PaidTerminalExecution::Responded(route))
            }
        }
    }

    /// run paid intake with a transport-supplied writable drain
    pub async fn execute<P, R, S>(
        self,
        drained: DrainedBodyOutput,
        parser: &mut P,
        runtime: &mut PaidIngressRuntime<R>,
        output: &mut S,
    ) -> Result<PaidTerminalExecution<'request>, PaidTerminalOutputError<S::Error>>
    where
        P: PaidIngressJsonParser,
        R: AddressSuggestionRouteEffects + PaidIngressClock + SailingRecommendationServiceEffects,
        S: BufferedResponseSink,
    {
        let Self { intake, body } = self;
        let strict_transport_security = intake.ingress.selection().strict_transport_security;
        // preserve every existing paid dispatch result without opening another route path
        match dispatch_paid_ingress(
            drained,
            &intake.ingress,
            body,
            parser,
            PaidIngressOriginInput {
                origin: intake.origin,
                requested_method: intake.requested_method,
                requested_headers: intake.requested_headers,
            },
            intake.trusted_partition,
            intake.partition_digest,
            runtime,
        )
        .await
        {
            PaidIngressDispatch::NotSelected(body) => {
                Ok(PaidTerminalExecution::Handoff(BoundPaidTerminalRequest {
                    intake,
                    body,
                }))
            }
            PaidIngressDispatch::InconsistentBody => {
                Ok(PaidTerminalExecution::Inconsistent(intake))
            }
            PaidIngressDispatch::CorsPreflight {
                route,
                cors,
                preflight,
            } => {
                // the cors package ends directly and never samples route or wsf state
                write_cors_preflight(&intake.ingress, cors, preflight, output)
                    .map_err(PaidTerminalOutputError::Output)?;
                Ok(PaidTerminalExecution::Responded(route))
            }
            PaidIngressDispatch::RouterOptions {
                family,
                minute,
                private,
            } => {
                // preserve the earlier quota and private middleware on the direct router end
                write_router_options(
                    &intake.ingress,
                    RouterOptionsMethods::Post,
                    Some(&minute),
                    if private {
                        RouterOptionsPrivacy::NoArchive
                    } else {
                        RouterOptionsPrivacy::Inherit
                    },
                    output,
                )
                .map_err(PaidTerminalOutputError::Output)?;
                Ok(PaidTerminalExecution::Responded(
                    PaidIngressRoute::AutomaticOptions { family, private },
                ))
            }
            PaidIngressDispatch::Terminal(terminal) => {
                let route = terminal.route();
                let response = terminal.finalize(|| runtime.wsf_status());
                response
                    .write(strict_transport_security, output)
                    .map_err(PaidTerminalOutputError::Output)?;
                Ok(PaidTerminalExecution::Responded(route))
            }
        }
    }
}

#[cfg(test)]
#[path = "paid_terminal_application_tests.rs"]
mod tests;
