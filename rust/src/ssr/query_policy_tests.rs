#![allow(dead_code)]

// use the same canonical routing module as the unified source graph
#[path = "../contract/ssr_routing_source.rs"]
pub mod contract;

mod document_cache;
mod query_policy;
mod snapshot_identity;

use document_cache::{
    CacheOutcome, DocumentCache, DocumentCacheKey, DocumentCacheRequest, DocumentKind, HostProfile,
};
use query_policy::{PublicQueryName, normalize_public_query};
use snapshot_identity::{
    RouteKind, RouteMatchIdentity, RouteParams, RouteParamsJson, SnapshotIdentity,
    SnapshotIdentityError, validate_snapshot_identity,
};

const ALL_QUERY_NAMES: [PublicQueryName; 8] = [
    PublicQueryName::Date,
    PublicQueryName::FareMode,
    PublicQueryName::FareVehicle,
    PublicQueryName::FareAdults,
    PublicQueryName::FareChildren,
    PublicQueryName::FareSeniors,
    PublicQueryName::FareDriver,
    PublicQueryName::FareLength,
];

/// Builds one dynamic cache key from the canonical normalized query adapter.
fn dynamic_key(normalized_query: &str) -> DocumentCacheKey {
    DocumentCacheKey {
        ad_fingerprint: None,
        canonical_path: "/clinton".to_owned(),
        host_profile: HostProfile::FerryFyi,
        kind: DocumentKind::Dynamic,
        normalized_query: normalized_query.to_owned(),
        refresh_window_id: Some("window-a".to_owned()),
    }
}

/// Builds one enabled persistent cache request.
fn request(key: &DocumentCacheKey) -> DocumentCacheRequest<'_> {
    DocumentCacheRequest {
        cache_enabled: true,
        enabled: true,
        key,
    }
}

// match Luxon's date-only validity and present-key rejection behavior
#[test]
fn normalizes_valid_dates_and_rejects_invalid_present_dates() {
    let accepted = ["0000-01-01", "2024-02-29", "9999-12-31"];
    // accept each canonical Gregorian date supported by the source policy
    for date in accepted {
        let query = normalize_public_query(&[PublicQueryName::Date], &format!("date={date}"));
        assert_eq!(query.value(PublicQueryName::Date), Some(date));
        assert!(query.rejected.is_empty());
        assert_eq!(query.query_key().0, format!("date={date}"));
    }
    let rejected = [
        "2026-02-29",
        "2026-00-01",
        "2026-13-01",
        "2026-01-00",
        "2026-01-32",
        "2026-1-01",
        "",
    ];
    // reject each present invalid value without placing it in the cache key
    for date in rejected {
        let query = normalize_public_query(&[PublicQueryName::Date], &format!("date={date}"));
        assert_eq!(query.values, []);
        assert_eq!(query.rejected, [PublicQueryName::Date]);
        assert_eq!(query.query_key().0, "");
    }
    let missing = normalize_public_query(&[PublicQueryName::Date], "tracking=canary");
    assert!(missing.values.is_empty());
    assert!(missing.rejected.is_empty());
}

// reproduce URLSearchParams decoding, repetition, and missing-value semantics
#[test]
fn applies_url_search_params_form_decoding_before_policy_checks() {
    let encoded = normalize_public_query(
        &[PublicQueryName::Date],
        "?d%61te=2026%2D11%2D23&&tracking=canary",
    );
    assert_eq!(encoded.value(PublicQueryName::Date), Some("2026-11-23"));
    assert_eq!(encoded.query_key().0, "date=2026-11-23");

    let repeated = normalize_public_query(
        &[PublicQueryName::Date],
        "date=2026-11-23&d%61te=2026-11-24",
    );
    assert_eq!(repeated.rejected, [PublicQueryName::Date]);
    assert!(repeated.values.is_empty());

    let malformed = ["date=2026-11-23+", "date=%E0%A4%A", "date=%ZZ", "date"];
    // decoded malformed, space-suffixed, and empty values remain present rejections
    for raw in malformed {
        let query = normalize_public_query(&[PublicQueryName::Date], raw);
        assert_eq!(query.rejected, [PublicQueryName::Date]);
        assert!(query.values.is_empty());
    }
}

// preserve every permitted fare rule and numeric String(Number(value)) normalization
#[test]
fn normalizes_permitted_fare_values_and_sorts_the_cache_key() {
    let allowed = [
        PublicQueryName::FareVehicle,
        PublicQueryName::FareMode,
        PublicQueryName::FareLength,
        PublicQueryName::FareAdults,
        PublicQueryName::FareChildren,
        PublicQueryName::FareSeniors,
        PublicQueryName::FareDriver,
        PublicQueryName::Date,
    ];
    let query = normalize_public_query(
        &allowed,
        "fareVehicle=tall-or-long&fareMode=walk-on&fareLength=00200&fareAdults=000&fareChildren=09&fareSeniors=99&fareDriver=senior&date=2026-11-23",
    );
    assert_eq!(query.value(PublicQueryName::FareLength), Some("200"));
    assert_eq!(query.value(PublicQueryName::FareAdults), Some("0"));
    assert_eq!(query.value(PublicQueryName::FareChildren), Some("9"));
    assert_eq!(query.value(PublicQueryName::FareSeniors), Some("99"));
    assert_eq!(
        query.query_key().0,
        "date=2026-11-23&fareAdults=0&fareChildren=9&fareDriver=senior&fareLength=200&fareMode=walk-on&fareSeniors=99&fareVehicle=tall-or-long"
    );
    assert!(query.rejected.is_empty());
}

// reject every fare enum or numeric value outside the canonical policy
#[test]
fn rejects_invalid_fare_values_without_alternate_coercion() {
    let cases = [
        (PublicQueryName::FareMode, "walk"),
        (PublicQueryName::FareVehicle, "long"),
        (PublicQueryName::FareDriver, "adult"),
        (PublicQueryName::FareLength, "0"),
        (PublicQueryName::FareLength, "201"),
        (PublicQueryName::FareLength, "+1"),
        (PublicQueryName::FareAdults, "100"),
        (PublicQueryName::FareChildren, "-1"),
        (PublicQueryName::FareSeniors, "1.5"),
    ];
    // exercise each invalid branch independently
    for (name, value) in cases {
        let query = normalize_public_query(&[name], &format!("{}={value}", name.as_str()));
        assert_eq!(query.rejected, [name]);
        assert!(query.values.is_empty());
    }
}

// keep routes with no allowed query keys request-neutral, including the status host route
#[test]
fn empty_route_policy_ignores_all_query_input() {
    let query = normalize_public_query(
        &[],
        "date=2026-11-23&date=2026-11-24&fareAdults=1&private=canary",
    );
    assert!(query.values.is_empty());
    assert!(query.rejected.is_empty());
    assert_eq!(query.query_key().0, "");
}

// feed the canonical query key into normal snapshot identity validation
#[test]
fn feeds_snapshot_identity_without_reencoding_the_query() {
    let query = normalize_public_query(&[PublicQueryName::Date], "date=2026%2D11%2D23");
    let expected = RouteMatchIdentity {
        canonical_path: "/clinton",
        route_path: "/clinton",
        route_id: "terminal-schedule",
        route_kind: RouteKind::Dynamic,
        route_pattern: "/:terminalSlug",
        query_key: query.query_key(),
        params: RouteParams {
            terminal_slug: Some("clinton"),
            ..RouteParams::default()
        },
        params_json: RouteParamsJson(r#"{"terminalSlug":"clinton"}"#),
    };
    let snapshot = SnapshotIdentity {
        canonical_host: HostProfile::FerryFyi,
        host_profile: HostProfile::FerryFyi,
        canonical_path: "/clinton",
        route_id: "terminal-schedule",
        query_key: query.query_key(),
        route_params_json: RouteParamsJson(r#"{"terminalSlug":"clinton"}"#),
    };
    assert_eq!(
        validate_snapshot_identity(HostProfile::FerryFyi, &expected, &snapshot),
        Ok(())
    );
    let changed_query = normalize_public_query(&[PublicQueryName::Date], "date=2026-11-24");
    let changed = SnapshotIdentity {
        query_key: changed_query.query_key(),
        ..snapshot
    };
    assert_eq!(
        validate_snapshot_identity(HostProfile::FerryFyi, &expected, &changed),
        Err(SnapshotIdentityError::SnapshotIdentity)
    );
}

// coalesce alternate raw encodings through one normalized document cache identity
#[test]
fn feeds_one_cache_identity_for_equivalent_raw_queries() {
    let encoded = normalize_public_query(&[PublicQueryName::Date], "date=2026%2D11%2D23");
    let literal = normalize_public_query(&[PublicQueryName::Date], "date=2026-11-23");
    assert_eq!(encoded.query_key(), literal.query_key());
    let cache = DocumentCache::default();
    let encoded_key = dynamic_key(encoded.query_key().0);
    let literal_key = dynamic_key(literal.query_key().0);
    let first = cache
        .get_or_create(
            request(&encoded_key),
            // render one canonical query document
            || Ok("canonical query document".to_owned()),
            None,
        )
        .expect("encoded query result");
    assert_eq!(first.outcome, CacheOutcome::Miss);
    let second = cache
        .get_or_create(
            request(&literal_key),
            // fail the assertion if normalization permits an unnecessary refill
            || Ok("unexpected refill".to_owned()),
            None,
        )
        .expect("literal query result");
    assert_eq!(second.outcome, CacheOutcome::Hit);
    assert_eq!(
        second.document.as_deref().map(String::as_str),
        Some("canonical query document")
    );
}

// keep the public enum synchronized with the complete source contract
#[test]
fn exposes_all_canonical_public_query_names() {
    assert_eq!(
        ALL_QUERY_NAMES.map(PublicQueryName::as_str),
        [
            "date",
            "fareMode",
            "fareVehicle",
            "fareAdults",
            "fareChildren",
            "fareSeniors",
            "fareDriver",
            "fareLength",
        ]
    );
}
