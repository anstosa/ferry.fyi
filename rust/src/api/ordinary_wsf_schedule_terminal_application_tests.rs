use std::{
    convert::Infallible,
    future::Future,
    pin::pin,
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    api::{
        ordinary_intake_terminal::OrdinaryTerminalError,
        ordinary_schedule_read_application::OrdinaryCurrentServiceDatePort,
        public_schedule_service::{
            PublicScheduleCachePort, PublicSchedulePassivePort, PublicScheduleRefreshInput,
            PublicScheduleServiceError,
        },
    },
    contract::{Schedule, Vessel, WsfStatus},
    http::{
        api_policy::ErrorHints,
        body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
        body_policy::{BodyMeta, ContentCoding, DeclaredLength},
        buffered_response_writer::{BufferedHeaderName, BufferedHeaderValue, BufferedResponseSink},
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
        wsf_bulletin_cache::WsfBulletinNormalizationAuthority,
        wsf_route_static_authority::WsfRouteStaticMetadata,
        wsf_terminal_cache_effects::WsfRefreshTerminalCache,
    },
    persistence::wsf_terminal_docks_sql::{
        WSF_TERMINAL_DOCKS_SCAN_SQL, WsfTerminalDockSqlRow, WsfTerminalDockSqlTransport,
    },
};

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// reject codec use because every fixture request is bodyless.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected schedule-terminal codec")
    }

    /// reject codec completion because every fixture request is bodyless.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected schedule-terminal codec completion")
    }
}

struct NoParser;

impl OrdinaryCommonJsonDecoder for NoParser {
    type Decoded = ();

    /// reject JSON parsing because every selected WSF request is a read.
    fn decode(&mut self, _: &[u8]) -> Result<Self::Decoded, OrdinaryJsonDecodeFailure> {
        panic!("unexpected schedule-terminal parser")
    }
}

/// complete actual bodyless ordinary parsing and policy admission.
fn parsed<'request>(
    method: &'request str,
    target: &'request str,
) -> OrdinaryParsedDispatch<'request, ()> {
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
        panic!("schedule-terminal read did not select bodyless admission")
    };
    let decoded = body
        .decode(&mut NoParser)
        .unwrap_or_else(|_| panic!("bodyless schedule-terminal decoding failed"));
    decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: (method == "OPTIONS").then_some("https://ferry.fyi"),
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.68").unwrap(),
                now_ms: 1_000,
                partition_digest: [6, 8, 6, 8, 6, 8],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("ordinary admission sampled status"),
        )
        .unwrap()
}

/// poll one source-only future whose in-memory effects settle immediately.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("schedule-terminal fixture remained pending"),
    }
}

struct DatePort {
    reads: usize,
    value: String,
}

impl DatePort {
    /// construct one observable current service-date owner.
    fn new(value: &str) -> Self {
        Self {
            reads: 0,
            value: value.into(),
        }
    }
}

impl OrdinaryCurrentServiceDatePort for DatePort {
    /// return the retained valid date only for a selected current schedule.
    fn current_service_date(&mut self) -> super::super::current_schedule::CurrentServiceDate<'_> {
        self.reads += 1;
        super::super::current_schedule::CurrentServiceDate::new(&self.value)
            .expect("fixture current date is valid")
    }
}

struct SchedulePort {
    live: ExactForecastLiveScheduleHandle,
    named: ReviewedPublicForecastNamedZones,
    trace: Vec<String>,
}

impl SchedulePort {
    /// construct one already-ready schedule without provider or database effects.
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

    /// return only the exact expected live cache identity.
    fn cached_schedule(&mut self, key: &str) -> Option<Self::LiveHandle> {
        self.trace.push(format!("cache:{key}"));
        let matches = self.live.read(|value| value.schedule.key == key);
        matches.then(|| self.live.clone())
    }

    /// freeze the existing generated schedule after readiness completes.
    fn project_live_schedule(&mut self, original: &Self::LiveHandle) -> Self::LiveSnapshot {
        self.trace.push("project".into());
        original.read(|value| value.schedule.clone())
    }

    /// sample one stable instant at each existing service clock step.
    fn now_milliseconds(&mut self) -> f64 {
        self.trace.push("clock".into());
        1_795_521_600_250.0
    }
}

impl PublicScheduleHistoricalPort for SchedulePort {
    type Error = Infallible;

    /// reject historical storage because every schedule fixture is a live cache hit.
    async fn read_ordered_public_crossings<'a>(
        &'a mut self,
        _: PublicScheduleHistoricalQuery<'a>,
    ) -> Result<Vec<PublicHistoricalCrossing>, Self::Error> {
        panic!("live fixture queried historical crossings")
    }

    /// reject historical vessel lookup for a live cache hit.
    fn cached_historical_vessel(&mut self, _: &str) -> Option<Vessel> {
        panic!("live fixture requested historical vessel")
    }

    /// reject historical identifier formatting for a live cache hit.
    fn historical_wuid(&mut self, _: f64) -> Result<String, Self::Error> {
        panic!("live fixture requested historical WUID")
    }
}

impl PublicForecastNamedZones for SchedulePort {
    /// delegate bounded named-zone evidence to the reviewed source authority.
    fn offset_seconds(
        &mut self,
        name: &str,
        utc_millis: i64,
    ) -> Result<Option<i32>, PublicForecastNamedZoneError> {
        self.named.offset_seconds(name, utc_millis)
    }

    /// preserve the reviewed named-zone offset bounds.
    fn offset_bounds_seconds(&self, name: &str) -> (i32, i32) {
        self.named.offset_bounds_seconds(name)
    }
}

impl PublicSchedulePassivePort for SchedulePort {
    /// reject readiness fallback because the live cache is already ready.
    fn core_ready(&mut self) -> bool {
        panic!("live fixture requested core readiness")
    }
}

impl PublicForecastTimerPort for SchedulePort {
    type Handle = ();

    /// reject timer creation because the live schedule is already ready.
    fn start_public_forecast_timer(&mut self, _: u64, _: PublicForecastTimeout) {
        panic!("ready schedule started a forecast timer")
    }
}

impl ForecastWorkerPrivateCrossingPort for SchedulePort {
    /// reject private crossing access because the live schedule is already ready.
    fn observe_private_crossing(
        &mut self,
        _: ForecastWorkerCrossingIdentity<'_>,
    ) -> ForecastWorkerPrivateCrossingObservation {
        panic!("ready schedule inspected a private crossing")
    }
}

impl PublicScheduleActivePort for SchedulePort {
    /// reject provider refresh because the live schedule is already ready.
    fn launch_live_refresh(&mut self, _: PublicScheduleRefreshInput, _: PublicLiveScheduleWork) {
        panic!("ready schedule launched a provider refresh")
    }

    /// reject forecast work because the live schedule is already ready.
    fn launch_schedule_forecast(&mut self, _: PublicForecastWorkerStart) {
        panic!("ready schedule launched forecast work")
    }
}

impl PublicScheduleRouteStatusPort for SchedulePort {
    /// sample final WSF status only after schedule projection.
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
    /// reject error hints because every schedule fixture is a live cache hit.
    fn schedule_error_hints<'a>(
        &self,
        _: &'a PublicScheduleServiceError<Infallible>,
    ) -> ErrorHints<'a> {
        panic!("ready schedule requested error hints")
    }
}

struct BulletinAuthority;

impl WsfBulletinNormalizationAuthority for BulletinAuthority {
    type HtmlError = ();
    type ParsedUrl = ();

    /// reject bulletin HTML conversion because the terminal cache is empty.
    fn html_to_text(&mut self, _: &str) -> Result<String, Self::HtmlError> {
        panic!("unexpected bulletin HTML")
    }

    /// reject terminal aliases because the terminal cache is empty.
    fn terminal_abbreviation(&mut self, _: &str) -> Option<String> {
        panic!("unexpected terminal alias")
    }

    /// reject static slugs because the terminal cache is empty.
    fn static_terminal_slug(&mut self, _: &str) -> Option<String> {
        panic!("unexpected terminal slug")
    }

    /// reject URL parsing because the terminal cache is empty.
    fn parse_whatwg_url(&mut self, _: &str, _: &str) -> Option<Self::ParsedUrl> {
        panic!("unexpected bulletin URL")
    }

    /// reject parsed hostname access because the terminal cache is empty.
    fn whatwg_hostname(&self, _: &Self::ParsedUrl) -> String {
        panic!("unexpected hostname")
    }

    /// reject parsed pathname access because the terminal cache is empty.
    fn whatwg_pathname(&self, _: &Self::ParsedUrl) -> String {
        panic!("unexpected pathname")
    }

    /// reject parsed query access because the terminal cache is empty.
    fn whatwg_search(&self, _: &Self::ParsedUrl) -> String {
        panic!("unexpected search")
    }

    /// reject parsed fragment access because the terminal cache is empty.
    fn whatwg_hash(&self, _: &Self::ParsedUrl) -> String {
        panic!("unexpected fragment")
    }

    /// reject parsed path mutation because the terminal cache is empty.
    fn set_whatwg_pathname(&mut self, _: &mut Self::ParsedUrl, _: &str) {
        panic!("unexpected path replacement")
    }

    /// reject URL serialization because the terminal cache is empty.
    fn whatwg_href(&self, _: &Self::ParsedUrl) -> String {
        panic!("unexpected href")
    }

    /// reject host-profile lookup because the terminal cache is empty.
    fn is_ferry_fyi_public_host(&mut self, _: &str) -> bool {
        panic!("unexpected host check")
    }
}

struct Docks(usize);

impl WsfTerminalDockSqlTransport for Docks {
    type Error = ();
    type LoadFuture<'a> = std::future::Ready<Result<Vec<WsfTerminalDockSqlRow>, Self::Error>>;

    /// return one inert empty dock scan through the existing typed SQL boundary.
    fn load_terminal_docks<'a>(&'a mut self, sql: &'static str) -> Self::LoadFuture<'a> {
        assert_eq!(sql, WSF_TERMINAL_DOCKS_SCAN_SQL);
        self.0 += 1;
        std::future::ready(Ok(Vec::new()))
    }
}

struct TerminalStatus(usize);

impl WsfPublicRouteStatusPort for TerminalStatus {
    /// count only status samples selected by the terminal owner.
    fn wsf_status(&mut self) -> WsfStatus {
        self.0 += 1;
        WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SinkError {
    Refused,
}

#[derive(Default)]
struct Sink {
    bodies: Vec<Option<Vec<u8>>>,
    fail_status: bool,
    set: Vec<BufferedHeaderName>,
    statuses: Vec<u16>,
}

impl BufferedResponseSink for Sink {
    type Error = SinkError;

    /// retain or deliberately refuse the selected status without transmitting it.
    fn status(&mut self, status: u16) -> Result<(), Self::Error> {
        // fail only at the first physical writer step selected by the fixture
        if self.fail_status {
            return Err(SinkError::Refused);
        }
        self.statuses.push(status);
        Ok(())
    }

    /// retain typed set-header ownership without formatting a header.
    fn set(
        &mut self,
        name: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        self.set.push(name);
        Ok(())
    }

    /// accept typed append-header ownership without physical output.
    fn append(
        &mut self,
        _: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        Ok(())
    }

    /// accept the existing Vary tokens without physical output.
    fn vary(&mut self, _: &str) -> Result<(), Self::Error> {
        Ok(())
    }

    /// accept typed header removal without physical output.
    fn remove(&mut self, _: BufferedHeaderName) -> Result<(), Self::Error> {
        Ok(())
    }

    /// copy representation bytes instead of transmitting them.
    fn end(&mut self, body: Option<&[u8]>) -> Result<(), Self::Error> {
        self.bodies.push(body.map(<[u8]>::to_vec));
        Ok(())
    }
}

/// execute one fixture through both canonical application owners and the typed sink.
fn execute<'request>(
    dispatch: OrdinaryParsedDispatch<'request, ()>,
    dates: &mut DatePort,
    schedule: &mut SchedulePort,
    docks: &mut Docks,
    terminal_status: &mut TerminalStatus,
    sink: &mut Sink,
) -> Result<Option<OrdinaryParsedDispatch<'request, ()>>, OrdinaryTerminalError<SinkError>> {
    let service = PublicScheduleService::default();
    let terminals = WsfRefreshTerminalCache::<WsfRouteStaticMetadata>::new();
    let mut warn = |_| panic!("unexpected terminal dock warning");
    let mut bulletin_authority = BulletinAuthority;
    settle(execute_ordinary_wsf_schedule_terminal(
        dispatch,
        OrdinaryRuntimeEnvironment::Production,
        OrdinaryWsfScheduleTerminalPorts {
            schedule_service: &service,
            dates,
            schedule,
            terminals: &terminals,
            docks,
            warn: &mut warn,
            bulletin_authority: &mut bulletin_authority,
            terminal_status,
        },
        Freshness::default(),
        sink,
    ))
}

/// current schedule executes first and writes without entering terminal effects.
#[test]
fn schedule_branch_executes_and_writes_exclusively() {
    let mut dates = DatePort::new("2026-11-24");
    let mut schedule = SchedulePort::new("2026-11-24", "5-14-2026-11-24");
    let mut docks = Docks(0);
    let mut terminal_status = TerminalStatus(0);
    let mut sink = Sink::default();
    let remaining = execute(
        parsed("GET", "/api/schedule/5/14"),
        &mut dates,
        &mut schedule,
        &mut docks,
        &mut terminal_status,
        &mut sink,
    )
    .unwrap();
    assert!(remaining.is_none());
    assert_eq!(dates.reads, 1);
    assert_eq!(schedule.trace[0], "cache:5-14-2026-11-24");
    assert_eq!(docks.0, 0);
    assert_eq!(terminal_status.0, 0);
    assert_eq!(sink.statuses, [200]);
    assert!(sink.set.contains(&BufferedHeaderName::ContentType));
    let body = std::str::from_utf8(sink.bodies[0].as_deref().unwrap()).unwrap();
    assert!(body.contains("\"key\":\"5-14-2026-11-24\""));
}

/// terminal directory executes without entering the unselected schedule application.
#[test]
fn terminal_branch_executes_without_schedule_owner() {
    let mut dates = DatePort::new("2026-11-24");
    let mut schedule = SchedulePort::new("2026-11-24", "5-14-2026-11-24");
    let mut docks = Docks(0);
    let mut terminal_status = TerminalStatus(0);
    let mut sink = Sink::default();
    let remaining = execute(
        parsed("HEAD", "/api/terminals"),
        &mut dates,
        &mut schedule,
        &mut docks,
        &mut terminal_status,
        &mut sink,
    )
    .unwrap();
    assert!(remaining.is_none());
    assert_eq!(dates.reads, 0);
    assert!(schedule.trace.is_empty());
    assert_eq!(docks.0, 1);
    assert_eq!(terminal_status.0, 1);
    assert_eq!(sink.statuses, [200]);
    assert_eq!(sink.bodies, [None]);
}

/// an admitted unselected WSF endpoint retains its exact original request owner.
#[test]
fn unrelated_admitted_request_is_preserved() {
    let mut dates = DatePort::new("2026-11-24");
    let mut schedule = SchedulePort::new("2026-11-24", "5-14-2026-11-24");
    let mut docks = Docks(0);
    let mut terminal_status = TerminalStatus(0);
    let mut sink = Sink::default();
    let remaining = execute(
        parsed("GET", "/api/vessels"),
        &mut dates,
        &mut schedule,
        &mut docks,
        &mut terminal_status,
        &mut sink,
    )
    .unwrap()
    .expect("unselected admitted request disappeared");
    let OrdinaryParsedDispatch::Admitted(request) = remaining else {
        panic!("unselected admitted request changed dispatch state")
    };
    assert_eq!(request.ingress().request().target, "/api/vessels");
    assert_eq!(dates.reads, 0);
    assert!(schedule.trace.is_empty());
    assert_eq!(docks.0, 0);
    assert_eq!(terminal_status.0, 0);
    assert!(sink.statuses.is_empty());
}

/// held preflight bypasses both applications and remains the exact parser-owned variant.
#[test]
fn held_preflight_is_preserved_without_effects() {
    let mut dates = DatePort::new("2026-11-24");
    let mut schedule = SchedulePort::new("2026-11-24", "5-14-2026-11-24");
    let mut docks = Docks(0);
    let mut terminal_status = TerminalStatus(0);
    let mut sink = Sink::default();
    let remaining = execute(
        parsed("OPTIONS", "/api/terminals"),
        &mut dates,
        &mut schedule,
        &mut docks,
        &mut terminal_status,
        &mut sink,
    )
    .unwrap()
    .expect("held preflight disappeared");
    assert!(matches!(
        remaining,
        OrdinaryParsedDispatch::PreflightHeld { .. }
    ));
    assert_eq!(dates.reads, 0);
    assert!(schedule.trace.is_empty());
    assert_eq!(docks.0, 0);
    assert_eq!(terminal_status.0, 0);
    assert!(sink.statuses.is_empty());
}

/// typed sink failure returns through the common terminal error without branch fallback.
#[test]
fn sink_error_is_typed_and_stops_after_schedule_selection() {
    let mut dates = DatePort::new("2026-11-24");
    let mut schedule = SchedulePort::new("2026-11-24", "5-14-2026-11-24");
    let mut docks = Docks(0);
    let mut terminal_status = TerminalStatus(0);
    let mut sink = Sink {
        fail_status: true,
        ..Sink::default()
    };
    let error = match execute(
        parsed("GET", "/api/schedule/5/14"),
        &mut dates,
        &mut schedule,
        &mut docks,
        &mut terminal_status,
        &mut sink,
    ) {
        Ok(_) => panic!("sink refusal unexpectedly succeeded"),
        Err(error) => error,
    };
    assert!(matches!(
        error,
        OrdinaryTerminalError::Output(SinkError::Refused)
    ));
    assert_eq!(dates.reads, 1);
    assert_eq!(docks.0, 0);
    assert_eq!(terminal_status.0, 0);
    assert!(sink.statuses.is_empty());
}
