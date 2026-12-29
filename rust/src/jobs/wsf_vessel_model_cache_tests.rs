use std::rc::Rc;

use super::*;
use crate::contract::MapPoint;

/// Build one complete long-metadata record suitable for public projection.
fn metadata(id: &str, name: &str, speed: Option<f64>, ada: Option<&str>) -> VesselMetadataRecord {
    VesselMetadataRecord {
        abbreviation: name.chars().take(3).collect(),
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
        info_ada: ada.map(str::to_owned),
        is_ada_accessible: true,
        length: "300 feet".to_owned(),
        max_clearance: WsfVesselMetadataNumber::Value(15.5),
        name: name.to_owned(),
        passenger_capacity: WsfVesselMetadataNumber::Value(1_200.0),
        speed: speed.map_or(
            WsfVesselMetadataNumber::Absent,
            WsfVesselMetadataNumber::Value,
        ),
        tall_vehicle_capacity: WsfVesselMetadataNumber::Value(30.0),
        vessel_watch_url: format!("https://vessel.test/{name}"),
        vehicle_capacity: 144.0,
        weight: WsfVesselMetadataNumber::Value(2_500.0),
        year_built: WsfVesselMetadataNumber::Value(1998.0),
        year_rebuilt: WsfVesselMetadataNumber::Absent,
    }
}

/// Build one complete short status assignment with presence-sensitive optionals.
fn status(id: &str, speed: f64, crossing: WsfOptionalNullable<String>) -> WsfVesselStatusUpdate {
    WsfVesselStatusUpdate {
        arriving_terminal_id: WsfOptionalNullable::Null,
        departing_terminal_id: 7,
        departed_time: WsfOptionalNullable::Value(1_800_000_000.0),
        departure_delta: WsfOptionalNullable::Value(120.0),
        scheduled_departure_time: 1_799_999_880.0,
        gps_delay: WsfOptionalNullable::Absent,
        docked_time: WsfOptionalNullable::Absent,
        estimated_arrival_time: 1_800_003_600.0,
        heading: 90.0,
        id: id.to_owned(),
        is_at_dock: false,
        location: MapPoint {
            latitude: 47.6,
            longitude: -122.3,
        },
        mmsi: WsfOptionalNullable::Value(366_000_001.0),
        speed,
        status_updated_at: 1_800_000_500_000,
        raw_source_status: None,
        info: WsfVesselStatusInfo {
            ada: WsfOptionalNullable::Value("status ADA".to_owned()),
            crossing,
        },
    }
}

/// Preserve same-object cache identity and share unchanged metadata across short writes.
#[test]
fn short_status_updates_stable_handle_without_cloning_metadata() {
    let mut cache = WsfVesselModelCache::new();
    let created = cache
        .get_or_create_metadata(metadata("74", "Chimacum", Some(18.0), Some("metadata ADA")))
        .expect("create metadata Vessel");
    assert!(created.was_created);
    let initial = created.vessel.publication();
    assert_eq!(initial.status.speed, WsfOptionalNullable::Value(18.0));
    assert_eq!(
        initial.status.info.ada,
        WsfOptionalNullable::Value("metadata ADA".to_owned())
    );
    assert_eq!(initial.status.info.crossing, WsfOptionalNullable::Absent);
    assert_eq!(
        created.vessel.cached_status().is_at_dock,
        WsfOptionalNullable::Absent
    );

    cache
        .update_status(
            &created.vessel,
            status("74", 21.5, WsfOptionalNullable::Value("GPS".to_owned())),
        )
        .expect("apply short status");
    cache.save(&created.vessel).expect("save short status");
    let updated = created.vessel.publication();
    assert!(Rc::ptr_eq(&initial.metadata, &updated.metadata));
    assert!(!Rc::ptr_eq(&initial.status, &updated.status));
    assert_eq!(updated.status.speed, WsfOptionalNullable::Value(21.5));
    assert_eq!(
        updated.status.info.crossing,
        WsfOptionalNullable::Value("GPS".to_owned())
    );
    let cached = created.vessel.cached_status();
    assert_eq!(cached.departure_delta, WsfOptionalNullable::Value(120.0));
    assert_eq!(cached.is_at_dock, WsfOptionalNullable::Value(false));
    let found = cache.get("74").expect("find stable Vessel");
    assert!(created.vessel.same_object(&found));
    let public = found.public_vessel().expect("complete public Vessel");
    assert_eq!(public.name, "Chimacum");
    assert_eq!(public.speed, 21.5);
    assert_eq!(public.arriving_terminal_id, None);
    assert_eq!(public.departing_terminal_id, Some(7.0));
    assert_eq!(public.info.crossing.as_deref(), Some("GPS"));
}

/// Keep one read facade current across save, same-object mutation and index replacement.
#[test]
fn read_view_tracks_the_single_mutable_index_without_retaining_borrows() {
    let mut cache = WsfVesselModelCache::new();
    let read = cache.read_view();
    assert!(read.get("74").is_none());
    assert!(read.ordered_handles().is_empty());
    let initial = cache
        .get_or_create_metadata(metadata("74", "Initial", Some(18.0), None))
        .expect("save initial metadata Vessel")
        .vessel;
    cache
        .get_or_create_metadata(metadata("other", "Other", Some(18.0), None))
        .unwrap();
    cache
        .get_or_create_metadata(metadata("2", "Two", Some(18.0), None))
        .unwrap();
    assert_eq!(
        read.ordered_handles()
            .iter()
            .map(WsfVesselHandle::id)
            .collect::<Vec<_>>(),
        ["2", "74", "other"]
    );
    let found = read.get("74").expect("read newly saved Vessel");
    assert!(found.same_object(&initial));

    cache
        .update_metadata(&initial, metadata("74", "Updated", Some(19.0), None))
        .expect("update same-object metadata");
    cache.save(&initial).expect("save same-object update");
    let updated = read.get("74").expect("read updated Vessel");
    assert!(updated.same_object(&initial));
    assert_eq!(updated.publication().metadata.name, "Updated");

    cache.purge_all();
    assert!(read.get("74").is_none());
    let replacement = cache
        .get_or_create_metadata(metadata("74", "Replacement", Some(20.0), None))
        .expect("save replacement metadata Vessel")
        .vessel;
    assert!(!replacement.same_object(&initial));
    assert!(
        read.get("74")
            .expect("read replacement Vessel")
            .same_object(&replacement)
    );
}

/// Long metadata replaces overlapping speed and info while preserving other status fields.
#[test]
fn long_metadata_overwrites_overlap_and_preserves_other_status() {
    let mut cache = WsfVesselModelCache::new();
    let created = cache
        .get_or_create_metadata(metadata("1", "Old Name", Some(18.0), Some("old ADA")))
        .expect("create metadata Vessel");
    cache
        .update_status(
            &created.vessel,
            status(
                "1",
                24.0,
                WsfOptionalNullable::Value("Scheduled".to_owned()),
            ),
        )
        .expect("apply current status");
    let status_publication = created.vessel.publication();

    cache
        .update_metadata(
            &created.vessel,
            metadata("1", "New Name", Some(19.0), Some("new ADA")),
        )
        .expect("apply next long metadata");
    let long_publication = created.vessel.publication();
    assert!(!Rc::ptr_eq(
        &status_publication.metadata,
        &long_publication.metadata
    ));
    assert_eq!(long_publication.metadata.name, "New Name");
    assert_eq!(
        long_publication.status.speed,
        WsfOptionalNullable::Value(19.0)
    );
    assert_eq!(
        long_publication.status.info.ada,
        WsfOptionalNullable::Value("new ADA".to_owned())
    );
    assert_eq!(
        long_publication.status.info.crossing,
        WsfOptionalNullable::Absent
    );
    assert_eq!(
        long_publication.status.departure_delta,
        WsfOptionalNullable::Value(120.0)
    );
    assert_eq!(
        long_publication.status.is_at_dock,
        WsfOptionalNullable::Value(false)
    );
    assert_eq!(
        status_publication.status.speed,
        WsfOptionalNullable::Value(24.0)
    );
    assert_eq!(
        status_publication.status.info.crossing,
        WsfOptionalNullable::Value("Scheduled".to_owned())
    );
}

/// Long metadata preserves absent and explicit-null speed instead of retaining a live value.
#[test]
fn long_nullish_speed_clears_prior_status_speed() {
    let mut cache = WsfVesselModelCache::new();
    let created = cache
        .get_or_create_metadata(metadata("2", "Vessel", Some(18.0), None))
        .expect("create metadata Vessel");
    cache
        .update_status(
            &created.vessel,
            status("2", 25.0, WsfOptionalNullable::Null),
        )
        .expect("apply live speed");
    cache
        .update_metadata(&created.vessel, metadata("2", "Vessel", None, None))
        .expect("apply nullish metadata speed");
    assert_eq!(
        created.vessel.publication().status.speed,
        WsfOptionalNullable::Absent
    );
    let mut null_speed = metadata("2", "Vessel", None, None);
    null_speed.speed = WsfVesselMetadataNumber::Null;
    cache
        .update_metadata(&created.vessel, null_speed)
        .expect("apply explicit-null metadata speed");
    assert_eq!(
        created.vessel.publication().status.speed,
        WsfOptionalNullable::Null
    );
    assert_eq!(
        created.vessel.public_vessel(),
        Err(WsfVesselPublicProjectionError {
            field: WsfVesselPublicField::Speed,
        })
    );
}

/// Match Object.values numeric-key ordering before non-index insertion ordering.
#[test]
fn ordered_handles_follow_javascript_own_key_order() {
    let mut cache = WsfVesselModelCache::new();
    // save keys in an order deliberately different from numeric own-key order
    for id in ["10", "fyi-vessel", "2", "01", "4294967295"] {
        cache
            .get_or_create_metadata(metadata(id, id, Some(18.0), None))
            .expect("cache ordering fixture");
    }
    let ordered = cache
        .ordered_handles()
        .into_iter()
        .map(|vessel| vessel.id())
        .collect::<Vec<_>>();
    assert_eq!(ordered, ["2", "10", "fyi-vessel", "01", "4294967295"]);
}

/// Keep getOrCreate non-mutating and reject long or short identity changes.
#[test]
fn metadata_get_or_create_and_identity_guards_match_cache_model() {
    let mut cache = WsfVesselModelCache::new();
    let created = cache
        .get_or_create_metadata(metadata("8", "Original", Some(18.0), None))
        .expect("create metadata Vessel");
    let existing = cache
        .get_or_create_metadata(metadata("8", "Ignored", Some(20.0), None))
        .expect("find existing Vessel");
    assert!(!existing.was_created);
    assert!(created.vessel.same_object(&existing.vessel));
    assert_eq!(existing.vessel.publication().metadata.name, "Original");
    assert_eq!(
        cache.update_metadata(
            &created.vessel,
            metadata("9", "Wrong identity", Some(18.0), None),
        ),
        Err(WsfVesselModelCacheError::IdentityMismatch {
            expected: "8".to_owned(),
            actual: "9".to_owned(),
        })
    );
    assert_eq!(
        cache.update_status(
            &created.vessel,
            status("9", 20.0, WsfOptionalNullable::Absent),
        ),
        Err(WsfVesselModelCacheError::IdentityMismatch {
            expected: "8".to_owned(),
            actual: "9".to_owned(),
        })
    );
}

/// Fail closed when a metadata-required public contract number is unavailable.
#[test]
fn public_projection_rejects_missing_required_metadata() {
    let cache = WsfVesselModelCache::new();
    // both nullish source states remain observable while complete projection fails closed
    for horsepower in [
        WsfVesselMetadataNumber::Absent,
        WsfVesselMetadataNumber::Null,
    ] {
        let mut partial = metadata("3", "Partial", Some(18.0), None);
        partial.horsepower = horsepower;
        let vessel = cache
            .construct_metadata(partial)
            .expect("construct source-representable partial metadata");
        assert_eq!(vessel.publication().metadata.horsepower, horsepower);
        assert_eq!(
            vessel.public_vessel(),
            Err(WsfVesselPublicProjectionError {
                field: WsfVesselPublicField::Horsepower,
            })
        );
    }
}
