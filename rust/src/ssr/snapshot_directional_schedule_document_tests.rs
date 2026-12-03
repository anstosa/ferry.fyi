//! Exercise complete directional schedule snapshots and the closed byte oracle.

// the standalone root mounts complete production admission and source modules
#![allow(dead_code)]
// snapshot validation owns a private scalar module beside the public writer
#![allow(clippy::duplicate_mod)]
#![forbid(unsafe_code)]

mod admission;
mod canonical_resolver;
#[allow(unused_imports)]
#[path = "../contract/source_graph.rs"]
mod contract;
mod document_admission;
mod document_cache;
mod document_render;
mod pacific_projection;
mod protocol;
mod query_policy;
mod render_request;
mod route_match;
mod snapshot_camera_frames_projection;
mod snapshot_camera_frames_source;
mod snapshot_camera_route_sources;
mod snapshot_directional_schedule_document;
mod snapshot_directional_schedule_sources;
mod snapshot_home;
mod snapshot_identity;
mod snapshot_json;
mod snapshot_scalars;
mod snapshot_schedule_projection;
mod snapshot_terminal_projection;
mod snapshot_today;
mod snapshot_today_document;
mod supervisor;

use canonical_resolver::{CanonicalAdPlacementBinding, CanonicalAdRouteIdentity};
use document_admission::PublicDocumentPlan;
use document_cache::HostProfile;
use route_match::{ParsedPublicUrl, StaticTerminalResolver, match_public_ssr_route};
use snapshot_directional_schedule_document::{
    DirectionalScheduleDocumentError, produce_directional_schedule_document,
};
use snapshot_directional_schedule_sources::DirectionalScheduleSourcesInput;
use snapshot_home::{HomeAnnouncement, HomeNotices, HomeSelectedAd};
use snapshot_json::AdCampaignCreative;
use snapshot_schedule_projection::{
    NullableNumber, ProjectedPublicSchedule, ProjectedScheduleResponse,
};
use snapshot_terminal_projection::{
    BulletinLevel, ProjectedTerminal, ProjectedTerminalLocation, TerminalBulletin, TerminalIdentity,
};
use snapshot_today::TodayWsfStatus;
use snapshot_today_document::{TodayDocumentError, TodayScheduleData};
use std::io::{self, BufRead};

const RENDERED_AT_MILLIS: i64 = 1_775_000_000_000;
const CLINTON: TerminalIdentity<'static> = TerminalIdentity {
    abbreviation: "CLI",
    id: "5",
    name: "Clinton “雪”",
};
const MUKILTEO: TerminalIdentity<'static> = TerminalIdentity {
    abbreviation: "MUK",
    id: "14",
    name: "Mukilteo & 東京",
};
const SEATTLE: TerminalIdentity<'static> = TerminalIdentity {
    abbreviation: "SEA",
    id: "7",
    name: "Seattle «雪»",
};
const BAINBRIDGE: TerminalIdentity<'static> = TerminalIdentity {
    abbreviation: "BBG",
    id: "3",
    name: "Bainbridge & 東京",
};
const BREMERTON: TerminalIdentity<'static> = TerminalIdentity {
    abbreviation: "BMT",
    id: "4",
    name: "Bremerton",
};
const CLINTON_MATES: &[TerminalIdentity<'static>] = &[MUKILTEO];
const MUKILTEO_MATES: &[TerminalIdentity<'static>] = &[CLINTON];
const SEATTLE_MATES: &[TerminalIdentity<'static>] = &[BAINBRIDGE, BREMERTON];
const BAINBRIDGE_MATES: &[TerminalIdentity<'static>] = &[SEATTLE];
const ANNOUNCEMENTS: &[HomeAnnouncement<'static>] = &[HomeAnnouncement {
    body: "Schedule notice 雪",
    id: "schedule-notice",
    title: "Sailings",
}];
const BULLETINS: &[TerminalBulletin<'static>] = &[TerminalBulletin {
    body_html: "<p>Route bulletin</p>",
    body_text: "Route bulletin",
    date: 1_774_000_000.5,
    level: BulletinLevel::Info,
    route_prefix: "Sea/Bi",
    terminal_id: "7",
    title: "Route bulletin 雪",
    url: None,
}];

/// Construct one exact admitted schedule plan and effective ad binding.
fn plan(path: &str, raw_search: &str, departure_id: &str, arrival_id: &str) -> PublicDocumentPlan {
    let matched = match_public_ssr_route(
        ParsedPublicUrl {
            hostname: "ferry.fyi",
            pathname: path,
            raw_search,
        },
        Some(StaticTerminalResolver),
    )
    .expect("schedule route");
    PublicDocumentPlan {
        ad_placement_binding: Some(CanonicalAdPlacementBinding {
            placement_key: format!("schedule--{departure_id}--{arrival_id}"),
            route_identity: CanonicalAdRouteIdentity {
                arrival_terminal_id: Some(arrival_id.to_owned()),
                canonical_path: matched.canonical_path.clone(),
                departure_terminal_id: Some(departure_id.to_owned()),
                route_id: matched.route.id,
            },
        }),
        host: HostProfile::FerryFyi,
        matched,
    }
}

/// Construct one minimal complete terminal projection.
fn projected_terminal(
    identity: TerminalIdentity<'static>,
    mates: &'static [TerminalIdentity<'static>],
    bulletins: &'static [TerminalBulletin<'static>],
) -> ProjectedTerminal<'static> {
    ProjectedTerminal {
        identity,
        bulletins,
        cameras: &[],
        has_elevator: true,
        has_food: false,
        has_overhead_loading: false,
        has_restroom: true,
        has_waiting_room: true,
        info: Vec::new(),
        location: ProjectedTerminalLocation {
            address: None,
            latitude: 47.6,
            link: None,
            longitude: -122.3,
        },
        mates,
        popularity: 1.0,
        routes: Vec::new(),
        terminal_url: None,
        vessel_watch_url: None,
        wait_times: Vec::new(),
    }
}

/// Construct one already-selected anonymous creative.
fn creative(placement_key: &str) -> AdCampaignCreative {
    AdCampaignCreative {
        advertiser_name: "Ferry FYI".to_owned(),
        body: "Plan your crossing".to_owned(),
        campaign_id: "schedule-document".to_owned(),
        headline: "Sail today".to_owned(),
        placement_key: placement_key.to_owned(),
        target_url: "https://ferry.fyi/about".to_owned(),
    }
}

/// Construct one available schedule response for the selected direction.
fn available(
    date: &'static str,
    terminal_id: &'static str,
    mate_id: &'static str,
) -> TodayScheduleData<'static> {
    TodayScheduleData::Available(ProjectedScheduleResponse {
        schedule: ProjectedPublicSchedule {
            date,
            key: "fixture-key",
            mate_id,
            slots: Vec::new(),
            source_updated_at: Some(NullableNumber::Number(1_774_999_999.123)),
            terminal_id,
            valid_range: None,
        },
        timestamp: 1_775_000_000.25,
    })
}

/// Produce one of four exact direction, query and status combinations.
fn case_output(name: &str) -> Result<Vec<u8>, DirectionalScheduleDocumentError> {
    let (plan, terminal, mate, current, next, notices, wsf, with_creative) = match name {
        "terminal-dated-value" => (
            plan("/clinton", "?date=2026-04-01", "5", "14"),
            projected_terminal(CLINTON, CLINTON_MATES, &[]),
            projected_terminal(MUKILTEO, MUKILTEO_MATES, &[]),
            available("2026-04-01", "5", "14"),
            available("2026-04-02", "5", "14"),
            HomeNotices {
                announcements: ANNOUNCEMENTS,
                maintenance_enabled: true,
                maintenance_message: "Planned",
            },
            TodayWsfStatus {
                core_ready: Some(true),
                offline: false,
                warming: Some(false),
            },
            true,
        ),
        "terminal-undated-warming" => (
            plan("/clinton", "", "5", "14"),
            projected_terminal(CLINTON, CLINTON_MATES, &[]),
            projected_terminal(MUKILTEO, MUKILTEO_MATES, &[]),
            TodayScheduleData::Warming,
            TodayScheduleData::NotFound,
            HomeNotices {
                announcements: &[],
                maintenance_enabled: false,
                maintenance_message: "",
            },
            TodayWsfStatus {
                core_ready: None,
                offline: false,
                warming: Some(true),
            },
            false,
        ),
        "mate-dated-absent" => (
            plan("/seattle/bainbridge", "?date=2026-04-01", "7", "3"),
            projected_terminal(SEATTLE, SEATTLE_MATES, BULLETINS),
            projected_terminal(BAINBRIDGE, BAINBRIDGE_MATES, &[]),
            TodayScheduleData::NotFound,
            TodayScheduleData::Refreshing,
            HomeNotices {
                announcements: &[],
                maintenance_enabled: false,
                maintenance_message: "",
            },
            TodayWsfStatus {
                core_ready: None,
                offline: true,
                warming: None,
            },
            false,
        ),
        "mate-undated-value" => (
            plan("/seattle/bainbridge", "", "7", "3"),
            projected_terminal(SEATTLE, SEATTLE_MATES, BULLETINS),
            projected_terminal(BAINBRIDGE, BAINBRIDGE_MATES, &[]),
            available("2026-03-31", "7", "3"),
            available("2026-04-01", "7", "3"),
            HomeNotices {
                announcements: ANNOUNCEMENTS,
                maintenance_enabled: false,
                maintenance_message: "",
            },
            TodayWsfStatus {
                core_ready: Some(false),
                offline: false,
                warming: Some(false),
            },
            true,
        ),
        _ => panic!("unknown closed schedule document case"),
    };
    let placement_key = plan
        .ad_placement_binding
        .as_ref()
        .expect("schedule placement")
        .placement_key
        .clone();
    let selected_creative = with_creative.then(|| creative(&placement_key));
    produce_directional_schedule_document(
        DirectionalScheduleSourcesInput {
            ad: HomeSelectedAd {
                creative: selected_creative.as_ref(),
                placement_key: &placement_key,
            },
            current,
            mate: &mate,
            next,
            notices,
            observed_at_millis: RENDERED_AT_MILLIS,
            plan: &plan,
            terminal: &terminal,
            wsf,
        },
        |_| Err(TodayDocumentError::SourceTimezoneUnavailable),
    )
    .map(|document| document.json().to_vec())
}

/// Project one no-data document for query-admission boundary tests.
fn absent_document(
    plan: &PublicDocumentPlan,
    terminal: &ProjectedTerminal<'_>,
    mate: &ProjectedTerminal<'_>,
) -> Result<Vec<u8>, DirectionalScheduleDocumentError> {
    let placement = plan.ad_placement_binding.as_ref().unwrap();
    produce_directional_schedule_document(
        DirectionalScheduleSourcesInput {
            ad: HomeSelectedAd {
                creative: None,
                placement_key: &placement.placement_key,
            },
            current: TodayScheduleData::NotFound,
            mate,
            next: TodayScheduleData::NotFound,
            notices: HomeNotices {
                announcements: &[],
                maintenance_enabled: false,
                maintenance_message: "",
            },
            observed_at_millis: RENDERED_AT_MILLIS,
            plan,
            terminal,
            wsf: TodayWsfStatus {
                core_ready: None,
                offline: false,
                warming: None,
            },
        },
        |_| Err(TodayDocumentError::SourceTimezoneUnavailable),
    )
    .map(|document| document.json().to_vec())
}

/// Emit whole snapshots for the no-network actual TypeScript differential.
fn main() {
    let stdin = io::stdin();
    // preserve checker case order exactly
    for line in stdin.lock().lines() {
        let name = line.expect("case line");
        println!(
            "{}",
            String::from_utf8(case_output(&name).expect("schedule document")).unwrap()
        );
    }
}

/// Terminal routes retain exact dated metadata, query and top-level order.
#[test]
fn produces_dated_terminal_document() {
    let json = String::from_utf8(case_output("terminal-dated-value").unwrap()).unwrap();
    assert!(json.starts_with(
        r#"{"canonicalHost":"ferry.fyi","canonicalPath":"/clinton","hostProfile":"ferry.fyi","indexability":"noindex""#
    ));
    assert!(json.contains(
        r#""description":"Clinton “雪” to Mukilteo & 東京 ferry schedule, departures, WSF wait reports, capacity forecasts, cameras and alerts. Source times vary; no boarding guarantee.""#
    ));
    assert!(json.contains(
        r#""title":"Clinton “雪” to Mukilteo & 東京 Ferry Wait Times & Schedule - Ferry FYI""#
    ));
    assert!(json.contains(r#""normalizedUrl":{"path":"/clinton","query":{"date":"2026-04-01"}}"#));
    assert!(
        json.contains(r#""routeId":"terminal-schedule","routeParams":{"terminalSlug":"clinton"}"#)
    );
}

/// Both undated route families are indexable and preserve canonical params.
#[test]
fn produces_undated_terminal_and_mate_documents() {
    let terminal = String::from_utf8(case_output("terminal-undated-warming").unwrap()).unwrap();
    assert!(terminal.contains(r#""indexability":"indexable""#));
    assert!(terminal.contains(r#""query":{}"#));
    assert!(terminal.contains(r#""reason":"warming""#));

    let mate = String::from_utf8(case_output("mate-undated-value").unwrap()).unwrap();
    assert!(mate.contains(r#""canonicalPath":"/seattle/bainbridge""#));
    assert!(mate.contains(
        r#""routeId":"mate-schedule","routeParams":{"terminalSlug":"seattle","mateSlug":"bainbridge"}"#
    ));
    assert!(mate.contains(
        r#""title":"Seattle «雪» to Bainbridge & 東京 Ferry Wait Times & Schedule - Ferry FYI""#
    ));
}

/// Dated mate snapshots remain noindex while absence sources remain exact.
#[test]
fn produces_dated_mate_absence_document() {
    let json = String::from_utf8(case_output("mate-dated-absent").unwrap()).unwrap();
    assert!(json.contains(r#""indexability":"noindex""#));
    assert!(json.contains(r#""reason":"source-unavailable""#));
    assert!(json.contains(r#""reason":"refreshing""#));
    assert!(json.contains("Route bulletin 雪"));
}

/// Completed documents move through the existing validated loader seam.
#[test]
fn exposes_loaded_snapshot_seam() {
    let plan = plan("/clinton", "", "5", "14");
    let terminal = projected_terminal(CLINTON, CLINTON_MATES, &[]);
    let mate = projected_terminal(MUKILTEO, MUKILTEO_MATES, &[]);
    let placement = plan.ad_placement_binding.as_ref().unwrap();
    let document = produce_directional_schedule_document(
        DirectionalScheduleSourcesInput {
            ad: HomeSelectedAd {
                creative: None,
                placement_key: &placement.placement_key,
            },
            current: TodayScheduleData::NotFound,
            mate: &mate,
            next: TodayScheduleData::NotFound,
            notices: HomeNotices {
                announcements: &[],
                maintenance_enabled: false,
                maintenance_message: "",
            },
            observed_at_millis: RENDERED_AT_MILLIS,
            plan: &plan,
            terminal: &terminal,
            wsf: TodayWsfStatus {
                core_ready: None,
                offline: false,
                warming: None,
            },
        },
        |_| Err(TodayDocumentError::SourceTimezoneUnavailable),
    )
    .unwrap();
    let loaded: document_render::LoadedPublicSnapshot = document.into_loaded_snapshot();
    drop(loaded);
}

/// Rejected query state and status-host detachments fail before whole bytes exist.
#[test]
fn rejects_detached_document_identity() {
    let mut rejected = plan("/clinton", "?date=not-a-date", "5", "14");
    let terminal = projected_terminal(CLINTON, CLINTON_MATES, &[]);
    let mate = projected_terminal(MUKILTEO, MUKILTEO_MATES, &[]);
    let placement = rejected.ad_placement_binding.as_ref().unwrap();
    let result = produce_directional_schedule_document(
        DirectionalScheduleSourcesInput {
            ad: HomeSelectedAd {
                creative: None,
                placement_key: &placement.placement_key,
            },
            current: TodayScheduleData::NotFound,
            mate: &mate,
            next: TodayScheduleData::NotFound,
            notices: HomeNotices {
                announcements: &[],
                maintenance_enabled: false,
                maintenance_message: "",
            },
            observed_at_millis: RENDERED_AT_MILLIS,
            plan: &rejected,
            terminal: &terminal,
            wsf: TodayWsfStatus {
                core_ready: None,
                offline: false,
                warming: None,
            },
        },
        |_| Err(TodayDocumentError::SourceTimezoneUnavailable),
    );
    assert_eq!(
        result,
        Err(DirectionalScheduleDocumentError::InvalidIdentity)
    );

    // document admission may pass the equivalent canonical plan after scrubbing rejection data
    assert!(case_output("terminal-undated-warming").is_ok());
    let repeated = plan("/clinton", "?date=2026-04-01&date=2026-04-02", "5", "14");
    assert_eq!(
        absent_document(&repeated, &terminal, &mate),
        Err(DirectionalScheduleDocumentError::InvalidIdentity)
    );
    let scrubbed = plan("/clinton", "", "5", "14");
    assert!(absent_document(&scrubbed, &terminal, &mate).is_ok());

    rejected.host = HostProfile::HowManyBoatsToday;
    let placement = rejected.ad_placement_binding.as_ref().unwrap();
    let result = produce_directional_schedule_document(
        DirectionalScheduleSourcesInput {
            ad: HomeSelectedAd {
                creative: None,
                placement_key: &placement.placement_key,
            },
            current: TodayScheduleData::NotFound,
            mate: &mate,
            next: TodayScheduleData::NotFound,
            notices: HomeNotices {
                announcements: &[],
                maintenance_enabled: false,
                maintenance_message: "",
            },
            observed_at_millis: RENDERED_AT_MILLIS,
            plan: &rejected,
            terminal: &terminal,
            wsf: TodayWsfStatus {
                core_ready: None,
                offline: false,
                warming: None,
            },
        },
        |_| Err(TodayDocumentError::SourceTimezoneUnavailable),
    );
    assert_eq!(
        result,
        Err(DirectionalScheduleDocumentError::InvalidIdentity)
    );
}
