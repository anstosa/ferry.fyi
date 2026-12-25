#![allow(dead_code)]

// the standalone root mounts the canonical generated ad contract
#[allow(unused_imports)]
#[path = "../contract/source_graph.rs"]
mod contract;

mod document_cache;
mod protocol;
mod query_policy;
mod route_match;
mod snapshot_fixed_routes;
mod snapshot_identity;
mod snapshot_json;

use document_cache::HostProfile;
use route_match::{PublicSsrSourceKey, ROUTES, RouteDefinition};
use snapshot_fixed_routes::{
    FixedEditorial, FixedRouteSnapshotError, FixedSnapshotRoute, produce_fixed_route_snapshot,
};

const EDITORIAL_ROUTES: &[(&str, &str)] = &[
    ("about", "/about"),
    ("data-sources", "/data-sources"),
    ("install", "/install"),
    ("privacy", "/privacy"),
    ("forecasting", "/forecasting"),
    ("support", "/support"),
    ("supporter", "/supporter"),
    ("terms", "/terms"),
];

/// select one generated route definition by its canonical id.
fn route(id: &str) -> &'static RouteDefinition {
    ROUTES
        .iter()
        .find(|route| route.id == id)
        .expect("generated route")
}

/// construct ordinary release-owned ticket metadata.
fn editorial() -> FixedEditorial<'static> {
    FixedEditorial {
        content_revision: "revision",
        published_at: Some("2026-07-28T00:00:00.000Z"),
        version: "release",
    }
}

/// borrow validated output as UTF-8 for direct field assertions.
fn json(snapshot: &snapshot_fixed_routes::FixedRouteSnapshot) -> &str {
    std::str::from_utf8(snapshot.snapshot_json()).expect("validated UTF-8 snapshot")
}

/// request-neutral 404 bytes retain no requested path, query, params, or sources.
#[test]
fn produces_neutral_not_found_for_both_public_hosts() {
    // the neutral branch is canonical on either public host profile
    for (host, expected) in [
        (HostProfile::FerryFyi, "ferry.fyi"),
        (HostProfile::HowManyBoatsToday, "howmanyboats.today"),
    ] {
        let snapshot = produce_fixed_route_snapshot(route("unknown-public-path"), host, -1, None)
            .expect("not-found snapshot");
        assert_eq!(snapshot.route(), FixedSnapshotRoute::NotFound);
        let output = json(&snapshot);
        assert!(output.contains(&format!(r#""canonicalHost":"{expected}""#)));
        assert!(output.contains(r#""canonicalPath":"/404""#));
        assert!(output.contains(r#""normalizedUrl":{"path":"/404","query":{}}"#));
        assert!(output.contains(r#""renderedAt":"1969-12-31T23:59:59.999Z""#));
        assert!(
            output.contains(r#""routeId":"unknown-public-path","routeParams":{},"sources":{}"#)
        );
        assert!(!output.contains("not-a-public-route"));
    }
}

/// the private erasure route never produces an anonymous snapshot.
#[test]
fn excludes_private_erasure_route() {
    assert_eq!(
        route("ticket-email-erase").kind,
        snapshot_identity::RouteKind::Private
    );
    assert!(route("ticket-email-erase").required_sources.is_empty());
    assert!(
        produce_fixed_route_snapshot(route("ticket-email-erase"), HostProfile::FerryFyi, 0, None)
            .is_err()
    );
}

/// ticket bytes carry only release editorial fields and the canonical guidance constant.
#[test]
fn produces_ticket_guidance_with_exact_json_escaping() {
    let snapshot = produce_fixed_route_snapshot(
        route("tickets"),
        HostProfile::FerryFyi,
        1_775_000_000_000,
        Some(FixedEditorial {
            content_revision: "rev\n\"\\é",
            published_at: None,
            version: "v\t雪",
        }),
    )
    .expect("ticket snapshot");
    assert_eq!(snapshot.route(), FixedSnapshotRoute::Tickets);
    let output = json(&snapshot);
    assert!(output.contains(r#""contentRevision":"rev\n\"\\é""#));
    assert!(output.contains(r#""publishedAt":null,"version":"v\t雪""#));
    assert!(output.contains(
        r#""capabilities":{"barcodeScanner":"available","savedTickets":"after-hydration","ticketLookup":"after-hydration"}"#
    ));
    assert!(output.contains(
        r#""guidance":{"body":"Sign in after the page loads to look up and save eligible tickets.","title":"Ferry tickets"}"#
    ));
}

/// produce every canonical editorial-only static route from one wire emitter.
#[test]
fn produces_all_editorial_only_static_routes() {
    // every current editorial route shares the same source schema
    for &(route_id, path) in EDITORIAL_ROUTES {
        let snapshot = produce_fixed_route_snapshot(
            route(route_id),
            HostProfile::FerryFyi,
            1_775_000_000_000,
            Some(editorial()),
        )
        .expect("editorial snapshot");
        assert_eq!(snapshot.route(), FixedSnapshotRoute::Editorial);
        let output = json(&snapshot);
        assert!(output.contains(&format!(r#""canonicalPath":"{path}""#)));
        assert!(output.contains(&format!(r#""routeId":"{route_id}""#)));
        assert!(output.contains(r#""sources":{"editorial":{"outcome":"value""#));
        assert!(output.contains(r#""contentRevision":"revision""#));
        assert!(!output.contains("ticketGuidance"));
    }
}

/// unsupported route, source, host, and editorial combinations fail before output.
#[test]
fn rejects_every_unsupported_fixed_route_combination() {
    assert_eq!(
        produce_fixed_route_snapshot(route("home"), HostProfile::FerryFyi, 0, Some(editorial())),
        Err(FixedRouteSnapshotError::UnsupportedRoute)
    );
    assert_eq!(
        produce_fixed_route_snapshot(route("tickets"), HostProfile::HowManyBoatsToday, 0, None),
        Err(FixedRouteSnapshotError::UnsupportedHost)
    );
    assert_eq!(
        produce_fixed_route_snapshot(
            route("about"),
            HostProfile::HowManyBoatsToday,
            0,
            Some(editorial())
        ),
        Err(FixedRouteSnapshotError::UnsupportedHost)
    );
    assert_eq!(
        produce_fixed_route_snapshot(route("tickets"), HostProfile::FerryFyi, 0, None),
        Err(FixedRouteSnapshotError::MissingEditorial)
    );
    assert_eq!(
        produce_fixed_route_snapshot(route("about"), HostProfile::FerryFyi, 0, None),
        Err(FixedRouteSnapshotError::MissingEditorial)
    );
    assert_eq!(
        produce_fixed_route_snapshot(
            route("unknown-public-path"),
            HostProfile::FerryFyi,
            0,
            Some(editorial())
        ),
        Err(FixedRouteSnapshotError::UnexpectedEditorial)
    );

    let wrong_sources = RouteDefinition {
        required_sources: &[PublicSsrSourceKey::Editorial],
        ..*route("tickets")
    };
    assert_eq!(
        produce_fixed_route_snapshot(&wrong_sources, HostProfile::FerryFyi, 0, Some(editorial())),
        Err(FixedRouteSnapshotError::UnsupportedSources)
    );

    let editorial_wrong_sources = RouteDefinition {
        required_sources: &[
            PublicSsrSourceKey::Editorial,
            PublicSsrSourceKey::TicketGuidance,
        ],
        ..*route("about")
    };
    assert_eq!(
        produce_fixed_route_snapshot(
            &editorial_wrong_sources,
            HostProfile::FerryFyi,
            0,
            Some(editorial())
        ),
        Err(FixedRouteSnapshotError::UnsupportedSources)
    );

    let missing_neutral_status = RouteDefinition {
        status_metadata: None,
        ..*route("unknown-public-path")
    };
    assert_eq!(
        produce_fixed_route_snapshot(&missing_neutral_status, HostProfile::FerryFyi, 0, None),
        Err(FixedRouteSnapshotError::InvalidRoutePolicy)
    );

    let unexpected_editorial_status = RouteDefinition {
        status_metadata: route("about").ferry_metadata,
        ..*route("about")
    };
    assert_eq!(
        produce_fixed_route_snapshot(
            &unexpected_editorial_status,
            HostProfile::FerryFyi,
            0,
            Some(editorial())
        ),
        Err(FixedRouteSnapshotError::InvalidRoutePolicy)
    );

    let wrong_policy = RouteDefinition {
        path: "/wrong",
        ..*route("tickets")
    };
    assert_eq!(
        produce_fixed_route_snapshot(&wrong_policy, HostProfile::FerryFyi, 0, Some(editorial())),
        Err(FixedRouteSnapshotError::InvalidRoutePolicy)
    );
}

/// invalid clocks and release timestamps cannot escape the complete schema scanner.
#[test]
fn rejects_invalid_clock_and_editorial_timestamp() {
    assert_eq!(
        produce_fixed_route_snapshot(
            route("unknown-public-path"),
            HostProfile::FerryFyi,
            8_640_000_000_000_001,
            None
        ),
        Err(FixedRouteSnapshotError::ClockOutOfRange)
    );
    assert_eq!(
        produce_fixed_route_snapshot(
            route("tickets"),
            HostProfile::FerryFyi,
            0,
            Some(FixedEditorial {
                published_at: Some("not-an-iso-timestamp"),
                ..editorial()
            })
        ),
        Err(FixedRouteSnapshotError::GeneratedSnapshotInvalid)
    );
}

/// oversized release fields are rejected before a renderer-sized allocation.
#[test]
fn rejects_oversized_editorial_before_generation() {
    let oversized = "x".repeat(protocol::SSR_RENDERER_MAX_FRAME_BYTES);
    assert_eq!(
        produce_fixed_route_snapshot(
            route("tickets"),
            HostProfile::FerryFyi,
            0,
            Some(FixedEditorial {
                content_revision: &oversized,
                published_at: None,
                version: "release",
            })
        ),
        Err(FixedRouteSnapshotError::InputTooLarge)
    );
}
