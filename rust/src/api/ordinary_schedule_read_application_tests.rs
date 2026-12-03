use std::{
    convert::Infallible,
    future::Future,
    pin::pin,
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    api::public_schedule_service::{
        PublicScheduleCachePort, PublicSchedulePassivePort, PublicScheduleRefreshInput,
        PublicScheduleServiceError,
    },
    contract::{Schedule, Vessel, WsfStatus},
    http::{
        api_policy::ErrorHints,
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
    jobs::{
        forecast_exact_async_custody::{
            ExactForecastLiveSchedule, ExactForecastLiveScheduleHandle,
        },
        forecast_public_background_refresh::PublicForecastWorkerStart,
        forecast_public_named_zone::{
            PublicForecastNamedZoneError, PublicForecastNamedZones,
            ReviewedPublicForecastNamedZones,
        },
        forecast_public_request::PublicForecastTimerPort,
        forecast_public_wait::PublicForecastTimeout,
        forecast_worker_input::{
            ForecastWorkerCrossingIdentity, ForecastWorkerPrivateCrossingObservation,
            ForecastWorkerPrivateCrossingPort,
        },
        public_schedule_historical_read::{
            PublicHistoricalCrossing, PublicScheduleHistoricalPort, PublicScheduleHistoricalQuery,
        },
        public_schedule_live_refresh::PublicLiveScheduleWork,
    },
};

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// Bodyless reads never allocate a content decoder.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected read codec")
    }

    /// Bodyless reads never finish a content decoder.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected read codec completion")
    }
}

struct NoParser;

impl OrdinaryCommonJsonDecoder for NoParser {
    type Decoded = ();

    /// Bodyless reads never invoke the common JSON parser.
    fn decode(&mut self, _: &[u8]) -> Result<(), OrdinaryJsonDecodeFailure> {
        panic!("unexpected read parser")
    }
}

/// Obtain one real admitted ordinary request without a listener or external effect.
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
                now_ms: 1_000,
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

/// Poll one cache-ready route future without an async runtime.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    // every retained fixture dependency settles during the first poll
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("cache-ready fixture unexpectedly pending"),
    }
}

struct DatePort {
    value: String,
    reads: usize,
}

impl DatePort {
    /// Bind one typed current-date owner with observable sampling.
    fn new(value: &str) -> Self {
        Self {
            value: value.into(),
            reads: 0,
        }
    }
}

impl OrdinaryCurrentServiceDatePort for DatePort {
    /// Validate and return the retained current service date exactly when requested.
    fn current_service_date(&mut self) -> CurrentServiceDate<'_> {
        self.reads += 1;
        CurrentServiceDate::new(&self.value).expect("fixture current date is valid")
    }
}

struct SchedulePort {
    live: ExactForecastLiveScheduleHandle,
    named: ReviewedPublicForecastNamedZones,
    trace: Vec<String>,
}

impl SchedulePort {
    /// Build one already-ready in-memory schedule with no physical read authority.
    fn new(date: &str, key: &str) -> Self {
        Self {
            live: ExactForecastLiveScheduleHandle::new(ExactForecastLiveSchedule {
                schedule: Schedule {
                    date: date.into(),
                    key: key.into(),
                    mate_id: "14".into(),
                    slots: Vec::new(),
                    terminal_id: "5".into(),
                    valid_range: None,
                    source_updated_at: Some(Some(42.0)),
                },
                forecast_source_updated_at: Some(Some(42.0)),
            }),
            named: ReviewedPublicForecastNamedZones,
            trace: Vec::new(),
        }
    }
}

impl PublicScheduleCachePort for SchedulePort {
    type LiveHandle = ExactForecastLiveScheduleHandle;
    type LiveSnapshot = Schedule;

    /// Return only the exact expected live cache identity.
    fn cached_schedule(&mut self, key: &str) -> Option<Self::LiveHandle> {
        self.trace.push(format!("cache:{key}"));
        let matches = self.live.read(|value| value.schedule.key == key);
        matches.then(|| self.live.clone())
    }

    /// Freeze the existing generated schedule after readiness has completed.
    fn project_live_schedule(&mut self, original: &Self::LiveHandle) -> Self::LiveSnapshot {
        self.trace.push("project".into());
        original.read(|value| value.schedule.clone())
    }

    /// Sample one stable response instant at each existing service clock step.
    fn now_milliseconds(&mut self) -> f64 {
        self.trace.push("clock".into());
        1_795_521_600_250.0
    }
}

impl PublicScheduleHistoricalPort for SchedulePort {
    type Error = Infallible;

    /// A live cache hit cannot query historical storage.
    async fn read_ordered_public_crossings<'a>(
        &'a mut self,
        _: PublicScheduleHistoricalQuery<'a>,
    ) -> Result<Vec<PublicHistoricalCrossing>, Self::Error> {
        panic!("live fixture queried historical crossings")
    }

    /// A live cache hit cannot resolve historical vessels.
    fn cached_historical_vessel(&mut self, _: &str) -> Option<Vessel> {
        panic!("live fixture requested historical vessel")
    }

    /// A live cache hit cannot format historical identifiers.
    fn historical_wuid(&mut self, _: f64) -> Result<String, Self::Error> {
        panic!("live fixture requested historical WUID")
    }
}

impl PublicForecastNamedZones for SchedulePort {
    /// Delegate bounded named-zone evidence to the reviewed source authority.
    fn offset_seconds(
        &mut self,
        name: &str,
        utc_millis: i64,
    ) -> Result<Option<i32>, PublicForecastNamedZoneError> {
        self.named.offset_seconds(name, utc_millis)
    }

    /// Preserve the reviewed named-zone offset bounds.
    fn offset_bounds_seconds(&self, name: &str) -> (i32, i32) {
        self.named.offset_bounds_seconds(name)
    }
}

impl PublicSchedulePassivePort for SchedulePort {
    /// A live cache hit never concludes an empty read.
    fn core_ready(&mut self) -> bool {
        panic!("live fixture requested core readiness")
    }
}

impl PublicForecastTimerPort for SchedulePort {
    type Handle = ();

    /// An already-ready live schedule cannot start a request timer.
    fn start_public_forecast_timer(&mut self, _: u64, _: PublicForecastTimeout) {
        panic!("ready schedule started a forecast timer")
    }
}

impl ForecastWorkerPrivateCrossingPort for SchedulePort {
    /// An already-ready live schedule cannot inspect a private crossing.
    fn observe_private_crossing(
        &mut self,
        _: ForecastWorkerCrossingIdentity<'_>,
    ) -> ForecastWorkerPrivateCrossingObservation {
        panic!("ready schedule inspected a private crossing")
    }
}

impl PublicScheduleActivePort for SchedulePort {
    /// A live cache hit cannot launch a provider refresh.
    fn launch_live_refresh(&mut self, _: PublicScheduleRefreshInput, _: PublicLiveScheduleWork) {
        panic!("live fixture launched a provider refresh")
    }

    /// An already-ready live schedule cannot launch forecast work.
    fn launch_schedule_forecast(&mut self, _: PublicForecastWorkerStart) {
        panic!("ready schedule launched forecast work")
    }
}

impl PublicScheduleRouteStatusPort for SchedulePort {
    /// Sample the final ordinary WSF status after schedule projection.
    fn wsf_status(&mut self) -> WsfStatus {
        self.trace.push("status".into());
        WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        }
    }
}

impl PublicScheduleRouteErrorPort<Infallible> for SchedulePort {
    /// A ready cache hit cannot enter the route exception encoder.
    fn schedule_error_hints<'a>(
        &self,
        _: &'a PublicScheduleServiceError<Infallible>,
    ) -> ErrorHints<'a> {
        panic!("ready schedule requested error hints")
    }
}

/// Execute one canonical schedule route through the complete admitted application boundary.
fn execute<'request>(
    method: &'request str,
    target: &'request str,
    dates: &mut DatePort,
    ports: &mut SchedulePort,
) -> OrdinaryScheduleReadResponse<'request> {
    let service = PublicScheduleService::default();
    let OrdinaryScheduleRead::Response(response) = settle(execute_ordinary_schedule_read(
        admitted(method, target),
        OrdinaryRuntimeEnvironment::Production,
        &service,
        dates,
        ports,
    ))
    .unwrap() else {
        panic!("canonical schedule route was not consumed")
    };
    response
}

/// Current GET composes canonical service bytes with every admitted outer response field.
#[test]
fn current_get_retains_exact_outer_response() {
    let mut dates = DatePort::new("2026-11-24");
    let mut ports = SchedulePort::new("2026-11-24", "5-14-2026-11-24");
    let response = execute("GET", "/api/schedule/5/14", &mut dates, &mut ports);
    let plan = response.plan(Freshness::default());
    assert_eq!(dates.reads, 1);
    assert_eq!(
        ports.trace,
        [
            "cache:5-14-2026-11-24",
            "clock",
            "project",
            "clock",
            "status"
        ]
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
    assert_eq!(plan.buffered.status, 200);
    assert_eq!(plan.content_type, Some("application/json; charset=utf-8"));
    assert_eq!(plan.robots, None);
    assert_eq!(plan.www_authenticate, None);
    assert!(plan.buffered.etag.is_some());
    assert!(plan.buffered.body.is_some());
    assert!(
        std::str::from_utf8(response.representation())
            .unwrap()
            .contains("\"key\":\"5-14-2026-11-24\"")
    );
}

/// Dated HEAD preserves its explicit date and never samples the current-date owner.
#[test]
fn dated_head_bypasses_current_date_and_suppresses_body() {
    let mut dates = DatePort::new("2026-11-25");
    let mut ports = SchedulePort::new("2026-W48-2", "5-14-2026-W48-2");
    let response = execute(
        "HEAD",
        "/api/schedule/5/14/2026-W48-2",
        &mut dates,
        &mut ports,
    );
    let plan = response.plan(Freshness::default());
    assert_eq!(dates.reads, 0);
    assert_eq!(ports.trace[0], "cache:5-14-2026-W48-2");
    assert_eq!(plan.buffered.status, 200);
    assert_eq!(plan.buffered.body, None);
    assert!(matches!(
        plan.buffered.content_length,
        ContentLengthPlan::Set(length) if length > 0
    ));
    assert_eq!(plan.content_type, Some("application/json; charset=utf-8"));
}

/// Conditional current reads reuse the route representation and strip entity-only fields.
#[test]
fn current_revalidation_uses_existing_buffered_sender() {
    let mut dates = DatePort::new("2026-11-24");
    let mut ports = SchedulePort::new("2026-11-24", "5-14-2026-11-24");
    let response = execute("GET", "/api/schedule/5/14", &mut dates, &mut ports);
    let tag = response
        .plan(Freshness::default())
        .buffered
        .etag
        .expect("ordinary response generates a strong tag");
    let plan = response.plan(Freshness {
        if_none_match: Some(&tag),
        ..Freshness::default()
    });
    assert_eq!(plan.buffered.status, 304);
    assert_eq!(plan.buffered.body, None);
    assert_eq!(plan.content_type, None);
    assert_eq!(plan.buffered.content_length, ContentLengthPlan::Remove);
    assert_eq!(response.allow_origin, Some("*"));
    assert!(response.rate.is_some());
}

/// Unrelated admitted WSF reads retain their original owner and execute no schedule effects.
#[test]
fn unrelated_request_is_returned_unchanged() {
    let mut dates = DatePort::new("2026-11-24");
    let mut ports = SchedulePort::new("2026-11-24", "5-14-2026-11-24");
    let service = PublicScheduleService::default();
    let OrdinaryScheduleRead::Other(request) = settle(execute_ordinary_schedule_read(
        admitted("GET", "/api/vessels"),
        OrdinaryRuntimeEnvironment::Production,
        &service,
        &mut dates,
        &mut ports,
    ))
    .unwrap() else {
        panic!("unrelated WSF route was consumed")
    };
    assert_eq!(request.ingress().request().target, "/api/vessels");
    assert_eq!(dates.reads, 0);
    assert!(ports.trace.is_empty());
}
