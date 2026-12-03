use std::{
    cell::Cell,
    convert::Infallible,
    future::{Future, ready},
    pin::pin,
    task::{Context, Poll, Waker},
};

use super::*;
use crate::http::{
    body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
    body_policy::{BodyMeta, ContentCoding, DeclaredLength},
    buffered_response_writer::tests::Sink,
    early_policy::PeerTransport,
    framed_request_body::RequestBodyFrame,
    ingress_dispatch::{IngressRequest, dispatch_bound},
    ordinary_ingress_policy::{
        OrdinaryApiOriginInput, OrdinaryApiRateInput, OrdinaryApiRateLimits,
    },
    ordinary_request_body::{
        BoundOrdinaryRepresentation, OrdinaryBodyPreparation, OrdinaryCommonJsonDecoder,
        OrdinaryJsonDecodeFailure, prepare_ordinary_request_body,
    },
    rate_limit::IpPartition,
};

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// Reject codec work because every fixture representation is identity encoded.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("identity composition fixture selected a codec")
    }

    /// Reject codec completion because identity input bypasses the codec.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("identity composition fixture selected codec completion")
    }
}

struct Parser;

impl OrdinaryCommonJsonDecoder for Parser {
    type Decoded = ();

    /// Return one inert common JSON root after bounded framing completes.
    fn decode(&mut self, _: &[u8]) -> Result<(), OrdinaryJsonDecodeFailure> {
        Ok(())
    }
}

/// Complete ordinary framing and policy for one actual registered POST.
fn parsed<'request>(
    production: bool,
    target: &'request str,
) -> OrdinaryParsedDispatch<'request, ()> {
    let bytes = b"{}";
    let ingress = dispatch_bound(IngressRequest {
        production,
        transport: PeerTransport::Direct { tls: true },
        method: "POST",
        target,
        authority: Some("ferry.fyi"),
        hostname: production.then_some("ferry.fyi"),
    });
    let OrdinaryBodyPreparation::Read(mut reader) = prepare_ordinary_request_body(
        ingress,
        BodyMeta {
            has_body: true,
            application_json: true,
            charset: None,
            declared: DeclaredLength::Decimal(bytes.len() as u64),
            coding: ContentCoding::Identity,
        },
        |_| -> Result<NoCodec, DecodeFailure> { panic!("identity input needs no codec") },
    ) else {
        panic!("ordinary composition fixture needs its common reader")
    };
    reader.frame(RequestBodyFrame::Data(bytes)).unwrap();
    let representation: BoundOrdinaryRepresentation<'request> = reader
        .end()
        .unwrap_or_else(|_| panic!("fixture body must finish"));
    representation
        .decode(&mut Parser)
        .unwrap_or_else(|_| panic!("fixture parser must succeed"))
        .admit(
            OrdinaryApiOriginInput {
                origin_header: None,
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.119").unwrap(),
                now_ms: 119,
                partition_digest: [1, 1, 9, 1, 1, 9],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("admitted composition fixture sampled status"),
        )
        .unwrap()
}

/// Produce one real held preflight for the public exposure registration.
fn preflight() -> OrdinaryParsedDispatch<'static, ()> {
    let ingress = dispatch_bound(IngressRequest {
        production: true,
        transport: PeerTransport::Direct { tls: true },
        method: "OPTIONS",
        target: "/api/ads/exposures",
        authority: Some("ferry.fyi"),
        hostname: Some("ferry.fyi"),
    });
    let OrdinaryBodyPreparation::Complete(representation) = prepare_ordinary_request_body(
        ingress,
        BodyMeta {
            has_body: false,
            application_json: false,
            charset: None,
            declared: DeclaredLength::Absent,
            coding: ContentCoding::Identity,
        },
        |_| -> Result<NoCodec, DecodeFailure> { panic!("bodyless preflight needs no codec") },
    ) else {
        panic!("ordinary preflight must complete without a body")
    };
    representation
        .decode(&mut Parser)
        .unwrap_or_else(|_| panic!("fixture parser must succeed"))
        .admit(
            OrdinaryApiOriginInput {
                origin_header: Some("https://ferry.fyi"),
                requested_method: Some("POST"),
                requested_headers: None,
                trusted_origins: &["https://ferry.fyi"],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.120").unwrap(),
                now_ms: 120,
                partition_digest: [1, 2, 0, 1, 2, 0],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("held preflight sampled status"),
        )
        .unwrap()
}

/// Poll one source-only future that performs no physical I/O.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("inert ads/development composition unexpectedly pending"),
    }
}

struct ExposureFixture<'flag> {
    ran: &'flag Cell<bool>,
}

impl sealed::Bundle for ExposureFixture<'_> {}

impl<'request, T, O> OrdinaryAdsDevelopmentTerminalBundle<'request, T, O> for ExposureFixture<'_>
where
    O: BufferedResponseSink,
{
    const FAMILY: OrdinaryAdsDevelopmentFamily = OrdinaryAdsDevelopmentFamily::AdExposure;
    type Completion = ();
    type Error = Infallible;

    /// Record exact selected execution without invoking physical effects.
    fn run_selected(
        self,
        _: OrdinaryAdsDevelopmentSelectionProof,
        _: OrdinaryParsedDispatch<'request, T>,
        _: OrdinaryRuntimeEnvironment,
        _: Freshness<'_>,
        _: &mut O,
    ) -> impl Future<Output = Result<(), Infallible>> {
        self.ran.set(true);
        ready(Ok(()))
    }
}

struct DevelopmentFixture<'flag> {
    ran: &'flag Cell<bool>,
}

impl sealed::Bundle for DevelopmentFixture<'_> {}

impl<'request, T, O> OrdinaryAdsDevelopmentTerminalBundle<'request, T, O> for DevelopmentFixture<'_>
where
    O: BufferedResponseSink,
{
    const FAMILY: OrdinaryAdsDevelopmentFamily = OrdinaryAdsDevelopmentFamily::DevelopmentAlert;
    type Completion = ();
    type Error = Infallible;

    /// Record exact selected development execution without cache or output effects.
    fn run_selected(
        self,
        _: OrdinaryAdsDevelopmentSelectionProof,
        _: OrdinaryParsedDispatch<'request, T>,
        _: OrdinaryRuntimeEnvironment,
        _: Freshness<'_>,
        _: &mut O,
    ) -> impl Future<Output = Result<(), Infallible>> {
        self.ran.set(true);
        ready(Ok(()))
    }
}

/// The generated registrations map to the exact public-ad and development families.
#[test]
fn selects_all_four_canonical_terminal_families() {
    for (production, target, environment, expected) in [
        (
            true,
            "/api/ads/exposures",
            OrdinaryRuntimeEnvironment::Production,
            OrdinaryAdsDevelopmentFamily::AdExposure,
        ),
        (
            true,
            "/api/ads/measure",
            OrdinaryRuntimeEnvironment::Production,
            OrdinaryAdsDevelopmentFamily::AdMeasure,
        ),
        (
            true,
            "/api/ads/click",
            OrdinaryRuntimeEnvironment::Production,
            OrdinaryAdsDevelopmentFamily::AdClick,
        ),
        (
            false,
            "/api/debug/alert",
            OrdinaryRuntimeEnvironment::Development,
            OrdinaryAdsDevelopmentFamily::DevelopmentAlert,
        ),
    ] {
        assert_eq!(
            select_ordinary_ads_development_family(&parsed(production, target), environment),
            Some(expected)
        );
    }
}

/// A different exact family retains its unopened request-local async factory.
#[test]
fn unrelated_family_never_opens_request_local_factory() {
    let called = Cell::new(false);
    let ran = Cell::new(false);
    let mut sink = Sink::default();
    let outcome = settle(execute_ordinary_ads_development_composition_terminal(
        parsed(true, "/api/ads/exposures"),
        OrdinaryRuntimeEnvironment::Production,
        async |_| {
            called.set(true);
            Ok::<_, Infallible>(DevelopmentFixture { ran: &ran })
        },
        Freshness::default(),
        &mut sink,
    ))
    .unwrap();
    assert!(matches!(
        outcome,
        OrdinaryAdsDevelopmentCompositionOutcome::Other { .. }
    ));
    assert!(!called.get());
    assert!(!ran.get());
    assert!(sink.events.is_empty());
}

/// A held preflight retains its parser owner and never opens authentication sidecars.
#[test]
fn held_preflight_retains_unopened_factory() {
    let called = Cell::new(false);
    let ran = Cell::new(false);
    let mut sink = Sink::default();
    let outcome = settle(execute_ordinary_ads_development_composition_terminal(
        preflight(),
        OrdinaryRuntimeEnvironment::Production,
        async |_| {
            called.set(true);
            Ok::<_, Infallible>(ExposureFixture { ran: &ran })
        },
        Freshness::default(),
        &mut sink,
    ))
    .unwrap();
    let OrdinaryAdsDevelopmentCompositionOutcome::Other { dispatch, .. } = outcome else {
        panic!("held preflight lost its unopened factory")
    };
    assert!(matches!(
        dispatch,
        OrdinaryParsedDispatch::PreflightHeld { .. }
    ));
    assert!(!called.get());
    assert!(!ran.get());
    assert!(sink.events.is_empty());
}

/// An intake error keeps the exact admitted request and performs no terminal work.
#[test]
fn intake_failure_retains_original_admitted_request() {
    let mut sink = Sink::default();
    let outcome = settle(execute_ordinary_ads_development_composition_terminal(
        parsed(true, "/api/ads/exposures"),
        OrdinaryRuntimeEnvironment::Production,
        async |_| Err::<ExposureFixture<'_>, _>("intake"),
        Freshness::default(),
        &mut sink,
    ));
    let Err(OrdinaryAdsDevelopmentCompositionError::Intake { dispatch, error }) = outcome else {
        panic!("intake failure must retain its admitted request")
    };
    let OrdinaryParsedDispatch::Admitted(request) = dispatch else {
        panic!("intake failure lost admitted parser custody")
    };
    assert_eq!(request.ingress().request().target, "/api/ads/exposures");
    assert_eq!(error, "intake");
    assert!(sink.events.is_empty());
}

/// Exact family selection invokes one bundle once after its factory settles.
#[test]
fn exact_family_invokes_selected_bundle_once() {
    let called = Cell::new(false);
    let ran = Cell::new(false);
    let mut sink = Sink::default();
    let outcome = settle(execute_ordinary_ads_development_composition_terminal(
        parsed(false, "/api/debug/alert"),
        OrdinaryRuntimeEnvironment::Development,
        async |_| {
            called.set(true);
            Ok::<_, Infallible>(DevelopmentFixture { ran: &ran })
        },
        Freshness::default(),
        &mut sink,
    ))
    .unwrap();
    assert!(matches!(
        outcome,
        OrdinaryAdsDevelopmentCompositionOutcome::Completed(())
    ));
    assert!(called.get());
    assert!(ran.get());
    assert!(sink.events.is_empty());
}
