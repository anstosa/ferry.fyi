use super::*;
use crate::http::{
    body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
    body_policy::{BodyMeta, ContentCoding, DeclaredLength},
    early_policy::PeerTransport,
    ingress_dispatch::{IngressRequest, dispatch_bound},
    ordinary_ingress_policy::{
        OrdinaryApiOriginInput, OrdinaryApiRateInput, OrdinaryApiRateLimits,
    },
    ordinary_request_body::{
        OrdinaryBodyPreparation, OrdinaryCommonJsonDecoder, OrdinaryJsonDecodeFailure,
        OrdinaryParsedDispatch, prepare_ordinary_request_body,
    },
    rate_limit::IpPartition,
};

struct NoCodec;
impl BodyDecoder for NoCodec {
    /// Bodyless tests never construct a codec.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected codec")
    }
    /// Bodyless tests never finish a codec.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected codec finish")
    }
}
struct NoParser;
impl OrdinaryCommonJsonDecoder for NoParser {
    type Decoded = ();
    /// Bodyless tests fall through the common parser.
    fn decode(&mut self, _: &[u8]) -> Result<(), OrdinaryJsonDecodeFailure> {
        panic!("unexpected JSON parse")
    }
}

/// Admit normal local development requests before the child router runs.
fn admitted(
    method: &'static str,
    target: &'static str,
) -> BoundOrdinaryApplicationRequest<'static, ()> {
    let ingress = dispatch_bound(IngressRequest {
        production: false,
        transport: PeerTransport::Direct { tls: true },
        method,
        target,
        authority: Some("ferry.fyi"),
        hostname: Some("ferry.fyi"),
    });
    let OrdinaryBodyPreparation::Complete(body) = prepare_ordinary_request_body(
        ingress,
        BodyMeta {
            has_body: false,
            application_json: false,
            charset: None,
            declared: DeclaredLength::Absent,
            coding: ContentCoding::Identity,
        },
        |_| -> Result<NoCodec, DecodeFailure> { panic!("unexpected codec") },
    ) else {
        panic!("bodyless admission missing")
    };
    let decoded = body
        .decode(&mut NoParser)
        .unwrap_or_else(|_| panic!("bodyless decode failed"));
    let OrdinaryParsedDispatch::Admitted(request) = decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: Some("https://ferry.fyi"),
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.10").unwrap(),
                now_ms: 1000,
                partition_digest: [0; 6],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("admission sampled status"),
        )
        .unwrap()
    else {
        panic!("ordinary admission missing")
    };
    request
}

/// The registered guard emits its exact empty 404 before the development child router.
#[test]
fn development_head_guard_ends_with_outer_fields() {
    let OrdinaryDevelopmentGuard::End(reply) = execute_ordinary_development_guard(
        admitted("HEAD", "/api/debug/camera-detection/camera-benchmark.json"),
        OrdinaryRuntimeEnvironment::Development,
    ) else {
        panic!("development guard not selected")
    };
    assert_eq!(reply.status, 404);
    assert_eq!(reply.cache.cache_control, Some("no-store"));
    assert_eq!(reply.allow_origin, Some("https://ferry.fyi"));
    assert_eq!(reply.strict_transport_security, None);
}

/// Registered GET and unrelated routes remain with the original application owner.
#[test]
fn development_guard_leaves_other_application_paths() {
    let request = admitted("GET", "/api/debug/camera-detection/camera-benchmark.json");
    assert!(matches!(
        execute_ordinary_development_guard(request, OrdinaryRuntimeEnvironment::Development),
        OrdinaryDevelopmentGuard::Other(_)
    ));
    let request = admitted("GET", "/api/vessels");
    assert!(matches!(
        execute_ordinary_development_guard(request, OrdinaryRuntimeEnvironment::Development),
        OrdinaryDevelopmentGuard::Other(_)
    ));
}
