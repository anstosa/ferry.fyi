use std::{convert::Infallible, rc::Rc};

use crate::jobs::{
    wsf_bulletin_cache::WsfBulletinHandle,
    wsf_camera_model_cache::WsfCameraHandle,
    wsf_route_static_authority::WsfRouteStaticMetadata,
    wsf_terminal_cache_effects::WsfRefreshTerminalCache,
    wsf_terminal_model_cache::{WsfTerminalOverrideAuthority, WsfTerminalOverrideProjection},
    wsf_terminal_refresh::{
        TerminalAddressRecord, TerminalCacheRecord, TerminalInfoRecord,
        WsfTerminalCoordinatePresence, WsfTerminalLocationOrder, WsfTerminalTextPresence,
    },
    wsf_vessel_metadata_refresh::{VesselMetadataRecord, WsfVesselMetadataNumber},
    wsf_vessel_model_cache::WsfVesselModelCache,
};

use super::*;
use crate::ssr::{
    route_match::{ParsedPublicUrl, match_public_ssr_route},
    snapshot_home::HomeNotices,
    snapshot_leaderboard_sources::{
        HeldLeaderboardSources, LeaderboardPublicContent, LeaderboardSourcesInput,
        project_leaderboard_sources,
    },
};

const OBSERVED_MILLIS: i64 = 1_775_000_000_000;
const NO_NOTICES: HomeNotices<'static> = HomeNotices {
    announcements: &[],
    maintenance_enabled: false,
    maintenance_message: "",
};

struct NoStaticOverride;

impl WsfTerminalOverrideAuthority<WsfBulletinHandle, WsfCameraHandle> for NoStaticOverride {
    type Error = Infallible;

    /// Leave irrelevant static terminal metadata unpublished.
    fn terminal_override(
        &mut self,
        _terminal_id: &str,
        _record: Rc<TerminalCacheRecord<WsfBulletinHandle, WsfCameraHandle>>,
    ) -> Result<
        Option<WsfTerminalOverrideProjection<WsfBulletinHandle, WsfCameraHandle>>,
        Self::Error,
    > {
        Ok(None)
    }
}

/// Build one actual Terminal record with intentionally unusable coordinates.
fn terminal_record(
    id: &str,
    name: &str,
) -> TerminalCacheRecord<WsfBulletinHandle, WsfCameraHandle> {
    TerminalCacheRecord {
        abbreviation: "private abbreviation".to_owned(),
        bulletins: Vec::new(),
        cameras: Vec::new(),
        has_elevator: false,
        has_food: false,
        has_overhead_loading: false,
        has_restroom: false,
        has_waiting_room: false,
        id: id.to_owned(),
        info: TerminalInfoRecord {
            ada: WsfTerminalTextPresence::Value("private ADA".to_owned()),
            airport: "private airport".to_owned(),
            bicycle: WsfTerminalTextPresence::Absent,
            construction: WsfTerminalTextPresence::Absent,
            food: WsfTerminalTextPresence::Absent,
            lost: WsfTerminalTextPresence::Absent,
            motorcycle: WsfTerminalTextPresence::Absent,
            parking: "private parking".to_owned(),
            security: WsfTerminalTextPresence::Absent,
            train: WsfTerminalTextPresence::Absent,
            truck: WsfTerminalTextPresence::Absent,
        },
        latitude: WsfTerminalCoordinatePresence::Value(f64::NAN),
        location_address: TerminalAddressRecord {
            city: WsfTerminalTextPresence::Null,
            line_one: WsfTerminalTextPresence::Absent,
            line_two: WsfTerminalTextPresence::Absent,
            state: WsfTerminalTextPresence::Null,
            zip: WsfTerminalTextPresence::Absent,
        },
        location_link: WsfTerminalTextPresence::Null,
        location_order: WsfTerminalLocationOrder::Provider,
        longitude: WsfTerminalCoordinatePresence::Absent,
        name: name.to_owned(),
        terminal_url: "https://private.example/terminal".to_owned(),
        wait_times: Vec::new(),
    }
}

/// Insert one actual Terminal through its retained model boundary.
fn insert_terminal(
    cache: &mut WsfRefreshTerminalCache<WsfRouteStaticMetadata>,
    id: &str,
    name: &str,
) -> crate::jobs::wsf_terminal_cache_effects::WsfRefreshTerminalHandle<WsfRouteStaticMetadata> {
    cache
        .get_or_create(terminal_record(id, name), &mut NoStaticOverride)
        .expect("insert terminal")
        .terminal
}

/// Build one actual Vessel metadata record with absent unrelated numbers.
fn vessel_record(id: &str, name: &str) -> VesselMetadataRecord {
    VesselMetadataRecord {
        abbreviation: "private abbreviation".to_owned(),
        beam: "private beam".to_owned(),
        class_id: "private class".to_owned(),
        has_car_deck_restroom: false,
        has_elevator: false,
        has_galley: false,
        has_restroom: false,
        has_wifi: false,
        horsepower: WsfVesselMetadataNumber::Null,
        id: id.to_owned(),
        in_maintenance: false,
        in_service: false,
        info_ada: Some("private ADA".to_owned()),
        is_ada_accessible: false,
        length: "private length".to_owned(),
        max_clearance: WsfVesselMetadataNumber::Absent,
        name: name.to_owned(),
        passenger_capacity: WsfVesselMetadataNumber::Null,
        speed: WsfVesselMetadataNumber::Absent,
        tall_vehicle_capacity: WsfVesselMetadataNumber::Null,
        vessel_watch_url: "https://private.example/vessel".to_owned(),
        vehicle_capacity: f64::NAN,
        weight: WsfVesselMetadataNumber::Absent,
        year_built: WsfVesselMetadataNumber::Null,
        year_rebuilt: WsfVesselMetadataNumber::Absent,
    }
}

/// Insert one actual Vessel metadata publication.
fn insert_vessel(
    cache: &mut WsfVesselModelCache,
    id: &str,
    name: &str,
) -> crate::jobs::wsf_vessel_model_cache::WsfVesselHandle {
    cache
        .get_or_create_metadata(vessel_record(id, name))
        .expect("insert vessel")
        .vessel
}

/// Encode only the actual leaderboard index entity array for oracle comparison.
fn entity_json(terminals: &LiveLeaderboardTerminals, vessels: &LiveLeaderboardVessels) -> String {
    terminals.with_public_values(|terminals| {
        vessels.with_public_values(|vessels| {
            let matched = match_public_ssr_route(
                ParsedPublicUrl {
                    hostname: "ferry.fyi",
                    pathname: "/leaderboards",
                    raw_search: "",
                },
                None,
            )
            .expect("leaderboard route");
            let sources = project_leaderboard_sources(LeaderboardSourcesInput {
                held: HeldLeaderboardSources::Index {
                    content: LeaderboardPublicContent {
                        leaderboard_indexing_enabled: true,
                        notices: NO_NOTICES,
                    },
                    terminals,
                    vessels,
                },
                matched: &matched,
                observed_at_millis: OBSERVED_MILLIS,
            })
            .expect("leaderboard sources");
            let json = String::from_utf8(sources.into_json()).expect("source UTF-8");
            let marker = r#""entities":"#;
            let start = json.find(marker).expect("entity array") + marker.len();
            let end = json.rfind("]}}}").expect("entity array end") + 1;
            json[start..end].to_owned()
        })
    })
}

/// Actual cache ordering and narrow labels match the TypeScript leaderboard branch.
#[test]
fn projects_current_directories_without_unrelated_validation() {
    let mut terminals = WsfRefreshTerminalCache::new();
    let mut vessels = WsfVesselModelCache::new();
    // ordinary keys retain insertion order after sorted array-index keys
    for id in ["B", "20", "2", "01", "4294967295", "4294967294"] {
        insert_terminal(&mut terminals, id, &format!("Terminal {id}"));
        insert_vessel(&mut vessels, id, &format!("Vessel {id}"));
    }
    let terminal_directory = capture_live_leaderboard_terminals(&terminals);
    let vessel_directory = capture_live_leaderboard_vessels(&vessels.read_view());
    let json = entity_json(&terminal_directory, &vessel_directory);
    println!("LIVE_LEADERBOARD_DIRECTORIES\tcurrent-order\t{json}");
    assert!(!json.contains("private"));
    assert!(json.contains(r#"{"id":"2","kind":"terminal","label":"Terminal 2"}"#));
    assert!(json.contains(r#"{"id":"2","kind":"vessel","label":"Vessel 2"}"#));
}

/// Empty actual caches remain a valid empty leaderboard index directory.
#[test]
fn preserves_empty_directories() {
    let terminals = WsfRefreshTerminalCache::new();
    let vessels = WsfVesselModelCache::new();
    let terminal_directory = capture_live_leaderboard_terminals(&terminals);
    let vessel_directory = capture_live_leaderboard_vessels(&vessels.read_view());
    let json = entity_json(&terminal_directory, &vessel_directory);
    println!("LIVE_LEADERBOARD_DIRECTORIES\tempty\t{json}");
    assert_eq!(json, "[]");
}

/// Captured directories retain the exact record revisions selected at read time.
#[test]
fn freezes_current_record_revisions() {
    let mut terminals = WsfRefreshTerminalCache::new();
    let terminal = insert_terminal(&mut terminals, "5", "Terminal Before");
    let mut vessels = WsfVesselModelCache::new();
    let vessel = insert_vessel(&mut vessels, "1", "Vessel Before");
    let terminal_directory = capture_live_leaderboard_terminals(&terminals);
    let vessel_directory = capture_live_leaderboard_vessels(&vessels.read_view());

    terminals
        .update::<Infallible>(&terminal, terminal_record("5", "Terminal After"))
        .expect("update terminal");
    vessels
        .update_metadata(&vessel, vessel_record("1", "Vessel After"))
        .expect("update vessel");

    terminal_directory.with_public_values(|records| {
        assert_eq!(records[0].name, "Terminal Before");
    });
    vessel_directory.with_public_values(|records| {
        assert_eq!(records[0].name, "Vessel Before");
    });
    capture_live_leaderboard_terminals(&terminals)
        .with_public_values(|records| assert_eq!(records[0].name, "Terminal After"));
    capture_live_leaderboard_vessels(&vessels.read_view())
        .with_public_values(|records| assert_eq!(records[0].name, "Vessel After"));
}
