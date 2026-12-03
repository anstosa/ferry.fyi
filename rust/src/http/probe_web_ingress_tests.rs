//! Execute probe, static and browser ingress composition without physical effects.

use std::{
    future::{Future, ready},
    pin::pin,
    task::{Context, Poll, Waker},
};

use crate::ssr::route_match::ParsedPublicUrl;

use super::*;
use crate::http::{
    body_decode_stream::DecodedChunks,
    body_policy::{BodyProfile, DeclaredLength},
    buffered_response_writer::{
        BufferedHeaderName as Name,
        tests::{Event, Sink},
    },
    early_policy::PeerTransport,
    freshness::{Freshness, HttpIngressResponseContext},
    ingress_dispatch::{IngressBody, IngressRequest, dispatch_bound},
    probes::ProbeRoute,
    rate_limit::LimitHit,
    static_asset::{StaticAssetRequest, StaticConditions},
    static_asset_lookup::{AssetLookup, AssetStat, OriginalAssetTarget},
    static_discovery_endpoints::{StaticDiscoveryEffects, StoredCrawlerPolicy},
    static_dispatch::{BROWSER_STATIC, browser_quota},
    static_file_response::StaticFileDelivery,
    static_llms_policy::{LlmsLocation, StaticLlmsEffects},
    static_policy_documents::{PublishedPolicyFile, StaticPolicyFiles},
    static_sitemap_policy::{SitemapTerminal, SitemapVessel, StaticSitemapEffects},
};

pub(crate) struct Policy;

impl StaticPolicyFiles for Policy {
    type Error = ();

    /// Refuse fixture-only policy probes that are outside these route cases.
    fn exists(&mut self, _location: PublishedPolicyFile) -> bool {
        panic!("unrelated policy file probe")
    }

    /// Refuse fixture-only policy reads that are outside these route cases.
    fn read(&mut self, _location: PublishedPolicyFile) -> Result<Vec<u8>, Self::Error> {
        panic!("unrelated policy file read")
    }
}

impl StaticDiscoveryEffects for Policy {
    type Error = ();

    /// Refuse fixture-only crawler reads that are outside these route cases.
    fn read_crawler_policy(
        &self,
    ) -> impl Future<Output = Result<StoredCrawlerPolicy, Self::Error>> + Send {
        ready(Err(()))
    }

    /// Refuse fixture-only announcement reads that are outside these route cases.
    fn read_public_announcements(&self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        ready(Err(()))
    }
}

impl StaticLlmsEffects for Policy {
    type Error = ();

    /// Refuse fixture-only llms reads that are outside these route cases.
    fn read_llms(&mut self, _location: LlmsLocation<'_>) -> Result<Vec<u8>, Self::Error> {
        Err(())
    }

    /// Refuse fixture-only indexing reads that are outside these route cases.
    fn read_leaderboard_indexing(
        &mut self,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        ready(Err(()))
    }

    /// Refuse fixture-only feature reads that are outside these route cases.
    fn read_leaderboard_feature(
        &mut self,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        ready(Err(()))
    }
}

impl StaticSitemapEffects for Policy {
    type Error = ();

    /// Refuse fixture-only terminal reads that are outside these route cases.
    fn read_terminals(
        &self,
    ) -> impl Future<Output = Result<Vec<SitemapTerminal>, Self::Error>> + Send {
        ready(Err(()))
    }

    /// Refuse fixture-only vessel reads that are outside these route cases.
    fn read_vessels(&self) -> Result<Vec<SitemapVessel>, Self::Error> {
        Err(())
    }

    /// Refuse fixture-only generation logs that are outside these route cases.
    fn note_generation(&self) {
        panic!("unrelated sitemap generation")
    }

    /// Refuse fixture-only sitemap feature reads outside these route cases.
    fn read_leaderboard_feature(&self) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        ready(Err(()))
    }

    /// Refuse fixture-only sitemap indexing reads outside these route cases.
    fn read_leaderboard_indexing(&self) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        ready(Err(()))
    }
}

impl StaticPolicyEffects<()> for Policy {
    /// Refuse fixture-only policy quota reads that are outside these route cases.
    fn take_policy_slot(&mut self) -> StaticPolicyQuota {
        panic!("unrelated policy quota")
    }
}

impl StaticAssetSink<&'static str> for Sink {
    /// observe the inert fixture source and its selected byte window.
    fn end_file(
        &mut self,
        source: &'static str,
        window: super::super::static_asset::FileRead,
    ) -> Result<(), ()> {
        assert_eq!(source, "asset-source");
        self.events
            .push(Event::File(1, window.offset, window.count));
        Ok(())
    }
}

pub(crate) struct Assets;

impl PublishedAssetStore for Assets {
    type File = &'static str;
    type Error = ();

    /// Return one inert published file and miss every other path.
    fn stat_published(&mut self, relative_path: &str) -> Result<AssetStat<Self::File>, ()> {
        // only the named fixture path represents a published file
        Ok(if relative_path == "asset.js" {
            AssetStat::File {
                byte_count: 2_048,
                modified_ms: 1_750_000_000_000,
                source: "asset-source",
            }
        } else {
            AssetStat::Missing
        })
    }
}

pub(crate) struct Browser;

impl BrowserStaticLimiter for Browser {
    /// Return one admitted inert browser quota without persistent state.
    fn take_browser_slot(&mut self) -> StaticPolicyQuota {
        browser_quota(
            LimitHit {
                limit: BROWSER_STATIC.default_limit,
                used: 1,
                reset_at_ms: 1_750_000_060_000,
            },
            1_750_000_000_000,
            [1, 2, 3, 4, 5, 6],
        )
    }
}

/// Poll only futures whose fixture ports settle without external wakeups.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("inert dispatch unexpectedly waited"),
    }
}

/// Seal one local request without a production transport redirect.
fn ingress<'a>(method: &'a str, target: &'a str) -> BoundIngress<'a> {
    dispatch_bound(IngressRequest {
        production: false,
        transport: PeerTransport::Direct { tls: false },
        method,
        target,
        authority: Some("ferry.fyi"),
        hostname: Some("ferry.fyi"),
    })
}

pub(crate) struct NoCodec;

impl BodyDecoder for NoCodec {
    /// Identity bodies never construct a physical codec.
    fn feed(&mut self, _input: &[u8], _sink: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("identity fixture constructed a codec");
    }

    /// Identity bodies finish through the existing bounded representation.
    fn finish(self, _sink: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("identity fixture constructed a codec");
    }
}

/// Refuse codec construction for the normal identity fixtures.
pub(crate) fn no_codec(_coding: ContentCoding) -> Result<NoCodec, DecodeFailure> {
    panic!("unexpected codec construction");
}

/// Bind the ordinary fixture negotiation fields before any web owner runs.
fn fixture_context<'a>() -> HttpIngressResponseContext<'a> {
    HttpIngressResponseContext {
        accept: Some("text/html"),
        freshness: Freshness::default(),
    }
}

/// Bind distinctive fields that make response-context substitution observable.
fn body_context<'a>() -> HttpIngressResponseContext<'a> {
    HttpIngressResponseContext {
        accept: Some("application/fixture+json"),
        freshness: Freshness {
            if_none_match: Some("\"sealed-body\""),
            ..Freshness::default()
        },
    }
}

/// Select the sealed web fallback with one immutable response context.
fn selected_web_with_context<'a>(
    method: &'a str,
    target: &'a str,
    context: HttpIngressResponseContext<'a>,
) -> BoundWebBody<'a> {
    let ProbeWebIngress::Web(selected) = select_probe_web(
        ingress(method, target),
        context,
        &ReadinessCoordinator::new(),
        Instant::now(),
    ) else {
        panic!("fixture must select web body ownership");
    };
    let IngressBodyPlan::Immediate(body) = selected.body_plan() else {
        panic!("web fallback must retain global JSON ownership");
    };
    assert_eq!(body.profile(), BodyProfile::CommonJson);
    assert_eq!(body.parser_owner(), BodyParserOwner::Global);
    selected
}

/// Select the sealed web fallback before metadata admission.
fn selected_web<'a>(method: &'a str, target: &'a str) -> BoundWebBody<'a> {
    selected_web_with_context(method, target, fixture_context())
}

/// Admit actual global parser fallthrough for one normal bodyless web request.
fn web<'a>(method: &'a str, target: &'a str) -> BoundWebStatic<'a> {
    let meta = BodyMeta {
        has_body: false,
        application_json: false,
        charset: None,
        declared: DeclaredLength::Absent,
        coding: ContentCoding::Identity,
    };
    let WebBodyPreparation::Static(selected) = selected_web(method, target).prepare(meta, no_codec)
    else {
        panic!("bodyless request must admit static dispatch");
    };
    selected
}

struct Parser {
    calls: usize,
    failure: Option<OrdinaryJsonDecodeFailure>,
}

impl OrdinaryCommonJsonDecoder for Parser {
    type Decoded = ();

    /// Confirm exactly the admitted inert JSON representation reaches the parser.
    fn decode(&mut self, body: &[u8]) -> Result<(), OrdinaryJsonDecodeFailure> {
        self.calls += 1;
        assert_eq!(body, b"{\"fixture\":true}");
        self.failure.map_or(Ok(()), Err)
    }
}

/// Open one ordinary identity web body at its actual common parser boundary.
fn web_reader() -> BoundWebReader<'static, NoCodec> {
    let meta = BodyMeta {
        has_body: true,
        application_json: true,
        charset: None,
        declared: DeclaredLength::Decimal(16),
        coding: ContentCoding::Identity,
    };
    let WebBodyPreparation::Read(reader) =
        selected_web_with_context("POST", "/asset.js", body_context()).prepare(meta, no_codec)
    else {
        panic!("normal JSON body was not admitted");
    };
    reader
}

/// A complete representation reaches the parser exactly once before static admission.
#[test]
fn web_json_body_completes_before_static() {
    let mut reader = web_reader();
    reader
        .frame(RequestBodyFrame::Data(b"{\"fixture\":"))
        .unwrap();
    reader.frame(RequestBodyFrame::Data(b"true}")).unwrap();
    let mut parser = Parser {
        calls: 0,
        failure: None,
    };
    let selected = reader
        .end(&mut parser)
        .unwrap_or_else(|_| panic!("normal parser failed"));
    assert_eq!(parser.calls, 1);
    assert_eq!(selected.ingress.request().method, "POST");
    assert_eq!(selected.ingress.request().target, "/asset.js");
    assert_eq!(selected.context().accept, body_context().accept);
    assert_eq!(
        selected.context().freshness.if_none_match,
        body_context().freshness.if_none_match
    );
}

/// Parser rejection retains the original outer response boundary.
#[test]
fn web_json_parser_failure_stays_outer() {
    let mut reader = web_reader();
    reader
        .frame(RequestBodyFrame::Data(b"{\"fixture\":true}"))
        .unwrap();
    let mut parser = Parser {
        calls: 0,
        failure: Some(OrdinaryJsonDecodeFailure::InvalidRequest),
    };
    let failure = match reader.end(&mut parser) {
        Err(failure) => failure,
        Ok(_) => panic!("parser refusal did not propagate"),
    };
    assert_eq!(parser.calls, 1);
    assert_eq!(
        failure.failure,
        WebBodyFailureKind::Parser(EarlyBodyError::OuterDefault { status: 400 })
    );
    assert_eq!(failure.ingress.request().target, "/asset.js");
    assert_eq!(failure.context.accept, body_context().accept);
    assert_eq!(
        failure.context.freshness.if_none_match,
        body_context().freshness.if_none_match
    );
}

/// An incomplete request never invokes the common JSON decoder.
#[test]
fn web_incomplete_body_never_reaches_parser() {
    let mut reader = web_reader();
    reader
        .frame(RequestBodyFrame::Data(b"{\"fixture\":"))
        .unwrap();
    let mut parser = Parser {
        calls: 0,
        failure: None,
    };
    let failure = match reader.end(&mut parser) {
        Err(failure) => failure,
        Ok(_) => panic!("incomplete request admitted"),
    };
    assert_eq!(parser.calls, 0);
    assert!(matches!(failure.failure, WebBodyFailureKind::Reader(_)));
    assert_eq!(failure.context.accept, body_context().accept);
    assert_eq!(
        failure.context.freshness.if_none_match,
        body_context().freshness.if_none_match
    );
}

/// Build the existing static request fields from one already parsed target.
fn static_request<'a>(method: &'a str, pathname: &'a str) -> StaticRequest<'a> {
    StaticRequest {
        pathname,
        original: OriginalAssetTarget {
            pathname,
            search: None,
            fragment: None,
        },
        accept: Some("text/html"),
        asset: StaticAssetRequest {
            method,
            range: None,
            if_range: None,
            if_range_date_ms: None,
            conditions: StaticConditions::default(),
        },
    }
}

/// build matching static fields from one exact sealed fixture target
pub(crate) fn fixture_static_request<'a>(method: &'a str, target: &'a str) -> StaticRequest<'a> {
    let (pathname, search) = split_target(target);
    let mut request = static_request(method, pathname);
    request.original.search = search;
    request
}

/// Probes terminate before body, static, quota or Node document ownership.
#[test]
fn probe_precedes_every_web_owner() {
    let bound = dispatch_bound(IngressRequest {
        production: true,
        transport: PeerTransport::Direct { tls: false },
        method: "GET",
        target: "/healthz",
        authority: Some("ferry.fyi"),
        hostname: Some("ferry.fyi"),
    });
    let ProbeWebIngress::Probe(probe) = select_probe_web(
        bound,
        fixture_context(),
        &ReadinessCoordinator::new(),
        Instant::now(),
    ) else {
        panic!("health must remain the first ingress terminal");
    };
    assert_eq!(
        probe.ingress().selection().mount,
        IngressMount::Probe(ProbeRoute::Health)
    );
    assert_eq!(probe.ingress().selection().body, IngressBody::None);
    assert!(matches!(
        probe.into_handoff(),
        IngressProbeHandoff::Respond(result)
            if result.response.status == 200 && result.response.body == b"ok"
    ));
}

/// Ordinary APIs cannot fall through to either static files or Node SSR.
#[test]
fn api_selection_is_an_explicit_non_web_handoff() {
    let ProbeWebIngress::Handoff(selected) = select_probe_web(
        ingress("GET", "/api/user"),
        fixture_context(),
        &ReadinessCoordinator::new(),
        Instant::now(),
    ) else {
        panic!("api must retain its selected application owner");
    };
    assert!(matches!(
        selected.selection().mount,
        IngressMount::OrdinaryApi(_)
    ));
}

/// Index redirect and HEAD asset behavior remain owned by static dispatch.
#[test]
fn static_terminals_preserve_compression_order_and_head_reads() {
    let mut policy = Policy;
    let mut assets = Assets;
    let mut browser = Browser;
    let index = settle(web("GET", "/index.html").dispatch(
        static_request("GET", "/index.html"),
        None,
        &mut policy,
        Some(&mut assets),
        &mut browser,
    ));
    assert_eq!(index.compression_route(), CompressionRoute::IndexRedirect);
    assert!(matches!(
        index,
        WebStaticDispatch::Terminal {
            response: StaticDispatch::Index(_),
            ..
        }
    ));

    let mut sink = Sink::default();
    assert!(index.write_terminal(&mut sink).unwrap().is_none());
    assert_eq!(sink.events.first(), Some(&Event::Status(301)));

    let head = settle(web("HEAD", "/asset.js").dispatch(
        static_request("HEAD", "/asset.js"),
        None,
        &mut policy,
        Some(&mut assets),
        &mut browser,
    ));
    assert_eq!(head.compression_route(), CompressionRoute::Middleware);
    assert!(matches!(
        head,
        WebStaticDispatch::Terminal {
            response: StaticDispatch::Asset(AssetLookup::File {
                delivery: StaticFileDelivery::Send { read: None, .. },
                source: None,
            }),
            ..
        }
    ));
    let mut sink = Sink::default();
    assert!(head.write_terminal(&mut sink).unwrap().is_none());
    assert!(
        sink.events
            .contains(&Event::Set(Name::ContentLength, "2048".into()))
    );
    assert_eq!(sink.events.last(), Some(&Event::End(None)));
}

/// Admit a fixture target through the sealed body and static owners.
pub(crate) fn fixture_browser_navigation<'a>(
    method: &'a str,
    target: &'a str,
) -> BoundBrowserNavigation<'a> {
    let mut policy = Policy;
    let mut assets = Assets;
    let mut browser = Browser;
    match settle(web(method, target).dispatch(
        fixture_static_request(method, target),
        None,
        &mut policy,
        Some(&mut assets),
        &mut browser,
    )) {
        WebStaticDispatch::Browser(route) => route,
        _ => panic!("fixture must reach browser ownership"),
    }
}

/// Browser GET/HEAD alone enter SSR while other methods remain outer fallthrough.
#[test]
fn browser_navigation_preserves_headers_head_and_no_method_fallback() {
    let mut policy = Policy;
    let mut assets = Assets;
    let mut browser = Browser;
    let selected = settle(web("HEAD", "/callback").dispatch(
        static_request("HEAD", "/callback"),
        None,
        &mut policy,
        Some(&mut assets),
        &mut browser,
    ));
    let WebStaticDispatch::Browser(route) = selected else {
        panic!("HEAD browser navigation must reach the sole SSR owner");
    };
    assert_eq!(route.cache().cache_control, Some("no-store"));
    assert_eq!(route.vary(), "Host");
    let completed = CompletedBrowserNavigation {
        ingress: route.ingress,
        context: route.context,
        quota: route.quota,
        cache: route.cache,
        vary: route.vary,
        settled: NavigationResult::Ready(BrowserNavigationDocument::Immediate(
            super::super::browser_ssr_admission::BrowserImmediateReply::Callback,
        )),
    };
    let markers = PreparedSsrMarkers::prepare(super::super::browser_ssr_response::MarkerSources {
        callback: "callback",
        disabled: "disabled",
        failure: "failure",
        private: "private",
    });
    let BrowserSsrOutcome::Send(response) = completed.response(&markers) else {
        panic!("prepared callback marker must send");
    };
    assert_eq!(response.status, 200);
    assert_eq!(response.content_length, Some("callback".len()));
    assert!(response.body.is_none());
    assert_eq!(response.headers.cache.cache_control, Some("no-store"));
    assert_eq!(response.headers.vary, "Host");
    let mut sink = Sink::default();
    assert_eq!(
        completed.write(&markers, &mut sink),
        Ok(BrowserWriteOutcome::Written)
    );
    assert!(sink.events.contains(&Event::Append(
        Name::RateLimit,
        completed.quota().rate_limit.clone().unwrap()
    )));
    assert!(sink.events.contains(&Event::Append(
        Name::RateLimitPolicy,
        completed.quota().rate_limit_policy.clone().unwrap()
    )));
    assert_eq!(sink.events.last(), Some(&Event::End(None)));

    let post = settle(web("POST", "/callback").dispatch(
        static_request("POST", "/callback"),
        None,
        &mut policy,
        Some(&mut assets),
        &mut browser,
    ));
    assert!(matches!(post, WebStaticDispatch::Outer { .. }));
    let mut sink = Sink::default();
    assert!(matches!(
        post.write_terminal(&mut sink).unwrap(),
        Some(WebStaticDispatch::Outer { .. })
    ));
    assert!(sink.events.is_empty());
}

/// Reject parsed browser fields that do not belong to the sealed static request.
#[test]
fn browser_execution_keeps_parsed_input_bound_to_sealed_ingress() {
    let mut policy = Policy;
    let mut assets = Assets;
    let mut browser = Browser;
    let selected = settle(web("GET", "/callback").dispatch(
        static_request("GET", "/callback"),
        None,
        &mut policy,
        Some(&mut assets),
        &mut browser,
    ));
    let WebStaticDispatch::Browser(route) = selected else {
        panic!("GET browser navigation must reach its typed owner");
    };
    let matching = BrowserNavigationInput {
        url: ParsedPublicUrl {
            hostname: "ferry.fyi",
            pathname: "/callback",
            raw_search: "",
        },
        effective_origin: "http://ferry.fyi",
        ssr_enabled: true,
    };
    assert!(route.accepts_input(matching));
    assert!(!route.accepts_input(BrowserNavigationInput {
        url: ParsedPublicUrl {
            pathname: "/api/user",
            ..matching.url
        },
        ..matching
    }));
    let mismatch_context = body_context();
    let metadata = BodyMeta {
        has_body: false,
        application_json: false,
        charset: None,
        declared: DeclaredLength::Absent,
        coding: ContentCoding::Identity,
    };
    let WebBodyPreparation::Static(mismatch_web) =
        selected_web_with_context("GET", "/callback", mismatch_context).prepare(metadata, no_codec)
    else {
        panic!("bodyless mismatch fixture must admit static dispatch");
    };
    let mismatch = settle(mismatch_web.dispatch(
        static_request("GET", "/api/user"),
        None,
        &mut policy,
        Some(&mut assets),
        &mut browser,
    ));
    let WebStaticDispatch::Mismatch { context, .. } = mismatch else {
        panic!("substituted target must retain mismatch ownership");
    };
    assert_eq!(context.accept, mismatch_context.accept);
    assert_eq!(
        context.freshness.if_none_match,
        mismatch_context.freshness.if_none_match
    );
}
