use std::{rc::Rc, sync::Mutex};

use super::*;
use crate::{
    api::{
        development_alert_route::DevelopmentAlertRouteError,
        development_alert_route_wire::DevelopmentAlertWireError,
    },
    contract::WsfStatus,
    http::{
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
    },
    jobs::wsf_bulletin_cache::WsfBulletinCacheError,
};

const STATUS: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: Some(false),
};

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// reject codec use because exact typed input is supplied separately.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected development alert codec")
    }

    /// reject codec completion because exact typed input is supplied separately.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected development alert codec completion")
    }
}

struct NoParser;

impl OrdinaryCommonJsonDecoder for NoParser {
    type Decoded = ();

    /// reject JSON parsing because exact typed input is supplied separately.
    fn decode(&mut self, _: &[u8]) -> Result<Self::Decoded, OrdinaryJsonDecodeFailure> {
        panic!("unexpected development alert parser")
    }
}

/// complete actual ordinary admission for one already-decoded request.
fn admitted<'request>(
    production: bool,
    method: &'request str,
    target: &'request str,
) -> BoundOrdinaryApplicationRequest<'request, ()> {
    let ingress = dispatch_bound(IngressRequest {
        production,
        transport: PeerTransport::Direct { tls: true },
        method,
        target,
        authority: Some("ferry.fyi"),
        hostname: production.then_some("ferry.fyi"),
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
        |_| -> Result<NoCodec, DecodeFailure> { panic!("unexpected codec construction") },
    ) else {
        panic!("development alert did not select bounded admission")
    };
    let decoded = body
        .decode(&mut NoParser)
        .unwrap_or_else(|_| panic!("typed development alert decoding failed"));
    let OrdinaryParsedDispatch::Admitted(request) = decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: None,
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.67").unwrap(),
                now_ms: 1_000,
                partition_digest: [6, 7, 6, 7, 6, 7],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("ordinary admission sampled status"),
        )
        .unwrap()
    else {
        panic!("development alert did not reach the application")
    };
    request
}

/// construct one exact decoded source-contract bulletin input.
fn input(body_html: &str, body_text: Option<&str>, url: Option<&str>) -> WsfBulletinInput {
    WsfBulletinInput {
        body_html: body_html.into(),
        body_text: body_text.map(str::to_owned),
        date: 1_000.0,
        terminal_id: "14".into(),
        title: "Fixture bulletin".into(),
        url: url.map(str::to_owned),
    }
}

struct Authority {
    fail_html: bool,
    trace: Rc<Mutex<Vec<&'static str>>>,
}

impl Authority {
    /// construct one inert normalization authority with shared sequence evidence.
    fn new(fail_html: bool) -> Self {
        Self {
            fail_html,
            trace: Rc::new(Mutex::new(Vec::new())),
        }
    }
}

impl WsfBulletinNormalizationAuthority for Authority {
    type HtmlError = &'static str;
    type ParsedUrl = ();

    /// convert fixture HTML or return the selected validation failure.
    fn html_to_text(&mut self, html: &str) -> Result<String, Self::HtmlError> {
        assert_eq!(html, "<p>Converted</p>");
        self.trace.lock().unwrap().push("html");
        // select the existing conversion failure without invoking a provider
        if self.fail_html {
            Err("conversion unavailable")
        } else {
            Ok("Converted".into())
        }
    }

    /// keep route aliases absent for a title without a route prefix.
    fn terminal_abbreviation(&mut self, _: &str) -> Option<String> {
        panic!("route alias lookup must remain unreachable")
    }

    /// record static metadata lookup while returning no URL-repair slug.
    fn static_terminal_slug(&mut self, terminal_id: &str) -> Option<String> {
        assert_eq!(terminal_id, "14");
        self.trace.lock().unwrap().push("slug");
        None
    }

    /// keep URL parsing unreachable when the reviewed static slug is absent.
    fn parse_whatwg_url(&mut self, _: &str, _: &str) -> Option<Self::ParsedUrl> {
        panic!("URL parsing must remain unreachable")
    }

    /// keep parsed hostname access unreachable.
    fn whatwg_hostname(&self, _: &Self::ParsedUrl) -> String {
        panic!("URL parsing must remain unreachable")
    }

    /// keep parsed pathname access unreachable.
    fn whatwg_pathname(&self, _: &Self::ParsedUrl) -> String {
        panic!("URL parsing must remain unreachable")
    }

    /// keep parsed query access unreachable.
    fn whatwg_search(&self, _: &Self::ParsedUrl) -> String {
        panic!("URL parsing must remain unreachable")
    }

    /// keep parsed fragment access unreachable.
    fn whatwg_hash(&self, _: &Self::ParsedUrl) -> String {
        panic!("URL parsing must remain unreachable")
    }

    /// keep parsed mutation unreachable.
    fn set_whatwg_pathname(&mut self, _: &mut Self::ParsedUrl, _: &str) {
        panic!("URL parsing must remain unreachable")
    }

    /// keep parsed serialization unreachable.
    fn whatwg_href(&self, _: &Self::ParsedUrl) -> String {
        panic!("URL parsing must remain unreachable")
    }

    /// keep host-profile lookup unreachable.
    fn is_ferry_fyi_public_host(&mut self, _: &str) -> bool {
        panic!("URL parsing must remain unreachable")
    }
}

/// execute one selected alert through the dispatcher and exact route owner.
fn execute(
    input: &WsfBulletinInput,
    cache: &mut WsfBulletinCache,
    authority: &mut Authority,
) -> Result<OrdinaryDevelopmentAlertResponse<'static>, DevelopmentAlertWireError<&'static str>> {
    let trace = Rc::clone(&authority.trace);
    let mut status = || {
        trace.lock().unwrap().push("status");
        STATUS
    };
    let result = execute_ordinary_development_alert(
        admitted(false, "POST", "/api/debug/alert"),
        OrdinaryRuntimeEnvironment::Development,
        input,
        OrdinaryDevelopmentAlertPorts {
            cache,
            authority,
            status: &mut status,
        },
    )?;
    let OrdinaryDevelopmentAlert::Response(response) = result else {
        panic!("development alert was not selected")
    };
    Ok(response)
}

/// unwrap one expected route result without requiring the private error to implement debug.
fn success<T, E>(result: Result<T, E>) -> T {
    match result {
        Ok(value) => value,
        Err(_) => panic!("development alert fixture unexpectedly failed"),
    }
}

/// create preserves validation order, raw model projection and held notification custody.
#[test]
fn create_preserves_sequence_response_and_custody() {
    let mut cache = WsfBulletinCache::default();
    let mut authority = Authority::new(false);
    let response = success(execute(
        &input("<p>Original</p>", Some("Original"), None),
        &mut cache,
        &mut authority,
    ));
    assert_eq!(
        authority.trace.lock().unwrap().as_slice(),
        ["slug", "status"]
    );
    assert_eq!(cache.ordered_handles().len(), 1);
    assert!(response.creation_notification().is_some());
    assert_eq!(response.cache.cache_control, Some("no-store"));
    assert_eq!(response.cache.cdn_cache_control, Some("no-store"));
    assert_eq!(response.cache.surrogate_control, Some("no-store"));
    assert_eq!(response.allow_origin, None);
    assert_eq!(response.vary_append, None);
    assert_eq!(response.rate, None);
    assert_eq!(response.strict_transport_security, None);
    let plan = response.plan(Freshness::default());
    assert_eq!(plan.buffered.status, 200);
    assert_eq!(plan.content_type, Some("application/json; charset=utf-8"));
    assert_eq!(plan.robots, None);
    let body = std::str::from_utf8(response.representation()).unwrap();
    assert!(body.contains("\"bodyHTML\":\"<p>Original</p>\""));
    assert!(body.contains("\"bodyText\":\"Original\""));
    assert!(body.contains("\"routePrefix\":\"All\""));
}

/// a repeated index returns the original cached model without new notification work.
#[test]
fn cache_hit_preserves_create_only_semantics() {
    let mut cache = WsfBulletinCache::default();
    let mut authority = Authority::new(false);
    let created = success(execute(
        &input("<p>Original</p>", Some("Original"), None),
        &mut cache,
        &mut authority,
    ));
    assert!(created.creation_notification().is_some());
    authority.trace.lock().unwrap().clear();
    let existing = success(execute(
        &input("<p>Replacement</p>", Some("Replacement"), None),
        &mut cache,
        &mut authority,
    ));
    assert_eq!(authority.trace.lock().unwrap().as_slice(), ["status"]);
    assert!(existing.creation_notification().is_none());
    let body = std::str::from_utf8(existing.representation()).unwrap();
    assert!(body.contains("Original"));
    assert!(!body.contains("Replacement"));
    assert_eq!(cache.ordered_handles().len(), 1);
}

/// absent body text preserves conversion before metadata lookup and final status sampling.
#[test]
fn html_fallback_preserves_validation_sequence() {
    let mut cache = WsfBulletinCache::default();
    let mut authority = Authority::new(false);
    let response = success(execute(
        &input("<p>Converted</p>", None, None),
        &mut cache,
        &mut authority,
    ));
    assert_eq!(
        authority.trace.lock().unwrap().as_slice(),
        ["html", "slug", "status"]
    );
    let body = std::str::from_utf8(response.representation()).unwrap();
    assert!(body.contains("\"bodyText\":\"Converted\""));
}

/// conversion failure stops before cache creation, metadata lookup or status sampling.
#[test]
fn validation_failure_stops_before_later_effects() {
    let mut cache = WsfBulletinCache::default();
    let mut authority = Authority::new(true);
    let error = match execute(
        &input("<p>Converted</p>", None, None),
        &mut cache,
        &mut authority,
    ) {
        Ok(_) => panic!("conversion failure unexpectedly produced a response"),
        Err(error) => error,
    };
    assert!(matches!(
        error,
        DevelopmentAlertWireError::Route(DevelopmentAlertRouteError::Bulletin(
            WsfBulletinCacheError::HtmlToText("conversion unavailable")
        ))
    ));
    assert_eq!(authority.trace.lock().unwrap().as_slice(), ["html"]);
    assert!(cache.ordered_handles().is_empty());
}

/// production, wrong-method and unrelated routes return unchanged without effects.
#[test]
fn environment_method_and_route_gates_return_unchanged() {
    let cases = [
        (
            true,
            "POST",
            "/api/debug/alert",
            OrdinaryRuntimeEnvironment::Production,
        ),
        (
            false,
            "GET",
            "/api/debug/alert",
            OrdinaryRuntimeEnvironment::Development,
        ),
        (
            false,
            "POST",
            "/api/debug/other",
            OrdinaryRuntimeEnvironment::Development,
        ),
    ];
    // exercise runtime environment, generated method and neighboring route ownership
    for (production, method, target, environment) in cases {
        let mut cache = WsfBulletinCache::default();
        let mut authority = Authority::new(false);
        let trace = Rc::clone(&authority.trace);
        let mut status = || panic!("development alert handoff sampled status");
        let result = success(execute_ordinary_development_alert(
            admitted(production, method, target),
            environment,
            &input("<p>Original</p>", Some("Original"), None),
            OrdinaryDevelopmentAlertPorts {
                cache: &mut cache,
                authority: &mut authority,
                status: &mut status,
            },
        ));
        let OrdinaryDevelopmentAlert::Other(request) = result else {
            panic!("development alert application consumed an unowned route")
        };
        assert_eq!(request.ingress().request().target, target);
        assert!(trace.lock().unwrap().is_empty());
        assert!(cache.ordered_handles().is_empty());
    }
}

/// held notification custody transfers without preparing or sending it.
#[test]
fn notification_custody_can_transfer_without_execution() {
    let mut cache = WsfBulletinCache::default();
    let mut authority = Authority::new(false);
    let mut response = success(execute(
        &input("<p>Original</p>", Some("Original"), Some("")),
        &mut cache,
        &mut authority,
    ));
    assert!(response.creation_notification().is_some());
    let held = response.take_creation_notification();
    assert!(held.is_some());
    assert!(response.creation_notification().is_none());
    let body = std::str::from_utf8(response.representation()).unwrap();
    assert!(!body.contains("\"url\""));
}

struct RejectOutput;

impl BufferedResponseSink for RejectOutput {
    type Error = ();

    /// fail the inert output before any field or body is written.
    fn status(&mut self, _: u16) -> Result<(), ()> {
        Err(())
    }

    /// no header field may follow the first sink error.
    fn set(
        &mut self,
        _: crate::http::buffered_response_writer::BufferedHeaderName,
        _: crate::http::buffered_response_writer::BufferedHeaderValue<'_>,
    ) -> Result<(), ()> {
        panic!("unexpected output after failure")
    }

    /// no append may follow the first sink error.
    fn append(
        &mut self,
        _: crate::http::buffered_response_writer::BufferedHeaderName,
        _: crate::http::buffered_response_writer::BufferedHeaderValue<'_>,
    ) -> Result<(), ()> {
        panic!("unexpected output after failure")
    }

    /// no variance update may follow the first sink error.
    fn vary(&mut self, _: &str) -> Result<(), ()> {
        panic!("unexpected output after failure")
    }

    /// no entity removal may follow the first sink error.
    fn remove(
        &mut self,
        _: crate::http::buffered_response_writer::BufferedHeaderName,
    ) -> Result<(), ()> {
        panic!("unexpected output after failure")
    }

    /// no terminal transmission may follow the first sink error.
    fn end(&mut self, _: Option<&[u8]>) -> Result<(), ()> {
        panic!("unexpected output after failure")
    }
}

/// use the real admitted model owner with inert cache, status and output ports.
fn deliver_alert<O: BufferedResponseSink>(
    output: &mut O,
) -> OrdinaryDevelopmentAlertDelivery<O::Error> {
    let mut cache = WsfBulletinCache::default();
    let mut authority = Authority::new(false);
    let trace = Rc::clone(&authority.trace);
    let mut status = || {
        trace.lock().unwrap().push("status");
        STATUS
    };
    let delivery = success(execute_ordinary_development_alert_terminal(
        OrdinaryParsedDispatch::Admitted(admitted(false, "POST", "/api/debug/alert")),
        OrdinaryRuntimeEnvironment::Development,
        &input("<p>Original</p>", Some("Original"), None),
        OrdinaryDevelopmentAlertPorts {
            cache: &mut cache,
            authority: &mut authority,
            status: &mut status,
        },
        Freshness::default(),
        output,
    ));
    let Ok(delivery) = delivery else {
        panic!("selected development alert retained unconsumed request")
    };
    assert_eq!(
        authority.trace.lock().unwrap().as_slice(),
        ["slug", "status"]
    );
    assert_eq!(cache.ordered_handles().len(), 1);
    delivery
}

/// keep constructor notification custody on both completed and failed output.
#[test]
fn admitted_alert_terminal_retains_custody_on_output_failure() {
    use crate::http::buffered_response_writer::tests::{Event, Sink};
    let mut sink = Sink::default();
    let delivery = deliver_alert(&mut sink);
    assert!(delivery.output.is_ok());
    assert!(delivery.notification.is_some());
    assert_eq!(sink.events.first(), Some(&Event::Status(200)));
    assert!(matches!(sink.events.last(), Some(Event::End(Some(_)))));

    let delivery = deliver_alert(&mut RejectOutput);
    assert_eq!(delivery.output, Err(()));
    assert!(delivery.notification.is_some());
}
