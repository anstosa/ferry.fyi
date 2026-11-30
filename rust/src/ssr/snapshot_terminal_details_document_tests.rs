//! Exercise complete terminal-details documents and their exact TypeScript oracle.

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
mod protocol;
mod query_policy;
mod render_request;
mod route_match;
mod snapshot_camera_frames_projection;
mod snapshot_camera_frames_source;
mod snapshot_camera_route_sources;
mod snapshot_home;
mod snapshot_identity;
mod snapshot_json;
mod snapshot_scalars;
mod snapshot_terminal_details_document;
mod snapshot_terminal_projection;
mod supervisor;

use canonical_resolver::{CanonicalAdPlacementBinding, CanonicalAdRouteIdentity};
use document_admission::PublicDocumentPlan;
use document_cache::HostProfile;
use route_match::{ParsedPublicUrl, StaticTerminalResolver, match_public_ssr_route};
use snapshot_home::{HomeAnnouncement, HomeNotices, HomeSelectedAd};
use snapshot_json::AdCampaignCreative;
use snapshot_terminal_details_document::{
    TerminalDetailsDocumentError, TerminalDetailsDocumentInput, produce_terminal_details_document,
};
use snapshot_terminal_projection::{
    ProjectedTerminal, ProjectedTerminalLocation, TerminalIdentity,
};
use std::io::{self, BufRead};

const OBSERVED_MILLIS: i64 = 1_775_000_000_000;
const CLINTON: TerminalIdentity<'static> = TerminalIdentity {
    abbreviation: "CLI",
    id: "5",
    name: "Clinton",
};
const UNICODE_CLINTON: TerminalIdentity<'static> = TerminalIdentity {
    abbreviation: "CLI",
    id: "5",
    name: "Clinton “雪” & \u{2028} \\ \"dock\"",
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
const UNKNOWN: TerminalIdentity<'static> = TerminalIdentity {
    abbreviation: "UNK",
    id: "store_new_mate",
    name: "Store New Mate",
};
const CLINTON_MATES: &[TerminalIdentity<'static>] = &[MUKILTEO];
const MUKILTEO_MATES: &[TerminalIdentity<'static>] = &[CLINTON];
const SEATTLE_MATES: &[TerminalIdentity<'static>] = &[BAINBRIDGE, BREMERTON];
const BAINBRIDGE_MATES: &[TerminalIdentity<'static>] = &[SEATTLE];
const BREMERTON_MATES: &[TerminalIdentity<'static>] = &[SEATTLE];
const CLINTON_NEW_MATES: &[TerminalIdentity<'static>] = &[UNKNOWN, MUKILTEO];
const UNKNOWN_MATES: &[TerminalIdentity<'static>] = &[CLINTON];
const SELF_MATES: &[TerminalIdentity<'static>] = &[CLINTON];
const ANNOUNCEMENTS: &[HomeAnnouncement<'static>] = &[HomeAnnouncement {
    body: "Terminal notice 雪",
    id: "terminal-notice",
    title: "Dock",
}];

/// Construct one exact matched route and canonical terminal placement.
fn plan(path: &str, raw_search: &str, departure_id: &str, arrival_id: &str) -> PublicDocumentPlan {
    let matched = match_public_ssr_route(
        ParsedPublicUrl {
            hostname: "ferry.fyi",
            pathname: path,
            raw_search,
        },
        Some(StaticTerminalResolver),
    )
    .expect("terminal details route");
    PublicDocumentPlan {
        ad_placement_binding: Some(CanonicalAdPlacementBinding {
            placement_key: format!("terminal--{departure_id}--{arrival_id}"),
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

/// Construct one minimal complete held terminal projection.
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

/// Construct one already-selected creative bound to the terminal placement.
fn creative(placement_key: &str) -> AdCampaignCreative {
    AdCampaignCreative {
        advertiser_name: "Ferry FYI 雪".to_owned(),
        body: "Terminal planning".to_owned(),
        campaign_id: "terminal-document".to_owned(),
        headline: "Plan the dock".to_owned(),
        placement_key: placement_key.to_owned(),
        target_url: "https://ferry.fyi/about".to_owned(),
    }
}

/// Compose one document after every referenced value is already held.
fn compose(
    plan: &PublicDocumentPlan,
    terminal: &ProjectedTerminal<'_>,
    mate: &ProjectedTerminal<'_>,
    creative: Option<&AdCampaignCreative>,
    notices: HomeNotices<'_>,
) -> Result<Vec<u8>, TerminalDetailsDocumentError> {
    let placement = plan
        .ad_placement_binding
        .as_ref()
        .ok_or(TerminalDetailsDocumentError::InvalidAdBinding)?;
    produce_terminal_details_document(TerminalDetailsDocumentInput {
        ad: HomeSelectedAd {
            creative,
            placement_key: &placement.placement_key,
        },
        mate,
        notices,
        observed_at_millis: OBSERVED_MILLIS,
        plan,
        terminal,
    })
    .map(|document| document.json().to_vec())
}

/// Produce one of six exact terminal, first-mate, ad, and notice cases.
fn case_output(name: &str) -> Result<Vec<u8>, TerminalDetailsDocumentError> {
    let (terminal_identity, terminal_mates, mate_identity, mate_mates, slug) =
        if name.starts_with("seattle-") {
            (
                SEATTLE,
                SEATTLE_MATES,
                BAINBRIDGE,
                BAINBRIDGE_MATES,
                "seattle",
            )
        } else if name.starts_with("store-new-") {
            (
                CLINTON,
                CLINTON_NEW_MATES,
                UNKNOWN,
                UNKNOWN_MATES,
                "clinton",
            )
        } else if name.starts_with("self-") {
            (CLINTON, SELF_MATES, CLINTON, SELF_MATES, "clinton")
        } else if name.starts_with("unicode-") {
            (
                UNICODE_CLINTON,
                CLINTON_MATES,
                MUKILTEO,
                MUKILTEO_MATES,
                "clinton",
            )
        } else {
            (CLINTON, CLINTON_MATES, MUKILTEO, MUKILTEO_MATES, "clinton")
        };
    let terminal = projected_terminal(terminal_identity, terminal_mates);
    let mate = projected_terminal(mate_identity, mate_mates);
    let plan = plan(
        &format!("/{slug}/terminal"),
        "",
        terminal.identity.id,
        mate.identity.id,
    );
    let placement = plan
        .ad_placement_binding
        .as_ref()
        .expect("terminal placement");
    let selected_creative = name
        .ends_with("-creative")
        .then(|| creative(&placement.placement_key));
    let notices = if name.contains("value") {
        HomeNotices {
            announcements: ANNOUNCEMENTS,
            maintenance_enabled: true,
            maintenance_message: "Planned",
        }
    } else {
        HomeNotices {
            announcements: &[],
            maintenance_enabled: false,
            maintenance_message: "",
        }
    };
    compose(&plan, &terminal, &mate, selected_creative.as_ref(), notices)
}

/// Emit whole snapshots for the no-network actual TypeScript differential.
fn main() {
    // preserve checker case order exactly
    for line in io::stdin().lock().lines() {
        let name = line.expect("case line");
        println!(
            "{}",
            String::from_utf8(case_output(&name).expect("terminal details document"))
                .expect("utf-8")
        );
    }
}

/// Terminal SEO remains terminal-only and retains exact Unicode bytes.
#[test]
fn produces_exact_terminal_only_unicode_metadata() {
    let output = String::from_utf8(case_output("unicode-value-creative").unwrap()).unwrap();
    assert!(output.contains(
        r#""title":"Clinton “雪” &   \\ \"dock\" Ferry Terminal: Parking & Directions - Ferry FYI""#
    ));
    assert!(output.contains(
        r#""description":"Find Clinton “雪” &   \\ \"dock\" ferry terminal directions, parking, transit, accessibility and facilities, plus routes, fares and dated WSF arrival guidance.""#
    ));
    assert!(!output.contains("Mukilteo Ferry Terminal:"));
}

/// Sources preserve live insertion order and omit unrelated source families.
#[test]
fn inserts_only_route_ad_and_notices_in_live_order() {
    let output = String::from_utf8(case_output("clinton-value-creative").unwrap()).unwrap();
    let route = output.find(r#""sources":{"route":"#).expect("route");
    let ad = output.find(r#""ad":{"outcome":"#).expect("ad");
    let notices = output.find(r#""notices":{"outcome":"#).expect("notices");
    assert!(route < ad && ad < notices);
    assert!(!output.contains(r#""bulletins":{"outcome":"#));
    assert!(!output.contains(r#""account":"#));
    assert!(output.contains(r#""normalizedUrl":{"path":"/clinton/terminal","query":{}}"#));
}

/// Any nonempty mate list is allowed but its exact held first mate owns the route.
#[test]
fn accepts_multiple_mates_only_with_the_exact_held_first_mate() {
    assert!(case_output("seattle-first-empty").is_ok());
    let plan = plan("/seattle/terminal", "", "7", "4");
    let terminal = projected_terminal(SEATTLE, SEATTLE_MATES);
    let second = projected_terminal(BREMERTON, BREMERTON_MATES);
    assert_eq!(
        compose(
            &plan,
            &terminal,
            &second,
            None,
            HomeNotices {
                announcements: &[],
                maintenance_enabled: false,
                maintenance_message: "",
            },
        ),
        Err(TerminalDetailsDocumentError::InvalidIdentity)
    );
}

/// Missing mates fail while store-only and self first mates retain actual parity.
#[test]
fn rejects_empty_but_accepts_actual_first_mate_shapes() {
    let no_mates = projected_terminal(CLINTON, &[]);
    let mate = projected_terminal(MUKILTEO, MUKILTEO_MATES);
    let canonical_plan = plan("/clinton/terminal", "", "5", "14");
    let notices = HomeNotices {
        announcements: &[],
        maintenance_enabled: false,
        maintenance_message: "",
    };
    assert_eq!(
        compose(&canonical_plan, &no_mates, &mate, None, notices),
        Err(TerminalDetailsDocumentError::InvalidIdentity)
    );
    let store_new = String::from_utf8(
        case_output("store-new-first-empty-anonymous").expect("store-only first mate"),
    )
    .expect("utf-8");
    assert!(store_new.contains(r#""placementKey":"terminal--5--store_new_mate""#));
    assert!(store_new.contains(r#""mate":{"abbreviation":"UNK","id":"store_new_mate""#));
    let self_mate =
        String::from_utf8(case_output("self-first-empty-anonymous").expect("self first mate"))
            .expect("utf-8");
    assert!(self_mate.contains(r#""placementKey":"terminal--5--5""#));
}

/// Mate-details is redirect-only and can never produce a terminal document.
#[test]
fn rejects_the_explicit_mate_redirect_route() {
    let plan = plan("/seattle/bainbridge/terminal", "", "7", "3");
    let terminal = projected_terminal(SEATTLE, SEATTLE_MATES);
    let mate = projected_terminal(BAINBRIDGE, BAINBRIDGE_MATES);
    assert_eq!(
        compose(
            &plan,
            &terminal,
            &mate,
            None,
            HomeNotices {
                announcements: &[],
                maintenance_enabled: false,
                maintenance_message: "",
            },
        ),
        Err(TerminalDetailsDocumentError::InvalidIdentity)
    );
}

/// Ignored raw selectors normalize away while noncanonical host state fails closed.
#[test]
fn preserves_no_public_query_and_rejects_host_drift() {
    let terminal = projected_terminal(CLINTON, CLINTON_MATES);
    let mate = projected_terminal(MUKILTEO, MUKILTEO_MATES);
    let notices = HomeNotices {
        announcements: &[],
        maintenance_enabled: false,
        maintenance_message: "",
    };
    let query = plan("/clinton/terminal", "?date=2026-04-01", "5", "14");
    let output = String::from_utf8(compose(&query, &terminal, &mate, None, notices).unwrap())
        .expect("utf-8");
    assert!(output.contains(r#""normalizedUrl":{"path":"/clinton/terminal","query":{}}"#));
    let mut host = plan("/clinton/terminal", "", "5", "14");
    host.host = HostProfile::HowManyBoatsToday;
    assert_eq!(
        compose(&host, &terminal, &mate, None, notices),
        Err(TerminalDetailsDocumentError::InvalidIdentity)
    );
}

/// A detached placement or creative is rejected before source serialization.
#[test]
fn rejects_detached_ad_state() {
    let terminal = projected_terminal(CLINTON, CLINTON_MATES);
    let mate = projected_terminal(MUKILTEO, MUKILTEO_MATES);
    let notices = HomeNotices {
        announcements: &[],
        maintenance_enabled: false,
        maintenance_message: "",
    };
    let mut detached_plan = plan("/clinton/terminal", "", "5", "14");
    detached_plan
        .ad_placement_binding
        .as_mut()
        .expect("placement")
        .placement_key = "terminal--14--5".to_owned();
    assert_eq!(
        compose(&detached_plan, &terminal, &mate, None, notices),
        Err(TerminalDetailsDocumentError::InvalidAdBinding)
    );
    let plan = plan("/clinton/terminal", "", "5", "14");
    let wrong_creative = creative("terminal--14--5");
    assert_eq!(
        compose(&plan, &terminal, &mate, Some(&wrong_creative), notices,),
        Err(TerminalDetailsDocumentError::InvalidAdBinding)
    );
}

/// Malformed held terminal scalars fail the final structural validation.
#[test]
fn rejects_malformed_terminal_scalars() {
    let mut terminal = projected_terminal(CLINTON, CLINTON_MATES);
    terminal.popularity = f64::NAN;
    let mate = projected_terminal(MUKILTEO, MUKILTEO_MATES);
    let plan = plan("/clinton/terminal", "", "5", "14");
    assert!(matches!(
        compose(
            &plan,
            &terminal,
            &mate,
            None,
            HomeNotices {
                announcements: &[],
                maintenance_enabled: false,
                maintenance_message: "",
            },
        ),
        Err(TerminalDetailsDocumentError::InvalidSnapshot(_))
    ));
}

/// Validated bytes can move exactly once into the shared loaded custody seam.
#[test]
fn exposes_loaded_snapshot_custody() {
    let terminal = projected_terminal(CLINTON, CLINTON_MATES);
    let mate = projected_terminal(MUKILTEO, MUKILTEO_MATES);
    let plan = plan("/clinton/terminal", "", "5", "14");
    let placement = plan.ad_placement_binding.as_ref().expect("placement");
    let document = produce_terminal_details_document(TerminalDetailsDocumentInput {
        ad: HomeSelectedAd {
            creative: None,
            placement_key: &placement.placement_key,
        },
        mate: &mate,
        notices: HomeNotices {
            announcements: &[],
            maintenance_enabled: false,
            maintenance_message: "",
        },
        observed_at_millis: OBSERVED_MILLIS,
        plan: &plan,
        terminal: &terminal,
    })
    .unwrap();
    let loaded: document_render::LoadedPublicSnapshot = document.into_loaded_snapshot();
    drop(loaded);
}
