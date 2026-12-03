//! Verify the production-only web parser terminal without opening a transport.

use super::*;
use crate::http::{
    body_decode_stream::{BodyDecoder, BodyStreamFailure, DecodeFailure, DecodedChunks},
    body_policy::{BodyMeta, ContentCoding, DeclaredLength},
    buffered_response_writer::{
        BufferedHeaderName as Name,
        tests::{Event, Sink},
    },
    coordinated_readiness::ReadinessCoordinator,
    early_policy::PeerTransport,
    framed_request_body::{FramingFailure, RequestBodyFailure},
    freshness::{Freshness, HttpIngressResponseContext},
    ingress_body_handoff::BodyErrorBoundary,
    ingress_dispatch::{IngressRequest, dispatch_bound},
    probe_web_ingress::{
        ProbeWebIngress, WebBodyFailure, WebBodyFailureKind, WebBodyPreparation, select_probe_web,
    },
};
use std::time::Instant;

const ACCEPT: &str = "application/fixture+json";
const ETAG: &str = "\"sealed-web-body\"";

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// refuse any decoder use outside the deliberate unavailable-decoder case
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("fixture unexpectedly decoded bytes")
    }

    /// refuse any decoder completion outside the deliberate unavailable-decoder case
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("fixture unexpectedly completed a decoder")
    }
}

/// Bind distinctive negotiation fields whose values the final handler must ignore.
fn context<'a>() -> HttpIngressResponseContext<'a> {
    HttpIngressResponseContext {
        accept: Some(ACCEPT),
        freshness: Freshness {
            if_none_match: Some(ETAG),
            cache_control: Some("no-cache"),
            ..Freshness::default()
        },
    }
}

/// Select one secure production web request through the real top-level web owner.
fn selected_body<'a>(
    method: &'a str,
    target: &'a str,
) -> crate::http::probe_web_ingress::BoundWebBody<'a> {
    let ingress = dispatch_bound(IngressRequest {
        production: true,
        transport: PeerTransport::Direct { tls: true },
        method,
        target,
        authority: Some("ferry.fyi"),
        hostname: Some("ferry.fyi"),
    });
    let ProbeWebIngress::Web(body) = select_probe_web(
        ingress,
        context(),
        &ReadinessCoordinator::new(),
        Instant::now(),
    ) else {
        panic!("fixture must retain web body ownership");
    };
    body
}

/// Create the reviewed metadata or decoder failure through actual body admission.
fn preparation_terminal<'a>(
    method: &'a str,
    target: &'a str,
    status: u16,
) -> WebBodyErrorResponse<'a> {
    let (declared, coding) = match status {
        413 => (DeclaredLength::IntegerTooLarge, ContentCoding::Identity),
        415 => (DeclaredLength::Absent, ContentCoding::Unsupported),
        500 => (DeclaredLength::Absent, ContentCoding::Gzip),
        _ => panic!("unsupported preparation status"),
    };
    let preparation = selected_body(method, target).prepare::<NoCodec>(
        BodyMeta {
            has_body: true,
            application_json: true,
            charset: None,
            declared,
            coding,
        },
        |_| Err(DecodeFailure),
    );
    let WebBodyPreparationWire::Terminal(response) = finalize_web_body_preparation(preparation)
    else {
        panic!("reviewed preparation failure did not become terminal");
    };
    response
}

/// Create a completed parser failure without introducing request-derived diagnostics.
fn parser_failure<'a>(
    production: bool,
    method: &'a str,
    target: &'a str,
    status: u16,
) -> WebBodyFailure<'a> {
    WebBodyFailure {
        ingress: Box::new(dispatch_bound(IngressRequest {
            production,
            transport: PeerTransport::Direct { tls: true },
            method,
            target,
            authority: Some("ferry.fyi"),
            hostname: Some("ferry.fyi"),
        })),
        context: context(),
        failure: WebBodyFailureKind::Parser(EarlyBodyError::OuterDefault { status }),
    }
}

/// Select the status-specific production terminal used by the golden matrix.
fn terminal<'a>(method: &'a str, target: &'a str, status: u16) -> WebBodyErrorResponse<'a> {
    // metadata and decoder failures retain their actual admission path
    if matches!(status, 413 | 415 | 500) {
        return preparation_terminal(method, target, status);
    }
    let WebBodyFailureWire::Terminal(response) =
        finalize_web_body_failure(parser_failure(true, method, target, status))
    else {
        panic!("reviewed parser failure did not become terminal");
    };
    response
}

/// Decode the oracle's lowercase body hex without adding a serialization dependency.
fn decode_body_hex(value: &str) -> Option<Vec<u8>> {
    // a dash is the oracle's exact no-body marker
    if value == "-" {
        return None;
    }
    assert_eq!(value.len() % 2, 0, "body hex must contain byte pairs");
    let mut bytes = Vec::with_capacity(value.len() / 2);
    // decode every reviewed byte pair in source order
    for pair in value.as_bytes().chunks_exact(2) {
        let text = std::str::from_utf8(pair).expect("body hex must be ascii");
        bytes.push(u8::from_str_radix(text, 16).expect("body hex must be lowercase hex"));
    }
    Some(bytes)
}

/// Compare one typed set operation with the oracle's optional header cell.
fn assert_set(events: &[Event], name: Name, expected: &str) {
    let values: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            Event::Set(found, value) if *found == name => Some(value.as_str()),
            _ => None,
        })
        .collect();
    // the oracle dash means the final response has no value for this field
    if expected == "-" {
        assert!(values.is_empty(), "unexpected {name:?}: {values:?}");
    } else {
        assert_eq!(values, [expected], "wrong {name:?}");
    }
}

/// The Rust sender must remain byte-for-byte aligned with the installed Express oracle.
#[test]
fn production_error_sender_matches_installed_express_rows() {
    let rows = include_str!("web_body_error_finalhandler_rows.tsv");
    assert_eq!(rows.lines().count(), 16);
    // exercise every reviewed method, path and normalized status row
    for row in rows.lines() {
        let columns: Vec<_> = row.split('\t').collect();
        assert_eq!(columns.len(), 15, "oracle row must retain its schema");
        let [
            method,
            target,
            status,
            content_type,
            content_length,
            csp,
            nosniff,
            cache,
            cdn_cache,
            surrogate,
            hsts,
            encoding,
            language,
            range,
            body_hex,
        ] = columns.as_slice()
        else {
            panic!("oracle row destructuring changed");
        };
        let status = status.parse::<u16>().expect("oracle status");
        let response = terminal(method, target, status);
        assert_eq!(response.status(), status);
        assert_eq!(response.ingress().request().method, *method);
        assert_eq!(response.ingress().request().target, *target);
        assert_eq!(response.context().accept, Some(ACCEPT));
        assert_eq!(response.context().freshness.if_none_match, Some(ETAG));
        assert_eq!(response.context().freshness.cache_control, Some("no-cache"));

        let mut sink = Sink::default();
        assert!(matches!(
            response.write(BodyOutputReadiness::Drained, &mut sink),
            Ok(WebBodyOutput::Written)
        ));
        assert_eq!(sink.events.first(), Some(&Event::Status(status)));
        assert_eq!(
            sink.events
                .iter()
                .filter(|event| matches!(event, Event::Status(_)))
                .count(),
            1
        );
        assert_set(&sink.events, Name::ContentType, content_type);
        assert_set(&sink.events, Name::ContentLength, content_length);
        assert_set(&sink.events, Name::ContentSecurityPolicy, csp);
        assert_set(&sink.events, Name::XContentTypeOptions, nosniff);
        assert_set(&sink.events, Name::CacheControl, cache);
        assert_set(&sink.events, Name::CdnCacheControl, cdn_cache);
        assert_set(&sink.events, Name::SurrogateControl, surrogate);
        assert_set(&sink.events, Name::StrictTransportSecurity, hsts);
        // finalhandler always strips all three stale representation headers
        for (name, expected) in [
            (Name::ContentEncoding, encoding),
            (Name::ContentLanguage, language),
            (Name::ContentRange, range),
        ] {
            assert_eq!(*expected, "-");
            assert!(sink.events.contains(&Event::Remove(name)));
        }
        let expected_body = decode_body_hex(body_hex);
        assert_eq!(sink.events.last(), Some(&Event::End(expected_body.clone())));
        assert_eq!(
            sink.events
                .iter()
                .filter(|event| matches!(event, Event::End(_)))
                .count(),
            1
        );
        // neither sealed request negotiation field may enter fixed public HTML
        if let Some(body) = expected_body {
            assert!(
                !body
                    .windows(ACCEPT.len())
                    .any(|window| window == ACCEPT.as_bytes())
            );
            assert!(
                !body
                    .windows(ETAG.len())
                    .any(|window| window == ETAG.as_bytes())
            );
        }
    }
}

/// Drain and transport ownership gate every byte of an admitted terminal response.
#[test]
fn admitted_refusal_waits_for_drain_and_preserves_sealed_context() {
    const CANARY: &str = "private-body-canary";
    const TARGET: &str = "/fixture?token=private-body-canary";
    let response = terminal("GET", TARGET, 413);
    assert_eq!(response.status(), 413);
    assert_eq!(response.ingress().request().target, TARGET);
    assert_eq!(response.context().accept, Some(ACCEPT));
    let mut sink = Sink::default();
    let WebBodyOutput::AwaitDrain(response) = response
        .write(BodyOutputReadiness::DrainRequired, &mut sink)
        .expect("retain response while draining")
    else {
        panic!("undrained response must stay pending");
    };
    assert!(sink.events.is_empty());
    let WebBodyOutput::AwaitDrain(response) = response
        .write(BodyOutputReadiness::WritableBeforeDrain, &mut sink)
        .expect("early route output does not authorize a web parser reply")
    else {
        panic!("web parser reply must still wait for drain");
    };
    assert!(sink.events.is_empty());
    assert!(matches!(
        response.write(BodyOutputReadiness::Drained, &mut sink),
        Ok(WebBodyOutput::Written)
    ));
    let Event::End(Some(body)) = sink.events.last().expect("terminal body") else {
        panic!("GET terminal must end with its fixed body");
    };
    assert!(
        !body
            .windows(CANARY.len())
            .any(|window| window == CANARY.as_bytes())
    );

    let response = terminal("GET", TARGET, 413);
    let mut unowned_sink = Sink::default();
    let WebBodyOutput::TransportUnowned { ingress, context } = response
        .write(BodyOutputReadiness::TransportUnowned, &mut unowned_sink)
        .expect("return request when transport ownership is lost")
    else {
        panic!("lost transport must not retain response custody");
    };
    assert_eq!(ingress.request().target, TARGET);
    assert_eq!(context.freshness.if_none_match, Some(ETAG));
    assert!(unowned_sink.events.is_empty());
}

/// Development, unsupported status, non-web and incomplete frames retain their exact owner.
#[test]
fn unselected_failures_retain_exact_handoff() {
    let bodyless = selected_body("GET", "/fixture").prepare::<NoCodec>(
        BodyMeta {
            has_body: false,
            application_json: false,
            charset: None,
            declared: DeclaredLength::Absent,
            coding: ContentCoding::Identity,
        },
        |_| panic!("bodyless handoff must not construct a decoder"),
    );
    let WebBodyPreparationWire::Handoff(WebBodyPreparation::Static(bodyless)) =
        finalize_web_body_preparation(bodyless)
    else {
        panic!("successful parser fallthrough must retain static ownership");
    };
    assert_eq!(bodyless.context().accept, Some(ACCEPT));

    let WebBodyFailureWire::Handoff(development) =
        finalize_web_body_failure(parser_failure(false, "GET", "/fixture", 400))
    else {
        panic!("development diagnostics must remain outside the sender");
    };
    assert!(!development.ingress.request().production);
    assert_eq!(development.context.accept, Some(ACCEPT));

    let WebBodyFailureWire::Handoff(arbitrary) =
        finalize_web_body_failure(parser_failure(true, "GET", "/fixture", 418))
    else {
        panic!("unreviewed status must retain its outer owner");
    };
    assert_eq!(
        arbitrary.failure,
        WebBodyFailureKind::Parser(EarlyBodyError::OuterDefault { status: 418 })
    );

    let nonweb = parser_failure(true, "POST", "/api/user", 400);
    let WebBodyFailureWire::Handoff(nonweb) = finalize_web_body_failure(nonweb) else {
        panic!("ordinary API failure must retain its API owner");
    };
    assert_eq!(nonweb.ingress.request().target, "/api/user");

    let framing = WebBodyFailure {
        ingress: Box::new(dispatch_bound(IngressRequest {
            production: true,
            transport: PeerTransport::Direct { tls: true },
            method: "POST",
            target: "/fixture",
            authority: Some("ferry.fyi"),
            hostname: Some("ferry.fyi"),
        })),
        context: context(),
        failure: WebBodyFailureKind::Reader(RequestBodyFailure::Framing {
            boundary: BodyErrorBoundary::OuterDefault,
            reason: FramingFailure::Interrupted,
        }),
    };
    let WebBodyFailureWire::Handoff(framing) = finalize_web_body_failure(framing) else {
        panic!("incomplete framing must remain transport-owned");
    };
    assert_eq!(
        framing.failure,
        WebBodyFailureKind::Reader(RequestBodyFailure::Framing {
            boundary: BodyErrorBoundary::OuterDefault,
            reason: FramingFailure::Interrupted,
        })
    );

    let decoded = WebBodyFailure {
        ingress: Box::new(dispatch_bound(IngressRequest {
            production: true,
            transport: PeerTransport::Direct { tls: true },
            method: "POST",
            target: "/fixture",
            authority: Some("ferry.fyi"),
            hostname: Some("ferry.fyi"),
        })),
        context: context(),
        failure: WebBodyFailureKind::Reader(RequestBodyFailure::Decode(
            BodyStreamFailure::InvalidEncoding(BodyErrorBoundary::OuterDefault),
        )),
    };
    let WebBodyFailureWire::Terminal(decoded) = finalize_web_body_failure(decoded) else {
        panic!("completed decoder failure must normalize");
    };
    assert_eq!(decoded.status(), 400);
}
