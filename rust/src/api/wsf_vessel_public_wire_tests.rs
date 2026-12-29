use super::*;
use crate::{
    contract::{
        GpsDelayConfidence, GpsDelayDetails, GpsDelayDetailsSource, GpsDelaySignals, MapPoint,
    },
    jobs::{
        wsf_vessel_metadata_refresh::{WsfVerboseVessel, WsfVesselStatus, map_vessel_metadata},
        wsf_vessel_model_cache::WsfVesselModelCache,
        wsf_vessel_status_projection::{WsfVesselStatusInfo, WsfVesselStatusUpdate},
    },
};

/// Construct actual nullable and missing numeric metadata at the mapper boundary.
fn raw_metadata(next: bool) -> WsfVerboseVessel {
    use WsfVesselMetadataNumber::{Absent, Null, Value};
    WsfVerboseVessel {
        abbreviation: "FX".to_owned(),
        ada_accessible: true,
        ada_info: if next { None } else { Some(String::new()) },
        beam: "42 ft".to_owned(),
        car_deck_restroom: false,
        class_id: 1,
        elevator: true,
        horsepower: if next { Absent } else { Null },
        length: String::new(),
        main_cabin_galley: false,
        main_cabin_restroom: true,
        max_passenger_count: if next { Value(0.0) } else { Absent },
        public_wifi: false,
        regular_deck_space: if next { Value(0.0) } else { Null },
        speed_in_knots: if next { Absent } else { Null },
        status: WsfVesselStatus::InService,
        tall_deck_clearance: Value(0.0),
        tall_deck_space: if next { Value(0.0) } else { Absent },
        tonnage: Null,
        vessel_id: 74,
        vessel_name: if next { "Next" } else { "Fixture\n☃" }.to_owned(),
        year_built: Value(1972.0),
        year_rebuilt: if next { Value(0.0) } else { Null },
    }
}

/// Construct one source-order nested short status projection with false, null and zero.
fn short_status() -> WsfVesselStatusUpdate {
    use WsfOptionalNullable::{Null, Value};
    WsfVesselStatusUpdate {
        arriving_terminal_id: Null,
        departing_terminal_id: 0,
        departed_time: Null,
        departure_delta: Value(-0.0),
        scheduled_departure_time: 0.0,
        gps_delay: Value(GpsDelayDetails {
            confidence: GpsDelayConfidence::High,
            delay_seconds: -0.0,
            explanation: "fixture".to_owned(),
            signals: GpsDelaySignals {
                dock_delay_seconds: None,
                eta_delay_seconds: Some(0.0),
                progress: 0.25,
                scheduled_arrival_time: 100.0,
                scheduled_departure_time: 0.0,
            },
            source: GpsDelayDetailsSource::Gps,
        }),
        docked_time: Null,
        estimated_arrival_time: 0.0,
        heading: f64::NAN,
        id: "74".to_owned(),
        info: WsfVesselStatusInfo {
            ada: Value(String::new()),
            crossing: Null,
        },
        is_at_dock: false,
        location: MapPoint {
            latitude: 47.6,
            longitude: -122.3,
        },
        mmsi: Null,
        speed: 0.0,
        status_updated_at: 123,
        raw_source_status: None,
    }
}

/// Read the exact bytes emitted from the current same-object publication.
fn wire(vessel: &WsfVesselHandle) -> String {
    String::from_utf8(encode_wsf_vessel_public_wire(vessel).unwrap()).unwrap()
}

/// Name the actual held source service result for the differential trace.
fn result_label(result: &WsfPublicVesselWireResult) -> &'static str {
    match result {
        WsfPublicVesselWireResult::Available(_) => "available",
        WsfPublicVesselWireResult::Warming => "warming",
        WsfPublicVesselWireResult::NotFound => "not-found",
    }
}

/// Match actual metadata creation, short status and later metadata Object.assign bytes.
#[test]
fn actual_live_vessel_wire_preserves_source_presence_and_property_order() {
    let mut cache = WsfVesselModelCache::new();
    let created = cache
        .get_or_create_metadata(map_vessel_metadata(raw_metadata(false)))
        .unwrap();
    let vessel = created.vessel;
    assert!(created.was_created);
    assert!(vessel.public_vessel().is_err());
    let first = wire(&vessel);
    let fleet_initial =
        String::from_utf8(encode_wsf_vessel_snapshot_wire(&cache).unwrap()).unwrap();
    assert!(fleet_initial.starts_with("{\"sourceUpdatedAt\":null,"));
    let available = read_wsf_public_vessel_wire(&cache, "74", || {
        panic!("available vessel must not sample core readiness")
    })
    .unwrap();
    let warming = read_wsf_public_vessel_wire(&cache, "missing", || false).unwrap();
    let not_found = read_wsf_public_vessel_wire(&cache, "missing", || true).unwrap();
    assert_eq!(
        available,
        WsfPublicVesselWireResult::Available(first.as_bytes().to_vec())
    );
    assert_eq!(warming, WsfPublicVesselWireResult::Warming);
    assert_eq!(not_found, WsfPublicVesselWireResult::NotFound);
    assert!(first.contains("\"horsepower\":null"));
    assert!(first.contains("\"speed\":null"));
    assert!(first.contains("\"info\":{\"ada\":\"\"}"));
    assert!(!first.contains("passengerCapacity"));
    assert!(!first.contains("yearRebuilt"));

    cache.update_status(&vessel, short_status()).unwrap();
    cache.save(&vessel).unwrap();
    let status = wire(&vessel);
    assert!(!status.contains("arrivingTerminalId"));
    assert!(status.contains("\"departingTerminalId\":0"));
    assert!(status.contains("\"departedTime\":null"));
    assert!(status.contains("\"scheduledDepartureTime\":0"));
    assert!(status.contains("\"isAtDock\":false"));
    assert!(status.contains("\"heading\":null"));
    assert!(!status.contains("statusUpdatedAt"));

    cache
        .update_metadata(&vessel, map_vessel_metadata(raw_metadata(true)))
        .unwrap();
    cache.save(&vessel).unwrap();
    let next = wire(&vessel);
    assert!(vessel.same_object(&cache.get("74").unwrap()));
    assert!(!next.contains("horsepower"));
    assert!(!next.contains("\"speed\""));
    assert!(next.contains("\"yearRebuilt\":0"));
    assert!(next.contains("\"passengerCapacity\":0"));
    assert!(next.contains("\"info\":{}"));
    assert!(next.contains("\"departedTime\":null"));
    println!("TRACE [\"vessel-public-wire\",[{first:?},{status:?},{next:?}]]");

    // a later lower numeric ID is ordered ahead of the earlier created model
    let mut other_metadata = raw_metadata(false);
    other_metadata.vessel_id = 1;
    other_metadata.vessel_name = "Other".to_owned();
    other_metadata.public_wifi = true;
    let other = cache
        .get_or_create_metadata(map_vessel_metadata(other_metadata))
        .unwrap()
        .vessel;
    let fleet_after_add =
        String::from_utf8(encode_wsf_vessel_snapshot_wire(&cache).unwrap()).unwrap();
    assert!(fleet_after_add.starts_with("{\"sourceUpdatedAt\":0.123,\"vessels\":{\"1\":"));
    // a real zero freshness is finite and is not the source's missing-clock case
    let mut other_status = short_status();
    other_status.id = "1".to_owned();
    other_status.status_updated_at = 0;
    cache.update_status(&other, other_status).unwrap();
    cache.save(&other).unwrap();
    let fleet_zero = String::from_utf8(encode_wsf_vessel_snapshot_wire(&cache).unwrap()).unwrap();
    assert!(fleet_zero.starts_with("{\"sourceUpdatedAt\":0,\"vessels\":{\"1\":"));
    println!(
        "TRACE [\"vessel-fleet-wire\",[{fleet_initial:?},{fleet_after_add:?},{fleet_zero:?},{:?},{:?},{:?}]]",
        result_label(&available),
        result_label(&warming),
        result_label(&not_found)
    );
}
