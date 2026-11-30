//! Exercise Rust-produced Today snapshots through the real pure Node fixture.

use super::super::{
    browser_navigation::{
        BrowserNavigationDocument, BrowserNavigationInput, plan_browser_navigation,
        run_browser_document,
    },
    browser_navigation_wait::NavigationResult,
    browser_ssr_response::PreparedSsrMarkers,
    snapshot_fixed_routes::FixedEditorial,
    snapshot_home::{HomeAnnouncement, HomeNotices},
    snapshot_public_loader::load_public_snapshot,
    snapshot_schedule_projection::{
        CrossingEstimateInput, ForecastConfidence, ForecastFactorImpact, ForecastFactorInput,
        ForecastFullRisk, ForecastRouteClass, ForecastSource, NullableNumber as ScheduleNumber,
        OptionalBoolean, OptionalNumber, OptionalString, PublicScheduleProjectionInput,
        ScheduleCrossingInput, ScheduleIdentifier, ScheduleResponseProjectionInput,
        ScheduleSlotProjectionInput, ScheduleValidRange, ScheduleVesselInput, SlotTideInput,
        SlotWeatherInput,
    },
    snapshot_terminal_projection::{
        BulletinLevel, GalleyHoursRule, GuardedString, HtmlToPlainTextOptions,
        NullableNumber as TerminalNumber, TerminalAddressInput, TerminalBulletin, TerminalCamera,
        TerminalCameraImage, TerminalCameraOwner, TerminalCameraPoint, TerminalIdentity,
        TerminalInfoEntry, TerminalInfoKey, TerminalLocationInput, TerminalProjectionInput,
        TerminalProjectionSource, TerminalRouteEntry, TerminalRouteInput, TerminalWaitTimeInput,
    },
    snapshot_today::{TodayScheduleRequest, TodayScheduleStatus, TodayWsfStatus},
    snapshot_today_loader::{
        TodayGroupRead, TodayGroupView, TodayPendingReads, TodayScheduleRead, TodaySettlement,
        TodaySnapshotServices, TodaySourceUnavailable, TodayTerminalProjectionView,
        TodayTerminalRead, TodayTerminalReadFailure, TodayTerminalSelectionIdentity,
        load_today_route_snapshot,
    },
    supervisor::ProvisionalFixtureRendererSupervisor,
};
use super::{fixed_renderer_tests::fixture_launch, *};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

const FERRY_HOST: &str = "ferry.fyi";
const FERRY_ORIGIN: &str = "https://ferry.fyi";
const STATUS_HOST: &str = "howmanyboats.today";
const STATUS_ORIGIN: &str = "https://howmanyboats.today";

const CLINTON_IDENTITY: TerminalIdentity<'static> = TerminalIdentity {
    abbreviation: "CLI",
    id: "5",
    name: "Isolated Clinton terminal",
};
const MUKILTEO_IDENTITY: TerminalIdentity<'static> = TerminalIdentity {
    abbreviation: "MUK",
    id: "14",
    name: "Isolated Mukilteo terminal",
};
const CLINTON_MATE_IDS: &[&str] = &["14"];
const CLINTON_MATES: &[TerminalIdentity<'static>] = &[MUKILTEO_IDENTITY];
const MUKILTEO_MATES: &[TerminalIdentity<'static>] = &[CLINTON_IDENTITY];
const TERMINAL_INFO: &[TerminalInfoEntry<'static>] = &[TerminalInfoEntry {
    key: TerminalInfoKey::Parking,
    value: GuardedString::String("<strong>Vehicle staging</strong>"),
}];
const TERMINAL_WAITS: &[TerminalWaitTimeInput<'static>] = &[TerminalWaitTimeInput {
    description: GuardedString::String("<p>Less than ten minutes</p>"),
    time: 1_775_000_060.0,
    title: GuardedString::String("Vehicle wait"),
}];
const ROUTE_TERMINALS: &[&str] = &["5", "14"];
const GALLEY_DAYS: &[f64] = &[1.0, 2.0, 3.0, 4.0, 5.0];
const GALLEY_HOURS: &[GalleyHoursRule<'static>] = &[GalleyHoursRule {
    vessel_position: 0.0,
    days: GALLEY_DAYS,
    start_time: "06:00",
    end_time: "20:00",
}];
const TERMINAL_ROUTES: &[TerminalRouteEntry<'static>] = &[TerminalRouteEntry {
    key: "muk-cl",
    route: TerminalRouteInput {
        abbreviation: "MUK-CL",
        average_vehicle_capacity: Some(122.0),
        crossing_time: 1_200.0,
        date: "2026-04-01",
        description: "Mukilteo / Clinton",
        galley_hours: Some(GALLEY_HOURS),
        id: "muk-cl",
        normal_vehicle_capacity: Some(124.0),
        normal_vehicle_max_capacity: Some(144.0),
        terminal_ids: ROUTE_TERMINALS,
    },
}];
const CLINTON_BULLETINS: &[TerminalBulletin<'static>] = &[TerminalBulletin {
    body_html: "<p>Isolated Clinton bulletin</p>",
    body_text: "Isolated Clinton bulletin",
    date: 1_775_000_000.0,
    level: BulletinLevel::Info,
    route_prefix: "muk-cl",
    terminal_id: "5",
    title: "Clinton service update",
    url: Some("https://ferry.fyi/terminals/clinton"),
}];
const MUKILTEO_BULLETINS: &[TerminalBulletin<'static>] = &[TerminalBulletin {
    body_html: "<p>Isolated Mukilteo bulletin</p>",
    body_text: "Isolated Mukilteo bulletin",
    date: 1_775_000_000.0,
    level: BulletinLevel::Low,
    route_prefix: "muk-cl",
    terminal_id: "14",
    title: "Mukilteo service update",
    url: Some("https://ferry.fyi/terminals/mukilteo"),
}];
const CLINTON_CAMERAS: &[TerminalCamera<'static>] = &[TerminalCamera {
    car_capacity: TerminalNumber::Number(40.0),
    cars_to_boat: TerminalNumber::Number(6.0),
    id: "isolated-clinton-camera",
    image: TerminalCameraImage {
        height: 720.0,
        url: "https://images.ferry.fyi/clinton.jpg",
        width: 1_280.0,
    },
    is_active: true,
    location: TerminalCameraPoint {
        latitude: 47.975,
        longitude: -122.349,
    },
    order_from_terminal: 1.0,
    owner: Some(TerminalCameraOwner {
        name: "Isolated camera owner",
        url: "https://ferry.fyi",
    }),
    terminal_id: "5",
    title: "Clinton holding lane",
}];
const MUKILTEO_CAMERAS: &[TerminalCamera<'static>] = &[TerminalCamera {
    car_capacity: TerminalNumber::Null,
    cars_to_boat: TerminalNumber::Null,
    id: "isolated-mukilteo-camera",
    image: TerminalCameraImage {
        height: 720.0,
        url: "https://images.ferry.fyi/mukilteo.jpg",
        width: 1_280.0,
    },
    is_active: true,
    location: TerminalCameraPoint {
        latitude: 47.950,
        longitude: -122.303,
    },
    order_from_terminal: 1.0,
    owner: None,
    terminal_id: "14",
    title: "Mukilteo holding lane",
}];

const FORECAST_FACTORS: &[ForecastFactorInput<'static>] = &[ForecastFactorInput {
    detail: "isolated fixture demand",
    impact: ForecastFactorImpact::Higher,
    label: "demand",
}];
const COMPLETE_SLOTS: &[ScheduleSlotProjectionInput<'static>] = &[ScheduleSlotProjectionInput {
    allows_passengers: true,
    allows_vehicles: true,
    arrival_time: OptionalNumber::Number(1_775_000_900.0),
    cancellation_reason: None,
    crossing: Some(ScheduleCrossingInput {
        arrival_id: ScheduleIdentifier::String("14"),
        capacity_report_updated_at: OptionalNumber::Number(1_775_000_100.0),
        departure_delta: Some(60.0),
        departure_id: ScheduleIdentifier::String("5"),
        departure_time: 1_775_000_300.0,
        drive_up_capacity: 80.0,
        has_drive_up: true,
        has_reservations: false,
        is_cancelled: false,
        reservable_capacity: OptionalNumber::Number(20.0),
        total_capacity: 100.0,
        vessel_id: OptionalString::String("isolated-vessel"),
        vessel_name: OptionalString::String("Isolated Ferry"),
    }),
    estimate: Some(CrossingEstimateInput {
        confidence: Some(ForecastConfidence::High),
        drive_up_capacity: OptionalNumber::Number(77.0),
        factors: Some(FORECAST_FACTORS),
        full_probability: OptionalNumber::Number(0.2),
        full_risk: Some(ForecastFullRisk::Unlikely),
        reservable_capacity: OptionalNumber::Number(20.0),
        route_class: Some(ForecastRouteClass::Standard),
        sample_size: OptionalNumber::Number(42.0),
        source: Some(ForecastSource::Blended),
    }),
    has_passed: false,
    mate_id: "14",
    time: 1_775_000_300.0,
    tide: Some(SlotTideInput {
        arrival_station_id: OptionalString::String("9447659"),
        arrival_water_level_m: OptionalNumber::Number(1.2),
        lowest_water_level_m: OptionalNumber::Number(0.8),
        station_id: "9444900",
        water_level_m: ScheduleNumber::Number(1.5),
    }),
    vessel: ScheduleVesselInput {
        abbreviation: "ISO",
        id: "isolated-vessel",
        is_at_dock: OptionalBoolean::Boolean(true),
        name: "Isolated Ferry",
        scheduled_departure_time: OptionalNumber::Number(1_775_000_300.0),
        speed: 16.0,
        tall_vehicle_capacity: 20.0,
        vehicle_capacity: 100.0,
        vessel_watch_url: "https://ferry.fyi/vessel-watch/isolated-vessel",
    },
    vessel_position: OptionalNumber::Number(0.25),
    weather: Some(SlotWeatherInput {
        cloud_cover_percent: ScheduleNumber::Number(30.0),
        high_temperature_c: ScheduleNumber::Number(14.0),
        precipitation_mm: ScheduleNumber::Number(0.0),
        temperature_c: ScheduleNumber::Number(12.0),
        wind_gust_kmh: ScheduleNumber::Number(28.0),
        wind_speed_kmh: ScheduleNumber::Number(20.0),
    }),
    wuid: "isolated-crossing",
}];

const ANNOUNCEMENTS: &[HomeAnnouncement<'static>] = &[HomeAnnouncement {
    body: "Isolated Today sailing notice",
    id: "isolated-today-notice",
    title: "Today service notice",
}];

#[derive(Clone, Copy)]
struct ScheduleStates {
    current: TodayScheduleStatus,
    next: TodayScheduleStatus,
}

struct TerminalFixture {
    trace: Arc<Mutex<Vec<String>>>,
}

impl TodayTerminalRead for TerminalFixture {
    /// Retain the exact inert selected pair before starting companion effects.
    fn with_identity<T>(
        &self,
        use_identity: impl FnOnce(TodayTerminalSelectionIdentity<'_>) -> T,
    ) -> Result<Option<T>, TodayTerminalReadFailure> {
        let mut trace = self.trace.lock().unwrap();
        trace.push("terminal:5".into());
        trace.push("terminal:14".into());
        drop(trace);
        Ok(Some(use_identity(TodayTerminalSelectionIdentity {
            terminal_id: "5",
            mate_id: "14",
            mate_ids: CLINTON_MATE_IDS,
        })))
    }

    /// Project the retained exact pair only after the source group has settled.
    fn with_projected<T>(
        &self,
        use_values: impl FnOnce(TodayTerminalProjectionView<'_>) -> T,
    ) -> Result<Option<T>, TodayTerminalReadFailure> {
        Ok(Some(use_values(TodayTerminalProjectionView {
            mate: TerminalProjectionSource::Complete(terminal_input("14").expect("fixture mate")),
            terminal: TerminalProjectionSource::Complete(
                terminal_input("5").expect("fixture terminal"),
            ),
        })))
    }
}

struct ScheduleFixture {
    date: String,
    key: String,
    mate: String,
    terminal: String,
}

impl ScheduleFixture {
    /// Own exact request fields until the settled group is projected.
    fn from_request(request: TodayScheduleRequest<'_>) -> Self {
        Self {
            date: request.date.to_owned(),
            key: format!(
                "{}-{}-{}",
                request.departing_id, request.arriving_id, request.date
            ),
            mate: request.arriving_id.to_owned(),
            terminal: request.departing_id.to_owned(),
        }
    }

    /// Return one complete schedule or the exact requested public absence class.
    fn outcome(&self, status: TodayScheduleStatus) -> TodayScheduleRead<'_> {
        // preserve the selected source class without manufacturing fallback values
        match status {
            TodayScheduleStatus::Available => {
                TodayScheduleRead::Available(Ok(ScheduleResponseProjectionInput {
                    schedule: PublicScheduleProjectionInput {
                        date: &self.date,
                        key: &self.key,
                        mate_id: &self.mate,
                        slots: COMPLETE_SLOTS,
                        source_updated_at: OptionalNumber::Number(1_775_000_000.0),
                        terminal_id: &self.terminal,
                        valid_range: Some(ScheduleValidRange {
                            from: 1_774_990_000.0,
                            to: 1_775_090_000.0,
                        }),
                    },
                    timestamp: 1_775_000_000.0,
                }))
            }
            TodayScheduleStatus::NotFound => TodayScheduleRead::NotFound,
            TodayScheduleStatus::Refreshing => TodayScheduleRead::Refreshing,
            TodayScheduleStatus::Warming => TodayScheduleRead::Warming,
        }
    }
}

struct GroupFixture {
    current: ScheduleFixture,
    next: ScheduleFixture,
    notices: HomeNotices<'static>,
    states: ScheduleStates,
    wsf: TodayWsfStatus,
}

impl TodayGroupRead for GroupFixture {
    /// Borrow the fully settled inert group without a live provider or database.
    fn with_values<T>(&self, use_values: impl FnOnce(TodayGroupView<'_>) -> T) -> T {
        use_values(TodayGroupView {
            current: self.current.outcome(self.states.current),
            next: self.next.outcome(self.states.next),
            notices: self.notices,
            wsf: self.wsf,
        })
    }
}

struct TodayRendererSources {
    states: Mutex<ScheduleStates>,
    child: Mutex<ProvisionalFixtureRendererSupervisor>,
    trace: Arc<Mutex<Vec<String>>>,
    correlation: AtomicUsize,
}

impl TodayRendererSources {
    /// Record only fixture effect kinds, never request values or source diagnostics.
    fn record(&self, effect: impl Into<String>) {
        self.trace.lock().unwrap().push(effect.into());
    }

    /// Transfer the exact effect order observed by the previous navigation.
    fn take_trace(&self) -> Vec<String> {
        std::mem::take(&mut *self.trace.lock().unwrap())
    }
}

impl TodaySnapshotServices for TodayRendererSources {
    type Terminals = TerminalFixture;
    type Group = GroupFixture;
    type ScheduleRead = ScheduleFixture;
    type WsfRead = TodayWsfStatus;
    type NoticesRead = HomeNotices<'static>;
    type FailedDrain = std::convert::Infallible;

    /// Load only the two inert terminal records after route admission succeeds.
    fn read_terminals(&self) -> Result<Self::Terminals, TodaySourceUnavailable> {
        self.record("terminals");
        Ok(TerminalFixture {
            trace: Arc::clone(&self.trace),
        })
    }

    /// Start one typed schedule read without waiting for any sibling source.
    fn start_schedule(&self, request: TodayScheduleRequest<'_>) -> Self::ScheduleRead {
        self.record("start:schedule");
        ScheduleFixture::from_request(request)
    }

    /// Start the complete WSF status value before any group settlement.
    fn start_wsf(&self) -> Self::WsfRead {
        self.record("start:wsf");
        TodayWsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        }
    }

    /// Start the complete notices value before any group settlement.
    fn start_notices(&self) -> Self::NoticesRead {
        self.record("start:notices");
        HomeNotices {
            announcements: ANNOUNCEMENTS,
            maintenance_enabled: true,
            maintenance_message: "Isolated maintenance advisory",
        }
    }

    /// Settle only handles already started by the loader in canonical order.
    fn settle_today_group(
        &self,
        pending: TodayPendingReads<Self::ScheduleRead, Self::WsfRead, Self::NoticesRead>,
    ) -> TodaySettlement<Self::Group, Self::FailedDrain> {
        self.record("settle");
        assert_eq!(pending.current.terminal, pending.next.terminal);
        assert_eq!(pending.current.mate, pending.next.mate);
        assert_ne!(pending.current.date, pending.next.date);
        TodaySettlement::Complete(GroupFixture {
            current: pending.current,
            next: pending.next,
            notices: pending.notices,
            states: *self.states.lock().unwrap(),
            wsf: pending.wsf,
        })
    }

    /// The inert browser fixture has no rejecting source branch.
    fn retain_failed_today_group(&self, drain: Self::FailedDrain) {
        match drain {}
    }

    /// Refuse unexpected near-clip timestamps instead of inventing a timezone rule.
    fn schedule_source_offset_minutes(
        &self,
        _epoch_millis: i64,
    ) -> Result<i32, TodaySourceUnavailable> {
        panic!("modern Today fixture reached the near-clip timezone port")
    }

    /// Model the explicit converter port for only the two reviewed fixture fragments.
    fn html_to_plain_text(
        &self,
        html: &str,
        options: HtmlToPlainTextOptions,
    ) -> Result<String, TodaySourceUnavailable> {
        self.record("convert");
        assert!(options.preserve_newlines);
        assert!(!options.wordwrap);
        // refuse any unmodeled HTML rather than silently substituting raw markup
        match html {
            "<strong>Vehicle staging</strong>" => Ok("Vehicle staging".into()),
            "<p>Less than ten minutes</p>" => Ok("Less than ten minutes".into()),
            _ => Err(TodaySourceUnavailable),
        }
    }
}

impl BrowserDocumentSources for TodayRendererSources {
    /// Keep every Today attempt within one reviewed Pacific refresh window.
    fn clock_millis(&self) -> i64 {
        CLOCK
    }

    /// Prove Today never enters the separately owned ad-serving clock path.
    fn serving_clock_millis(&self) -> i64 {
        panic!("Today reached an ad clock")
    }

    /// Deliberately install no serving adapter for the ad-free Today route.
    fn ad_serving_available(&self) -> bool {
        false
    }

    /// Prove neither Today host profile can consume an ad lookup.
    fn resolve_ad_serving_state(
        &self,
        _placement: &str,
        _now: i64,
    ) -> Result<AdServingState<AdCampaignCreative>, AdServingReadError> {
        panic!("Today reached an ad lookup")
    }

    /// Invoke the typed Today loader with the canonical URL selected by admission.
    fn load_snapshot(
        &self,
        request: SnapshotLoad<'_>,
        ad: Option<EffectiveAdServingBinding<'_, AdCampaignCreative>>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        self.record("load");
        load_public_snapshot(
            request,
            ad,
            FixedEditorial {
                content_revision: "isolated-today-fixture-release",
                published_at: None,
                version: "isolated-today-fixture-release",
            },
            |_, _| panic!("Today must not start home sources"),
            |request| load_today_route_snapshot(request, self),
        )
    }

    /// Allocate a transport identifier only for a real renderer fill.
    fn next_correlation_id(&self) -> String {
        self.record("correlation");
        let id = self.correlation.fetch_add(1, Ordering::Relaxed);
        format!("today-snapshot:{id}")
    }

    /// Exchange the validated Rust snapshot with the existing bounded Node fixture.
    fn render(&self, correlation: &str, input: &[u8]) -> Result<RenderReply, SupervisorError> {
        self.record("render");
        self.child.lock().unwrap().render(correlation, input)
    }
}

/// Select one exact terminal record and its complete public nested fields.
fn terminal_input(id: &str) -> Option<TerminalProjectionInput<'static>> {
    // keep each terminal identity and terminal-scoped collections coherent
    let (identity, mates, bulletins, cameras, location, terminal_url) = match id {
        "5" => (
            CLINTON_IDENTITY,
            CLINTON_MATES,
            CLINTON_BULLETINS,
            CLINTON_CAMERAS,
            TerminalLocationInput {
                address: Some(TerminalAddressInput {
                    city: Some("Clinton"),
                    line1: Some("64 South Ferrydock Road"),
                    line2: None,
                    state: Some("WA"),
                    zip: Some("98236"),
                }),
                latitude: 47.975,
                link: Some("https://maps.example/clinton"),
                longitude: -122.349,
            },
            "https://ferry.fyi/terminals/clinton",
        ),
        "14" => (
            MUKILTEO_IDENTITY,
            MUKILTEO_MATES,
            MUKILTEO_BULLETINS,
            MUKILTEO_CAMERAS,
            TerminalLocationInput {
                address: Some(TerminalAddressInput {
                    city: Some("Mukilteo"),
                    line1: Some("910 Front Street"),
                    line2: None,
                    state: Some("WA"),
                    zip: Some("98275"),
                }),
                latitude: 47.950,
                link: Some("https://maps.example/mukilteo"),
                longitude: -122.303,
            },
            "https://ferry.fyi/terminals/mukilteo",
        ),
        _ => return None,
    };
    Some(TerminalProjectionInput {
        identity,
        bulletins,
        cameras,
        has_elevator: true,
        has_food: true,
        has_overhead_loading: true,
        has_restroom: true,
        has_waiting_room: true,
        info: TERMINAL_INFO,
        location,
        mates: Some(mates),
        popularity: 1.0,
        routes: Some(TERMINAL_ROUTES),
        terminal_url: Some(terminal_url),
        vessel_watch_url: Some("https://ferry.fyi/vessel-watch"),
        wait_times: TERMINAL_WAITS,
    })
}

/// Enter the actual browser navigation path with all request effects kept inert.
fn navigate(
    runtime: &BrowserDocumentRuntime<'_, TodayRendererSources>,
    host: &str,
    origin: &str,
    path: &str,
) -> NavigationResult<BrowserNavigationDocument> {
    NavigationResult::Ready(settle(run_browser_document(
        BrowserNavigationInput {
            url: url(host, path, "?token=private-request-canary"),
            effective_origin: origin,
            ssr_enabled: true,
        },
        &mut Store::default(),
        runtime,
    )))
}

/// Describe the exact cold effects including eager source starts and HTML conversion.
fn fill_trace() -> Vec<String> {
    [
        "correlation",
        "load",
        "terminals",
        "terminal:5",
        "terminal:14",
        "start:schedule",
        "start:schedule",
        "start:wsf",
        "start:notices",
        "settle",
        "convert",
        "convert",
        "convert",
        "convert",
        "render",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect()
}

/// Prove one canonical host profile renders cold and reuses the retained warm document.
fn assert_cached_profile(
    sources: &TodayRendererSources,
    template: &PreparedRenderTemplate,
    markers: &PreparedSsrMarkers<'_>,
    host: &str,
    origin: &str,
    path: &str,
) {
    let cache = cache(origin, template);
    let runtime = BrowserDocumentRuntime {
        origin: RenderOrigin::from_normalized(origin).unwrap(),
        cache: &cache,
        cache_enabled: true,
        sources,
    };
    let get = BrowserSsrRequest {
        method: "GET",
        accept: None,
        freshness: Freshness::default(),
    };
    let first = navigate(&runtime, host, origin, path);
    let BrowserSsrOutcome::Send(cold) = plan_browser_navigation(get, &first, markers) else {
        panic!("Today must render from the complete typed fixture");
    };
    assert_eq!(cold.status, 200);
    let html = std::str::from_utf8(cold.body.as_deref().unwrap()).unwrap();
    assert!(html.contains(&format!("Rendered {path}")));
    assert!(html.contains("Isolated Clinton terminal"));
    assert!(html.contains("Isolated Mukilteo terminal"));
    assert!(html.contains("isolated-crossing"));
    assert!(html.contains("isolated-today-notice"));
    assert!(html.contains(r#""coreReady":true"#));
    assert!(html.contains(r#""windSpeedKmh":20"#));
    assert!(!html.contains("private-request-canary"));
    assert_eq!(sources.take_trace(), fill_trace());
    assert_eq!(cache.sizes().dynamic, 1);

    let revalidate = BrowserSsrRequest {
        freshness: Freshness {
            if_none_match: cold.etag,
            ..Default::default()
        },
        ..get
    };
    let second = navigate(&runtime, host, origin, path);
    let BrowserSsrOutcome::Send(warm) = plan_browser_navigation(revalidate, &second, markers)
    else {
        panic!("warm Today document must revalidate");
    };
    assert_eq!(warm.status, 304);
    assert_eq!(warm.etag, cold.etag);
    assert!(sources.take_trace().is_empty());
    assert_eq!(cache.sizes().dynamic, 1);
}

/// Cross both Today host profiles through Node and reject transient snapshot retention.
#[test]
fn today_crosses_real_node_and_caches_only_complete_source_outcomes() {
    let root = std::env::current_dir().unwrap();
    let sources = TodayRendererSources {
        states: Mutex::new(ScheduleStates {
            current: TodayScheduleStatus::Available,
            next: TodayScheduleStatus::Available,
        }),
        child: Mutex::new(
            ProvisionalFixtureRendererSupervisor::spawn(fixture_launch(&root)).unwrap(),
        ),
        trace: Arc::default(),
        correlation: AtomicUsize::new(0),
    };
    let template = PreparedRenderTemplate::prepare(RELEASE_TEMPLATE).unwrap();
    let compiled = compile_public_ssr_marker_documents(RELEASE_TEMPLATE).unwrap();
    let markers = marker_plan(&compiled);

    assert_cached_profile(
        &sources,
        &template,
        &markers,
        STATUS_HOST,
        STATUS_ORIGIN,
        "/",
    );
    assert_cached_profile(
        &sources,
        &template,
        &markers,
        FERRY_HOST,
        FERRY_ORIGIN,
        "/today",
    );

    sources.states.lock().unwrap().current = TodayScheduleStatus::Refreshing;
    let cache = cache(FERRY_ORIGIN, &template);
    let runtime = BrowserDocumentRuntime {
        origin: RenderOrigin::from_normalized(FERRY_ORIGIN).unwrap(),
        cache: &cache,
        cache_enabled: true,
        sources: &sources,
    };
    let get = BrowserSsrRequest {
        method: "GET",
        accept: None,
        freshness: Freshness::default(),
    };
    // two identical requests must each reload because the first source is transient
    for _ in 0..2 {
        let navigation = navigate(&runtime, FERRY_HOST, FERRY_ORIGIN, "/today");
        let BrowserSsrOutcome::Send(response) = plan_browser_navigation(get, &navigation, &markers)
        else {
            panic!("transient Today source must still render its typed absence envelope");
        };
        assert_eq!(response.status, 200);
        let html = std::str::from_utf8(response.body.as_deref().unwrap()).unwrap();
        assert!(html.contains(r#""reason":"refreshing""#));
        assert!(html.contains("isolated-crossing"));
        assert_eq!(sources.take_trace(), fill_trace());
        assert_eq!(cache.sizes().dynamic, 0);
    }
    assert_eq!(sources.correlation.load(Ordering::Relaxed), 4);
    let mut child = sources.child.into_inner().unwrap();
    child.shutdown().unwrap();
    assert!(child.is_reaped());
}
