use super::*;
use crate::jobs::{
    wsf_terminal_refresh::{
        TerminalAddressRecord, TerminalCacheRecord, TerminalInfoRecord, TerminalWaitTimeRecord,
        WsfTerminalCoordinatePresence, WsfTerminalLocationOrder, WsfTerminalTextPresence,
    },
    wsf_terminal_static_authority::WsfTerminalStaticAuthority,
    wsf_vessel_metadata_refresh::{VesselMetadataRecord, WsfVesselMetadataNumber},
    wsf_vessel_model_cache::WsfVesselModelCache,
};
use std::convert::Infallible;

/// Build one provider record whose mutable fields reveal every override decision.
fn record(id: &str) -> TerminalCacheRecord<String, String> {
    TerminalCacheRecord {
        abbreviation: "provider-abbreviation".to_owned(),
        bulletins: vec!["bulletin".to_owned()],
        cameras: vec!["camera".to_owned()],
        has_elevator: true,
        has_food: false,
        has_overhead_loading: true,
        has_restroom: false,
        has_waiting_room: true,
        id: id.to_owned(),
        info: TerminalInfoRecord {
            ada: WsfTerminalTextPresence::Value("ada".to_owned()),
            airport: "airport".to_owned(),
            bicycle: WsfTerminalTextPresence::Absent,
            construction: WsfTerminalTextPresence::Absent,
            food: WsfTerminalTextPresence::Absent,
            lost: WsfTerminalTextPresence::Absent,
            motorcycle: WsfTerminalTextPresence::Absent,
            parking: "parking".to_owned(),
            security: WsfTerminalTextPresence::Absent,
            train: WsfTerminalTextPresence::Absent,
            truck: WsfTerminalTextPresence::Absent,
        },
        latitude: WsfTerminalCoordinatePresence::Absent,
        location_address: TerminalAddressRecord {
            city: WsfTerminalTextPresence::Value("Provider City".to_owned()),
            line_one: WsfTerminalTextPresence::Value("Provider Line".to_owned()),
            line_two: WsfTerminalTextPresence::Value("Provider Line Two".to_owned()),
            state: WsfTerminalTextPresence::Value("OR".to_owned()),
            zip: WsfTerminalTextPresence::Value("00000".to_owned()),
        },
        location_link: WsfTerminalTextPresence::Value("https://provider.test/location".to_owned()),
        location_order: WsfTerminalLocationOrder::Provider,
        longitude: WsfTerminalCoordinatePresence::Null,
        name: "Provider Name".to_owned(),
        terminal_url: "https://provider.test/terminal".to_owned(),
        wait_times: vec![TerminalWaitTimeRecord {
            description: "wait".to_owned(),
            time: 12.0,
            title: WsfTerminalTextPresence::Absent,
        }],
    }
}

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

/// resolve actual static overrides and retain unknown provider coordinates.
#[test]
fn directory_reads_current_terminal_publications_without_completing_unknown_fields() {
    let mut terminals = WsfTerminalModelCache::<String, String, ()>::new();
    let mut authority = WsfTerminalStaticAuthority;
    let unknown = terminals
        .get_or_create(record("999"), &mut authority)
        .unwrap()
        .terminal;
    terminals
        .get_or_create(record("5"), &mut authority)
        .unwrap();
    let vessels = WsfVesselModelCache::new();
    let directory = WsfNotificationModelDirectory::new(&terminals, vessels.read_view());
    let actual = directory.notification_terminal("999").unwrap();
    assert_eq!(actual.latitude, WsfTerminalCoordinatePresence::Absent);
    assert_eq!(actual.longitude, WsfTerminalCoordinatePresence::Null);
    assert_eq!(actual.slug, None);
    assert!(actual.has_overhead_loading);
    let known = directory.notification_terminal("5").unwrap();
    assert_eq!(known.name, "Clinton");
    assert_eq!(known.slug.as_deref(), Some("clinton"));
    assert!(matches!(
        known.latitude,
        WsfTerminalCoordinatePresence::Value(_)
    ));
    assert!(matches!(
        known.longitude,
        WsfTerminalCoordinatePresence::Value(_)
    ));
    assert!(directory.notification_terminal("missing").is_none());
    let mut next = record("999");
    next.latitude = WsfTerminalCoordinatePresence::Value(0.0);
    next.name = "updated provider name".to_owned();
    terminals.update::<Infallible>(&unknown, next).unwrap();
    let actual = directory.notification_terminal("999").unwrap();
    assert_eq!(actual.latitude, WsfTerminalCoordinatePresence::Value(0.0));
    assert_eq!(actual.longitude, WsfTerminalCoordinatePresence::Null);
    assert_eq!(actual.name, "updated provider name");
}

/// retain metadata-only current vessel observations without a complete public vessel.
#[test]
fn directory_resolves_incomplete_current_vessel() {
    let terminals = WsfTerminalModelCache::<String, String, ()>::new();
    let mut vessels = WsfVesselModelCache::new();
    let directory = WsfNotificationModelDirectory::new(&terminals, vessels.read_view());
    assert!(directory.notification_vessel("74").is_none());
    let retained = vessels
        .get_or_create_metadata(metadata("74", "initial"))
        .unwrap()
        .vessel;
    assert!(retained.public_vessel().is_err());
    assert!(directory.notification_vessel("missing").is_none());
    let first = directory.notification_vessel("74").unwrap();
    assert_eq!(first.name(), "initial");
    vessels
        .update_metadata(&retained, metadata("74", "updated"))
        .unwrap();
    vessels.save(&retained).unwrap();
    assert_eq!(first.name(), "initial");
    assert_eq!(
        directory.notification_vessel("74").unwrap().name(),
        "updated"
    );
    vessels.purge_all();
    assert!(directory.notification_vessel("74").is_none());
    let replacement = vessels
        .get_or_create_metadata(metadata("74", "replacement"))
        .unwrap()
        .vessel;
    assert!(!retained.same_object(&replacement));
    assert_eq!(
        directory.notification_vessel("74").unwrap().name(),
        "replacement"
    );
}
