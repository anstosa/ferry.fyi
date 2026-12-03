use super::*;
use crate::{
    contract::WsfStatus,
    http::{
        body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
        body_policy::{BodyMeta, ContentCoding, DeclaredLength},
        buffered_response::ContentLengthPlan,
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
    jobs::wsf_vessel_model_cache::WsfVesselModelCache,
};

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// Bodyless reads never need a codec.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected read codec")
    }

    /// Bodyless reads never need codec completion.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected read codec")
    }
}

struct NoParser;

impl OrdinaryCommonJsonDecoder for NoParser {
    type Decoded = ();

    /// Bodyless reads fall through the common parser.
    fn decode(&mut self, _: &[u8]) -> Result<(), OrdinaryJsonDecodeFailure> {
        panic!("unexpected read parsing")
    }
}

struct Bulletins;
impl BulletinFreshness for Bulletins {
    /// Return one inert published marker.
    fn bulletin_source_updated_at(&self) -> Option<f64> {
        Some(100.0)
    }

    /// The freshness read never consults the refresh clock.
    fn now_ms(&self) -> i64 {
        panic!("unexpected bulletin refresh clock")
    }
}

struct Status(usize);
impl WsfPublicRouteStatusPort for Status {
    /// Observe status sampling only by the actual route.
    fn wsf_status(&mut self) -> WsfStatus {
        self.0 += 1;
        WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        }
    }
}

/// Obtain a real admitted request without physical middleware effects.
fn admitted<'a>(method: &'a str, target: &'a str) -> BoundOrdinaryApplicationRequest<'a, ()> {
    let ingress = dispatch_bound(IngressRequest {
        production: true,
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
        |_| -> Result<NoCodec, DecodeFailure> { panic!("no codec") },
    ) else {
        panic!("read body ownership")
    };
    let decoded = body
        .decode(&mut NoParser)
        .unwrap_or_else(|_| panic!("read parser fallthrough"));
    let OrdinaryParsedDispatch::Admitted(request) = decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: None,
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
            || panic!("normal admission must not sample status"),
        )
        .unwrap()
    else {
        panic!("ordinary read admission")
    };
    request
}

/// Execute a selected cached route through the full admitted response boundary.
fn execute<'a>(
    method: &'a str,
    target: &'a str,
    status: &mut Status,
) -> OrdinaryWsfReadResponse<'a> {
    let cache = WsfVesselModelCache::new();
    let OrdinaryWsfRead::Response(reply) = execute_cached_wsf_read(
        admitted(method, target),
        OrdinaryRuntimeEnvironment::Production,
        &cache.read_view(),
        &Bulletins,
        status,
    ) else {
        panic!("cached route missing")
    };
    reply
}

/// The normal cached read combines route bytes and actual middleware state.
#[test]
fn vessel_directory_retains_outer_headers() {
    let mut status = Status(0);
    let reply = execute("GET", "/api/vessels", &mut status);
    let plan = reply.plan(Freshness::default());
    assert_eq!(status.0, 1);
    assert_eq!(reply.allow_origin, Some("*"));
    assert_eq!(reply.cache.cache_control, Some("no-store"));
    assert_eq!(reply.strict_transport_security, Some("max-age=15552000"));
    assert!(
        reply
            .rate
            .as_ref()
            .unwrap()
            .rate_limit
            .contains("anonymous-read")
    );
    assert_eq!(plan.buffered.status, 200);
    assert_eq!(plan.content_type, Some("application/json; charset=utf-8"));
    assert!(plan.buffered.etag.is_some());
    assert!(plan.buffered.body.is_some());
}

/// The route-selected HEAD and conditional response use the same representation.
#[test]
fn cached_snapshot_head_and_revalidation() {
    let mut status = Status(0);
    let get = execute("GET", "/api/vessels/snapshot", &mut status);
    let head = execute("HEAD", "/api/vessels/snapshot", &mut status);
    let get_plan = get.plan(Freshness::default()).buffered;
    let head_plan = head.plan(Freshness::default()).buffered;
    assert_eq!(get_plan.etag, head_plan.etag);
    assert_eq!(get_plan.content_length, head_plan.content_length);
    assert!(head_plan.body.is_none());
    let conditional = get.plan(Freshness {
        if_none_match: get_plan.etag.as_deref(),
        ..Default::default()
    });
    assert_eq!(conditional.buffered.status, 304);
    assert_eq!(
        conditional.buffered.content_length,
        ContentLengthPlan::Remove
    );
    assert_eq!(conditional.content_type, None);
}

/// Detail misses and bulletin reads execute the real route owners.
#[test]
fn cached_detail_and_bulletin_dispatch() {
    let mut status = Status(0);
    let missing = execute("GET", "/api/vessels/fixture", &mut status);
    assert_eq!(missing.plan(Freshness::default()).buffered.status, 404);
    let bulletins = execute("GET", "/api/terminals/bulletins/freshness", &mut status);
    let plan = bulletins.plan(Freshness::default());
    assert_eq!(plan.buffered.status, 200);
    assert!(
        plan.buffered
            .body
            .unwrap()
            .windows(3)
            .any(|window| window == b"100")
    );
}

/// Other route owners retain their admission without sampling WSF state.
#[test]
fn unrelated_route_remains_owned_by_original_owner() {
    let mut status = Status(0);
    let cache = WsfVesselModelCache::new();
    let OrdinaryWsfRead::Other(request) = execute_cached_wsf_read(
        admitted("GET", "/api/terminals"),
        OrdinaryRuntimeEnvironment::Production,
        &cache.read_view(),
        &Bulletins,
        &mut status,
    ) else {
        panic!("unrelated terminal route consumed")
    };
    assert_eq!(request.ingress().request().target, "/api/terminals");
    assert_eq!(status.0, 0);
}

struct EmptyBulletinAuthority;
impl WsfBulletinNormalizationAuthority for EmptyBulletinAuthority {
    type HtmlError = ();
    type ParsedUrl = ();

    /// Empty cache does not resolve any bulletin source effects.
    fn html_to_text(&mut self, _: &str) -> Result<String, ()> {
        panic!("unexpected bulletin HTML")
    }
    /// Empty cache does not resolve terminal aliases.
    fn terminal_abbreviation(&mut self, _: &str) -> Option<String> {
        panic!("unexpected terminal alias")
    }
    /// Empty cache does not resolve static slugs.
    fn static_terminal_slug(&mut self, _: &str) -> Option<String> {
        panic!("unexpected terminal slug")
    }
    /// Empty cache does not parse bulletin URLs.
    fn parse_whatwg_url(&mut self, _: &str, _: &str) -> Option<()> {
        panic!("unexpected bulletin URL")
    }
    /// Empty cache does not read bulletin URL hosts.
    fn whatwg_hostname(&self, _: &()) -> String {
        panic!("unexpected hostname")
    }
    /// Empty cache does not read bulletin URL paths.
    fn whatwg_pathname(&self, _: &()) -> String {
        panic!("unexpected pathname")
    }
    /// Empty cache does not read bulletin URL searches.
    fn whatwg_search(&self, _: &()) -> String {
        panic!("unexpected search")
    }
    /// Empty cache does not read bulletin URL fragments.
    fn whatwg_hash(&self, _: &()) -> String {
        panic!("unexpected fragment")
    }
    /// Empty cache does not replace bulletin URL paths.
    fn set_whatwg_pathname(&mut self, _: &mut (), _: &str) {
        panic!("unexpected path replacement")
    }
    /// Empty cache does not serialize bulletin URLs.
    fn whatwg_href(&self, _: &()) -> String {
        panic!("unexpected href")
    }
    /// Empty cache does not check bulletin URL hosts.
    fn is_ferry_fyi_public_host(&mut self, _: &str) -> bool {
        panic!("unexpected host check")
    }
}

struct Docks(usize);
impl WsfTerminalDockSqlTransport for Docks {
    type Error = ();
    type LoadFuture<'a> = std::future::Ready<
        Result<Vec<crate::persistence::wsf_terminal_docks_sql::WsfTerminalDockSqlRow>, ()>,
    >;

    /// Observe one actual typed scan without creating a database connection.
    fn load_terminal_docks<'a>(&'a mut self, sql: &'static str) -> Self::LoadFuture<'a> {
        assert_eq!(
            sql,
            crate::persistence::wsf_terminal_docks_sql::WSF_TERMINAL_DOCKS_SCAN_SQL
        );
        self.0 += 1;
        std::future::ready(Ok(Vec::new()))
    }
}

/// Poll a fixture future whose retained effect returns immediately.
fn settle<T>(future: impl std::future::Future<Output = T>) -> T {
    use std::{
        pin::pin,
        task::{Context, Poll, Waker},
    };
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("ready fixture remained pending"),
    }
}

/// Run the actual terminal owner from a normal admitted request using inert ports.
fn terminal<'a>(
    method: &'a str,
    target: &'a str,
    docks: &mut Docks,
    status: &mut Status,
) -> OrdinaryWsfRead<'a, ()> {
    let cache = WsfRefreshTerminalCache::<WsfRouteStaticMetadata>::new();
    let mut warn = |_| panic!("unexpected dock warning");
    let mut authority = EmptyBulletinAuthority;
    settle(execute_terminal_wsf_read(
        admitted(method, target),
        OrdinaryRuntimeEnvironment::Production,
        TerminalWsfReadPorts {
            terminals: &cache,
            docks,
            warn: &mut warn,
            bulletin_authority: &mut authority,
        },
        status,
    ))
}

/// Directory dispatch observes the existing SQL boundary and retains the selected HEAD sender.
#[test]
fn terminal_directory_admits_and_executes_existing_owner() {
    let mut docks = Docks(0);
    let mut status = Status(0);
    let OrdinaryWsfRead::Response(reply) =
        terminal("HEAD", "/api/terminals", &mut docks, &mut status)
    else {
        panic!("terminal directory missing")
    };
    let plan = reply.plan(Freshness::default());
    assert_eq!(docks.0, 1);
    assert_eq!(status.0, 1);
    assert_eq!(reply.allow_origin, Some("*"));
    assert!(reply.rate.is_some());
    assert_eq!(plan.buffered.status, 200);
    assert!(plan.buffered.body.is_none());
    assert!(matches!(plan.buffered.content_length, ContentLengthPlan::Set(length) if length > 0));
}

/// Missing terminal identities preserve cache-miss readiness and never read dock storage.
#[test]
fn terminal_detail_miss_retains_existing_response() {
    let mut docks = Docks(0);
    let mut status = Status(0);
    let OrdinaryWsfRead::Response(reply) =
        terminal("GET", "/api/terminals/fixture", &mut docks, &mut status)
    else {
        panic!("terminal detail missing")
    };
    let plan = reply.plan(Freshness::default());
    assert_eq!(docks.0, 0);
    assert_eq!(status.0, 2);
    assert_eq!(plan.buffered.status, 404);
    assert_eq!(plan.robots, Some("noindex, noarchive"));
}

/// Vessel reads retained by the synchronous cache owner do not start terminal effects.
#[test]
fn terminal_owner_does_not_consume_vessel_read() {
    let mut docks = Docks(0);
    let mut status = Status(0);
    let OrdinaryWsfRead::Other(request) = terminal("GET", "/api/vessels", &mut docks, &mut status)
    else {
        panic!("vessel consumed by terminal owner")
    };
    assert_eq!(request.ingress().request().target, "/api/vessels");
    assert_eq!(docks.0, 0);
    assert_eq!(status.0, 0);
}

/// The actual admitted WSF response writes its selected bytes and metadata to the held sink.
#[test]
fn cached_wsf_response_writes_through_typed_sender() {
    use crate::http::buffered_response_writer::{
        BufferedHeaderName,
        tests::{Event, Sink},
    };
    let mut status = Status(0);
    let reply = execute("HEAD", "/api/vessels", &mut status);
    let mut sink = Sink::default();
    reply.write(Freshness::default(), &mut sink).unwrap();
    assert_eq!(sink.events.first(), Some(&Event::Status(200)));
    assert!(sink.events.contains(&Event::Set(
        BufferedHeaderName::AccessControlAllowOrigin,
        "*".into()
    )));
    assert!(
        sink.events
            .iter()
            .any(|event| matches!(event, Event::Append(BufferedHeaderName::RateLimit, _)))
    );
    assert_eq!(sink.events.last(), Some(&Event::End(None)));
}
