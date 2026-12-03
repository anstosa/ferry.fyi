#![allow(dead_code)]

// use the same canonical routing module as the unified source graph
#[path = "../contract/ssr_routing_source.rs"]
pub mod contract;

mod canonical_resolver;
mod document_admission;
mod document_cache;
mod document_cache_fill;
mod pacific_projection;
mod query_policy;
mod refresh_window;
mod route_match;
mod snapshot_generation;
mod snapshot_identity;

use document_cache_fill::RefreshWindowClass;
use refresh_window::{
    PacificRefreshWindowError, REVIEWED_END_MILLIS, REVIEWED_START_MILLIS,
    resolve_pacific_refresh_window,
};

/// assert one exact canonical window projection
fn assert_window(
    epoch_millis: i64,
    classification: RefreshWindowClass,
    id: &str,
    start_millis: i64,
    end_millis: i64,
) {
    let actual = resolve_pacific_refresh_window(epoch_millis).expect("reviewed epoch");
    assert_eq!(actual.cache_window.classification, classification);
    assert_eq!(actual.cache_window.id, id);
    assert_eq!(actual.start_millis, start_millis);
    assert_eq!(actual.end_millis, end_millis);
}

/// summer boundaries change exactly at local 03:00 and 15:00
#[test]
fn resolves_summer_boundary_milliseconds() {
    let cases = [
        (
            1_785_232_799_999,
            RefreshWindowClass::Afternoon1500,
            "2026-07-27T15:00",
            1_785_189_600_000,
            1_785_232_800_000,
        ),
        (
            1_785_232_800_000,
            RefreshWindowClass::Morning0300,
            "2026-07-28T03:00",
            1_785_232_800_000,
            1_785_276_000_000,
        ),
        (
            1_785_275_999_999,
            RefreshWindowClass::Morning0300,
            "2026-07-28T03:00",
            1_785_232_800_000,
            1_785_276_000_000,
        ),
        (
            1_785_276_000_000,
            RefreshWindowClass::Afternoon1500,
            "2026-07-28T15:00",
            1_785_276_000_000,
            1_785_319_200_000,
        ),
    ];
    // compare both sides of each local boundary
    for (epoch, classification, id, start, end) in cases {
        assert_window(epoch, classification, id, start, end);
    }
}

/// winter boundaries retain the standard-time UTC offset
#[test]
fn resolves_winter_standard_time_boundaries() {
    assert_window(
        1_768_474_799_999,
        RefreshWindowClass::Afternoon1500,
        "2026-01-14T15:00",
        1_768_431_600_000,
        1_768_474_800_000,
    );
    assert_window(
        1_768_474_800_000,
        RefreshWindowClass::Morning0300,
        "2026-01-15T03:00",
        1_768_474_800_000,
        1_768_518_000_000,
    );
}

/// spring-forward produces the exact eleven-hour prior-afternoon window
#[test]
fn resolves_spring_forward_gap() {
    assert_window(
        1_772_963_999_999,
        RefreshWindowClass::Afternoon1500,
        "2026-03-07T15:00",
        1_772_924_400_000,
        1_772_964_000_000,
    );
    assert_window(
        1_772_964_000_000,
        RefreshWindowClass::Morning0300,
        "2026-03-08T03:00",
        1_772_964_000_000,
        1_773_007_200_000,
    );
}

/// fall-back keeps both repeated 01:00 hours in the same thirteen-hour window
#[test]
fn resolves_fall_back_fold() {
    let cases = [1_793_523_599_999, 1_793_523_600_000, 1_793_530_799_999];
    // both sides of the UTC transition remain before local 03:00
    for epoch in cases {
        assert_window(
            epoch,
            RefreshWindowClass::Afternoon1500,
            "2026-10-31T15:00",
            1_793_484_000_000,
            1_793_530_800_000,
        );
    }
    assert_window(
        1_793_530_800_000,
        RefreshWindowClass::Morning0300,
        "2026-11-01T03:00",
        1_793_530_800_000,
        1_793_574_000_000,
    );
}

/// the reviewed range accepts both edges and rejects every exterior instant
#[test]
fn enforces_the_reviewed_tzif_range() {
    assert_window(
        REVIEWED_START_MILLIS,
        RefreshWindowClass::Afternoon1500,
        "1999-12-31T15:00",
        946_681_200_000,
        946_724_400_000,
    );
    assert_window(
        REVIEWED_END_MILLIS - 1,
        RefreshWindowClass::Afternoon1500,
        "2037-12-31T15:00",
        2_145_913_200_000,
        2_145_956_400_000,
    );
    assert_eq!(
        resolve_pacific_refresh_window(REVIEWED_START_MILLIS - 1),
        Err(PacificRefreshWindowError::OutsideReviewedRange)
    );
    assert_eq!(
        resolve_pacific_refresh_window(REVIEWED_END_MILLIS),
        Err(PacificRefreshWindowError::OutsideReviewedRange)
    );
}
