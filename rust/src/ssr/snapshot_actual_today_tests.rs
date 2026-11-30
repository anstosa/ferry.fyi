use std::{cell::RefCell, convert::Infallible, rc::Rc};

use super::*;
use crate::ssr::{
    document_admission::PublicDocumentPlan,
    document_cache::HostProfile,
    document_render::{DocumentLoad, SnapshotLoad},
    route_match::{ParsedPublicUrl, match_public_ssr_route},
    snapshot_today_loader::load_today_route_snapshot,
};
use crate::{
    api::{
        public_content_read::{
            PublicAnnouncement, PublicContent, PublicCrawlerAccess, PublicCrawlerPolicy,
            PublicMaintenance,
        },
        public_schedule_service::{PublicSchedulePayload, PublicScheduleServiceResult},
    },
    jobs::{
        forecast_live_crossing::{ForecastLiveCrossing, LiveCrossingValue},
        wsf_bulletin_cache::{WsfBulletinHandle, WsfBulletinNormalizationAuthority},
        wsf_camera_model_cache::WsfCameraHandle,
        wsf_public_schedule_record::{WsfPublicScheduleRecord, WsfPublicScheduleSlot},
        wsf_schedule_pair_refresh::WsfScheduleSlotVessel,
        wsf_terminal_model_cache::{
            WsfTerminalOverrideAuthority, WsfTerminalOverrideProjection, WsfTerminalStaticOverride,
        },
        wsf_terminal_refresh::{
            TerminalAddressRecord, TerminalCacheRecord, TerminalInfoRecord,
            WsfTerminalCoordinatePresence, WsfTerminalLocationOrder, WsfTerminalTextPresence,
        },
    },
    ssr::snapshot_terminal_projection::TerminalProjectionSource,
};

/// Supply inert URL and HTML operations because these terminal rows have no bulletins.
#[derive(Clone)]
struct BulletinAuthority;

impl WsfBulletinNormalizationAuthority for BulletinAuthority {
    type HtmlError = Infallible;
    type ParsedUrl = String;

    /// Preserve unused fixture HTML.
    fn html_to_text(&mut self, html: &str) -> Result<String, Self::HtmlError> {
        Ok(html.to_owned())
    }

    /// Return the fixture alias unchanged.
    fn terminal_abbreviation(&mut self, alias: &str) -> Option<String> {
        Some(alias.to_owned())
    }

    /// Keep unused terminal rewrites absent.
    fn static_terminal_slug(&mut self, _: &str) -> Option<String> {
        None
    }

    /// Keep unused URL parsing absent.
    fn parse_whatwg_url(&mut self, _: &str, _: &str) -> Option<Self::ParsedUrl> {
        None
    }

    /// Return no unused hostname.
    fn whatwg_hostname(&self, _: &Self::ParsedUrl) -> String {
        String::new()
    }

    /// Return no unused pathname.
    fn whatwg_pathname(&self, _: &Self::ParsedUrl) -> String {
        String::new()
    }

    /// Return no unused query.
    fn whatwg_search(&self, _: &Self::ParsedUrl) -> String {
        String::new()
    }

    /// Return no unused fragment.
    fn whatwg_hash(&self, _: &Self::ParsedUrl) -> String {
        String::new()
    }

    /// Preserve unused pathname mutation.
    fn set_whatwg_pathname(&mut self, parsed: &mut Self::ParsedUrl, pathname: &str) {
        *parsed = pathname.to_owned();
    }

    /// Clone the unused URL.
    fn whatwg_href(&self, parsed: &Self::ParsedUrl) -> String {
        parsed.clone()
    }

    /// Reject every unused fixture hostname.
    fn is_ferry_fyi_public_host(&mut self, _: &str) -> bool {
        false
    }
}

struct StaticAuthority;

impl WsfTerminalOverrideAuthority<WsfBulletinHandle, WsfCameraHandle> for StaticAuthority {
    type Error = Infallible;

    /// Attach complete static fields to each actual cache fixture.
    fn terminal_override(
        &mut self,
        terminal_id: &str,
        record: Rc<TerminalCacheRecord<WsfBulletinHandle, WsfCameraHandle>>,
    ) -> Result<
        Option<WsfTerminalOverrideProjection<WsfBulletinHandle, WsfCameraHandle>>,
        Self::Error,
    > {
        Ok(Some(WsfTerminalOverrideProjection {
            record,
            static_data: WsfTerminalStaticOverride {
                aliases: Vec::new(),
                popularity: 0.5,
                slug: format!("terminal-{terminal_id}"),
                vessel_watch_url: format!("https://vessels.test/{terminal_id}"),
            },
        }))
    }
}

/// Build one complete actual terminal cache record without unrelated children.
fn terminal_record(id: &str) -> TerminalCacheRecord<WsfBulletinHandle, WsfCameraHandle> {
    TerminalCacheRecord {
        abbreviation: id.to_owned(),
        bulletins: Vec::new(),
        cameras: Vec::new(),
        has_elevator: false,
        has_food: false,
        has_overhead_loading: false,
        has_restroom: true,
        has_waiting_room: false,
        id: id.to_owned(),
        info: TerminalInfoRecord {
            ada: WsfTerminalTextPresence::Absent,
            airport: String::new(),
            bicycle: WsfTerminalTextPresence::Absent,
            construction: WsfTerminalTextPresence::Absent,
            food: WsfTerminalTextPresence::Absent,
            lost: WsfTerminalTextPresence::Absent,
            motorcycle: WsfTerminalTextPresence::Absent,
            parking: String::new(),
            security: WsfTerminalTextPresence::Absent,
            train: WsfTerminalTextPresence::Absent,
            truck: WsfTerminalTextPresence::Absent,
        },
        latitude: WsfTerminalCoordinatePresence::Value(47.9),
        location_address: TerminalAddressRecord {
            city: WsfTerminalTextPresence::Null,
            line_one: WsfTerminalTextPresence::Null,
            line_two: WsfTerminalTextPresence::Null,
            state: WsfTerminalTextPresence::Null,
            zip: WsfTerminalTextPresence::Null,
        },
        location_link: WsfTerminalTextPresence::Null,
        location_order: WsfTerminalLocationOrder::Provider,
        longitude: WsfTerminalCoordinatePresence::Value(-122.3),
        name: format!("Terminal {id}"),
        terminal_url: format!("https://terminals.test/{id}"),
        wait_times: Vec::new(),
    }
}

/// Build one actual directory with terminal five and ordered top-level mates.
fn terminal_cache(mate_ids: &[&str]) -> WsfRefreshTerminalCache<WsfRouteStaticMetadata> {
    let mut cache = WsfRefreshTerminalCache::new();
    let mut authority = StaticAuthority;
    let terminal = cache
        .get_or_create(terminal_record("5"), &mut authority)
        .expect("terminal five")
        .terminal;
    let mates = mate_ids
        .iter()
        .map(|id| {
            cache
                .get_or_create(terminal_record(id), &mut authority)
                .expect("mate")
                .terminal
        })
        .collect::<Vec<_>>();
    // settle every mate before linking terminal five to its payloads.
    for mate in &mates {
        cache.link(mate, Vec::new(), Vec::new());
    }
    cache.link(
        &terminal,
        mates.iter().map(|mate| mate.payload_handle()).collect(),
        Vec::new(),
    );
    cache
}

/// Replace one live terminal revision while preserving its stable cache identity and links.
fn replace_terminal_revision(
    cache: &WsfRefreshTerminalCache<WsfRouteStaticMetadata>,
    id: &str,
    name: &str,
    airport: &str,
    parking: &str,
    latitude: WsfTerminalCoordinatePresence,
) {
    let terminal = cache.get(id).expect("terminal revision");
    let mut replacement = terminal_record(id);
    replacement.name = name.to_owned();
    replacement.info.airport = airport.to_owned();
    replacement.info.parking = parking.to_owned();
    replacement.latitude = latitude;
    cache
        .update::<Infallible>(&terminal, replacement)
        .expect("replace terminal revision");
}

/// Publish changed terminal rows and mate links while the companion group settles.
fn mutate_today_terminal_directory(cache: &WsfRefreshTerminalCache<WsfRouteStaticMetadata>) {
    replace_terminal_revision(
        cache,
        "246",
        "New selected mate",
        "new-mate-airport",
        "new-mate-parking",
        WsfTerminalCoordinatePresence::Value(48.1),
    );
    replace_terminal_revision(
        cache,
        "5",
        "New terminal",
        "new-terminal-airport",
        "new-terminal-parking",
        WsfTerminalCoordinatePresence::Value(48.2),
    );
    let terminal = cache.get("5").expect("terminal five");
    let replacement_mate = cache.get("10").expect("replacement mate");
    cache.link(
        &terminal,
        vec![replacement_mate.payload_handle()],
        Vec::new(),
    );
}

/// Construct one valid actual live schedule with an optional malformed crossing.
fn schedule(date: &str, crossing: Option<ForecastLiveCrossing>) -> WsfPublicScheduleRecord {
    WsfPublicScheduleRecord {
        date: date.to_owned(),
        key: format!("5-246-{date}"),
        mate_id: "246".to_owned(),
        terminal_id: "5".to_owned(),
        slots: vec![WsfPublicScheduleSlot {
            allows_passengers: true,
            allows_vehicles: true,
            arrival_time: None,
            cancellation_reason: None,
            crossing,
            estimate: None,
            estimate_capacity: None,
            has_passed: false,
            mate_id: "246".to_owned(),
            time: 1_800_000_000.0,
            vessel: WsfScheduleSlotVessel::Fallback {
                abbreviation: "TOK".to_owned(),
                id: "18".to_owned(),
                name: "Tokitae".to_owned(),
                speed: 12.0,
                tall_vehicle_capacity: 7.0,
                vehicle_capacity: 88.0,
                vessel_watch_url: "https://ferry.fyi/vessels/18".to_owned(),
            },
            vessel_position: None,
            tide: None,
            weather: None,
            wuid: "Fri-12-00".to_owned(),
        }],
        source_updated_at: Some(Some(1_800_000_050.0)),
        forecast_source_updated_at: None,
        valid_range: None,
    }
}

/// Retain one missing required crossing value as typed actual evidence.
fn malformed_crossing() -> ForecastLiveCrossing {
    ForecastLiveCrossing {
        arrival_id: "246".to_owned(),
        capacity_report_updated_at: None,
        departure_delta: None,
        departure_id: "5".to_owned(),
        departure_time: 1_800_000_000.0,
        drive_up_capacity: LiveCrossingValue::Value(80.0),
        has_drive_up: LiveCrossingValue::Missing,
        has_reservations: LiveCrossingValue::Value(false),
        is_cancelled: LiveCrossingValue::Value(false),
        reservable_capacity: LiveCrossingValue::Null,
        total_capacity: LiveCrossingValue::Value(88.0),
        vessel_id: None,
        vessel_name: None,
    }
}

/// Build actual owned public content with observable notice values.
fn public_content() -> PublicContent {
    PublicContent {
        announcements: vec![PublicAnnouncement {
            body: "Body".to_owned(),
            id: "notice".to_owned(),
            title: "Title".to_owned(),
        }],
        crawler_policy: PublicCrawlerPolicy {
            ai_crawlers: PublicCrawlerAccess::Allow,
            disallow_paths: Vec::new(),
        },
        leaderboard_indexing_enabled: true,
        leaderboard_sharing_enabled: true,
        maintenance: PublicMaintenance {
            enabled: true,
            message: "Maintenance".to_owned(),
        },
    }
}

/// Preferred eligible mate order and fallback use exact actual top-level handles.
#[test]
fn selects_preferred_actual_mate_then_projects_mate_before_terminal() {
    // cover preferred eligibility and first-mate fallback with actual cache handles
    for (mates, expected) in [(vec!["14", "246", "10"], "246"), (vec!["14"], "14")] {
        let cache = terminal_cache(&mates);
        let read = ActualTodayTerminalRead::capture(&cache, &BTreeMap::new(), BulletinAuthority);
        read.with_identity(|identity| {
            assert_eq!(identity.terminal_id, "5");
            assert_eq!(identity.mate_id, expected);
            assert_eq!(identity.mate_ids, mates);
        })
        .expect("identity read")
        .expect("selected identity");
        read.with_projected(|selected| {
            assert_eq!(selected.mate.identity().id, expected);
            assert_eq!(selected.terminal.identity().id, "5");
            assert!(matches!(
                selected.mate,
                TerminalProjectionSource::Complete(_)
            ));
            assert!(matches!(
                selected.terminal,
                TerminalProjectionSource::Complete(_)
            ));
        })
        .expect("projection read")
        .expect("selected projection");
    }
}

/// An empty terminal-five mate list remains typed absence before source starts.
#[test]
fn preserves_missing_actual_mate_as_selection_absence() {
    let cache = terminal_cache(&[]);
    let read = ActualTodayTerminalRead::capture(&cache, &BTreeMap::new(), BulletinAuthority);
    assert_eq!(read.with_identity(|_| ()).expect("identity read"), None);
    assert_eq!(read.with_projected(|_| ()).expect("projection read"), None);
}

/// Actual passive schedules, content, and WSF status remain callback scoped.
#[test]
fn borrows_complete_actual_today_group() {
    let group = ActualTodayGroup {
        current: PublicScheduleServiceResult::Available {
            schedule: PublicSchedulePayload::Live(Rc::new(schedule("2027-01-15", None))),
            timestamp: 1_800_000_100.0,
        },
        next: PublicScheduleServiceResult::Refreshing,
        notices: public_content(),
        wsf: contract::WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        },
    };
    group.with_values(|values| {
        let TodayScheduleRead::Available(Ok(current)) = values.current else {
            panic!("actual current schedule");
        };
        assert_eq!(current.schedule.date, "2027-01-15");
        assert!(matches!(values.next, TodayScheduleRead::Refreshing));
        assert_eq!(values.notices.announcements[0].id, "notice");
        assert_eq!(values.wsf.core_ready, Some(true));
    });
}

/// Malformed actual available data stays distinct from passive source status.
#[test]
fn preserves_exact_actual_malformed_schedule_evidence() {
    let group = ActualTodayGroup {
        current: PublicScheduleServiceResult::Available {
            schedule: PublicSchedulePayload::Live(Rc::new(schedule(
                "2027-01-15",
                Some(malformed_crossing()),
            ))),
            timestamp: 1_800_000_100.0,
        },
        next: PublicScheduleServiceResult::Warming,
        notices: public_content(),
        wsf: contract::WsfStatus {
            core_ready: None,
            offline: true,
            warming: Some(true),
        },
    };
    group.with_values(|values| {
        assert_eq!(
            values.current,
            TodayScheduleRead::Available(Err(TodayScheduleMalformedAvailable {
                field: TodayScheduleMalformedField::CrossingHasDriveUp,
                slot_index: 0,
                state: TodayScheduleMalformedState::Missing,
            }))
        );
        assert!(matches!(values.next, TodayScheduleRead::Warming));
        assert!(values.wsf.offline);
    });
}

struct Effects<'a> {
    cache: &'a WsfRefreshTerminalCache<WsfRouteStaticMetadata>,
    conversions: RefCell<Vec<String>>,
    expected_mate: &'static str,
    fail_current: bool,
    mutate_on_settle: bool,
    retained: RefCell<Option<TestFailedDrain>>,
    trace: RefCell<Vec<String>>,
}

type TestScheduleRead = Result<
    (
        ActualTodayScheduleRequest,
        PublicScheduleServiceResult<Rc<WsfPublicScheduleRecord>>,
    ),
    (),
>;
type TestFailedDrain = TodayPendingReads<TestScheduleRead, contract::WsfStatus, PublicContent>;

impl ActualTodaySourceEffects for Effects<'_> {
    type Authority = BulletinAuthority;
    type ScheduleRead = TestScheduleRead;
    type WsfRead = contract::WsfStatus;
    type NoticesRead = PublicContent;
    type FailedDrain = TestFailedDrain;
    type Error = Infallible;

    /// Record the directory read before any companion source is started.
    fn terminal_authority(&self) -> Result<Self::Authority, Self::Error> {
        self.trace.borrow_mut().push("terminals".into());
        Ok(BulletinAuthority)
    }

    /// Start current then next using the exact selected pair and service days.
    fn start_schedule(&self, request: ActualTodayScheduleRequest) -> Self::ScheduleRead {
        let first = !self
            .trace
            .borrow()
            .iter()
            .any(|event| event == "start-current");
        // label the two identical schedule operations by source invocation order
        let name = if first { "start-current" } else { "start-next" };
        self.trace.borrow_mut().push(name.into());
        // retain the injected first rejection as a started handle
        if first && self.fail_current {
            return Err(());
        }
        let result = PublicScheduleServiceResult::Available {
            schedule: PublicSchedulePayload::Live(Rc::new(schedule(&request.date, None))),
            timestamp: 1_800_000_100.0,
        };
        Ok((request, result))
    }

    /// Start actual WSF status after both schedules.
    fn start_wsf(&self) -> Self::WsfRead {
        self.trace.borrow_mut().push("start-wsf".into());
        contract::WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        }
    }

    /// Start actual public content last in the Promise-all invocation order.
    fn start_notices(&self) -> Self::NoticesRead {
        self.trace.borrow_mut().push("start-notices".into());
        public_content()
    }

    /// Settle only after all four start calls and retain their actual owned values.
    fn settle(
        &self,
        pending: TodayPendingReads<Self::ScheduleRead, Self::WsfRead, Self::NoticesRead>,
    ) -> TodaySettlement<ActualTodayGroup, Self::FailedDrain> {
        self.trace.borrow_mut().push("settle".into());
        // model updates after Promise launch must not change the captured directory result
        if self.mutate_on_settle {
            mutate_today_terminal_directory(self.cache);
        }
        // preserve every survivor when either started schedule rejected
        if pending.current.is_err() || pending.next.is_err() {
            return TodaySettlement::Failed(pending);
        }
        let current = pending.current.expect("checked current");
        let next = pending.next.expect("checked next");
        assert_eq!(current.0.departing_id, "5");
        assert_eq!(current.0.arriving_id, self.expected_mate);
        assert_eq!(next.0.departing_id, "5");
        assert_eq!(next.0.arriving_id, self.expected_mate);
        assert_ne!(current.0.date, next.0.date);
        TodaySettlement::Complete(ActualTodayGroup {
            current: current.1,
            next: next.1,
            notices: pending.notices,
            wsf: pending.wsf,
        })
    }

    /// Record explicit survivor custody after first rejection.
    fn retain_failed(&self, drain: Self::FailedDrain) {
        self.trace.borrow_mut().push("retain-failed".into());
        self.retained.replace(Some(drain));
    }

    /// Normal fixture timestamps never need a near-TimeClip offset lookup.
    fn schedule_source_offset_minutes(&self, _: i64) -> Result<i32, Self::Error> {
        panic!("normal actual fixture timestamp")
    }

    /// Preserve reviewed text if a future fixture adds terminal HTML.
    fn html_to_plain_text(
        &self,
        html: &str,
        _: HtmlToPlainTextOptions,
    ) -> Result<String, Self::Error> {
        self.conversions.borrow_mut().push(html.to_owned());
        Ok(html.to_owned())
    }
}

/// All actual source cases preserve selection and source invocation parity with Node.
#[test]
fn loads_all_today_cases_through_actual_owned_source_composition() {
    let cases = [
        ("preferred-246", vec!["14", "246", "10"], "246"),
        ("preferred-10", vec!["14", "10", "246"], "10"),
        ("fallback-first", vec!["14"], "14"),
    ];
    // execute each actual loader case before emitting its source-only parity row
    for (name, mate_ids, expected_mate) in cases {
        let cache = terminal_cache(&mate_ids);
        let docks = BTreeMap::new();
        let effects = Effects {
            cache: &cache,
            conversions: RefCell::new(Vec::new()),
            expected_mate,
            fail_current: false,
            mutate_on_settle: false,
            retained: RefCell::new(None),
            trace: RefCell::new(Vec::new()),
        };
        let services = ActualTodaySnapshotServices::new(&cache, &docks, effects);
        let matched = match_public_ssr_route(
            ParsedPublicUrl {
                hostname: "ferry.fyi",
                pathname: "/today",
                raw_search: "",
            },
            None,
        )
        .expect("Today route");
        let plan = PublicDocumentPlan {
            ad_placement_binding: None,
            host: HostProfile::FerryFyi,
            matched,
        };
        let loaded = load_today_route_snapshot(
            SnapshotLoad {
                selected: DocumentLoad::Public(&plan),
                canonical_url: "https://ferry.fyi/today",
                rendered_at_ms: 1_785_240_000_000,
            },
            &services,
        );
        assert!(loaded.is_ok());
        let trace = services.effects.trace.borrow();
        assert_eq!(
            trace.as_slice(),
            [
                "terminals",
                "start-current",
                "start-next",
                "start-wsf",
                "start-notices",
                "settle",
            ]
        );
        assert!(services.effects.retained.borrow().is_none());
        assert_eq!(
            services.effects.conversions.borrow().as_slice(),
            ["", "", "", ""]
        );
        let source_trace = trace[..5]
            .iter()
            .map(|event| match event.as_str() {
                "start-current" => "schedule-current",
                "start-next" => "schedule-next",
                "start-wsf" => "wsf",
                "start-notices" => "notices",
                other => other,
            })
            .collect::<Vec<_>>()
            .join(",");
        println!("ACTUAL_TODAY_CASE {name}\t{expected_mate}\t{source_trace}");
    }
}

/// Settlement-time cache updates cannot alter the plain terminal directory already read.
#[test]
fn uses_frozen_raw_terminal_rows_then_converts_mate_before_terminal() {
    let cache = terminal_cache(&["14", "246", "10"]);
    replace_terminal_revision(
        &cache,
        "246",
        "Old selected mate",
        "old-mate-airport",
        "old-mate-parking",
        WsfTerminalCoordinatePresence::Value(47.95),
    );
    replace_terminal_revision(
        &cache,
        "5",
        "Old terminal",
        "old-terminal-airport",
        "old-terminal-parking",
        WsfTerminalCoordinatePresence::Value(47.9),
    );
    let docks = BTreeMap::new();
    let effects = Effects {
        cache: &cache,
        conversions: RefCell::new(Vec::new()),
        expected_mate: "246",
        fail_current: false,
        mutate_on_settle: true,
        retained: RefCell::new(None),
        trace: RefCell::new(Vec::new()),
    };
    let services = ActualTodaySnapshotServices::new(&cache, &docks, effects);
    let matched = match_public_ssr_route(
        ParsedPublicUrl {
            hostname: "ferry.fyi",
            pathname: "/today",
            raw_search: "",
        },
        None,
    )
    .expect("Today route");
    let plan = PublicDocumentPlan {
        ad_placement_binding: None,
        host: HostProfile::FerryFyi,
        matched,
    };
    let loaded = load_today_route_snapshot(
        SnapshotLoad {
            selected: DocumentLoad::Public(&plan),
            canonical_url: "https://ferry.fyi/today",
            rendered_at_ms: 1_785_240_000_000,
        },
        &services,
    );
    assert!(loaded.is_ok());
    assert_eq!(
        services.effects.conversions.borrow().as_slice(),
        [
            "old-mate-airport",
            "old-mate-parking",
            "old-terminal-airport",
            "old-terminal-parking",
        ]
    );
    let current_terminal = cache.get("5").expect("mutated terminal");
    assert_eq!(current_terminal.publication().record.name, "New terminal");
    assert_eq!(
        current_terminal
            .publication()
            .links
            .as_ref()
            .expect("mutated links")
            .mates[0]
            .publication()
            .record
            .id,
        "10"
    );
}

/// A rejected first schedule still starts every sibling before survivor transfer.
#[test]
fn retains_actual_sibling_handles_after_first_rejection() {
    let cache = terminal_cache(&["14", "246", "10"]);
    replace_terminal_revision(
        &cache,
        "5",
        "Malformed old terminal",
        "old-terminal-airport",
        "old-terminal-parking",
        WsfTerminalCoordinatePresence::Null,
    );
    let docks = BTreeMap::new();
    let effects = Effects {
        cache: &cache,
        conversions: RefCell::new(Vec::new()),
        expected_mate: "246",
        fail_current: true,
        mutate_on_settle: true,
        retained: RefCell::new(None),
        trace: RefCell::new(Vec::new()),
    };
    let services = ActualTodaySnapshotServices::new(&cache, &docks, effects);
    let matched = match_public_ssr_route(
        ParsedPublicUrl {
            hostname: "ferry.fyi",
            pathname: "/today",
            raw_search: "",
        },
        None,
    )
    .expect("Today route");
    let plan = PublicDocumentPlan {
        ad_placement_binding: None,
        host: HostProfile::FerryFyi,
        matched,
    };
    assert_eq!(
        load_today_route_snapshot(
            SnapshotLoad {
                selected: DocumentLoad::Public(&plan),
                canonical_url: "https://ferry.fyi/today",
                rendered_at_ms: 1_785_240_000_000,
            },
            &services,
        ),
        Err(crate::ssr::document_render::SnapshotLoadFailure::Unavailable)
    );
    assert_eq!(
        services.effects.trace.borrow().as_slice(),
        [
            "terminals",
            "start-current",
            "start-next",
            "start-wsf",
            "start-notices",
            "settle",
            "retain-failed",
        ]
    );
    let retained = services.effects.retained.borrow();
    let retained = retained.as_ref().expect("failed survivor custody");
    assert!(retained.current.is_err());
    assert!(retained.next.is_ok());
    assert_eq!(retained.wsf.core_ready, Some(true));
    assert_eq!(retained.notices.announcements[0].id, "notice");
    // first rejection wins before deferred terminal conversion or integrity validation
    assert!(services.effects.conversions.borrow().is_empty());
}
