//! Focused async outer capacity refresh composition tests.

use super::*;
use crate::{
    jobs::{
        forecast_live_crossing::ForecastLiveCrossing,
        wsf_capacity_async_cache::{WsfCapacityAsyncCache, WsfCapacityAsyncCachePort},
        wsf_capacity_group_async::{
            WsfCapacityCachedCrossing, WsfCapacityCachedPredecessorRow, WsfCapacityGroupAsyncError,
            WsfCapacityGroupCommitFailureKind, WsfCapacityGroupCommitSettlement,
        },
        wsf_capacity_projected_timing::WsfCapacityProjectedTimingClock,
        wsf_capacity_provider::{
            WsfCapacityBodyDelivery, WsfCapacityHeaderDelivery, WsfCapacityProvider,
        },
        wsf_capacity_refresh::{WsfCapacityDeparture, WsfCapacitySpace, WsfCapacityTerminal},
        wsf_capacity_schedule_cache::WsfCapacityScheduleReceiptPort,
        wsf_capacity_transaction::{CapacityScheduleReceipt, CapacitySlotReceipt},
        wsf_job_json_async_provider::{WsfJobJsonAsyncClient, WsfJobJsonAsyncTransport},
        wsf_job_json_provider::{WsfJobJsonDocument, WsfJobJsonParser, WsfJobJsonProvider},
        wsf_json_provider::{WsfJsonRequest, WsfJsonTimeout},
        wsf_json_shape::{WsfJsonActual, WsfJsonExpected},
        wsf_public_schedule_cache::WsfPublicScheduleCache,
    },
    persistence::{
        wsf_capacity_crossing_sql::{
            WsfCapacityCrossingCommandResult, WsfCapacityCrossingCreateTimestamps,
            WsfCapacityCrossingRepairParams, WsfCapacityCrossingRouteParams,
            WsfCapacityCrossingRow, WsfCapacityCrossingSqlTransport, WsfCapacityCrossingStatement,
            WsfCapacityCrossingTimestamp,
        },
        wsf_capacity_observation_insert::{
            CAPACITY_OBSERVATION_INSERT_FIELD_COUNT, CapacityObservationInsertBind,
            CapacityObservationInsertTransport,
        },
    },
};
use js_json_text::{Json, Kind};
use std::{
    cell::RefCell,
    collections::VecDeque,
    future::{Future, Ready, ready},
    pin::pin,
    rc::Rc,
    task::{Context, Poll, Waker},
};

const DEPARTURE_TIME: i64 = 1_800_000_000;
const RECEIVED_AT_MS: i64 = 1_800_000_100_999;
const POLL_ID: &str = "11111111-1111-4111-8111-111111111111";
const GROUP_ONE: &str = "22222222-2222-4222-8222-222222222222";
const GROUP_TWO: &str = "33333333-3333-4333-8333-333333333333";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Error {
    Commit,
    Schedule,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Event {
    Begin,
    CacheClock,
    Commit,
    CreateClock,
    Find(i32),
    Insert,
    Link(String),
    Observation(usize),
    Parse,
    Previous,
    PublishRepair(u8),
    Receipt(String),
    Repair,
    RepairClock,
    Rollback,
    Savepoint,
    ScheduleKey(String),
    Update,
    UpdateClock,
    Uuid(String),
    Vessel(String),
}

struct Transaction {
    events: Rc<RefCell<Vec<Event>>>,
}

impl CapacityObservationInsertTransport for Transaction {
    type Error = Error;
    type ExecuteFuture<'a> = Ready<Result<(), Self::Error>>;

    /// Record each actual typed observation statement on the open transaction.
    fn execute<'a>(
        &'a mut self,
        _sql: &'a str,
        binds: &'a [CapacityObservationInsertBind<'a>],
    ) -> Self::ExecuteFuture<'a> {
        self.events.borrow_mut().push(Event::Observation(
            binds.len() / CAPACITY_OBSERVATION_INSERT_FIELD_COUNT,
        ));
        ready(Ok(()))
    }
}

struct Persistence {
    commit_unknown: bool,
    events: Rc<RefCell<Vec<Event>>>,
    inserted: VecDeque<WsfCapacityCrossingRow>,
}

impl Persistence {
    /// Construct one no-driver transaction owner with queued returned rows.
    fn new(events: Rc<RefCell<Vec<Event>>>, rows: Vec<WsfCapacityCrossingRow>) -> Self {
        Self {
            commit_unknown: false,
            events,
            inserted: rows.into(),
        }
    }
}

impl WsfCapacityCrossingSqlTransport for Persistence {
    type Error = Error;
    type Transaction = Transaction;
    type SavepointFuture<'a> = Ready<Result<(), Self::Error>>;
    type FindFuture<'a> = Ready<Result<Vec<WsfCapacityCrossingRow>, Self::Error>>;
    type InsertFuture<'a> = Ready<Result<Vec<WsfCapacityCrossingRow>, Self::Error>>;
    type UpdateFuture<'a> = Ready<Result<Vec<WsfCapacityCrossingRow>, Self::Error>>;
    type RepairFuture<'a> = Ready<Result<WsfCapacityCrossingCommandResult, Self::Error>>;

    /// Record the source-compatible nested savepoint.
    fn begin_find_or_create_savepoint<'a>(
        &'a mut self,
        _transaction: &'a mut Self::Transaction,
    ) -> Self::SavepointFuture<'a> {
        self.events.borrow_mut().push(Event::Savepoint);
        ready(Ok(()))
    }

    /// Return a deterministic cache-miss lookup without a real database.
    fn find_crossing<'a>(
        &'a mut self,
        _transaction: &'a mut Self::Transaction,
        _sql: &'static str,
        params: WsfCapacityCrossingRouteParams,
    ) -> Self::FindFuture<'a> {
        self.events
            .borrow_mut()
            .push(Event::Find(params.arrival_id));
        ready(Ok(Vec::new()))
    }

    /// Return one queued row from the concrete Crossing INSERT adapter.
    fn insert_crossing<'a>(
        &'a mut self,
        _transaction: &'a mut Self::Transaction,
        _statement: &'a WsfCapacityCrossingStatement<'a>,
    ) -> Self::InsertFuture<'a> {
        self.events.borrow_mut().push(Event::Insert);
        ready(Ok(vec![self.inserted.pop_front().unwrap()]))
    }

    /// Keep the unused update branch typed for the concrete adapter.
    fn update_crossing_by_id<'a>(
        &'a mut self,
        _transaction: &'a mut Self::Transaction,
        _statement: &'a WsfCapacityCrossingStatement<'a>,
    ) -> Self::UpdateFuture<'a> {
        self.events.borrow_mut().push(Event::Update);
        ready(Ok(Vec::new()))
    }

    /// Record one mass predecessor repair without querying for its identity.
    fn repair_predecessors<'a>(
        &'a mut self,
        _transaction: &'a mut Self::Transaction,
        _sql: &'static str,
        _params: WsfCapacityCrossingRepairParams,
    ) -> Self::RepairFuture<'a> {
        self.events.borrow_mut().push(Event::Repair);
        ready(Ok(WsfCapacityCrossingCommandResult { affected_rows: 1 }))
    }
}

impl WsfCapacityGroupTransactionOwner for Persistence {
    type BeginError = Error;
    type CommitError = Error;
    type RollbackError = Error;
    type BeginFuture<'a> = Ready<Result<Self::Transaction, Self::BeginError>>;
    type CommitFuture<'a> = Ready<WsfCapacityGroupCommitSettlement<Self::CommitError>>;
    type RollbackFuture<'a> = Ready<Result<(), Self::RollbackError>>;

    /// Begin exactly one transaction for each physical group.
    fn begin_capacity_group(&mut self) -> Self::BeginFuture<'_> {
        self.events.borrow_mut().push(Event::Begin);
        ready(Ok(Transaction {
            events: Rc::clone(&self.events),
        }))
    }

    /// Sample create timestamps only after an actual lookup miss.
    fn crossing_create_timestamps(&mut self) -> WsfCapacityCrossingCreateTimestamps {
        self.events.borrow_mut().push(Event::CreateClock);
        WsfCapacityCrossingCreateTimestamps {
            created_at: timestamp(1),
            updated_at: timestamp(1),
        }
    }

    /// Sample update timestamps only for an actual mutable statement.
    fn crossing_updated_at(&mut self) -> WsfCapacityCrossingTimestamp {
        let event = if self.events.borrow().last() == Some(&Event::Observation(1)) {
            Event::RepairClock
        } else {
            Event::UpdateClock
        };
        self.events.borrow_mut().push(event);
        timestamp(2)
    }

    /// Confirm or make indeterminate the one managed transaction commit.
    fn commit_capacity_group(&mut self, _transaction: Self::Transaction) -> Self::CommitFuture<'_> {
        self.events.borrow_mut().push(Event::Commit);
        // unknown commit never permits outer cache publication
        if self.commit_unknown {
            ready(WsfCapacityGroupCommitSettlement::Unknown(Error::Commit))
        } else {
            ready(WsfCapacityGroupCommitSettlement::Committed)
        }
    }

    /// Record callback rollback without an automatic retry.
    fn rollback_capacity_group(
        &mut self,
        _transaction: Self::Transaction,
    ) -> Self::RollbackFuture<'_> {
        self.events.borrow_mut().push(Event::Rollback);
        ready(Ok(()))
    }
}

#[derive(Clone, Debug)]
struct Schedule {
    key: String,
    value: String,
}

struct Cache {
    events: Rc<RefCell<Vec<Event>>>,
    previous: VecDeque<Option<WsfCapacityCachedCrossing<u8>>>,
    receipts: VecDeque<Result<Option<CapacityScheduleReceipt<Schedule>>, Error>>,
    uuids: VecDeque<String>,
}

impl Cache {
    /// Construct one cache with source-ordered identities and receipts.
    fn new(events: Rc<RefCell<Vec<Event>>>) -> Self {
        Self {
            events,
            previous: VecDeque::new(),
            receipts: VecDeque::new(),
            uuids: [
                POLL_ID.to_owned(),
                GROUP_ONE.to_owned(),
                GROUP_TWO.to_owned(),
            ]
            .into(),
        }
    }
}

impl WsfCapacityGroupCache for Cache {
    type Error = Error;
    type RepairHandle = u8;

    /// Sample the model-method clock only after a cached predecessor is selected.
    fn now_seconds(&mut self) -> f64 {
        self.events.borrow_mut().push(Event::CacheClock);
        RECEIVED_AT_MS as f64 / 1_000.0
    }

    /// Return scripted cached evidence without any database predecessor lookup.
    fn previous_crossing(
        &mut self,
        _departure_id: &str,
        _arrival_id: &str,
        _departure_time: i64,
    ) -> Result<Option<WsfCapacityCachedCrossing<Self::RepairHandle>>, Self::Error> {
        self.events.borrow_mut().push(Event::Previous);
        Ok(self.previous.pop_front().flatten())
    }
}

impl WsfCapacityRefreshAsyncCache for Cache {
    type AffectedSchedule = String;
    type Schedule = Schedule;
    type Vessel = ();

    /// Sample the one outer receive clock.
    fn now_ms(&mut self) -> i64 {
        self.events.borrow_mut().push(Event::CacheClock);
        RECEIVED_AT_MS
    }

    /// Allocate source-compatible identities in fixed order.
    fn next_uuid(&mut self) -> String {
        let uuid = self.uuids.pop_front().unwrap();
        self.events.borrow_mut().push(Event::Uuid(uuid.clone()));
        uuid
    }

    /// Record even the source's zero-valued vessel lookup.
    fn find_capacity_vessel(&mut self, provider_vessel_id: &str) -> Option<Self::Vessel> {
        self.events
            .borrow_mut()
            .push(Event::Vessel(provider_vessel_id.to_owned()));
        None
    }

    /// Project the unused fixture vessel through a complete typed snapshot.
    fn capacity_vessel_snapshot(
        &mut self,
        _vessel: &Self::Vessel,
    ) -> Result<CapacityVesselSnapshot, Self::Error> {
        unreachable!("zero fixture vessel is intentionally absent")
    }

    /// Preserve the accepted source timestamp for this bounded fixture.
    fn parse_capacity_departure(&mut self, _departure: &str) -> Result<i64, Self::Error> {
        self.events.borrow_mut().push(Event::Parse);
        Ok(DEPARTURE_TIME)
    }

    /// Return the next captured schedule and slot receipt.
    fn capacity_schedule_receipt(
        &mut self,
        _departure_id: &str,
        arrival_id: &str,
        _departure_time: i64,
    ) -> Result<Option<CapacityScheduleReceipt<Self::Schedule>>, Self::Error> {
        self.events
            .borrow_mut()
            .push(Event::Receipt(arrival_id.to_owned()));
        self.receipts.pop_front().unwrap_or(Ok(None))
    }

    /// Publish one original cached repair identity after commit.
    fn publish_capacity_repair(&mut self, repaired: Self::RepairHandle) -> Result<(), Self::Error> {
        self.events
            .borrow_mut()
            .push(Event::PublishRepair(repaired));
        Ok(())
    }

    /// Preserve the first insertion position for this exact key.
    fn capacity_schedule_key(&mut self, schedule: &Self::Schedule) -> String {
        self.events
            .borrow_mut()
            .push(Event::ScheduleKey(schedule.value.clone()));
        schedule.key.clone()
    }

    /// Link only a captured slot after the confirmed repair publication.
    fn link_capacity_slot(
        &mut self,
        schedule: &Self::Schedule,
        _crossing: &WsfCapacityCrossingRow,
        _vessel: Option<&Self::Vessel>,
    ) -> Result<(), Self::Error> {
        self.events
            .borrow_mut()
            .push(Event::Link(schedule.value.clone()));
        Ok(())
    }

    /// Move the detached replacement value into affected fanout ownership.
    fn take_affected_schedule(&mut self, schedule: Self::Schedule) -> Self::AffectedSchedule {
        schedule.value
    }
}

/// Drive only immediately ready fixture futures without installing a runtime.
fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    let waker = Waker::noop();
    let mut context = Context::from_waker(waker);
    // all fixture futures settle on their first poll
    match future.as_mut().poll(&mut context) {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("fixture future unexpectedly pending"),
    }
}

/// Construct one exact driver timestamp.
const fn timestamp(unix_micros: i64) -> WsfCapacityCrossingTimestamp {
    WsfCapacityCrossingTimestamp { unix_micros }
}

/// Construct one complete committed Crossing row for a route destination.
fn crossing_row(id: i32, arrival_id: i32) -> WsfCapacityCrossingRow {
    WsfCapacityCrossingRow {
        id,
        arrival_id: Some(arrival_id),
        departure_delta: None,
        departure_id: Some(1),
        departure_time: Some(DEPARTURE_TIME as i32),
        drive_up_capacity: Some(50),
        capacity_report_updated_at: Some(RECEIVED_AT_MS.div_euclid(1_000) as i32),
        capacity_reporting_started_at: Some(RECEIVED_AT_MS.div_euclid(1_000) as i32),
        has_drive_up: Some(true),
        has_reservations: Some(true),
        is_cancelled: Some(false),
        reservable_capacity: Some(20),
        total_capacity: Some(100),
        vessel_id: None,
        vessel_name: None,
        created_at: timestamp(0),
        updated_at: timestamp(0),
    }
}

/// Construct one qualifying delayed predecessor and its original cache identity.
fn predecessor() -> WsfCapacityCachedCrossing<u8> {
    WsfCapacityCachedCrossing {
        handle: 7,
        row: WsfCapacityCachedPredecessorRow {
            arrival_id: Some(2),
            capacity_reporting_started_at: Some(1_799_990_000),
            departure_delta: Some(20_000),
            departure_id: Some(1),
            departure_time: Some(1_799_990_000),
            drive_up_capacity: Some(10),
            has_drive_up: Some(true),
            has_reservations: Some(true),
            is_cancelled: Some(false),
            reservable_capacity: Some(5),
            total_capacity: Some(100),
            vessel_id: None,
        },
    }
}

/// Construct one schedule receipt with optional exact slot evidence.
fn receipt(value: &str, slot_present: bool) -> CapacityScheduleReceipt<Schedule> {
    CapacityScheduleReceipt {
        schedule: Schedule {
            key: "same-key".to_owned(),
            value: value.to_owned(),
        },
        slot: slot_present.then_some(CapacitySlotReceipt {
            crossing_reporting_started_at: None,
            estimate_drive_up_capacity: None,
            forecast_full_probability: None,
            forecast_full_risk: None,
            forecast_source: None,
            projected_departure_at: DEPARTURE_TIME as f64,
        }),
    }
}

/// Construct a valid terminal batch with two physical groups for one zero-valued vessel.
fn terminals() -> Vec<WsfCapacityTerminal> {
    vec![WsfCapacityTerminal {
        terminal_id: 1,
        departures: vec![WsfCapacityDeparture {
            departure: "/Date(1800000000000-0800)/".to_owned(),
            is_cancelled: false,
            vessel_id: 0,
            spaces: vec![space(), space()],
        }],
    }]
}

/// Construct one valid capacity group targeting terminal two.
fn space() -> WsfCapacitySpace {
    WsfCapacitySpace {
        arrival_terminal_ids: vec![2],
        display_drive_up_space: true,
        display_reservable_space: true,
        drive_up_space_count: Some(50.0),
        max_space_count: 100.0,
        reservable_space_count: Some(20.0),
    }
}

/// Skip falsey provider input before clock, UUID, or persistence effects.
#[test]
fn decoded_no_response_has_no_downstream_effects() {
    let events = Rc::new(RefCell::new(Vec::new()));
    let mut cache = Cache::new(Rc::clone(&events));
    let mut persistence = Persistence::new(Rc::clone(&events), Vec::new());
    let result = block_on(apply_capacity_outcome::<(), _, _, ()>(
        WsfJsonStatus::new(),
        WsfCapacityOutcome::Value(None),
        &mut cache,
        &mut persistence,
    ))
    .unwrap();
    assert!(matches!(
        result,
        WsfCapacityRefreshAsyncResult::SkippedNoResponse {
            source: WsfCapacityRefreshAsyncSkipSource::DecodedNoResponse,
            ..
        }
    ));
    assert!(events.borrow().is_empty());
}

/// Treat an empty truthy array as a real poll with clock and poll identity.
#[test]
fn empty_batch_samples_poll_context_without_group_work() {
    let events = Rc::new(RefCell::new(Vec::new()));
    let mut cache = Cache::new(Rc::clone(&events));
    let mut persistence = Persistence::new(Rc::clone(&events), Vec::new());
    let result = block_on(apply_capacity_outcome::<(), _, _, ()>(
        WsfJsonStatus::new(),
        WsfCapacityOutcome::Value(Some(Vec::new())),
        &mut cache,
        &mut persistence,
    ))
    .unwrap();
    let WsfCapacityRefreshAsyncResult::Refreshed {
        committed_groups,
        terminals,
        ..
    } = result
    else {
        panic!("empty truthy batch must refresh")
    };
    assert_eq!((committed_groups, terminals), (0, 0));
    assert_eq!(
        *events.borrow(),
        vec![Event::CacheClock, Event::Uuid(POLL_ID.to_owned()),]
    );
}

/// Sample clock and poll identity before rejecting a truthy malformed decoded shape.
#[test]
fn invalid_shape_preserves_truthy_source_order() {
    let events = Rc::new(RefCell::new(Vec::new()));
    let mut cache = Cache::new(Rc::clone(&events));
    let mut persistence = Persistence::new(Rc::clone(&events), Vec::new());
    let error = block_on(apply_capacity_outcome::<(), _, _, ()>(
        WsfJsonStatus::new(),
        WsfCapacityOutcome::InvalidShape(WsfJsonShapeError {
            path: "$".to_owned(),
            expected: WsfJsonExpected::Array,
            actual: WsfJsonActual::Object,
        }),
        &mut cache,
        &mut persistence,
    ))
    .unwrap_err();
    assert_eq!(error.phase, WsfCapacityRefreshAsyncPhase::ProviderShape);
    assert_eq!(
        *events.borrow(),
        vec![Event::CacheClock, Event::Uuid(POLL_ID.to_owned()),]
    );
}

/// Compose actual typed group SQL, repair publication, links, and Map replacement order.
#[test]
fn full_batch_publishes_only_committed_state_in_source_order() {
    let events = Rc::new(RefCell::new(Vec::new()));
    let mut cache = Cache::new(Rc::clone(&events));
    cache.receipts.push_back(Ok(Some(receipt("first", true))));
    cache.receipts.push_back(Ok(Some(receipt("last", false))));
    cache.previous.push_back(Some(predecessor()));
    cache.previous.push_back(None);
    let mut persistence = Persistence::new(
        Rc::clone(&events),
        vec![crossing_row(1, 2), crossing_row(2, 2)],
    );
    let result = block_on(apply_capacity_outcome::<(), _, _, ()>(
        WsfJsonStatus::new(),
        WsfCapacityOutcome::Value(Some(terminals())),
        &mut cache,
        &mut persistence,
    ))
    .unwrap();
    let WsfCapacityRefreshAsyncResult::Refreshed {
        affected_schedules,
        committed_groups,
        linked_slots,
        stats,
        terminals,
        ..
    } = result
    else {
        panic!("complete batch must refresh")
    };
    assert_eq!(affected_schedules, vec!["last"]);
    assert_eq!((committed_groups, linked_slots, terminals), (2, 1, 1));
    assert_eq!(
        stats,
        CapacityGroupStats {
            created_crossings: 2,
            marked_previous_full: 1,
            missing_schedule_links: 0,
            updated_crossings: 0,
        }
    );
    let events = events.borrow();
    let repair = events
        .iter()
        .position(|event| event == &Event::PublishRepair(7))
        .unwrap();
    let first_key = events
        .iter()
        .position(|event| event == &Event::ScheduleKey("first".to_owned()))
        .unwrap();
    let link = events
        .iter()
        .position(|event| event == &Event::Link("first".to_owned()))
        .unwrap();
    assert!(repair < first_key && first_key < link);
    assert_eq!(
        events
            .iter()
            .filter(|event| event == &&Event::Vessel("0".to_owned()))
            .count(),
        1
    );
    assert_eq!(
        events
            .iter()
            .filter(|event| matches!(event, Event::Begin))
            .count(),
        2
    );
}

/// Stop an indeterminate commit before repair, link, or affected fanout publication.
#[test]
fn unknown_group_commit_has_no_outer_publication_or_retry() {
    let events = Rc::new(RefCell::new(Vec::new()));
    let mut cache = Cache::new(Rc::clone(&events));
    cache.receipts.push_back(Ok(Some(receipt("first", true))));
    cache.previous.push_back(Some(predecessor()));
    let mut persistence = Persistence::new(Rc::clone(&events), vec![crossing_row(1, 2)]);
    persistence.commit_unknown = true;
    let error = block_on(apply_capacity_outcome::<(), _, _, ()>(
        WsfJsonStatus::new(),
        WsfCapacityOutcome::Value(Some(vec![WsfCapacityTerminal {
            terminal_id: 1,
            departures: vec![WsfCapacityDeparture {
                departure: "/Date(1800000000000-0800)/".to_owned(),
                is_cancelled: false,
                vessel_id: 0,
                spaces: vec![space()],
            }],
        }])),
        &mut cache,
        &mut persistence,
    ))
    .unwrap_err();
    assert_eq!(error.phase, WsfCapacityRefreshAsyncPhase::GroupTransaction);
    assert_eq!(error.committed_groups, 0);
    assert!(matches!(
        error.source,
        WsfCapacityRefreshAsyncFailure::Group(WsfCapacityGroupAsyncError::Commit {
            kind: WsfCapacityGroupCommitFailureKind::Unknown,
            ..
        })
    ));
    assert!(!events.borrow().iter().any(|event| matches!(
        event,
        Event::PublishRepair(_) | Event::Link(_) | Event::ScheduleKey(_)
    )));
    assert_eq!(
        events
            .borrow()
            .iter()
            .filter(|event| matches!(event, Event::Begin))
            .count(),
        1
    );
}

/// Stop a receipt authority failure before opening the physical-group transaction.
#[test]
fn receipt_failure_precedes_transaction_begin() {
    let events = Rc::new(RefCell::new(Vec::new()));
    let mut cache = Cache::new(Rc::clone(&events));
    cache.receipts.push_back(Err(Error::Schedule));
    let mut persistence = Persistence::new(Rc::clone(&events), Vec::new());
    let error = block_on(apply_capacity_outcome::<(), _, _, ()>(
        WsfJsonStatus::new(),
        WsfCapacityOutcome::Value(Some(vec![WsfCapacityTerminal {
            terminal_id: 1,
            departures: vec![WsfCapacityDeparture {
                departure: "/Date(1800000000000-0800)/".to_owned(),
                is_cancelled: false,
                vessel_id: 0,
                spaces: vec![space()],
            }],
        }])),
        &mut cache,
        &mut persistence,
    ))
    .unwrap_err();
    assert_eq!(error.phase, WsfCapacityRefreshAsyncPhase::ScheduleReceipt);
    assert!(!events.borrow().contains(&Event::Begin));
}

#[derive(Clone, Copy)]
enum JsonNode {
    Root,
    Terminal,
    TerminalId,
    Departures,
    Departure,
    DepartureText,
    IsCancelled,
    VesselId,
    Spaces,
    Space,
    Arrivals,
    ArrivalId,
    DisplayDriveUp,
    DisplayReservable,
    DriveUpCount,
    MaxSpaceCount,
    ReservableCount,
}

struct CapacityJson;

impl Json for CapacityJson {
    type Node = JsonNode;

    /// Return the exact decoded kind for one synthetic provider node.
    fn kind(&self, node: Self::Node) -> Kind<'_> {
        match node {
            JsonNode::Root | JsonNode::Departures | JsonNode::Spaces | JsonNode::Arrivals => {
                Kind::Array
            }
            JsonNode::Terminal | JsonNode::Departure | JsonNode::Space => Kind::Object,
            JsonNode::DepartureText => Kind::String("/Date(1800000000000-0800)/"),
            JsonNode::IsCancelled | JsonNode::DisplayDriveUp | JsonNode::DisplayReservable => {
                Kind::Bool(match node {
                    JsonNode::IsCancelled => false,
                    JsonNode::DisplayDriveUp | JsonNode::DisplayReservable => true,
                    _ => unreachable!("boolean node was matched above"),
                })
            }
            JsonNode::TerminalId => Kind::Number(1.0),
            JsonNode::VesselId => Kind::Number(0.0),
            JsonNode::ArrivalId => Kind::Number(2.0),
            JsonNode::DriveUpCount => Kind::Number(50.0),
            JsonNode::MaxSpaceCount => Kind::Number(100.0),
            JsonNode::ReservableCount => Kind::Number(20.0),
        }
    }

    /// Return only the exact own fields present in the capacity fixture.
    fn field(&self, node: Self::Node, name: &str) -> Option<Self::Node> {
        match (node, name) {
            (JsonNode::Terminal, "TerminalID") => Some(JsonNode::TerminalId),
            (JsonNode::Terminal, "DepartingSpaces") => Some(JsonNode::Departures),
            (JsonNode::Departure, "Departure") => Some(JsonNode::DepartureText),
            (JsonNode::Departure, "IsCancelled") => Some(JsonNode::IsCancelled),
            (JsonNode::Departure, "VesselID") => Some(JsonNode::VesselId),
            (JsonNode::Departure, "SpaceForArrivalTerminals") => Some(JsonNode::Spaces),
            (JsonNode::Space, "ArrivalTerminalIDs") => Some(JsonNode::Arrivals),
            (JsonNode::Space, "DisplayDriveUpSpace") => Some(JsonNode::DisplayDriveUp),
            (JsonNode::Space, "DisplayReservableSpace") => Some(JsonNode::DisplayReservable),
            (JsonNode::Space, "DriveUpSpaceCount") => Some(JsonNode::DriveUpCount),
            (JsonNode::Space, "MaxSpaceCount") => Some(JsonNode::MaxSpaceCount),
            (JsonNode::Space, "ReservableSpaceCount") => Some(JsonNode::ReservableCount),
            _ => None,
        }
    }

    /// Return the four dense fixture array lengths.
    fn array_len(&self, node: Self::Node) -> Option<usize> {
        match node {
            JsonNode::Root | JsonNode::Departures | JsonNode::Spaces | JsonNode::Arrivals => {
                Some(1)
            }
            _ => None,
        }
    }

    /// Return each single dense fixture array element.
    fn array_item(&self, node: Self::Node, index: usize) -> Option<Self::Node> {
        // every fixture array contains exactly one item
        if index != 0 {
            return None;
        }
        match node {
            JsonNode::Root => Some(JsonNode::Terminal),
            JsonNode::Departures => Some(JsonNode::Departure),
            JsonNode::Spaces => Some(JsonNode::Space),
            JsonNode::Arrivals => Some(JsonNode::ArrivalId),
            _ => None,
        }
    }
}

struct CapacityParser;

impl WsfJobJsonParser for CapacityParser {
    type Error = ();
    type Node = JsonNode;
    type View<'body> = CapacityJson;

    /// Decode the bounded body into the fixed valid capacity view.
    fn decode<'body>(
        &mut self,
        _bytes: &'body [u8],
    ) -> Result<WsfJobJsonDocument<Self::View<'body>>, Self::Error> {
        Ok(WsfJobJsonDocument::new(CapacityJson, JsonNode::Root))
    }
}

struct CapacityTransport;

impl WsfJobJsonAsyncTransport for CapacityTransport {
    type Error = ();
    type BodyFuture = Ready<WsfCapacityBodyDelivery<Self::Error>>;
    type RequestFuture = Ready<WsfCapacityHeaderDelivery<Self::Error, Self::BodyFuture>>;

    /// Settle one successful no-network capacity request.
    fn start_wsf_job_json_request(
        &mut self,
        request: WsfJsonRequest,
    ) -> Result<Self::RequestFuture, Self::Error> {
        assert_eq!(request.method(), "GET");
        assert_eq!(request.accept(), "application/json");
        assert_eq!(request.timeout().delay_ms(), 2_500);
        assert_eq!(
            request.logged_url(),
            "https://www.wsdot.wa.gov/ferries/api/terminals/rest/terminalsailingspace?apiaccesscode=[redacted]"
        );
        Ok(ready(WsfCapacityHeaderDelivery::Response {
            status: 200,
            body: ready(WsfCapacityBodyDelivery::Bytes(b"fixture".to_vec())),
        }))
    }
}

struct ActualCachePort {
    uuids: VecDeque<String>,
    vessel_lookups: Vec<String>,
}

impl WsfCapacityProjectedTimingClock for ActualCachePort {
    type Error = ();
    type PacificServiceDate = String;

    /// Return one fixed source clock for predecessor and zero-date lookup boundaries.
    fn local_now_seconds(&mut self) -> f64 {
        RECEIVED_AT_MS as f64 / 1_000.0
    }

    /// Return the fixed Pacific date containing the synthetic departure.
    fn pacific_service_date(
        &mut self,
        _epoch_seconds: f64,
    ) -> Result<Self::PacificServiceDate, Self::Error> {
        Ok("2027-01-15".to_owned())
    }
}

impl WsfCapacityScheduleReceiptPort for ActualCachePort {
    /// Empty-cache integration never observes an existing crossing receipt.
    fn reporting_started_at(&mut self, _crossing: &ForecastLiveCrossing) -> Option<f64> {
        None
    }
}

impl WsfCapacityAsyncCachePort for ActualCachePort {
    type VesselHandle = ();

    /// Return the source receive clock after the present provider response.
    fn now_ms(&mut self) -> i64 {
        RECEIVED_AT_MS
    }

    /// Allocate poll then group UUID through the real cache adapter.
    fn next_uuid(&mut self) -> String {
        self.uuids.pop_front().unwrap()
    }

    /// Record the required zero vessel lookup without inventing metadata.
    fn find_capacity_vessel(&mut self, provider_vessel_id: &str) -> Option<Self::VesselHandle> {
        self.vessel_lookups.push(provider_vessel_id.to_owned());
        None
    }

    /// The synthetic zero vessel never produces a handle to borrow.
    fn capacity_vessel<'a>(&self, _vessel: &'a Self::VesselHandle) -> &'a crate::contract::Vessel {
        unreachable!("zero provider vessel has no cached handle")
    }
}

/// Exercise the public actor through the real provider, cache adapter, and group transaction.
#[test]
fn public_actor_composes_actual_provider_cache_and_group() {
    let mut common = WsfJobJsonProvider::new();
    let mut transport = CapacityTransport;
    let mut parser = CapacityParser;
    let client = WsfJobJsonAsyncClient::new(&mut common, &mut transport, &mut parser);
    let mut provider = WsfCapacityProvider::new(
        &client,
        "fixture-access-code",
        WsfJsonTimeout::from_number(2_500.0),
    );
    let schedule_cache = WsfPublicScheduleCache::default();
    let mut cache_port = ActualCachePort {
        uuids: [POLL_ID.to_owned(), GROUP_ONE.to_owned()].into(),
        vessel_lookups: Vec::new(),
    };
    let events = Rc::new(RefCell::new(Vec::new()));
    let mut persistence = Persistence::new(Rc::clone(&events), vec![crossing_row(1, 2)]);
    let result = {
        let mut cache = WsfCapacityAsyncCache::new(&schedule_cache, &mut cache_port);
        block_on(refresh_wsf_capacity_async(
            &mut provider,
            &mut cache,
            &mut persistence,
        ))
        .unwrap()
    };
    let WsfCapacityRefreshAsyncResult::Refreshed {
        affected_schedules,
        committed_groups,
        linked_slots,
        stats,
        terminals,
        ..
    } = result
    else {
        panic!("valid actual provider batch must refresh")
    };
    assert!(affected_schedules.is_empty());
    assert_eq!((committed_groups, linked_slots, terminals), (1, 0, 1));
    assert_eq!(stats.created_crossings, 1);
    assert_eq!(cache_port.vessel_lookups, vec!["0"]);
    assert_eq!(
        *events.borrow(),
        vec![
            Event::Begin,
            Event::Observation(1),
            Event::Savepoint,
            Event::Find(2),
            Event::CreateClock,
            Event::Insert,
            Event::Commit,
        ]
    );
}
