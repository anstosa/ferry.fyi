//! Exercise decoded WSF short-cycle projections and accepted refresh actors.

#![forbid(unsafe_code)]

use crate::contract::{GpsDelayConfidence, MapPoint};
use crate::wsf_capacity_refresh::{
    CapacityCommittedLink, CapacityGroupCommit, CapacityGroupInput, CapacityGroupStats,
    WsfCapacityRefreshEffects, WsfCapacityRefreshResult, refresh_wsf_capacity,
};
use crate::wsf_corrected_departure::{CorrectedDepartureEffects, CorrectedDepartureSlot};
use crate::wsf_gps_delay::{
    FindGpsDelayLegInput, GpsDelayForLegInput, GpsDelaySchedule, GpsDelayScheduleSlot,
    GpsDelayTerminal, GpsDelayTerminalId, ResolveVesselDepartureInput, calculate_gps_delay_for_leg,
    find_gps_delay_leg, resolve_vessel_departure_time,
};
use crate::wsf_json_provider::{WsfJsonRequest, WsfJsonTimeout};
use crate::wsf_short_refresh_json::{
    WSF_CAPACITY_URL, WSF_VESSEL_LOCATIONS_URL, WsfOptionalNullable, project_wsf_capacity,
    project_wsf_vessel_locations,
};
use crate::wsf_vessel_status_projection::{
    WsfCachedVesselStatus, WsfCorrectedDepartureReceipt, WsfVesselStatusInfo,
    WsfVesselStatusProjectionEffects, WsfVesselStatusSchedules, WsfVesselStatusUpdate,
    process_wsf_vessel_location,
};
use crate::wsf_vessel_status_refresh::{
    WsfVesselStatusEffects, WsfVesselStatusMutation, WsfVesselStatusPhase,
    refresh_wsf_vessel_status,
};
use js_json_text::{Json, Kind};
use std::collections::{HashMap, VecDeque};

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
    /// Store one decoded fixture value.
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

    /// Expose one decoded JSON kind.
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

    /// Read one dense array element.
    fn array_item(&self, node: Self::Node, index: usize) -> Option<Self::Node> {
        match &self.values[node.0] {
            Value::Array(values) => values.get(index).copied(),
            _ => None,
        }
    }
}

/// Build one physical capacity allocation group.
fn capacity_space(json: &mut Fixture, arrivals: &[i64], drive_up: f64) -> Node {
    let arrival_nodes = arrivals
        .iter()
        .map(|arrival| json.number(*arrival as f64))
        .collect();
    let arrivals = json.array(arrival_nodes);
    let display_drive_up = json.bool(true);
    let display_reservable = json.bool(true);
    let drive_up_count = json.number(drive_up);
    let max_count = json.number(100.0);
    let reservable_count = json.number(20.0);
    json.object(vec![
        ("ArrivalTerminalIDs", arrivals),
        ("DisplayDriveUpSpace", display_drive_up),
        ("DisplayReservableSpace", display_reservable),
        ("DriveUpSpaceCount", drive_up_count),
        ("MaxSpaceCount", max_count),
        ("ReservableSpaceCount", reservable_count),
    ])
}

/// Build one nested terminal-sailing-space response with stable group order.
fn capacity_fixture() -> (Fixture, Node) {
    let mut json = Fixture::default();
    let first = capacity_space(&mut json, &[2, 3], 60.0);
    let second = capacity_space(&mut json, &[4], 50.0);
    let spaces = json.array(vec![first, second]);
    let departure_time = json.string("/Date(1000000-0700)/");
    let cancelled = json.bool(false);
    let vessel = json.number(9.0);
    let departure = json.object(vec![
        ("Departure", departure_time),
        ("IsCancelled", cancelled),
        ("SpaceForArrivalTerminals", spaces),
        ("VesselID", vessel),
    ]);
    let departures = json.array(vec![departure]);
    let terminal_id = json.number(1.0);
    let terminal = json.object(vec![
        ("DepartingSpaces", departures),
        ("TerminalID", terminal_id),
    ]);
    let root = json.array(vec![terminal]);
    (json, root)
}

/// Preserve terminal, departure, group, and arrival ordering from decoded JSON.
#[test]
fn capacity_projection_preserves_nested_physical_groups() {
    let (mut json, root) = capacity_fixture();
    let terminals = project_wsf_capacity(&json, root)
        .expect("valid capacity shape")
        .expect("present capacity response");
    assert_eq!(terminals.len(), 1);
    assert_eq!(terminals[0].terminal_id, 1);
    assert_eq!(terminals[0].departures.len(), 1);
    assert_eq!(terminals[0].departures[0].vessel_id, 9);
    assert_eq!(terminals[0].departures[0].spaces.len(), 2);
    assert_eq!(
        terminals[0].departures[0].spaces[0].arrival_terminal_ids,
        [2, 3]
    );
    assert_eq!(
        terminals[0].departures[0].spaces[0].drive_up_space_count,
        Some(60.0)
    );
    assert_eq!(
        terminals[0].departures[0].spaces[1].arrival_terminal_ids,
        [4]
    );
    // preserve both live null counts without fabricating available space
    let terminal = json.array_item(root, 0).unwrap();
    let departures = json.field(terminal, "DepartingSpaces").unwrap();
    let departure = json.array_item(departures, 0).unwrap();
    let spaces = json.field(departure, "SpaceForArrivalTerminals").unwrap();
    let space = json.array_item(spaces, 0).unwrap();
    let null = json.null();
    // exercise both live nullable fields on one allocation group
    let Value::Object(fields) = &mut json.values[space.0] else {
        panic!("expected capacity group");
    };
    fields.insert("DriveUpSpaceCount".into(), null);
    fields.insert("ReservableSpaceCount".into(), null);

    let terminals = project_wsf_capacity(&json, root).unwrap().unwrap();
    let spaces = &terminals[0].departures[0].spaces;
    assert_eq!(spaces[0].drive_up_space_count, None);
    assert_eq!(spaces[0].reservable_space_count, None);
    assert_eq!(spaces[1].drive_up_space_count, Some(50.0));
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Schedule {
    key: &'static str,
    version: u8,
}

#[derive(Default)]
struct CapacityEffects {
    terminals: Option<Vec<crate::wsf_capacity_refresh::WsfCapacityTerminal>>,
    uuids: VecDeque<String>,
    commits: VecDeque<CapacityGroupCommit<Schedule, i32>>,
    inputs: Vec<CapacityGroupInput>,
    calls: Vec<String>,
}

impl WsfCapacityRefreshEffects for CapacityEffects {
    type Crossing = i32;
    type Error = &'static str;
    type Schedule = Schedule;
    type Vessel = String;

    /// Return the already-decoded provider batch.
    fn fetch_capacity(
        &mut self,
    ) -> Result<Option<Vec<crate::wsf_capacity_refresh::WsfCapacityTerminal>>, Self::Error> {
        self.calls.push("fetch".into());
        Ok(self.terminals.take())
    }

    /// Return one deterministic receive clock.
    fn now_ms(&mut self) -> i64 {
        self.calls.push("clock".into());
        125_999
    }

    /// Allocate stable poll then group identities.
    fn next_uuid(&mut self) -> String {
        let value = self.uuids.pop_front().expect("fixture UUID");
        self.calls.push(format!("uuid:{value}"));
        value
    }

    /// Resolve the source vessel once per departure.
    fn find_vessel(&mut self, provider_vessel_id: &str) -> Option<Self::Vessel> {
        self.calls.push(format!("vessel:{provider_vessel_id}"));
        Some("vessel-9".into())
    }

    /// Parse the source departure timestamp.
    fn parse_departure_time(&mut self, departure: &str) -> i64 {
        self.calls.push(format!("date:{departure}"));
        1_000
    }

    /// Return one already-committed physical-group transaction result.
    fn execute_group_transaction(
        &mut self,
        input: CapacityGroupInput,
        _vessel: Option<&Self::Vessel>,
    ) -> Result<CapacityGroupCommit<Self::Schedule, Self::Crossing>, Self::Error> {
        self.calls
            .push(format!("transaction:{}", input.allocation_group_id));
        self.inputs.push(input);
        Ok(self.commits.pop_front().expect("fixture commit"))
    }

    /// Publish predecessor repair before schedule links.
    fn publish_repaired_crossing(
        &mut self,
        crossing: &mut Self::Crossing,
    ) -> Result<(), Self::Error> {
        self.calls.push(format!("repair:{crossing}"));
        Ok(())
    }

    /// Expose the stable affected-schedule key.
    fn schedule_key(&mut self, schedule: &Self::Schedule) -> String {
        self.calls.push(format!("key:{}", schedule.version));
        schedule.key.into()
    }

    /// Publish one committed slot link.
    fn link_committed_slot(
        &mut self,
        schedule: &mut Self::Schedule,
        crossing: &Self::Crossing,
        _vessel: Option<&Self::Vessel>,
    ) -> Result<(), Self::Error> {
        self.calls
            .push(format!("link:{}:{crossing}", schedule.version));
        Ok(())
    }
}

/// Drive decoded capacity through committed effect ordering and aggregate counts.
#[test]
fn capacity_refresh_publishes_committed_effects_and_counts_in_order() {
    let (json, root) = capacity_fixture();
    let terminals = project_wsf_capacity(&json, root)
        .expect("valid capacity shape")
        .expect("present capacity response");
    let first = CapacityGroupCommit {
        links: vec![
            CapacityCommittedLink {
                crossing: 10,
                schedule: Some(Schedule {
                    key: "a",
                    version: 1,
                }),
                slot_present: true,
            },
            CapacityCommittedLink {
                crossing: 11,
                schedule: Some(Schedule {
                    key: "b",
                    version: 1,
                }),
                slot_present: false,
            },
        ],
        repaired_crossings: vec![99],
        stats: CapacityGroupStats {
            created_crossings: 1,
            marked_previous_full: 1,
            missing_schedule_links: 0,
            updated_crossings: 1,
        },
    };
    let second = CapacityGroupCommit {
        links: vec![CapacityCommittedLink {
            crossing: 12,
            schedule: Some(Schedule {
                key: "a",
                version: 2,
            }),
            slot_present: true,
        }],
        repaired_crossings: vec![],
        stats: CapacityGroupStats {
            created_crossings: 0,
            marked_previous_full: 0,
            missing_schedule_links: 1,
            updated_crossings: 1,
        },
    };
    let mut effects = CapacityEffects {
        terminals: Some(terminals),
        uuids: ["poll", "group-1", "group-2"]
            .into_iter()
            .map(str::to_owned)
            .collect(),
        commits: [first, second].into(),
        ..CapacityEffects::default()
    };
    let WsfCapacityRefreshResult::Refreshed {
        affected_schedules,
        committed_groups,
        linked_slots,
        stats,
        terminals,
    } = refresh_wsf_capacity(&mut effects).expect("complete refresh")
    else {
        panic!("present response must refresh")
    };
    assert_eq!(terminals, 1);
    assert_eq!(committed_groups, 2);
    assert_eq!(linked_slots, 2);
    assert_eq!(stats.created_crossings, 1);
    assert_eq!(stats.updated_crossings, 2);
    assert_eq!(stats.marked_previous_full, 1);
    assert_eq!(stats.missing_schedule_links, 1);
    assert_eq!(
        affected_schedules,
        [
            Schedule {
                key: "a",
                version: 2
            },
            Schedule {
                key: "b",
                version: 1
            },
        ]
    );
    assert_eq!(effects.inputs[0].arrival_ids, ["2", "3"]);
    assert_eq!(effects.inputs[0].poll_id, "poll");
    assert_eq!(effects.inputs[0].received_at, 125);
    assert_eq!(effects.inputs[0].reported_available, Some(80.0));
    assert_eq!(
        effects.calls,
        [
            "fetch",
            "clock",
            "uuid:poll",
            "vessel:9",
            "date:/Date(1000000-0700)/",
            "uuid:group-1",
            "transaction:group-1",
            "repair:99",
            "key:1",
            "link:1:10",
            "key:1",
            "uuid:group-2",
            "transaction:group-2",
            "key:2",
            "link:2:12",
        ]
    );
}

/// Build one location while preserving absent, null, and present option states.
fn vessel_location_fixture() -> (Fixture, Node) {
    let mut json = Fixture::default();
    let arriving = json.null();
    let at_dock = json.bool(true);
    let departing = json.number(1.0);
    let eta = json.string("/Date(2000000-0700)/");
    let eta_basis = json.null();
    let heading = json.number(90.0);
    let in_service = json.bool(true);
    let latitude = json.number(47.5);
    let left_dock = json.string("/Date(1000000-0700)/");
    let longitude = json.number(-122.5);
    let mmsi = json.number(123_456_789.0);
    let scheduled = json.string("/Date(900000-0700)/");
    let speed = json.number(12.5);
    let timestamp = json.string("/Date(1500000-0700)/");
    let vessel_id = json.number(9.0);
    let row = json.object(vec![
        ("ArrivingTerminalID", arriving),
        ("AtDock", at_dock),
        ("DepartingTerminalID", departing),
        ("Eta", eta),
        ("EtaBasis", eta_basis),
        ("Heading", heading),
        ("InService", in_service),
        ("Latitude", latitude),
        ("LeftDock", left_dock),
        ("Longitude", longitude),
        ("Mmsi", mmsi),
        ("ScheduledDeparture", scheduled),
        ("Speed", speed),
        ("TimeStamp", timestamp),
        ("VesselID", vessel_id),
    ]);
    let root = json.array(vec![row]);
    (json, root)
}

/// Preserve every source field and optional-nullable distinction.
#[test]
fn vessel_location_projection_preserves_source_fields_and_nullability() {
    let (json, root) = vessel_location_fixture();
    let locations = project_wsf_vessel_locations(&json, root)
        .expect("valid vessel shape")
        .expect("present vessel response");
    assert_eq!(locations.len(), 1);
    let location = &locations[0];
    assert_eq!(location.vessel_id, 9);
    assert_eq!(location.arriving_terminal_id, WsfOptionalNullable::Null);
    assert_eq!(location.eta_basis, WsfOptionalNullable::Null);
    assert_eq!(location.departing_terminal_id, 1);
    assert_eq!(location.eta.as_deref(), Some("/Date(2000000-0700)/"));
    assert_eq!(location.left_dock.as_deref(), Some("/Date(1000000-0700)/"));
    assert_eq!(
        location.scheduled_departure.as_deref(),
        Some("/Date(900000-0700)/")
    );
    assert_eq!(location.mmsi, Some(123_456_789.0));
    assert_eq!(location.heading, 90.0);
    assert_eq!(location.speed, 12.5);
    assert!(location.at_dock);
    assert!(location.in_service);
}

/// Treat explicit null date strings as the same source falsey fallback as omission.
#[test]
fn vessel_location_projection_accepts_explicit_null_dates() {
    let (mut json, root) = vessel_location_fixture();
    let eta = json.null();
    let left_dock = json.null();
    let scheduled_departure = json.null();
    let row = json.array_item(root, 0).expect("location row");
    let Value::Object(fields) = &mut json.values[row.0] else {
        panic!("location row must remain an object")
    };
    fields.insert("Eta".into(), eta);
    fields.insert("LeftDock".into(), left_dock);
    fields.insert("ScheduledDeparture".into(), scheduled_departure);
    let location = project_wsf_vessel_locations(&json, root)
        .expect("null source dates are valid")
        .expect("present vessel response")
        .remove(0);
    assert_eq!(location.eta, None);
    assert_eq!(location.left_dock, None);
    assert_eq!(location.scheduled_departure, None);
}

/// Build both short-cycle endpoints through the common credentialed request boundary.
#[test]
fn short_refresh_urls_build_exact_common_get_requests() {
    // verify both fixed endpoints retain the synthetic credential only in the physical URL
    for url in [WSF_CAPACITY_URL, WSF_VESSEL_LOCATIONS_URL] {
        let request = WsfJsonRequest::build(url, "fake key", WsfJsonTimeout::from_number(5_000.0))
            .expect("canonical short URL");
        assert_eq!(request.method(), "GET");
        assert_eq!(request.accept(), "application/json");
        assert_eq!(request.url(), format!("{url}?apiaccesscode=fake%20key"));
        assert_eq!(
            request.logged_url(),
            format!("{url}?apiaccesscode=[redacted]")
        );
    }
}

/// Build one route schedule with stable equal-distance and rollover candidates.
fn gps_schedule() -> Vec<GpsDelaySchedule> {
    vec![GpsDelaySchedule {
        mate_id: "2".into(),
        slots: vec![
            GpsDelayScheduleSlot {
                arrival_time: Some(1_600.0),
                departure_delta: None,
                time: 1_000.0,
                vessel_id: Some("9".into()),
            },
            GpsDelayScheduleSlot {
                arrival_time: Some(1_700.0),
                departure_delta: None,
                time: 1_100.0,
                vessel_id: Some("9".into()),
            },
            GpsDelayScheduleSlot {
                arrival_time: Some(8_600.0),
                departure_delta: None,
                time: 8_000.0,
                vessel_id: Some("9".into()),
            },
        ],
        terminal_id: "1".into(),
    }]
}

/// Build the directed terminal points consumed by rollover and GPS projection.
fn gps_terminals() -> Vec<GpsDelayTerminal> {
    vec![
        GpsDelayTerminal {
            id: "1".into(),
            location: MapPoint {
                latitude: 47.0,
                longitude: -122.0,
            },
        },
        GpsDelayTerminal {
            id: "2".into(),
            location: MapPoint {
                latitude: 47.0,
                longitude: -121.9,
            },
        },
    ]
}

/// Preserve stable closest-leg ties and the exact two-hour acceptance boundary.
#[test]
fn gps_leg_selection_is_stable_and_boundary_inclusive() {
    let schedules = gps_schedule();
    let terminals = gps_terminals();
    let tied = find_gps_delay_leg(FindGpsDelayLegInput {
        arrival_terminal_id: Some(GpsDelayTerminalId::Number(2.0)),
        departure_terminal_id: Some(GpsDelayTerminalId::Number(1.0)),
        scheduled_departure_time: Some(1_050.0),
        schedules: &schedules,
        terminals: &terminals,
        vessel_id: "9",
    })
    .expect("equal-distance candidate");
    assert_eq!(tied.scheduled_departure_time, 1_000.0);

    let at_boundary = find_gps_delay_leg(FindGpsDelayLegInput {
        arrival_terminal_id: Some(GpsDelayTerminalId::String("2")),
        departure_terminal_id: Some(GpsDelayTerminalId::String("1")),
        scheduled_departure_time: Some(15_200.0),
        schedules: &schedules,
        terminals: &terminals,
        vessel_id: "9",
    });
    assert_eq!(
        at_boundary.map(|leg| leg.scheduled_departure_time),
        Some(8_000.0)
    );
    let outside = find_gps_delay_leg(FindGpsDelayLegInput {
        scheduled_departure_time: Some(15_201.0),
        arrival_terminal_id: Some(GpsDelayTerminalId::String("2")),
        departure_terminal_id: Some(GpsDelayTerminalId::String("1")),
        schedules: &schedules,
        terminals: &terminals,
        vessel_id: "9",
    });
    assert_eq!(outside, None);
}

/// Preserve the exact early guard and latest eligible prior rollover slot.
#[test]
fn departure_rollover_respects_early_boundary_and_latest_prior() {
    let schedules = gps_schedule();
    let terminals = gps_terminals();
    let base = ResolveVesselDepartureInput {
        arrival_terminal_id: Some(GpsDelayTerminalId::Number(2.0)),
        departed_time: Some(7_700.0),
        departure_terminal_id: Some(GpsDelayTerminalId::Number(1.0)),
        is_at_dock: Some(false),
        now: Some(7_800.0),
        scheduled_departure_time: Some(8_000.0),
        schedules: &schedules,
        terminals: &terminals,
        vessel_id: "9",
        vessel_location: None,
    };
    assert_eq!(resolve_vessel_departure_time(base), Some(8_000.0));
    assert_eq!(
        resolve_vessel_departure_time(ResolveVesselDepartureInput {
            departed_time: Some(1_100.0),
            ..base
        }),
        Some(1_100.0)
    );
}

/// Calculate route progress, supporting-signal confidence, and rounded delay.
#[test]
fn gps_delay_calculation_projects_progress_and_supporting_signals() {
    let schedules = gps_schedule();
    let terminals = gps_terminals();
    let leg = find_gps_delay_leg(FindGpsDelayLegInput {
        arrival_terminal_id: Some(GpsDelayTerminalId::String("2")),
        departure_terminal_id: Some(GpsDelayTerminalId::String("1")),
        scheduled_departure_time: Some(1_000.0),
        schedules: &schedules,
        terminals: &terminals,
        vessel_id: "9",
    })
    .expect("exact leg");
    let vessel = MapPoint {
        latitude: 47.0,
        longitude: -121.95,
    };
    let details = calculate_gps_delay_for_leg(GpsDelayForLegInput {
        dock_delay_seconds: Some(30.0),
        eta_delay_seconds: Some(60.0),
        leg: &leg,
        now: 1_400.0,
        vessel_location: Some(&vessel),
    })
    .expect("valid route projection");
    assert_eq!(details.confidence, GpsDelayConfidence::High);
    assert_eq!(details.delay_seconds, 100.0);
    assert_eq!(details.signals.progress, 0.5);
    assert_eq!(details.signals.dock_delay_seconds, Some(30.0));
    assert_eq!(details.signals.eta_delay_seconds, Some(60.0));
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct ActorCrossing {
    departure_delta: Option<i64>,
    identity: u8,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct ActorSlot {
    crossing: ActorCrossing,
    time: i64,
    vessel_id: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct ActorSchedule {
    slots: Vec<ActorSlot>,
    terminal_id: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ActorError {
    CorrectionRejected,
    Start,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum ActorCall {
    AwaitCorrections(usize),
    AwaitCrossings(Vec<u8>),
    Clock,
    Fetch,
    Find(String),
    Ingest,
    LoadSchedules,
    LoadTerminals,
    Prune,
    Save(u8),
    Snapshot(u8),
    Start(u8, i64),
    Update(u8),
}

struct ActorEffects {
    calls: Vec<ActorCall>,
    fail_start: Option<u8>,
    locations: Option<Vec<crate::wsf_short_refresh_json::WsfVesselLocation>>,
    previous: WsfCachedVesselStatus,
    schedules: WsfVesselStatusSchedules<ActorSchedule>,
    terminals: Vec<GpsDelayTerminal>,
    updates: Vec<(u8, WsfVesselStatusUpdate)>,
}

impl ActorEffects {
    /// Build the cache, route, and correction context used by actor tests.
    fn new() -> Self {
        let correction_schedules = vec![ActorSchedule {
            slots: vec![
                ActorSlot {
                    crossing: ActorCrossing {
                        departure_delta: None,
                        identity: 7,
                    },
                    time: 100,
                    vessel_id: "9".into(),
                },
                ActorSlot {
                    crossing: ActorCrossing {
                        departure_delta: None,
                        identity: 8,
                    },
                    time: 110,
                    vessel_id: "10".into(),
                },
            ],
            terminal_id: "1".into(),
        }];
        let gps_schedules = vec![GpsDelaySchedule {
            mate_id: "2".into(),
            slots: vec![
                GpsDelayScheduleSlot {
                    arrival_time: Some(700.0),
                    departure_delta: None,
                    time: 100.0,
                    vessel_id: Some("9".into()),
                },
                GpsDelayScheduleSlot {
                    arrival_time: Some(710.0),
                    departure_delta: None,
                    time: 110.0,
                    vessel_id: Some("10".into()),
                },
                GpsDelayScheduleSlot {
                    arrival_time: Some(1_400.0),
                    departure_delta: None,
                    time: 800.0,
                    vessel_id: None,
                },
            ],
            terminal_id: "1".into(),
        }];
        Self {
            calls: Vec::new(),
            fail_start: None,
            locations: None,
            previous: WsfCachedVesselStatus {
                departure_delta: WsfOptionalNullable::Value(44.0),
                info: WsfVesselStatusInfo {
                    ada: WsfOptionalNullable::Value("lift".into()),
                    crossing: WsfOptionalNullable::Value("old".into()),
                },
                is_at_dock: WsfOptionalNullable::Value(false),
            },
            schedules: WsfVesselStatusSchedules {
                correction_schedules,
                gps_schedules,
            },
            terminals: gps_terminals(),
            updates: Vec::new(),
        }
    }
}

impl CorrectedDepartureEffects for ActorEffects {
    type Crossing = ActorCrossing;
    type CrossingObjectIdentity = u8;
    type Error = ActorError;
    type Schedule = ActorSchedule;
    type UpdateTask = u8;

    /// Return one correction schedule origin.
    fn schedule_terminal_id<'a>(&mut self, schedule: &'a Self::Schedule) -> &'a str {
        &schedule.terminal_id
    }

    /// Resolve one exact departure slot.
    fn corrected_slot(
        &mut self,
        schedule: &Self::Schedule,
        departure_time_seconds: i64,
    ) -> Option<CorrectedDepartureSlot<Self::Crossing>> {
        schedule
            .slots
            .iter()
            .find(|slot| slot.time == departure_time_seconds)
            .map(|slot| CorrectedDepartureSlot {
                assigned_vessel_id: Some(slot.vessel_id.clone()),
                crossing: Some(slot.crossing.clone()),
            })
    }

    /// Use explicit fixture identity rather than a business key.
    fn crossing_object_identity(
        &mut self,
        crossing: &Self::Crossing,
    ) -> Self::CrossingObjectIdentity {
        crossing.identity
    }

    /// Return the cached crossing delay.
    fn crossing_departure_delta(&mut self, crossing: &Self::Crossing) -> Option<i64> {
        crossing.departure_delta
    }

    /// Start one correction before the public vessel update.
    fn start_crossing_update(
        &mut self,
        crossing: Self::Crossing,
        departure_delta_seconds: i64,
    ) -> Result<Self::UpdateTask, Self::Error> {
        self.calls
            .push(ActorCall::Start(crossing.identity, departure_delta_seconds));
        // model an async function setup rejection as a deferred receipt
        if self.fail_start == Some(crossing.identity) {
            return Err(ActorError::Start);
        }
        Ok(crossing.identity)
    }

    /// Join all crossing updates in initiation order.
    fn await_crossing_updates(&mut self, tasks: Vec<Self::UpdateTask>) -> Result<(), Self::Error> {
        self.calls.push(ActorCall::AwaitCrossings(tasks));
        Ok(())
    }
}

impl WsfVesselStatusProjectionEffects for ActorEffects {
    type Vessel = u8;

    /// Resolve only fixture vessel metadata.
    fn find_cached_vessel(&mut self, vessel_id: &str) -> Option<Self::Vessel> {
        self.calls.push(ActorCall::Find(vessel_id.into()));
        // expose only the two cached fixture vessels
        match vessel_id {
            "9" => Some(9),
            "10" => Some(10),
            _ => None,
        }
    }

    /// Return the pre-mutation public cache snapshot.
    fn cached_vessel_status(&mut self, vessel: &Self::Vessel) -> WsfCachedVesselStatus {
        self.calls.push(ActorCall::Snapshot(*vessel));
        self.previous.clone()
    }

    /// Capture the exact public update payload.
    fn update_cached_vessel(&mut self, vessel: &mut Self::Vessel, update: WsfVesselStatusUpdate) {
        self.calls.push(ActorCall::Update(*vessel));
        self.updates.push((*vessel, update));
    }

    /// Publish the already-mutated fixture vessel.
    fn save_cached_vessel(&mut self, vessel: &mut Self::Vessel) {
        self.calls.push(ActorCall::Save(*vessel));
    }
}

/// Build one projected location for a specific rollover/correction branch.
fn actor_location(
    vessel_id: i64,
    at_dock: bool,
    left_dock_seconds: Option<i64>,
) -> crate::wsf_short_refresh_json::WsfVesselLocation {
    crate::wsf_short_refresh_json::WsfVesselLocation {
        arriving_terminal_id: WsfOptionalNullable::Value(2),
        at_dock,
        departing_terminal_id: 1,
        eta: Some("/Date(700000-0700)/".into()),
        eta_basis: WsfOptionalNullable::Null,
        heading: 90.0,
        in_service: true,
        latitude: 47.0,
        left_dock: left_dock_seconds.map(|value| format!("/Date({value}000-0700)/")),
        longitude: -122.0,
        mmsi: None,
        scheduled_departure: Some("/Date(800000-0700)/".into()),
        speed: 12.0,
        time_stamp: "/Date(250000-0700)/".into(),
        vessel_id,
    }
}

/// Skip missing metadata before reading state or initiating any correction.
#[test]
fn vessel_actor_skips_missing_metadata_without_downstream_effects() {
    let mut effects = ActorEffects::new();
    let location = actor_location(99, false, Some(200));
    let schedules = effects.schedules.clone();
    let terminals = effects.terminals.clone();
    assert!(matches!(
        process_wsf_vessel_location(&mut effects, &location, &schedules, &terminals, 250_000),
        WsfVesselStatusMutation::SkippedMissingMetadata
    ));
    assert_eq!(effects.calls, [ActorCall::Find("99".into())]);
    assert!(effects.updates.is_empty());
}

/// Initiate correction before update/save and preserve the projected public fields.
#[test]
fn vessel_actor_starts_correction_before_update_and_save() {
    let mut effects = ActorEffects::new();
    let location = actor_location(9, false, Some(200));
    let schedules = effects.schedules.clone();
    let terminals = effects.terminals.clone();
    let mutation =
        process_wsf_vessel_location(&mut effects, &location, &schedules, &terminals, 250_000);
    let WsfVesselStatusMutation::Updated {
        corrected_departure: Some(receipt),
        ..
    } = mutation
    else {
        panic!("corrected vessel must return a receipt")
    };
    assert_eq!(
        effects.calls,
        [
            ActorCall::Find("9".into()),
            ActorCall::Snapshot(9),
            ActorCall::Start(7, 100),
            ActorCall::Update(9),
            ActorCall::Save(9),
        ]
    );
    let update = &effects.updates[0].1;
    assert_eq!(update.departed_time, WsfOptionalNullable::Value(200.0));
    assert_eq!(update.departure_delta, WsfOptionalNullable::Value(100.0));
    assert_eq!(update.scheduled_departure_time, 100.0);
    assert_eq!(update.docked_time, WsfOptionalNullable::Absent);
    assert_eq!(update.status_updated_at, 250_000);
    assert_eq!(update.mmsi, WsfOptionalNullable::Absent);
    assert_eq!(update.info.ada, WsfOptionalNullable::Value("lift".into()));
    assert_eq!(update.info.crossing, WsfOptionalNullable::Null);
    receipt
        .complete(&mut effects)
        .expect("correction completes");
    assert_eq!(
        effects.calls.last(),
        Some(&ActorCall::AwaitCrossings(vec![7]))
    );
}

/// Retain the prior delta through rollover and timestamp only a new dock transition.
#[test]
fn vessel_actor_rollover_retains_delta_and_sets_new_docked_time() {
    let mut effects = ActorEffects::new();
    effects.schedules.gps_schedules[0].slots.insert(
        0,
        GpsDelayScheduleSlot {
            arrival_time: Some(1_100.0),
            departure_delta: None,
            time: 500.0,
            vessel_id: Some("9".into()),
        },
    );
    let location = actor_location(9, true, None);
    let schedules = effects.schedules.clone();
    let terminals = effects.terminals.clone();
    let mutation =
        process_wsf_vessel_location(&mut effects, &location, &schedules, &terminals, 600_000);
    assert!(matches!(
        mutation,
        WsfVesselStatusMutation::Updated {
            corrected_departure: None,
            ..
        }
    ));
    let update = &effects.updates[0].1;
    assert_eq!(update.departed_time, WsfOptionalNullable::Absent);
    assert_eq!(update.departure_delta, WsfOptionalNullable::Value(44.0));
    assert_eq!(update.scheduled_departure_time, 500.0);
    assert_eq!(update.docked_time, WsfOptionalNullable::Value(600_000));
    assert_eq!(update.status_updated_at, 600_000);

    let mut already_docked = ActorEffects::new();
    already_docked.previous.is_at_dock = WsfOptionalNullable::Value(true);
    already_docked.schedules.gps_schedules[0].slots.insert(
        0,
        GpsDelayScheduleSlot {
            arrival_time: Some(1_100.0),
            departure_delta: None,
            time: 500.0,
            vessel_id: Some("9".into()),
        },
    );
    let schedules = already_docked.schedules.clone();
    let terminals = already_docked.terminals.clone();
    process_wsf_vessel_location(
        &mut already_docked,
        &location,
        &schedules,
        &terminals,
        601_000,
    );
    assert_eq!(
        already_docked.updates[0].1.docked_time,
        WsfOptionalNullable::Absent
    );
}

impl WsfVesselStatusEffects for ActorEffects {
    type CorrectedDeparture = WsfCorrectedDepartureReceipt<u8, ActorError>;
    type Error = ActorError;
    type Location = crate::wsf_short_refresh_json::WsfVesselLocation;
    type Schedules = WsfVesselStatusSchedules<ActorSchedule>;
    type Terminals = Vec<GpsDelayTerminal>;

    /// Return the projected provider batch.
    fn fetch_locations(&mut self) -> Result<Option<Vec<Self::Location>>, Self::Error> {
        self.calls.push(ActorCall::Fetch);
        Ok(self.locations.take())
    }

    /// Return one fresh receive time.
    fn now_ms(&mut self) -> i64 {
        self.calls.push(ActorCall::Clock);
        250_000
    }

    /// The present-response fixture never enters this branch.
    fn record_skipped_refresh(&mut self, _received_at_ms: i64) {
        unreachable!("present response")
    }

    /// Clone the accepted combined schedule context.
    fn load_schedules(&mut self) -> Result<Self::Schedules, Self::Error> {
        self.calls.push(ActorCall::LoadSchedules);
        Ok(self.schedules.clone())
    }

    /// Clone the accepted terminal context.
    fn load_terminals(&mut self) -> Result<Self::Terminals, Self::Error> {
        self.calls.push(ActorCall::LoadTerminals);
        Ok(self.terminals.clone())
    }

    /// Delegate to the actual composed location actor.
    fn process_location(
        &mut self,
        location: &Self::Location,
        schedules: &Self::Schedules,
        terminals: &Self::Terminals,
        received_at_ms: i64,
    ) -> Result<WsfVesselStatusMutation<Self::CorrectedDeparture>, Self::Error> {
        Ok(self.project_location(location, schedules, terminals, received_at_ms))
    }

    /// Take custody of every receipt before preserving the first rejection.
    fn await_corrected_departures(
        &mut self,
        tasks: Vec<Self::CorrectedDeparture>,
    ) -> Result<(), Self::Error> {
        self.calls.push(ActorCall::AwaitCorrections(tasks.len()));
        let mut first_error = None;
        // every already-started correction reaches its inner barrier exactly once
        for task in tasks {
            // remember the first rejection only after consuming this receipt
            if task.complete(self).is_err() && first_error.is_none() {
                first_error = Some(ActorError::CorrectionRejected);
            }
        }
        first_error.map_or(Ok(()), Err)
    }

    /// Snapshot ingest occurs only after all corrections fulfill.
    fn ingest_snapshot_batch(
        &mut self,
        _locations: &[Self::Location],
        _received_at_ms: i64,
    ) -> Result<(), Self::Error> {
        self.calls.push(ActorCall::Ingest);
        Ok(())
    }

    /// History prune occurs only after snapshot ingest.
    fn prune_history(&mut self, _received_at_ms: i64) -> Result<(), Self::Error> {
        self.calls.push(ActorCall::Prune);
        Ok(())
    }
}

/// Defer a correction launch rejection until both vessel updates have been saved.
#[test]
fn vessel_refresh_defers_correction_rejection_until_complete_receipt_barrier() {
    let mut effects = ActorEffects::new();
    effects.fail_start = Some(7);
    effects.locations = Some(vec![
        actor_location(9, false, Some(200)),
        actor_location(10, false, Some(210)),
    ]);
    let error = refresh_wsf_vessel_status(&mut effects).expect_err("barrier rejection");
    assert_eq!(error.phase, WsfVesselStatusPhase::AwaitCorrectedDepartures);
    assert_eq!(error.source, ActorError::CorrectionRejected);
    assert_eq!(error.counts.updated_vessels, 2);
    assert_eq!(error.counts.skipped_vessels, 0);
    let save_second = effects
        .calls
        .iter()
        .position(|call| call == &ActorCall::Save(10))
        .expect("second vessel save");
    let barrier = effects
        .calls
        .iter()
        .position(|call| call == &ActorCall::AwaitCorrections(2))
        .expect("complete receipt barrier");
    assert!(save_second < barrier);
    assert!(effects.calls[barrier + 1..].contains(&ActorCall::AwaitCrossings(vec![8])));
    assert_eq!(
        effects
            .calls
            .iter()
            .filter(|call| matches!(call, ActorCall::Start(7, _)))
            .count(),
        1
    );
    assert!(!effects.calls.contains(&ActorCall::Ingest));
    assert!(!effects.calls.contains(&ActorCall::Prune));
}
