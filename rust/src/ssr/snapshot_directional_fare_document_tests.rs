//! Exercise complete directional fare snapshots and their closed byte oracle.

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
mod snapshot_directional_fare_document;
mod snapshot_directional_fare_source;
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
use contract::{
    FareCatalog, FareCatalogKind, FareDefaultRate, FareDefaultRateComparison, FareDefaultRateState,
    FareDefaultRates, FareFreshness, FareLineItem, FareNoFare, FareNoFareKind, FareTripRequest,
};
use document_admission::PublicDocumentPlan;
use document_cache::HostProfile;
use route_match::{ParsedPublicUrl, StaticTerminalResolver, match_public_ssr_route};
use snapshot_directional_fare_document::{
    DirectionalFareDocumentError, DirectionalFareDocumentInput, produce_directional_fare_document,
};
#[cfg(test)]
use snapshot_directional_fare_source::DirectionalFareSourceError;
use snapshot_directional_fare_source::{DirectionalFareUnavailableReason, HeldDirectionalFare};
use snapshot_home::{HomeAnnouncement, HomeNotices, HomeSelectedAd};
use snapshot_json::AdCampaignCreative;
use snapshot_terminal_projection::{
    ProjectedTerminal, ProjectedTerminalLocation, TerminalIdentity,
};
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
    body: "Fare notice 雪",
    id: "fare-notice",
    title: "Prices",
}];

/// Construct one exact normalized fare plan and effective directional ad binding.
fn plan(path: &str, raw_search: &str, departure_id: &str, arrival_id: &str) -> PublicDocumentPlan {
    let matched = match_public_ssr_route(
        ParsedPublicUrl {
            hostname: "ferry.fyi",
            pathname: path,
            raw_search,
        },
        Some(StaticTerminalResolver),
    )
    .expect("fare route");
    PublicDocumentPlan {
        ad_placement_binding: Some(CanonicalAdPlacementBinding {
            placement_key: format!("fare--{departure_id}--{arrival_id}"),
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

/// Construct one already-selected anonymous fare creative.
fn creative(placement_key: &str) -> AdCampaignCreative {
    AdCampaignCreative {
        advertiser_name: "Ferry FYI".to_owned(),
        body: "Plan your crossing".to_owned(),
        campaign_id: "fare-document".to_owned(),
        headline: "Estimate fares".to_owned(),
        placement_key: placement_key.to_owned(),
        target_url: "https://ferry.fyi/about".to_owned(),
    }
}

/// Construct one complete source-shaped freshness record.
fn freshness(fetched_at: f64) -> FareFreshness {
    FareFreshness {
        fetched_at,
        source_cache_flush_date: Some("flush-\u{2028}-one".to_owned()),
        valid_from: "2026-01-01".to_owned(),
        valid_through: "2026-12-31".to_owned(),
        policy_version: "policy-\u{2603}".to_owned(),
    }
}

/// Construct one fare catalog retaining provider signs, fractions, and strings.
fn catalog(request: FareTripRequest) -> FareCatalog {
    FareCatalog {
        collection_description: Some("Adults \"all\" \\ docks\n\u{96ea}".to_owned()),
        fares: vec![FareLineItem {
            amount: -12.75,
            category: "walk-on\u{0000}rider".to_owned(),
            direction_independent: false,
            id: -0.5,
            label: "Adult \u{1f6f3}".to_owned(),
        }],
        freshness: freshness(1_775_000_000.125),
        kind: FareCatalogKind::Catalog,
        request,
    }
}

/// Construct one authoritative no-fare record with nullable public strings.
fn no_fare(request: FareTripRequest) -> FareNoFare {
    FareNoFare {
        freshness: freshness(1_775_000_003.0),
        kind: FareNoFareKind::NoFare,
        message: None,
        request,
        source_url: Some("https://example.test/fare?x=1&y=\u{96ea}".to_owned()),
    }
}

/// Construct optional default enrichment with independent directions.
fn default_rates() -> FareDefaultRates {
    FareDefaultRates {
        passenger: FareDefaultRateComparison {
            one_way: Some(FareDefaultRate {
                amount: 9.25,
                freshness: freshness(1_775_000_000.125),
                state: FareDefaultRateState::Current,
            }),
            round_trip: None,
        },
        standard_vehicle: FareDefaultRateComparison {
            one_way: Some(FareDefaultRate {
                amount: 0.0,
                freshness: freshness(1_775_000_001.0),
                state: FareDefaultRateState::NoFare,
            }),
            round_trip: None,
        },
    }
}

/// Build the held request echoed by the settled service policy.
fn fare_request(departure_id: &str, arrival_id: &str, trip_date: &str) -> FareTripRequest {
    FareTripRequest {
        arriving_terminal_id: arrival_id.to_owned(),
        departing_terminal_id: departure_id.to_owned(),
        round_trip: true,
        trip_date: trip_date.to_owned(),
    }
}

/// Compose one document after every referenced value is already held.
fn compose(
    plan: &PublicDocumentPlan,
    terminal: &ProjectedTerminal<'_>,
    mate: &ProjectedTerminal<'_>,
    creative: Option<&AdCampaignCreative>,
    fare: HeldDirectionalFare<'_>,
    notices: HomeNotices<'_>,
) -> Result<Vec<u8>, DirectionalFareDocumentError> {
    let placement = plan.ad_placement_binding.as_ref().expect("fare placement");
    produce_directional_fare_document(
        DirectionalFareDocumentInput {
            ad: HomeSelectedAd {
                creative,
                placement_key: &placement.placement_key,
            },
            fare,
            mate,
            notices,
            observed_at_millis: RENDERED_AT_MILLIS,
            plan,
            terminal,
        },
        |_| Ok(-420),
    )
    .map(|document| document.json().to_vec())
}

/// Produce one of eight exact direction, query, fare, ad, and notice cases.
fn case_output(name: &str) -> Result<Vec<u8>, DirectionalFareDocumentError> {
    let mate_route = name.starts_with("mate-");
    let (path, departure_id, arrival_id, terminal, mate) = if mate_route {
        (
            "/seattle/bainbridge/fare",
            "7",
            "3",
            projected_terminal(SEATTLE, SEATTLE_MATES),
            projected_terminal(BAINBRIDGE, BAINBRIDGE_MATES),
        )
    } else {
        (
            "/clinton/fare",
            "5",
            "14",
            projected_terminal(CLINTON, CLINTON_MATES),
            projected_terminal(MUKILTEO, MUKILTEO_MATES),
        )
    };
    let dated = name.contains("-dated-");
    let raw_search = if dated {
        "?date=2026-04-01&fareMode=vehicle&fareAdults=02"
    } else if name.contains("-selectors") {
        "?fareMode=vehicle&fareAdults=02&fareLength=040"
    } else {
        ""
    };
    let trip_date = if dated { "2026-04-01" } else { "2026-03-31" };
    let plan = plan(path, raw_search, departure_id, arrival_id);
    let placement_key = plan
        .ad_placement_binding
        .as_ref()
        .expect("fare placement")
        .placement_key
        .clone();
    let selected_creative = matches!(name, "terminal-dated-catalog" | "mate-undated-policy")
        .then(|| creative(&placement_key));
    let notices = if name == "terminal-dated-catalog" {
        HomeNotices {
            announcements: ANNOUNCEMENTS,
            maintenance_enabled: true,
            maintenance_message: "Planned",
        }
    } else if name == "mate-undated-catalog-selectors" {
        HomeNotices {
            announcements: ANNOUNCEMENTS,
            maintenance_enabled: false,
            maintenance_message: "",
        }
    } else {
        HomeNotices {
            announcements: &[],
            maintenance_enabled: false,
            maintenance_message: "",
        }
    };
    let request = fare_request(departure_id, arrival_id, trip_date);
    // each branch retains local generated contracts until composition completes
    if name.ends_with("-policy") {
        return compose(
            &plan,
            &terminal,
            &mate,
            selected_creative.as_ref(),
            HeldDirectionalFare::Unavailable(DirectionalFareUnavailableReason::Policy),
            notices,
        );
    }
    if name.ends_with("-no-fare") {
        let no_fare = no_fare(request);
        let rates = name.starts_with("terminal-").then(default_rates);
        return compose(
            &plan,
            &terminal,
            &mate,
            selected_creative.as_ref(),
            HeldDirectionalFare::NoFare {
                default_rates: rates.as_ref(),
                no_fare: &no_fare,
            },
            notices,
        );
    }
    let catalog = catalog(request);
    let rates = matches!(
        name,
        "terminal-dated-catalog" | "mate-undated-catalog-selectors"
    )
    .then(default_rates);
    compose(
        &plan,
        &terminal,
        &mate,
        selected_creative.as_ref(),
        HeldDirectionalFare::Catalog {
            catalog: &catalog,
            default_rates: rates.as_ref(),
        },
        notices,
    )
}

/// Emit whole snapshots for the no-network actual TypeScript differential.
fn main() {
    // preserve checker case order exactly
    for line in io::stdin().lock().lines() {
        let name = line.expect("case line");
        println!(
            "{}",
            String::from_utf8(case_output(&name).expect("fare document")).expect("utf-8")
        );
    }
}

#[test]
fn produces_exact_unicode_fare_metadata_and_query_policy() {
    let dated = String::from_utf8(case_output("terminal-dated-catalog").unwrap()).unwrap();
    assert!(dated.starts_with(
        r#"{"canonicalHost":"ferry.fyi","canonicalPath":"/clinton/fare","hostProfile":"ferry.fyi","indexability":"noindex""#
    ));
    assert!(dated.contains(
        r#""description":"Browse official Washington State Ferries fare options and build a trip estimate for the Clinton “雪” to Mukilteo & 東京 route, travel date, and rider mix.""#
    ));
    assert!(dated.contains(r#""title":"Clinton “雪” to Mukilteo & 東京 Ferry Fares - Ferry FYI""#));
    assert!(
        dated.contains(r#""normalizedUrl":{"path":"/clinton/fare","query":{"date":"2026-04-01"}}"#)
    );
    let selectors =
        String::from_utf8(case_output("mate-undated-catalog-selectors").unwrap()).unwrap();
    assert!(selectors.contains(r#""indexability":"indexable""#));
    assert!(selectors.contains(r#""query":{}"#));
}

#[test]
fn inserts_sources_in_live_loader_order_with_one_clock() {
    let json = String::from_utf8(case_output("terminal-dated-catalog").unwrap()).unwrap();
    let route = json.find(r#""sources":{"route""#).expect("route");
    let ad = json.find(r#""ad":{"outcome""#).expect("ad");
    let fares = json.find(r#""fares":{"outcome""#).expect("fares");
    let notices = json.find(r#""notices":{"outcome""#).expect("notices");
    assert!(route < ad && ad < fares && fares < notices);
    assert!(json.contains(r#""renderedAt":"2026-03-31T23:33:20.000Z""#));
    assert_eq!(json.matches("2026-03-31T23:33:20.000Z").count(), 5);
}

#[test]
fn retains_both_route_families_and_all_stable_fare_states() {
    let terminal = String::from_utf8(case_output("terminal-dated-no-fare").unwrap()).unwrap();
    assert!(
        terminal.contains(r#""routeId":"terminal-fares","routeParams":{"terminalSlug":"clinton"}"#)
    );
    assert!(terminal.contains(r#""state":"no-fare""#));
    let mate = String::from_utf8(case_output("mate-undated-policy").unwrap()).unwrap();
    assert!(mate.contains(
        r#""routeId":"mate-fares","routeParams":{"terminalSlug":"seattle","mateSlug":"bainbridge"}"#
    ));
    assert!(mate.contains(r#""reason":"not-published""#));
}

#[test]
fn exposes_loaded_snapshot_custody_seam() {
    let plan = plan("/clinton/fare", "", "5", "14");
    let terminal = projected_terminal(CLINTON, CLINTON_MATES);
    let mate = projected_terminal(MUKILTEO, MUKILTEO_MATES);
    let placement = plan.ad_placement_binding.as_ref().expect("placement");
    let document = produce_directional_fare_document(
        DirectionalFareDocumentInput {
            ad: HomeSelectedAd {
                creative: None,
                placement_key: &placement.placement_key,
            },
            fare: HeldDirectionalFare::Unavailable(DirectionalFareUnavailableReason::Policy),
            mate: &mate,
            notices: HomeNotices {
                announcements: &[],
                maintenance_enabled: false,
                maintenance_message: "",
            },
            observed_at_millis: RENDERED_AT_MILLIS,
            plan: &plan,
            terminal: &terminal,
        },
        |_| Ok(-420),
    )
    .unwrap();
    let loaded: document_render::LoadedPublicSnapshot = document.into_loaded_snapshot();
    drop(loaded);
}

#[test]
fn rejects_invalid_query_bookkeeping_and_detached_identity() {
    let terminal = projected_terminal(CLINTON, CLINTON_MATES);
    let mate = projected_terminal(MUKILTEO, MUKILTEO_MATES);
    let invalid = plan("/clinton/fare", "?date=1900-02-29", "5", "14");
    assert_eq!(
        compose(
            &invalid,
            &terminal,
            &mate,
            None,
            HeldDirectionalFare::Unavailable(DirectionalFareUnavailableReason::Policy),
            HomeNotices {
                announcements: &[],
                maintenance_enabled: false,
                maintenance_message: "",
            },
        ),
        Err(DirectionalFareDocumentError::InvalidIdentity)
    );
    let repeated = plan(
        "/clinton/fare",
        "?date=2026-04-01&date=2026-04-02",
        "5",
        "14",
    );
    assert_eq!(
        compose(
            &repeated,
            &terminal,
            &mate,
            None,
            HeldDirectionalFare::Unavailable(DirectionalFareUnavailableReason::Policy),
            HomeNotices {
                announcements: &[],
                maintenance_enabled: false,
                maintenance_message: "",
            },
        ),
        Err(DirectionalFareDocumentError::InvalidIdentity)
    );
    let mut wrong_host = plan("/clinton/fare", "", "5", "14");
    wrong_host.host = HostProfile::HowManyBoatsToday;
    assert_eq!(
        compose(
            &wrong_host,
            &terminal,
            &mate,
            None,
            HeldDirectionalFare::Unavailable(DirectionalFareUnavailableReason::Policy),
            HomeNotices {
                announcements: &[],
                maintenance_enabled: false,
                maintenance_message: "",
            },
        ),
        Err(DirectionalFareDocumentError::InvalidIdentity)
    );
}

#[test]
fn rejects_detached_ad_and_retryable_fare_outcomes() {
    let mut detached_plan = plan("/clinton/fare", "", "5", "14");
    let terminal = projected_terminal(CLINTON, CLINTON_MATES);
    let mate = projected_terminal(MUKILTEO, MUKILTEO_MATES);
    detached_plan
        .ad_placement_binding
        .as_mut()
        .expect("placement")
        .placement_key = "fare--14--5".to_owned();
    assert_eq!(
        compose(
            &detached_plan,
            &terminal,
            &mate,
            None,
            HeldDirectionalFare::Unavailable(DirectionalFareUnavailableReason::Policy),
            HomeNotices {
                announcements: &[],
                maintenance_enabled: false,
                maintenance_message: "",
            },
        ),
        Err(DirectionalFareDocumentError::InvalidAdBinding)
    );
    let plan = plan("/clinton/fare", "", "5", "14");
    assert_eq!(
        compose(
            &plan,
            &terminal,
            &mate,
            None,
            HeldDirectionalFare::Unavailable(DirectionalFareUnavailableReason::UpstreamUnavailable),
            HomeNotices {
                announcements: &[],
                maintenance_enabled: false,
                maintenance_message: "",
            },
        ),
        Err(DirectionalFareDocumentError::Fare(
            DirectionalFareSourceError::OperationalUnavailable
        ))
    );
}

#[test]
fn binds_primary_pair_and_only_an_explicit_date() {
    let terminal = projected_terminal(CLINTON, CLINTON_MATES);
    let mate = projected_terminal(MUKILTEO, MUKILTEO_MATES);
    let dated = plan("/clinton/fare", "?date=2026-04-01", "5", "14");
    let forged_pair = catalog(fare_request("14", "5", "2026-04-01"));
    assert_eq!(
        compose(
            &dated,
            &terminal,
            &mate,
            None,
            HeldDirectionalFare::Catalog {
                catalog: &forged_pair,
                default_rates: None,
            },
            HomeNotices {
                announcements: &[],
                maintenance_enabled: false,
                maintenance_message: "",
            },
        ),
        Err(DirectionalFareDocumentError::InvalidIdentity)
    );
    let leading_zero_pair = catalog(fare_request("05", "14", "2026-04-01"));
    assert_eq!(
        compose(
            &dated,
            &terminal,
            &mate,
            None,
            HeldDirectionalFare::Catalog {
                catalog: &leading_zero_pair,
                default_rates: None,
            },
            HomeNotices {
                announcements: &[],
                maintenance_enabled: false,
                maintenance_message: "",
            },
        ),
        Err(DirectionalFareDocumentError::InvalidIdentity)
    );
    let forged_date = catalog(fare_request("5", "14", "2026-04-02"));
    assert_eq!(
        compose(
            &dated,
            &terminal,
            &mate,
            None,
            HeldDirectionalFare::Catalog {
                catalog: &forged_date,
                default_rates: None,
            },
            HomeNotices {
                announcements: &[],
                maintenance_enabled: false,
                maintenance_message: "",
            },
        ),
        Err(DirectionalFareDocumentError::InvalidIdentity)
    );
    let forged_no_fare_date = no_fare(fare_request("5", "14", "2026-04-02"));
    assert_eq!(
        compose(
            &dated,
            &terminal,
            &mate,
            None,
            HeldDirectionalFare::NoFare {
                default_rates: None,
                no_fare: &forged_no_fare_date,
            },
            HomeNotices {
                announcements: &[],
                maintenance_enabled: false,
                maintenance_message: "",
            },
        ),
        Err(DirectionalFareDocumentError::InvalidIdentity)
    );
    let undated = plan("/clinton/fare", "", "5", "14");
    let default_date = catalog(fare_request("5", "14", "2030-12-31"));
    let json = String::from_utf8(
        compose(
            &undated,
            &terminal,
            &mate,
            None,
            HeldDirectionalFare::Catalog {
                catalog: &default_date,
                default_rates: None,
            },
            HomeNotices {
                announcements: &[],
                maintenance_enabled: false,
                maintenance_message: "",
            },
        )
        .unwrap(),
    )
    .unwrap();
    assert!(json.contains(r#""tripDate":"2030-12-31""#));
    assert!(json.contains(r#""roundTrip":true"#));
}
