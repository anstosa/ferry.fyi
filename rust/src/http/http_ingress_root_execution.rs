//! Enter concrete body owners only after the top-level root has sealed their ingress.
//!
//! The trusted physical adapter supplies request-local header/codec factories. Unselected
//! factories remain unopened, including the raw route's independent admission owner.

use super::{
    body_decode_stream::{BodyDecoder, DecodeFailure},
    body_policy::{BodyMeta, ContentCoding},
    buffered_response_writer::BufferedResponseSink,
    framed_request_body::{BodyOutputReadiness, DrainedBodyOutput, RequestBodyFrame},
    http_ingress_root_application::{
        BoundHttpIngressHandoff, HttpIngressHandoffOwner, HttpIngressResponseContext,
    },
    ingress_dispatch::BoundIngress,
    native_terminal_application::{
        NativeTerminalIntakeMetadata, NativeTerminalPreparation, assemble_native_terminal_intake,
        prepare_native_terminal,
    },
    ordinary_body_error_application::{
        settle_ordinary_body_preparation, settle_ordinary_body_read_failure,
    },
    ordinary_ingress_policy::{
        OrdinaryApiOriginInput, OrdinaryApiRateInput, OrdinaryApiRateLimits,
        OrdinaryOptionsAdmission,
    },
    ordinary_preflight_output::settle_ordinary_preflight,
    ordinary_request_body::{
        BoundOrdinaryReadFailure, BoundOrdinaryReader, BoundOrdinaryRepresentation,
        OrdinaryBodyPreparation, OrdinaryCommonJsonDecoder, prepare_ordinary_request_body,
    },
    paid_terminal_application::{
        PaidTerminalPreparation, PaidTerminalRequestMetadata, assemble_paid_terminal_intake,
        prepare_paid_terminal_application,
    },
    probe_web_ingress::{
        BoundWebBody, BoundWebReader, BoundWebStatic, WebBodyFailure, WebBodyPreparation,
    },
    web_body_error_application::{
        WebBodyErrorResponse, WebBodyFailureWire, WebBodyPreparationWire,
        finalize_web_body_failure, finalize_web_body_preparation,
    },
    webhook_application::{
        WebhookApplicationPreparation, WebhookRateDecision, prepare_webhook_application,
    },
};
use crate::{
    api::{
        ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
        ordinary_intake_terminal::OrdinaryTerminalError,
        ordinary_nonadmin_root_application::{
            NonAdminOrdinaryIntake, execute_nonadmin_ordinary_root_intake,
        },
    },
    contract::WsfStatus,
};

pub use super::ordinary_body_error_application::OrdinaryBodyErrorOutput as OrdinaryHttpBodyOutput;

/// Keep the selected body owner and the original response context together.
pub struct HttpIngressPrepared<'request, P> {
    pub preparation: P,
    pub context: HttpIngressResponseContext<'request>,
}

/// Preserve every unopened factory when a different exact top-level owner was selected.
pub enum HttpIngressPreparation<'request, P, F> {
    Selected(HttpIngressPrepared<'request, P>),
    Other {
        selected: BoundHttpIngressHandoff<'request>,
        factories: F,
    },
}

/// Keep the source web parser, selected terminal, and unsupported fallback distinct.
pub enum WebHttpBodyPreparation<'request, D> {
    Static(BoundWebStatic<'request>),
    Read(BoundWebHttpReader<'request, D>),
    Terminal(WebBodyErrorResponse<'request>),
    Held(WebBodyPreparation<'request, D>),
}

/// Own the exact web reader until transport rejection or completed JSON parsing.
pub struct BoundWebHttpReader<'request, D> {
    reader: BoundWebReader<'request, D>,
}

impl<'request, D: BodyDecoder> BoundWebHttpReader<'request, D> {
    /// Keep the same response context visible during the bounded body read.
    pub const fn context(&self) -> HttpIngressResponseContext<'request> {
        self.reader.context()
    }

    /// Consume failed framing or decode custody before any following parser call.
    pub fn frame(
        mut self,
        frame: RequestBodyFrame<'_>,
    ) -> Result<Self, WebBodyFailureWire<'request>> {
        // the underlying reader retains its first exact failure after rejecting a frame
        if self.reader.frame(frame).is_err() {
            return Err(finalize_web_body_failure(self.reader.interrupted()));
        }
        Ok(self)
    }

    /// Release static ownership only after the complete body passes its original parser.
    pub fn end<P: OrdinaryCommonJsonDecoder>(
        self,
        parser: &mut P,
    ) -> Result<BoundWebStatic<'request>, WebBodyFailureWire<'request>> {
        self.reader.end(parser).map_err(finalize_web_body_failure)
    }

    /// Give interruption directly to the transport without selecting an HTML response.
    pub fn interrupted(self) -> WebBodyFailure<'request> {
        self.reader.interrupted()
    }
}

/// Prepare only the sealed web owner and classify its known early parser errors.
pub fn prepare_bound_http_web<'request, D, M, C>(
    body: BoundWebBody<'request>,
    make_metadata: M,
    make_decoder: C,
) -> WebHttpBodyPreparation<'request, D>
where
    D: BodyDecoder,
    M: FnOnce(&BoundIngress<'request>) -> BodyMeta<'request>,
    C: FnOnce(ContentCoding) -> Result<D, DecodeFailure>,
{
    let metadata = make_metadata(body.ingress());
    match finalize_web_body_preparation(body.prepare(metadata, make_decoder)) {
        WebBodyPreparationWire::Terminal(response) => WebHttpBodyPreparation::Terminal(response),
        WebBodyPreparationWire::Handoff(WebBodyPreparation::Static(web)) => {
            WebHttpBodyPreparation::Static(web)
        }
        WebBodyPreparationWire::Handoff(WebBodyPreparation::Read(reader)) => {
            WebHttpBodyPreparation::Read(BoundWebHttpReader { reader })
        }
        WebBodyPreparationWire::Handoff(other) => WebHttpBodyPreparation::Held(other),
    }
}

/// Trusted ordinary metadata fixed together before its common parser reads any frame.
pub struct OrdinaryHttpRequestMetadata<'request, 'limits> {
    pub body: BodyMeta<'request>,
    pub policy: OrdinaryCompletionPolicy<'request, 'limits>,
}

/// Every ordinary preparation retains the same policy until its exact owning stage settles.
pub enum OrdinaryHttpBodyPreparation<'request, 'limits, D> {
    Read(BoundOrdinaryHttpReader<'request, 'limits, D>),
    Complete(BoundOrdinaryHttpRepresentation<'request, 'limits>),
    Held(BoundOrdinaryHttpHeld<'request, 'limits, D>),
}

/// preserve both the opaque pending state and the distinct non-response handoff
pub type OrdinaryBodySettlement<'request, 'limits, P, B, E> = Result<
    OrdinaryHttpBodyOutput<P, (B, OrdinaryCompletionPolicy<'request, 'limits>)>,
    OrdinaryTerminalError<E>,
>;

/// keep unresolved outcomes bound to the policy fixed at intake
fn bind_ordinary_error_policy<'request, 'limits, P, B>(
    output: OrdinaryHttpBodyOutput<B>,
    policy: OrdinaryCompletionPolicy<'request, 'limits>,
    bind_pending: impl FnOnce(B, OrdinaryCompletionPolicy<'request, 'limits>) -> P,
) -> OrdinaryHttpBodyOutput<P, (B, OrdinaryCompletionPolicy<'request, 'limits>)> {
    match output {
        OrdinaryHttpBodyOutput::Written => OrdinaryHttpBodyOutput::Written,
        OrdinaryHttpBodyOutput::TransportUnowned => OrdinaryHttpBodyOutput::TransportUnowned,
        OrdinaryHttpBodyOutput::AwaitDrain(body) => {
            OrdinaryHttpBodyOutput::AwaitDrain(bind_pending(body, policy))
        }
        OrdinaryHttpBodyOutput::Handoff(body) => OrdinaryHttpBodyOutput::Handoff((body, policy)),
    }
}

/// Own the original policy and exact ordinary reader through clean EOF.
pub struct BoundOrdinaryHttpReader<'request, 'limits, D> {
    reader: BoundOrdinaryReader<'request, D>,
    policy: OrdinaryCompletionPolicy<'request, 'limits>,
}

/// A completed ordinary representation cannot be paired with replacement policy inputs.
pub struct BoundOrdinaryHttpRepresentation<'request, 'limits> {
    representation: BoundOrdinaryRepresentation<'request>,
    policy: OrdinaryCompletionPolicy<'request, 'limits>,
}

/// Retain existing non-reader states beside their trusted policy owner.
pub struct BoundOrdinaryHttpHeld<'request, 'limits, D> {
    preparation: OrdinaryBodyPreparation<'request, D>,
    policy: OrdinaryCompletionPolicy<'request, 'limits>,
}

impl<'request, 'limits, D> BoundOrdinaryHttpHeld<'request, 'limits, D> {
    /// write an eligible preparation refusal through the existing pre-wrapper sender
    pub fn settle<S: BufferedResponseSink>(
        self,
        readiness: BodyOutputReadiness,
        wsf_status: impl FnOnce() -> WsfStatus,
        sink: &mut S,
    ) -> OrdinaryBodySettlement<
        'request,
        'limits,
        Self,
        OrdinaryBodyPreparation<'request, D>,
        S::Error,
    > {
        let Self {
            preparation,
            policy,
        } = self;
        let output = settle_ordinary_body_preparation(preparation, readiness, wsf_status, sink)?;
        // rebuild the opaque state only when drain is still pending
        Ok(bind_ordinary_error_policy(
            output,
            policy,
            |preparation, policy| Self {
                preparation,
                policy,
            },
        ))
    }
}

/// A failed ordinary reader retains the exact error owner and original policy.
pub struct BoundOrdinaryHttpReadFailure<'request, 'limits> {
    failure: BoundOrdinaryReadFailure<'request>,
    policy: OrdinaryCompletionPolicy<'request, 'limits>,
}

impl<'request, 'limits> BoundOrdinaryHttpReadFailure<'request, 'limits> {
    /// write a normalized decode error but leave framing failures with transport
    pub fn settle<S: BufferedResponseSink>(
        self,
        readiness: BodyOutputReadiness,
        wsf_status: impl FnOnce() -> WsfStatus,
        sink: &mut S,
    ) -> OrdinaryBodySettlement<'request, 'limits, Self, BoundOrdinaryReadFailure<'request>, S::Error>
    {
        let Self { failure, policy } = self;
        let output = settle_ordinary_body_read_failure(failure, readiness, wsf_status, sink)?;
        // keep every unresolved outcome with the original policy
        Ok(bind_ordinary_error_policy(
            output,
            policy,
            |failure, policy| Self { failure, policy },
        ))
    }
}

impl<'request, 'limits, D: BodyDecoder> BoundOrdinaryHttpReader<'request, 'limits, D> {
    /// pass delimited frames and consume the reader on its first refusal
    #[expect(
        clippy::result_large_err,
        reason = "the failure keeps the original policy without a second allocation"
    )]
    pub fn frame(
        mut self,
        frame: RequestBodyFrame<'_>,
    ) -> Result<Self, BoundOrdinaryHttpReadFailure<'request, 'limits>> {
        // the reader keeps the exact first failure even when transport stops
        if self.reader.frame(frame).is_err() {
            return Err(self.interrupted());
        }
        Ok(self)
    }

    /// Release one complete representation while retaining the original policy on failure.
    #[expect(
        clippy::result_large_err,
        reason = "transport failure retains the exact ordinary policy and original reader failure without another allocation"
    )]
    pub fn end(
        self,
    ) -> Result<
        BoundOrdinaryHttpRepresentation<'request, 'limits>,
        BoundOrdinaryHttpReadFailure<'request, 'limits>,
    > {
        let Self { reader, policy } = self;
        match reader.end() {
            Ok(representation) => Ok(BoundOrdinaryHttpRepresentation {
                representation,
                policy,
            }),
            Err(failure) => Err(BoundOrdinaryHttpReadFailure { failure, policy }),
        }
    }

    /// Preserve the original policy even when transport completion is interrupted.
    pub fn interrupted(self) -> BoundOrdinaryHttpReadFailure<'request, 'limits> {
        BoundOrdinaryHttpReadFailure {
            failure: self.reader.interrupted(),
            policy: self.policy,
        }
    }
}

/// Prepare the existing ordinary common JSON boundary without opening a paid or raw owner.
pub fn prepare_bound_http_ordinary<'request, 'limits, D, M, C>(
    selected: BoundHttpIngressHandoff<'request>,
    make_metadata: M,
    make_decoder: C,
) -> HttpIngressPreparation<'request, OrdinaryHttpBodyPreparation<'request, 'limits, D>, (M, C)>
where
    D: BodyDecoder,
    M: FnOnce(&BoundIngress<'request>) -> OrdinaryHttpRequestMetadata<'request, 'limits>,
    C: FnOnce(ContentCoding) -> Result<D, DecodeFailure>,
{
    // a mismatched owner retains both unopened factories and the original ingress
    let (ingress, context) = match selected.into_selected(HttpIngressHandoffOwner::Ordinary) {
        Ok(parts) => parts,
        Err(selected) => {
            return HttpIngressPreparation::Other {
                selected,
                factories: (make_metadata, make_decoder),
            };
        }
    };
    let OrdinaryHttpRequestMetadata { body, policy } = make_metadata(&ingress);
    let preparation = match prepare_ordinary_request_body(ingress, body, make_decoder) {
        OrdinaryBodyPreparation::Read(reader) => {
            OrdinaryHttpBodyPreparation::Read(BoundOrdinaryHttpReader { reader, policy })
        }
        OrdinaryBodyPreparation::Complete(representation) => {
            OrdinaryHttpBodyPreparation::Complete(BoundOrdinaryHttpRepresentation {
                representation,
                policy,
            })
        }
        preparation => OrdinaryHttpBodyPreparation::Held(BoundOrdinaryHttpHeld {
            preparation,
            policy,
        }),
    };
    HttpIngressPreparation::Selected(HttpIngressPrepared {
        preparation,
        context,
    })
}

/// Prepare the raw RevenueCat owner with its existing limiter before body framing.
pub fn prepare_bound_http_webhook<'request, D, M, R, C>(
    selected: BoundHttpIngressHandoff<'request>,
    make_meta: M,
    take_rate_slot: R,
    make_decoder: C,
) -> HttpIngressPreparation<'request, WebhookApplicationPreparation<'request, D>, (M, R, C)>
where
    D: BodyDecoder,
    M: FnOnce(&BoundIngress<'request>) -> BodyMeta<'request>,
    R: FnOnce() -> WebhookRateDecision,
    C: FnOnce(ContentCoding) -> Result<D, DecodeFailure>,
{
    // preserve the independent raw-route limiter until this exact mount is selected
    let (ingress, context) =
        match selected.into_selected(HttpIngressHandoffOwner::RevenueCatWebhook) {
            Ok(parts) => parts,
            Err(selected) => {
                return HttpIngressPreparation::Other {
                    selected,
                    factories: (make_meta, take_rate_slot, make_decoder),
                };
            }
        };
    let meta = make_meta(&ingress);
    HttpIngressPreparation::Selected(HttpIngressPrepared {
        preparation: prepare_webhook_application(ingress, meta, take_rate_slot, make_decoder),
        context,
    })
}

/// Seal native guard, address, auth and origin metadata before entering its existing parser.
pub fn prepare_bound_http_native<'request, D, M, C>(
    selected: BoundHttpIngressHandoff<'request>,
    make_metadata: M,
    make_decoder: C,
) -> HttpIngressPreparation<'request, NativeTerminalPreparation<'request, D>, (M, C)>
where
    D: BodyDecoder,
    M: FnOnce(&BoundIngress<'request>) -> NativeTerminalIntakeMetadata<'request>,
    C: FnOnce(ContentCoding) -> Result<D, DecodeFailure>,
{
    // no native metadata is derived until the sealed native owner is selected
    let (ingress, context) = match selected.into_selected(HttpIngressHandoffOwner::Native) {
        Ok(parts) => parts,
        Err(selected) => {
            return HttpIngressPreparation::Other {
                selected,
                factories: (make_metadata, make_decoder),
            };
        }
    };
    let mut metadata = make_metadata(&ingress);
    // the retained root validators are the response owner, not an independent late input
    metadata.freshness = context.freshness;
    let intake = assemble_native_terminal_intake(ingress, metadata);
    HttpIngressPreparation::Selected(HttpIngressPrepared {
        preparation: prepare_native_terminal(intake, make_decoder),
        context,
    })
}

/// Prepare the exact paid common-body owner with its fixed request-local limiter inputs.
pub fn prepare_bound_http_paid<'request, D, M, C>(
    selected: BoundHttpIngressHandoff<'request>,
    make_metadata: M,
    make_decoder: C,
) -> HttpIngressPreparation<'request, PaidTerminalPreparation<'request, D>, (M, C)>
where
    D: BodyDecoder,
    M: FnOnce(&BoundIngress<'request>) -> PaidTerminalRequestMetadata<'request>,
    C: FnOnce(ContentCoding) -> Result<D, DecodeFailure>,
{
    // paid limiter and origin inputs are fixed only after this exact top-level owner is selected
    let (ingress, context) = match selected.into_selected(HttpIngressHandoffOwner::Paid) {
        Ok(parts) => parts,
        Err(selected) => {
            return HttpIngressPreparation::Other {
                selected,
                factories: (make_metadata, make_decoder),
            };
        }
    };
    let metadata = make_metadata(&ingress);
    let intake = assemble_paid_terminal_intake(ingress, metadata);
    HttpIngressPreparation::Selected(HttpIngressPrepared {
        preparation: prepare_paid_terminal_application(intake, make_decoder),
        context,
    })
}

/// Request-local policy metadata supplied by the same trusted ordinary adapter.
pub struct OrdinaryCompletionPolicy<'request, 'limits> {
    pub origin: OrdinaryApiOriginInput<'request>,
    pub rate: OrdinaryApiRateInput,
    pub limits: &'limits OrdinaryApiRateLimits,
    pub environment: OrdinaryRuntimeEnvironment,
}

/// complete ordinary parsing and admission only with a writable drained response
pub fn complete_bound_http_ordinary<'request, P, O>(
    selected: BoundOrdinaryHttpRepresentation<'request, '_>,
    drained: DrainedBodyOutput,
    parser: &mut P,
    mut status: impl FnMut() -> WsfStatus,
    output: &mut O,
) -> Result<NonAdminOrdinaryIntake<'request, P::Decoded>, OrdinaryTerminalError<O::Error>>
where
    P: OrdinaryCommonJsonDecoder,
    O: super::buffered_response_writer::BufferedResponseSink,
{
    use OrdinaryTerminalError as Error;
    let BoundOrdinaryHttpRepresentation {
        representation,
        policy,
    } = selected;
    // common parser failure precedes origin, quota, or application effects
    let decoded = match representation.decode(parser) {
        Ok(decoded) => decoded,
        Err(failure) => {
            let (ingress, response) = failure
                .finalize(drained, &mut status)
                .map_err(Error::Wire)?;
            response
                .write(ingress.selection().strict_transport_security, output)
                .map_err(Error::Output)?;
            return Ok(NonAdminOrdinaryIntake::Written);
        }
    };
    // apply the ordinary minute quota only when cors and both origin guards delegated
    let dispatch = decoded
        .admit_with_options(
            policy.origin,
            policy.rate,
            policy.limits,
            OrdinaryOptionsAdmission::ContinueNonpaid,
            &mut status,
        )
        .map_err(Error::Wire)?;
    // close only the options responses that end before downstream routing
    let Some(dispatch) = settle_ordinary_preflight(dispatch, drained, &mut status, output)? else {
        return Ok(NonAdminOrdinaryIntake::Written);
    };
    execute_nonadmin_ordinary_root_intake(dispatch, policy.environment, status, output)
}

#[cfg(test)]
#[path = "http_ingress_root_web_tests.rs"]
mod web_tests;

#[cfg(test)]
#[path = "http_ingress_root_ordinary_tests.rs"]
mod ordinary_body_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::{
        body_decode_stream::DecodedChunks,
        body_policy::DeclaredLength,
        buffered_response_writer::{
            BufferedHeaderName,
            tests::{Event, Sink, production_security_suffix},
        },
        coordinated_readiness::ReadinessCoordinator,
        early_policy::PeerTransport,
        framed_request_body::BodyErrorOutput,
        freshness::Freshness,
        http_ingress_root_application::{HttpIngressRootOutcome, execute_http_ingress_root},
        http_security::HttpSecurityPolicy,
        ingress_dispatch::IngressRequest,
        ordinary_request_body::OrdinaryJsonDecodeFailure,
        rate_limit::{Draft8Headers, IpPartition},
    };
    use std::time::Instant;

    struct NoCodec;
    impl BodyDecoder for NoCodec {
        /// A bodyless ordinary fixture does not enter any codec.
        fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
            panic!("bodyless fixture selected decoder")
        }
        /// A bodyless ordinary fixture has no codec completion.
        fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
            panic!("bodyless fixture selected decoder")
        }
    }

    /// select a root handoff without invoking a physical transport
    fn selected_ingress(
        method: &'static str,
        target: &'static str,
    ) -> BoundHttpIngressHandoff<'static> {
        let mut sink = Sink::default();
        let outcome = execute_http_ingress_root(
            IngressRequest {
                production: true,
                transport: PeerTransport::Direct { tls: true },
                method,
                target,
                authority: Some("ferry.fyi"),
                hostname: Some("ferry.fyi"),
            },
            HttpIngressResponseContext {
                accept: Some("application/json"),
                freshness: Freshness::default(),
            },
            &HttpSecurityPolicy::default(),
            &ReadinessCoordinator::new(),
            Instant::now(),
            &mut sink,
        )
        .unwrap();
        let HttpIngressRootOutcome::Selected(selected) = outcome else {
            panic!("fixture must retain selected ingress")
        };
        assert!(production_security_suffix(&sink.events, true).is_empty());
        selected
    }

    /// Return one normal bodyless account read owner.
    fn ordinary() -> BoundHttpIngressHandoff<'static> {
        selected_ingress("GET", "/api/user")
    }

    /// The selected ordinary owner claims its actual common parser and response context.
    #[test]
    fn selected_ordinary_opens_only_its_bound_body_factory() {
        let limits = OrdinaryApiRateLimits::default();
        let result = prepare_bound_http_ordinary(
            ordinary(),
            |ingress| {
                assert_eq!(ingress.request().target, "/api/user");
                OrdinaryHttpRequestMetadata {
                    body: BodyMeta {
                        has_body: false,
                        application_json: false,
                        charset: None,
                        declared: DeclaredLength::Absent,
                        coding: ContentCoding::Identity,
                    },
                    policy: OrdinaryCompletionPolicy {
                        origin: OrdinaryApiOriginInput {
                            origin_header: None,
                            requested_method: None,
                            requested_headers: None,
                            trusted_origins: &["https://ferry.fyi"],
                        },
                        rate: OrdinaryApiRateInput {
                            partition: IpPartition::from_trusted_text("192.0.2.117").unwrap(),
                            now_ms: 117,
                            partition_digest: [1; 6],
                        },
                        limits: &limits,
                        environment: OrdinaryRuntimeEnvironment::Production,
                    },
                }
            },
            |_| -> Result<NoCodec, DecodeFailure> { panic!("bodyless fixture selected decoder") },
        );
        let HttpIngressPreparation::Selected(HttpIngressPrepared {
            preparation: OrdinaryHttpBodyPreparation::Complete(representation),
            context,
        }) = result
        else {
            panic!("ordinary parser must complete without a body")
        };
        assert_eq!(context.accept, Some("application/json"));
        // body-free requests bypass JSON and enter the existing ordinary root owner
        struct Parser;
        impl OrdinaryCommonJsonDecoder for Parser {
            type Decoded = ();

            /// The held representation has no body to parse.
            fn decode(&mut self, _: &[u8]) -> Result<(), OrdinaryJsonDecodeFailure> {
                panic!("bodyless fixture invoked parser")
            }
        }
        let mut sink = Sink::default();
        let admitted = complete_bound_http_ordinary(
            representation,
            BodyOutputReadiness::Drained
                .drained()
                .expect("fixture output"),
            &mut Parser,
            || panic!("selected read status belongs to leaf"),
            &mut sink,
        )
        .unwrap();
        let NonAdminOrdinaryIntake::Selected(selected) = admitted else {
            panic!("ordinary root must retain selected read")
        };
        assert_eq!(selected.owner(), crate::api::ordinary_nonadmin_root_application::NonAdminOrdinaryOwner::AuthenticatedRead);
        assert_eq!(
            selected.environment(),
            OrdinaryRuntimeEnvironment::Production
        );
        assert!(sink.events.is_empty());
    }

    /// A normal other owner keeps all raw-route factories unopened.
    #[test]
    fn unrelated_owner_retains_raw_route_factories_without_effects() {
        let result = prepare_bound_http_webhook(
            ordinary(),
            |_| -> BodyMeta<'static> { panic!("other owner opened raw metadata") },
            || panic!("other owner opened raw rate slot"),
            |_| -> Result<NoCodec, DecodeFailure> { panic!("other owner opened raw decoder") },
        );
        let HttpIngressPreparation::Other {
            selected,
            factories: _,
        } = result
        else {
            panic!("other owner lost its sealed handoff")
        };
        assert_eq!(selected.owner(), HttpIngressHandoffOwner::Ordinary);
        assert_eq!(selected.ingress().request().target, "/api/user");
    }

    /// a raw body refusal keeps root custody and the selected limiter through outer output
    #[test]
    fn webhook_parser_reply_keeps_root_context_and_its_rate_hit() {
        let target = "/API/SUPPORTER/REVENUECAT/WEBHOOK/SANDBOX/?id=fixture";
        let pending = prepare_bound_http_webhook(
            selected_ingress("POST", target),
            |head| {
                assert_eq!(head.request().target, target);
                BodyMeta {
                    has_body: true,
                    application_json: true,
                    charset: None,
                    declared: DeclaredLength::Decimal(262_145),
                    coding: ContentCoding::Identity,
                }
            },
            || {
                WebhookRateDecision::Allowed(Draft8Headers {
                    rate_limit: "\"revenuecat-webhook\"; r=119; t=60".into(),
                    policy: "\"revenuecat-webhook\"; q=120; w=60; pk=:fixture:".into(),
                    retry_after: None,
                })
            },
            |_| -> Result<NoCodec, DecodeFailure> { panic!("over-limit webhook opened codec") },
        );
        let HttpIngressPreparation::Selected(HttpIngressPrepared {
            preparation: WebhookApplicationPreparation::Rejected(refusal),
            context,
        }) = pending
        else {
            panic!("selected raw route must retain parser refusal");
        };
        assert_eq!(context.accept, Some("application/json"));
        assert_eq!(refusal.ingress().request().target, target);
        let mut sink = Sink::default();
        // the transport can write a bare response here but not the outer parser reply
        let BodyErrorOutput::AwaitDrain(refusal) = refusal
            .settle(
                BodyOutputReadiness::WritableBeforeDrain,
                || panic!("undrained webhook sampled status"),
                &mut sink,
            )
            .unwrap()
        else {
            panic!("outer parser refusal must wait for drain");
        };
        assert!(sink.events.is_empty());
        assert!(matches!(
            refusal.settle(
                BodyOutputReadiness::Drained,
                || WsfStatus {
                    core_ready: Some(true),
                    offline: false,
                    warming: Some(false)
                },
                &mut sink,
            ),
            Ok(BodyErrorOutput::Written)
        ));
        assert_eq!(sink.events.first(), Some(&Event::Status(413)));
        assert!(sink.events.contains(&Event::Append(
            BufferedHeaderName::RateLimit,
            "\"revenuecat-webhook\"; r=119; t=60".into()
        )));
        assert_eq!(sink.events.last(), Some(&Event::End(Some(
            br#"{"body":{"error":"payload_too_large"},"wsfStatus":{"coreReady":true,"offline":false,"warming":false}}"#.to_vec()
        ))));
    }

    /// the unmatched paid branch still passes through the global parser error owner
    #[test]
    fn unmatched_paid_head_keeps_global_parser_error_custody() {
        let target = "/api/sailing-recommendations/address-suggestions";
        let selected = selected_ingress("HEAD", target);
        assert_eq!(selected.owner(), HttpIngressHandoffOwner::Paid);
        let pending = prepare_bound_http_paid(
            selected,
            |head| {
                assert_eq!(head.request().target, target);
                PaidTerminalRequestMetadata {
                    body: BodyMeta {
                        has_body: true,
                        application_json: true,
                        charset: Some("us-ascii"),
                        declared: DeclaredLength::Decimal(2),
                        coding: ContentCoding::Identity,
                    },
                    origin: crate::http::api_policy::RequestOrigin {
                        origin_header: Some("https://untrusted.invalid"),
                        trusted_protocol: "https",
                        host_header: Some("ferry.fyi"),
                        trusted_origins: &[],
                    },
                    requested_method: None,
                    requested_headers: None,
                    trusted_partition: IpPartition::from_trusted_text("192.0.2.117").unwrap(),
                    partition_digest: [1; 6],
                }
            },
            |_| -> Result<NoCodec, DecodeFailure> { panic!("metadata refusal opened codec") },
        );
        let HttpIngressPreparation::Selected(HttpIngressPrepared {
            preparation: PaidTerminalPreparation::Refused(failure),
            context,
        }) = pending
        else {
            panic!("unmatched paid head bypassed the global parser");
        };
        assert_eq!(context.accept, Some("application/json"));
        assert_eq!(failure.ingress().request().target, target);
        let mut sink = Sink::default();
        // a route-local early write does not authorize the parser response
        let BodyErrorOutput::AwaitDrain(failure) = failure
            .settle(
                BodyOutputReadiness::WritableBeforeDrain,
                || panic!("undrained paid body sampled wsf"),
                &mut sink,
            )
            .unwrap()
        else {
            panic!("paid parser response must wait for drain");
        };
        assert!(sink.events.is_empty());
        assert!(matches!(
            failure.settle(
                BodyOutputReadiness::Drained,
                || WsfStatus {
                    core_ready: Some(true),
                    offline: false,
                    warming: Some(false)
                },
                &mut sink,
            ),
            Ok(BodyErrorOutput::Written)
        ));
        assert_eq!(sink.events.first(), Some(&Event::Status(415)));
        assert_eq!(sink.events.last(), Some(&Event::End(None)));
        assert!(!sink.events.iter().any(|event| matches!(
            event,
            Event::Append(
                BufferedHeaderName::RateLimit | BufferedHeaderName::RateLimitPolicy,
                _
            ) | Event::Set(BufferedHeaderName::AccessControlAllowOrigin, _)
        )));
    }

    /// Interrupted framing retains the exact policy fixed at ordinary intake.
    #[test]
    fn interrupted_ordinary_body_retains_original_policy() {
        let limits = OrdinaryApiRateLimits::default();
        let result = prepare_bound_http_ordinary(
            selected_ingress("POST", "/api/user"),
            |_| OrdinaryHttpRequestMetadata {
                body: BodyMeta {
                    has_body: true,
                    application_json: true,
                    charset: None,
                    declared: DeclaredLength::Decimal(2),
                    coding: ContentCoding::Identity,
                },
                policy: OrdinaryCompletionPolicy {
                    origin: OrdinaryApiOriginInput {
                        origin_header: Some("https://ferry.fyi"),
                        requested_method: None,
                        requested_headers: None,
                        trusted_origins: &["https://ferry.fyi"],
                    },
                    rate: OrdinaryApiRateInput {
                        partition: IpPartition::from_trusted_text("192.0.2.117").unwrap(),
                        now_ms: 117,
                        partition_digest: [1; 6],
                    },
                    limits: &limits,
                    environment: OrdinaryRuntimeEnvironment::Production,
                },
            },
            |_| -> Result<NoCodec, DecodeFailure> { panic!("identity body selected decoder") },
        );
        let HttpIngressPreparation::Selected(HttpIngressPrepared {
            preparation: OrdinaryHttpBodyPreparation::Read(reader),
            ..
        }) = result
        else {
            panic!("ordinary JSON must retain its selected reader")
        };
        let mut sink = Sink::default();
        // only the transport handoff can expose an interrupted reader's state
        let OrdinaryHttpBodyOutput::Handoff((failure, policy)) = reader
            .interrupted()
            .settle(
                BodyOutputReadiness::DrainRequired,
                || panic!("interrupted framing sampled status"),
                &mut sink,
            )
            .unwrap()
        else {
            panic!("interrupted framing must remain transport owned");
        };
        assert!(sink.events.is_empty());
        assert_eq!(failure.ingress.request().target, "/api/user");
        assert_eq!(policy.origin.origin_header, Some("https://ferry.fyi"));
        assert_eq!(policy.rate.now_ms, 117);
        assert_eq!(policy.rate.partition_digest, [1; 6]);
        assert!(std::ptr::eq(policy.limits, &limits));
        assert_eq!(policy.environment, OrdinaryRuntimeEnvironment::Production);
    }
}
