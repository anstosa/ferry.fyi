//! Exercise the sealed root-to-web body composition without physical effects.

use super::*;
use crate::http::{
    body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
    body_policy::{BodyMeta, ContentCoding, DeclaredLength},
    buffered_response_writer::tests::{Event, Sink, production_security_suffix},
    coordinated_readiness::ReadinessCoordinator,
    early_policy::PeerTransport,
    framed_request_body::{FramingFailure, RequestBodyFailure, RequestBodyFrame},
    freshness::{Freshness, HttpIngressResponseContext},
    http_ingress_root_application::{HttpIngressRootOutcome, execute_http_ingress_root},
    http_security::HttpSecurityPolicy,
    ingress_body_handoff::BodyErrorBoundary,
    ingress_dispatch::IngressRequest,
    ordinary_request_body::{OrdinaryCommonJsonDecoder, OrdinaryJsonDecodeFailure},
    probe_web_ingress::{BoundWebBody, WebBodyFailureKind},
    web_body_error_application::{WebBodyFailureWire, WebBodyOutput},
};
use std::time::Instant;

const ACCEPT: &str = "application/fixture+json";
const ETAG: &str = "\"sealed-root-web\"";
const JSON: &[u8] = b"{\"fixture\":true}";

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// identity fixtures must never construct a decoder
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("identity fixture selected a decoder")
    }

    /// identity fixtures must never complete a decoder
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("identity fixture selected decoder completion")
    }
}

struct FailingGzip;

impl BodyDecoder for FailingGzip {
    /// reject the first admitted compressed fragment without emitting bytes
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        Err(DecodeFailure)
    }

    /// a failed compressed stream must never reach decoder completion
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("failed gzip fixture reached decoder completion")
    }
}

struct Parser {
    calls: usize,
    failure: Option<OrdinaryJsonDecodeFailure>,
}

impl OrdinaryCommonJsonDecoder for Parser {
    type Decoded = ();

    /// observe only the complete reviewed fixture representation
    fn decode(&mut self, body: &[u8]) -> Result<(), OrdinaryJsonDecodeFailure> {
        self.calls += 1;
        assert_eq!(body, JSON);
        self.failure.map_or(Ok(()), Err)
    }
}

/// Enter the actual web body owner through the sealed root selector.
fn root_web(method: &'static str, target: &'static str) -> BoundWebBody<'static> {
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
            accept: Some(ACCEPT),
            freshness: Freshness {
                if_none_match: Some(ETAG),
                ..Freshness::default()
            },
        },
        &HttpSecurityPolicy::default(),
        &ReadinessCoordinator::new(),
        Instant::now(),
        &mut sink,
    )
    .expect("select root web owner");
    let HttpIngressRootOutcome::Web(body) = outcome else {
        panic!("fixture must retain root web ownership");
    };
    assert!(production_security_suffix(&sink.events, true).is_empty());
    assert_eq!(body.context().accept, Some(ACCEPT));
    assert_eq!(body.context().freshness.if_none_match, Some(ETAG));
    body
}

/// prepare a fixed-length reader from the root web body
fn fixed_length_reader(declared: u64) -> BoundWebHttpReader<'static, NoCodec> {
    let prepared = prepare_bound_http_web(
        root_web("POST", "/fixture"),
        |ingress| {
            assert_eq!(ingress.request().target, "/fixture");
            BodyMeta {
                has_body: true,
                application_json: true,
                charset: None,
                declared: DeclaredLength::Decimal(declared),
                coding: ContentCoding::Identity,
            }
        },
        |_| -> Result<NoCodec, DecodeFailure> { panic!("identity fixture opened decoder factory") },
    );
    let WebHttpBodyPreparation::Read(reader) = prepared else {
        panic!("valid JSON metadata must retain its bounded reader");
    };
    assert_eq!(reader.context().accept, Some(ACCEPT));
    reader
}

/// Keep consuming ownership explicit when one accepted frame succeeds.
fn accepted_frame(
    reader: BoundWebHttpReader<'static, NoCodec>,
    frame: RequestBodyFrame<'_>,
) -> BoundWebHttpReader<'static, NoCodec> {
    match reader.frame(frame) {
        Ok(reader) => reader,
        Err(_) => panic!("accepted fixture frame failed"),
    }
}

/// Metadata refusals become fixed terminals but cannot emit before transport custody settles.
#[test]
fn web_root_preparation_retains_metadata_refusal_until_drain() {
    let overlimit = prepare_bound_http_web(
        root_web("POST", "/fixture"),
        |ingress| {
            assert_eq!(ingress.request().method, "POST");
            BodyMeta {
                has_body: true,
                application_json: true,
                charset: None,
                declared: DeclaredLength::IntegerTooLarge,
                coding: ContentCoding::Identity,
            }
        },
        |_| -> Result<NoCodec, DecodeFailure> { panic!("metadata refusal opened decoder factory") },
    );
    let WebHttpBodyPreparation::Terminal(overlimit) = overlimit else {
        panic!("overlimit metadata must become a terminal response");
    };
    assert_eq!(overlimit.status(), 413);
    assert_eq!(overlimit.context().accept, Some(ACCEPT));
    let mut sink = Sink::default();
    let WebBodyOutput::AwaitDrain(overlimit) = overlimit
        .write(BodyOutputReadiness::DrainRequired, &mut sink)
        .expect("retain undrained response")
    else {
        panic!("undrained response must stay pending");
    };
    assert!(sink.events.is_empty());
    assert!(matches!(
        overlimit.write(BodyOutputReadiness::Drained, &mut sink),
        Ok(WebBodyOutput::Written)
    ));
    assert_eq!(sink.events.first(), Some(&Event::Status(413)));

    let malformed = prepare_bound_http_web(
        root_web("POST", "/fixture"),
        |_| BodyMeta {
            has_body: true,
            application_json: true,
            charset: None,
            declared: DeclaredLength::Malformed,
            coding: ContentCoding::Identity,
        },
        |_| -> Result<NoCodec, DecodeFailure> {
            panic!("malformed metadata opened decoder factory")
        },
    );
    let WebHttpBodyPreparation::Terminal(malformed) = malformed else {
        panic!("malformed metadata must become a terminal response");
    };
    assert_eq!(malformed.status(), 400);
    let mut unowned_sink = Sink::default();
    let WebBodyOutput::TransportUnowned { ingress, context } = malformed
        .write(BodyOutputReadiness::TransportUnowned, &mut unowned_sink)
        .expect("release response with transport custody")
    else {
        panic!("unowned transport must receive the original request");
    };
    assert_eq!(ingress.request().target, "/fixture");
    assert_eq!(context.freshness.if_none_match, Some(ETAG));
    assert!(unowned_sink.events.is_empty());
}

/// Valid JSON, parser rejection and transport interruption settle through distinct owners.
#[test]
fn web_root_reader_separates_valid_json_from_parser_and_transport_failure() {
    let reader = accepted_frame(
        fixed_length_reader(JSON.len() as u64),
        RequestBodyFrame::Data(&JSON[..11]),
    );
    let reader = accepted_frame(reader, RequestBodyFrame::Data(&JSON[11..]));
    let mut parser = Parser {
        calls: 0,
        failure: None,
    };
    let static_owner = reader
        .end(&mut parser)
        .unwrap_or_else(|_| panic!("valid JSON did not reach static ownership"));
    assert_eq!(parser.calls, 1);
    assert_eq!(static_owner.context().accept, Some(ACCEPT));
    assert_eq!(static_owner.context().freshness.if_none_match, Some(ETAG));

    let reader = accepted_frame(
        fixed_length_reader(JSON.len() as u64),
        RequestBodyFrame::Data(JSON),
    );
    let mut rejected = Parser {
        calls: 0,
        failure: Some(OrdinaryJsonDecodeFailure::InvalidRequest),
    };
    let Err(WebBodyFailureWire::Terminal(rejection)) = reader.end(&mut rejected) else {
        panic!("parser rejection must become its fixed terminal");
    };
    assert_eq!(rejected.calls, 1);
    assert_eq!(rejection.status(), 400);
    assert_eq!(rejection.context().accept, Some(ACCEPT));
    let mut sink = Sink::default();
    assert!(matches!(
        rejection.write(BodyOutputReadiness::TransportUnowned, &mut sink),
        Ok(WebBodyOutput::TransportUnowned { .. })
    ));
    assert!(sink.events.is_empty());

    let partial = accepted_frame(
        fixed_length_reader(JSON.len() as u64),
        RequestBodyFrame::Data(&JSON[..5]),
    );
    let interrupted = partial.interrupted();
    assert_eq!(interrupted.context.accept, Some(ACCEPT));
    assert_eq!(
        interrupted.failure,
        WebBodyFailureKind::Reader(RequestBodyFailure::Framing {
            boundary: BodyErrorBoundary::OuterDefault,
            reason: FramingFailure::Interrupted,
        })
    );
}

/// A rejected frame consumes the reader and preserves its first sticky transport failure.
#[test]
fn web_root_failed_frame_consumes_reader_before_json_parser() {
    let parser = Parser {
        calls: 0,
        failure: None,
    };
    let Err(WebBodyFailureWire::Handoff(failure)) =
        fixed_length_reader(2).frame(RequestBodyFrame::Data(b"too long"))
    else {
        panic!("length overflow must consume the reader into a transport handoff");
    };
    assert_eq!(parser.calls, 0);
    assert_eq!(failure.context.accept, Some(ACCEPT));
    assert_eq!(failure.ingress.request().target, "/fixture");
    assert_eq!(
        failure.failure,
        WebBodyFailureKind::Reader(RequestBodyFailure::Framing {
            boundary: BodyErrorBoundary::OuterDefault,
            reason: FramingFailure::LengthExceeded,
        })
    );

    let decoded = prepare_bound_http_web(
        root_web("POST", "/fixture"),
        |_| BodyMeta {
            has_body: true,
            application_json: true,
            charset: None,
            declared: DeclaredLength::Decimal(2),
            coding: ContentCoding::Gzip,
        },
        |coding| {
            assert_eq!(coding, ContentCoding::Gzip);
            Ok(FailingGzip)
        },
    );
    let WebHttpBodyPreparation::Read(decoded) = decoded else {
        panic!("admitted gzip metadata must retain its bounded reader");
    };
    let Err(WebBodyFailureWire::Terminal(decoded)) = decoded.frame(RequestBodyFrame::Data(b"ok"))
    else {
        panic!("streaming decode failure must become a fixed terminal");
    };
    assert_eq!(decoded.status(), 400);
    assert_eq!(decoded.context().accept, Some(ACCEPT));
    assert_eq!(decoded.context().freshness.if_none_match, Some(ETAG));
    let mut sink = Sink::default();
    assert!(matches!(
        decoded.write(BodyOutputReadiness::DrainRequired, &mut sink),
        Ok(WebBodyOutput::AwaitDrain(_))
    ));
    assert!(sink.events.is_empty());
}
