#![allow(dead_code)]

// use the same canonical routing module as the unified source graph
#[path = "../contract/ssr_routing_source.rs"]
pub mod contract;

mod document_cache;
mod snapshot_identity;

use document_cache::HostProfile;
use snapshot_identity::{
    NormalizedQueryKey, NotFoundSnapshotIdentity, RouteKind, RouteMatchIdentity, RouteParams,
    RouteParamsJson, SnapshotIdentity, SnapshotIdentityError, expected_snapshot_canonical_path,
    validate_loader_route_identity, validate_not_found_snapshot_identity,
    validate_snapshot_identity,
};

/// Builds one canonical About route match and its precomputed params JSON.
fn about_match() -> RouteMatchIdentity<'static> {
    RouteMatchIdentity {
        canonical_path: "/about",
        route_path: "/about",
        route_id: "about",
        route_kind: RouteKind::Static,
        route_pattern: "/about",
        query_key: NormalizedQueryKey(""),
        params: RouteParams::default(),
        params_json: RouteParamsJson("{}"),
    }
}

/// Builds the status-host Today match whose public and loader paths differ.
fn how_many_boats_today_match() -> RouteMatchIdentity<'static> {
    RouteMatchIdentity {
        canonical_path: "/",
        route_path: "/today",
        route_id: "today",
        route_kind: RouteKind::Dynamic,
        route_pattern: "/today",
        query_key: NormalizedQueryKey(""),
        params: RouteParams::default(),
        params_json: RouteParamsJson("{}"),
    }
}

/// Builds one canonical mate-schedule match with all query and param digests.
fn mate_schedule_match() -> RouteMatchIdentity<'static> {
    RouteMatchIdentity {
        canonical_path: "/clinton/mukilteo/schedule",
        route_path: "/clinton/mukilteo/schedule",
        route_id: "mate-schedule",
        route_kind: RouteKind::Dynamic,
        route_pattern: "/:terminalSlug/:mateSlug/schedule",
        query_key: NormalizedQueryKey("date=2026-11-23"),
        params: RouteParams {
            terminal_slug: Some("clinton"),
            mate_slug: Some("mukilteo"),
            terminal_id: None,
            vessel_id: None,
        },
        params_json: RouteParamsJson(r#"{"terminalSlug":"clinton","mateSlug":"mukilteo"}"#),
    }
}

/// Builds the structurally valid About snapshot identity projection.
fn about_snapshot() -> SnapshotIdentity<'static> {
    SnapshotIdentity {
        canonical_host: HostProfile::FerryFyi,
        host_profile: HostProfile::FerryFyi,
        canonical_path: "/about",
        route_id: "about",
        query_key: NormalizedQueryKey(""),
        route_params_json: RouteParamsJson("{}"),
    }
}

/// Builds the request-neutral Ferry FYI 404 identity projection.
fn not_found_snapshot() -> NotFoundSnapshotIdentity<'static> {
    NotFoundSnapshotIdentity {
        canonical_host: HostProfile::FerryFyi,
        host_profile: HostProfile::FerryFyi,
        canonical_path: "/404",
        route_id: "unknown-public-path",
        query_key: NormalizedQueryKey(""),
        route_param_key_count: 0,
    }
}

// accept only an exact loader route match across every adapter field
#[test]
fn validates_the_exact_loader_route_match_projection() {
    let expected = mate_schedule_match();
    assert_eq!(validate_loader_route_identity(&expected, &expected), Ok(()));

    let mismatches = [
        RouteMatchIdentity {
            canonical_path: "/privacy",
            ..expected
        },
        RouteMatchIdentity {
            route_path: "/privacy",
            ..expected
        },
        RouteMatchIdentity {
            route_id: "mate-details",
            ..expected
        },
        RouteMatchIdentity {
            route_kind: RouteKind::Static,
            ..expected
        },
        RouteMatchIdentity {
            route_pattern: "/:terminalSlug/:mateSlug/details",
            ..expected
        },
        RouteMatchIdentity {
            query_key: NormalizedQueryKey("date=2026-11-24"),
            ..expected
        },
        RouteMatchIdentity {
            params: RouteParams {
                terminal_slug: Some("coupeville"),
                ..expected.params
            },
            ..expected
        },
        RouteMatchIdentity {
            params: RouteParams {
                mate_slug: Some("coupeville"),
                ..expected.params
            },
            ..expected
        },
        RouteMatchIdentity {
            params: RouteParams {
                terminal_id: Some("5"),
                ..expected.params
            },
            ..expected
        },
        RouteMatchIdentity {
            params: RouteParams {
                vessel_id: Some("vessel"),
                ..expected.params
            },
            ..expected
        },
    ];
    // reject each independent loader-route mismatch with the same safe class
    for actual in mismatches {
        assert_eq!(
            validate_loader_route_identity(&expected, &actual),
            Err(SnapshotIdentityError::LoaderRoute)
        );
    }
}

// validate the six normal snapshot identity projections after schema checking
#[test]
fn validates_normal_snapshot_identity_and_rejects_each_mismatch() {
    let expected = about_match();
    let snapshot = about_snapshot();
    assert_eq!(
        validate_snapshot_identity(HostProfile::FerryFyi, &expected, &snapshot),
        Ok(())
    );
    let mismatches = [
        SnapshotIdentity {
            canonical_host: HostProfile::HowManyBoatsToday,
            ..snapshot
        },
        SnapshotIdentity {
            host_profile: HostProfile::HowManyBoatsToday,
            ..snapshot
        },
        SnapshotIdentity {
            canonical_path: "/privacy",
            ..snapshot
        },
        SnapshotIdentity {
            route_id: "privacy",
            ..snapshot
        },
        SnapshotIdentity {
            query_key: NormalizedQueryKey("date=2026-11-24"),
            ..snapshot
        },
        SnapshotIdentity {
            route_params_json: RouteParamsJson(r#"{"terminalSlug":"clinton"}"#),
            ..snapshot
        },
    ];
    // reject each independent snapshot mismatch with the same safe class
    for actual in mismatches {
        assert_eq!(
            validate_snapshot_identity(HostProfile::FerryFyi, &expected, &actual),
            Err(SnapshotIdentityError::SnapshotIdentity)
        );
    }
}

// preserve the sole status-host alias between public and loader route paths
#[test]
fn accepts_only_the_public_root_for_how_many_boats_today() {
    let expected = how_many_boats_today_match();
    assert_eq!(
        expected_snapshot_canonical_path(HostProfile::HowManyBoatsToday, &expected),
        "/"
    );
    let snapshot = SnapshotIdentity {
        canonical_host: HostProfile::HowManyBoatsToday,
        host_profile: HostProfile::HowManyBoatsToday,
        canonical_path: "/",
        route_id: "today",
        query_key: NormalizedQueryKey(""),
        route_params_json: RouteParamsJson("{}"),
    };
    assert_eq!(
        validate_snapshot_identity(HostProfile::HowManyBoatsToday, &expected, &snapshot),
        Ok(())
    );
    let loader_path_snapshot = SnapshotIdentity {
        canonical_path: "/today",
        ..snapshot
    };
    assert_eq!(
        validate_snapshot_identity(
            HostProfile::HowManyBoatsToday,
            &expected,
            &loader_path_snapshot,
        ),
        Err(SnapshotIdentityError::SnapshotIdentity)
    );
}

// retain JSON.stringify order sensitivity for normal snapshot route params
#[test]
fn route_param_json_comparison_remains_order_sensitive() {
    let expected = mate_schedule_match();
    let snapshot = SnapshotIdentity {
        canonical_host: HostProfile::FerryFyi,
        host_profile: HostProfile::FerryFyi,
        canonical_path: "/clinton/mukilteo/schedule",
        route_id: "mate-schedule",
        query_key: NormalizedQueryKey("date=2026-11-23"),
        route_params_json: RouteParamsJson(r#"{"mateSlug":"mukilteo","terminalSlug":"clinton"}"#),
    };
    assert_eq!(
        validate_snapshot_identity(HostProfile::FerryFyi, &expected, &snapshot),
        Err(SnapshotIdentityError::SnapshotIdentity)
    );
}

// validate the separate request-neutral 404 identity on both public hosts
#[test]
fn validates_the_exact_not_found_snapshot_projection() {
    let ferry = not_found_snapshot();
    assert_eq!(
        validate_not_found_snapshot_identity(HostProfile::FerryFyi, &ferry),
        Ok(())
    );
    let status_host = NotFoundSnapshotIdentity {
        canonical_host: HostProfile::HowManyBoatsToday,
        host_profile: HostProfile::HowManyBoatsToday,
        ..ferry
    };
    assert_eq!(
        validate_not_found_snapshot_identity(HostProfile::HowManyBoatsToday, &status_host),
        Ok(())
    );

    let mismatches = [
        NotFoundSnapshotIdentity {
            canonical_host: HostProfile::HowManyBoatsToday,
            ..ferry
        },
        NotFoundSnapshotIdentity {
            host_profile: HostProfile::HowManyBoatsToday,
            ..ferry
        },
        NotFoundSnapshotIdentity {
            canonical_path: "/missing",
            ..ferry
        },
        NotFoundSnapshotIdentity {
            route_id: "about",
            ..ferry
        },
        NotFoundSnapshotIdentity {
            query_key: NormalizedQueryKey("secret=canary"),
            ..ferry
        },
        NotFoundSnapshotIdentity {
            route_param_key_count: 1,
            ..ferry
        },
    ];
    // reject each independent 404 mismatch with the separate safe class
    for actual in mismatches {
        assert_eq!(
            validate_not_found_snapshot_identity(HostProfile::FerryFyi, &actual),
            Err(SnapshotIdentityError::NotFoundSnapshotIdentity)
        );
    }
}
