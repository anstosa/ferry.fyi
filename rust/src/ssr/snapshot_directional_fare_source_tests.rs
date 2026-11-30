//! Exercise one held directional fare source against generated fare contracts.

// the standalone root mounts accepted pure dependencies without runtime wiring
#![allow(dead_code)]
// snapshot validation owns a private scalar module beside the public writer
#![allow(clippy::duplicate_mod)]
#![forbid(unsafe_code)]

mod admission;
mod canonical_resolver;
#[allow(unused_imports)]
#[path = "../contract/source_graph.rs"]
mod contract;
mod document_admission;
mod document_cache;
mod pacific_projection;
mod protocol;
mod query_policy;
mod route_match;
mod snapshot_camera_frames_projection;
mod snapshot_camera_frames_source;
mod snapshot_camera_route_sources;
mod snapshot_directional_fare_source;
mod snapshot_home;
mod snapshot_identity;
mod snapshot_json;
mod snapshot_scalars;
mod snapshot_schedule_projection;
mod snapshot_terminal_projection;
mod snapshot_today;
mod snapshot_today_document;
mod supervisor;

use contract::{
    FareCatalog, FareCatalogKind, FareDefaultRate, FareDefaultRateComparison, FareDefaultRateState,
    FareDefaultRates, FareFreshness, FareLineItem, FareNoFare, FareNoFareKind, FareTripRequest,
};
use snapshot_directional_fare_source::{
    DirectionalFareSourceError, DirectionalFareUnavailableReason, HeldDirectionalFare,
    project_directional_fare_source,
};
#[cfg(test)]
use snapshot_today_document::TodayDocumentError;
use std::io::{self, BufRead};

const OBSERVED_MILLIS: i64 = 1_775_000_000_000;

/// Construct one complete public freshness record.
fn freshness(fetched_at: f64) -> FareFreshness {
    FareFreshness {
        fetched_at,
        source_cache_flush_date: Some("flush-\u{2028}-one".to_owned()),
        valid_from: "2026-01-01".to_owned(),
        valid_through: "2026-12-31".to_owned(),
        policy_version: "policy-\u{2603}".to_owned(),
    }
}

/// Construct a catalog that retains provider numbers, strings, and request policy.
fn catalog(fetched_at: f64) -> FareCatalog {
    FareCatalog {
        collection_description: Some("Adults \"all\" \\ docks\n\u{96ea}".to_owned()),
        fares: vec![FareLineItem {
            amount: -12.75,
            category: "walk-on\u{0000}rider".to_owned(),
            direction_independent: false,
            id: -0.5,
            label: "Adult \u{1f6f3}".to_owned(),
        }],
        freshness: freshness(fetched_at),
        kind: FareCatalogKind::Catalog,
        request: FareTripRequest {
            arriving_terminal_id: "14".to_owned(),
            departing_terminal_id: "5".to_owned(),
            round_trip: true,
            trip_date: "2026-04-01".to_owned(),
        },
    }
}

/// Construct one no-fare outcome with nullable public strings intact.
fn no_fare(fetched_at: f64) -> FareNoFare {
    FareNoFare {
        freshness: freshness(fetched_at),
        kind: FareNoFareKind::NoFare,
        message: None,
        request: FareTripRequest {
            arriving_terminal_id: "14".to_owned(),
            departing_terminal_id: "5".to_owned(),
            round_trip: true,
            trip_date: "2026-04-01".to_owned(),
        },
        source_url: Some("https://example.test/fare?x=1&y=\u{96ea}".to_owned()),
    }
}

/// Construct default enrichment with independent nullable directional values.
fn default_rates() -> FareDefaultRates {
    FareDefaultRates {
        passenger: FareDefaultRateComparison {
            one_way: Some(FareDefaultRate {
                amount: 9.25,
                freshness: freshness(1_775_000_000.125),
                state: FareDefaultRateState::Current,
            }),
            round_trip: None,
        },
        standard_vehicle: FareDefaultRateComparison {
            one_way: Some(FareDefaultRate {
                amount: 0.0,
                freshness: freshness(1_775_000_001.0),
                state: FareDefaultRateState::NoFare,
            }),
            round_trip: Some(FareDefaultRate {
                amount: 30.5,
                freshness: freshness(1_775_000_002.0),
                state: FareDefaultRateState::Stale,
            }),
        },
    }
}

/// Project one case with the pinned Pacific edge offset used by the fixture.
fn project(held: HeldDirectionalFare<'_>) -> Result<Vec<u8>, DirectionalFareSourceError> {
    project_directional_fare_source(held, OBSERVED_MILLIS, |_| Ok(-420))
        .map(|source| source.into_json())
}

/// Normalize expected typed rejections into the line protocol used by the oracle.
fn protocol_result(result: Result<Vec<u8>, DirectionalFareSourceError>) -> String {
    match result {
        Ok(bytes) => String::from_utf8(bytes).expect("source bytes are utf-8"),
        Err(DirectionalFareSourceError::OperationalUnavailable) => "ERROR:fares".to_owned(),
        Err(_) => "ERROR:invalid-source-value".to_owned(),
    }
}

/// Render one closed source case without provider, cache, or clock effects.
fn render_case(name: &str) -> String {
    match name {
        "catalog-basic" => {
            let catalog = catalog(1_775_000_000.125);
            protocol_result(project(HeldDirectionalFare::Catalog {
                catalog: &catalog,
                default_rates: None,
            }))
        }
        "catalog-defaults" => {
            let catalog = catalog(1_775_000_000.125);
            let rates = default_rates();
            protocol_result(project(HeldDirectionalFare::Catalog {
                catalog: &catalog,
                default_rates: Some(&rates),
            }))
        }
        "no-fare-basic" => {
            let no_fare = no_fare(1_775_000_003.0);
            protocol_result(project(HeldDirectionalFare::NoFare {
                default_rates: None,
                no_fare: &no_fare,
            }))
        }
        "no-fare-defaults" => {
            let no_fare = no_fare(1_775_000_003.0);
            let rates = default_rates();
            protocol_result(project(HeldDirectionalFare::NoFare {
                default_rates: Some(&rates),
                no_fare: &no_fare,
            }))
        }
        "policy" => protocol_result(project(HeldDirectionalFare::Unavailable(
            DirectionalFareUnavailableReason::Policy,
        ))),
        "generation-race" => protocol_result(project(HeldDirectionalFare::Unavailable(
            DirectionalFareUnavailableReason::GenerationRace,
        ))),
        "invalid-request" => protocol_result(project(HeldDirectionalFare::Unavailable(
            DirectionalFareUnavailableReason::InvalidRequest,
        ))),
        "invalid-source" => protocol_result(project(HeldDirectionalFare::Unavailable(
            DirectionalFareUnavailableReason::InvalidSource,
        ))),
        "upstream-unavailable" => protocol_result(project(HeldDirectionalFare::Unavailable(
            DirectionalFareUnavailableReason::UpstreamUnavailable,
        ))),
        "fractional-submillisecond" => {
            let catalog = catalog(-0.0009);
            protocol_result(project(HeldDirectionalFare::Catalog {
                catalog: &catalog,
                default_rates: None,
            }))
        }
        "negative-fraction" => {
            let catalog = catalog(-0.9999);
            protocol_result(project(HeldDirectionalFare::Catalog {
                catalog: &catalog,
                default_rates: None,
            }))
        }
        "outside-timeclip" => {
            let catalog = catalog(8_640_000_000_000.001);
            protocol_result(project(HeldDirectionalFare::Catalog {
                catalog: &catalog,
                default_rates: None,
            }))
        }
        "pacific-lower-edge" => {
            let catalog = catalog(-8_640_000_000_000.0);
            protocol_result(project(HeldDirectionalFare::Catalog {
                catalog: &catalog,
                default_rates: None,
            }))
        }
        "pacific-upper-edge" => {
            let catalog = catalog(8_640_000_000_000.0);
            protocol_result(project(HeldDirectionalFare::Catalog {
                catalog: &catalog,
                default_rates: None,
            }))
        }
        "leap-date" => {
            let mut catalog = catalog(1_775_000_000.0);
            catalog.request.trip_date = "2000-02-29".to_owned();
            catalog.freshness.valid_from = "0000-02-29".to_owned();
            protocol_result(project(HeldDirectionalFare::Catalog {
                catalog: &catalog,
                default_rates: None,
            }))
        }
        "invalid-date" => {
            let mut catalog = catalog(1_775_000_000.0);
            catalog.request.trip_date = "1900-02-29".to_owned();
            protocol_result(project(HeldDirectionalFare::Catalog {
                catalog: &catalog,
                default_rates: None,
            }))
        }
        "invalid-real" => {
            let mut catalog = catalog(1_775_000_000.0);
            catalog.fares[0].amount = f64::NAN;
            protocol_result(project(HeldDirectionalFare::Catalog {
                catalog: &catalog,
                default_rates: None,
            }))
        }
        "invalid-negative-default" => {
            let catalog = catalog(1_775_000_000.0);
            let mut rates = default_rates();
            rates.passenger.one_way.as_mut().expect("rate").amount = -0.01;
            protocol_result(project(HeldDirectionalFare::Catalog {
                catalog: &catalog,
                default_rates: Some(&rates),
            }))
        }
        "invalid-no-fare-default" => {
            let catalog = catalog(1_775_000_000.0);
            let mut rates = default_rates();
            rates
                .standard_vehicle
                .one_way
                .as_mut()
                .expect("rate")
                .amount = 0.01;
            protocol_result(project(HeldDirectionalFare::Catalog {
                catalog: &catalog,
                default_rates: Some(&rates),
            }))
        }
        _ => panic!("unknown case: {name}"),
    }
}

/// Emit one exact source or typed rejection for each requested case.
fn main() {
    // preserve request order so the checker can compare line-for-line
    for line in io::stdin().lock().lines() {
        let line = line.expect("case line");
        println!("{}", render_case(&line));
    }
}

#[test]
fn exact_catalog_and_no_fare_shapes_preserve_optional_order() {
    let catalog = render_case("catalog-basic");
    assert!(catalog.starts_with(
        r#"{"outcome":"value","observedAt":"2026-03-31T23:33:20.000Z","sourceUpdatedAt":"2026-03-31T23:33:20.125Z","value":{"catalog":{"collectionDescription":"#
    ));
    assert!(catalog.ends_with(r#","state":"current"}}"#));
    assert!(!catalog.contains("defaultRates"));
    let no_fare = render_case("no-fare-defaults");
    let rates = no_fare.find(r#""defaultRates""#).expect("defaults");
    let held = no_fare.find(r#""noFare""#).expect("no fare");
    assert!(rates < held);
    assert!(no_fare.ends_with(r#","state":"no-fare"}}"#));
}

#[test]
fn policy_is_stable_but_every_operational_reason_rejects() {
    assert_eq!(
        render_case("policy"),
        r#"{"outcome":"authoritatively-unavailable","observedAt":"2026-03-31T23:33:20.000Z","reason":"not-published","sourceUpdatedAt":null}"#
    );
    // all exact service reasons share the retryable rejection boundary
    for reason in [
        "generation-race",
        "invalid-request",
        "invalid-source",
        "upstream-unavailable",
    ] {
        assert_eq!(render_case(reason), "ERROR:fares");
    }
}

#[test]
fn source_timestamp_matches_fractional_and_pacific_edge_semantics() {
    assert!(
        render_case("fractional-submillisecond")
            .contains(r#""sourceUpdatedAt":"1970-01-01T00:00:00.000Z""#)
    );
    assert!(
        render_case("negative-fraction")
            .contains(r#""sourceUpdatedAt":"1969-12-31T23:59:59.001Z""#)
    );
    assert!(render_case("outside-timeclip").contains(r#""sourceUpdatedAt":null"#));
    assert!(render_case("pacific-lower-edge").contains(r#""sourceUpdatedAt":null"#));
    assert!(
        render_case("pacific-upper-edge")
            .contains(r#""sourceUpdatedAt":"+275760-09-13T00:00:00.000Z""#)
    );
}

#[test]
fn malformed_held_values_fail_before_source_publication() {
    assert_ne!(render_case("leap-date"), "ERROR:invalid-source-value");
    // invalid calendars and real-number invariants share fail-closed publication
    for name in [
        "invalid-date",
        "invalid-real",
        "invalid-negative-default",
        "invalid-no-fare-default",
    ] {
        assert_eq!(render_case(name), "ERROR:invalid-source-value");
    }
}

#[test]
fn edge_timezone_lookup_is_typed_and_normal_values_skip_it() {
    let ordinary_catalog = catalog(1_775_000_000.0);
    let result = project_directional_fare_source(
        HeldDirectionalFare::Catalog {
            catalog: &ordinary_catalog,
            default_rates: None,
        },
        OBSERVED_MILLIS,
        |_| Err(TodayDocumentError::SourceTimezoneUnavailable),
    );
    assert!(result.is_ok());
    let edge_catalog = catalog(8_640_000_000_000.0);
    let result = project_directional_fare_source(
        HeldDirectionalFare::Catalog {
            catalog: &edge_catalog,
            default_rates: None,
        },
        OBSERVED_MILLIS,
        |_| Err(TodayDocumentError::SourceTimezoneUnavailable),
    );
    assert_eq!(
        result,
        Err(DirectionalFareSourceError::SourceTimestamp(
            TodayDocumentError::SourceTimezoneUnavailable
        ))
    );
}

#[test]
fn invalid_observation_clock_never_publishes_a_source() {
    let result = project_directional_fare_source(
        HeldDirectionalFare::Unavailable(DirectionalFareUnavailableReason::Policy),
        i64::MAX,
        |_| Ok(0),
    );
    assert_eq!(result, Err(DirectionalFareSourceError::InvalidObservedAt));
}
