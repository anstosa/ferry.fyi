//! Exercise complete directional alerts and subscribe documents without live effects.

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
mod snapshot_directional_alert_documents;
mod snapshot_home;
mod snapshot_identity;
mod snapshot_json;
mod snapshot_scalars;
mod snapshot_terminal_projection;
mod supervisor;

#[cfg(test)]
use canonical_resolver::{CanonicalAdPlacementBinding, CanonicalAdRouteIdentity};
use document_admission::PublicDocumentPlan;
use document_cache::HostProfile;
use route_match::{ParsedPublicUrl, StaticTerminalResolver, match_public_ssr_route};
use snapshot_directional_alert_documents::{
    DirectionalAlertDocumentError, DirectionalAlertDocumentInput,
    produce_directional_alert_document,
};
use snapshot_home::{HomeAnnouncement, HomeNotices};
use snapshot_terminal_projection::{
    BulletinLevel, ProjectedTerminal, ProjectedTerminalLocation, TerminalBulletin, TerminalIdentity,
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
    name: "Bainbridge & \u{2028}",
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
const SEATTLE_MATES: &[TerminalIdentity<'static>] = &[BREMERTON, BAINBRIDGE];
const BAINBRIDGE_MATES: &[TerminalIdentity<'static>] = &[SEATTLE];
const BREMERTON_MATES: &[TerminalIdentity<'static>] = &[SEATTLE];
const UNKNOWN_MATES: &[TerminalIdentity<'static>] = &[UNKNOWN];
const BULLETINS: &[TerminalBulletin<'static>] = &[TerminalBulletin {
    body_html: "<p>Service 雪</p>",
    body_text: "Service 雪",
    date: 1_775_000_001.0,
    level: BulletinLevel::Info,
    route_prefix: "CLI-MUK",
    terminal_id: "5",
    title: "Sailing \"notice\"",
    url: Some("https://ferry.fyi/clinton/alerts"),
}];
const BAD_BULLETINS: &[TerminalBulletin<'static>] = &[TerminalBulletin {
    body_html: "bad",
    body_text: "bad",
    date: f64::NAN,
    level: BulletinLevel::High,
    route_prefix: "CLI-MUK",
    terminal_id: "5",
    title: "bad",
    url: None,
}];
const ANNOUNCEMENTS: &[HomeAnnouncement<'static>] = &[HomeAnnouncement {
    body: "Alert notice 雪",
    id: "alert-notice",
    title: "Service",
}];

/// Construct one exact normalized plan with no authorized ad or query.
fn plan(path: &str, raw_search: &str) -> PublicDocumentPlan {
    let matched = match_public_ssr_route(
        ParsedPublicUrl {
            hostname: "ferry.fyi",
            pathname: path,
            raw_search,
        },
        Some(StaticTerminalResolver),
    )
    .expect("directional alert route");
    PublicDocumentPlan {
        ad_placement_binding: None,
        host: HostProfile::FerryFyi,
        matched,
    }
}

/// Construct one minimal complete held terminal projection.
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

/// Compose one document after every terminal and notice value is already held.
fn compose(
    plan: &PublicDocumentPlan,
    terminal: &ProjectedTerminal<'_>,
    mate: &ProjectedTerminal<'_>,
    notices: HomeNotices<'_>,
) -> Result<Vec<u8>, DirectionalAlertDocumentError> {
    produce_directional_alert_document(DirectionalAlertDocumentInput {
        mate,
        notices,
        observed_at_millis: OBSERVED_MILLIS,
        plan,
        terminal,
    })
    .map(|document| document.json().to_vec())
}

/// Produce one of four exact route-family and source-shape cases.
fn case_output(name: &str) -> Result<Vec<u8>, DirectionalAlertDocumentError> {
    let (plan, terminal, mate, notices) = match name {
        "terminal-alerts-value" => (
            plan("/clinton/alerts", "?date=2026-04-01"),
            projected_terminal(CLINTON, CLINTON_MATES, BULLETINS),
            projected_terminal(MUKILTEO, MUKILTEO_MATES, &[]),
            HomeNotices {
                announcements: ANNOUNCEMENTS,
                maintenance_enabled: true,
                maintenance_message: "Planned",
            },
        ),
        "mate-alerts-empty" => (
            plan("/seattle/bainbridge/alerts", "?date=invalid"),
            projected_terminal(SEATTLE, SEATTLE_MATES, &[]),
            projected_terminal(BAINBRIDGE, BAINBRIDGE_MATES, &[]),
            HomeNotices {
                announcements: &[],
                maintenance_enabled: false,
                maintenance_message: "",
            },
        ),
        "terminal-subscribe" => (
            plan("/clinton/subscribe", "?date=2026-04-01"),
            projected_terminal(CLINTON, CLINTON_MATES, &[]),
            projected_terminal(MUKILTEO, MUKILTEO_MATES, &[]),
            HomeNotices {
                announcements: &[],
                maintenance_enabled: false,
                maintenance_message: "",
            },
        ),
        "mate-subscribe" => (
            plan("/seattle/bainbridge/subscribe", "?date=invalid"),
            projected_terminal(SEATTLE, SEATTLE_MATES, &[]),
            projected_terminal(BAINBRIDGE, BAINBRIDGE_MATES, &[]),
            HomeNotices {
                announcements: ANNOUNCEMENTS,
                maintenance_enabled: false,
                maintenance_message: "",
            },
        ),
        _ => panic!("unknown directional alert case"),
    };
    compose(&plan, &terminal, &mate, notices)
}

/// All four route families retain exact source order, copy, and normalized policy.
#[test]
fn produces_all_route_families_with_exact_middle_source() {
    // every route family must preserve its manifest-defined middle source
    for (name, route_id, path, middle) in [
        (
            "terminal-alerts-value",
            "terminal-alerts",
            "/clinton/alerts",
            "bulletins",
        ),
        (
            "mate-alerts-empty",
            "mate-alerts",
            "/seattle/bainbridge/alerts",
            "bulletins",
        ),
        (
            "terminal-subscribe",
            "terminal-subscribe",
            "/clinton/subscribe",
            "alertGuidance",
        ),
        (
            "mate-subscribe",
            "mate-subscribe",
            "/seattle/bainbridge/subscribe",
            "alertGuidance",
        ),
    ] {
        let output = String::from_utf8(case_output(name).expect("complete document")).unwrap();
        assert!(output.contains(&format!(r#""routeId":"{route_id}""#)));
        assert!(output.contains(&format!(r#""canonicalPath":"{path}""#)));
        assert!(output.contains(r#""indexability":"indexable""#));
        assert!(output.contains(r#""query":{}"#));
        assert!(!output.contains(r#""ad":"#));
        let route = output.find(r#""sources":{"route":"#).unwrap();
        let middle = output.find(&format!(r#""{middle}":"#)).unwrap();
        let notices = output.find(r#""notices":"#).unwrap();
        assert!(route < middle && middle < notices);
    }
}

/// Alert documents preserve value and canonical empty bulletin envelopes.
#[test]
fn preserves_value_and_empty_bulletin_sources() {
    let value = String::from_utf8(case_output("terminal-alerts-value").unwrap()).unwrap();
    assert!(value.contains(r#""bulletins":{"outcome":"value""#));
    assert!(value.contains(r#""bodyHTML":"<p>Service 雪</p>""#));
    let empty = String::from_utf8(case_output("mate-alerts-empty").unwrap()).unwrap();
    assert!(empty.contains(
        r#""bulletins":{"outcome":"empty","observedAt":"2026-03-31T23:33:20.000Z","sourceUpdatedAt":null,"value":[]}"#
    ));
}

/// Subscribe documents retain only the exact default public alert guidance.
#[test]
fn preserves_exact_default_alert_guidance() {
    let output = String::from_utf8(case_output("terminal-subscribe").unwrap()).unwrap();
    assert!(output.contains(
        r#""alertGuidance":{"outcome":"value","observedAt":"2026-03-31T23:33:20.000Z","sourceUpdatedAt":null,"value":{"body":"Sign in after the page loads to manage personal ferry alert rules.","title":"Ferry alerts"}}"#
    ));
}

/// Catalog identity rejects unrelated departures and wrong explicit listed mates.
#[test]
fn rejects_forged_canonical_directions() {
    let notices = HomeNotices {
        announcements: &[],
        maintenance_enabled: false,
        maintenance_message: "",
    };
    let terminal_plan = plan("/clinton/alerts", "");
    let wrong_departure = projected_terminal(MUKILTEO, MUKILTEO_MATES, &[]);
    let wrong_mate = projected_terminal(CLINTON, CLINTON_MATES, &[]);
    assert_eq!(
        compose(&terminal_plan, &wrong_departure, &wrong_mate, notices),
        Err(DirectionalAlertDocumentError::InvalidIdentity)
    );
    let unknown_departure = projected_terminal(CLINTON, UNKNOWN_MATES, &[]);
    let unknown_mate = projected_terminal(UNKNOWN, CLINTON_MATES, &[]);
    assert_eq!(
        compose(&terminal_plan, &unknown_departure, &unknown_mate, notices),
        Err(DirectionalAlertDocumentError::InvalidIdentity)
    );
    let mate_plan = plan("/seattle/bainbridge/subscribe", "");
    let seattle = projected_terminal(SEATTLE, SEATTLE_MATES, &[]);
    let wrong_explicit = projected_terminal(BREMERTON, BREMERTON_MATES, &[]);
    assert_eq!(
        compose(&mate_plan, &seattle, &wrong_explicit, notices),
        Err(DirectionalAlertDocumentError::InvalidIdentity)
    );
}

/// No alerts or subscribe document accepts an ad binding or foreign host.
#[test]
fn rejects_ad_and_host_policy_drift() {
    let terminal = projected_terminal(CLINTON, CLINTON_MATES, &[]);
    let mate = projected_terminal(MUKILTEO, MUKILTEO_MATES, &[]);
    let notices = HomeNotices {
        announcements: &[],
        maintenance_enabled: false,
        maintenance_message: "",
    };
    let mut ad_plan = plan("/clinton/alerts", "");
    ad_plan.ad_placement_binding = Some(CanonicalAdPlacementBinding {
        placement_key: "forged".to_owned(),
        route_identity: CanonicalAdRouteIdentity {
            arrival_terminal_id: Some("14".to_owned()),
            canonical_path: ad_plan.matched.canonical_path.clone(),
            departure_terminal_id: Some("5".to_owned()),
            route_id: ad_plan.matched.route.id,
        },
    });
    assert_eq!(
        compose(&ad_plan, &terminal, &mate, notices),
        Err(DirectionalAlertDocumentError::InvalidIdentity)
    );
    let mut host_plan = plan("/clinton/subscribe", "");
    host_plan.host = HostProfile::HowManyBoatsToday;
    assert_eq!(
        compose(&host_plan, &terminal, &mate, notices),
        Err(DirectionalAlertDocumentError::InvalidIdentity)
    );
}

/// Structural validation rejects nonfinite held bulletin data after exact projection.
#[test]
fn rejects_nonfinite_held_bulletin() {
    let plan = plan("/clinton/alerts", "");
    let terminal = projected_terminal(CLINTON, CLINTON_MATES, BAD_BULLETINS);
    let mate = projected_terminal(MUKILTEO, MUKILTEO_MATES, &[]);
    let result = compose(
        &plan,
        &terminal,
        &mate,
        HomeNotices {
            announcements: &[],
            maintenance_enabled: false,
            maintenance_message: "",
        },
    );
    assert!(matches!(
        result,
        Err(DirectionalAlertDocumentError::InvalidSnapshot(_))
    ));
}

/// The validated complete allocation transfers into the loader custody seam.
#[test]
fn transfers_validated_snapshot_custody() {
    let plan = plan("/clinton/subscribe", "");
    let terminal = projected_terminal(CLINTON, CLINTON_MATES, &[]);
    let mate = projected_terminal(MUKILTEO, MUKILTEO_MATES, &[]);
    let document = produce_directional_alert_document(DirectionalAlertDocumentInput {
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
    .expect("validated document");
    let _loaded = document.into_loaded_snapshot();
}

/// Serve exact complete document bytes to the extracted TypeScript differential.
fn main() {
    // preserve the input case order selected by the inert Node oracle
    for line in io::stdin().lock().lines() {
        let name = line.expect("case name");
        let output = case_output(&name).expect("directional alert case");
        println!(
            "{name}\t{}",
            String::from_utf8(output).expect("snapshot UTF-8")
        );
    }
}
