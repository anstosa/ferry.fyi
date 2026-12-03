use crate::jobs::{
    wsf_vessel_metadata_refresh::{VesselMetadataRecord, WsfVesselMetadataNumber},
    wsf_vessel_model_cache::WsfVesselModelCache,
};

use super::super::{
    snapshot_route_map_loader::{RouteMapVesselDirectoryRead, RouteMapVesselProjectionInvalid},
    snapshot_route_map_vessels::{RouteMapSchedule, RouteMapVesselsOutcome},
};

const OBSERVED_MILLIS: i64 = 1_775_000_000_000;

/// Construct the complete retained metadata needed by the actual cache owner.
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

/// The route-map loader port receives a typed selected source from the current cache view.
#[test]
fn projects_current_cache_through_loader_port() {
    let mut cache = WsfVesselModelCache::new();
    cache
        .get_or_create_metadata(metadata(
            "unrelated",
            "private unrelated",
            WsfVesselMetadataNumber::Absent,
        ))
        .expect("unrelated Vessel");
    cache
        .get_or_create_metadata(metadata(
            "selected",
            "Selected",
            WsfVesselMetadataNumber::Value(12.5),
        ))
        .expect("selected Vessel");
    let read = cache.read_view();
    read.with_projected_vessels(
        RouteMapSchedule::Available {
            assigned_vessel_ids: &["selected"],
        },
        OBSERVED_MILLIS,
        |source| {
            let source = source.expect("typed live projection");
            assert_eq!(source.outcome(), RouteMapVesselsOutcome::Value);
            assert_eq!(source.vessels().len(), 1);
            assert_eq!(source.vessels()[0].id, "selected");
            assert_eq!(source.vessels()[0].name, "Selected");
        },
    );
}

/// A selected malformed publication remains integrity rather than public absence.
#[test]
fn maps_selected_live_shape_failure_to_loader_integrity() {
    let mut cache = WsfVesselModelCache::new();
    cache
        .get_or_create_metadata(metadata(
            "selected",
            "Selected",
            WsfVesselMetadataNumber::Absent,
        ))
        .expect("selected Vessel");
    let read = cache.read_view();
    read.with_projected_vessels(
        RouteMapSchedule::Available {
            assigned_vessel_ids: &["selected"],
        },
        OBSERVED_MILLIS,
        |source| {
            assert_eq!(source, Err(RouteMapVesselProjectionInvalid::PublicShape));
        },
    );
}
