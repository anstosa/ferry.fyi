use std::{
    collections::BTreeSet,
    convert::Infallible,
    future::{Future, ready},
    marker::PhantomData,
    pin::{Pin, pin},
    sync::Arc,
    task::{Context, Poll, Waker},
};

use js_json_text::{Json, Kind};

use super::*;
use crate::{
    api::{
        current_schedule::CurrentServiceDate,
        fares::{
            FareCatalogProviderOutcome, FareCatalogResult, FareQuoteCandidate,
            FareQuoteProviderOutcome, PublicFareCatalogOutcome,
        },
        leaderboards::{PublicLeaderboardKind, PublicLeaderboardProfile, PublicLeaderboardRow},
        public_content_read::StartedPublicRead,
        public_fare_catalog_service::{PublicFareDiagnostic, StartedPublicFareRead},
        public_fare_task_owner::PublicFareTaskSpawner,
        public_features::{FeatureFlagName, FeatureFlagReadRequest, FeatureFlagRow},
        public_leaderboard_read::PublicLeaderboardRowsRead,
        public_schedule_service::{
            PublicScheduleCachePort, PublicSchedulePassivePort, PublicScheduleRefreshInput,
            PublicScheduleServiceError,
        },
    },
    contract::{
        FareQuote, FareQuoteRequest, FareTripRequest, LeaderboardPeriod, Schedule, Vessel,
        WsfStatus,
    },
    http::{
        api_policy::ErrorHints,
        body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
        body_policy::{BodyMeta, ContentCoding, DeclaredLength},
        buffered_response_writer::{BufferedHeaderName, BufferedHeaderValue},
        early_policy::PeerTransport,
        framed_request_body::RequestBodyFrame,
        ingress_dispatch::{IngressRequest, dispatch_bound},
        ordinary_ingress_policy::{
            OrdinaryApiOriginInput, OrdinaryApiRateInput, OrdinaryApiRateLimits,
        },
        ordinary_request_body::{
            OrdinaryBodyPreparation, OrdinaryCommonJsonDecoder, OrdinaryJsonDecodeFailure,
            prepare_ordinary_request_body,
        },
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
        wsf_terminal_cache_effects::WsfRefreshTerminalCache,
        wsf_vessel_model_cache::WsfVesselModelCache,
    },
    persistence::wsf_terminal_docks_sql::{WSF_TERMINAL_DOCKS_SCAN_SQL, WsfTerminalDockSqlRow},
};

const BODY: &[u8] = b"{\"fixture\":true}";

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// reject codec use because every fixture uses identity transfer.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected composition codec")
    }

    /// reject codec completion because every fixture uses identity transfer.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected composition codec completion")
    }
}

struct NoParser;

impl OrdinaryCommonJsonDecoder for NoParser {
    type Decoded = usize;

    /// reject parsing because bodyless fixture admission bypasses the JSON parser.
    fn decode(&mut self, _: &[u8]) -> Result<usize, OrdinaryJsonDecodeFailure> {
        panic!("unexpected bodyless composition parser")
    }
}

struct Parser;

impl OrdinaryCommonJsonDecoder for Parser {
    type Decoded = usize;

    /// return the stable root after observing the complete framed body.
    fn decode(&mut self, bytes: &[u8]) -> Result<usize, OrdinaryJsonDecodeFailure> {
        assert_eq!(bytes, BODY);
        Ok(0)
    }
}

/// admit one bodyless request through the real ordinary parser and policy.
fn admitted(method: &'static str, target: &'static str) -> OrdinaryParsedDispatch<'static, usize> {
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
        panic!("bodyless composition fixture was not complete")
    };
    body.decode(&mut NoParser)
        .unwrap_or_else(|_| panic!("bodyless composition parsing failed"))
        .admit(
            OrdinaryApiOriginInput {
                origin_header: None,
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.90").unwrap(),
                now_ms: 1_000,
                partition_digest: [9, 0, 9, 0, 9, 0],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("composition admission sampled status"),
        )
        .unwrap()
}

/// admit one decoded fare quote through the real framed body and ordinary policy.
fn admitted_quote() -> OrdinaryParsedDispatch<'static, usize> {
    let ingress = dispatch_bound(IngressRequest {
        production: true,
        transport: PeerTransport::Direct { tls: true },
        method: "POST",
        target: "/api/fares/quote",
        authority: Some("ferry.fyi"),
        hostname: Some("ferry.fyi"),
    });
    let OrdinaryBodyPreparation::Read(mut reader) = prepare_ordinary_request_body(
        ingress,
        BodyMeta {
            has_body: true,
            application_json: true,
            charset: None,
            declared: DeclaredLength::Decimal(BODY.len() as u64),
            coding: ContentCoding::Identity,
        },
        |_| -> Result<NoCodec, DecodeFailure> { panic!("unexpected codec construction") },
    ) else {
        panic!("quote composition body was not admitted")
    };
    reader.frame(RequestBodyFrame::Data(BODY)).unwrap();
    reader
        .end()
        .unwrap_or_else(|_| panic!("quote composition framing failed"))
        .decode(&mut Parser)
        .unwrap_or_else(|_| panic!("quote composition parsing failed"))
        .admit(
            OrdinaryApiOriginInput {
                origin_header: None,
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.91").unwrap(),
                now_ms: 1_000,
                partition_digest: [9, 1, 9, 1, 9, 1],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("quote composition admission sampled status"),
        )
        .unwrap()
}

/// poll one deliberately in-memory application graph without an async runtime.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    // permit bounded owner yields without starting an executor
    for _ in 0..128 {
        // return the first terminal owner result
        if let Poll::Ready(value) = future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        {
            return value;
        }
    }
    panic!("public terminal composition remained pending")
}

enum Item<'value> {
    Object(&'value [(&'value str, usize)]),
}

struct Graph<'value>(&'value [Item<'value>]);

impl Json for Graph<'_> {
    type Node = usize;

    /// classify the intentionally incomplete quote object.
    fn kind(&self, _: usize) -> Kind<'_> {
        Kind::Object
    }

    /// read one own object field without prototype traversal.
    fn field(&self, node: usize, name: &str) -> Option<usize> {
        let Item::Object(fields) = self.0[node];
        fields
            .iter()
            .find_map(|(field, value)| (*field == name).then_some(*value))
    }

    /// reject arrays because the incomplete object has no line items.
    fn array_len(&self, _: usize) -> Option<usize> {
        None
    }

    /// reject array elements because the incomplete object has no line items.
    fn array_item(&self, _: usize, _: usize) -> Option<usize> {
        None
    }
}

struct Bulletins;

impl BulletinFreshness for Bulletins {
    /// expose one inert published marker through the cached owner.
    fn bulletin_source_updated_at(&self) -> Option<f64> {
        Some(100.0)
    }

    /// reject the refresh clock because public reads do not refresh bulletins.
    fn now_ms(&self) -> i64 {
        panic!("unexpected bulletin refresh clock")
    }
}

#[derive(Default)]
struct Status(usize);

impl WsfPublicRouteStatusPort for Status {
    /// count only route-owned status samples.
    fn wsf_status(&mut self) -> WsfStatus {
        self.0 += 1;
        status()
    }
}

impl PublicFareRouteStatusPort for Status {
    /// count only fare-owned status samples.
    fn wsf_status(&mut self) -> WsfStatus {
        self.0 += 1;
        status()
    }
}

struct Dates(usize);

impl OrdinaryCurrentServiceDatePort for Dates {
    /// reject schedule date reads because this composition uses terminal directory ownership.
    fn current_service_date(&mut self) -> CurrentServiceDate<'_> {
        self.0 += 1;
        CurrentServiceDate::new("2026-11-27").unwrap()
    }
}

struct SchedulePort {
    live: ExactForecastLiveScheduleHandle,
    named: ReviewedPublicForecastNamedZones,
    trace: Vec<String>,
}

impl SchedulePort {
    /// construct one ready live schedule for the direct composition route.
    fn new() -> Self {
        Self {
            live: ExactForecastLiveScheduleHandle::new(ExactForecastLiveSchedule {
                schedule: Schedule {
                    date: "2026-11-27".into(),
                    key: "5-14-2026-11-27".into(),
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

    /// return only the exact live schedule key retained by the fixture.
    fn cached_schedule(&mut self, key: &str) -> Option<Self::LiveHandle> {
        self.trace.push(format!("cache:{key}"));
        self.live
            .read(|value| value.schedule.key == key)
            .then(|| self.live.clone())
    }

    /// freeze the selected live schedule through its existing source owner.
    fn project_live_schedule(&mut self, original: &Self::LiveHandle) -> Self::LiveSnapshot {
        self.trace.push("project".into());
        original.read(|value| value.schedule.clone())
    }

    /// return one stable wall clock for the ready live schedule.
    fn now_milliseconds(&mut self) -> f64 {
        self.trace.push("clock".into());
        1_795_780_800_250.0
    }
}

impl PublicScheduleHistoricalPort for SchedulePort {
    type Error = Infallible;

    /// reject historical reads because no schedule was selected.
    async fn read_ordered_public_crossings<'a>(
        &'a mut self,
        _: PublicScheduleHistoricalQuery<'a>,
    ) -> Result<Vec<PublicHistoricalCrossing>, Self::Error> {
        panic!("terminal composition queried historical crossings")
    }

    /// reject vessel lookup because no schedule was selected.
    fn cached_historical_vessel(&mut self, _: &str) -> Option<Vessel> {
        panic!("terminal composition queried historical vessels")
    }

    /// reject identifiers because no schedule was selected.
    fn historical_wuid(&mut self, _: f64) -> Result<String, Self::Error> {
        panic!("terminal composition formatted a historical identifier")
    }
}

impl PublicForecastNamedZones for SchedulePort {
    /// delegate only the named-zone trait required by the held schedule owner.
    fn offset_seconds(
        &mut self,
        name: &str,
        utc_millis: i64,
    ) -> Result<Option<i32>, PublicForecastNamedZoneError> {
        self.named.offset_seconds(name, utc_millis)
    }

    /// preserve reviewed named-zone bounds.
    fn offset_bounds_seconds(&self, name: &str) -> (i32, i32) {
        self.named.offset_bounds_seconds(name)
    }
}

impl PublicSchedulePassivePort for SchedulePort {
    /// reject readiness because no schedule was selected.
    fn core_ready(&mut self) -> bool {
        panic!("terminal composition sampled schedule readiness")
    }
}

impl PublicForecastTimerPort for SchedulePort {
    type Handle = ();

    /// reject timer creation because no schedule was selected.
    fn start_public_forecast_timer(&mut self, _: u64, _: PublicForecastTimeout) {
        panic!("terminal composition started a schedule timer")
    }
}

impl ForecastWorkerPrivateCrossingPort for SchedulePort {
    /// reject private reads because no schedule was selected.
    fn observe_private_crossing(
        &mut self,
        _: ForecastWorkerCrossingIdentity<'_>,
    ) -> ForecastWorkerPrivateCrossingObservation {
        panic!("terminal composition inspected a private crossing")
    }
}

impl PublicScheduleActivePort for SchedulePort {
    /// reject refresh launch because no schedule was selected.
    fn launch_live_refresh(&mut self, _: PublicScheduleRefreshInput, _: PublicLiveScheduleWork) {
        panic!("terminal composition launched a schedule refresh")
    }

    /// reject forecast launch because no schedule was selected.
    fn launch_schedule_forecast(&mut self, _: PublicForecastWorkerStart) {
        panic!("terminal composition launched a forecast")
    }
}

impl PublicScheduleRouteStatusPort for SchedulePort {
    /// retain the schedule owner's final status sample.
    fn wsf_status(&mut self) -> WsfStatus {
        self.trace.push("status".into());
        status()
    }
}

impl PublicScheduleRouteErrorPort<Infallible> for SchedulePort {
    /// reject error formatting because no schedule was selected.
    fn schedule_error_hints<'a>(
        &self,
        _: &'a PublicScheduleServiceError<Infallible>,
    ) -> ErrorHints<'a> {
        panic!("terminal composition formatted a schedule error")
    }
}

struct BulletinAuthority;

impl WsfBulletinNormalizationAuthority for BulletinAuthority {
    type HtmlError = ();
    type ParsedUrl = ();

    /// reject HTML conversion because the empty terminal cache has no bulletins.
    fn html_to_text(&mut self, _: &str) -> Result<String, Self::HtmlError> {
        panic!("unexpected terminal bulletin HTML")
    }

    /// reject terminal aliases because the empty cache has no bulletins.
    fn terminal_abbreviation(&mut self, _: &str) -> Option<String> {
        panic!("unexpected terminal alias")
    }

    /// reject static slugs because the empty cache has no bulletins.
    fn static_terminal_slug(&mut self, _: &str) -> Option<String> {
        panic!("unexpected terminal slug")
    }

    /// reject URL parsing because the empty cache has no bulletins.
    fn parse_whatwg_url(&mut self, _: &str, _: &str) -> Option<Self::ParsedUrl> {
        panic!("unexpected terminal bulletin URL")
    }

    /// reject hostname access because no URL was parsed.
    fn whatwg_hostname(&self, _: &Self::ParsedUrl) -> String {
        panic!("unexpected bulletin hostname")
    }

    /// reject pathname access because no URL was parsed.
    fn whatwg_pathname(&self, _: &Self::ParsedUrl) -> String {
        panic!("unexpected bulletin pathname")
    }

    /// reject query access because no URL was parsed.
    fn whatwg_search(&self, _: &Self::ParsedUrl) -> String {
        panic!("unexpected bulletin query")
    }

    /// reject fragment access because no URL was parsed.
    fn whatwg_hash(&self, _: &Self::ParsedUrl) -> String {
        panic!("unexpected bulletin fragment")
    }

    /// reject path mutation because no URL was parsed.
    fn set_whatwg_pathname(&mut self, _: &mut Self::ParsedUrl, _: &str) {
        panic!("unexpected bulletin path mutation")
    }

    /// reject URL serialization because no URL was parsed.
    fn whatwg_href(&self, _: &Self::ParsedUrl) -> String {
        panic!("unexpected bulletin href")
    }

    /// reject host checks because no URL was parsed.
    fn is_ferry_fyi_public_host(&mut self, _: &str) -> bool {
        panic!("unexpected bulletin host check")
    }
}

struct Docks(usize);

impl WsfTerminalDockSqlTransport for Docks {
    type Error = ();
    type LoadFuture<'a> = std::future::Ready<Result<Vec<WsfTerminalDockSqlRow>, Self::Error>>;

    /// return one empty typed dock scan for the terminal directory.
    fn load_terminal_docks<'a>(&'a mut self, sql: &'static str) -> Self::LoadFuture<'a> {
        assert_eq!(sql, WSF_TERMINAL_DOCKS_SCAN_SQL);
        self.0 += 1;
        ready(Ok(Vec::new()))
    }
}

struct NeverFareRead<T>(PhantomData<T>);

impl<T: Send> StartedPublicFareRead for NeverFareRead<T> {
    type Error = &'static str;
    type Output = T;

    /// retain the required type while rejecting unexpected fare effects.
    fn settle(self) -> impl Future<Output = Result<T, Self::Error>> + Send {
        ready(Err("unexpected fare effect"))
    }
}

struct FareEffects;

impl PublicFareTaskSpawner for FareEffects {
    /// reject detached fare work in this local terminal composition.
    fn spawn_public_fare_task(&self, _: Pin<Box<dyn Future<Output = ()> + Send + 'static>>) {
        panic!("unexpected fare task")
    }
}

impl PublicFareQueryEffects for FareEffects {
    type Error = &'static str;
    type CatalogRead = NeverFareRead<Option<FareCatalogResult>>;
    type CatalogProviderRead = NeverFareRead<FareCatalogProviderOutcome>;
    type QuoteRead = NeverFareRead<Vec<FareQuoteCandidate>>;
    type QuoteProviderRead = NeverFareRead<FareQuoteProviderOutcome>;
    type SaveRead = NeverFareRead<()>;

    /// reject clocks because selected fixture branches validate before fare effects.
    fn now_millis(&self) -> u64 {
        panic!("unexpected fare clock")
    }

    /// reject catalog reads because the fixture requires no cached catalog.
    fn find_catalog(&self, _: &FareTripRequest) -> Self::CatalogRead {
        panic!("unexpected fare catalog read")
    }

    /// reject background warming in the local composition.
    fn warm_catalog_in_background(&self, _: FareTripRequest) {
        panic!("unexpected fare catalog warm")
    }

    /// reject provider traffic in the local composition.
    fn fetch_catalog(&self, _: &FareTripRequest) -> Self::CatalogProviderRead {
        panic!("unexpected fare catalog provider")
    }

    /// reject persistence in the local composition.
    fn save_catalog(&self, _: &PublicFareCatalogOutcome) -> Self::SaveRead {
        panic!("unexpected fare catalog save")
    }

    /// reject quote reads because the malformed quote stops at validation.
    fn find_quote_candidates(&self, _: &FareQuoteRequest) -> Self::QuoteRead {
        panic!("unexpected fare quote read")
    }

    /// reject quote warming because the malformed quote stops at validation.
    fn warm_quote_in_background(&self, _: FareQuoteRequest) {
        panic!("unexpected fare quote warm")
    }

    /// reject quote providers because the malformed quote stops at validation.
    fn fetch_quote(&self, _: &FareQuoteRequest) -> Self::QuoteProviderRead {
        panic!("unexpected fare quote provider")
    }

    /// reject quote persistence because the malformed quote stops at validation.
    fn save_quote(&self, _: &FareQuote) -> Self::SaveRead {
        panic!("unexpected fare quote save")
    }

    /// reject enrichment diagnostics because the fixture never enriches fares.
    fn warn_default_rate_failure(&self, _: PublicFareDiagnostic) {
        panic!("unexpected fare diagnostic")
    }
}

struct StartedFeature(FeatureFlagRow);

impl StartedPublicRead for StartedFeature {
    type Error = &'static str;
    type Output = FeatureFlagRow;

    /// return one in-memory public feature observation.
    fn settle(self) -> impl Future<Output = Result<Self::Output, Self::Error>> + Send {
        ready(Ok(self.0))
    }
}

#[derive(Default)]
struct PublicEffects {
    flags: Vec<FeatureFlagName>,
    leaderboard_reads: Vec<(PublicLeaderboardKind, String, LeaderboardPeriod)>,
}

impl PublicFeatureReadEffects for PublicEffects {
    type Error = &'static str;
    type Read = StartedFeature;

    /// retain feature ownership and return enabled public values.
    fn start_public_flag(&mut self, request: FeatureFlagReadRequest) -> Self::Read {
        self.flags.push(request.name);
        StartedFeature(FeatureFlagRow {
            enabled: true,
            kill_switch: false,
        })
    }
}

impl PublicLeaderboardReadEffects for PublicEffects {
    type Error = &'static str;

    /// return one fixed clock if a leaderboard is selected unexpectedly.
    fn sample_period_now_millis(&mut self) -> i64 {
        1_795_637_700_000
    }

    /// retain the selected leaderboard owner and return one grouped row.
    fn read_grouped_rows<'a>(
        &'a mut self,
        read: &'a PublicLeaderboardRowsRead,
    ) -> impl Future<Output = Result<Vec<PublicLeaderboardRow>, Self::Error>> + 'a {
        self.leaderboard_reads.push((
            read.request.kind,
            read.request.entity_id.clone(),
            read.request.period,
        ));
        ready(Ok(vec![PublicLeaderboardRow {
            score: 2.0,
            subject: "subject-public".into(),
        }]))
    }

    /// return only the exact public profile for the grouped subject.
    fn read_profiles<'a>(
        &'a mut self,
        subjects: &'a [String],
    ) -> impl Future<Output = Result<Vec<PublicLeaderboardProfile>, Self::Error>> + 'a {
        assert_eq!(subjects, ["subject-public"]);
        ready(Ok(vec![PublicLeaderboardProfile {
            display_name: "Public Rider".into(),
            opted_out: false,
            subject: "subject-public".into(),
            supporter_badge_preference_set: true,
            supporter_badge_visible: false,
        }]))
    }

    /// return no supporter authority for the public projection.
    fn read_active_supporter_subjects<'a>(
        &'a mut self,
        subjects: &'a [String],
    ) -> impl Future<Output = Result<BTreeSet<String>, Self::Error>> + 'a {
        assert!(subjects.is_empty());
        ready(Ok(BTreeSet::new()))
    }
}

#[derive(Default)]
struct Sink {
    fail_status: bool,
    statuses: Vec<u16>,
    set: Vec<BufferedHeaderName>,
    bodies: Vec<Option<Vec<u8>>>,
}

impl BufferedResponseSink for Sink {
    type Error = &'static str;

    /// retain or refuse one typed status operation.
    fn status(&mut self, status: u16) -> Result<(), Self::Error> {
        // fail at the first physical operation when requested
        if self.fail_status {
            return Err("sink failure");
        }
        self.statuses.push(status);
        Ok(())
    }

    /// retain typed set-header ownership.
    fn set(
        &mut self,
        name: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        self.set.push(name);
        Ok(())
    }

    /// accept append-header ownership without physical output.
    fn append(
        &mut self,
        _: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        Ok(())
    }

    /// accept vary ownership without physical output.
    fn vary(&mut self, _: &str) -> Result<(), Self::Error> {
        Ok(())
    }

    /// accept header removal without physical output.
    fn remove(&mut self, _: BufferedHeaderName) -> Result<(), Self::Error> {
        Ok(())
    }

    /// copy final body bytes instead of transmitting them.
    fn end(&mut self, body: Option<&[u8]>) -> Result<(), Self::Error> {
        self.bodies.push(body.map(<[u8]>::to_vec));
        Ok(())
    }
}

/// retain one result summary without exposing fixture port implementation details.
struct Outcome {
    remaining: bool,
    cached_status: usize,
    dates: usize,
    docks: usize,
    terminal_status: usize,
    fare_status: usize,
    public_status: usize,
    flags: Vec<FeatureFlagName>,
    schedule_trace: Vec<String>,
    leaderboard_reads: Vec<(PublicLeaderboardKind, String, LeaderboardPeriod)>,
}

/// execute one dispatch through the actual composed terminal owner.
fn execute(
    dispatch: OrdinaryParsedDispatch<'static, usize>,
    graph: &Graph<'static>,
    sink: &mut Sink,
) -> Result<Outcome, OrdinaryTerminalError<&'static str>> {
    let cache = WsfVesselModelCache::new();
    let vessels = cache.read_view();
    let terminals = WsfRefreshTerminalCache::<WsfRouteStaticMetadata>::new();
    let service = PublicScheduleService::default();
    let fare_owner = PublicFareRoute::default();
    let mut cached_status = Status::default();
    let mut dates = Dates(0);
    let mut schedule = SchedulePort::new();
    let mut docks = Docks(0);
    let mut warn = |_| panic!("unexpected dock warning");
    let mut bulletin_authority = BulletinAuthority;
    let mut terminal_status = Status::default();
    let mut fare_status = Status::default();
    let mut public_effects = PublicEffects::default();
    let mut public_status = 0;
    let remaining = settle(execute_ordinary_public_terminal(
        dispatch,
        OrdinaryRuntimeEnvironment::Production,
        PublicNonWsfDispatchInput::without_query(),
        graph,
        OrdinaryPublicTerminalPorts {
            vessels: &vessels,
            bulletins: &Bulletins,
            cached_status: &mut cached_status,
            schedule_service: &service,
            dates: &mut dates,
            schedule: &mut schedule,
            terminals: &terminals,
            docks: &mut docks,
            warn: &mut warn,
            bulletin_authority: &mut bulletin_authority,
            terminal_status: &mut terminal_status,
            fare_owner: &fare_owner,
            fare_effects: Arc::new(FareEffects),
            fare_status: &mut fare_status,
            public_effects: &mut public_effects,
            public_status: &mut || {
                public_status += 1;
                status()
            },
            trusted_partition: IpPartition::from_trusted_text("192.0.2.90").unwrap(),
            partition_digest: [9, 0, 9, 0, 9, 0],
            now_ms: 1_000,
        },
        Freshness::default(),
        sink,
    ))?;
    Ok(Outcome {
        remaining: remaining.is_some(),
        cached_status: cached_status.0,
        dates: dates.0,
        docks: docks.0,
        terminal_status: terminal_status.0,
        fare_status: fare_status.0,
        public_status,
        flags: public_effects.flags,
        schedule_trace: schedule.trace,
        leaderboard_reads: public_effects.leaderboard_reads,
    })
}

/// return one stable public status projection.
const fn status() -> WsfStatus {
    WsfStatus {
        core_ready: Some(true),
        offline: false,
        warming: Some(false),
    }
}

/// each chain stage consumes only its exact admitted family.
#[test]
fn composition_reaches_each_terminal_stage_exclusively() {
    let graph = Graph(&[Item::Object(&[])]);
    let cases = [
        (admitted("GET", "/api/vessels"), [1, 0, 0, 0, 0, 0], 200, 0),
        (
            admitted("HEAD", "/api/terminals"),
            [0, 0, 1, 1, 0, 0],
            200,
            0,
        ),
        (admitted("GET", "/api/features"), [0, 0, 0, 0, 0, 1], 200, 2),
        (admitted_quote(), [0, 0, 0, 0, 1, 0], 200, 0),
    ];
    // execute one actual parser dispatch for every stage in source order
    for (dispatch, expected, expected_status, expected_flags) in cases {
        let mut sink = Sink::default();
        let result = execute(dispatch, &graph, &mut sink).unwrap();
        assert!(!result.remaining);
        assert_eq!(
            [
                result.cached_status,
                result.dates,
                result.docks,
                result.terminal_status,
                result.fare_status,
                result.public_status,
            ],
            expected
        );
        assert!(result.schedule_trace.is_empty());
        assert!(result.leaderboard_reads.is_empty());
        assert_eq!(result.flags.len(), expected_flags);
        assert_eq!(sink.statuses, [expected_status]);
        assert_eq!(sink.bodies.len(), 1);
    }

    let mut sink = Sink::default();
    let schedule = execute(admitted("GET", "/api/schedule/5/14"), &graph, &mut sink).unwrap();
    assert!(!schedule.remaining);
    assert_eq!(
        [
            schedule.cached_status,
            schedule.dates,
            schedule.docks,
            schedule.terminal_status,
            schedule.fare_status,
            schedule.public_status,
        ],
        [0, 1, 0, 0, 0, 0]
    );
    assert_eq!(
        schedule.schedule_trace,
        [
            "cache:5-14-2026-11-27",
            "clock",
            "project",
            "clock",
            "status"
        ]
    );
    assert_eq!(sink.statuses, [200]);
    assert!(
        std::str::from_utf8(sink.bodies[0].as_deref().unwrap())
            .unwrap()
            .contains("\"key\":\"5-14-2026-11-27\"")
    );

    let mut sink = Sink::default();
    let catalog = execute(admitted("GET", "/api/fares/catalog"), &graph, &mut sink).unwrap();
    assert!(!catalog.remaining);
    assert_eq!(catalog.fare_status, 1);
    assert_eq!(catalog.public_status, 0);
    assert!(catalog.flags.is_empty());
    assert!(catalog.leaderboard_reads.is_empty());
    assert_eq!(sink.statuses, [200]);
    assert_eq!(sink.bodies.len(), 1);

    let leaderboard_cases = [
        (
            "/api/leaderboards/terminals/7",
            PublicLeaderboardKind::Terminal,
            "7",
        ),
        (
            "/api/leaderboards/vessels/144",
            PublicLeaderboardKind::Vessel,
            "144",
        ),
    ];
    // preserve each public leaderboard family through the combined application
    for (target, kind, entity) in leaderboard_cases {
        let mut sink = Sink::default();
        let result = execute(admitted("GET", target), &graph, &mut sink).unwrap();
        assert!(!result.remaining);
        assert_eq!(result.public_status, 1);
        assert_eq!(result.flags, [FeatureFlagName::Leaderboards]);
        assert_eq!(
            result.leaderboard_reads,
            [(kind, entity.into(), LeaderboardPeriod::All)]
        );
        assert_eq!(sink.statuses, [200]);
        assert_eq!(sink.bodies.len(), 1);
    }
}

/// held preflight custody crosses every owner without output.
#[test]
fn composition_preserves_unselected_preflight() {
    let graph = Graph(&[Item::Object(&[])]);
    let mut sink = Sink::default();
    let result = execute(admitted("OPTIONS", "/api/terminals"), &graph, &mut sink).unwrap();
    assert!(result.remaining);
    assert_eq!(
        [
            result.cached_status,
            result.dates,
            result.docks,
            result.terminal_status,
            result.fare_status,
            result.public_status,
        ],
        [0; 6]
    );
    assert!(sink.statuses.is_empty());
    assert!(sink.bodies.is_empty());
}

/// an admitted route owned by another application keeps its exact dispatch and emits nothing.
#[test]
fn composition_preserves_unselected_admitted_route() {
    let graph = Graph(&[Item::Object(&[])]);
    let mut sink = Sink::default();
    let dispatch = admitted("GET", "/api/cameras/frames?ids=9164");
    let result = execute(dispatch, &graph, &mut sink).unwrap();
    assert!(result.remaining);
    assert_eq!(
        [
            result.cached_status,
            result.dates,
            result.docks,
            result.terminal_status,
            result.fare_status,
            result.public_status,
        ],
        [0; 6]
    );
    assert!(result.flags.is_empty());
    assert!(sink.statuses.is_empty());
    assert!(sink.bodies.is_empty());
}

/// unmatched intake terminates once and never reaches later owners.
#[test]
fn composition_writes_unmatched_not_found_once() {
    let graph = Graph(&[Item::Object(&[])]);
    let mut sink = Sink::default();
    let result = execute(admitted("GET", "/api/not-a-route"), &graph, &mut sink).unwrap();
    assert!(!result.remaining);
    assert_eq!(sink.statuses, [404]);
    assert_eq!(sink.bodies.len(), 1);
    assert_eq!(result.docks, 0);
    assert!(result.flags.is_empty());
}

/// output refusal returns immediately without falling through to another owner.
#[test]
fn composition_propagates_sink_refusal_without_fallback() {
    let graph = Graph(&[Item::Object(&[])]);
    let mut sink = Sink {
        fail_status: true,
        ..Sink::default()
    };
    let failure = execute(admitted("HEAD", "/api/terminals"), &graph, &mut sink);
    assert!(matches!(
        failure,
        Err(OrdinaryTerminalError::Output("sink failure"))
    ));
    assert!(sink.statuses.is_empty());
    assert!(sink.bodies.is_empty());
}
