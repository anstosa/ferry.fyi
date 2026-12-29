use super::*;
use crate::contract::{GpsDelayConfidence, GpsDelayDetailsSource, GpsDelaySignals, VesselInfo};
use crate::jobs::{
    wsf_vessel_metadata_refresh::{VesselMetadataRecord, WsfVesselMetadataNumber},
    wsf_vessel_model_cache::{WsfVesselModelCache, WsfVesselPublicField},
    wsf_vessel_status_projection::{WsfVesselStatusInfo, WsfVesselStatusUpdate},
};

/// build deliberately incomplete metadata that cannot become a public Vessel.
fn metadata(id: &str, name: &str) -> VesselMetadataRecord {
    VesselMetadataRecord {
        abbreviation: name.chars().take(3).collect(),
        beam: "78 feet".to_owned(),
        class_id: "6".to_owned(),
        has_car_deck_restroom: true,
        has_elevator: true,
        has_galley: true,
        has_restroom: true,
        has_wifi: true,
        horsepower: WsfVesselMetadataNumber::Absent,
        id: id.to_owned(),
        in_maintenance: false,
        in_service: true,
        info_ada: None,
        is_ada_accessible: true,
        length: "300 feet".to_owned(),
        max_clearance: WsfVesselMetadataNumber::Absent,
        name: name.to_owned(),
        passenger_capacity: WsfVesselMetadataNumber::Absent,
        speed: WsfVesselMetadataNumber::Absent,
        tall_vehicle_capacity: WsfVesselMetadataNumber::Absent,
        vessel_watch_url: String::new(),
        vehicle_capacity: 0.0,
        weight: WsfVesselMetadataNumber::Absent,
        year_built: WsfVesselMetadataNumber::Absent,
        year_rebuilt: WsfVesselMetadataNumber::Absent,
    }
}

/// build one status publication with explicit nulls and falsey present values.
fn null_and_zero_status(id: &str) -> WsfVesselStatusUpdate {
    WsfVesselStatusUpdate {
        arriving_terminal_id: WsfOptionalNullable::Null,
        departing_terminal_id: 0,
        departed_time: WsfOptionalNullable::Null,
        departure_delta: WsfOptionalNullable::Value(0.0),
        scheduled_departure_time: 0.0,
        gps_delay: WsfOptionalNullable::Null,
        docked_time: WsfOptionalNullable::Null,
        estimated_arrival_time: 0.0,
        heading: 0.0,
        id: id.to_owned(),
        is_at_dock: false,
        location: MapPoint {
            latitude: 0.0,
            longitude: 0.0,
        },
        mmsi: WsfOptionalNullable::Null,
        speed: 0.0,
        status_updated_at: 0,
        raw_source_status: None,
        info: WsfVesselStatusInfo {
            ada: WsfOptionalNullable::Absent,
            crossing: WsfOptionalNullable::Absent,
        },
    }
}

/// build one present GPS projection for current-publication checks.
fn gps_delay() -> GpsDelayDetails {
    GpsDelayDetails {
        confidence: GpsDelayConfidence::High,
        delay_seconds: 90.0,
        explanation: "current position".to_owned(),
        signals: GpsDelaySignals {
            dock_delay_seconds: Some(30.0),
            eta_delay_seconds: Some(60.0),
            progress: 0.5,
            scheduled_arrival_time: 1_800_003_600.0,
            scheduled_departure_time: 1_800_000_000.0,
        },
        source: GpsDelayDetailsSource::Gps,
    }
}

/// build one later status publication for retained-object freshness checks.
fn current_status(id: &str) -> WsfVesselStatusUpdate {
    WsfVesselStatusUpdate {
        arriving_terminal_id: WsfOptionalNullable::Value(8),
        departing_terminal_id: 7,
        departed_time: WsfOptionalNullable::Value(1_800_000_100.0),
        departure_delta: WsfOptionalNullable::Value(100.0),
        scheduled_departure_time: 1_800_000_000.0,
        gps_delay: WsfOptionalNullable::Value(gps_delay()),
        docked_time: WsfOptionalNullable::Value(1_800_003_690),
        estimated_arrival_time: 1_800_003_690.0,
        heading: 90.0,
        id: id.to_owned(),
        is_at_dock: true,
        location: MapPoint {
            latitude: 47.602,
            longitude: -122.339,
        },
        mmsi: WsfOptionalNullable::Value(366_000_001.0),
        speed: 18.0,
        status_updated_at: 1_800_000_200_000,
        raw_source_status: None,
        info: WsfVesselStatusInfo {
            ada: WsfOptionalNullable::Absent,
            crossing: WsfOptionalNullable::Value("GPS".to_owned()),
        },
    }
}

/// observe metadata-only and current same-object status without public projection.
#[test]
fn current_observation_tracks_same_object_metadata_and_status_publications() {
    let mut cache = WsfVesselModelCache::new();
    let created = cache
        .get_or_create_metadata(metadata("74", "Initial"))
        .expect("create retained Vessel");
    let retained = cache.get("74").expect("read retained Vessel");
    assert!(created.vessel.same_object(&retained));
    assert_eq!(
        retained
            .public_vessel()
            .expect_err("metadata is incomplete")
            .field,
        WsfVesselPublicField::Horsepower
    );

    let initial_publication = retained.publication();
    let initial = WsfLifecycleVesselObservation::current(&retained);
    assert_eq!(initial.id(), "74");
    assert_eq!(initial.name(), "Initial");
    assert_eq!(
        initial.id().as_ptr(),
        initial_publication.metadata.id.as_ptr()
    );
    assert_eq!(
        initial.name().as_ptr(),
        initial_publication.metadata.name.as_ptr()
    );
    assert_eq!(
        initial.arriving_terminal_id_state(),
        WsfOptionalNullable::Absent
    );
    assert_eq!(initial.is_at_dock_state(), WsfOptionalNullable::Absent);
    assert_eq!(initial.location_state(), WsfOptionalNullable::Absent);

    cache
        .update_metadata(&retained, metadata("74", "Current metadata"))
        .expect("update same Vessel metadata");
    cache
        .update_status(&retained, null_and_zero_status("74"))
        .expect("update same Vessel status");
    let falsey = WsfLifecycleVesselObservation::current(&retained);
    assert_eq!(falsey.name(), "Current metadata");
    assert_eq!(
        falsey.arriving_terminal_id_state(),
        WsfOptionalNullable::Null
    );
    assert_eq!(falsey.arriving_terminal_id(), None);
    assert_eq!(falsey.departing_terminal_id(), Some(0.0));
    assert_eq!(falsey.departed_time_state(), WsfOptionalNullable::Null);
    assert_eq!(falsey.docked_time_state(), WsfOptionalNullable::Null);
    assert_eq!(falsey.estimated_arrival_time(), Some(0.0));
    assert_eq!(falsey.gps_delay_state(), WsfOptionalNullable::Null);
    assert_eq!(falsey.is_at_dock(), Some(false));
    assert_eq!(
        falsey.location(),
        Some(&MapPoint {
            latitude: 0.0,
            longitude: 0.0,
        })
    );

    cache
        .update_status(&retained, current_status("74"))
        .expect("publish later status on same Vessel");
    let current_publication = retained.publication();
    let current = WsfLifecycleVesselObservation::current(&retained);
    assert_eq!(current.arriving_terminal_id(), Some(8.0));
    assert_eq!(current.departing_terminal_id(), Some(7.0));
    assert_eq!(current.departed_time(), Some(1_800_000_100.0));
    assert_eq!(current.docked_time(), Some(1_800_003_690.0));
    assert_eq!(current.estimated_arrival_time(), Some(1_800_003_690.0));
    assert_eq!(current.gps_delay(), Some(&gps_delay()));
    assert_eq!(current.is_at_dock(), Some(true));
    assert_eq!(
        current.location().expect("current location").latitude,
        47.602
    );
    assert!(std::ptr::eq(
        current.gps_delay().expect("current GPS delay"),
        current_publication
            .status
            .gps_delay
            .as_option()
            .expect("published GPS delay")
    ));
    assert!(std::ptr::eq(
        current.location().expect("current location"),
        current_publication
            .status
            .location
            .as_option()
            .expect("published location")
    ));
    assert_eq!(falsey.departing_terminal_id(), Some(0.0));
    assert_eq!(falsey.is_at_dock(), Some(false));
}

/// convert only lifecycle fields from a complete cached schedule Vessel.
#[test]
fn complete_contract_conversion_preserves_absent_and_falsey_fields() {
    let vessel = Vessel {
        abbreviation: "TES".to_owned(),
        arriving_terminal_id: None,
        departing_terminal_id: Some(0.0),
        beam: "78 feet".to_owned(),
        class_id: "6".to_owned(),
        departed_time: Some(0.0),
        departure_delta: None,
        scheduled_departure_time: None,
        gps_delay: None,
        docked_time: None,
        estimated_arrival_time: Some(0.0),
        has_car_deck_restroom: true,
        has_elevator: true,
        has_galley: true,
        has_restroom: true,
        has_wi_fi: true,
        heading: None,
        horsepower: 5_000.0,
        id: "74".to_owned(),
        in_maintenance: false,
        in_service: true,
        info: VesselInfo {
            ada: None,
            crossing: None,
        },
        is_ada_accessible: true,
        is_at_dock: Some(false),
        length: Some("300 feet".to_owned()),
        location: None,
        max_clearance: 15.5,
        mmsi: None,
        name: "Test Vessel".to_owned(),
        passenger_capacity: 1_200.0,
        speed: 0.0,
        tall_vehicle_capacity: 30.0,
        vessel_watch_url: String::new(),
        vehicle_capacity: 144.0,
        weight: 2_500.0,
        year_built: 1998.0,
        year_rebuilt: None,
    };

    let observation = WsfLifecycleVesselObservation::from_contract(&vessel);
    assert_eq!(observation.id(), "74");
    assert_eq!(observation.name(), "Test Vessel");
    assert_eq!(
        observation.arriving_terminal_id_state(),
        WsfOptionalNullable::Absent
    );
    assert_eq!(observation.departing_terminal_id(), Some(0.0));
    assert_eq!(observation.departed_time(), Some(0.0));
    assert_eq!(observation.docked_time_state(), WsfOptionalNullable::Absent);
    assert_eq!(observation.estimated_arrival_time(), Some(0.0));
    assert_eq!(observation.gps_delay_state(), WsfOptionalNullable::Absent);
    assert_eq!(observation.is_at_dock(), Some(false));
    assert_eq!(observation.location_state(), WsfOptionalNullable::Absent);
}
