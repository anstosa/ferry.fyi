//! Verify the actual request selection-to-framed-reader path with inert codec ports.

use super::super::{
    api_policy::{ApiErrorCode, ErrorEnvelope},
    body_decode_stream::DecodedChunks,
    body_policy::{
        BodyMeta, DeclaredLength, NativeWireFailure, native_checkin_policy::AutomaticCheckinOutcome,
    },
    early_policy::PeerTransport,
    framed_request_body::{FramingFailure, RequestBodyFrame},
    ingress_body_handoff::BodyErrorBoundary,
    ingress_dispatch::{IngressRequest, dispatch_bound},
    native_ingress_gate::NativeBodyFreeEndpoint,
};
use super::*;

struct FixtureCodec;

impl BodyDecoder for FixtureCodec {
    /// Emit one known fragment only after the transport accepts these bytes.
    fn feed(&mut self, _input: &[u8], sink: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        sink.emit(b"{}")
    }

    /// Complete the inert validation step without further output.
    fn finish(self, _sink: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        Ok(())
    }
}

/// Construct one fully bound request from ordinary selected headers.
fn ingress<'a>(method: &'a str, target: &'a str, secure: bool) -> BoundIngress<'a> {
    dispatch_bound(IngressRequest {
        production: true,
        transport: PeerTransport::Direct { tls: secure },
        method,
        target,
        authority: Some("ferry.fyi"),
        hostname: Some("ferry.fyi"),
    })
}

/// Select one fixed synthetic body without exposing credentials.
fn head(coding: ContentCoding, length: u64) -> NativeIngressHead<'static> {
    NativeIngressHead {
        browser_origin: None,
        content_encoding: None,
        body: BodyMeta {
            has_body: true,
            application_json: true,
            charset: None,
            declared: DeclaredLength::Decimal(length),
            coding,
        },
    }
}

/// Use the production native transport and origin policy for every fixture.
fn policy() -> NativeIngressPolicy<'static> {
    NativeIngressPolicy {
        enforce_https: true,
        enforce_origin: true,
        normalized_origin: Some("https://ferry.fyi"),
    }
}

/// Native Origin is rejected before evaluating even an impossible candidate body.
#[test]
fn native_gate_precedes_any_body_reader() {
    let selected = ingress("POST", "/api/leaderboards/native/candidates", true);
    let mut head = head(ContentCoding::Gzip, 4_097);
    head.browser_origin = Some("https://untrusted.invalid");
    head.content_encoding = Some("gzip");
    assert!(matches!(
        prepare_request_body::<FixtureCodec>(&selected, head, policy(), |_| panic!("no codec")),
        RequestBodyPreparation::NativeRefused(refusal) if refusal.status == 403
    ));
}

/// Native metadata guards stay distinct from parser-owned charset refusal.
#[test]
fn native_parser_is_opened_only_for_the_guarded_candidate() {
    let selected = ingress("POST", "/api/leaderboards/native/candidates", true);
    let RequestBodyPreparation::Read(mut reader) = prepare_request_body::<FixtureCodec>(
        &selected,
        head(ContentCoding::Identity, 4),
        policy(),
        |_| panic!("identity is not encoded"),
    ) else {
        panic!("guarded native candidate must open an identity reader");
    };
    reader.frame(RequestBodyFrame::Data(b"{ } ")).unwrap();
    assert_eq!(reader.end().unwrap().bytes(), b"{ } ");
    assert!(matches!(
        prepare_request_body::<FixtureCodec>(
            &selected,
            head(ContentCoding::Identity, 4_097),
            policy(),
            |_| panic!("too large before codec")
        ),
        RequestBodyPreparation::NativeGuardBodyRefused(NativeWireFailure::Candidate {
            status: 413,
            outcome: AutomaticCheckinOutcome::PayloadTooLarge
        })
    ));
    let mut unsupported_charset = head(ContentCoding::Identity, 4);
    unsupported_charset.body.charset = Some("iso-8859-1");
    assert!(matches!(
        prepare_request_body::<FixtureCodec>(&selected, unsupported_charset, policy(), |_| panic!(
            "charset refusal constructed codec"
        )),
        RequestBodyPreparation::ParserRefused(EarlyBodyError::Native(
            NativeWireFailure::Candidate {
                status: 503,
                outcome: AutomaticCheckinOutcome::TemporarilyUnavailable
            }
        ))
    ));
}

/// Probes, transport redirects, native status and the raw webhook do not reach JSON setup.
#[test]
fn early_and_raw_routes_never_construct_json_decoders() {
    let impossible = || head(ContentCoding::Gzip, 99_999);
    // successful probe and a production redirect have separate response ownership
    for selected in [
        ingress("GET", "/healthz", false),
        ingress("POST", "/api/user", false),
    ] {
        assert!(matches!(
            prepare_request_body::<FixtureCodec>(&selected, impossible(), policy(), |_| panic!(
                "no codec"
            )),
            RequestBodyPreparation::NoParser
        ));
    }
    assert!(matches!(
        prepare_request_body::<FixtureCodec>(
            &ingress("GET", "/api/leaderboards/native/status", true),
            impossible(),
            policy(),
            |_| panic!("no codec")
        ),
        RequestBodyPreparation::NativeBodyFree(permit) if permit.endpoint() == NativeBodyFreeEndpoint::Status
    ));
    assert!(matches!(
        prepare_request_body::<FixtureCodec>(
            &ingress("POST", "/api/supporter/revenuecat/webhook/production", true),
            impossible(),
            policy(),
            |_| panic!("owned by raw router")
        ),
        RequestBodyPreparation::WebhookOwned
    ));
}

/// Preserve bare OTA errors and standard non-JSON fallthrough before codec effects.
#[test]
fn selected_ordinary_metadata_retains_early_error_owner() {
    let selected = ingress("POST", "/api/ota/latest", true);
    assert!(matches!(prepare_request_body::<FixtureCodec>(
        &selected, head(ContentCoding::Unsupported, 2), policy(), |_| panic!("unsupported coding")
    ), RequestBodyPreparation::ParserRefused(EarlyBodyError::Api(error))
        if error.envelope == ErrorEnvelope::Bare && error.code == ApiErrorCode::UnsupportedMediaType));
    let mut other = head(ContentCoding::Gzip, 2);
    other.body.application_json = false;
    assert!(matches!(
        prepare_request_body::<FixtureCodec>(&selected, other, policy(), |_| panic!(
            "unselected media"
        )),
        RequestBodyPreparation::UnselectedMedia
    ));
}

/// The chosen decoder has independent wire and decoded lengths at actual admission.
#[test]
fn ordinary_reader_uses_admitted_framing_and_coding() {
    let selected = ingress("POST", "/api/ads/exposure", true);
    let open = || {
        let RequestBodyPreparation::Read(reader) = prepare_request_body(
            &selected,
            head(ContentCoding::Gzip, 1),
            policy(),
            |coding| {
                assert_eq!(coding, ContentCoding::Gzip);
                Ok(FixtureCodec)
            },
        ) else {
            panic!("selected parser must create a reader");
        };
        reader
    };
    let mut valid = open();
    valid.frame(RequestBodyFrame::Data(b"a")).unwrap();
    assert_eq!(valid.end().unwrap().bytes(), b"{}");
    assert!(matches!(
        open().end(),
        Err(RequestBodyFailure::Framing {
            boundary: BodyErrorBoundary::OrdinaryApi,
            reason: FramingFailure::LengthShort
        })
    ));
}
