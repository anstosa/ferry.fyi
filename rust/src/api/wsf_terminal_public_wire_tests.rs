use std::{
    convert::Infallible,
    future::{Future, Ready, ready},
    task::{Context, Poll, Waker},
};

use super::*;
use crate::jobs::{
    wsf_bulletin_cache::{
        WsfBulletinCache, WsfBulletinHandle, WsfBulletinInput, WsfBulletinNormalizationAuthority,
    },
    wsf_camera_model_cache::{WsfCameraHandle, WsfCameraModelCache},
    wsf_camera_refresh::{
        CameraImageRecord, CameraLocationRecord, CameraRefreshRecord, WsfCameraRecord,
    },
    wsf_route_model_cache::{WsfRouteHandle, WsfRouteModelCache},
    wsf_route_refresh::{WsfRouteDetails, WsfRouteProjection},
    wsf_terminal_refresh::{TerminalCacheRecord, TerminalWaitTimeRecord},
    wsf_terminal_static_authority::WsfTerminalStaticAuthority,
};
use crate::persistence::wsf_terminal_docks_sql::{
    WSF_TERMINAL_DOCKS_SCAN_SQL, WsfTerminalDockSqlRow, WsfTerminalDockSqlTransport,
    WsfTerminalDockTimestamp,
};

/// supply the exact alias normalization used by the source oracle fixture.
struct BulletinAuthority;

impl WsfBulletinNormalizationAuthority for BulletinAuthority {
    type HtmlError = Infallible;
    type ParsedUrl = String;

    /// return fixture HTML unchanged.
    fn html_to_text(&mut self, html: &str) -> Result<String, Self::HtmlError> {
        Ok(html.to_owned())
    }

    /// resolve fixture route-title aliases through retained terminal abbreviations.
    fn terminal_abbreviation(&mut self, alias: &str) -> Option<String> {
        match alias {
            "SEA" => Some("SEA".to_owned()),
            "BBI" => Some("BBG".to_owned()),
            _ => None,
        }
    }

    /// resolve no static slug in the empty fixture.
    fn static_terminal_slug(&mut self, _terminal_id: &str) -> Option<String> {
        None
    }

    /// reject URL parsing in the empty fixture.
    fn parse_whatwg_url(&mut self, _url: &str, _base: &str) -> Option<Self::ParsedUrl> {
        None
    }

    /// return the unused fixture hostname.
    fn whatwg_hostname(&self, _parsed: &Self::ParsedUrl) -> String {
        String::new()
    }

    /// return the unused fixture pathname.
    fn whatwg_pathname(&self, _parsed: &Self::ParsedUrl) -> String {
        String::new()
    }

    /// return the unused fixture query.
    fn whatwg_search(&self, _parsed: &Self::ParsedUrl) -> String {
        String::new()
    }

    /// return the unused fixture fragment.
    fn whatwg_hash(&self, _parsed: &Self::ParsedUrl) -> String {
        String::new()
    }

    /// retain the unused fixture pathname.
    fn set_whatwg_pathname(&mut self, parsed: &mut Self::ParsedUrl, pathname: &str) {
        *parsed = pathname.to_owned();
    }

    /// clone the unused fixture URL.
    fn whatwg_href(&self, parsed: &Self::ParsedUrl) -> String {
        parsed.clone()
    }

    /// reject every unused fixture host.
    fn is_ferry_fyi_public_host(&mut self, _hostname: &str) -> bool {
        false
    }
}

/// build the included and source-suppressed bulletin handles.
fn bulletins(authority: &mut BulletinAuthority) -> Vec<WsfBulletinHandle> {
    let mut cache = WsfBulletinCache::default();
    let included = cache
        .get_or_update(
            &WsfBulletinInput {
                body_html: "<p>Body</p>".to_owned(),
                body_text: Some("Body".to_owned()),
                date: 0.0,
                terminal_id: "7".to_owned(),
                title: "SEA/BBI - Alert - Fixture bulletin".to_owned(),
                url: None,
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
                date: 0.0,
                terminal_id: "7".to_owned(),
                title: "SEA/BBI - Delay - Service update".to_owned(),
                url: None,
            },
            authority,
        )
        .expect("ignored bulletin")
        .bulletin;
    assert!(!included.publication().ignore_all);
    assert!(ignored.publication().ignore_all);
    vec![included, ignored]
}

/// build one complete retained Camera matching the source oracle fixture.
fn camera() -> WsfCameraHandle {
    WsfCameraModelCache::new()
        .construct::<Infallible>(CameraRefreshRecord::Wsf(WsfCameraRecord {
            car_capacity: None,
            cars_to_boat: Some(0),
            id: "fixture-camera".to_owned(),
            image: CameraImageRecord {
                height: 480.0,
                url: "https://images.test/camera.jpg".to_owned(),
                width: 640.0,
            },
            is_active: false,
            location: CameraLocationRecord {
                latitude: 47.6,
                longitude: -122.3,
            },
            order_from_terminal: 0,
            owner: None,
            terminal_id: "7".to_owned(),
            title: "Fixture camera".to_owned(),
        }))
        .expect("complete camera")
}

/// build one retained Route matching the source oracle fixture.
fn route() -> WsfRouteHandle<WsfRouteStaticMetadata> {
    let mut cache = WsfRouteModelCache::new();
    cache
        .get_or_create(
            WsfRouteProjection {
                details: WsfRouteDetails {
                    abbreviation: "sea-bi".to_owned(),
                    crossing_time: 35.0,
                    description: "Seattle / Bainbridge Island".to_owned(),
                    route_id: "42".to_owned(),
                },
                static_data: WsfRouteStaticMetadata {
                    date: Some(""),
                    average_vehicle_capacity: Some(270.0),
                    ..WsfRouteStaticMetadata::default()
                },
            },
            vec!["7".to_owned(), "5".to_owned()],
        )
        .route
}

/// build one provider-order record matching the actual source oracle fixture.
fn record_with_children(
    id: &str,
    bulletins: Vec<WsfBulletinHandle>,
    cameras: Vec<WsfCameraHandle>,
) -> TerminalCacheRecord<WsfBulletinHandle, WsfCameraHandle> {
    TerminalCacheRecord {
        abbreviation: "UP".to_owned(),
        bulletins,
        cameras,
        has_elevator: false,
        has_food: false,
        has_overhead_loading: true,
        has_restroom: true,
        has_waiting_room: false,
        id: id.to_owned(),
        info: TerminalInfoRecord {
            ada: WsfTerminalTextPresence::Null,
            airport: String::new(),
            bicycle: WsfTerminalTextPresence::Value("bike".to_owned()),
            construction: WsfTerminalTextPresence::Absent,
            food: WsfTerminalTextPresence::Value("food".to_owned()),
            lost: WsfTerminalTextPresence::Null,
            motorcycle: WsfTerminalTextPresence::Value("motorcycle".to_owned()),
            parking: "parking".to_owned(),
            security: WsfTerminalTextPresence::Value("security".to_owned()),
            train: WsfTerminalTextPresence::Value("train".to_owned()),
            truck: WsfTerminalTextPresence::Value("truck".to_owned()),
        },
        latitude: WsfTerminalCoordinatePresence::Null,
        location_address: TerminalAddressRecord {
            city: WsfTerminalTextPresence::Value("Seattle".to_owned()),
            line_one: WsfTerminalTextPresence::Value("line 1".to_owned()),
            line_two: WsfTerminalTextPresence::Null,
            state: WsfTerminalTextPresence::Value("WA".to_owned()),
            zip: WsfTerminalTextPresence::Absent,
        },
        location_link: WsfTerminalTextPresence::Value("map".to_owned()),
        location_order: WsfTerminalLocationOrder::Provider,
        longitude: WsfTerminalCoordinatePresence::Absent,
        name: "Upstream".to_owned(),
        terminal_url: format!(
            "https://wsdot.com/ferries/vesselwatch/terminaldetail.aspx?terminalid={id}"
        ),
        wait_times: vec![TerminalWaitTimeRecord {
            description: "wait".to_owned(),
            time: 0.0,
            title: WsfTerminalTextPresence::Null,
        }],
    }
}

/// build one provider-order record without nested child models.
fn record(id: &str) -> TerminalCacheRecord<WsfBulletinHandle, WsfCameraHandle> {
    record_with_children(id, Vec::new(), Vec::new())
}

/// retain one deterministic SQL result and exact invocation count.
struct DockTransport {
    calls: usize,
    result: Option<Result<Vec<WsfTerminalDockSqlRow>, &'static str>>,
}

impl DockTransport {
    /// construct one single-use dock transport result.
    fn new(result: Result<Vec<WsfTerminalDockSqlRow>, &'static str>) -> Self {
        Self {
            calls: 0,
            result: Some(result),
        }
    }
}

impl WsfTerminalDockSqlTransport for DockTransport {
    type Error = &'static str;
    type LoadFuture<'a> = Ready<Result<Vec<WsfTerminalDockSqlRow>, Self::Error>>;

    /// return the exact prepared driver outcome without performing I/O.
    fn load_terminal_docks<'a>(&'a mut self, sql: &'static str) -> Self::LoadFuture<'a> {
        assert_eq!(sql, WSF_TERMINAL_DOCKS_SCAN_SQL);
        self.calls += 1;
        ready(self.result.take().expect("single dock scan"))
    }
}

/// build one actual SQL row whose dock coordinates reach the public wire.
fn dock_row(id: &str, latitude: f64, longitude: f64) -> WsfTerminalDockSqlRow {
    WsfTerminalDockSqlRow {
        terminal_id: id.to_owned(),
        booth_latitude: None,
        booth_longitude: None,
        dock_latitude: Some(latitude),
        dock_longitude: Some(longitude),
        created_at: WsfTerminalDockTimestamp { unix_micros: 0 },
        updated_at: WsfTerminalDockTimestamp { unix_micros: 0 },
    }
}

/// poll one fixture future that must complete without a runtime.
fn ready_now<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    match future.as_mut().poll(&mut context) {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("fixture future unexpectedly pending"),
    }
}

/// return one shared actual-source byte fixture.
fn wire_case(name: &str) -> &'static str {
    include_str!("wsf_terminal_public_wire_cases.tsv")
        .lines()
        .skip(1)
        .find_map(|line| {
            let (case, json) = line.split_once('\t')?;
            (case == name).then_some(json)
        })
        .expect("wire fixture case")
}

/// decode one successful wire result as UTF-8.
fn wire(result: Result<Vec<u8>, WsfTerminalPublicWireError>) -> String {
    String::from_utf8(result.expect("terminal wire")).expect("UTF-8 terminal JSON")
}

/// preserve actual presence, location order, links, docks and static fields byte-for-byte.
#[test]
fn actual_terminal_public_wire_matches_typescript_model_and_service() {
    let mut cache = WsfRefreshTerminalCache::<WsfRouteStaticMetadata>::new();
    let mut static_authority = WsfTerminalStaticAuthority;
    let mut bulletin_authority = BulletinAuthority;
    let root = cache
        .get_or_create(
            record_with_children("7", bulletins(&mut bulletin_authority), vec![camera()]),
            &mut static_authority,
        )
        .expect("root terminal")
        .terminal;
    assert_eq!(
        wire(encode_wsf_terminal_public_wire(
            &root,
            &BTreeMap::new(),
            &mut bulletin_authority,
        )),
        wire_case("provider-unlinked")
    );

    let mate = cache
        .get_or_create(record("5"), &mut static_authority)
        .expect("mate terminal")
        .terminal;
    assert_eq!(
        wire(encode_wsf_terminal_public_wire(
            &mate,
            &BTreeMap::new(),
            &mut bulletin_authority,
        )),
        wire_case("static-unlinked")
    );
    cache.link(&mate, Vec::new(), Vec::new());
    cache
        .save(&mate, &mut static_authority)
        .expect("save linked mate");
    cache.link(&root, vec![mate.payload_handle()], vec![route()]);
    cache
        .save(&root, &mut static_authority)
        .expect("save linked root");
    let linked = wire(encode_wsf_terminal_public_wire(
        &root,
        &BTreeMap::new(),
        &mut bulletin_authority,
    ));
    assert_eq!(linked, wire_case("provider-linked"));

    let docks = BTreeMap::from([
        (
            "5".to_owned(),
            TerminalPoint {
                latitude: 47.98,
                longitude: -122.35,
            },
        ),
        (
            "7".to_owned(),
            TerminalPoint {
                latitude: 47.62,
                longitude: -122.32,
            },
        ),
    ]);
    assert_eq!(
        wire(encode_wsf_terminal_public_wire(
            &root,
            &docks,
            &mut bulletin_authority,
        )),
        wire_case("provider-docked")
    );

    let available = read_wsf_public_terminal_wire(
        &cache,
        "7",
        TerminalDockReadOutcome::Failed,
        &mut bulletin_authority,
        || panic!("available terminal must not sample readiness"),
    )
    .expect("available terminal");
    assert_eq!(
        available,
        WsfPublicTerminalWireResult::Available(linked.as_bytes().to_vec())
    );
    assert_eq!(
        read_wsf_public_terminal_wire(
            &cache,
            "missing",
            TerminalDockReadOutcome::Failed,
            &mut bulletin_authority,
            || false,
        )
        .expect("warming terminal"),
        WsfPublicTerminalWireResult::Warming
    );
    assert_eq!(
        read_wsf_public_terminal_wire(
            &cache,
            "missing",
            TerminalDockReadOutcome::Failed,
            &mut bulletin_authority,
            || true,
        )
        .expect("missing terminal"),
        WsfPublicTerminalWireResult::NotFound
    );

    let directory = wire(encode_wsf_terminal_directory_wire(
        &cache,
        TerminalDockReadOutcome::Completed(docks.clone()),
        &mut bulletin_authority,
    ));
    assert_eq!(directory, wire_case("directory-docked"));

    let mut missed_transport = DockTransport::new(Err("must stay unread"));
    let mut warnings = Vec::new();
    assert_eq!(
        ready_now(read_wsf_public_terminal_wire_from_sql(
            cache.get("missing"),
            &mut missed_transport,
            &mut |warning| warnings.push(warning),
            &mut bulletin_authority,
            || false,
        ))
        .expect("async warming terminal"),
        WsfPublicTerminalWireResult::Warming
    );
    assert_eq!(missed_transport.calls, 0);
    assert!(warnings.is_empty());

    let mut failed_transport = DockTransport::new(Err("private dock failure"));
    assert_eq!(
        ready_now(read_wsf_public_terminal_wire_from_sql(
            cache.get("7"),
            &mut failed_transport,
            &mut |warning| warnings.push(warning),
            &mut bulletin_authority,
            || panic!("available async terminal must not sample readiness"),
        ))
        .expect("async available terminal"),
        WsfPublicTerminalWireResult::Available(linked.as_bytes().to_vec())
    );
    assert_eq!(failed_transport.calls, 1);
    assert_eq!(
        warnings,
        vec![WsfTerminalPublicDockWarning::FallbackToWsfLocations]
    );
    assert_eq!(
        warnings[0].message(),
        "Terminal dock overrides unavailable; using WSF locations"
    );

    let mut directory_transport = DockTransport::new(Ok(vec![
        dock_row("5", 47.98, -122.35),
        dock_row("7", 47.62, -122.32),
    ]));
    let directory = cache.read_view();
    let async_directory = wire(ready_now(encode_wsf_terminal_directory_wire_from_sql(
        &directory,
        &mut directory_transport,
        &mut |warning| warnings.push(warning),
        &mut bulletin_authority,
    )));
    assert_eq!(async_directory, wire_case("directory-docked"));
    assert_eq!(directory_transport.calls, 1);
    assert_eq!(warnings.len(), 1);
    println!(
        "TRACE [\"terminal-public-wire\",[{:?},{:?},{:?},{:?},{:?},{:?}]]",
        wire_case("provider-unlinked"),
        wire_case("provider-linked"),
        wire_case("provider-docked"),
        wire_case("static-unlinked"),
        wire_case("directory-docked"),
        wire_case("purged-mate-retained")
    );
    println!(
        "TRACE [\"terminal-public-read\",[\"available\",\"warming\",\"not-found\",\"available\"]]"
    );
}

/// retain the exact old live mate object through purge and same-ID recreation.
#[test]
fn purged_mate_serializes_retained_live_payload_instead_of_replacement() {
    let mut cache = WsfRefreshTerminalCache::<WsfRouteStaticMetadata>::new();
    let mut static_authority = WsfTerminalStaticAuthority;
    let mut bulletin_authority = BulletinAuthority;
    let root = cache
        .get_or_create(
            record_with_children("7", bulletins(&mut bulletin_authority), vec![camera()]),
            &mut static_authority,
        )
        .expect("root terminal")
        .terminal;
    let old_mate = cache
        .get_or_create(record("5"), &mut static_authority)
        .expect("old mate")
        .terminal;
    cache.link(&old_mate, Vec::new(), Vec::new());
    cache.link(&root, vec![old_mate.payload_handle()], vec![route()]);
    cache
        .save(&root, &mut static_authority)
        .expect("save retained mate link");
    let retained = root.publication().links.as_ref().expect("root links").mates[0].clone();
    cache.purge("5").expect("purge old mate");
    let mut replacement_record = record("5");
    replacement_record.info.airport = "replacement".to_owned();
    let replacement = cache
        .get_or_create(replacement_record, &mut static_authority)
        .expect("replacement mate")
        .terminal;
    assert!(!retained.same_object(&replacement.payload_handle()));

    let mut old_update = old_mate.publication().record.as_ref().clone();
    old_update.info.airport = "old-live".to_owned();
    cache
        .update::<Infallible>(&old_mate, old_update)
        .expect("update retained old mate");
    assert_eq!(retained.publication().record.info.airport, "old-live");
    assert_eq!(replacement.publication().record.info.airport, "replacement");
    assert_eq!(
        wire(encode_wsf_terminal_public_wire(
            &root,
            &BTreeMap::new(),
            &mut bulletin_authority,
        )),
        wire_case("purged-mate-retained")
    );
}
