#![allow(dead_code)]

// use the same canonical routing module as the unified source graph
#[path = "../contract/ssr_routing_source.rs"]
pub mod contract;

mod document_cache;
mod query_policy;
mod route_match;
mod snapshot_identity;

use document_cache::HostProfile;
use query_policy::PublicQueryName;
use route_match::{
    CanonicalResolution, ParsedPublicUrl, PublicRouteMatch, StaticTerminalResolver,
    classify_public_route_pure, get_public_ssr_host_profile, match_public_ssr_route,
};
use snapshot_identity::{RouteKind, validate_loader_route_identity};

/// Builds one platform-parsed URL projection for the matcher.
fn url<'a>(hostname: &'a str, pathname: &'a str, raw_search: &'a str) -> ParsedPublicUrl<'a> {
    ParsedPublicUrl {
        hostname,
        pathname,
        raw_search,
    }
}

/// Extracts an eligible match or fails with the unexpected classification.
fn eligible(resolution: CanonicalResolution) -> PublicRouteMatch {
    match resolution {
        CanonicalResolution::Eligible(matched) => matched,
        other => panic!("expected eligible route, got {other:?}"),
    }
}

/// Extracts a redirect match and target or fails with the unexpected classification.
fn redirect(resolution: CanonicalResolution) -> (PublicRouteMatch, String) {
    match resolution {
        CanonicalResolution::Redirect {
            matched,
            redirect_to,
        } => (matched, redirect_to),
        other => panic!("expected redirect route, got {other:?}"),
    }
}

// normalize only the host profiles recognized by the canonical TypeScript adapter
#[test]
fn normalizes_supported_public_host_profiles() {
    assert_eq!(
        get_public_ssr_host_profile(Some(" FERRY.FYI.:4040 ")),
        Some(HostProfile::FerryFyi)
    );
    assert_eq!(
        get_public_ssr_host_profile(Some("localhost")),
        Some(HostProfile::FerryFyi)
    );
    assert_eq!(
        get_public_ssr_host_profile(Some("dev.ferry.fyi")),
        Some(HostProfile::FerryFyi)
    );
    assert_eq!(
        get_public_ssr_host_profile(Some("howmanyboats.today")),
        Some(HostProfile::HowManyBoatsToday)
    );
    assert_eq!(get_public_ssr_host_profile(Some("example.com")), None);
    assert_eq!(get_public_ssr_host_profile(None), None);
}

// keep private, unknown, manifest redirect, and eligible routes strictly separated
#[test]
fn classifies_request_neutral_route_families_before_rendering() {
    let resolver = Some(StaticTerminalResolver);
    let about = eligible(classify_public_route_pure(
        url("ferry.fyi", "/about", ""),
        resolver,
    ));
    assert_eq!(about.route.id, "about");
    assert_eq!(about.route.kind, RouteKind::Static);

    let private = classify_public_route_pure(
        url("ferry.fyi", "/callback", "?code=private-canary"),
        resolver,
    );
    assert!(matches!(private, CanonicalResolution::Private(_)));

    let missing = eligible(classify_public_route_pure(
        url("ferry.fyi", "/nope", "?secret=canary"),
        resolver,
    ));
    assert_eq!(missing.route.kind, RouteKind::NotFound);
    assert_eq!(missing.canonical_path, "/404");
    assert_eq!(missing.route_path, "/404");
    assert_eq!(missing.params_json, "{}");
    assert_eq!(missing.query.query_key().0, "");

    let (matched, target) = redirect(classify_public_route_pure(
        url("ferry.fyi", "/forecasting-explained", "?utm=canary"),
        resolver,
    ));
    assert_eq!(matched.route.kind, RouteKind::Redirect);
    assert_eq!(target, "/forecasting");
}

// canonicalize generated terminal aliases and retain only allowed query state
#[test]
fn redirects_aliases_and_legacy_terminal_ids_without_service_state() {
    let resolver = Some(StaticTerminalResolver);
    let (_, alias_target) = redirect(classify_public_route_pure(
        url("ferry.fyi", "/cli", "?utm=canary"),
        resolver,
    ));
    assert_eq!(alias_target, "/clinton");

    let cases = [
        ("/3/alerts", "", "/bainbridge/alerts"),
        ("/3/7/alerts", "", "/bainbridge/seattle/alerts"),
        ("/7/4/fare", "", "/seattle/bremerton/fare"),
        (
            "/7/3",
            "?date=2026-10-06&origin=canary",
            "/seattle/bainbridge?date=2026-10-06",
        ),
    ];
    // compare each source-canonical legacy redirect
    for (pathname, search, expected) in cases {
        let (_, target) = redirect(classify_public_route_pure(
            url("ferry.fyi", pathname, search),
            resolver,
        ));
        assert_eq!(target, expected);
    }

    let unknown_numeric = eligible(classify_public_route_pure(
        url("ferry.fyi", "/777/alerts", ""),
        resolver,
    ));
    assert_eq!(unknown_numeric.route.kind, RouteKind::NotFound);
}

// preserve the status host root alias and its redirect precedence
#[test]
fn keeps_the_status_host_on_one_public_root_identity() {
    let resolver = Some(StaticTerminalResolver);
    let root = eligible(classify_public_route_pure(
        url("howmanyboats.today", "/", "?utm=canary"),
        resolver,
    ));
    assert_eq!(root.route.id, "today");
    assert_eq!(root.canonical_path, "/");
    assert_eq!(root.route_path, "/today");

    let (_, today_target) = redirect(classify_public_route_pure(
        url("howmanyboats.today", "/today", "?utm=canary"),
        resolver,
    ));
    assert_eq!(today_target, "/");
    let (_, about_target) = redirect(classify_public_route_pure(
        url("howmanyboats.today", "/about", "?utm=canary"),
        resolver,
    ));
    assert_eq!(about_target, "https://ferry.fyi/about");

    let private = classify_public_route_pure(url("howmanyboats.today", "/account", ""), resolver);
    assert!(matches!(private, CanonicalResolution::Private(_)));
    let missing = eligible(classify_public_route_pure(
        url("howmanyboats.today", "/not-real", ""),
        resolver,
    ));
    assert_eq!(missing.route.kind, RouteKind::NotFound);
}

// distinguish missing resolver authority from a resolved unknown public path
#[test]
fn fails_closed_for_terminal_shapes_without_a_resolver() {
    assert!(match_public_ssr_route(url("ferry.fyi", "/clinton", ""), None).is_none());
    assert!(matches!(
        classify_public_route_pure(url("ferry.fyi", "/clinton", ""), None),
        CanonicalResolution::Unknown
    ));
    let missing = eligible(classify_public_route_pure(
        url("ferry.fyi", "/not/a/known/route", ""),
        None,
    ));
    assert_eq!(missing.route.kind, RouteKind::NotFound);
}

// reject malformed, encoded, and trailing-slash segments without path guessing
#[test]
fn preserves_malformed_and_raw_path_behavior() {
    let resolver = Some(StaticTerminalResolver);
    let malformed = ["/%63li", "/%ZZ", "/about/", "/ABOUT", "/clinton\\alerts"];
    // every malformed or noncanonical path becomes request-neutral not-found
    for pathname in malformed {
        let matched = eligible(classify_public_route_pure(
            url("ferry.fyi", pathname, ""),
            resolver,
        ));
        assert_eq!(matched.route.kind, RouteKind::NotFound, "{pathname}");
    }
    let (_, uppercase_alias) = redirect(classify_public_route_pure(
        url("ferry.fyi", "/CLI", ""),
        resolver,
    ));
    assert_eq!(uppercase_alias, "/clinton");
}

// preserve route-param insertion order and feed identity validation directly
#[test]
fn emits_source_ordered_route_param_json_and_identity() {
    let resolver = Some(StaticTerminalResolver);
    let mate = match_public_ssr_route(
        url("ferry.fyi", "/seattle/bainbridge", "?date=2026-11-23"),
        resolver,
    )
    .expect("mate route");
    assert_eq!(mate.route.id, "mate-schedule");
    assert_eq!(
        mate.params_json,
        r#"{"terminalSlug":"seattle","mateSlug":"bainbridge"}"#
    );
    assert_eq!(mate.query.value(PublicQueryName::Date), Some("2026-11-23"));
    assert_eq!(
        validate_loader_route_identity(&mate.identity(), &mate.identity()),
        Ok(())
    );

    let terminal_id =
        match_public_ssr_route(url("ferry.fyi", "/leaderboards/terminals/5", ""), resolver)
            .expect("leaderboard terminal route");
    assert_eq!(terminal_id.params_json, r#"{"terminalId":"5"}"#);
}

// apply the exact terminal-view mate-elision before pure-only eligibility
#[test]
fn redirects_explicit_mate_terminal_details_before_pure_return() {
    let (matched, target) = redirect(classify_public_route_pure(
        url(
            "ferry.fyi",
            "/seattle/bainbridge/terminal",
            "?tracking=canary",
        ),
        Some(StaticTerminalResolver),
    ));
    assert_eq!(matched.route.id, "mate-details");
    assert_eq!(target, "/seattle/terminal");
}

// retain repeated present query rejection without leaking it into cache identity
#[test]
fn carries_query_policy_outcomes_on_canonical_matches() {
    let matched = match_public_ssr_route(
        url("ferry.fyi", "/clinton", "?date=2026-11-23&date=2026-11-24"),
        Some(StaticTerminalResolver),
    )
    .expect("terminal schedule route");
    assert_eq!(matched.query.rejected, [PublicQueryName::Date]);
    assert_eq!(matched.query.query_key().0, "");
}
