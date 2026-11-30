use std::{convert::Infallible, rc::Rc};

use super::super::snapshot_terminal_projection::{
    TerminalProjectionSource, project_terminal_source,
};
use super::*;
use crate::contract::TerminalPoint;
use crate::jobs::{
    wsf_bulletin_cache::{
        WsfBulletinCache, WsfBulletinHandle, WsfBulletinInput, WsfBulletinNormalizationAuthority,
    },
    wsf_camera_model_cache::{WsfCameraHandle, WsfCameraModelCache},
    wsf_camera_refresh::{
        CameraImageRecord, CameraLocationRecord, CameraOwnerRecord, CameraPatchField,
        CameraRefreshRecord, ConfiguredCameraRecord, WsfCameraOwnerUrl, WsfCameraRecord,
    },
    wsf_route_model_cache::{WsfRouteHandle, WsfRouteModelCache},
    wsf_route_refresh::{WsfRouteDetails, WsfRouteProjection},
    wsf_terminal_cache_effects::WsfRefreshTerminalCache,
    wsf_terminal_model_cache::{
        WsfTerminalOverrideAuthority, WsfTerminalOverrideProjection, WsfTerminalStaticOverride,
    },
    wsf_terminal_refresh::{
        TerminalAddressRecord, TerminalCacheRecord, TerminalInfoRecord, TerminalWaitTimeRecord,
        WsfTerminalCoordinatePresence, WsfTerminalLocationOrder, WsfTerminalTextPresence,
    },
};

/// Supply deterministic route-prefix resolution without URL normalization side effects.
struct BulletinAuthority;

impl WsfBulletinNormalizationAuthority for BulletinAuthority {
    type HtmlError = Infallible;
    type ParsedUrl = String;

    /// Return already-reviewed fixture HTML unchanged during bulletin normalization.
    fn html_to_text(&mut self, html: &str) -> Result<String, Self::HtmlError> {
        Ok(html.to_owned())
    }

    /// Resolve the fixture route alias through the same injected cache boundary.
    fn terminal_abbreviation(&mut self, alias: &str) -> Option<String> {
        (alias == "CLI").then(|| "CLI".to_owned())
    }

    /// Keep fixture URLs outside canonical slug rewriting.
    fn static_terminal_slug(&mut self, _terminal_id: &str) -> Option<String> {
        None
    }

    /// Keep fixture URLs outside WHATWG parsing.
    fn parse_whatwg_url(&mut self, _url: &str, _base: &str) -> Option<Self::ParsedUrl> {
        None
    }

    /// Return no unused fixture hostname.
    fn whatwg_hostname(&self, _parsed: &Self::ParsedUrl) -> String {
        String::new()
    }

    /// Return no unused fixture pathname.
    fn whatwg_pathname(&self, _parsed: &Self::ParsedUrl) -> String {
        String::new()
    }

    /// Return no unused fixture query.
    fn whatwg_search(&self, _parsed: &Self::ParsedUrl) -> String {
        String::new()
    }

    /// Return no unused fixture fragment.
    fn whatwg_hash(&self, _parsed: &Self::ParsedUrl) -> String {
        String::new()
    }

    /// Retain the unused fixture pathname mutation.
    fn set_whatwg_pathname(&mut self, parsed: &mut Self::ParsedUrl, pathname: &str) {
        *parsed = pathname.to_owned();
    }

    /// Clone the unused fixture URL.
    fn whatwg_href(&self, parsed: &Self::ParsedUrl) -> String {
        parsed.clone()
    }

    /// Reject every unused fixture public host.
    fn is_ferry_fyi_public_host(&mut self, _hostname: &str) -> bool {
        false
    }
}

/// Attach only the static fields that Terminal.serialize reads for this projection.
struct StaticAuthority {
    include: bool,
}

impl WsfTerminalOverrideAuthority<WsfBulletinHandle, WsfCameraHandle> for StaticAuthority {
    type Error = Infallible;

    /// Preserve the provider record while publishing deterministic static metadata.
    fn terminal_override(
        &mut self,
        terminal_id: &str,
        record: Rc<TerminalCacheRecord<WsfBulletinHandle, WsfCameraHandle>>,
    ) -> Result<
        Option<WsfTerminalOverrideProjection<WsfBulletinHandle, WsfCameraHandle>>,
        Self::Error,
    > {
        // an explicit absent override exercises the typed missing-static gap.
        if !self.include {
            return Ok(None);
        }
        Ok(Some(WsfTerminalOverrideProjection {
            record,
            static_data: WsfTerminalStaticOverride {
                aliases: Vec::new(),
                popularity: if terminal_id == "5" { 0.173 } else { 0.363 },
                slug: format!("terminal-{terminal_id}"),
                vessel_watch_url: format!("https://vessels.test/{terminal_id}"),
            },
        }))
    }
}

/// Build one included bulletin and one source-suppressed bulletin handle.
fn bulletins(authority: &mut BulletinAuthority) -> Vec<WsfBulletinHandle> {
    let mut cache = WsfBulletinCache::default();
    let included = cache
        .get_or_update(
            &WsfBulletinInput {
                body_html: "<p>Body</p>".to_owned(),
                body_text: Some("Body".to_owned()),
                date: 1_785_000_000.0,
                terminal_id: "5".to_owned(),
                title: "CLI - Alert - Fixture bulletin".to_owned(),
                url: Some("https://ferry.fyi/clinton/alerts".to_owned()),
            },
            authority,
        )
        .expect("included bulletin")
        .bulletin;
    let ignored = cache
        .get_or_update(
            &WsfBulletinInput {
                body_html: "<p>The ferry is running late.</p>".to_owned(),
                body_text: Some("The ferry is running late.".to_owned()),
                date: 1_785_000_001.0,
                terminal_id: "5".to_owned(),
                title: "CLI - Delay - Service update".to_owned(),
                url: None,
            },
            authority,
        )
        .expect("suppressed bulletin")
        .bulletin;
    assert!(!included.publication().ignore_all);
    assert!(ignored.publication().ignore_all);
    vec![included, ignored]
}

/// Build one complete live Camera with all SSR-required nested fields.
fn complete_camera(owner_url: WsfCameraOwnerUrl) -> WsfCameraHandle {
    WsfCameraModelCache::new()
        .construct::<Infallible>(CameraRefreshRecord::Wsf(WsfCameraRecord {
            car_capacity: Some(136),
            cars_to_boat: None,
            id: "camera-1".to_owned(),
            image: CameraImageRecord {
                height: 720.0,
                url: "https://images.test/camera.jpg".to_owned(),
                width: 1280.0,
            },
            is_active: false,
            location: CameraLocationRecord {
                latitude: 47.9,
                longitude: -122.3,
            },
            order_from_terminal: 1,
            owner: Some(CameraOwnerRecord {
                name: "WSDOT".to_owned(),
                url: owner_url,
            }),
            terminal_id: "5".to_owned(),
            title: "Holding".to_owned(),
        }))
        .expect("complete camera")
}

/// Build one retained route with an invalid source date and finite optional capacity.
fn route() -> WsfRouteHandle<WsfRouteStaticMetadata> {
    WsfRouteModelCache::new()
        .get_or_create(
            WsfRouteProjection {
                details: WsfRouteDetails {
                    abbreviation: "CLI-MUK".to_owned(),
                    crossing_time: 20.0,
                    description: "Clinton to Mukilteo".to_owned(),
                    route_id: "route-1".to_owned(),
                },
                static_data: WsfRouteStaticMetadata {
                    date: Some("2026-02-29"),
                    average_vehicle_capacity: Some(100.0),
                    galley_hours: None,
                    normal_vehicle_capacity: Some(f64::INFINITY),
                    normal_vehicle_max_capacity: Some(144.0),
                },
            },
            vec!["5".to_owned(), "14".to_owned()],
        )
        .route
}

/// Build one provider-order cache record with configurable child and coordinate state.
fn record(
    id: &str,
    name: &str,
    bulletins: Vec<WsfBulletinHandle>,
    cameras: Vec<WsfCameraHandle>,
    latitude: WsfTerminalCoordinatePresence,
    longitude: WsfTerminalCoordinatePresence,
) -> TerminalCacheRecord<WsfBulletinHandle, WsfCameraHandle> {
    TerminalCacheRecord {
        abbreviation: if id == "5" { "CLI" } else { "MUK" }.to_owned(),
        bulletins,
        cameras,
        has_elevator: false,
        has_food: true,
        has_overhead_loading: false,
        has_restroom: true,
        has_waiting_room: true,
        id: id.to_owned(),
        info: TerminalInfoRecord {
            ada: WsfTerminalTextPresence::Null,
            airport: String::new(),
            bicycle: WsfTerminalTextPresence::Value("<p>Bike <strong>lane</strong></p>".to_owned()),
            construction: WsfTerminalTextPresence::Absent,
            food: WsfTerminalTextPresence::Value("Food".to_owned()),
            lost: WsfTerminalTextPresence::Null,
            motorcycle: WsfTerminalTextPresence::Absent,
            parking: "Parking".to_owned(),
            security: WsfTerminalTextPresence::Absent,
            train: WsfTerminalTextPresence::Absent,
            truck: WsfTerminalTextPresence::Absent,
        },
        latitude,
        location_address: TerminalAddressRecord {
            city: WsfTerminalTextPresence::Value("Clinton".to_owned()),
            line_one: WsfTerminalTextPresence::Value("64 Ferry Dock Road".to_owned()),
            line_two: WsfTerminalTextPresence::Null,
            state: WsfTerminalTextPresence::Value("WA".to_owned()),
            zip: WsfTerminalTextPresence::Value("98236".to_owned()),
        },
        location_link: WsfTerminalTextPresence::Value("https://maps.test/clinton".to_owned()),
        location_order: WsfTerminalLocationOrder::Provider,
        longitude,
        name: name.to_owned(),
        terminal_url: format!("https://wsdot.test/terminal/{id}"),
        wait_times: vec![TerminalWaitTimeRecord {
            description: "<p>Arrive<br>early</p>".to_owned(),
            time: 1_688_212_800.0,
            title: WsfTerminalTextPresence::Value("CLI / MUK".to_owned()),
        }],
    }
}

/// Build one linked cache that exercises every retained child handle class.
fn linked_cache() -> (
    WsfRefreshTerminalCache<WsfRouteStaticMetadata>,
    BulletinAuthority,
) {
    let mut cache = WsfRefreshTerminalCache::new();
    let mut bulletin_authority = BulletinAuthority;
    let mut static_authority = StaticAuthority { include: true };
    let root = cache
        .get_or_create(
            record(
                "5",
                "Clinton",
                bulletins(&mut bulletin_authority),
                vec![complete_camera(WsfCameraOwnerUrl::Value(
                    "https://wsdot.test".to_owned(),
                ))],
                WsfTerminalCoordinatePresence::Value(47.9),
                WsfTerminalCoordinatePresence::Value(-122.3),
            ),
            &mut static_authority,
        )
        .expect("root terminal")
        .terminal;
    let mate = cache
        .get_or_create(
            record(
                "14",
                "Mukilteo",
                Vec::new(),
                Vec::new(),
                WsfTerminalCoordinatePresence::Value(47.95),
                WsfTerminalCoordinatePresence::Value(-122.3),
            ),
            &mut static_authority,
        )
        .expect("mate terminal")
        .terminal;
    cache.link(&mate, Vec::new(), Vec::new());
    cache.link(&root, vec![mate.payload_handle()], vec![route()]);
    (cache, bulletin_authority)
}

/// Convert only the exact fixture HTML values while recording source call order.
fn convert_fixture(html: &str, options: HtmlToPlainTextOptions) -> Result<String, &'static str> {
    assert_eq!(
        options,
        super::super::snapshot_terminal_projection::TERMINAL_HTML_OPTIONS
    );
    match html {
        "" => Ok(String::new()),
        "<p>Bike <strong>lane</strong></p>" => Ok("Bike lane".to_owned()),
        "Food" => Ok("Food".to_owned()),
        "Parking" => Ok("Parking".to_owned()),
        "<p>Arrive<br>early</p>" => Ok("Arrive\nearly".to_owned()),
        _ => Err("unexpected fixture HTML"),
    }
}

/// Current cache children project with exact SSR order, filtering, route date, and dock behavior.
#[test]
fn projects_linked_actual_cache_bytes() {
    let (cache, mut bulletin_authority) = linked_cache();
    let bytes = project_live_terminal_json(
        &cache,
        "5",
        "2026-07-28",
        Some(TerminalPoint {
            latitude: 47.98,
            longitude: -122.35,
        }),
        &mut bulletin_authority,
        convert_fixture,
    )
    .expect("live terminal projection");
    let json = String::from_utf8(bytes).expect("UTF-8 JSON");
    println!("\nLIVE_TERMINAL_CASE linked\t{json}");
    assert!(json.starts_with(r#"{"abbreviation":"CLI","id":"5","name":"Clinton""#));
    assert!(json.contains(r#""routePrefix":"CLI""#));
    assert!(!json.contains("Service update"));
    assert!(json.contains(r#""date":"2026-07-28""#));
    assert!(!json.contains("normalVehicleCapacity"));
    assert!(
        json.contains(r#""latitude":47.98,"link":"https://maps.test/clinton","longitude":-122.35"#)
    );
    assert!(json.contains(r#""carCapacity":136,"carsToBoat":null,"id":"camera-1","image""#));
}

/// The scoped callback exposes exact retained raw values without a second terminal builder.
#[test]
fn lends_raw_projection_input_to_one_callback() {
    let (cache, mut bulletin_authority) = linked_cache();
    let terminal = cache.get("5").expect("root terminal");
    let observed = with_live_terminal_projection_input(
        &terminal,
        Some(TerminalPoint {
            latitude: 47.98,
            longitude: -122.35,
        }),
        &mut bulletin_authority,
        |input, _authority| {
            (
                input.identity.id.to_owned(),
                input.location.latitude,
                input.location.longitude,
                input
                    .mates
                    .expect("mate list")
                    .iter()
                    .map(|mate| mate.id.to_owned())
                    .collect::<Vec<_>>(),
                input
                    .routes
                    .expect("route list")
                    .iter()
                    .map(|route| route.key.to_owned())
                    .collect::<Vec<_>>(),
            )
        },
    )
    .expect("raw live projection input");

    assert_eq!(
        observed,
        (
            "5".to_owned(),
            47.98,
            -122.35,
            vec!["14".to_owned()],
            vec!["route-1".to_owned()],
        )
    );
}

/// A captured raw projection keeps every child publication sampled by serialization.
#[test]
fn frozen_projection_ignores_later_root_and_child_publications() {
    let mut bulletin_authority = BulletinAuthority;
    let bulletin_input = WsfBulletinInput {
        body_html: "<p>Old bulletin</p>".to_owned(),
        body_text: Some("Old bulletin".to_owned()),
        date: 1_785_000_000.0,
        terminal_id: "5".to_owned(),
        title: "CLI - Alert - Frozen bulletin".to_owned(),
        url: None,
    };
    let mut bulletin_cache = WsfBulletinCache::default();
    let bulletin = bulletin_cache
        .get_or_update(&bulletin_input, &mut bulletin_authority)
        .expect("bulletin")
        .bulletin;
    let camera = complete_camera(WsfCameraOwnerUrl::Value(
        "https://wsdot.test/old".to_owned(),
    ));
    let route = route();
    let mut cache = WsfRefreshTerminalCache::new();
    let mut static_authority = StaticAuthority { include: true };
    let mate = cache
        .get_or_create(
            record(
                "14",
                "Old mate",
                Vec::new(),
                Vec::new(),
                WsfTerminalCoordinatePresence::Value(47.95),
                WsfTerminalCoordinatePresence::Value(-122.3),
            ),
            &mut static_authority,
        )
        .expect("mate")
        .terminal;
    let root = cache
        .get_or_create(
            record(
                "5",
                "Old root",
                vec![bulletin.clone()],
                vec![camera.clone()],
                WsfTerminalCoordinatePresence::Value(47.9),
                WsfTerminalCoordinatePresence::Value(-122.3),
            ),
            &mut static_authority,
        )
        .expect("root")
        .terminal;
    cache.link(&mate, Vec::new(), Vec::new());
    cache.link(&root, vec![mate.payload_handle()], vec![route.clone()]);
    let frozen = capture_live_terminal_projection(
        &root,
        Some(TerminalPoint {
            latitude: 47.98,
            longitude: -122.35,
        }),
        &mut bulletin_authority,
    );

    let mut changed_bulletin = bulletin_input;
    changed_bulletin.body_html = "<p>New bulletin</p>".to_owned();
    changed_bulletin.body_text = Some("New bulletin".to_owned());
    let changed_bulletin = bulletin_cache
        .get_or_update(&changed_bulletin, &mut bulletin_authority)
        .expect("updated bulletin");
    assert!(!changed_bulletin.was_created);
    assert!(changed_bulletin.bulletin.same_object(&bulletin));
    WsfCameraModelCache::new()
        .update::<Infallible>(
            &camera,
            CameraRefreshRecord::Wsf(WsfCameraRecord {
                car_capacity: Some(136),
                cars_to_boat: None,
                id: "camera-1".to_owned(),
                image: CameraImageRecord {
                    height: 720.0,
                    url: "https://images.test/new.jpg".to_owned(),
                    width: 1280.0,
                },
                is_active: true,
                location: CameraLocationRecord {
                    latitude: 48.0,
                    longitude: -122.4,
                },
                order_from_terminal: 2,
                owner: Some(CameraOwnerRecord {
                    name: "Changed".to_owned(),
                    url: WsfCameraOwnerUrl::Value("https://wsdot.test/new".to_owned()),
                }),
                terminal_id: "5".to_owned(),
                title: "New camera".to_owned(),
            }),
        )
        .expect("updated camera");
    WsfRouteModelCache::new()
        .update(
            &route,
            WsfRouteProjection {
                details: WsfRouteDetails {
                    abbreviation: "NEW".to_owned(),
                    crossing_time: 99.0,
                    description: "New route".to_owned(),
                    route_id: "route-1".to_owned(),
                },
                static_data: WsfRouteStaticMetadata {
                    date: Some("2027-01-01"),
                    average_vehicle_capacity: None,
                    galley_hours: None,
                    normal_vehicle_capacity: None,
                    normal_vehicle_max_capacity: None,
                },
            },
            vec!["99".to_owned()],
        )
        .expect("updated route");
    cache
        .update::<Infallible>(
            &mate,
            record(
                "14",
                "New mate",
                Vec::new(),
                Vec::new(),
                WsfTerminalCoordinatePresence::Value(48.1),
                WsfTerminalCoordinatePresence::Value(-122.5),
            ),
        )
        .expect("updated mate");
    let mut changed_root = record(
        "5",
        "New root",
        vec![bulletin],
        vec![camera],
        WsfTerminalCoordinatePresence::Value(48.2),
        WsfTerminalCoordinatePresence::Value(-122.6),
    );
    changed_root.wait_times[0].description = "New wait".to_owned();
    cache
        .update::<Infallible>(&root, changed_root)
        .expect("updated root");
    cache.link(&root, Vec::new(), Vec::new());

    let observed = frozen
        .with_projection_source(|source| match source {
            LiveTerminalProjectionSource::Complete(input) => (
                input.identity.name.to_owned(),
                input.bulletins[0].body_html.to_owned(),
                input.bulletins[0].route_prefix.to_owned(),
                input.cameras[0].title.to_owned(),
                input.mates.expect("mates")[0].name.to_owned(),
                input.routes.expect("routes")[0]
                    .route
                    .description
                    .to_owned(),
                match input.wait_times[0].description {
                    GuardedString::String(value) => value.to_owned(),
                    _ => panic!("frozen wait description"),
                },
                input.location.latitude,
                input.location.longitude,
            ),
            LiveTerminalProjectionSource::DeferredIntegrity { .. } => {
                panic!("complete frozen source")
            }
        })
        .expect("frozen source");
    assert_eq!(
        observed,
        (
            "Old root".to_owned(),
            "<p>Old bulletin</p>".to_owned(),
            "CLI".to_owned(),
            "Holding".to_owned(),
            "Old mate".to_owned(),
            "Clinton to Mukilteo".to_owned(),
            "<p>Arrive<br>early</p>".to_owned(),
            47.98,
            -122.35,
        )
    );
}

/// Cache misses and absent static metadata remain typed gaps rather than invented terminals.
#[test]
fn reports_identity_and_static_gaps() {
    let cache = WsfRefreshTerminalCache::<WsfRouteStaticMetadata>::new();
    let mut bulletin_authority = BulletinAuthority;
    let missing = project_live_terminal_json(
        &cache,
        "missing",
        "2026-07-28",
        None,
        &mut bulletin_authority,
        convert_fixture,
    );
    assert!(matches!(
        missing,
        Err(LiveTerminalProjectionError::Gap(
            LiveTerminalProjectionGap::TerminalNotFound { terminal_id }
        )) if terminal_id == "missing"
    ));

    let mut cache = WsfRefreshTerminalCache::new();
    let terminal = cache
        .get_or_create(
            record(
                "5",
                "Clinton",
                Vec::new(),
                Vec::new(),
                WsfTerminalCoordinatePresence::Value(47.9),
                WsfTerminalCoordinatePresence::Value(-122.3),
            ),
            &mut StaticAuthority { include: false },
        )
        .expect("provider-only terminal")
        .terminal;
    assert_eq!(terminal.id(), "5");
    let result = project_live_terminal_json(
        &cache,
        "5",
        "2026-07-28",
        None,
        &mut bulletin_authority,
        convert_fixture,
    );
    assert!(matches!(
        result,
        Err(LiveTerminalProjectionError::Gap(
            LiveTerminalProjectionGap::MissingStaticData { terminal_id }
        )) if terminal_id == "5"
    ));

    let terminal = cache.get("5").expect("provider-only terminal");
    let (gap, deferred) = with_live_terminal_projection_source(
        &terminal,
        None,
        &mut bulletin_authority,
        |source, _authority| match source {
            LiveTerminalProjectionSource::DeferredIntegrity { gap, input } => {
                let outcome = project_terminal_source(
                    TerminalProjectionSource::DeferredIntegrity(input),
                    "2026-07-28",
                    convert_fixture,
                )
                .expect("deferred conversion work");
                (gap, outcome.into_projected().is_none())
            }
            LiveTerminalProjectionSource::Complete(_) => panic!("missing static must defer"),
        },
    )
    .expect("representable deferred source");
    assert_eq!(
        gap,
        LiveTerminalProjectionGap::MissingStaticData {
            terminal_id: "5".to_owned(),
        }
    );
    assert!(deferred);
}

/// Missing cache coordinates reject unless an already-validated public dock replaces both.
#[test]
fn reports_coordinate_gaps_and_accepts_dock_replacement() {
    let mut cache = WsfRefreshTerminalCache::new();
    let mut static_authority = StaticAuthority { include: true };
    cache
        .get_or_create(
            record(
                "5",
                "Clinton",
                Vec::new(),
                Vec::new(),
                WsfTerminalCoordinatePresence::Null,
                WsfTerminalCoordinatePresence::Absent,
            ),
            &mut static_authority,
        )
        .expect("terminal");
    let mut bulletin_authority = BulletinAuthority;
    let result = project_live_terminal_json(
        &cache,
        "5",
        "2026-07-28",
        None,
        &mut bulletin_authority,
        convert_fixture,
    );
    assert_eq!(
        result,
        Err(LiveTerminalProjectionError::Gap(
            LiveTerminalProjectionGap::Coordinate {
                field: LiveTerminalCoordinateField::Latitude,
                state: LiveTerminalCoordinateGap::Null,
            }
        ))
    );
    let terminal = cache.get("5").expect("terminal");
    let deferred = with_live_terminal_projection_source(
        &terminal,
        None,
        &mut bulletin_authority,
        |source, _authority| match source {
            LiveTerminalProjectionSource::DeferredIntegrity { gap, .. } => gap,
            LiveTerminalProjectionSource::Complete(_) => panic!("coordinate gap must defer"),
        },
    )
    .expect("representable coordinate gap");
    assert_eq!(
        deferred,
        LiveTerminalProjectionGap::Coordinate {
            field: LiveTerminalCoordinateField::Latitude,
            state: LiveTerminalCoordinateGap::Null,
        }
    );
    let replaced = project_live_terminal_json(
        &cache,
        "5",
        "2026-07-28",
        Some(TerminalPoint {
            latitude: 47.98,
            longitude: -122.35,
        }),
        &mut bulletin_authority,
        convert_fixture,
    );
    assert!(replaced.is_ok());
}

/// Partial camera state and nullable owner URLs never become fabricated complete Camera values.
#[test]
fn reports_camera_shape_gaps() {
    let mut cache = WsfRefreshTerminalCache::new();
    let incomplete = WsfCameraModelCache::new()
        .construct::<Infallible>(CameraRefreshRecord::Configured(ConfiguredCameraRecord {
            car_capacity: CameraPatchField::Absent,
            cars_to_boat: CameraPatchField::Absent,
            id: "partial".to_owned(),
            image: CameraPatchField::Absent,
            is_active: CameraPatchField::Absent,
            location: CameraPatchField::Absent,
            order_from_terminal: CameraPatchField::Absent,
            owner: CameraPatchField::Absent,
            terminal_id: CameraPatchField::Absent,
            title: CameraPatchField::Absent,
        }))
        .expect("partial camera");
    let mut static_authority = StaticAuthority { include: true };
    cache
        .get_or_create(
            record(
                "5",
                "Clinton",
                Vec::new(),
                vec![incomplete],
                WsfTerminalCoordinatePresence::Value(47.9),
                WsfTerminalCoordinatePresence::Value(-122.3),
            ),
            &mut static_authority,
        )
        .expect("terminal");
    let mut bulletin_authority = BulletinAuthority;
    let partial = project_live_terminal_json(
        &cache,
        "5",
        "2026-07-28",
        None,
        &mut bulletin_authority,
        convert_fixture,
    );
    assert!(matches!(
        partial,
        Err(LiveTerminalProjectionError::Gap(
            LiveTerminalProjectionGap::IncompleteCamera { camera_id }
        )) if camera_id == "partial"
    ));
    let terminal = cache.get("5").expect("terminal");
    let deferred = with_live_terminal_projection_source(
        &terminal,
        None,
        &mut bulletin_authority,
        |source, _authority| match source {
            LiveTerminalProjectionSource::DeferredIntegrity { gap, input } => {
                assert_eq!(input.camera_ids, ["partial"]);
                TerminalProjectionSource::DeferredIntegrity(input).with_camera_ids(|ids| {
                    assert_eq!(ids, ["partial"]);
                });
                gap
            }
            LiveTerminalProjectionSource::Complete(_) => panic!("camera gap must defer"),
        },
    )
    .expect("representable camera gap");
    assert_eq!(
        deferred,
        LiveTerminalProjectionGap::IncompleteCamera {
            camera_id: "partial".to_owned(),
        }
    );

    let mut cache = WsfRefreshTerminalCache::new();
    cache
        .get_or_create(
            record(
                "5",
                "Clinton",
                Vec::new(),
                vec![complete_camera(WsfCameraOwnerUrl::Null)],
                WsfTerminalCoordinatePresence::Value(47.9),
                WsfTerminalCoordinatePresence::Value(-122.3),
            ),
            &mut static_authority,
        )
        .expect("terminal");
    let nullable = project_live_terminal_json(
        &cache,
        "5",
        "2026-07-28",
        None,
        &mut bulletin_authority,
        convert_fixture,
    );
    assert!(matches!(
        nullable,
        Err(LiveTerminalProjectionError::Gap(
            LiveTerminalProjectionGap::CameraOwnerUrl { camera_id }
        )) if camera_id == "camera-1"
    ));
}

/// HTML converter rejection propagates without raw markup or replacement text.
#[test]
fn propagates_html_conversion_rejection() {
    let (cache, mut bulletin_authority) = linked_cache();
    let result = project_live_terminal_json(
        &cache,
        "5",
        "2026-07-28",
        None,
        &mut bulletin_authority,
        |_, _| Err::<String, _>("converter unavailable"),
    );
    assert_eq!(
        result,
        Err(LiveTerminalProjectionError::Projection(
            TerminalProjectionError::HtmlToPlainText("converter unavailable")
        ))
    );
}
