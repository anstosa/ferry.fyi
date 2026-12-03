use crate::{
    contract::{Schedule, WsfStatus},
    http::{
        body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
        body_policy::{BodyMeta, ContentCoding, DeclaredLength},
        early_policy::PeerTransport,
        ingress_dispatch::{IngressRequest, dispatch_bound},
        ordinary_ingress_policy::{
            OrdinaryApiOriginInput, OrdinaryApiRateInput, OrdinaryApiRateLimits,
        },
        ordinary_request_body::{
            BoundOrdinaryApplicationRequest, OrdinaryBodyPreparation, OrdinaryCommonJsonDecoder,
            OrdinaryJsonDecodeFailure, OrdinaryParsedDispatch, prepare_ordinary_request_body,
        },
        rate_limit::IpPartition,
    },
};

use super::*;

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// Bodyless schedule POSTs never allocate a content decoder.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected bodyless codec")
    }

    /// Bodyless schedule POSTs never finish a content decoder.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected bodyless codec")
    }
}

struct NoParser;

impl OrdinaryCommonJsonDecoder for NoParser {
    type Decoded = ();

    /// Bodyless schedule POSTs fall through the common parser.
    fn decode(&mut self, _: &[u8]) -> Result<(), OrdinaryJsonDecodeFailure> {
        panic!("unexpected bodyless parser")
    }
}

/// Obtain one real admitted ordinary request without a listener or external effect.
fn admitted<'request>(
    method: &'request str,
    target: &'request str,
) -> BoundOrdinaryApplicationRequest<'request, ()> {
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
        |_| -> Result<NoCodec, DecodeFailure> { panic!("unexpected codec construction") },
    ) else {
        panic!("bodyless schedule POST was not admitted")
    };
    let decoded = body
        .decode(&mut NoParser)
        .unwrap_or_else(|_| panic!("bodyless parser fallthrough failed"));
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
                now_ms: 1_000,
                partition_digest: [0; 6],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("ordinary admission sampled status"),
        )
        .unwrap()
    else {
        panic!("ordinary request did not reach the application")
    };
    request
}

struct DatePort {
    value: String,
    reads: usize,
}

impl DatePort {
    /// Bind one typed current service date with observable sampling.
    fn new(value: &str) -> Self {
        Self {
            value: value.into(),
            reads: 0,
        }
    }
}

impl OrdinaryCurrentServiceDatePort for DatePort {
    /// Validate and return the retained service date only for current POSTs.
    fn current_service_date(&mut self) -> super::super::current_schedule::CurrentServiceDate<'_> {
        self.reads += 1;
        super::super::current_schedule::CurrentServiceDate::new(&self.value)
            .expect("fixture current date")
    }
}

struct SchedulePort {
    schedule: Option<Schedule>,
    trace: Vec<String>,
}

impl SchedulePort {
    /// Construct one available in-memory schedule without physical read authority.
    fn available(date: &str, key: &str) -> Self {
        Self {
            schedule: Some(Schedule {
                date: date.into(),
                key: key.into(),
                mate_id: "14".into(),
                slots: Vec::new(),
                terminal_id: "5".into(),
                valid_range: None,
                source_updated_at: Some(Some(42.0)),
            }),
            trace: Vec::new(),
        }
    }

    /// Construct one cache miss without any fallback authority.
    fn missing() -> Self {
        Self {
            schedule: None,
            trace: Vec::new(),
        }
    }
}

impl PublicScheduleCachePort for SchedulePort {
    type LiveHandle = ();
    type LiveSnapshot = Schedule;

    /// Read only the controlled exact in-memory cache identity.
    fn cached_schedule(&mut self, key: &str) -> Option<Self::LiveHandle> {
        self.trace.push(format!("cache:{key}"));
        self.schedule
            .as_ref()
            .is_some_and(|schedule| schedule.key == key)
            .then_some(())
    }

    /// Project the controlled cache value without provider or history access.
    fn project_live_schedule(&mut self, _: &Self::LiveHandle) -> Self::LiveSnapshot {
        self.trace.push("project".into());
        self.schedule.clone().expect("available cache fixture")
    }

    /// Return one stable response timestamp for an available cache value.
    fn now_milliseconds(&mut self) -> f64 {
        self.trace.push("clock".into());
        1_795_521_600_250.0
    }
}

impl PublicScheduleRouteStatusPort for SchedulePort {
    /// Sample final WSF status after every cache-only route effect.
    fn wsf_status(&mut self) -> WsfStatus {
        self.trace.push("status".into());
        WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        }
    }
}

/// Current POST uses the typed date owner, exact cache key, ordinary envelope, and POST sender.
#[test]
fn current_post_executes_exact_cache_only_owner() {
    let service = PublicScheduleService::default();
    let mut dates = DatePort::new("2026-11-25");
    let mut ports = SchedulePort::available("2026-11-25", "7-3-2026-11-25");
    let result = execute_ordinary_cached_schedule_post(
        admitted("POST", "/api/schedule/7/3"),
        OrdinaryRuntimeEnvironment::Production,
        &service,
        &mut dates,
        &mut ports,
    )
    .expect("current schedule POST wire");
    let OrdinaryCachedSchedulePost::Response(response) = result else {
        panic!("current schedule POST route missing")
    };
    let initial = response.plan(Freshness::default());
    let etag = initial
        .buffered
        .etag
        .as_deref()
        .expect("schedule POST etag")
        .to_owned();
    let conditional = response.plan(Freshness {
        if_none_match: Some(&etag),
        ..Default::default()
    });

    assert_eq!(dates.reads, 1);
    assert_eq!(
        ports.trace,
        ["cache:7-3-2026-11-25", "project", "clock", "status"]
    );
    assert_eq!(response.allow_origin, Some("*"));
    assert_eq!(response.vary_append, None);
    assert_eq!(response.cache.cache_control, Some("no-store"));
    assert_eq!(response.cache.cdn_cache_control, Some("no-store"));
    assert_eq!(response.cache.surrogate_control, Some("no-store"));
    assert_eq!(response.strict_transport_security, Some("max-age=15552000"));
    assert!(
        response
            .rate
            .as_ref()
            .is_some_and(|rate| rate.rate_limit.contains("anonymous-read"))
    );
    assert!(response.representation().starts_with(b"{\"wsfStatus\":{"));
    assert!(
        std::str::from_utf8(response.representation())
            .expect("schedule utf8")
            .contains("\"key\":\"7-3-2026-11-25\"")
    );
    assert_eq!(conditional.buffered.status, 200);
    assert!(conditional.buffered.body.is_some());
    assert_eq!(
        conditional.content_type,
        Some("application/json; charset=utf-8")
    );
    assert_eq!(conditional.robots, None);
    assert_eq!(conditional.www_authenticate, None);
}

/// Dated POST retains percent-decoded parameters and never samples the current date.
#[test]
fn dated_post_uses_decoded_cache_key_and_missing_response() {
    let service = PublicScheduleService::default();
    let mut dates = DatePort::new("2026-11-25");
    let mut ports = SchedulePort::missing();
    let result = execute_ordinary_cached_schedule_post(
        admitted(
            "POST",
            "/api/schedule/departing%2Ffixture/arriving%20fixture/2026-W48-3",
        ),
        OrdinaryRuntimeEnvironment::Production,
        &service,
        &mut dates,
        &mut ports,
    )
    .expect("dated schedule POST wire");
    let OrdinaryCachedSchedulePost::Response(response) = result else {
        panic!("dated schedule POST route missing")
    };
    let plan = response.plan(Freshness::default());

    assert_eq!(dates.reads, 0);
    assert_eq!(
        ports.trace,
        [
            "cache:departing/fixture-arriving fixture-2026-W48-3",
            "status"
        ]
    );
    assert_eq!(plan.buffered.status, 404);
    assert_eq!(plan.robots, Some("noindex, noarchive"));
    assert!(
        response
            .representation()
            .ends_with(b"\"body\":{\"error\":\"resource_not_found\"}}")
    );
}

/// Unrelated admitted requests leave date and cache owners untouched.
#[test]
fn unrelated_admitted_request_remains_owned() {
    let service = PublicScheduleService::default();
    let mut dates = DatePort::new("2026-11-25");
    let mut ports = SchedulePort::missing();
    let result = execute_ordinary_cached_schedule_post(
        admitted("GET", "/api/features"),
        OrdinaryRuntimeEnvironment::Production,
        &service,
        &mut dates,
        &mut ports,
    )
    .expect("unrelated schedule POST handoff");
    let OrdinaryCachedSchedulePost::Other(request) = result else {
        panic!("schedule POST consumed an unrelated owner")
    };

    assert_eq!(request.ingress().request().target, "/api/features");
    assert_eq!(dates.reads, 0);
    assert!(ports.trace.is_empty());
}
