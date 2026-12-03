//! Exercise exact held source bytes for both directional schedule route families.

// the standalone root mounts every accepted pure writer used by the composition
#![allow(dead_code)]
// snapshot validation owns a private scalar module beside the public writer module
#![allow(clippy::duplicate_mod)]
#![forbid(unsafe_code)]

mod admission;
mod canonical_resolver;
// generated contract re-exports are public in the production crate root
#[allow(unused_imports)]
#[path = "../contract/source_graph.rs"]
mod contract;
mod document_admission;
mod document_cache;
mod pacific_projection;
mod protocol;
mod query_policy;
mod route_match;
mod snapshot_camera_frames_projection;
mod snapshot_camera_frames_source;
mod snapshot_camera_route_sources;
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
use snapshot_directional_schedule_sources::{
    DirectionalScheduleSourcesError, DirectionalScheduleSourcesInput,
    project_directional_schedule_sources,
};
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

const OBSERVED_MILLIS: i64 = 1_775_000_000_000;
const CLINTON: TerminalIdentity<'static> = TerminalIdentity {
    abbreviation: "CLI",
    id: "5",
    name: "Clinton",
};
const MUKILTEO: TerminalIdentity<'static> = TerminalIdentity {
    abbreviation: "MUK",
    id: "14",
    name: "Mukilteo",
};
const SEATTLE: TerminalIdentity<'static> = TerminalIdentity {
    abbreviation: "SEA",
    id: "7",
    name: "Seattle",
};
const BAINBRIDGE: TerminalIdentity<'static> = TerminalIdentity {
    abbreviation: "BBG",
    id: "3",
    name: "Bainbridge",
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
    body: "Schedule notice",
    id: "schedule-notice",
    title: "Sailings",
}];
const BULLETINS: &[TerminalBulletin<'static>] = &[
    TerminalBulletin {
        body_html: "<p>First</p>",
        body_text: "First",
        date: 1_774_000_000.5,
        level: BulletinLevel::Info,
        route_prefix: "Sea/Bi",
        terminal_id: "7",
        title: "First bulletin",
        url: None,
    },
    TerminalBulletin {
        body_html: "<p>Second</p>",
        body_text: "Second",
        date: 1_774_000_100.25,
        level: BulletinLevel::High,
        route_prefix: "Sea/Bi",
        terminal_id: "7",
        title: "Second bulletin",
        url: Some("https://ferry.fyi/alerts/second"),
    },
];

/// Construct one exact canonical schedule plan and directional ad binding.
fn plan(path: &str, departure_id: &str, arrival_id: &str) -> PublicDocumentPlan {
    let matched = match_public_ssr_route(
        ParsedPublicUrl {
            hostname: "ferry.fyi",
            pathname: path,
            raw_search: "?date=2026-04-01",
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

/// Construct one minimal complete canonical terminal projection.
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

/// Construct the exact privacy-safe creative already selected by the outer owner.
fn creative(placement_key: &str) -> AdCampaignCreative {
    AdCampaignCreative {
        advertiser_name: "Ferry FYI".to_owned(),
        body: "Plan your crossing".to_owned(),
        campaign_id: "schedule-fixture".to_owned(),
        headline: "Sail today".to_owned(),
        placement_key: placement_key.to_owned(),
        target_url: "https://ferry.fyi/about".to_owned(),
    }
}

/// Construct one available projected schedule with no slot noise.
fn available(
    date: &'static str,
    terminal_id: &'static str,
    mate_id: &'static str,
    source_updated_at: f64,
) -> TodayScheduleData<'static> {
    TodayScheduleData::Available(ProjectedScheduleResponse {
        schedule: ProjectedPublicSchedule {
            date,
            key: "fixture-key",
            mate_id,
            slots: Vec::new(),
            source_updated_at: Some(NullableNumber::Number(source_updated_at)),
            terminal_id,
            valid_range: None,
        },
        timestamp: 1_775_000_000.25,
    })
}

/// Closed composition cases shared by Rust tests and the actual Node oracle.
fn case_output(name: &str) -> Result<Vec<u8>, DirectionalScheduleSourcesError> {
    let (plan, terminal, mate, current, next, notices, wsf, selected_creative) = match name {
        "terminal-value" => {
            let plan = plan("/clinton", "5", "14");
            let terminal = projected_terminal(CLINTON, CLINTON_MATES, &[]);
            let mate = projected_terminal(MUKILTEO, MUKILTEO_MATES, &[]);
            (
                plan,
                terminal,
                mate,
                available("2026-04-01", "5", "14", 1_774_999_999.123),
                available("2026-04-02", "5", "14", 1_775_086_399.123),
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
            )
        }
        "mate-absent" => {
            let plan = plan("/seattle/bainbridge", "7", "3");
            let terminal = projected_terminal(SEATTLE, SEATTLE_MATES, &[]);
            let mate = projected_terminal(BAINBRIDGE, BAINBRIDGE_MATES, &[]);
            (
                plan,
                terminal,
                mate,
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
            )
        }
        "mate-warming-bulletins" => {
            let plan = plan("/seattle/bainbridge", "7", "3");
            let terminal = projected_terminal(SEATTLE, SEATTLE_MATES, BULLETINS);
            let mate = projected_terminal(BAINBRIDGE, BAINBRIDGE_MATES, &[]);
            (
                plan,
                terminal,
                mate,
                TodayScheduleData::Warming,
                TodayScheduleData::NotFound,
                HomeNotices {
                    announcements: &[],
                    maintenance_enabled: false,
                    maintenance_message: "",
                },
                TodayWsfStatus {
                    core_ready: Some(false),
                    offline: false,
                    warming: Some(true),
                },
                true,
            )
        }
        "freshness-outer-edge" => {
            let plan = plan("/clinton", "5", "14");
            let terminal = projected_terminal(CLINTON, CLINTON_MATES, &[]);
            let mate = projected_terminal(MUKILTEO, MUKILTEO_MATES, &[]);
            (
                plan,
                terminal,
                mate,
                available("2026-04-01", "5", "14", -8_640_000_000_000.0),
                available("2026-04-02", "5", "14", 8_640_000_000_000.0),
                HomeNotices {
                    announcements: &[],
                    maintenance_enabled: false,
                    maintenance_message: "",
                },
                TodayWsfStatus {
                    core_ready: None,
                    offline: false,
                    warming: None,
                },
                false,
            )
        }
        _ => panic!("unknown closed directional schedule case"),
    };
    let placement_key = plan
        .ad_placement_binding
        .as_ref()
        .expect("schedule placement")
        .placement_key
        .clone();
    let creative = selected_creative.then(|| creative(&placement_key));
    project_directional_schedule_sources(
        DirectionalScheduleSourcesInput {
            ad: HomeSelectedAd {
                creative: creative.as_ref(),
                placement_key: &placement_key,
            },
            current,
            mate: &mate,
            next,
            notices,
            observed_at_millis: OBSERVED_MILLIS,
            plan: &plan,
            terminal: &terminal,
            wsf,
        },
        |millis| {
            // pin installed Los Angeles offsets only at the two Date limits
            match millis {
                -8_640_000_000_000_000 => Ok(-472),
                8_640_000_000_000_000 => Ok(-420),
                _ => Err(TodayDocumentError::InvalidSourceTimezone),
            }
        },
    )
    .map(|sources| sources.into_json())
}

/// Emit source objects for the no-network actual TypeScript differential.
fn main() {
    let stdin = io::stdin();
    // preserve the checker case order exactly
    for line in stdin.lock().lines() {
        let name = line.expect("case line");
        println!(
            "{}",
            String::from_utf8(case_output(&name).expect("schedule sources")).unwrap()
        );
    }
}

/// Exercise value, absence, warming, ad, WSF, bulletin and notice branches.
#[test]
fn emits_every_directional_schedule_source_in_order() {
    let value = String::from_utf8(case_output("terminal-value").unwrap()).unwrap();
    let fields = [
        r#""route":"#,
        r#"},"ad":{"outcome":"#,
        r#"},"schedule":{"outcome":"#,
        r#"},"nextSchedule":{"outcome":"#,
        r#"},"wsf":{"outcome":"#,
        r#"},"bulletins":{"outcome":"#,
        r#"},"notices":{"outcome":"#,
    ];
    // every source must appear exactly once in insertion order
    for pair in fields.windows(2) {
        assert!(value.find(pair[0]) < value.find(pair[1]));
    }
    assert!(value.contains(r#""sourceUpdatedAt":"2026-03-31T23:33:19.123Z""#));
    assert!(value.contains(r#""creative":{"advertiserName":"Ferry FYI""#));
    assert!(value.contains(r#""coreReady":true,"offline":false,"warming":false"#));

    let absent = String::from_utf8(case_output("mate-absent").unwrap()).unwrap();
    assert!(absent.contains(r#""reason":"source-unavailable""#));
    assert!(absent.contains(r#""reason":"refreshing""#));
    assert!(absent.contains(r#""creative":null"#));

    let warming = String::from_utf8(case_output("mate-warming-bulletins").unwrap()).unwrap();
    assert!(warming.contains(r#""reason":"warming""#));
    assert!(warming.find("First bulletin") < warming.find("Second bulletin"));
}

/// Numeric freshness preserves normal milliseconds and exact local-zone edge behavior.
#[test]
fn preserves_schedule_freshness_edge_semantics() {
    let edge = String::from_utf8(case_output("freshness-outer-edge").unwrap()).unwrap();
    assert!(edge.contains(
        r#""schedule":{"date":"2026-04-01","key":"fixture-key","mateId":"14","slots":[],"terminalId":"5","validRange":null,"sourceUpdatedAt":-8640000000000}"#
    ));
    assert!(edge.contains(r#""schedule":{"outcome":"value","observedAt":"2026-03-31T23:33:20.000Z","sourceUpdatedAt":null"#));
    assert!(edge.contains(r#""nextSchedule":{"outcome":"value","observedAt":"2026-03-31T23:33:20.000Z","sourceUpdatedAt":"+275760-09-13T00:00:00.000Z""#));
}

/// Direction, route family and effective ad detachments fail closed.
#[test]
fn rejects_detached_route_direction_and_ad() {
    let plan = plan("/clinton", "5", "14");
    let terminal = projected_terminal(CLINTON, CLINTON_MATES, &[]);
    let mate = projected_terminal(MUKILTEO, MUKILTEO_MATES, &[]);
    let result = project_directional_schedule_sources(
        DirectionalScheduleSourcesInput {
            ad: HomeSelectedAd {
                creative: None,
                placement_key: "schedule--different--14",
            },
            current: available("2026-04-01", "different", "14", 1.0),
            mate: &mate,
            next: TodayScheduleData::NotFound,
            notices: HomeNotices {
                announcements: &[],
                maintenance_enabled: false,
                maintenance_message: "",
            },
            observed_at_millis: OBSERVED_MILLIS,
            plan: &plan,
            terminal: &terminal,
            wsf: TodayWsfStatus {
                core_ready: None,
                offline: false,
                warming: None,
            },
        },
        |_| Ok(0),
    );
    assert_eq!(
        result,
        Err(DirectionalScheduleSourcesError::InvalidIdentity)
    );
}

/// Invalid local-zone evidence remains typed and never substitutes UTC.
#[test]
fn rejects_unreviewed_source_timezone() {
    let plan = plan("/clinton", "5", "14");
    let terminal = projected_terminal(CLINTON, CLINTON_MATES, &[]);
    let mate = projected_terminal(MUKILTEO, MUKILTEO_MATES, &[]);
    let placement = plan.ad_placement_binding.as_ref().unwrap();
    let result = project_directional_schedule_sources(
        DirectionalScheduleSourcesInput {
            ad: HomeSelectedAd {
                creative: None,
                placement_key: &placement.placement_key,
            },
            current: available("2026-04-01", "5", "14", 8_640_000_000_000.0),
            mate: &mate,
            next: TodayScheduleData::NotFound,
            notices: HomeNotices {
                announcements: &[],
                maintenance_enabled: false,
                maintenance_message: "",
            },
            observed_at_millis: OBSERVED_MILLIS,
            plan: &plan,
            terminal: &terminal,
            wsf: TodayWsfStatus {
                core_ready: None,
                offline: false,
                warming: None,
            },
        },
        |_| Ok(1_441),
    );
    assert_eq!(
        result,
        Err(DirectionalScheduleSourcesError::InvalidSchedule(
            TodayDocumentError::InvalidSourceTimezone
        ))
    );
}
