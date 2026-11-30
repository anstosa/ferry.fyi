//! Verify route-map vessel selection without mounting the public loader.

#![allow(dead_code)]
#![forbid(unsafe_code)]

mod snapshot_route_map_vessels;
mod snapshot_scalars;

use snapshot_route_map_vessels::*;
#[cfg(test)]
use std::cell::Cell;
use std::io::{self, BufRead};

const OBSERVED_MILLIS: i64 = 1_775_000_000_000;

/// Construct one privacy-reduced directory value.
fn vessel<'a>(id: &'a str, name: &'a str) -> RouteMapVesselInput<'a> {
    RouteMapVesselInput {
        abbreviation: name,
        heading: None,
        id,
        in_maintenance: false,
        in_service: true,
        is_at_dock: None,
        location: None,
        name,
        speed: 12.5,
    }
}

/// Construct one enumerable own directory entry.
fn entry<'a>(
    directory_key: &'a str,
    id: &'a str,
    name: &'a str,
) -> RouteMapVesselDirectoryEntry<'a> {
    RouteMapVesselDirectoryEntry {
        directory_key,
        vessel: vessel(id, name),
    }
}

/// Project one available schedule against a held directory.
fn available<'a>(
    ids: &'a [&'a str],
    directory: &'a [RouteMapVesselDirectoryEntry<'a>],
) -> Result<ProjectedRouteMapVesselsSource<'a>, RouteMapVesselsError<&'static str>> {
    project_route_map_vessels(
        RouteMapSchedule::Available {
            assigned_vessel_ids: ids,
        },
        OBSERVED_MILLIS,
        || Ok(directory),
    )
}

/// Integer property names precede ordinary keys while matching uses value IDs.
#[test]
fn orders_object_values_and_preserves_duplicate_ids() {
    let directory = [
        entry("B", "same", "B"),
        entry("20", "other", "twenty"),
        entry("2", "same", "two"),
        entry("01", "same", "leading"),
        entry("4294967295", "same", "sentinel"),
        entry("4294967294", "same", "max-index"),
    ];
    let result = available(&["same", "same", ""], &directory).expect("selected source");
    assert_eq!(result.outcome(), RouteMapVesselsOutcome::Value);
    assert_eq!(
        result
            .vessels()
            .iter()
            .map(|value| value.name)
            .collect::<Vec<_>>(),
        ["two", "max-index", "B", "leading", "sentinel"]
    );
    assert!(result.vessels().iter().all(|value| value.id == "same"));
}

/// Empty assigned IDs skip the directory instead of sampling unrelated state.
#[test]
fn skips_directory_without_truthy_assigned_ids() {
    let calls = Cell::new(0);
    let result = project_route_map_vessels(
        RouteMapSchedule::Available {
            assigned_vessel_ids: &["", ""],
        },
        OBSERVED_MILLIS,
        || -> Result<&[RouteMapVesselDirectoryEntry<'_>], &str> {
            calls.set(calls.get() + 1);
            Err("must not read")
        },
    )
    .expect("empty source");
    assert_eq!(calls.get(), 0);
    assert_eq!(result.outcome(), RouteMapVesselsOutcome::Empty);
    assert!(result.vessels().is_empty());
}

/// Every unavailable schedule status skips the directory and keeps its reason.
#[test]
fn preserves_unavailable_schedule_outcomes() {
    // check every unavailable source discriminator through the same closed seam
    for (schedule, expected) in [
        (
            RouteMapSchedule::NotFound,
            RouteMapVesselsOutcome::AuthoritativelyUnavailable,
        ),
        (
            RouteMapSchedule::Refreshing,
            RouteMapVesselsOutcome::Refreshing,
        ),
        (RouteMapSchedule::Warming, RouteMapVesselsOutcome::Warming),
    ] {
        let calls = Cell::new(0);
        let result = project_route_map_vessels(
            schedule,
            OBSERVED_MILLIS,
            || -> Result<&[RouteMapVesselDirectoryEntry<'_>], &str> {
                calls.set(calls.get() + 1);
                Err("must not read")
            },
        )
        .expect("unavailable source");
        assert_eq!(calls.get(), 0);
        assert_eq!(result.outcome(), expected);
    }
}

/// A nonempty assignment reads the directory once even when no value matches.
#[test]
fn reads_directory_once_for_nonempty_assignment() {
    let calls = Cell::new(0);
    let directory = [entry("wanted", "different", "Other")];
    let result = project_route_map_vessels(
        RouteMapSchedule::Available {
            assigned_vessel_ids: &["wanted"],
        },
        OBSERVED_MILLIS,
        || {
            calls.set(calls.get() + 1);
            Ok::<_, &str>(&directory)
        },
    )
    .expect("empty selection");
    assert_eq!(calls.get(), 1);
    assert_eq!(result.outcome(), RouteMapVesselsOutcome::Empty);
}

/// Explicit zero, false and point fields remain present while private fields are impossible.
#[test]
fn retains_present_optional_live_fields() {
    let mut selected = entry("directory-key", "assigned", "M/V \"東京\"");
    selected.vessel.heading = Some(0.0);
    selected.vessel.is_at_dock = Some(false);
    selected.vessel.location = Some(RouteMapPoint {
        latitude: 47.602,
        longitude: -122.338,
    });
    let directory = [selected];
    let result = available(&["assigned"], &directory).expect("selected source");
    let json = String::from_utf8(route_map_vessels_source_json(&result).unwrap()).unwrap();
    assert!(json.contains(r#""heading":0,"isAtDock":false"#));
    assert!(json.contains(r#""location":{"latitude":47.602,"longitude":-122.338}"#));
    assert!(!json.contains("directory-key"));
    assert!(!json.contains("gpsDelay"));
}

/// Duplicate directory keys are not a representable final JavaScript object state.
#[test]
fn rejects_duplicate_directory_keys() {
    let directory = [
        entry("same", "wanted", "first"),
        entry("same", "wanted", "second"),
    ];
    let result = available(&["wanted"], &directory);
    assert!(matches!(
        result,
        Err(RouteMapVesselsError::DuplicateDirectoryKey {
            first_index: 0,
            duplicate_index: 1
        })
    ));
}

/// Only selected finite public values cross the final snapshot boundary.
#[test]
fn rejects_selected_nonfinite_values_only() {
    let mut selected = entry("selected", "wanted", "selected");
    selected.vessel.heading = Some(f64::NAN);
    let mut unrelated = entry("unrelated", "other", "unrelated");
    unrelated.vessel.speed = f64::INFINITY;
    assert!(matches!(
        available(&["wanted"], &[selected, unrelated]),
        Err(RouteMapVesselsError::InvalidVesselNumber {
            directory_index: 0,
            field: RouteMapVesselNumberField::Heading
        })
    ));
    let clean_directory = [entry("selected", "wanted", "ok"), unrelated];
    let clean = available(&["wanted"], &clean_directory)
        .expect("unrelated invalid values are filtered first");
    assert_eq!(clean.vessels().len(), 1);
}

/// Invalid clocks and directory failures remain failures rather than public absence.
#[test]
fn propagates_boundary_failures() {
    let directory = [entry("selected", "wanted", "ok")];
    let invalid_clock = project_route_map_vessels(
        RouteMapSchedule::Available {
            assigned_vessel_ids: &["wanted"],
        },
        8_640_000_000_000_001,
        || Ok::<_, &str>(&directory),
    );
    assert!(matches!(
        invalid_clock,
        Err(RouteMapVesselsError::InvalidObservedAt)
    ));
    let failure = project_route_map_vessels(
        RouteMapSchedule::Available {
            assigned_vessel_ids: &["wanted"],
        },
        OBSERVED_MILLIS,
        || -> Result<&[RouteMapVesselDirectoryEntry<'_>], &str> { Err("directory") },
    );
    assert!(matches!(
        failure,
        Err(RouteMapVesselsError::Directory("directory"))
    ));
}

/// Produce one closed differential case for the Node oracle.
fn protocol_case(name: &str) -> String {
    let result = match name {
        "available-order" => {
            let mut b = entry("B", "assigned", "B");
            b.vessel.heading = Some(0.0);
            b.vessel.is_at_dock = Some(false);
            b.vessel.location = Some(RouteMapPoint {
                latitude: 47.602,
                longitude: -122.338,
            });
            let directory = [
                b,
                entry("20", "other", "twenty"),
                entry("2", "assigned", "two"),
                entry("01", "assigned", "leading"),
                entry("4294967295", "assigned", "sentinel"),
                entry("4294967294", "assigned", "max-index"),
            ];
            available(&["assigned", "assigned", ""], &directory)
                .map(|source| route_map_vessels_source_json(&source).unwrap())
        }
        "empty-ids" => {
            available(&["", ""], &[]).map(|source| route_map_vessels_source_json(&source).unwrap())
        }
        "no-match" => available(&["wanted"], &[entry("wanted", "other", "Other")])
            .map(|source| route_map_vessels_source_json(&source).unwrap()),
        "not-found" => project_route_map_vessels(
            RouteMapSchedule::NotFound,
            OBSERVED_MILLIS,
            || -> Result<&[RouteMapVesselDirectoryEntry<'_>], &str> { Err("must not read") },
        )
        .map(|source| route_map_vessels_source_json(&source).unwrap()),
        "refreshing" => project_route_map_vessels(
            RouteMapSchedule::Refreshing,
            OBSERVED_MILLIS,
            || -> Result<&[RouteMapVesselDirectoryEntry<'_>], &str> { Err("must not read") },
        )
        .map(|source| route_map_vessels_source_json(&source).unwrap()),
        "warming" => project_route_map_vessels(
            RouteMapSchedule::Warming,
            OBSERVED_MILLIS,
            || -> Result<&[RouteMapVesselDirectoryEntry<'_>], &str> { Err("must not read") },
        )
        .map(|source| route_map_vessels_source_json(&source).unwrap()),
        "unicode" => available(
            &["u"],
            &[entry("inherited-is-not-input", "u", "M/V \"東京\"   é")],
        )
        .map(|source| route_map_vessels_source_json(&source).unwrap()),
        "directory-error" => project_route_map_vessels(
            RouteMapSchedule::Available {
                assigned_vessel_ids: &["wanted"],
            },
            OBSERVED_MILLIS,
            || -> Result<&[RouteMapVesselDirectoryEntry<'_>], &str> { Err("directory") },
        )
        .map(|source| route_map_vessels_source_json(&source).unwrap()),
        _ => panic!("unknown case: {name}"),
    };
    match result {
        Ok(bytes) => String::from_utf8(bytes).expect("source JSON"),
        Err(RouteMapVesselsError::Directory("directory")) => "ERROR:directory".to_owned(),
        Err(error) => panic!("unexpected protocol error: {error:?}"),
    }
}

/// Serve exact case outputs to the isolated differential checker.
fn main() {
    // preserve the case order supplied by the Node input oracle
    for line in io::stdin().lock().lines() {
        let name = line.expect("case name");
        println!("{name}\t{}", protocol_case(&name));
    }
}
