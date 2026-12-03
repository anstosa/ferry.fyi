#![allow(dead_code)]

// the standalone root mounts the canonical generated ad contract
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

use document_cache::HostProfile;
use route_match::{FixedMetadata, PublicSsrSourceKey, ROUTES, RouteDefinition};
use snapshot_home::{
    HomeAddress, HomeAnnouncement, HomeNotices, HomeSelectedAd, HomeSnapshotError,
    HomeSnapshotInput, HomeTerminalLocation, HomeTerminalSummary, produce_home_snapshot,
};
use snapshot_json::AdCampaignCreative;

const EMPTY_NOTICES: HomeNotices<'static> = HomeNotices {
    announcements: &[],
    maintenance_enabled: false,
    maintenance_message: "",
};

/// select one generated route.
fn route(id: &str) -> &'static RouteDefinition {
    ROUTES
        .iter()
        .find(|route| route.id == id)
        .expect("generated route")
}

/// construct one selected public creative.
fn creative(placement_key: &str) -> AdCampaignCreative {
    AdCampaignCreative {
        advertiser_name: "Island Coffee".to_owned(),
        body: "Fresh coffee".to_owned(),
        campaign_id: "campaign".to_owned(),
        headline: "Sail awake".to_owned(),
        placement_key: placement_key.to_owned(),
        target_url: "https://example.com/coffee".to_owned(),
    }
}

/// construct one minimal terminal summary.
fn terminal<'a>(
    source_key: &'a str,
    id: &'a str,
    latitude: f64,
    longitude: f64,
) -> HomeTerminalSummary<'a> {
    HomeTerminalSummary {
        abbreviation: id,
        id,
        location: HomeTerminalLocation {
            address: None,
            latitude,
            link: None,
            longitude,
        },
        name: id,
        source_key,
    }
}

/// produce canonical empty directory and notice outcomes.
#[test]
fn empty_home_uses_exact_empty_sources() {
    let snapshot = produce_home_snapshot(
        route("home"),
        HostProfile::FerryFyi,
        0,
        HomeSnapshotInput {
            ad: HomeSelectedAd {
                creative: None,
                placement_key: "home",
            },
            leaderboards_enabled: false,
            notices: EMPTY_NOTICES,
            terminals: &[],
        },
    )
    .expect("empty home snapshot");
    let output = std::str::from_utf8(snapshot.snapshot_json()).expect("snapshot utf-8");
    assert!(output.contains(r#""creative":null,"placementKey":"home""#));
    assert!(output.contains(
        r#""terminals":{"outcome":"empty","observedAt":"1970-01-01T00:00:00.000Z","sourceUpdatedAt":null,"value":[]}"#
    ));
    assert!(output.contains(r#""leaderboardsEnabled":false"#));
    assert!(output.contains(r#""notices":{"outcome":"empty""#));
}

/// preserve integer-key ordering and narrow terminal fields.
#[test]
fn terminal_projection_matches_object_values_order() {
    let terminals = [
        terminal("beta", "beta", 47.1, -122.1),
        terminal("10", "ten", 47.2, -122.2),
        terminal("2", "two", 47.3, -122.3),
        terminal("alpha", "alpha", 47.4, -122.4),
    ];
    let snapshot = produce_home_snapshot(
        route("home"),
        HostProfile::FerryFyi,
        0,
        HomeSnapshotInput {
            ad: HomeSelectedAd {
                creative: None,
                placement_key: "home",
            },
            leaderboards_enabled: true,
            notices: EMPTY_NOTICES,
            terminals: &terminals,
        },
    )
    .expect("ordered home snapshot");
    let output = std::str::from_utf8(snapshot.snapshot_json()).expect("snapshot utf-8");
    let two = output.find(r#""id":"two""#).expect("two");
    let ten = output.find(r#""id":"ten""#).expect("ten");
    let beta = output.find(r#""id":"beta""#).expect("beta");
    let alpha = output.find(r#""id":"alpha""#).expect("alpha");
    assert!(two < ten && ten < beta && beta < alpha);
    assert!(!output.contains("source_key"));
}

/// preserve full finite binary64 coordinate spellings.
#[test]
fn coordinates_use_exact_ecmascript_number_text() {
    let terminals = [
        terminal("0", "negative-zero", -0.0, 1e-7),
        terminal("4294967294", "large", 1e21, f64::from_bits(1)),
    ];
    let snapshot = produce_home_snapshot(
        route("home"),
        HostProfile::FerryFyi,
        0,
        HomeSnapshotInput {
            ad: HomeSelectedAd {
                creative: None,
                placement_key: "home",
            },
            leaderboards_enabled: false,
            notices: EMPTY_NOTICES,
            terminals: &terminals,
        },
    )
    .expect("number snapshot");
    let output = std::str::from_utf8(snapshot.snapshot_json()).expect("snapshot utf-8");
    assert!(output.contains(r#""latitude":0,"link":null,"longitude":1e-7"#));
    assert!(output.contains(r#""latitude":1e+21"#));
    assert!(output.contains(r#""longitude":5e-324"#));
}

/// reject unsupported route, source, host, and ad identities.
#[test]
fn rejects_noncanonical_home_boundaries() {
    let input = HomeSnapshotInput {
        ad: HomeSelectedAd {
            creative: None,
            placement_key: "home",
        },
        leaderboards_enabled: false,
        notices: EMPTY_NOTICES,
        terminals: &[],
    };
    assert_eq!(
        produce_home_snapshot(route("home"), HostProfile::HowManyBoatsToday, 0, input),
        Err(HomeSnapshotError::UnsupportedHost)
    );
    let wrong_sources = RouteDefinition {
        required_sources: &[PublicSsrSourceKey::Ad],
        ..*route("home")
    };
    assert_eq!(
        produce_home_snapshot(&wrong_sources, HostProfile::FerryFyi, 0, input),
        Err(HomeSnapshotError::UnsupportedSources)
    );
    let wrong_policy = RouteDefinition {
        path: "/wrong",
        ..*route("home")
    };
    assert_eq!(
        produce_home_snapshot(&wrong_policy, HostProfile::FerryFyi, 0, input),
        Err(HomeSnapshotError::InvalidRoutePolicy)
    );
    let wrong_metadata = RouteDefinition {
        ferry_metadata: Some(FixedMetadata {
            title: "Counterfeit home",
            ..route("home").ferry_metadata.expect("home metadata")
        }),
        ..*route("home")
    };
    assert_eq!(
        produce_home_snapshot(&wrong_metadata, HostProfile::FerryFyi, 0, input),
        Err(HomeSnapshotError::InvalidRoutePolicy)
    );
    assert_eq!(
        produce_home_snapshot(
            route("home"),
            HostProfile::FerryFyi,
            8_640_000_000_000_001,
            input
        ),
        Err(HomeSnapshotError::ClockOutOfRange)
    );
    let selected = creative("other");
    assert_eq!(
        produce_home_snapshot(
            route("home"),
            HostProfile::FerryFyi,
            0,
            HomeSnapshotInput {
                ad: HomeSelectedAd {
                    creative: Some(&selected),
                    placement_key: "home",
                },
                ..input
            }
        ),
        Err(HomeSnapshotError::InvalidAdBinding)
    );
}

/// reject duplicate keys and nonfinite coordinates.
#[test]
fn rejects_invalid_terminal_owner_inputs() {
    let duplicates = [
        terminal("5", "first", 47.0, -122.0),
        terminal("5", "second", 48.0, -123.0),
    ];
    let input = |terminals| HomeSnapshotInput {
        ad: HomeSelectedAd {
            creative: None,
            placement_key: "home",
        },
        leaderboards_enabled: false,
        notices: EMPTY_NOTICES,
        terminals,
    };
    assert_eq!(
        produce_home_snapshot(route("home"), HostProfile::FerryFyi, 0, input(&duplicates)),
        Err(HomeSnapshotError::DuplicateTerminalKey)
    );
    let nonfinite = [terminal("5", "bad", f64::NAN, -122.0)];
    assert_eq!(
        produce_home_snapshot(route("home"), HostProfile::FerryFyi, 0, input(&nonfinite)),
        Err(HomeSnapshotError::InvalidCoordinate)
    );
}

/// reject oversized public notice text before output.
#[test]
fn rejects_oversized_home_input() {
    let body = "x".repeat(protocol::SSR_RENDERER_MAX_FRAME_BYTES);
    let announcements = [HomeAnnouncement {
        body: &body,
        id: "notice",
        title: "title",
    }];
    assert_eq!(
        produce_home_snapshot(
            route("home"),
            HostProfile::FerryFyi,
            0,
            HomeSnapshotInput {
                ad: HomeSelectedAd {
                    creative: None,
                    placement_key: "home",
                },
                leaderboards_enabled: false,
                notices: HomeNotices {
                    announcements: &announcements,
                    maintenance_enabled: false,
                    maintenance_message: "",
                },
                terminals: &[],
            }
        ),
        Err(HomeSnapshotError::InputTooLarge)
    );
}

/// address projection retains exact nullable field order.
#[test]
fn address_projection_is_explicit_and_nullable() {
    let terminals = [HomeTerminalSummary {
        abbreviation: "CLI",
        id: "5",
        location: HomeTerminalLocation {
            address: Some(HomeAddress {
                city: Some("Clinton"),
                line1: Some("5 Ferry Dock"),
                line2: None,
                state: Some("WA"),
                zip: Some("98236"),
            }),
            latitude: 47.9,
            link: Some("https://example.com/terminal"),
            longitude: -122.3,
        },
        name: "Clinton",
        source_key: "5",
    }];
    let snapshot = produce_home_snapshot(
        route("home"),
        HostProfile::FerryFyi,
        0,
        HomeSnapshotInput {
            ad: HomeSelectedAd {
                creative: None,
                placement_key: "home",
            },
            leaderboards_enabled: false,
            notices: EMPTY_NOTICES,
            terminals: &terminals,
        },
    )
    .expect("address snapshot");
    let output = std::str::from_utf8(snapshot.snapshot_json()).expect("snapshot utf-8");
    assert!(output.contains(
        r#""address":{"city":"Clinton","line1":"5 Ferry Dock","line2":null,"state":"WA","zip":"98236"}"#
    ));
}
