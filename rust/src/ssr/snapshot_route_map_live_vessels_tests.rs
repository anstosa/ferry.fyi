use std::cell::Cell;

use crate::{
    contract::MapPoint,
    jobs::{
        wsf_short_refresh_json::WsfOptionalNullable,
        wsf_vessel_metadata_refresh::{VesselMetadataRecord, WsfVesselMetadataNumber},
        wsf_vessel_model_cache::{WsfVesselHandle, WsfVesselModelCache, WsfVesselModelCacheRead},
        wsf_vessel_status_projection::{WsfVesselStatusInfo, WsfVesselStatusUpdate},
    },
};

use super::super::snapshot_route_map_vessels::RouteMapVesselNumberField;
use super::*;

const OBSERVED_MILLIS: i64 = 1_775_000_000_000;

/// Construct one complete metadata publication with controlled speed presence.
fn metadata(id: &str, name: &str, speed: WsfVesselMetadataNumber) -> VesselMetadataRecord {
    VesselMetadataRecord {
        abbreviation: name.to_owned(),
        beam: "78 feet".to_owned(),
        class_id: "6".to_owned(),
        has_car_deck_restroom: true,
        has_elevator: true,
        has_galley: true,
        has_restroom: true,
        has_wifi: true,
        horsepower: WsfVesselMetadataNumber::Value(5_000.0),
        id: id.to_owned(),
        in_maintenance: false,
        in_service: true,
        info_ada: Some("private ADA".to_owned()),
        is_ada_accessible: true,
        length: "300 feet".to_owned(),
        max_clearance: WsfVesselMetadataNumber::Value(15.5),
        name: name.to_owned(),
        passenger_capacity: WsfVesselMetadataNumber::Value(1_200.0),
        speed,
        tall_vehicle_capacity: WsfVesselMetadataNumber::Value(30.0),
        vessel_watch_url: "https://private.example/vessel".to_owned(),
        vehicle_capacity: 144.0,
        weight: WsfVesselMetadataNumber::Value(2_500.0),
        year_built: WsfVesselMetadataNumber::Value(1998.0),
        year_rebuilt: WsfVesselMetadataNumber::Absent,
    }
}

/// Insert one current same-object model into the real WSF cache.
fn insert(
    cache: &mut WsfVesselModelCache,
    id: &str,
    name: &str,
    speed: WsfVesselMetadataNumber,
) -> WsfVesselHandle {
    cache
        .get_or_create_metadata(metadata(id, name, speed))
        .expect("insert live Vessel")
        .vessel
}

/// Construct one accepted short status publication with explicit false and zero.
fn status(id: &str, heading: f64, speed: f64) -> WsfVesselStatusUpdate {
    WsfVesselStatusUpdate {
        arriving_terminal_id: WsfOptionalNullable::Absent,
        departing_terminal_id: 7,
        departed_time: WsfOptionalNullable::Absent,
        departure_delta: WsfOptionalNullable::Absent,
        scheduled_departure_time: 0.0,
        gps_delay: WsfOptionalNullable::Absent,
        docked_time: WsfOptionalNullable::Absent,
        estimated_arrival_time: 0.0,
        heading,
        id: id.to_owned(),
        info: WsfVesselStatusInfo {
            ada: WsfOptionalNullable::Absent,
            crossing: WsfOptionalNullable::Value("private crossing".to_owned()),
        },
        is_at_dock: false,
        location: MapPoint {
            latitude: 47.602,
            longitude: -122.338,
        },
        mmsi: WsfOptionalNullable::Value(366_000_001.0),
        speed,
        status_updated_at: OBSERVED_MILLIS,
        raw_source_status: None,
    }
}

/// Apply one short publication through the cache's real mutation boundary.
fn publish_status(cache: &WsfVesselModelCache, vessel: &WsfVesselHandle, heading: f64, speed: f64) {
    cache
        .update_status(vessel, status(&vessel.id(), heading, speed))
        .expect("publish live status");
}

/// Encode one admitted cache read for focused assertions and protocol traces.
fn encode(
    cache: &WsfVesselModelCache,
    assigned_vessel_ids: &[&str],
) -> Result<String, RouteMapLiveVesselsError<&'static str>> {
    encode_route_map_live_vessels(
        RouteMapSchedule::Available {
            assigned_vessel_ids,
        },
        OBSERVED_MILLIS,
        || Ok(cache.read_view()),
    )
    .map(|bytes| String::from_utf8(bytes).expect("route-map source JSON"))
}

/// Current publications retain JavaScript own-key order and only public fields.
#[test]
fn projects_current_cache_publications_without_complete_vessels() {
    let mut cache = WsfVesselModelCache::new();
    let read = cache.read_view();
    let b = insert(&mut cache, "B", "B", WsfVesselMetadataNumber::Value(12.5));
    insert(
        &mut cache,
        "20",
        "twenty",
        WsfVesselMetadataNumber::Value(20.0),
    );
    insert(&mut cache, "2", "two", WsfVesselMetadataNumber::Value(2.0));
    insert(
        &mut cache,
        "01",
        "leading",
        WsfVesselMetadataNumber::Value(1.0),
    );
    insert(
        &mut cache,
        "4294967295",
        "sentinel",
        WsfVesselMetadataNumber::Value(15.0),
    );
    insert(
        &mut cache,
        "4294967294",
        "max-index",
        WsfVesselMetadataNumber::Value(14.0),
    );
    publish_status(&cache, &b, 0.0, 0.0);

    let json = encode_route_map_live_vessels(
        RouteMapSchedule::Available {
            assigned_vessel_ids: &["B", "2", "01", "4294967295", "4294967294"],
        },
        OBSERVED_MILLIS,
        || Ok::<_, &str>(read.clone()),
    )
    .map(|bytes| String::from_utf8(bytes).expect("route-map source JSON"))
    .expect("selected live vessels");
    assert!(json.contains(
        r#""value":[{"abbreviation":"two","id":"2","inMaintenance":false,"inService":true,"name":"two","speed":2},{"abbreviation":"max-index","id":"4294967294""#
    ));
    assert!(json.contains(
        r#"{"abbreviation":"B","id":"B","inMaintenance":false,"inService":true,"name":"B","speed":0,"heading":0,"isAtDock":false,"location":{"latitude":47.602,"longitude":-122.338}}"#
    ));
    assert!(!json.contains("private"));
    assert!(!json.contains("vesselWatchUrl"));
    assert!(!json.contains("mmsi"));
}

/// Unavailable schedules, empty IDs, and invalid clocks never read the cache.
#[test]
fn preserves_schedule_admission_before_cache_lookup() {
    // exercise every non-reading state through the same source closure
    for schedule in [
        RouteMapSchedule::NotFound,
        RouteMapSchedule::Refreshing,
        RouteMapSchedule::Warming,
        RouteMapSchedule::Available {
            assigned_vessel_ids: &["", ""],
        },
    ] {
        let reads = Cell::new(0);
        let result = encode_route_map_live_vessels(schedule, OBSERVED_MILLIS, || {
            reads.set(reads.get() + 1);
            Err::<WsfVesselModelCacheRead, _>("must not read")
        });
        assert!(result.is_ok());
        assert_eq!(reads.get(), 0);
    }
    let reads = Cell::new(0);
    let result = encode_route_map_live_vessels(
        RouteMapSchedule::Available {
            assigned_vessel_ids: &["selected"],
        },
        8_640_000_000_000_001,
        || {
            reads.set(reads.get() + 1);
            Err::<WsfVesselModelCacheRead, _>("must not read")
        },
    );
    assert!(matches!(
        result,
        Err(RouteMapLiveVesselsError::Projection(
            RouteMapVesselsError::InvalidObservedAt
        ))
    ));
    assert_eq!(reads.get(), 0);
}

/// Only selected records must satisfy required speed presence.
#[test]
fn filters_by_value_id_before_required_field_validation() {
    let mut cache = WsfVesselModelCache::new();
    insert(
        &mut cache,
        "2",
        "unrelated",
        WsfVesselMetadataNumber::Absent,
    );
    insert(
        &mut cache,
        "selected",
        "selected",
        WsfVesselMetadataNumber::Value(0.0),
    );
    assert!(encode(&cache, &["selected"]).is_ok());

    let absent = encode(&cache, &["2"]);
    assert!(matches!(
        absent,
        Err(RouteMapLiveVesselsError::InvalidRequiredField {
            cache_index: 0,
            field: RouteMapLiveVesselField::Speed,
            state: RouteMapLiveRequiredFieldState::Absent,
        })
    ));

    let mut null_cache = WsfVesselModelCache::new();
    insert(
        &mut null_cache,
        "null",
        "null",
        WsfVesselMetadataNumber::Null,
    );
    let null = encode(&null_cache, &["null"]);
    assert!(matches!(
        null,
        Err(RouteMapLiveVesselsError::InvalidRequiredField {
            cache_index: 0,
            field: RouteMapLiveVesselField::Speed,
            state: RouteMapLiveRequiredFieldState::Null,
        })
    ));
}

/// Explicit optional null remains distinct from valid source absence.
#[test]
fn rejects_optional_null_instead_of_collapsing_it_to_absence() {
    assert_eq!(
        optional_number::<()>(
            3,
            RouteMapLiveVesselField::Heading,
            &WsfOptionalNullable::Absent,
        ),
        Ok(None)
    );
    assert_eq!(
        optional_number::<()>(
            3,
            RouteMapLiveVesselField::Heading,
            &WsfOptionalNullable::Null,
        ),
        Err(RouteMapLiveVesselsError::InvalidNullField {
            cache_index: 3,
            field: RouteMapLiveVesselField::Heading,
        })
    );
    assert_eq!(
        optional_boolean::<()>(
            4,
            RouteMapLiveVesselField::IsAtDock,
            &WsfOptionalNullable::Null,
        ),
        Err(RouteMapLiveVesselsError::InvalidNullField {
            cache_index: 4,
            field: RouteMapLiveVesselField::IsAtDock,
        })
    );
    assert_eq!(
        optional_location::<()>(5, &WsfOptionalNullable::Null),
        Err(RouteMapLiveVesselsError::InvalidNullField {
            cache_index: 5,
            field: RouteMapLiveVesselField::Location,
        })
    );
}

/// Read failures remain failures and a selected nonfinite value stays an integrity error.
#[test]
fn preserves_source_and_projection_failures() {
    let reads = Cell::new(0);
    let source = encode_route_map_live_vessels(
        RouteMapSchedule::Available {
            assigned_vessel_ids: &["selected"],
        },
        OBSERVED_MILLIS,
        || {
            reads.set(reads.get() + 1);
            Err::<WsfVesselModelCacheRead, _>("source")
        },
    );
    assert_eq!(source, Err(RouteMapLiveVesselsError::Source("source")));
    assert_eq!(reads.get(), 1);

    let mut cache = WsfVesselModelCache::new();
    let selected = insert(
        &mut cache,
        "selected",
        "selected",
        WsfVesselMetadataNumber::Value(1.0),
    );
    publish_status(&cache, &selected, f64::NAN, 1.0);
    assert!(matches!(
        encode(&cache, &["selected"]),
        Err(RouteMapLiveVesselsError::Projection(
            RouteMapVesselsError::InvalidVesselNumber {
                directory_index: 0,
                field: RouteMapVesselNumberField::Heading,
            }
        ))
    ));
}

/// Narrowed selected values retain their original full-cache diagnostic index.
#[test]
fn preserves_full_cache_index_after_skipping_unrelated_publications() {
    let mut cache = WsfVesselModelCache::new();
    insert(
        &mut cache,
        "unrelated",
        "unrelated",
        WsfVesselMetadataNumber::Value(1.0),
    );
    let selected = insert(
        &mut cache,
        "selected",
        "selected",
        WsfVesselMetadataNumber::Value(1.0),
    );
    publish_status(&cache, &selected, f64::NAN, 1.0);
    assert!(matches!(
        encode(&cache, &["selected"]),
        Err(RouteMapLiveVesselsError::Projection(
            RouteMapVesselsError::InvalidVesselNumber {
                directory_index: 1,
                field: RouteMapVesselNumberField::Heading,
            }
        ))
    ));
}

/// Produce one exact result label for the source differential.
fn protocol_case(name: &str) -> String {
    let mut cache = WsfVesselModelCache::new();
    let result = match name {
        "available-order" => {
            let b = insert(&mut cache, "B", "B", WsfVesselMetadataNumber::Value(12.5));
            insert(
                &mut cache,
                "20",
                "twenty",
                WsfVesselMetadataNumber::Value(20.0),
            );
            insert(&mut cache, "2", "two", WsfVesselMetadataNumber::Value(2.0));
            insert(
                &mut cache,
                "01",
                "leading",
                WsfVesselMetadataNumber::Value(1.0),
            );
            insert(
                &mut cache,
                "4294967295",
                "sentinel",
                WsfVesselMetadataNumber::Value(15.0),
            );
            insert(
                &mut cache,
                "4294967294",
                "max-index",
                WsfVesselMetadataNumber::Value(14.0),
            );
            publish_status(&cache, &b, 0.0, 0.0);
            encode(&cache, &["B", "2", "01", "4294967295", "4294967294"])
        }
        "empty-ids" => encode(&cache, &["", ""]),
        "no-match" => {
            insert(
                &mut cache,
                "other",
                "Other",
                WsfVesselMetadataNumber::Value(1.0),
            );
            encode(&cache, &["wanted"])
        }
        "unrelated-absent-speed" => {
            insert(
                &mut cache,
                "2",
                "unrelated",
                WsfVesselMetadataNumber::Absent,
            );
            insert(
                &mut cache,
                "selected",
                "selected",
                WsfVesselMetadataNumber::Value(0.0),
            );
            encode(&cache, &["selected"])
        }
        "unicode" => {
            insert(
                &mut cache,
                "u",
                "M/V \"東京\"   é",
                WsfVesselMetadataNumber::Value(12.5),
            );
            encode(&cache, &["u"])
        }
        "absent-speed" => {
            insert(
                &mut cache,
                "missing",
                "missing",
                WsfVesselMetadataNumber::Absent,
            );
            encode(&cache, &["missing"])
        }
        "null-speed" => {
            insert(&mut cache, "null", "null", WsfVesselMetadataNumber::Null);
            encode(&cache, &["null"])
        }
        "nonfinite-heading" => {
            let vessel = insert(
                &mut cache,
                "bad",
                "bad",
                WsfVesselMetadataNumber::Value(1.0),
            );
            publish_status(&cache, &vessel, f64::NAN, 1.0);
            encode(&cache, &["bad"])
        }
        "null-heading" => optional_number::<&str>(
            0,
            RouteMapLiveVesselField::Heading,
            &WsfOptionalNullable::Null,
        )
        .map(|_| String::new()),
        "null-is-at-dock" => optional_boolean::<&str>(
            0,
            RouteMapLiveVesselField::IsAtDock,
            &WsfOptionalNullable::Null,
        )
        .map(|_| String::new()),
        "null-location" => {
            optional_location::<&str>(0, &WsfOptionalNullable::Null).map(|_| String::new())
        }
        "not-found" => {
            encode_route_map_live_vessels(RouteMapSchedule::NotFound, OBSERVED_MILLIS, || {
                Err::<WsfVesselModelCacheRead, _>("must not read")
            })
            .map(|bytes| String::from_utf8(bytes).expect("route-map source JSON"))
        }
        "refreshing" => {
            encode_route_map_live_vessels(RouteMapSchedule::Refreshing, OBSERVED_MILLIS, || {
                Err::<WsfVesselModelCacheRead, _>("must not read")
            })
            .map(|bytes| String::from_utf8(bytes).expect("route-map source JSON"))
        }
        "warming" => {
            encode_route_map_live_vessels(RouteMapSchedule::Warming, OBSERVED_MILLIS, || {
                Err::<WsfVesselModelCacheRead, _>("must not read")
            })
            .map(|bytes| String::from_utf8(bytes).expect("route-map source JSON"))
        }
        "source-error" => encode_route_map_live_vessels(
            RouteMapSchedule::Available {
                assigned_vessel_ids: &["selected"],
            },
            OBSERVED_MILLIS,
            || Err::<WsfVesselModelCacheRead, _>("source"),
        )
        .map(|bytes| String::from_utf8(bytes).expect("route-map source JSON")),
        _ => panic!("unknown value case: {name}"),
    };
    // collapse typed failures only into the exact source-validator categories
    match result {
        Ok(json) => json,
        Err(RouteMapLiveVesselsError::InvalidRequiredField { .. }) => {
            "ERROR:invalid-vessel".to_owned()
        }
        Err(RouteMapLiveVesselsError::InvalidNullField { .. }) => "ERROR:invalid-vessel".to_owned(),
        Err(RouteMapLiveVesselsError::Projection(RouteMapVesselsError::InvalidVesselNumber {
            ..
        })) => "ERROR:invalid-vessel".to_owned(),
        Err(RouteMapLiveVesselsError::Source("source")) => "ERROR:source".to_owned(),
        Err(error) => panic!("unexpected protocol error: {error:?}"),
    }
}

/// Emit stable exact-source observations for the volatile Node comparison.
#[test]
fn actual_typescript_protocol_trace() {
    // preserve the oracle's reviewed case order in test output
    for name in [
        "available-order",
        "empty-ids",
        "no-match",
        "unrelated-absent-speed",
        "unicode",
        "absent-speed",
        "null-speed",
        "nonfinite-heading",
        "null-heading",
        "null-is-at-dock",
        "null-location",
        "not-found",
        "refreshing",
        "warming",
        "source-error",
    ] {
        println!("LIVE-SSR\t{name}\t{}", protocol_case(name));
    }
}
