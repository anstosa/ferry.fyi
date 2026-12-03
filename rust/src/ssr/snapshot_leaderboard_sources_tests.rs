//! Exercise leaderboard source projection and provide the closed byte oracle.

// the standalone root mounts complete production source and contract modules
#![allow(dead_code)]
// snapshot admission owns a private scalar module while source writers use its public sibling
#![allow(clippy::duplicate_mod)]
#![forbid(unsafe_code)]

#[allow(unused_imports)]
#[path = "../contract/source_graph.rs"]
mod contract;
mod document_cache;
mod protocol;
mod query_policy;
mod route_match;
mod snapshot_home;
mod snapshot_identity;
mod snapshot_json;
mod snapshot_leaderboard_sources;
mod snapshot_scalars;

use contract::{Leaderboard, LeaderboardPeriod, LeaderboardRank};
use route_match::{ParsedPublicUrl, PublicRouteMatch, match_public_ssr_route};
use snapshot_home::{HomeAnnouncement, HomeNotices};
#[cfg(test)]
use snapshot_leaderboard_sources::LeaderboardSourcesError;
use snapshot_leaderboard_sources::{
    HeldLeaderboardSources, LeaderboardEntityKind, LeaderboardPublicContent,
    LeaderboardSourcesInput, LeaderboardTerminalSummary, LeaderboardVesselSummary,
    SelectedLeaderboardEntity, project_leaderboard_sources,
};
use std::io::{self, BufRead};

const OBSERVED_MILLIS: i64 = 1_775_000_000_000;
const EMPTY_NOTICES: HomeNotices<'static> = HomeNotices {
    announcements: &[],
    maintenance_enabled: false,
    maintenance_message: "",
};
const ANNOUNCEMENTS: &[HomeAnnouncement<'static>] = &[HomeAnnouncement {
    body: "Rankings updated",
    id: "leaderboard-notice",
    title: "Leaderboards",
}];

/// Match one canonical leaderboard route through the generated manifest.
fn matched(path: &str) -> PublicRouteMatch {
    match_public_ssr_route(
        ParsedPublicUrl {
            hostname: "ferry.fyi",
            pathname: path,
            raw_search: "",
        },
        None,
    )
    .expect("leaderboard route")
}

/// Construct one terminal label with its original object property key.
fn terminal<'a>(source_key: &'a str, id: &'a str, name: &'a str) -> LeaderboardTerminalSummary<'a> {
    LeaderboardTerminalSummary {
        id,
        name,
        source_key,
    }
}

/// Construct the actual privacy-filtered leaderboard shape returned by the service.
fn terminal_leaderboard() -> Leaderboard {
    Leaderboard {
        entity_id: "5".to_owned(),
        period: LeaderboardPeriod::All,
        ranks: vec![
            LeaderboardRank {
                label: "Ada \"A\"".to_owned(),
                rank: 1.0,
                score: 12.0,
                supporter_badge: true,
            },
            LeaderboardRank {
                label: "Boats 雪".to_owned(),
                rank: 2.0,
                score: 7.5,
                supporter_badge: false,
            },
        ],
    }
}

/// Construct held content with either empty or value notices.
const fn content(
    notices: HomeNotices<'static>,
    indexing: bool,
) -> LeaderboardPublicContent<'static> {
    LeaderboardPublicContent {
        leaderboard_indexing_enabled: indexing,
        notices,
    }
}

/// Project one named parity case through the public source owner.
fn case_output(name: &str) -> Vec<u8> {
    let index_match = matched("/leaderboards");
    let terminal_match = matched("/leaderboards/terminals/5");
    let vessel_match = matched("/leaderboards/vessels/v1");
    let terminals = [
        terminal("17", "terminal-17", "Terminal 17"),
        terminal("05", "terminal-05", "Terminal 05"),
        terminal("5", "terminal-5", "Terminal 5"),
    ];
    let vessels = [
        LeaderboardVesselSummary {
            id: "vessel-99",
            name: "Vessel 99",
            source_key: "99",
        },
        LeaderboardVesselSummary {
            id: "vessel-2",
            name: "Vessel 2",
            source_key: "2",
        },
    ];
    let value_notices = HomeNotices {
        announcements: ANNOUNCEMENTS,
        maintenance_enabled: true,
        maintenance_message: "Planned work",
    };
    let terminal_leaderboard = terminal_leaderboard();
    let vessel_leaderboard = Leaderboard {
        entity_id: "v1".to_owned(),
        period: LeaderboardPeriod::All,
        ranks: Vec::new(),
    };
    // each closed case differs only in route and already-held branch values
    let input = match name {
        "disabled-index" => LeaderboardSourcesInput {
            held: HeldLeaderboardSources::Disabled,
            matched: &index_match,
            observed_at_millis: OBSERVED_MILLIS,
        },
        "disabled-terminal" => LeaderboardSourcesInput {
            held: HeldLeaderboardSources::Disabled,
            matched: &terminal_match,
            observed_at_millis: OBSERVED_MILLIS,
        },
        "disabled-vessel" => LeaderboardSourcesInput {
            held: HeldLeaderboardSources::Disabled,
            matched: &vessel_match,
            observed_at_millis: OBSERVED_MILLIS,
        },
        "index-value" => LeaderboardSourcesInput {
            held: HeldLeaderboardSources::Index {
                content: content(value_notices, true),
                terminals: &terminals,
                vessels: &vessels,
            },
            matched: &index_match,
            observed_at_millis: OBSERVED_MILLIS,
        },
        "index-empty" => LeaderboardSourcesInput {
            held: HeldLeaderboardSources::Index {
                content: content(EMPTY_NOTICES, false),
                terminals: &[],
                vessels: &[],
            },
            matched: &index_match,
            observed_at_millis: OBSERVED_MILLIS,
        },
        "terminal-value" => LeaderboardSourcesInput {
            held: HeldLeaderboardSources::Detail {
                content: content(value_notices, true),
                entity: SelectedLeaderboardEntity {
                    id: "5",
                    kind: LeaderboardEntityKind::Terminal,
                    label: "Clinton",
                },
                leaderboard: &terminal_leaderboard,
            },
            matched: &terminal_match,
            observed_at_millis: OBSERVED_MILLIS,
        },
        "vessel-empty-ranks" => LeaderboardSourcesInput {
            held: HeldLeaderboardSources::Detail {
                content: content(EMPTY_NOTICES, false),
                entity: SelectedLeaderboardEntity {
                    id: "v1",
                    kind: LeaderboardEntityKind::Vessel,
                    label: "Walla Walla",
                },
                leaderboard: &vessel_leaderboard,
            },
            matched: &vessel_match,
            observed_at_millis: OBSERVED_MILLIS,
        },
        _ => panic!("unknown closed leaderboard case"),
    };
    project_leaderboard_sources(input)
        .expect("leaderboard sources")
        .into_json()
}

/// Emit exact source bytes for the no-network Node parity checker.
fn main() {
    let stdin = io::stdin();
    // preserve checker case order one line at a time
    for line in stdin.lock().lines() {
        let name = line.expect("case line");
        println!("{}", String::from_utf8(case_output(&name)).unwrap());
    }
}

/// Disabled routes emit only canonical empty values and retain no content policy.
#[test]
fn disabled_routes_use_exact_empty_sources() {
    let index = String::from_utf8(case_output("disabled-index")).unwrap();
    assert_eq!(
        index,
        r#"{"features":{"outcome":"value","observedAt":"2026-03-31T23:33:20.000Z","sourceUpdatedAt":null,"value":{"leaderboardsEnabled":false}},"notices":{"outcome":"empty","observedAt":"2026-03-31T23:33:20.000Z","sourceUpdatedAt":null,"value":{"announcements":[],"maintenance":{"enabled":false,"message":""}}},"leaderboardIndex":{"outcome":"empty","observedAt":"2026-03-31T23:33:20.000Z","sourceUpdatedAt":null,"value":{"defaultPeriod":"all","entities":[]}}}"#
    );
    let terminal = String::from_utf8(case_output("disabled-terminal")).unwrap();
    assert!(terminal.contains(r#""leaderboard":{"outcome":"empty""#));
    assert!(terminal.contains(
        r#""value":{"entity":{"id":"","kind":"system","label":""},"entityId":"","period":"all","ranks":[]}"#
    ));
}

/// Enabled index preserves independent JavaScript object order by collection.
#[test]
fn index_orders_terminal_then_vessel_object_values() {
    let json = String::from_utf8(case_output("index-value")).unwrap();
    let labels = [
        "Terminal 5",
        "Terminal 17",
        "Terminal 05",
        "Vessel 2",
        "Vessel 99",
    ];
    let positions: Vec<_> = labels
        .iter()
        .map(|label| json.find(label).expect("entity label"))
        .collect();
    assert!(positions.windows(2).all(|pair| pair[0] < pair[1]));
    assert!(json.contains(r#""leaderboardIndex":{"outcome":"value""#));
    assert!(json.contains(r#""notices":{"outcome":"value""#));
}

/// Empty enabled index and notices retain empty outcomes without disabling features.
#[test]
fn enabled_empty_index_uses_empty_outcomes() {
    let json = String::from_utf8(case_output("index-empty")).unwrap();
    assert!(json.contains(r#""leaderboardsEnabled":true"#));
    assert!(json.contains(r#""notices":{"outcome":"empty""#));
    assert!(json.contains(r#""leaderboardIndex":{"outcome":"empty""#));
}

/// Detail bytes preserve generated leaderboard fields and actual service property order.
#[test]
fn detail_preserves_rank_and_entity_property_order() {
    let json = String::from_utf8(case_output("terminal-value")).unwrap();
    assert!(json.contains(
        r#""value":{"entityId":"5","period":"all","ranks":[{"label":"Ada \"A\"","score":12,"supporterBadge":true,"rank":1},{"label":"Boats 雪","score":7.5,"supporterBadge":false,"rank":2}],"entity":{"id":"5","kind":"terminal","label":"Clinton"}}"#
    ));
    let vessel = String::from_utf8(case_output("vessel-empty-ranks")).unwrap();
    assert!(vessel.contains(r#""ranks":[],"entity":{"id":"v1","kind":"vessel""#));
    assert!(vessel.contains(r#""leaderboard":{"outcome":"value""#));
}

/// Missing or inconsistent held shapes fail without inventing public defaults.
#[test]
fn rejects_missing_and_invalid_held_shapes() {
    let index_match = matched("/leaderboards");
    let terminal_match = matched("/leaderboards/terminals/5");
    let leaderboard = terminal_leaderboard();
    assert_eq!(
        project_leaderboard_sources(LeaderboardSourcesInput {
            held: HeldLeaderboardSources::Detail {
                content: content(EMPTY_NOTICES, true),
                entity: SelectedLeaderboardEntity {
                    id: "5",
                    kind: LeaderboardEntityKind::Terminal,
                    label: "Clinton",
                },
                leaderboard: &leaderboard,
            },
            matched: &index_match,
            observed_at_millis: OBSERVED_MILLIS,
        }),
        Err(LeaderboardSourcesError::InvalidEntity)
    );
    let wrong_period = Leaderboard {
        entity_id: "5".to_owned(),
        period: LeaderboardPeriod::Week,
        ranks: Vec::new(),
    };
    assert_eq!(
        project_leaderboard_sources(LeaderboardSourcesInput {
            held: HeldLeaderboardSources::Detail {
                content: content(EMPTY_NOTICES, true),
                entity: SelectedLeaderboardEntity {
                    id: "5",
                    kind: LeaderboardEntityKind::Terminal,
                    label: "Clinton",
                },
                leaderboard: &wrong_period,
            },
            matched: &terminal_match,
            observed_at_millis: OBSERVED_MILLIS,
        }),
        Err(LeaderboardSourcesError::InvalidEntity)
    );
    let duplicate = [
        terminal("same", "5", "Clinton"),
        terminal("same", "14", "Mukilteo"),
    ];
    assert_eq!(
        project_leaderboard_sources(LeaderboardSourcesInput {
            held: HeldLeaderboardSources::Index {
                content: content(EMPTY_NOTICES, true),
                terminals: &duplicate,
                vessels: &[],
            },
            matched: &index_match,
            observed_at_millis: OBSERVED_MILLIS,
        }),
        Err(LeaderboardSourcesError::DuplicateSourceKey)
    );
    let mut forged_match = matched("/leaderboards/terminals/12");
    forged_match.route_path = "/leaderboards/terminals/1%32".to_owned();
    forged_match.params.terminal_id = Some("1%32".to_owned());
    forged_match.params_json = r#"{"terminalId":"1%32"}"#.to_owned();
    assert_eq!(
        project_leaderboard_sources(LeaderboardSourcesInput {
            held: HeldLeaderboardSources::Disabled,
            matched: &forged_match,
            observed_at_millis: OBSERVED_MILLIS,
        }),
        Err(LeaderboardSourcesError::InvalidRoute)
    );
}

/// Nonfinite service ranks fail before any source bytes escape.
#[test]
fn rejects_nonfinite_rank_values() {
    let terminal_match = matched("/leaderboards/terminals/5");
    let leaderboard = Leaderboard {
        entity_id: "5".to_owned(),
        period: LeaderboardPeriod::All,
        ranks: vec![LeaderboardRank {
            label: "Invalid".to_owned(),
            rank: f64::NAN,
            score: 1.0,
            supporter_badge: false,
        }],
    };
    assert_eq!(
        project_leaderboard_sources(LeaderboardSourcesInput {
            held: HeldLeaderboardSources::Detail {
                content: content(EMPTY_NOTICES, true),
                entity: SelectedLeaderboardEntity {
                    id: "5",
                    kind: LeaderboardEntityKind::Terminal,
                    label: "Clinton",
                },
                leaderboard: &leaderboard,
            },
            matched: &terminal_match,
            observed_at_millis: OBSERVED_MILLIS,
        }),
        Err(LeaderboardSourcesError::InvalidNumber)
    );
}
