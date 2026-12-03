//! Exercise complete terminal-map and mate-map snapshots without live effects.

#![allow(dead_code)]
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
mod snapshot_home;
mod snapshot_identity;
mod snapshot_json;
mod snapshot_route_map_document;
mod snapshot_route_map_vessels;
mod snapshot_scalars;
mod snapshot_terminal_projection;
mod supervisor;

use document_admission::PublicDocumentPlan;
use document_cache::HostProfile;
use route_match::{ParsedPublicUrl, StaticTerminalResolver, match_public_ssr_route};
use snapshot_home::{HomeAnnouncement, HomeNotices};
use snapshot_route_map_document::{
    RouteMapDocumentError, RouteMapDocumentInput, produce_route_map_document,
};
use snapshot_route_map_vessels::{
    ProjectedRouteMapVesselsSource, RouteMapPoint, RouteMapSchedule, RouteMapVesselDirectoryEntry,
    RouteMapVesselInput, project_route_map_vessels,
};
use snapshot_terminal_projection::{
    ProjectedTerminal, ProjectedTerminalLocation, TerminalIdentity,
};
use std::io::{self, BufRead};

const OBSERVED_MILLIS: i64 = 1_775_000_000_000;
const CLINTON: TerminalIdentity<'static> = TerminalIdentity {
    abbreviation: "CLI",
    id: "5",
    name: "Clinton é \"α\"",
};
const MUKILTEO: TerminalIdentity<'static> = TerminalIdentity {
    abbreviation: "MUK",
    id: "14",
    name: "Mukilteo / 東京",
};
const SEATTLE: TerminalIdentity<'static> = TerminalIdentity {
    abbreviation: "SEA",
    id: "7",
    name: "Seattle «雪»",
};
const BAINBRIDGE: TerminalIdentity<'static> = TerminalIdentity {
    abbreviation: "BBG",
    id: "3",
    name: "Bainbridge &  ",
};
const BREMERTON: TerminalIdentity<'static> = TerminalIdentity {
    abbreviation: "BMT",
    id: "4",
    name: "Bremerton",
};
const UNKNOWN: TerminalIdentity<'static> = TerminalIdentity {
    abbreviation: "UNK",
    id: "unknown",
    name: "Unknown",
};
const CLINTON_MATES: &[TerminalIdentity<'static>] = &[MUKILTEO];
const MUKILTEO_MATES: &[TerminalIdentity<'static>] = &[CLINTON];
const SEATTLE_MATES: &[TerminalIdentity<'static>] = &[BAINBRIDGE, BREMERTON];
const BAINBRIDGE_MATES: &[TerminalIdentity<'static>] = &[SEATTLE];
const BREMERTON_MATES: &[TerminalIdentity<'static>] = &[SEATTLE];
const CLINTON_UNKNOWN_MATES: &[TerminalIdentity<'static>] = &[UNKNOWN];
const UNKNOWN_MATES: &[TerminalIdentity<'static>] = &[CLINTON];
const ANNOUNCEMENTS: &[HomeAnnouncement<'static>] = &[HomeAnnouncement {
    body: "Map notice 雪",
    id: "map-notice",
    title: "Locations",
}];

/// Construct one exact map plan with no ad binding.
fn plan(path: &str, raw_search: &str) -> PublicDocumentPlan {
    let matched = match_public_ssr_route(
        ParsedPublicUrl {
            hostname: "ferry.fyi",
            pathname: path,
            raw_search,
        },
        Some(StaticTerminalResolver),
    )
    .expect("map route");
    PublicDocumentPlan {
        ad_placement_binding: None,
        host: HostProfile::FerryFyi,
        matched,
    }
}

/// Construct one minimal complete terminal projection.
fn terminal(
    identity: TerminalIdentity<'static>,
    mates: &'static [TerminalIdentity<'static>],
) -> ProjectedTerminal<'static> {
    ProjectedTerminal {
        identity,
        bulletins: &[],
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

/// Construct one privacy-reduced live vessel record.
fn vessel<'a>(id: &'a str, name: &'a str) -> RouteMapVesselInput<'a> {
    RouteMapVesselInput {
        abbreviation: "TOK",
        heading: Some(0.0),
        id,
        in_maintenance: false,
        in_service: true,
        is_at_dock: Some(false),
        location: Some(RouteMapPoint {
            latitude: 47.602,
            longitude: -122.338,
        }),
        name,
        speed: 12.5,
    }
}

/// Produce one accepted source outcome from already-held schedule state.
fn vessel_source(status: &str) -> ProjectedRouteMapVesselsSource<'static> {
    match status {
        "value" => {
            static DIRECTORY: std::sync::LazyLock<[RouteMapVesselDirectoryEntry<'static>; 1]> =
                std::sync::LazyLock::new(|| {
                    [RouteMapVesselDirectoryEntry {
                        directory_key: "2",
                        vessel: vessel("v1", "M/V \"東京\""),
                    }]
                });
            project_route_map_vessels(
                RouteMapSchedule::Available {
                    assigned_vessel_ids: &["v1"],
                },
                OBSERVED_MILLIS,
                || Ok::<_, &str>(&*DIRECTORY),
            )
            .expect("value source")
        }
        "empty" => project_route_map_vessels(
            RouteMapSchedule::Available {
                assigned_vessel_ids: &[],
            },
            OBSERVED_MILLIS,
            || -> Result<&[RouteMapVesselDirectoryEntry<'_>], &str> { Err("must not read") },
        )
        .expect("empty source"),
        "not-found" => project_route_map_vessels(
            RouteMapSchedule::NotFound,
            OBSERVED_MILLIS,
            || -> Result<&[RouteMapVesselDirectoryEntry<'_>], &str> { Err("must not read") },
        )
        .expect("not-found source"),
        "warming" => project_route_map_vessels(
            RouteMapSchedule::Warming,
            OBSERVED_MILLIS,
            || -> Result<&[RouteMapVesselDirectoryEntry<'_>], &str> { Err("must not read") },
        )
        .expect("warming source"),
        _ => panic!("unknown vessel source"),
    }
}

/// Produce one of four exact route family and vessel-outcome combinations.
fn case_output(name: &str) -> Result<Vec<u8>, RouteMapDocumentError> {
    let (plan, terminal, mate, vessels, notices) = match name {
        "terminal-value" => (
            plan("/clinton/map", "?date=2026-04-01"),
            terminal(CLINTON, CLINTON_MATES),
            terminal(MUKILTEO, MUKILTEO_MATES),
            vessel_source("value"),
            HomeNotices {
                announcements: &[],
                maintenance_enabled: false,
                maintenance_message: "",
            },
        ),
        "terminal-empty" => (
            plan("/clinton/map", "?date=invalid"),
            terminal(CLINTON, CLINTON_MATES),
            terminal(MUKILTEO, MUKILTEO_MATES),
            vessel_source("empty"),
            HomeNotices {
                announcements: &[],
                maintenance_enabled: false,
                maintenance_message: "",
            },
        ),
        "mate-not-found" => (
            plan("/seattle/bainbridge/map", "?date=2026-04-01"),
            terminal(SEATTLE, SEATTLE_MATES),
            terminal(BAINBRIDGE, BAINBRIDGE_MATES),
            vessel_source("not-found"),
            HomeNotices {
                announcements: ANNOUNCEMENTS,
                maintenance_enabled: true,
                maintenance_message: "Planned",
            },
        ),
        "mate-warming" => (
            plan("/seattle/bainbridge/map", ""),
            terminal(SEATTLE, SEATTLE_MATES),
            terminal(BAINBRIDGE, BAINBRIDGE_MATES),
            vessel_source("warming"),
            HomeNotices {
                announcements: &[],
                maintenance_enabled: false,
                maintenance_message: "",
            },
        ),
        _ => panic!("unknown map document case"),
    };
    produce_route_map_document(RouteMapDocumentInput {
        mate: &mate,
        notices,
        observed_at_millis: OBSERVED_MILLIS,
        plan: &plan,
        terminal: &terminal,
        vessels: &vessels,
    })
    .map(|document| document.json().to_vec())
}

/// Both route families produce validated sources in manifest order.
#[test]
fn produces_terminal_and_mate_map_documents() {
    // exercise both route families and every selected vessel envelope class
    for name in [
        "terminal-value",
        "terminal-empty",
        "mate-not-found",
        "mate-warming",
    ] {
        let bytes = case_output(name).expect("map document");
        let json = String::from_utf8(bytes).expect("snapshot UTF-8");
        let route = json.find(r#""route":{"outcome"#).expect("route source");
        let vessels = json.find(r#""vessels":{"outcome"#).expect("vessel source");
        let notices = json.find(r#""notices":{"outcome"#).expect("notice source");
        assert!(route < vessels && vessels < notices);
        assert!(!json.contains(r#""ad":"#));
        assert!(json.contains(r#""query":{}"#));
    }
}

/// Unknown date query text does not become an accepted map query.
#[test]
fn ignores_unrecognized_map_query() {
    let bytes = case_output("terminal-value").expect("map document");
    let json = String::from_utf8(bytes).unwrap();
    assert!(!json.contains("2026-04-01"));
    assert!(json.contains(r#""canonicalPath":"/clinton/map""#));
    assert!(json.contains(r#""indexability":"indexable""#));
}

/// Source clocks and canonical route identity cannot detach from the document.
#[test]
fn rejects_detached_identity_and_clock() {
    let document_plan = plan("/clinton/map", "");
    let departure = terminal(CLINTON, CLINTON_MATES);
    let mate = terminal(MUKILTEO, MUKILTEO_MATES);
    let detached_vessels = project_route_map_vessels(
        RouteMapSchedule::NotFound,
        OBSERVED_MILLIS + 1,
        || -> Result<&[RouteMapVesselDirectoryEntry<'_>], &str> { Err("must not read") },
    )
    .unwrap();
    let result = produce_route_map_document(RouteMapDocumentInput {
        mate: &mate,
        notices: HomeNotices {
            announcements: &[],
            maintenance_enabled: false,
            maintenance_message: "",
        },
        observed_at_millis: OBSERVED_MILLIS,
        plan: &document_plan,
        terminal: &departure,
        vessels: &detached_vessels,
    });
    assert_eq!(result, Err(RouteMapDocumentError::InvalidIdentity));
    let wrong = plan("/clinton/cameras", "");
    let vessels = vessel_source("empty");
    let result = produce_route_map_document(RouteMapDocumentInput {
        mate: &mate,
        notices: HomeNotices {
            announcements: &[],
            maintenance_enabled: false,
            maintenance_message: "",
        },
        observed_at_millis: OBSERVED_MILLIS,
        plan: &wrong,
        terminal: &departure,
        vessels: &vessels,
    });
    assert_eq!(result, Err(RouteMapDocumentError::InvalidIdentity));
}

/// Canonical path slugs bind the exact catalog departure and selected mate IDs.
#[test]
fn rejects_forged_canonical_pairs() {
    let notices = HomeNotices {
        announcements: &[],
        maintenance_enabled: false,
        maintenance_message: "",
    };
    let vessels = vessel_source("empty");
    let terminal_plan = plan("/clinton/map", "");
    let wrong_departure = terminal(MUKILTEO, MUKILTEO_MATES);
    let wrong_implicit_mate = terminal(CLINTON, CLINTON_MATES);
    let result = produce_route_map_document(RouteMapDocumentInput {
        mate: &wrong_implicit_mate,
        notices,
        observed_at_millis: OBSERVED_MILLIS,
        plan: &terminal_plan,
        terminal: &wrong_departure,
        vessels: &vessels,
    });
    assert_eq!(result, Err(RouteMapDocumentError::InvalidIdentity));

    let unknown_departure = terminal(CLINTON, CLINTON_UNKNOWN_MATES);
    let unknown_mate = terminal(UNKNOWN, UNKNOWN_MATES);
    let result = produce_route_map_document(RouteMapDocumentInput {
        mate: &unknown_mate,
        notices,
        observed_at_millis: OBSERVED_MILLIS,
        plan: &terminal_plan,
        terminal: &unknown_departure,
        vessels: &vessels,
    });
    assert_eq!(result, Err(RouteMapDocumentError::InvalidIdentity));

    let mate_plan = plan("/seattle/bainbridge/map", "");
    let seattle = terminal(SEATTLE, SEATTLE_MATES);
    let wrong_explicit_mate = terminal(BREMERTON, BREMERTON_MATES);
    let result = produce_route_map_document(RouteMapDocumentInput {
        mate: &wrong_explicit_mate,
        notices,
        observed_at_millis: OBSERVED_MILLIS,
        plan: &mate_plan,
        terminal: &seattle,
        vessels: &vessels,
    });
    assert_eq!(result, Err(RouteMapDocumentError::InvalidIdentity));
}

/// The completed allocation transfers through the validated loader seam.
#[test]
fn exposes_validated_loaded_snapshot() {
    let document_plan = plan("/clinton/map", "");
    let departure = terminal(CLINTON, CLINTON_MATES);
    let mate = terminal(MUKILTEO, MUKILTEO_MATES);
    let vessels = vessel_source("empty");
    let document = produce_route_map_document(RouteMapDocumentInput {
        mate: &mate,
        notices: HomeNotices {
            announcements: &[],
            maintenance_enabled: false,
            maintenance_message: "",
        },
        observed_at_millis: OBSERVED_MILLIS,
        plan: &document_plan,
        terminal: &departure,
        vessels: &vessels,
    })
    .expect("validated map document");
    let _loaded = document.into_loaded_snapshot();
}

/// Serve closed case bytes to the exact Node differential checker.
fn main() {
    // preserve the case order selected by the Node input oracle
    for line in io::stdin().lock().lines() {
        let name = line.expect("case name");
        let bytes = case_output(&name).expect("map document case");
        println!(
            "{name}\t{}",
            String::from_utf8(bytes).expect("snapshot UTF-8")
        );
    }
}
