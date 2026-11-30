//! Exercise decoded WSF job projections through the accepted JSON view.

#![forbid(unsafe_code)]

use crate::wsf_camera_refresh::{WsfCameraOwnerUrl, WsfCamerasResponse};
use crate::wsf_json_provider::{
    WsfJsonBodyDelivery, WsfJsonDelivery, WsfJsonHeaderOutcome, WsfJsonOutcome, WsfJsonProvider,
    WsfJsonReceipt, WsfJsonRequest, WsfJsonTimeout, WsfJsonTransport,
};
use crate::wsf_json_shape::{WsfJsonActual, WsfJsonExpected};
use crate::wsf_metadata_json::{
    WSF_CAMERAS_URL, WSF_TERMINAL_CACHE_URL, WSF_TERMINAL_VERBOSE_URL, WSF_VESSEL_CACHE_URL,
    WSF_VESSEL_VERBOSE_URL, project_wsf_cameras, project_wsf_verbose_terminals,
    project_wsf_verbose_vessels,
};
use crate::wsf_schedule_pair_refresh::WsfScheduleLoadingRule;
use crate::wsf_schedule_route_json::{
    project_wsf_route_details, project_wsf_route_mates, project_wsf_schedule_cache_flush_date,
    project_wsf_schedule_response, project_wsf_schedule_valid_range, wsf_route_details_url,
    wsf_schedule_cache_flush_url, wsf_schedule_pair_url, wsf_schedule_valid_range_url,
    wsf_terminals_and_mates_url,
};
use crate::wsf_terminal_refresh::{WsfTerminalCoordinatePresence, WsfTerminalTextPresence};
use crate::wsf_vessel_metadata_refresh::{WsfVesselMetadataNumber, map_vessel_metadata};
use js_json_text::{Json, Kind};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Node(usize);

enum Value {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<Node>),
    Object(HashMap<String, Node>),
}

#[derive(Default)]
struct Fixture {
    values: Vec<Value>,
}

impl Fixture {
    /// Store one fixture value and return its stable node.
    fn push(&mut self, value: Value) -> Node {
        let node = Node(self.values.len());
        self.values.push(value);
        node
    }

    /// Store an explicit JSON null.
    fn null(&mut self) -> Node {
        self.push(Value::Null)
    }

    /// Store one decoded boolean.
    fn bool(&mut self, value: bool) -> Node {
        self.push(Value::Bool(value))
    }

    /// Store one decoded number.
    fn number(&mut self, value: f64) -> Node {
        self.push(Value::Number(value))
    }

    /// Store one decoded string.
    fn string(&mut self, value: &str) -> Node {
        self.push(Value::String(value.to_owned()))
    }

    /// Store one dense provider array.
    fn array(&mut self, values: Vec<Node>) -> Node {
        self.push(Value::Array(values))
    }

    /// Store one own-field-only provider object.
    fn object(&mut self, fields: Vec<(&str, Node)>) -> Node {
        self.push(Value::Object(
            fields
                .into_iter()
                .map(|(name, node)| (name.to_owned(), node))
                .collect(),
        ))
    }
}

impl Json for Fixture {
    type Node = Node;

    /// Expose one decoded JSON kind without coercion.
    fn kind(&self, node: Self::Node) -> Kind<'_> {
        match &self.values[node.0] {
            Value::Null => Kind::Null,
            Value::Bool(value) => Kind::Bool(*value),
            Value::Number(value) => Kind::Number(*value),
            Value::String(value) => Kind::String(value),
            Value::Array(_) => Kind::Array,
            Value::Object(_) => Kind::Object,
        }
    }

    /// Read one own object field.
    fn field(&self, node: Self::Node, name: &str) -> Option<Self::Node> {
        match &self.values[node.0] {
            Value::Object(fields) => fields.get(name).copied(),
            _ => None,
        }
    }

    /// Return only dense array lengths.
    fn array_len(&self, node: Self::Node) -> Option<usize> {
        match &self.values[node.0] {
            Value::Array(values) => Some(values.len()),
            _ => None,
        }
    }

    /// Read one dense array element at its original index.
    fn array_item(&self, node: Self::Node, index: usize) -> Option<Self::Node> {
        match &self.values[node.0] {
            Value::Array(values) => values.get(index).copied(),
            _ => None,
        }
    }
}

/// Build a two-combo schedule where only the first combo is consumed.
fn schedule_fixture() -> (Fixture, Node) {
    let mut json = Fixture::default();
    let arriving_one = json.string("/Date(1001499-0700)/");
    let departing_one = json.string("/Date(1000500-0700)/");
    let loading_one = json.number(1.0);
    let vessel_one = json.number(11.0);
    let vessel_name_one = json.null();
    let vessel_position_one = json.null();
    let time_one = json.object(vec![
        ("ArrivingTime", arriving_one),
        ("DepartingTime", departing_one),
        ("LoadingRule", loading_one),
        ("VesselID", vessel_one),
        ("VesselName", vessel_name_one),
        ("VesselPositionNum", vessel_position_one),
    ]);
    let arriving_two = json.null();
    let departing_two = json.string("/Date(2000000-0700)/");
    let loading_two = json.number(3.0);
    let vessel_two = json.number(12.0);
    let vessel_name_two = json.string("Second");
    let vessel_position_two = json.number(2.0);
    let time_two = json.object(vec![
        ("ArrivingTime", arriving_two),
        ("DepartingTime", departing_two),
        ("LoadingRule", loading_two),
        ("VesselID", vessel_two),
        ("VesselName", vessel_name_two),
        ("VesselPositionNum", vessel_position_two),
    ]);
    let times = json.array(vec![time_one, time_two]);
    let first_combo = json.object(vec![("Times", times)]);
    let ignored = json.string("ignored-invalid-combo");
    let combos = json.array(vec![first_combo, ignored]);
    let root = json.object(vec![("TerminalCombos", combos)]);
    (json, root)
}

/// Preserve first-combo selection, nullable fields, positions, and loading rules.
#[test]
fn schedule_projection_consumes_only_first_combo() {
    let (json, root) = schedule_fixture();
    let response = project_wsf_schedule_response(&json, root)
        .expect("valid first combo")
        .expect("present schedule response");
    assert_eq!(response.terminal_combos.len(), 1);
    let times = &response.terminal_combos[0].times;
    assert_eq!(times.len(), 2);
    assert_eq!(
        times[0].arriving_time.as_deref(),
        Some("/Date(1001499-0700)/")
    );
    assert_eq!(times[0].vessel_name, None);
    assert_eq!(times[0].vessel_position, None);
    assert_eq!(times[0].loading_rule, WsfScheduleLoadingRule::Passenger);
    assert!(times[0].loading_rule.allows_passengers());
    assert!(!times[0].loading_rule.allows_vehicles());
    assert_eq!(times[1].arriving_time, None);
    assert_eq!(times[1].vessel_position, Some(2.0));
    assert_eq!(times[1].loading_rule, WsfScheduleLoadingRule::Both);
    assert!(times[1].loading_rule.allows_passengers());
    assert!(times[1].loading_rule.allows_vehicles());

    let mut no_times = Fixture::default();
    let times = no_times.array(vec![]);
    let combo = no_times.object(vec![("Times", times)]);
    let combos = no_times.array(vec![combo]);
    let root = no_times.object(vec![("TerminalCombos", combos)]);
    let response = project_wsf_schedule_response(&no_times, root)
        .expect("empty times is valid")
        .expect("present schedule response");
    assert!(response.terminal_combos[0].times.is_empty());

    let mut empty = Fixture::default();
    let combos = empty.array(vec![]);
    let root = empty.object(vec![("TerminalCombos", combos)]);
    let error = project_wsf_schedule_response(&empty, root).expect_err("empty combo must fail");
    assert_eq!(error.path, "$.TerminalCombos[0]");
    assert_eq!(error.expected, WsfJsonExpected::Present);
    assert_eq!(error.actual, WsfJsonActual::Missing);
}

/// Preserve WSF date fallback, rounding, and nullable valid-range semantics.
#[test]
fn schedule_date_projection_matches_source_rounding_and_fallbacks() {
    let mut json = Fixture::default();
    let missing = json.null();
    assert_eq!(
        project_wsf_schedule_cache_flush_date(&json, missing),
        Ok(0.0)
    );
    let malformed = json.string("malformed");
    assert_eq!(
        project_wsf_schedule_cache_flush_date(&json, malformed),
        Ok(0.0)
    );
    let rounded = json.string("/Date(1000500-0700)/");
    assert_eq!(
        project_wsf_schedule_cache_flush_date(&json, rounded),
        Ok(1001.0)
    );
    let from = json.string("/Date(1000500-0700)/");
    let to = json.string("/Date(2000499-0700)/");
    let range = json.object(vec![("DateFrom", from), ("DateThru", to)]);
    let projected = project_wsf_schedule_valid_range(&json, range)
        .expect("valid range")
        .expect("present range");
    assert_eq!(projected.from, 1001.0);
    assert_eq!(projected.to, 2000.0);
    assert_eq!(project_wsf_schedule_valid_range(&json, missing), Ok(None));
}

/// Preserve mate source order and only the first route detail row.
#[test]
fn route_projection_preserves_mates_and_first_detail() {
    let mut json = Fixture::default();
    let depart_one = json.number(1.0);
    let arrive_one = json.number(2.0);
    let mate_one = json.object(vec![
        ("DepartingTerminalID", depart_one),
        ("ArrivingTerminalID", arrive_one),
    ]);
    let depart_two = json.number(3.0);
    let arrive_two = json.number(4.0);
    let mate_two = json.object(vec![
        ("DepartingTerminalID", depart_two),
        ("ArrivingTerminalID", arrive_two),
    ]);
    let mates_root = json.array(vec![mate_one, mate_two]);
    let mates = project_wsf_route_mates(&json, mates_root)
        .expect("valid mates")
        .expect("present mates");
    assert_eq!(mates[0].departing_terminal_id, "1");
    assert_eq!(mates[0].arriving_terminal_id, "2");
    assert_eq!(mates[1].departing_terminal_id, "3");

    let route_id = json.number(7.0);
    let abbreviation = json.string("FST");
    let description = json.string("First");
    let crossing = json.string("");
    let first = json.object(vec![
        ("RouteID", route_id),
        ("RouteAbbrev", abbreviation),
        ("Description", description),
        ("CrossingTime", crossing),
    ]);
    let ignored = json.string("ignored-second-row");
    let routes_root = json.array(vec![first, ignored]);
    let route = project_wsf_route_details(&json, routes_root)
        .expect("valid first route")
        .expect("present route");
    assert_eq!(route.route_id, "7");
    assert_eq!(route.abbreviation, "FST");
    assert_eq!(route.description, "First");
    assert_eq!(route.crossing_time, 0.0);
}

/// Build one complete camera feed with empty and nullable owner metadata.
fn camera_fixture() -> (Fixture, Node) {
    let mut json = Fixture::default();
    let terminal_one = json.number(1.0);
    let camera_one = camera_object(&mut json, 10.0, "", Some("https://owner.invalid"));
    let row_one = json.object(vec![
        ("TerminalID", terminal_one),
        ("FerryCamera", camera_one),
    ]);
    let terminal_two = json.number(2.0);
    let camera_two = camera_object(&mut json, 11.0, "WSDOT", None);
    let row_two = json.object(vec![
        ("TerminalID", terminal_two),
        ("FerryCamera", camera_two),
    ]);
    let terminal_three = json.number(3.0);
    let camera_three = camera_object(&mut json, 12.0, "owner", None);
    // remove only the provider owner URL property from this otherwise complete row
    if let Value::Object(fields) = &mut json.values[camera_three.0] {
        fields.remove("OwnerURL");
    }
    let row_three = json.object(vec![
        ("TerminalID", terminal_three),
        ("FerryCamera", camera_three),
    ]);
    let rows = json.array(vec![row_one, row_two, row_three]);
    let root = json.object(vec![("FeedContentList", rows)]);
    (json, root)
}

/// Build all fields consumed from one WSF camera row.
fn camera_object(json: &mut Fixture, id: f64, owner: &str, owner_url: Option<&str>) -> Node {
    let cam_id = json.number(id);
    let latitude = json.number(47.1 + id / 100.0);
    let longitude = json.number(-122.2);
    let title = json.string("Queue");
    let image_url = json.string("https://camera.invalid/image.jpg");
    let image_width = json.number(640.0);
    let image_height = json.number(480.0);
    let owner_name = json.string(owner);
    let owner_url = match owner_url {
        Some(value) => json.string(value),
        None => json.null(),
    };
    let active = json.bool(id == 10.0);
    json.object(vec![
        ("CamID", cam_id),
        ("Lat", latitude),
        ("Lon", longitude),
        ("Title", title),
        ("ImgURL", image_url),
        ("ImgWidth", image_width),
        ("ImgHeight", image_height),
        ("CamOwner", owner_name),
        ("OwnerURL", owner_url),
        ("IsActive", active),
    ])
}

/// Decode complete camera feed rows without collapsing nullable metadata.
#[test]
fn camera_projection_preserves_feed_order_and_full_metadata() {
    let (json, root) = camera_fixture();
    let Some(WsfCamerasResponse { feed_content_list }) =
        project_wsf_cameras(&json, root).expect("valid camera feed")
    else {
        panic!("present camera object must remain present")
    };
    assert_eq!(feed_content_list.len(), 3);
    assert_eq!(feed_content_list[0].terminal_id, 1);
    assert_eq!(feed_content_list[0].camera.id, 10);
    assert_eq!(feed_content_list[0].camera.owner_name.as_deref(), Some(""));
    assert_eq!(
        feed_content_list[0].camera.owner_url.as_deref(),
        Some("https://owner.invalid")
    );
    assert_eq!(feed_content_list[0].camera.image_width, 640.0);
    assert_eq!(feed_content_list[0].camera.image_height, 480.0);
    assert_eq!(
        feed_content_list[0].camera.image_url,
        "https://camera.invalid/image.jpg"
    );
    assert_eq!(feed_content_list[0].camera.title, "Queue");
    assert_eq!(feed_content_list[0].camera.longitude, -122.2);
    assert!(feed_content_list[0].camera.is_active);
    assert_eq!(
        feed_content_list[1].camera.owner_name.as_deref(),
        Some("WSDOT")
    );
    assert_eq!(
        feed_content_list[1].camera.owner_url,
        WsfCameraOwnerUrl::Null
    );
    assert_eq!(
        feed_content_list[2].camera.owner_url,
        WsfCameraOwnerUrl::Absent
    );
    assert!(!feed_content_list[1].camera.is_active);
}

/// Build the minimum complete verbose terminal with ordered nested arrays.
fn terminal_fixture() -> (Fixture, Node) {
    let mut json = Fixture::default();
    let first_title = json.string("First");
    let first_body = json.string("one");
    let first_date = json.string("/Date(1000500-0700)/");
    let first = json.object(vec![
        ("BulletinTitle", first_title),
        ("BulletinText", first_body),
        ("BulletinLastUpdated", first_date),
    ]);
    let second_title = json.string("Second");
    let second_body = json.string("two");
    let second_date = json.null();
    let second = json.object(vec![
        ("BulletinTitle", second_title),
        ("BulletinText", second_body),
        ("BulletinLastUpdated", second_date),
    ]);
    let bulletins = json.array(vec![first, second]);
    let wait_title = json.string("Route A");
    let wait_notes = json.string("Wait here");
    let wait_date = json.string("/Date(2000499-0700)/");
    let wait = json.object(vec![
        ("RouteName", wait_title),
        ("WaitTimeNotes", wait_notes),
        ("WaitTimeLastUpdated", wait_date),
    ]);
    let waits = json.array(vec![wait]);
    let abbreviation = json.string("TST");
    let elevator = json.bool(true);
    let food = json.bool(false);
    let overhead = json.bool(true);
    let restroom = json.bool(true);
    let terminal_id = json.number(7.0);
    let terminal_name = json.string("Test Terminal");
    let waiting_room = json.bool(false);
    let latitude = json.null();
    let ada = json.null();
    let address_line = json.string("");
    let map_link = json.null();
    let row = json.object(vec![
        ("TerminalAbbrev", abbreviation),
        ("Bulletins", bulletins),
        ("Elevator", elevator),
        ("FoodService", food),
        ("OverheadPassengerLoading", overhead),
        ("Restroom", restroom),
        ("TerminalID", terminal_id),
        ("TerminalName", terminal_name),
        ("WaitTimes", waits),
        ("WaitingRoom", waiting_room),
        ("Latitude", latitude),
        ("AdaInfo", ada),
        ("AddressLineOne", address_line),
        ("MapLink", map_link),
    ]);
    let root = json.array(vec![row]);
    (json, root)
}

/// Preserve bulletin and wait ordering, nullable fields, and source dates.
#[test]
fn terminal_projection_preserves_nested_order_and_dates() {
    let (json, root) = terminal_fixture();
    let mut terminal_batches =
        project_wsf_verbose_terminals(&json, root).expect("valid terminal batch");
    let terminals = terminal_batches.take().expect("present terminal array");
    assert_eq!(terminals.len(), 1);
    assert_eq!(terminals[0].terminal_id, 7);
    assert_eq!(terminals[0].latitude, WsfTerminalCoordinatePresence::Null);
    assert_eq!(
        terminals[0].longitude,
        WsfTerminalCoordinatePresence::Absent
    );
    assert_eq!(terminals[0].ada_info, WsfTerminalTextPresence::Null);
    assert_eq!(terminals[0].map_link, WsfTerminalTextPresence::Null);
    assert_eq!(
        terminals[0].address_line_one,
        WsfTerminalTextPresence::Value(String::new())
    );
    assert_eq!(
        terminals[0].address_line_two,
        WsfTerminalTextPresence::Absent
    );
    assert!(!terminals[0].waiting_room);
    assert_eq!(terminals[0].bulletins[0].title, "First");
    assert_eq!(terminals[0].bulletins[0].source_updated_at_seconds, 1001.0);
    assert_eq!(terminals[0].bulletins[1].title, "Second");
    assert_eq!(terminals[0].bulletins[1].source_updated_at_seconds, 0.0);
    assert_eq!(terminals[0].wait_times[0].title.as_deref(), Some("Route A"));
    assert_eq!(terminals[0].wait_times[0].source_updated_at_seconds, 2000.0);
}

/// Build one verbose vessel whose accepted mapper applies the reviewed override.
fn vessel_fixture() -> (Fixture, Node) {
    let mut json = Fixture::default();
    let class_id = json.number(4.0);
    let class = json.object(vec![("ClassID", class_id)]);
    let abbreviation = json.string("CHM");
    let accessible = json.bool(true);
    let beam = json.string("83");
    let deck_restroom = json.bool(false);
    let elevator = json.bool(true);
    let length = json.string("460");
    let galley = json.bool(true);
    let cabin_restroom = json.bool(true);
    let wifi = json.bool(false);
    let status = json.number(1.0);
    let speed = json.null();
    let tall_space = json.number(10.0);
    let regular_space = json.null();
    let year_rebuilt = json.null();
    let vessel_id = json.number(74.0);
    let vessel_name = json.string("Chimacum");
    let row = json.object(vec![
        ("Class", class),
        ("VesselAbbrev", abbreviation),
        ("ADAAccessible", accessible),
        ("Beam", beam),
        ("CarDeckRestroom", deck_restroom),
        ("Elevator", elevator),
        ("Length", length),
        ("MainCabinGalley", galley),
        ("MainCabinRestroom", cabin_restroom),
        ("PublicWifi", wifi),
        ("Status", status),
        ("SpeedInKnots", speed),
        ("TallDeckSpace", tall_space),
        ("RegDeckSpace", regular_space),
        ("YearRebuilt", year_rebuilt),
        ("VesselID", vessel_id),
        ("VesselName", vessel_name),
    ]);
    let root = json.array(vec![row]);
    (json, root)
}

/// Feed decoded vessel metadata through the accepted downstream mapper.
#[test]
fn vessel_projection_retains_nulls_and_applies_reviewed_override() {
    let (json, root) = vessel_fixture();
    let mut vessel_batches = project_wsf_verbose_vessels(&json, root).expect("valid vessel batch");
    let mut vessels = vessel_batches.take().expect("present vessel array");
    assert_eq!(vessels[0].regular_deck_space, WsfVesselMetadataNumber::Null);
    assert_eq!(vessels[0].horsepower, WsfVesselMetadataNumber::Absent);
    assert_eq!(vessels[0].speed_in_knots, WsfVesselMetadataNumber::Null);
    assert_eq!(vessels[0].year_rebuilt, WsfVesselMetadataNumber::Null);
    assert!(!vessels[0].public_wifi);
    let record = map_vessel_metadata(vessels.remove(0));
    assert!(record.has_wifi);
    assert_eq!(record.horsepower, WsfVesselMetadataNumber::Absent);
    assert_eq!(record.speed, WsfVesselMetadataNumber::Null);
    assert_eq!(record.year_rebuilt, WsfVesselMetadataNumber::Null);
    assert_eq!(record.vehicle_capacity, 10.0);
    assert!(record.in_service);
    assert!(record.vessel_watch_url.ends_with("Chimacum"));
}

#[derive(Default)]
struct Transport {
    request: Option<(String, String, String)>,
    receipt: Option<WsfJsonReceipt>,
}

impl WsfJsonTransport for Transport {
    type Error = &'static str;

    /// Capture exact physical request data and retain its opaque receipt.
    fn start_wsf_json(
        &mut self,
        request: WsfJsonRequest,
        receipt: WsfJsonReceipt,
    ) -> Result<(), Self::Error> {
        self.request = Some((
            request.method().into(),
            request.accept().into(),
            request.url().into(),
        ));
        self.receipt = Some(receipt);
        Ok(())
    }
}

/// Prove canonical URLs use the common request boundary and omit cache keys.
#[test]
fn canonical_urls_build_exact_gets_and_cache_flushes_omit_keys() {
    // validate fixed endpoints through the shared physical request builder
    for (url, credentialed) in [
        (WSF_CAMERAS_URL, true),
        (wsf_schedule_cache_flush_url(), false),
        (wsf_schedule_valid_range_url(), true),
        (WSF_TERMINAL_CACHE_URL, false),
        (WSF_TERMINAL_VERBOSE_URL, true),
        (WSF_VESSEL_CACHE_URL, false),
        (WSF_VESSEL_VERBOSE_URL, true),
    ] {
        let request = WsfJsonRequest::build(url, "fake key", WsfJsonTimeout::from_number(5_000.0))
            .expect("canonical URL");
        assert_eq!(request.method(), "GET");
        assert_eq!(request.accept(), "application/json");
        assert_eq!(
            request.url().contains("apiaccesscode=fake%20key"),
            credentialed
        );
    }
    // validate dynamic endpoints retain source segment order and credentials
    for url in [
        wsf_schedule_pair_url("2026-11-24", "1", "2"),
        wsf_terminals_and_mates_url("2026-11-24"),
        wsf_route_details_url("2026-11-24", "1", "2"),
    ] {
        let request = WsfJsonRequest::build(&url, "fake key", WsfJsonTimeout::from_number(5_000.0))
            .expect("canonical dynamic URL");
        assert_eq!(request.method(), "GET");
        assert_eq!(request.accept(), "application/json");
        assert!(request.url().ends_with("?apiaccesscode=fake%20key"));
    }
}

/// Preserve decoded null as each source job's ordinary absent-response branch.
#[test]
fn decoded_null_preserves_job_skip_without_shape_errors() {
    let mut json = Fixture::default();
    let root = json.null();
    assert_eq!(project_wsf_schedule_response(&json, root), Ok(None));
    assert_eq!(project_wsf_cameras(&json, root), Ok(None));
    assert_eq!(project_wsf_verbose_terminals(&json, root), Ok(None));
    assert_eq!(project_wsf_verbose_vessels(&json, root), Ok(None));
}

/// Keep a valid JSON shape failure outside provider offline classification.
#[test]
fn malformed_job_shape_is_typed_without_marking_provider_offline() {
    let mut provider = WsfJsonProvider::new();
    let mut transport = Transport::default();
    let _started = provider
        .start(
            &mut transport,
            WSF_CAMERAS_URL,
            "fake key",
            WsfJsonTimeout::from_number(5_000.0),
        )
        .expect("accepted request");
    let receipt = transport.receipt.take().expect("retained receipt");
    assert_eq!(
        transport.request,
        Some((
            "GET".into(),
            "application/json".into(),
            format!("{WSF_CAMERAS_URL}?apiaccesscode=fake%20key"),
        ))
    );
    let body_receipt = match provider
        .deliver_headers(
            &receipt,
            WsfJsonDelivery::<&'static str>::Response { status: 200 },
        )
        .expect("owned receipt")
    {
        WsfJsonHeaderOutcome::Body(receipt) => receipt,
        WsfJsonHeaderOutcome::Unavailable(_) => panic!("successful headers retain a body"),
    };
    let outcome = provider
        .deliver_body(
            &body_receipt,
            WsfJsonBodyDelivery::<&'static str>::Bytes,
            || b"{}",
            |_| Ok::<_, &'static str>(()),
        )
        .expect("owned body receipt");
    assert_eq!(outcome, WsfJsonOutcome::Value(()));
    assert!(!provider.status().offline());

    let mut json = Fixture::default();
    let root = json.object(vec![]);
    let error = project_wsf_cameras(&json, root).expect_err("missing feed must fail shape");
    assert_eq!(error.path, "$.FeedContentList");
    assert_eq!(error.expected, WsfJsonExpected::Present);
    assert_eq!(error.actual, WsfJsonActual::Missing);
    assert!(!provider.status().offline());
}
