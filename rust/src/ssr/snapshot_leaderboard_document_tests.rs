//! Exercise whole leaderboard snapshots and provide the closed byte oracle.

// the standalone root mounts complete production admission and contract modules
#![allow(dead_code)]
// snapshot admission owns a private scalar module while source writers use its public sibling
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
mod snapshot_home;
mod snapshot_identity;
mod snapshot_json;
mod snapshot_leaderboard_document;
mod snapshot_leaderboard_sources;
mod snapshot_scalars;
mod supervisor;

use contract::{Leaderboard, LeaderboardPeriod};
use document_admission::PublicDocumentPlan;
use document_cache::HostProfile;
use route_match::{ParsedPublicUrl, match_public_ssr_route};
use snapshot_home::HomeNotices;
use snapshot_leaderboard_document::{LeaderboardDocumentInput, produce_leaderboard_document};
use snapshot_leaderboard_sources::{
    HeldLeaderboardSources, LeaderboardEntityKind, LeaderboardPublicContent,
    LeaderboardTerminalSummary, LeaderboardVesselSummary, SelectedLeaderboardEntity,
};
use std::io::{self, BufRead};

const RENDERED_AT_MILLIS: i64 = 1_775_000_000_000;
const EMPTY_NOTICES: HomeNotices<'static> = HomeNotices {
    announcements: &[],
    maintenance_enabled: false,
    maintenance_message: "",
};
const TERMINAL_LABEL: &str = "Clinton “雪” & Co.";
const VESSEL_LABEL: &str = "Walla Walla's (Best)! 雪";

/// Construct one exact admitted plan without any ad authority.
fn plan(path: &str, host: HostProfile) -> PublicDocumentPlan {
    let hostname = match host {
        HostProfile::FerryFyi => "ferry.fyi",
        HostProfile::HowManyBoatsToday => "howmanyboats.today",
    };
    PublicDocumentPlan {
        ad_placement_binding: None,
        host,
        matched: match_public_ssr_route(
            ParsedPublicUrl {
                hostname,
                pathname: path,
                raw_search: "",
            },
            None,
        )
        .expect("leaderboard route"),
    }
}

/// Construct one minimal index terminal projection.
fn terminal() -> LeaderboardTerminalSummary<'static> {
    LeaderboardTerminalSummary {
        id: "5",
        name: "Clinton",
        source_key: "5",
    }
}

/// Construct enabled held content with the requested metadata consent.
const fn content(indexing: bool) -> LeaderboardPublicContent<'static> {
    LeaderboardPublicContent {
        leaderboard_indexing_enabled: indexing,
        notices: EMPTY_NOTICES,
    }
}

/// Produce one of the nine exact document parity cases.
fn case_output(name: &str) -> Vec<u8> {
    let (path, entity_kind, state) = if name.starts_with("index-") {
        ("/leaderboards", None, name.strip_prefix("index-").unwrap())
    } else if name.starts_with("terminal-") {
        (
            "/leaderboards/terminals/5",
            Some(LeaderboardEntityKind::Terminal),
            name.strip_prefix("terminal-").unwrap(),
        )
    } else if name.starts_with("vessel-") {
        (
            "/leaderboards/vessels/v1",
            Some(LeaderboardEntityKind::Vessel),
            name.strip_prefix("vessel-").unwrap(),
        )
    } else {
        panic!("unknown closed leaderboard document case");
    };
    let plan = plan(path, HostProfile::FerryFyi);
    let terminal = terminal();
    let vessels = [LeaderboardVesselSummary {
        id: "v1",
        name: "Walla Walla",
        source_key: "v1",
    }];
    let terminal_board = Leaderboard {
        entity_id: "5".to_owned(),
        period: LeaderboardPeriod::All,
        ranks: Vec::new(),
    };
    let vessel_board = Leaderboard {
        entity_id: "v1".to_owned(),
        period: LeaderboardPeriod::All,
        ranks: Vec::new(),
    };
    let indexing = state == "index";
    // disabled carries no content or entity reads, while enabled holds its route data
    let held = if state == "disabled" {
        HeldLeaderboardSources::Disabled
    } else {
        match entity_kind {
            None => HeldLeaderboardSources::Index {
                content: content(indexing),
                terminals: std::slice::from_ref(&terminal),
                vessels: &vessels,
            },
            Some(LeaderboardEntityKind::Terminal) => HeldLeaderboardSources::Detail {
                content: content(indexing),
                entity: SelectedLeaderboardEntity {
                    id: "5",
                    kind: LeaderboardEntityKind::Terminal,
                    label: TERMINAL_LABEL,
                },
                leaderboard: &terminal_board,
            },
            Some(LeaderboardEntityKind::Vessel) => HeldLeaderboardSources::Detail {
                content: content(indexing),
                entity: SelectedLeaderboardEntity {
                    id: "v1",
                    kind: LeaderboardEntityKind::Vessel,
                    label: VESSEL_LABEL,
                },
                leaderboard: &vessel_board,
            },
        }
    };
    produce_leaderboard_document(LeaderboardDocumentInput {
        held,
        plan: &plan,
        rendered_at_millis: RENDERED_AT_MILLIS,
    })
    .expect("leaderboard document")
    .json()
    .to_vec()
}

/// Emit exact whole snapshots for the no-network Node parity checker.
fn main() {
    let stdin = io::stdin();
    // preserve checker case order one line at a time
    for line in stdin.lock().lines() {
        let name = line.expect("case line");
        println!("{}", String::from_utf8(case_output(&name)).unwrap());
    }
}

/// Index metadata stays fixed while both held consent values control indexability.
#[test]
fn index_uses_generated_metadata_and_consent_policy() {
    let disabled = String::from_utf8(case_output("index-disabled")).unwrap();
    let noindex = String::from_utf8(case_output("index-noindex")).unwrap();
    let indexable = String::from_utf8(case_output("index-index")).unwrap();
    const TITLE: &str = "Washington State Ferries Leaderboards - Ferry FYI";
    const DESCRIPTION: &str = "Browse public Ferry FYI terminal leaderboards based on eligible foreground check-ins, plus vessel pages where check-in rankings are not yet available.";
    // every feature state retains the generated index copy
    for json in [&disabled, &noindex, &indexable] {
        assert!(json.contains(TITLE));
        assert!(json.contains(DESCRIPTION));
        assert!(json.contains(r#""canonicalPath":"/leaderboards""#));
    }
    assert!(disabled.contains(r#""indexability":"noindex""#));
    assert!(noindex.contains(r#""indexability":"noindex""#));
    assert!(indexable.contains(r#""indexability":"indexable""#));
}

/// Disabled detail routes use generic dynamic SEO and never entity labels.
#[test]
fn disabled_details_use_generic_fallback_metadata() {
    let terminal = String::from_utf8(case_output("terminal-disabled")).unwrap();
    let vessel = String::from_utf8(case_output("vessel-disabled")).unwrap();
    const TITLE: &str = "Washington State Ferries Schedules & Wait Reports - Ferry FYI";
    const DESCRIPTION: &str = "Find Washington State Ferries schedules, WSF wait reports, terminal cameras, fares, service alerts and vehicle-capacity forecasts for your trip.";
    // both empty detail sources retain the requested canonical path and default copy
    for json in [&terminal, &vessel] {
        assert!(json.contains(TITLE));
        assert!(json.contains(DESCRIPTION));
        assert!(json.contains(r#""indexability":"noindex""#));
        assert!(!json.contains(TERMINAL_LABEL));
        assert!(!json.contains(VESSEL_LABEL));
    }
}

/// Enabled details derive exact entity copy before applying content indexing consent.
#[test]
fn enabled_details_use_entity_metadata_and_consent() {
    let terminal_noindex = String::from_utf8(case_output("terminal-noindex")).unwrap();
    let terminal_index = String::from_utf8(case_output("terminal-index")).unwrap();
    assert!(terminal_noindex.contains(&format!(
        "{TERMINAL_LABEL} Terminal Leaderboard - Ferry FYI"
    )));
    assert!(terminal_noindex.contains(&format!(
        "at the {TERMINAL_LABEL} Washington State Ferries terminal."
    )));
    assert!(terminal_noindex.contains(r#""indexability":"noindex""#));
    assert!(terminal_index.contains(r#""indexability":"indexable""#));

    let vessel_noindex = String::from_utf8(case_output("vessel-noindex")).unwrap();
    let vessel_index = String::from_utf8(case_output("vessel-index")).unwrap();
    assert!(vessel_noindex.contains(&format!("{VESSEL_LABEL} Vessel Leaderboard - Ferry FYI")));
    assert!(vessel_noindex.contains(&format!("WSF vessel {VESSEL_LABEL};")));
    assert!(vessel_noindex.contains(r#""indexability":"noindex""#));
    assert!(vessel_index.contains(r#""indexability":"indexable""#));
}

/// Completed documents transfer through the existing validated loader seam.
#[test]
fn exposes_validated_loaded_snapshot_seam() {
    let plan = plan("/leaderboards", HostProfile::FerryFyi);
    let document = produce_leaderboard_document(LeaderboardDocumentInput {
        held: HeldLeaderboardSources::Disabled,
        plan: &plan,
        rendered_at_millis: RENDERED_AT_MILLIS,
    })
    .unwrap();
    let loaded: document_render::LoadedPublicSnapshot = document.into_loaded_snapshot();
    drop(loaded);
}

/// Status-host and detached held detail work fail before complete bytes exist.
#[test]
fn rejects_ineligible_host_and_mismatched_detail() {
    let status = plan("/leaderboards", HostProfile::HowManyBoatsToday);
    assert_eq!(
        produce_leaderboard_document(LeaderboardDocumentInput {
            held: HeldLeaderboardSources::Disabled,
            plan: &status,
            rendered_at_millis: RENDERED_AT_MILLIS,
        }),
        Err(snapshot_leaderboard_document::LeaderboardDocumentError::InvalidIdentity)
    );
    let plan = plan("/leaderboards/terminals/5", HostProfile::FerryFyi);
    let leaderboard = Leaderboard {
        entity_id: "v1".to_owned(),
        period: LeaderboardPeriod::All,
        ranks: Vec::new(),
    };
    assert!(matches!(
        produce_leaderboard_document(LeaderboardDocumentInput {
            held: HeldLeaderboardSources::Detail {
                content: content(true),
                entity: SelectedLeaderboardEntity {
                    id: "v1",
                    kind: LeaderboardEntityKind::Vessel,
                    label: VESSEL_LABEL,
                },
                leaderboard: &leaderboard,
            },
            plan: &plan,
            rendered_at_millis: RENDERED_AT_MILLIS,
        }),
        Err(
            snapshot_leaderboard_document::LeaderboardDocumentError::Sources(
                snapshot_leaderboard_sources::LeaderboardSourcesError::InvalidEntity
            )
        )
    ));
}
