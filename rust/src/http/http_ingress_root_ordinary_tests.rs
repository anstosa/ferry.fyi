//! Exercise ordinary root body custody without sockets, quotas or application handlers.

use super::*;
use crate::http::{
    api_policy::ApiClass,
    body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
    body_policy::{BodyMeta, ContentCoding, DeclaredLength},
    buffered_response_writer::{
        BufferedHeaderName as Name,
        tests::{Event, Sink, production_security_suffix},
    },
    coordinated_readiness::ReadinessCoordinator,
    early_policy::PeerTransport,
    framed_request_body::{
        BodyOutputReadiness, FramingFailure, RequestBodyFailure, RequestBodyFrame,
    },
    freshness::{Freshness, HttpIngressResponseContext},
    http_ingress_root_application::{
        BoundHttpIngressHandoff, HttpIngressHandoffOwner, HttpIngressRootOutcome,
        execute_http_ingress_root,
    },
    http_security::HttpSecurityPolicy,
    ingress_body_handoff::BodyErrorBoundary,
    ingress_dispatch::IngressRequest,
    ordinary_ingress_policy::{
        OrdinaryApiOriginInput, OrdinaryApiRateInput, OrdinaryApiRateLimits,
        OrdinaryIngressAdmission, admit_ordinary_after_parser,
    },
    ordinary_request_body::{OrdinaryCommonJsonDecoder, OrdinaryJsonDecodeFailure},
    rate_limit::IpPartition,
};
use crate::{
    api::{
        ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
        ordinary_nonadmin_root_application::{NonAdminOrdinaryIntake, NonAdminOrdinaryOwner},
        ordinary_options_auth::OrdinaryOptionsAuthMount,
    },
    contract::WsfStatus,
};
use std::{cell::Cell, time::Instant};

const TRUSTED_ORIGINS: &[&str] = &["https://ferry.fyi"];
const JSON: &[u8] = b"{\"fixture\":true}";

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// identity fixtures never construct a decoder
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("identity fixture selected a decoder")
    }

    /// identity fixtures never complete a decoder
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("identity fixture selected decoder completion")
    }
}

struct FailingGzip;

impl BodyDecoder for FailingGzip {
    /// reject the first bounded compressed fragment without releasing bytes
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        Err(DecodeFailure)
    }

    /// a rejected compressed stream must never reach completion
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("failed gzip fixture reached completion")
    }
}

struct ExactParser {
    calls: usize,
}

struct BodylessParser;

impl OrdinaryCommonJsonDecoder for BodylessParser {
    type Decoded = ();

    /// body-free options must never enter the common json decoder
    fn decode(&mut self, _: &[u8]) -> Result<(), OrdinaryJsonDecodeFailure> {
        panic!("body-free OPTIONS invoked the JSON decoder")
    }
}

struct RejectingParser {
    calls: usize,
}

impl OrdinaryCommonJsonDecoder for RejectingParser {
    type Decoded = ();

    /// reject only the exact malformed fixture after complete framing
    fn decode(&mut self, body: &[u8]) -> Result<(), OrdinaryJsonDecodeFailure> {
        self.calls += 1;
        assert_eq!(body, br#"{"private-parser-canary":"#);
        Err(OrdinaryJsonDecodeFailure::InvalidRequest)
    }
}

impl OrdinaryCommonJsonDecoder for ExactParser {
    type Decoded = ();

    /// accept only the exact joined representation once transport reaches clean EOF
    fn decode(&mut self, body: &[u8]) -> Result<(), OrdinaryJsonDecodeFailure> {
        self.calls += 1;
        assert_eq!(body, JSON);
        Ok(())
    }
}

/// select one exact ordinary owner while retaining the caller's staged root output
fn selected_ordinary_into(
    method: &'static str,
    target: &'static str,
    sink: &mut Sink,
) -> BoundHttpIngressHandoff<'static> {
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
            freshness: Freshness {
                if_none_match: Some("\"sealed-ordinary\""),
                ..Freshness::default()
            },
        },
        &HttpSecurityPolicy::default(),
        &ReadinessCoordinator::new(),
        Instant::now(),
        sink,
    )
    .expect("select ordinary owner");
    let HttpIngressRootOutcome::Selected(selected) = outcome else {
        panic!("fixture must retain ordinary ownership");
    };
    assert_eq!(selected.owner(), HttpIngressHandoffOwner::Ordinary);
    selected
}

/// select one ordinary owner and require that only global security was staged
fn selected_ordinary(
    method: &'static str,
    target: &'static str,
) -> BoundHttpIngressHandoff<'static> {
    let mut sink = Sink::default();
    let selected = selected_ordinary_into(method, target, &mut sink);
    assert!(production_security_suffix(&sink.events, true).is_empty());
    selected
}

/// Retain one inert ordinary policy that must not advance on body errors.
fn policy(limits: &OrdinaryApiRateLimits) -> OrdinaryCompletionPolicy<'static, '_> {
    OrdinaryCompletionPolicy {
        origin: OrdinaryApiOriginInput {
            origin_header: Some("https://ferry.fyi"),
            requested_method: None,
            requested_headers: None,
            trusted_origins: TRUSTED_ORIGINS,
        },
        rate: OrdinaryApiRateInput {
            partition: IpPartition::from_trusted_text("192.0.2.117").unwrap(),
            now_ms: 117,
            partition_digest: [1, 2, 3, 4, 5, 6],
        },
        limits,
        environment: OrdinaryRuntimeEnvironment::Production,
    }
}

/// retain one exact preflight header set beside the process limiter owner
fn options_policy<'limits>(
    limits: &'limits OrdinaryApiRateLimits,
    origin_header: Option<&'static str>,
    requested_method: Option<&'static str>,
    requested_headers: Option<&'static str>,
) -> OrdinaryCompletionPolicy<'static, 'limits> {
    OrdinaryCompletionPolicy {
        origin: OrdinaryApiOriginInput {
            origin_header,
            requested_method,
            requested_headers,
            trusted_origins: &["https://trusted.example", "https://partner.example"],
        },
        rate: OrdinaryApiRateInput {
            partition: IpPartition::from_trusted_text("192.0.2.117").unwrap(),
            now_ms: 117,
            partition_digest: [0x5a, 0xc5, 0xf1, 0x93, 0xcf, 0x05],
        },
        limits,
        environment: OrdinaryRuntimeEnvironment::Production,
    }
}

/// complete one already selected body-free options owner
fn complete_selected_options(
    selected: BoundHttpIngressHandoff<'static>,
    origin_header: Option<&'static str>,
    requested_method: Option<&'static str>,
    requested_headers: Option<&'static str>,
    limits: &OrdinaryApiRateLimits,
    status_samples: &Cell<usize>,
    sink: &mut Sink,
) -> NonAdminOrdinaryIntake<'static, ()> {
    let target = selected.ingress().request().target;
    let prepared = prepare_bound_http_ordinary(
        selected,
        |ingress| {
            assert_eq!(ingress.request().target, target);
            OrdinaryHttpRequestMetadata {
                body: BodyMeta {
                    has_body: false,
                    application_json: false,
                    charset: None,
                    declared: DeclaredLength::Absent,
                    coding: ContentCoding::Identity,
                },
                policy: options_policy(limits, origin_header, requested_method, requested_headers),
            }
        },
        |_| -> Result<NoCodec, DecodeFailure> { panic!("body-free OPTIONS opened a codec") },
    );
    let HttpIngressPreparation::Selected(HttpIngressPrepared {
        preparation: OrdinaryHttpBodyPreparation::Complete(representation),
        context,
    }) = prepared
    else {
        panic!("body-free OPTIONS must retain its complete representation")
    };
    assert_eq!(context.accept, Some("application/json"));
    assert_eq!(context.freshness.if_none_match, Some("\"sealed-ordinary\""));
    complete_bound_http_ordinary(
        representation,
        BodyOutputReadiness::Drained
            .drained()
            .expect("fixture output"),
        &mut BodylessParser,
        || {
            status_samples.set(status_samples.get() + 1);
            status()
        },
        sink,
    )
    .unwrap_or_else(|_| panic!("ordinary OPTIONS completion failed"))
}

/// execute one body-free options head through root selection and ordinary completion
fn complete_options(
    target: &'static str,
    origin_header: Option<&'static str>,
    requested_method: Option<&'static str>,
    requested_headers: Option<&'static str>,
    limits: &OrdinaryApiRateLimits,
    status_samples: &Cell<usize>,
    sink: &mut Sink,
) -> NonAdminOrdinaryIntake<'static, ()> {
    complete_selected_options(
        selected_ordinary("OPTIONS", target),
        origin_header,
        requested_method,
        requested_headers,
        limits,
        status_samples,
        sink,
    )
}

/// Prepare one fixed-length identity reader with its original ordinary policy.
fn identity_reader<'limits>(
    target: &'static str,
    limits: &'limits OrdinaryApiRateLimits,
) -> BoundOrdinaryHttpReader<'static, 'limits, NoCodec> {
    let prepared = prepare_bound_http_ordinary(
        selected_ordinary("POST", target),
        |ingress| {
            assert_eq!(ingress.request().target, target);
            OrdinaryHttpRequestMetadata {
                body: BodyMeta {
                    has_body: true,
                    application_json: true,
                    charset: None,
                    declared: DeclaredLength::Decimal(JSON.len() as u64),
                    coding: ContentCoding::Identity,
                },
                policy: policy(limits),
            }
        },
        |_| -> Result<NoCodec, DecodeFailure> { panic!("identity reader opened decoder factory") },
    );
    let HttpIngressPreparation::Selected(HttpIngressPrepared {
        preparation: OrdinaryHttpBodyPreparation::Read(reader),
        context,
    }) = prepared
    else {
        panic!("ordinary JSON metadata must retain its bounded reader");
    };
    assert_eq!(context.accept, Some("application/json"));
    assert_eq!(context.freshness.if_none_match, Some("\"sealed-ordinary\""));
    reader
}

/// Return one stable WSF sample for the pre-wrapper ordinary envelope.
fn status() -> WsfStatus {
    WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    }
}

/// read one sole typed header from an ordinary output
fn output_header(events: &[Event], name: Name) -> Option<&str> {
    let values: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            Event::Set(found, value) | Event::Append(found, value) if *found == name => {
                Some(value.as_str())
            }
            _ => None,
        })
        .collect();
    assert!(values.len() <= 1, "duplicate {name:?}");
    values.first().copied()
}

/// encode exact response bytes in the node oracle's lowercase hex spelling
fn lower_hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len() * 2);
    // preserve every wire byte without utf-8 normalization
    for byte in bytes {
        output.push(DIGITS[(byte >> 4) as usize] as char);
        output.push(DIGITS[(byte & 0x0f) as usize] as char);
    }
    output
}

/// resolve one exact installed node observation by its stable fixture id
fn options_oracle_row(id: &str) -> &'static str {
    include_str!("ordinary_preflight_node_oracle.tsv")
        .lines()
        .find(|row| row.split_once('\t').is_some_and(|(found, _)| found == id))
        .unwrap_or_else(|| panic!("missing ordinary options oracle row {id}"))
}

/// compare the rust-owned response projection with one installed node row
fn assert_options_oracle(id: &str, events: &[Event]) {
    let columns: Vec<_> = options_oracle_row(id).split('\t').collect();
    let [
        _,
        status,
        body_hex,
        acao,
        vary,
        methods,
        allow_headers,
        _credentials,
        content_type,
        content_length,
        cache,
        cdn,
        surrogate,
        robots,
        _permissions,
        _referrer,
        _csp,
        _xframe,
        hsts,
        _nosniff,
        rate,
        policy,
        retry,
        etag,
        _trace,
    ] = columns.as_slice()
    else {
        panic!("ordinary options oracle schema changed")
    };
    assert_eq!(
        events
            .iter()
            .filter_map(|event| match event {
                Event::Status(value) => Some(*value),
                _ => None,
            })
            .collect::<Vec<_>>(),
        [status.parse::<u16>().expect("oracle status")]
    );
    let bodies: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            Event::End(Some(value)) => Some(lower_hex(value)),
            Event::End(None) => Some("-".into()),
            _ => None,
        })
        .collect();
    assert_eq!(bodies, [(*body_hex).to_owned()]);
    let vary_values: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            Event::Vary(value) => Some(value.as_str()),
            _ => None,
        })
        .collect();
    let expected_vary = if *vary == "-" {
        Vec::new()
    } else {
        vec![*vary]
    };
    assert_eq!(vary_values, expected_vary);
    // compare every response field owned by the rust source boundary
    for (name, expected) in [
        (Name::AccessControlAllowOrigin, acao),
        (Name::AccessControlAllowMethods, methods),
        (Name::AccessControlAllowHeaders, allow_headers),
        (Name::ContentType, content_type),
        (Name::ContentLength, content_length),
        (Name::CacheControl, cache),
        (Name::CdnCacheControl, cdn),
        (Name::SurrogateControl, surrogate),
        (Name::XRobotsTag, robots),
        (Name::StrictTransportSecurity, hsts),
        (Name::RateLimit, rate),
        (Name::RateLimitPolicy, policy),
        (Name::RetryAfter, retry),
        (Name::Etag, etag),
    ] {
        assert_eq!(output_header(events, name).unwrap_or("-"), *expected);
    }
    // status, end and optional vary are the only non-header source operations
    let header_count = [
        *acao,
        *methods,
        *allow_headers,
        *content_type,
        *content_length,
        *cache,
        *cdn,
        *surrogate,
        *robots,
        *hsts,
        *rate,
        *policy,
        *retry,
        *etag,
    ]
    .into_iter()
    .filter(|value| *value != "-")
    .count();
    assert_eq!(events.len(), header_count + 2 + usize::from(*vary != "-"));
}

/// OTA refusal stays bare, waits for drain and never samples WSF or quota state.
#[test]
fn ota_metadata_refusal_waits_for_drain_without_wsf_or_quota() {
    assert!(BodyOutputReadiness::DrainRequired.drained().is_none());
    assert!(BodyOutputReadiness::TransportUnowned.drained().is_none());
    let limits = OrdinaryApiRateLimits::default();
    let prepared = prepare_bound_http_ordinary(
        selected_ordinary("POST", "/api/ota/manifest"),
        |_| OrdinaryHttpRequestMetadata {
            body: BodyMeta {
                has_body: true,
                application_json: true,
                charset: Some("us-ascii"),
                declared: DeclaredLength::Decimal(2),
                coding: ContentCoding::Identity,
            },
            policy: policy(&limits),
        },
        |_| -> Result<NoCodec, DecodeFailure> { panic!("metadata refusal opened decoder factory") },
    );
    let HttpIngressPreparation::Selected(HttpIngressPrepared {
        preparation: OrdinaryHttpBodyPreparation::Held(held),
        context,
    }) = prepared
    else {
        panic!("OTA refusal must remain held until output readiness");
    };
    assert_eq!(context.accept, Some("application/json"));
    let mut sink = Sink::default();
    let OrdinaryHttpBodyOutput::AwaitDrain(held) = held
        .settle(
            BodyOutputReadiness::DrainRequired,
            || panic!("bare OTA refusal sampled WSF"),
            &mut sink,
        )
        .unwrap_or_else(|_| panic!("hold OTA refusal"))
    else {
        panic!("undrained OTA refusal must remain pending");
    };
    assert!(sink.events.is_empty());
    assert!(matches!(
        held.settle(
            BodyOutputReadiness::Drained,
            || panic!("bare OTA refusal sampled WSF"),
            &mut sink,
        ),
        Ok(OrdinaryHttpBodyOutput::Written)
    ));
    assert_eq!(sink.events.first(), Some(&Event::Status(415)));
    assert_eq!(
        sink.events.last(),
        Some(&Event::End(Some(
            br#"{"error":"unsupported_media_type"}"#.to_vec()
        )))
    );
    assert!(!sink.events.iter().any(|event| matches!(
        event,
        Event::Append(Name::RateLimit | Name::RateLimitPolicy, _)
    )));

    let unowned = prepare_bound_http_ordinary(
        selected_ordinary("POST", "/api/ota/manifest"),
        |_| OrdinaryHttpRequestMetadata {
            body: BodyMeta {
                has_body: true,
                application_json: true,
                charset: Some("us-ascii"),
                declared: DeclaredLength::Decimal(2),
                coding: ContentCoding::Identity,
            },
            policy: policy(&limits),
        },
        |_| -> Result<NoCodec, DecodeFailure> { panic!("metadata refusal opened decoder factory") },
    );
    let HttpIngressPreparation::Selected(HttpIngressPrepared {
        preparation: OrdinaryHttpBodyPreparation::Held(unowned),
        ..
    }) = unowned
    else {
        panic!("second OTA refusal must remain held");
    };
    let mut unowned_sink = Sink::default();
    assert!(matches!(
        unowned.settle(
            BodyOutputReadiness::TransportUnowned,
            || panic!("unowned OTA refusal sampled WSF"),
            &mut unowned_sink,
        ),
        Ok(OrdinaryHttpBodyOutput::TransportUnowned)
    ));
    assert!(unowned_sink.events.is_empty());
}

/// Ads decode failure samples WSF exactly once and only after transport drain.
#[test]
fn ads_decode_frame_failure_samples_wsf_once_only_when_drained() {
    let limits = OrdinaryApiRateLimits::default();
    let prepared = prepare_bound_http_ordinary(
        selected_ordinary("POST", "/api/ads/exposures"),
        |_| OrdinaryHttpRequestMetadata {
            body: BodyMeta {
                has_body: true,
                application_json: true,
                charset: None,
                declared: DeclaredLength::Decimal(2),
                coding: ContentCoding::Gzip,
            },
            policy: policy(&limits),
        },
        |coding| {
            assert_eq!(coding, ContentCoding::Gzip);
            Ok(FailingGzip)
        },
    );
    let HttpIngressPreparation::Selected(HttpIngressPrepared {
        preparation: OrdinaryHttpBodyPreparation::Read(reader),
        ..
    }) = prepared
    else {
        panic!("ads gzip metadata must retain its bounded reader");
    };
    let Err(failure) = reader.frame(RequestBodyFrame::Data(b"ok")) else {
        panic!("invalid gzip frame must consume its reader");
    };
    let samples = Cell::new(0);
    let mut sink = Sink::default();
    let OrdinaryHttpBodyOutput::AwaitDrain(failure) = failure
        .settle(
            BodyOutputReadiness::DrainRequired,
            || {
                samples.set(samples.get() + 1);
                status()
            },
            &mut sink,
        )
        .unwrap_or_else(|_| panic!("hold decode failure"))
    else {
        panic!("undrained decode failure must remain pending");
    };
    assert_eq!(samples.get(), 0);
    assert!(sink.events.is_empty());
    assert!(matches!(
        failure.settle(
            BodyOutputReadiness::Drained,
            || {
                samples.set(samples.get() + 1);
                status()
            },
            &mut sink,
        ),
        Ok(OrdinaryHttpBodyOutput::Written)
    ));
    assert_eq!(samples.get(), 1);
    assert_eq!(sink.events.first(), Some(&Event::Status(400)));
    assert!(!sink.events.iter().any(|event| matches!(
        event,
        Event::Append(Name::RateLimit | Name::RateLimitPolicy, _)
    )));
    let Event::End(Some(body)) = sink.events.last().expect("ordinary error body") else {
        panic!("ordinary decode error must write its fixed JSON body");
    };
    assert!(body.starts_with(b"{\"body\":{\"error\":\"invalid_request\"}"));

    let reader = identity_reader("/api/ads/exposures", &limits)
        .frame(RequestBodyFrame::Data(&JSON[..11]))
        .unwrap_or_else(|_| panic!("first valid frame failed"));
    let reader = reader
        .frame(RequestBodyFrame::Data(&JSON[11..]))
        .unwrap_or_else(|_| panic!("second valid frame failed"));
    let representation = reader
        .end()
        .unwrap_or_else(|_| panic!("complete valid frames did not release JSON"));
    let mut parser = ExactParser { calls: 0 };
    let success_status_samples = Cell::new(0);
    let mut success_sink = Sink::default();
    let intake = complete_bound_http_ordinary(
        representation,
        BodyOutputReadiness::Drained
            .drained()
            .expect("fixture output"),
        &mut parser,
        || {
            success_status_samples.set(success_status_samples.get() + 1);
            status()
        },
        &mut success_sink,
    )
    .unwrap_or_else(|_| panic!("complete ordinary body did not reach its selected owner"));
    let NonAdminOrdinaryIntake::Selected(selected) = intake else {
        panic!("valid ads JSON must retain its registered application owner");
    };
    assert_eq!(parser.calls, 1);
    assert_eq!(selected.owner(), NonAdminOrdinaryOwner::PublicAds);
    assert_eq!(
        selected.environment(),
        OrdinaryRuntimeEnvironment::Production
    );
    assert_eq!(success_status_samples.get(), 0);
    assert!(success_sink.events.is_empty());
}

/// Incomplete frames retain the original head and policy without output or status sampling.
#[test]
fn incomplete_ordinary_frames_retain_original_policy_without_output() {
    let limits = OrdinaryApiRateLimits::default();
    let reader = identity_reader("/api/ads/exposures", &limits)
        .frame(RequestBodyFrame::Data(&JSON[..5]))
        .unwrap_or_else(|_| panic!("partial frame failed early"));
    let short = match reader.end() {
        Err(short) => short,
        Ok(_) => panic!("short body must not complete"),
    };
    let mut sink = Sink::default();
    let OrdinaryHttpBodyOutput::Handoff((failure, retained)) = short
        .settle(
            BodyOutputReadiness::DrainRequired,
            || panic!("short framing sampled WSF"),
            &mut sink,
        )
        .unwrap_or_else(|_| panic!("handoff short frame"))
    else {
        panic!("short framing must stay transport-owned before drain");
    };
    assert!(sink.events.is_empty());
    assert_eq!(failure.ingress.request().target, "/api/ads/exposures");
    assert_eq!(
        failure.failure,
        RequestBodyFailure::Framing {
            boundary: BodyErrorBoundary::OrdinaryApi,
            reason: FramingFailure::LengthShort,
        }
    );
    assert_eq!(retained.origin.origin_header, Some("https://ferry.fyi"));
    assert_eq!(retained.rate.now_ms, 117);
    assert_eq!(retained.rate.partition_digest, [1, 2, 3, 4, 5, 6]);
    assert!(std::ptr::eq(retained.limits, &limits));
    assert_eq!(retained.environment, OrdinaryRuntimeEnvironment::Production);
    assert!(sink.events.is_empty());

    let interrupted = identity_reader("/api/ads/exposures", &limits)
        .frame(RequestBodyFrame::Data(&JSON[..5]))
        .unwrap_or_else(|_| panic!("partial interruption frame failed early"))
        .interrupted();
    let OrdinaryHttpBodyOutput::Handoff((failure, retained)) = interrupted
        .settle(
            BodyOutputReadiness::Drained,
            || panic!("true interruption sampled WSF"),
            &mut sink,
        )
        .unwrap_or_else(|_| panic!("handoff true interruption"))
    else {
        panic!("true interruption must stay transport-owned");
    };
    assert_eq!(
        failure.failure,
        RequestBodyFailure::Framing {
            boundary: BodyErrorBoundary::OrdinaryApi,
            reason: FramingFailure::Interrupted,
        }
    );
    assert_eq!(failure.ingress.request().target, "/api/ads/exposures");
    assert!(std::ptr::eq(retained.limits, &limits));
    assert!(sink.events.is_empty());

    let unowned = identity_reader("/api/ads/exposures", &limits).interrupted();
    let mut unowned_sink = Sink::default();
    assert!(matches!(
        unowned.settle(
            BodyOutputReadiness::TransportUnowned,
            || panic!("unowned interruption sampled WSF"),
            &mut unowned_sink,
        ),
        Ok(OrdinaryHttpBodyOutput::TransportUnowned)
    ));
    assert!(unowned_sink.events.is_empty());
}

/// allowed wildcard and reflected preflights preserve exact source header order
#[test]
fn ordinary_options_allowed_wire_preserves_wildcard_and_reflection() {
    const WILDCARD_VARY: &str = "Access-Control-Request-Headers";
    const REFLECTED_VARY: &str = "Origin, Access-Control-Request-Headers";
    const EXACT_HEADERS: &str = "X-Ferry-Fixture, content-type";
    const UNTRUSTED: &str = "https://untrusted.example";
    let limits = OrdinaryApiRateLimits::default();
    let cases = [
        (
            "wildcard-anonymous-exact-headers",
            "/api/schedule",
            UNTRUSTED,
            Some("GET"),
            Some(EXACT_HEADERS),
            "*",
            WILDCARD_VARY,
        ),
        (
            "wildcard-absent-method-headers",
            "/api/schedule",
            UNTRUSTED,
            None,
            None,
            "*",
            WILDCARD_VARY,
        ),
        (
            "wildcard-empty-method-headers",
            "/api/schedule",
            UNTRUSTED,
            Some(""),
            Some(""),
            "*",
            WILDCARD_VARY,
        ),
        (
            "same-origin-protected-reflected",
            "/api/user",
            "https://ferry.fyi",
            Some("DELETE"),
            Some("Authorization"),
            "https://ferry.fyi",
            REFLECTED_VARY,
        ),
        (
            "refresh-options-before-requested-post",
            "/api/vessels/refresh",
            UNTRUSTED,
            Some("POST"),
            Some("authorization"),
            "*",
            WILDCARD_VARY,
        ),
    ];
    // both enabled cors modes close before status sampling or ordinary quota output
    for (id, target, origin, method, headers, allow_origin, vary) in cases {
        let samples = Cell::new(0);
        let mut sink = Sink::default();
        let selected = selected_ordinary_into("OPTIONS", target, &mut sink);
        assert!(production_security_suffix(&sink.events, true).is_empty());
        let intake = complete_selected_options(
            selected,
            Some(origin),
            method,
            headers,
            &limits,
            &samples,
            &mut sink,
        );
        assert!(matches!(intake, NonAdminOrdinaryIntake::Written));
        assert_eq!(samples.get(), 0);
        let mut expected = vec![
            Event::Status(204),
            Event::Set(Name::CacheControl, "no-store".into()),
            Event::Set(Name::CdnCacheControl, "no-store".into()),
            Event::Set(Name::SurrogateControl, "no-store".into()),
            Event::Set(Name::StrictTransportSecurity, "max-age=15552000".into()),
            Event::Set(Name::AccessControlAllowOrigin, allow_origin.into()),
            Event::Set(
                Name::AccessControlAllowMethods,
                "DELETE,GET,HEAD,OPTIONS,POST,PUT".into(),
            ),
        ];
        // preserve absence and empty headers without suppressing vary
        if let Some(headers) = headers.filter(|value| !value.is_empty()) {
            expected.push(Event::Set(Name::AccessControlAllowHeaders, headers.into()));
        }
        expected.extend([
            Event::Vary(vary.into()),
            Event::Set(Name::ContentLength, "0".into()),
            Event::End(None),
        ]);
        let route = production_security_suffix(&sink.events, true);
        assert_eq!(route, expected, "{id}");
        assert_options_oracle(id, route);
    }
}

/// protected options deny explicitly while neutral nonpaid preflights reach child owners
#[test]
fn ordinary_options_denial_and_continue_preserve_outer_owners() {
    let limits = OrdinaryApiRateLimits::default();
    // the nonpaid protected family uses the common error writer without quota output
    {
        let samples = Cell::new(0);
        let mut sink = Sink::default();
        let intake = complete_options(
            "/api/ads/event",
            Some("https://untrusted.example"),
            Some("POST"),
            Some("content-type"),
            &limits,
            &samples,
            &mut sink,
        );
        assert!(matches!(intake, NonAdminOrdinaryIntake::Written));
        assert_eq!(samples.get(), 1);
        assert_eq!(
            sink.events
                .iter()
                .filter(|event| matches!(event, Event::Status(403)))
                .count(),
            1
        );
        assert!(!sink.events.iter().any(|event| matches!(
            event,
            Event::Set(
                Name::AccessControlAllowOrigin
                    | Name::AccessControlAllowMethods
                    | Name::AccessControlAllowHeaders,
                _
            ) | Event::Append(Name::RateLimit | Name::RateLimitPolicy, _)
                | Event::Vary(_)
        )));
        let Event::End(Some(body)) = sink.events.last().expect("origin denial body") else {
            panic!("origin denial must write its common error envelope")
        };
        assert!(
            body.windows(b"origin_not_allowed".len())
                .any(|window| { window == b"origin_not_allowed" })
        );
        assert_options_oracle("denied-protected-ads-post", &sink.events);
    }

    // these node rows cross both origin guards before the retained child router
    for (id, target, origin, method, headers, expected_class, expected_mount) in [
        (
            "continued-requested-anonymous-ads-get",
            "/api/ads/event",
            Some("https://untrusted.example"),
            "GET",
            Some("content-type"),
            ApiClass::AdMeasurement,
            OrdinaryOptionsAuthMount::Ads,
        ),
        (
            "continued-no-origin-protected",
            "/api/user",
            None,
            "DELETE",
            None,
            ApiClass::Authenticated,
            OrdinaryOptionsAuthMount::User,
        ),
        (
            "continued-empty-origin-protected",
            "/api/user",
            Some(""),
            "DELETE",
            None,
            ApiClass::Authenticated,
            OrdinaryOptionsAuthMount::User,
        ),
    ] {
        let (_, trace) = options_oracle_row(id)
            .rsplit_once('\t')
            .expect("oracle trace");
        assert!(trace.contains(",cors,wrap,sensitive,paid-origin,"), "{id}");
        let samples = Cell::new(0);
        let mut sink = Sink::default();
        let admitted = complete_options(
            target,
            origin,
            Some(method),
            headers,
            &limits,
            &samples,
            &mut sink,
        );
        // auth-capable child routers receive only their typed top-level mount
        let NonAdminOrdinaryIntake::OptionsAuth(options) = admitted else {
            panic!("neutral auth OPTIONS must retain typed child custody")
        };
        assert_eq!(options.mount(), expected_mount);
        let request = options.request();
        assert_eq!(request.ingress().request().method, "OPTIONS");
        assert_eq!(request.ingress().request().target, target);
        assert_eq!(request.class, expected_class);
        assert_eq!(request.cors.origin, None);
        assert_eq!(request.cors.terminal_preflight, None);
        assert!(request.body().is_none());
        // only the actual ad-measurement class spends a shared credit
        if expected_class == ApiClass::AdMeasurement {
            let rate = request
                .rate_headers
                .as_ref()
                .expect("ad OPTIONS rate admission");
            assert_eq!(rate.rate_limit, "\"ad-measurement\"; r=239; t=60");
            assert!(rate.policy.contains("\"ad-measurement\"; q=240; w=60"));
        } else {
            assert!(request.rate_headers.is_none());
        }
        assert_eq!(samples.get(), 0);
        assert!(sink.events.is_empty());
    }

    // only conventional top-level names with no installed child receive the shared 404
    for (id, target, expected_rate) in [
        ("continued-api-root-no-origin", "/api", None),
        (
            "continued-no-such-child-no-origin",
            "/api/no-such-child",
            None,
        ),
        (
            "continued-sensitive-no-child",
            "/api/ad-reports",
            Some("\"sensitive-lookup\"; r=29; t=60"),
        ),
    ] {
        let samples = Cell::new(0);
        let mut sink = Sink::default();
        let intake = complete_options(target, None, None, None, &limits, &samples, &mut sink);
        assert!(matches!(intake, NonAdminOrdinaryIntake::Written));
        assert_eq!(samples.get(), 1);
        assert_eq!(sink.events.first(), Some(&Event::Status(404)));
        assert_eq!(output_header(&sink.events, Name::RateLimit), expected_rate);
        let Event::End(Some(body)) = sink.events.last().expect("ordinary 404 body") else {
            panic!("ordinary top-level fallback must write its shared envelope")
        };
        assert!(
            body.windows(b"api_not_found".len())
                .any(|window| window == b"api_not_found")
        );
        assert_options_oracle(id, &sink.events);
    }
}

/// continue spends only the actual options route family's shared quota
#[test]
fn ordinary_options_continue_uses_actual_class_quota_once() {
    let limits = OrdinaryApiRateLimits::default();

    // an automatic success exits before the actual ad bucket
    let samples = Cell::new(0);
    let mut sink = Sink::default();
    assert!(matches!(
        complete_options(
            "/api/ads/event",
            Some("https://partner.example"),
            Some("POST"),
            Some("content-type"),
            &limits,
            &samples,
            &mut sink,
        ),
        NonAdminOrdinaryIntake::Written
    ));
    assert_eq!(samples.get(), 0);
    assert_eq!(sink.events.first(), Some(&Event::Status(204)));
    assert!(output_header(&sink.events, Name::RateLimit).is_none());

    // an origin denial also exits before the actual ad bucket
    let samples = Cell::new(0);
    let mut sink = Sink::default();
    assert!(matches!(
        complete_options(
            "/api/ads/event",
            Some("https://untrusted.example"),
            Some("POST"),
            Some("content-type"),
            &limits,
            &samples,
            &mut sink,
        ),
        NonAdminOrdinaryIntake::Written
    ));
    assert_eq!(samples.get(), 1);
    assert_eq!(sink.events.first(), Some(&Event::Status(403)));
    assert!(output_header(&sink.events, Name::RateLimit).is_none());

    // authenticated continue remains unmetered in its typed auth mount
    let samples = Cell::new(0);
    let mut sink = Sink::default();
    let user = complete_options(
        "/api/user",
        None,
        Some("DELETE"),
        None,
        &limits,
        &samples,
        &mut sink,
    );
    let NonAdminOrdinaryIntake::OptionsAuth(user) = user else {
        panic!("authenticated OPTIONS must retain its typed child owner")
    };
    assert_eq!(user.mount(), OrdinaryOptionsAuthMount::User);
    let user = user.request();
    assert_eq!(user.class, ApiClass::Authenticated);
    assert!(user.rate_headers.is_none());
    assert_eq!(samples.get(), 0);
    assert!(sink.events.is_empty());

    // seed the same limiter through ordinary ad post admission
    let seed = selected_ordinary("POST", "/api/ads/exposures");
    let policy = options_policy(&limits, None, None, None);
    for _ in 0..239 {
        assert!(matches!(
            admit_ordinary_after_parser(seed.ingress(), policy.origin, policy.rate, &limits),
            OrdinaryIngressAdmission::Admitted(_)
        ));
    }

    // requested GET does not reclassify the actual OPTIONS ad route as anonymous
    let samples = Cell::new(0);
    let mut sink = Sink::default();
    let first_ad = complete_options(
        "/api/ads/event",
        Some("https://untrusted.example"),
        Some("GET"),
        Some("content-type"),
        &limits,
        &samples,
        &mut sink,
    );
    let NonAdminOrdinaryIntake::OptionsAuth(first_ad) = first_ad else {
        panic!("the final ad credit must reach its typed child owner")
    };
    assert_eq!(first_ad.mount(), OrdinaryOptionsAuthMount::Ads);
    let first_ad = first_ad.request();
    assert_eq!(first_ad.class, ApiClass::AdMeasurement);
    let rate = first_ad
        .rate_headers
        .as_ref()
        .expect("final ad credit headers");
    assert_eq!(rate.rate_limit, "\"ad-measurement\"; r=0; t=60");
    let mut fields = options_oracle_row("real-ad-quota-final-credit-marker")
        .split('\t')
        .skip(20);
    assert_eq!(fields.next(), Some(rate.rate_limit.as_str()));
    assert_eq!(fields.next(), Some(rate.policy.as_str()));
    assert_eq!(fields.next(), Some("-"));
    assert_eq!(rate.retry_after, None);
    assert_eq!(samples.get(), 0);
    assert!(sink.events.is_empty());

    // the next actual ad route request is rejected by that same single bucket
    let samples = Cell::new(0);
    let mut sink = Sink::default();
    assert!(matches!(
        complete_options(
            "/api/ads/event",
            Some("https://untrusted.example"),
            Some("GET"),
            Some("content-type"),
            &limits,
            &samples,
            &mut sink,
        ),
        NonAdminOrdinaryIntake::Written
    ));
    assert_eq!(samples.get(), 1);
    assert_eq!(sink.events.first(), Some(&Event::Status(429)));
    assert_options_oracle("real-ad-quota-rate-limited", &sink.events);
    assert_eq!(
        output_header(&sink.events, Name::RateLimit),
        Some("\"ad-measurement\"; r=0; t=60")
    );
    assert_eq!(output_header(&sink.events, Name::RetryAfter), Some("60"));
    assert!(output_header(&sink.events, Name::AccessControlAllowOrigin).is_none());
    let Event::End(Some(body)) = sink.events.last().expect("ad rate-limit body") else {
        panic!("ad rate limit must write its common envelope")
    };
    assert!(
        body.windows(b"rate_limited".len())
            .any(|window| window == b"rate_limited")
    );
}

/// malformed global and ads json both terminate before any cors or quota decision
#[test]
fn ordinary_options_malformed_json_precedes_cors_and_quota() {
    const MALFORMED: &[u8] = br#"{"private-parser-canary":"#;
    let limits = OrdinaryApiRateLimits::default();
    // exercise both installed parsers through the same sealed ordinary completion boundary
    for (id, target) in [
        ("malformed-ads-json-precedes-global-cors", "/api/ads/event"),
        ("malformed-json-precedes-cors", "/api/schedule"),
    ] {
        let prepared = prepare_bound_http_ordinary(
            selected_ordinary("OPTIONS", target),
            |_| OrdinaryHttpRequestMetadata {
                body: BodyMeta {
                    has_body: true,
                    application_json: true,
                    charset: None,
                    declared: DeclaredLength::Decimal(MALFORMED.len() as u64),
                    coding: ContentCoding::Identity,
                },
                policy: options_policy(
                    &limits,
                    Some("https://untrusted.example"),
                    Some("GET"),
                    Some("content-type"),
                ),
            },
            |_| -> Result<NoCodec, DecodeFailure> {
                panic!("identity malformed OPTIONS opened a codec")
            },
        );
        let HttpIngressPreparation::Selected(HttpIngressPrepared {
            preparation: OrdinaryHttpBodyPreparation::Read(reader),
            ..
        }) = prepared
        else {
            panic!("malformed OPTIONS must enter its bounded parser")
        };
        let reader = reader
            .frame(RequestBodyFrame::Data(MALFORMED))
            .unwrap_or_else(|_| panic!("malformed JSON frame failed before parser"));
        let representation = reader
            .end()
            .unwrap_or_else(|_| panic!("complete malformed frame did not reach parser"));
        let samples = Cell::new(0);
        let mut parser = RejectingParser { calls: 0 };
        let mut sink = Sink::default();
        let intake = complete_bound_http_ordinary(
            representation,
            BodyOutputReadiness::Drained
                .drained()
                .expect("fixture output"),
            &mut parser,
            || {
                samples.set(samples.get() + 1);
                status()
            },
            &mut sink,
        )
        .unwrap_or_else(|_| panic!("malformed OPTIONS completion failed"));
        assert!(matches!(intake, NonAdminOrdinaryIntake::Written));
        assert_eq!(parser.calls, 1);
        assert_eq!(samples.get(), 1);
        assert_options_oracle(id, &sink.events);
        let Event::End(Some(body)) = sink.events.last().expect("parser error body") else {
            panic!("parser failure must write the common error envelope")
        };
        assert!(
            !body
                .windows(b"private-parser-canary".len())
                .any(|window| { window == b"private-parser-canary" })
        );
    }
}

/// options metadata refusal terminates before cors, quota or the common json parser
#[test]
fn ordinary_options_parser_refusal_precedes_cors_and_quota() {
    let limits = OrdinaryApiRateLimits::default();
    let prepared = prepare_bound_http_ordinary(
        selected_ordinary("OPTIONS", "/api/user"),
        |_| OrdinaryHttpRequestMetadata {
            body: BodyMeta {
                has_body: true,
                application_json: true,
                charset: None,
                declared: DeclaredLength::IntegerTooLarge,
                coding: ContentCoding::Identity,
            },
            policy: options_policy(
                &limits,
                Some("https://untrusted.example"),
                Some("GET"),
                Some("authorization"),
            ),
        },
        |_| -> Result<NoCodec, DecodeFailure> { panic!("oversized OPTIONS opened a codec") },
    );
    let HttpIngressPreparation::Selected(HttpIngressPrepared {
        preparation: OrdinaryHttpBodyPreparation::Held(held),
        ..
    }) = prepared
    else {
        panic!("oversized OPTIONS must retain its parser refusal")
    };
    let samples = Cell::new(0);
    let mut sink = Sink::default();
    assert!(matches!(
        held.settle(
            BodyOutputReadiness::Drained,
            || {
                samples.set(samples.get() + 1);
                status()
            },
            &mut sink,
        ),
        Ok(OrdinaryHttpBodyOutput::Written)
    ));
    assert_eq!(samples.get(), 1);
    assert_eq!(sink.events.first(), Some(&Event::Status(413)));
    assert!(!sink.events.iter().any(|event| matches!(
        event,
        Event::Set(
            Name::AccessControlAllowOrigin
                | Name::AccessControlAllowMethods
                | Name::AccessControlAllowHeaders,
            _
        ) | Event::Append(Name::RateLimit | Name::RateLimitPolicy, _)
            | Event::Vary(_)
    )));
}
