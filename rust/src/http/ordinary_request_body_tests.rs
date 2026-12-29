use super::*;
use crate::{
    api::{
        ordinary_application_dispatch::{
            OrdinaryApplicationFamily, OrdinaryApplicationSelection, select_ordinary_application,
        },
        ordinary_intake_terminal::execute_ordinary_intake_terminal,
    },
    http::{
        body_decode_stream::DecodedChunks,
        body_policy::DeclaredLength,
        buffered_response_writer::{
            BufferedHeaderName as Name,
            tests::{Event, Sink},
        },
        early_policy::PeerTransport,
        framed_request_body::BodyOutputReadiness,
        ingress_dispatch::{IngressRequest, dispatch_bound},
        ordinary_ingress_policy::OrdinaryApiLimitOverrides,
        rate_limit::IpPartition,
    },
};

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// Identity fixtures must never need a codec.
    fn feed(&mut self, _input: &[u8], _sink: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("identity fixture constructed a codec");
    }

    /// Identity fixtures finish directly through their bounded representation.
    fn finish(self, _sink: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("identity fixture constructed a codec");
    }
}

/// Reject creation of a physical codec for identity fixtures.
fn no_codec(_coding: ContentCoding) -> Result<NoCodec, DecodeFailure> {
    panic!("unexpected codec creation");
}

struct Parser {
    calls: usize,
    refuse: bool,
}

impl OrdinaryCommonJsonDecoder for Parser {
    type Decoded = String;

    /// Observe exactly the normal admitted fixture byte representation.
    fn decode(&mut self, bytes: &[u8]) -> Result<Self::Decoded, OrdinaryJsonDecodeFailure> {
        self.calls += 1;
        assert_eq!(bytes, b"{\"fixture\":true}");
        // model only the physical parser's fixed source error classification
        if self.refuse {
            Err(OrdinaryJsonDecodeFailure::InvalidRequest)
        } else {
            Ok("decoded-fixture".into())
        }
    }
}

/// Construct a normal sealed ingress without any physical listener.
fn bound<'a>(method: &'a str, target: &'a str) -> BoundIngress<'a> {
    dispatch_bound(IngressRequest {
        production: false,
        transport: PeerTransport::Direct { tls: true },
        method,
        target,
        authority: Some("ferry.fyi"),
        hostname: None,
    })
}

/// Return the exact identity JSON body metadata for the normal fixture.
fn body_meta() -> BodyMeta<'static> {
    BodyMeta {
        has_body: true,
        application_json: true,
        charset: None,
        declared: DeclaredLength::Decimal(16),
        coding: ContentCoding::Identity,
    }
}

/// Return actual unselected-media facts for a normal GET or preflight.
fn empty_meta() -> BodyMeta<'static> {
    BodyMeta {
        has_body: false,
        application_json: false,
        charset: None,
        declared: DeclaredLength::Absent,
        coding: ContentCoding::Identity,
    }
}

/// One inert trusted runtime origin and partition observation.
fn origin() -> OrdinaryApiOriginInput<'static> {
    OrdinaryApiOriginInput {
        origin_header: Some("https://ferry.fyi"),
        requested_method: None,
        requested_headers: None,
        trusted_origins: &[],
    }
}

/// One already-selected trusted partition and clock.
fn rate() -> OrdinaryApiRateInput {
    OrdinaryApiRateInput {
        partition: IpPartition::from_trusted_text("192.0.2.10").unwrap(),
        now_ms: 1000,
        partition_digest: [0; 6],
    }
}

/// Stable final WSF status for ordinary terminal fixtures.
fn status() -> WsfStatus {
    WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    }
}

/// Read and finish the actual framed identity representation in one normal request.
fn complete_ads() -> BoundOrdinaryRepresentation<'static> {
    complete_at("/api/ads/exposures")
}

/// Read a complete fixture using the selected ordinary parser for its actual path.
fn complete_at(target: &'static str) -> BoundOrdinaryRepresentation<'static> {
    let OrdinaryBodyPreparation::Read(mut reader) =
        prepare_ordinary_request_body(bound("POST", target), body_meta(), no_codec)
    else {
        panic!("normal ads body not admitted");
    };
    reader
        .frame(RequestBodyFrame::Data(b"{\"fixture\":"))
        .unwrap();
    reader.frame(RequestBodyFrame::Data(b"true}")).unwrap();
    match reader.end() {
        Ok(complete) => complete,
        Err(_) => panic!("normal body framing did not finish"),
    }
}

// The actual parser must finish before the common quota and canonical handler bind.
#[test]
fn admitted_body_binds_the_same_ordinary_handler() {
    let mut parser = Parser {
        calls: 0,
        refuse: false,
    };
    let decoded = complete_ads()
        .decode(&mut parser)
        .unwrap_or_else(|_| panic!("fixture parse failed"));
    let limits = OrdinaryApiRateLimits::default();
    let OrdinaryParsedDispatch::Admitted(admitted) = decoded
        .admit(origin(), rate(), &limits, || {
            panic!("admitted request sampled status")
        })
        .unwrap()
    else {
        panic!("normal ads request not admitted");
    };
    assert_eq!(parser.calls, 1);
    assert_eq!(admitted.body().map(String::as_str), Some("decoded-fixture"));
    assert_eq!(admitted.class, ApiClass::AdMeasurement);
    assert!(admitted.rate_headers.is_some());
    let resolution = admitted.resolution(OrdinaryRuntimeEnvironment::Other);
    let OrdinaryApplicationSelection::Route(selected) = select_ordinary_application(&resolution)
    else {
        panic!("canonical ads route missing");
    };
    assert_eq!(selected.family(), OrdinaryApplicationFamily::Ads);
}

// A parser failure cannot consume the ordinary quota or produce a handler.
#[test]
fn parser_failure_precedes_quota_and_terminal_response() {
    let mut parser = Parser {
        calls: 0,
        refuse: true,
    };
    let failure = match complete_ads().decode(&mut parser) {
        Err(failure) => failure,
        Ok(_) => panic!("fixed parser refusal was lost"),
    };
    assert_eq!(failure.error.status, 400);
    let (ingress, response) = failure
        .finalize(BodyOutputReadiness::Drained.drained().unwrap(), status)
        .unwrap();
    assert_eq!(ingress.request().target, "/api/ads/exposures");
    assert_eq!(response.status, 400);
    assert_eq!(response.headers.access_control_allow_origin, None);
    assert!(response.headers.rate.is_none());
    assert!(
        response
            .body
            .unwrap()
            .starts_with(b"{\"body\":{\"error\":\"invalid_request\"},\"wsfStatus\":")
    );
    let limits = OrdinaryApiRateLimits::new(OrdinaryApiLimitOverrides {
        ad_measurement: Some("1"),
        ..Default::default()
    });
    parser.refuse = false;
    let decoded = complete_ads()
        .decode(&mut parser)
        .unwrap_or_else(|_| panic!("fixture parse failed"));
    assert!(matches!(
        decoded.admit(origin(), rate(), &limits, status).unwrap(),
        OrdinaryParsedDispatch::Admitted(_)
    ));
    let decoded = complete_ads()
        .decode(&mut parser)
        .unwrap_or_else(|_| panic!("fixture parse failed"));
    let OrdinaryParsedDispatch::Terminal { ingress, response } =
        decoded.admit(origin(), rate(), &limits, status).unwrap()
    else {
        panic!("next ordinary request must reach exact quota refusal");
    };
    assert_eq!(response.status, 429);
    assert_eq!(response.headers.retry_after_seconds(), Some(60));
    assert!(
        response
            .body
            .as_ref()
            .unwrap()
            .starts_with(b"{\"body\":{\"error\":\"rate_limited\"},")
    );
    let mut sink = Sink::default();
    let body = response.body.clone();
    assert!(
        execute_ordinary_intake_terminal(
            OrdinaryParsedDispatch::<String>::Terminal { ingress, response },
            OrdinaryRuntimeEnvironment::Other,
            || panic!("already finalized terminal sampled status again"),
            &mut sink,
        )
        .unwrap()
        .is_none()
    );
    assert_eq!(sink.events.first(), Some(&Event::Status(429)));
    assert!(
        sink.events
            .contains(&Event::Set(Name::RetryAfter, "60".into()))
    );
    assert_eq!(sink.events.last(), Some(&Event::End(body)));
    assert_eq!(parser.calls, 3);
}

// An ordinary no-body request preserves true parser fallthrough and the GET owner.
#[test]
fn parser_fallthrough_and_preflight_remain_distinct() {
    let mut parser = Parser {
        calls: 0,
        refuse: false,
    };
    let limits = OrdinaryApiRateLimits::default();
    let OrdinaryBodyPreparation::Complete(complete) =
        prepare_ordinary_request_body(bound("GET", "/api/terminals"), empty_meta(), no_codec)
    else {
        panic!("normal GET should have no parsed body");
    };
    let decoded = complete
        .decode(&mut parser)
        .unwrap_or_else(|_| panic!("no-body parse"));
    let OrdinaryParsedDispatch::Admitted(admitted) = decoded
        .admit(origin(), rate(), &limits, || panic!("GET sampled status"))
        .unwrap()
    else {
        panic!("normal read not admitted");
    };
    assert!(admitted.body().is_none());
    assert_eq!(admitted.class, ApiClass::AnonymousRead);
    let OrdinaryBodyPreparation::Complete(complete) =
        prepare_ordinary_request_body(bound("OPTIONS", "/api/terminals"), empty_meta(), no_codec)
    else {
        panic!("preflight no-body boundary");
    };
    let decoded = complete
        .decode(&mut parser)
        .unwrap_or_else(|_| panic!("no-body parse"));
    let dispatch = decoded
        .admit(origin(), rate(), &limits, || {
            panic!("held preflight sampled status")
        })
        .unwrap();
    let mut sink = Sink::default();
    assert!(matches!(
        execute_ordinary_intake_terminal(
            dispatch,
            OrdinaryRuntimeEnvironment::Other,
            || panic!("held preflight sampled status during output"),
            &mut sink
        )
        .unwrap(),
        Some(OrdinaryParsedDispatch::PreflightHeld { .. })
    ));
    assert!(sink.events.is_empty());
    assert_eq!(parser.calls, 0);
}

// Paid requests and nonordinary mounts keep their existing independent parser owners.
#[test]
fn independent_owners_never_enter_common_nonpaid_decoder() {
    assert!(matches!(
        prepare_ordinary_request_body(
            bound("POST", "/api/sailing-recommendations/v2"),
            body_meta(),
            no_codec
        ),
        OrdinaryBodyPreparation::PaidOwner(_)
    ));
    assert!(matches!(
        prepare_ordinary_request_body(bound("GET", "/healthz"), empty_meta(), no_codec),
        OrdinaryBodyPreparation::NotOrdinary(_)
    ));
}

// Interrupted ordinary transport cannot release JSON bytes or an application permit.
#[test]
fn interrupted_transport_has_no_complete_body() {
    let OrdinaryBodyPreparation::Read(mut reader) =
        prepare_ordinary_request_body(bound("POST", "/api/ads/exposures"), body_meta(), no_codec)
    else {
        panic!("normal ads body not admitted");
    };
    reader
        .frame(RequestBodyFrame::Data(b"{\"fixture\":"))
        .unwrap();
    assert!(reader.end().is_err());
}

/// The pre-wrapper OTA parse refusal is bare and does not sample WSF state.
#[test]
fn ota_parser_failure_keeps_raw_error_protocol() {
    let mut parser = Parser {
        calls: 0,
        refuse: true,
    };
    let failure = match complete_at("/api/ota/manifest").decode(&mut parser) {
        Err(failure) => failure,
        Ok(_) => panic!("fixture parser refusal lost"),
    };
    let (ingress, response) = failure
        .finalize(BodyOutputReadiness::Drained.drained().unwrap(), || {
            panic!("bare OTA error sampled WSF state")
        })
        .unwrap();
    assert_eq!(ingress.request().target, "/api/ota/manifest");
    assert_eq!(response.status, 400);
    assert_eq!(
        response.body.as_deref(),
        Some(br#"{"error":"invalid_request"}"#.as_slice())
    );
    assert_eq!(response.headers.cache.cache_control, Some("no-store"));
    assert_eq!(response.headers.cache.cdn_cache_control, None);
    assert_eq!(response.headers.cache.surrogate_control, None);
    assert_eq!(response.headers.access_control_allow_origin, None);
    assert!(response.headers.rate.is_none());
}

/// admit a bodyless request with matching transport and runtime environments.
fn admit_root_fixture(
    method: &'static str,
    target: &'static str,
    environment: OrdinaryRuntimeEnvironment,
) -> BoundOrdinaryApplicationRequest<'static, String> {
    let ingress = dispatch_bound(IngressRequest {
        production: environment == OrdinaryRuntimeEnvironment::Production,
        transport: PeerTransport::Direct { tls: true },
        method,
        target,
        authority: Some("ferry.fyi"),
        hostname: None,
    });
    let OrdinaryBodyPreparation::Complete(complete) =
        prepare_ordinary_request_body(ingress, empty_meta(), no_codec)
    else {
        panic!("bodyless root fixture not admitted")
    };
    let mut parser = Parser {
        calls: 0,
        refuse: true,
    };
    let decoded = complete
        .decode(&mut parser)
        .unwrap_or_else(|_| panic!("bodyless parser did not fall through"));
    let OrdinaryParsedDispatch::Admitted(request) = decoded
        .admit(origin(), rate(), &OrdinaryApiRateLimits::default(), || {
            panic!("normal admission sampled WSF")
        })
        .unwrap()
    else {
        panic!("ordinary root admission failed")
    };
    assert_eq!(parser.calls, 0);
    request
}

/// The exact API root reaches the original body-first not-found sender after outer admission.
#[test]
fn ordinary_root_not_found_keeps_exact_wire() {
    use crate::api::ordinary_ingress_policy_wire::{
        OrdinaryTopLevelNotFound, finalize_ordinary_top_level_not_found,
    };
    let OrdinaryTopLevelNotFound::Terminal(get) = finalize_ordinary_top_level_not_found(
        admit_root_fixture("GET", "/api", OrdinaryRuntimeEnvironment::Other),
        OrdinaryRuntimeEnvironment::Other,
        status,
    )
    .unwrap() else {
        panic!("root not-found missing")
    };
    let OrdinaryTopLevelNotFound::Terminal(head) = finalize_ordinary_top_level_not_found(
        admit_root_fixture("HEAD", "/api/", OrdinaryRuntimeEnvironment::Other),
        OrdinaryRuntimeEnvironment::Other,
        status,
    )
    .unwrap() else {
        panic!("root HEAD not-found missing")
    };
    assert_eq!(get.response.status, 404);
    assert_eq!(
        get.response.headers.access_control_allow_origin,
        Some("https://ferry.fyi")
    );
    assert!(
        get.response
            .body
            .as_deref()
            .unwrap()
            .starts_with(b"{\"body\":{\"error\":\"api_not_found\"}")
    );
    assert_eq!(head.response.etag, get.response.etag);
    assert_eq!(head.response.content_length, get.response.content_length);
    assert!(head.response.body.is_none());
}

/// The root terminal does not consume an existing child application route.
#[test]
fn ordinary_root_not_found_retains_child_owner() {
    use crate::api::ordinary_ingress_policy_wire::{
        OrdinaryTopLevelNotFound, finalize_ordinary_top_level_not_found,
    };
    let OrdinaryTopLevelNotFound::Other(request) = finalize_ordinary_top_level_not_found(
        admit_root_fixture("GET", "/api/terminals", OrdinaryRuntimeEnvironment::Other),
        OrdinaryRuntimeEnvironment::Other,
        || panic!("child request sampled root status"),
    )
    .unwrap() else {
        panic!("root terminal consumed child request")
    };
    assert_eq!(request.ingress().request().target, "/api/terminals");
}

/// bare camera reads retain the ordinary not-found envelope and head semantics.
#[test]
fn bare_camera_reads_return_structured_not_found() {
    use crate::api::ordinary_ingress_policy_wire::{
        OrdinaryTopLevelNotFound, finalize_ordinary_top_level_not_found,
    };
    let expected = br#"{"body":{"error":"api_not_found"},"wsfStatus":{"coreReady":true,"offline":false,"warming":false}}"#;
    // cover the retained environments and express path aliases
    for environment in [
        OrdinaryRuntimeEnvironment::Production,
        OrdinaryRuntimeEnvironment::Development,
        OrdinaryRuntimeEnvironment::Test,
        OrdinaryRuntimeEnvironment::Other,
    ] {
        // retain query and optional trailing slash aliases
        for target in ["/api/cameras", "/api/cameras/", "/API/CAMERAS/?ids=9164"] {
            // preserve implicit head behavior
            for method in ["GET", "HEAD"] {
                let OrdinaryTopLevelNotFound::Terminal(reply) =
                    finalize_ordinary_top_level_not_found(
                        admit_root_fixture(method, target, environment),
                        environment,
                        status,
                    )
                    .unwrap()
                else {
                    panic!("bare camera read did not finalize: {environment:?} {method} {target}")
                };
                let response = reply.response;
                assert_eq!(response.status, 404);
                assert_eq!(response.headers.cache.cache_control, Some("no-store"));
                assert_eq!(response.headers.access_control_allow_origin, Some("*"));
                assert_eq!(
                    response.headers.content_type,
                    Some("application/json; charset=utf-8")
                );
                assert!(response.headers.rate.is_some());
                assert_eq!(response.content_length, Some(expected.len()));
                // head retains representation headers without sending the body
                if method == "HEAD" {
                    assert!(response.body.is_none());
                } else {
                    assert_eq!(response.body.as_deref(), Some(expected.as_slice()));
                }
            }
        }
    }
}

/// camera children and unrelated owners keep their existing dispatch.
#[test]
fn bare_camera_not_found_preserves_other_owners() {
    use crate::api::ordinary_ingress_policy_wire::{
        OrdinaryTopLevelNotFound, finalize_ordinary_top_level_not_found,
    };
    // restrict the new terminal to the bare public read
    for (method, target) in [
        ("GET", "/api/cameras/frames?ids=9164"),
        ("GET", "/api/cameras/line-detection?ids=9164"),
        ("GET", "/api/cameras/unknown"),
        ("GET", "/api/cameras//"),
        ("POST", "/api/cameras"),
        ("GET", "/api/terminals"),
        ("GET", "/api/user"),
        ("GET", "/api/admin/users"),
    ] {
        let OrdinaryTopLevelNotFound::Other(request) = finalize_ordinary_top_level_not_found(
            admit_root_fixture(method, target, OrdinaryRuntimeEnvironment::Production),
            OrdinaryRuntimeEnvironment::Production,
            || panic!("unselected owner sampled not-found status"),
        )
        .unwrap() else {
            panic!("bare camera terminal consumed another owner")
        };
        assert_eq!(request.ingress().request().target, target);
    }
}

/// An unmatched normal top-level group receives the existing ordinary not-found envelope.
#[test]
fn ordinary_unmatched_top_level_keeps_wire() {
    use crate::api::ordinary_ingress_policy_wire::{
        OrdinaryTopLevelNotFound, finalize_ordinary_top_level_not_found,
    };
    let OrdinaryTopLevelNotFound::Terminal(reply) = finalize_ordinary_top_level_not_found(
        admit_root_fixture("GET", "/api/fixture", OrdinaryRuntimeEnvironment::Other),
        OrdinaryRuntimeEnvironment::Other,
        status,
    )
    .unwrap() else {
        panic!("unmatched top-level request not finalized")
    };
    assert_eq!(reply.response.status, 404);
    assert_eq!(
        reply.response.headers.cache.cdn_cache_control,
        Some("no-store")
    );
    assert!(
        reply
            .response
            .body
            .unwrap()
            .starts_with(b"{\"body\":{\"error\":\"api_not_found\"}")
    );
}

/// use the actual admitted root sender while preserving existing child route ownership.
#[test]
fn intake_terminal_writes_root_without_consuming_child() {
    let mut sink = Sink::default();
    assert!(
        execute_ordinary_intake_terminal(
            OrdinaryParsedDispatch::Admitted(admit_root_fixture(
                "GET",
                "/api",
                OrdinaryRuntimeEnvironment::Other,
            )),
            OrdinaryRuntimeEnvironment::Other,
            status,
            &mut sink,
        )
        .unwrap()
        .is_none()
    );
    assert_eq!(sink.events.first(), Some(&Event::Status(404)));
    assert!(
        matches!(sink.events.last(), Some(Event::End(Some(body))) if body.starts_with(b"{\"body\":{\"error\":\"api_not_found\"}"))
    );

    let mut sink = Sink::default();
    let pending = execute_ordinary_intake_terminal(
        OrdinaryParsedDispatch::Admitted(admit_root_fixture(
            "GET",
            "/api/terminals",
            OrdinaryRuntimeEnvironment::Other,
        )),
        OrdinaryRuntimeEnvironment::Other,
        || panic!("unconsumed endpoint sampled status"),
        &mut sink,
    )
    .unwrap();
    assert!(matches!(pending, Some(OrdinaryParsedDispatch::Admitted(_))));
    assert!(sink.events.is_empty());
}
