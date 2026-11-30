//! Compose actual school projection with the generic serial SQL writer and actor gates.

use super::*;

use crate::{
    admitted_demand_event_refresh::{
        AdmittedDemandEventCallback, AdmittedDemandEventObservation,
        AdmittedDemandEventTerminalTransition, CompletedAdmittedDemandEventRefresh,
        CompletedDemandEventObservation,
    },
    demand_event_refresh::{
        DemandEventRefreshBranch, DemandEventRefreshEffects, DemandEventRefreshProgress,
        DemandEventRefreshState, DemandEventRefreshToken, DetachedDemandEventOutcome,
        MajorSportsRefreshResult,
    },
    demand_event_serial_writer::{
        DemandEventSerialSqlPort, DemandEventSerialWriter, DemandEventSerialWriterError,
        DemandEventSerialWriterStep, DemandEventSqlReceipt, DemandEventSqlReply,
    },
    ownership::OwnerEpoch,
    persistence::{
        demand_event_school_cleanup_sql::{
            DELETE_STALE_SCHOOL_BREAK_EVENTS_SQL, DemandEventSchoolCleanupBind,
            DemandEventSchoolCleanupIntegerBoundary, DemandEventSchoolCleanupSql,
        },
        demand_event_write_sql::{
            DemandEventInputIntegerField, DemandEventTextField, DemandEventWriteBind,
            DemandEventWritePostgresType, DemandEventWriteRows, DemandEventWriteScope,
            DemandEventWriteSql, INSERT_DEMAND_EVENT_SQL, SELECT_DEMAND_EVENT_SQL,
        },
    },
    school_break_refresh::{
        SchoolBreakDeliveryError, SchoolBreakDemandEventEffects, SchoolBreakError,
        SchoolBreakHttpResponse, SchoolBreakPort, SchoolBreakReceipt, SchoolBreakRefresh,
        SchoolBreakRequest, SchoolBreakStep,
    },
};
use demand_event_persist::{Event, EventType, Fields, Phase, Stored, Title};
use ospi_school_breaks::Date;
use ospi_school_job::{DayBounds, PacificCalendar};
use std::{cell::Cell, cell::RefCell, rc::Rc};

/// Resolve fixture dates to exact seconds representable by stored INTEGER rows.
struct SerialCalendar;

impl PacificCalendar for SerialCalendar {
    /// Map bounded fixture dates to one deterministic local calendar.
    fn day(&self, date: Date) -> Option<DayBounds> {
        let day =
            i64::from(date.year - 2020) * 400 + i64::from(date.month) * 32 + i64::from(date.day);
        let start_ms = day * 86_400_000;
        Some(DayBounds {
            start_ms,
            end_ms: start_ms + 86_399_999,
        })
    }
}

static CALENDAR: SerialCalendar = SerialCalendar;
static YEARS: [i32; 1] = [2025];
static NO_YEARS: [i32; 0] = [];

/// Own one actual projected event after the staging-only port returns.
#[derive(Debug)]
struct OwnedEvent {
    ends_at: f64,
    source: String,
    source_id: String,
    starts_at: f64,
    title: String,
}

impl OwnedEvent {
    /// Lend exact staged values to the generic writer.
    fn event(&self) -> Event<'_> {
        Event {
            ends_at: self.ends_at,
            event_type: EventType::SchoolBreak,
            location: "washington-state",
            pressure: 0.08,
            source: &self.source,
            source_id: &self.source_id,
            starts_at: self.starts_at,
            title: Title::Text(&self.title),
        }
    }

    /// Represent a complete stored identity row.
    fn stored<'a>(&'a self, id: i32, pressure: f64, title: &'a str) -> Stored<'a> {
        Stored {
            id,
            fields: Fields {
                ends_at: self.ends_at as i32,
                event_type: EventType::SchoolBreak.as_str(),
                location: "washington-state",
                pressure,
                source: &self.source,
                source_id: &self.source_id,
                starts_at: self.starts_at as i32,
                title,
            },
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Call {
    Sports,
    Html,
    Cleanup,
    Persist,
}

#[derive(Default)]
struct Trace {
    calls: Vec<Call>,
    sports: Option<DemandEventRefreshToken>,
    request: Option<SchoolBreakReceipt>,
    cleanup_plan: Option<DemandEventSchoolCleanupSql>,
    cleanup: Option<SchoolBreakReceipt>,
    events: Vec<OwnedEvent>,
    persist: Option<SchoolBreakReceipt>,
}

/// Copy only staged rows and receipts; never run writer or SQL work here.
struct Port {
    trace: Rc<RefCell<Trace>>,
}

impl SchoolBreakPort for Port {
    type Error = &'static str;

    /// Capture the exact official GET without network I/O.
    fn start_html(
        &mut self,
        request: SchoolBreakRequest<'_>,
        receipt: SchoolBreakReceipt,
    ) -> Result<(), Self::Error> {
        assert_eq!(request.method, "GET");
        assert_eq!(request.year, 2025);
        assert_eq!(request.accept, "text/html");
        assert_eq!(
            request.url,
            "https://ospi.k12.wa.us/about-ospi/about-school-districts/2025-26-school-breaks"
        );
        let mut trace = self.trace.borrow_mut();
        trace.calls.push(Call::Html);
        trace.request = Some(receipt);
        Ok(())
    }

    /// Reject warnings from successful official fixtures.
    fn warn_unavailable(&mut self, _year: i32, _url: &str, _status: u16) {
        panic!("official serial fixture cannot warn")
    }

    /// Stage the exact typed cleanup and deferred receipt.
    fn start_cleanup(
        &mut self,
        plan: DemandEventSchoolCleanupSql,
        receipt: SchoolBreakReceipt,
    ) -> Result<(), Self::Error> {
        let mut trace = self.trace.borrow_mut();
        trace.calls.push(Call::Cleanup);
        trace.cleanup_plan = Some(plan);
        trace.cleanup = Some(receipt);
        Ok(())
    }

    /// Copy projected rows and the exact outer receipt without starting SQL.
    fn start_persist(
        &mut self,
        rows: &[Event<'_>],
        receipt: SchoolBreakReceipt,
    ) -> Result<(), Self::Error> {
        let mut events = Vec::with_capacity(rows.len());
        // preserve actual projection order without invoking Writer
        for row in rows {
            assert_eq!(row.event_type, EventType::SchoolBreak);
            let Title::Text(title) = row.title else {
                panic!("projected school title must remain text")
            };
            events.push(OwnedEvent {
                ends_at: row.ends_at,
                source: row.source.to_owned(),
                source_id: row.source_id.to_owned(),
                starts_at: row.starts_at,
                title: title.to_owned(),
            });
        }
        let mut trace = self.trace.borrow_mut();
        trace.calls.push(Call::Persist);
        trace.events = events;
        trace.persist = Some(receipt);
        Ok(())
    }
}

struct Remaining {
    trace: Rc<RefCell<Trace>>,
}

impl DemandEventRefreshEffects for Remaining {
    /// Retain the sports sibling before school starts.
    fn start_major_sports(&mut self, token: DemandEventRefreshToken) {
        let mut trace = self.trace.borrow_mut();
        trace.calls.push(Call::Sports);
        trace.sports = Some(token);
    }

    /// Reject accidental delegation of the owned school branch.
    fn start_school_breaks(&mut self, _token: DemandEventRefreshToken) {
        panic!("serial school bridge must intercept its branch")
    }
}

type Bridge = SchoolBreakRefresh<'static, SerialCalendar, Port>;

/// Construct one writer-only school persistence bridge.
fn bridge(years: &'static [i32], trace: Rc<RefCell<Trace>>) -> Bridge {
    SchoolBreakRefresh::new_serial_persistence(
        years,
        ospi_school_job::Window {
            from_ms: i64::MIN,
            to_ms: i64::MAX,
        },
        &CALENDAR,
        school_limits(),
        Port { trace },
    )
    .expect("serial school fixture must be admitted")
}

/// Start one bridge through the real admitted sports-then-school gate.
fn start(
    actor: &mut AdmittedDemandEventRefresh,
    ownership: &SchedulerOwnership,
    bridge: &mut Bridge,
    trace: Rc<RefCell<Trace>>,
) {
    let mut state = DemandEventRefreshState::new();
    let mut remaining = Remaining { trace };
    let mut effects = SchoolBreakDemandEventEffects::new(bridge, &mut remaining);
    assert_eq!(
        actor.start(ownership, &mut state, &mut effects),
        AdmittedDemandEventStart::Started
    );
}

/// Return the staged persistence receipt without retaining the trace borrow.
fn outer(trace: &Rc<RefCell<Trace>>) -> SchoolBreakReceipt {
    trace
        .borrow()
        .persist
        .as_ref()
        .expect("outer persistence receipt")
        .clone()
}

/// Assert cleanup uses this fixture calendar's half-open August bounds.
fn assert_cleanup(plan: DemandEventSchoolCleanupSql) {
    let seconds = |year: i32| (i64::from(year - 2020) * 400 + 8 * 32 + 1) * 86_400;
    assert_eq!(plan.statement, DELETE_STALE_SCHOOL_BREAK_EVENTS_SQL);
    assert_eq!(plan.year, 2025);
    assert_eq!(
        plan.binds[3],
        DemandEventSchoolCleanupBind::InputInteger {
            boundary: DemandEventSchoolCleanupIntegerBoundary::StartsAtInclusive,
            value: seconds(2025),
        }
    );
    assert_eq!(
        plan.binds[4],
        DemandEventSchoolCleanupBind::InputInteger {
            boundary: DemandEventSchoolCleanupIntegerBoundary::EndsBeforeExclusive,
            value: seconds(2026),
        }
    );
}

/// Drive actual official HTML and cleanup into one staged persistence batch.
fn staged(
    epoch: u64,
) -> (
    SchedulerOwnership,
    AdmittedDemandEventRefresh,
    Bridge,
    Rc<RefCell<Trace>>,
) {
    let ownership = active_scheduler(epoch);
    let mut inputs = lifecycle_inputs(epoch as i64 * 1_000, epoch as u8);
    let mut database = LeaseDatabase::default();
    let mut actor = sports_actor(&ownership, &mut inputs, &mut database);
    let trace = Rc::new(RefCell::new(Trace::default()));
    let mut bridge = bridge(&YEARS, Rc::clone(&trace));
    start(&mut actor, &ownership, &mut bridge, Rc::clone(&trace));
    let request = trace
        .borrow()
        .request
        .as_ref()
        .expect("official GET")
        .clone();
    assert_eq!(
        bridge
            .deliver_http(&mut actor, &ownership, &request, || {
                Ok(SchoolBreakHttpResponse {
                    status: 200,
                    body: |limit| {
                        assert_eq!(limit, 256);
                        Ok::<_, &'static str>(b"<p>4/6/26-4/10/26</p>".as_slice())
                    },
                })
            })
            .unwrap(),
        SchoolBreakStep::Pending
    );
    assert_cleanup(trace.borrow().cleanup_plan.expect("cleanup plan"));
    let cleanup = trace
        .borrow()
        .cleanup
        .as_ref()
        .expect("cleanup receipt")
        .clone();
    assert_eq!(
        bridge
            .deliver_cleanup(&mut actor, &ownership, &cleanup, || Ok(()))
            .unwrap(),
        SchoolBreakStep::Pending
    );
    assert_eq!(trace.borrow().events.len(), 1);
    assert_eq!(
        trace.borrow().calls,
        [Call::Sports, Call::Html, Call::Cleanup, Call::Persist]
    );
    (ownership, actor, bridge, trace)
}

/// Finish the school callback and its unchanged sports sibling.
fn finish_outer(
    bridge: &mut Bridge,
    actor: &mut AdmittedDemandEventRefresh,
    ownership: &SchedulerOwnership,
    trace: &Rc<RefCell<Trace>>,
    events: usize,
    official: usize,
) {
    let callback = bridge.take_callback().expect("school callback");
    assert!(matches!(
        &callback,
        AdmittedDemandEventCallback::SchoolBreaks { outcome: Ok(result), .. }
            if result.events_written == events && result.official_events == official
    ));
    assert!(matches!(
        actor.observe_callback(ownership, callback),
        AdmittedDemandEventObservation::Observed(DemandEventRefreshProgress::Pending)
    ));
    let sports = trace.borrow().sports.expect("sports token");
    assert!(matches!(
        actor.observe_callback(
            ownership,
            AdmittedDemandEventCallback::MajorSports {
                token: sports,
                outcome: Ok::<_, SchoolBreakError<&'static str>>(MajorSportsRefreshResult {
                    events_written: 0,
                }),
            },
        ),
        AdmittedDemandEventObservation::Observed(DemandEventRefreshProgress::Completed(_))
    ));
}

/// Terminalize on the sports sibling while retaining staged school custody.
fn completed(
    mut actor: AdmittedDemandEventRefresh,
    ownership: &SchedulerOwnership,
    trace: &Rc<RefCell<Trace>>,
) -> CompletedAdmittedDemandEventRefresh {
    let sports = trace.borrow().sports.expect("sports token");
    assert!(matches!(
        actor.observe_callback(
            ownership,
            AdmittedDemandEventCallback::MajorSports {
                token: sports,
                outcome: Err::<MajorSportsRefreshResult, _>(
                    SchoolBreakError::<&'static str>::Protocol
                ),
            },
        ),
        AdmittedDemandEventObservation::Observed(DemandEventRefreshProgress::Rejected(_))
    ));
    // transfer the detached school callback only after terminalization
    let AdmittedDemandEventTerminalTransition::Ready(completed) = actor.into_terminal() else {
        panic!("sports rejection must transfer school custody")
    };
    completed
}

/// Copy typed binds before their borrowed plan expires.
#[derive(Debug, PartialEq)]
enum Bind {
    InputInteger {
        field: DemandEventInputIntegerField,
        value: f64,
    },
    Text {
        field: DemandEventTextField,
        value: String,
    },
    Pressure(f64),
    Created(i64),
    Updated(i64),
    RowId(i32),
}

impl Bind {
    /// Preserve every physical bind variant and stable value.
    fn copy(bind: DemandEventWriteBind<'_>) -> Self {
        // retain semantic field identities instead of comparing debug text
        match bind {
            DemandEventWriteBind::InputInteger { field, value } => {
                Self::InputInteger { field, value }
            }
            DemandEventWriteBind::Text { field, value } => Self::Text {
                field,
                value: value.to_owned(),
            },
            DemandEventWriteBind::Pressure(value) => Self::Pressure(value),
            DemandEventWriteBind::ModelCreatedAtMilliseconds(value) => Self::Created(value),
            DemandEventWriteBind::ModelUpdatedAtMilliseconds(value) => Self::Updated(value),
            DemandEventWriteBind::RowId(value) => Self::RowId(value),
        }
    }
}

/// Own one complete typed SQL handoff.
#[derive(Debug)]
struct Plan {
    statement: String,
    binds: Vec<Bind>,
    types: Vec<DemandEventWritePostgresType>,
    phase: Phase,
    rows: DemandEventWriteRows,
    scope: DemandEventWriteScope,
}

impl Plan {
    /// Copy one borrowed plan as durable test evidence.
    fn copy(plan: DemandEventWriteSql<'_>) -> Self {
        let types = plan.binds.iter().map(|bind| bind.postgres_type()).collect();
        let binds = plan.binds.into_iter().map(Bind::copy).collect();
        Self {
            statement: plan.statement.into_owned(),
            binds,
            types,
            phase: plan.phase,
            rows: plan.rows,
            scope: plan.scope,
        }
    }
}

/// Capture SQL submissions and expose only accepted receipts.
struct Sql {
    clock: i64,
    reads: usize,
    plans: Vec<Plan>,
    receipts: Vec<DemandEventSqlReceipt>,
}

impl Sql {
    /// Construct a deterministic inert database port.
    fn new(clock: i64) -> Self {
        Self {
            clock,
            reads: 0,
            plans: Vec::new(),
            receipts: Vec::new(),
        }
    }

    /// Remove the oldest physical receipt.
    fn receipt(&mut self) -> DemandEventSqlReceipt {
        self.receipts.remove(0)
    }
}

impl DemandEventSerialSqlPort for Sql {
    type Error = &'static str;

    /// Count every admitted insert or update clock sample.
    fn now_millis(&mut self) -> i64 {
        self.reads += 1;
        self.clock
    }

    /// Copy one plan and retain its deferred receipt.
    fn start_demand_event_sql(
        &mut self,
        plan: DemandEventWriteSql<'_>,
        receipt: DemandEventSqlReceipt,
    ) -> Result<(), Self::Error> {
        self.plans.push(Plan::copy(plan));
        self.receipts.push(receipt);
        Ok(())
    }
}

/// Assert one exact independent identity lookup.
fn assert_select(plan: &Plan, event: &OwnedEvent) {
    assert_eq!(plan.statement, SELECT_DEMAND_EVENT_SQL);
    assert_eq!(plan.phase, Phase::Select);
    assert_eq!(plan.rows, DemandEventWriteRows::SelectAtMostOne);
    assert_eq!(
        plan.scope,
        DemandEventWriteScope::IndependentSerialStatement
    );
    assert_eq!(
        plan.binds,
        [
            Bind::Text {
                field: DemandEventTextField::Source,
                value: event.source.clone(),
            },
            Bind::Text {
                field: DemandEventTextField::SourceId,
                value: event.source_id.clone(),
            },
        ]
    );
    assert_eq!(
        plan.types,
        [
            DemandEventWritePostgresType::Text,
            DemandEventWritePostgresType::Text,
        ]
    );
}

/// Complete an empty staged batch without starting SQL.
#[test]
fn school_break_serial_writer_no_rows_finishes_without_sql() {
    let ownership = active_scheduler(171);
    let mut inputs = lifecycle_inputs(171_000, 0xb1);
    let mut database = LeaseDatabase::default();
    let mut actor = sports_actor(&ownership, &mut inputs, &mut database);
    let trace = Rc::new(RefCell::new(Trace::default()));
    let mut bridge = bridge(&NO_YEARS, Rc::clone(&trace));
    start(&mut actor, &ownership, &mut bridge, Rc::clone(&trace));
    assert_eq!(trace.borrow().calls, [Call::Sports, Call::Persist]);
    let events = [];
    let mut writer = DemandEventSerialWriter::new(&events, outer(&trace));
    let mut sql = Sql::new(1_800_000_001_000);
    assert_eq!(
        writer.begin(&mut bridge, &mut actor, &ownership, &mut sql),
        Ok(DemandEventSerialWriterStep::Branch(
            SchoolBreakStep::CallbackReady
        ))
    );
    assert!(sql.plans.is_empty());
    assert_eq!(sql.reads, 0);
    finish_outer(&mut bridge, &mut actor, &ownership, &trace, 0, 0);
}

/// Prove exact SELECT, INSERT, noop and UPDATE plans from actual school rows.
#[test]
fn school_break_serial_writer_projects_exact_insert_update_and_noop_sql() {
    // lookup miss emits the complete insert and one application timestamp
    {
        let (ownership, mut actor, mut bridge, trace) = staged(172);
        let borrowed = trace.borrow();
        let events: Vec<_> = borrowed.events.iter().map(OwnedEvent::event).collect();
        let event = &borrowed.events[0];
        let mut writer = DemandEventSerialWriter::new(&events, outer(&trace));
        let mut sql = Sql::new(1_800_000_002_000);
        assert_eq!(
            writer.begin(&mut bridge, &mut actor, &ownership, &mut sql),
            Ok(DemandEventSerialWriterStep::Pending)
        );
        assert_select(&sql.plans[0], event);
        let select = sql.receipt();
        assert_eq!(
            writer.deliver(
                &mut bridge,
                &mut actor,
                &ownership,
                &select,
                || DemandEventSqlReply::Selected { row: None, rows: 0 },
                &mut sql,
            ),
            Ok(DemandEventSerialWriterStep::Pending)
        );
        let insert = &sql.plans[1];
        assert_eq!(insert.statement, INSERT_DEMAND_EVENT_SQL);
        assert_eq!(insert.phase, Phase::Insert);
        assert_eq!(insert.rows, DemandEventWriteRows::InsertExactlyOne);
        assert_eq!(
            insert.binds,
            [
                Bind::InputInteger {
                    field: DemandEventInputIntegerField::EndsAt,
                    value: event.ends_at,
                },
                Bind::Text {
                    field: DemandEventTextField::EventType,
                    value: "school-break".to_owned(),
                },
                Bind::Text {
                    field: DemandEventTextField::Location,
                    value: "washington-state".to_owned(),
                },
                Bind::Pressure(0.08),
                Bind::Text {
                    field: DemandEventTextField::Source,
                    value: event.source.clone(),
                },
                Bind::Text {
                    field: DemandEventTextField::SourceId,
                    value: event.source_id.clone(),
                },
                Bind::InputInteger {
                    field: DemandEventInputIntegerField::StartsAt,
                    value: event.starts_at,
                },
                Bind::Text {
                    field: DemandEventTextField::Title,
                    value: event.title.clone(),
                },
                Bind::Created(1_800_000_002_000),
                Bind::Updated(1_800_000_002_000),
            ]
        );
        assert_eq!(sql.reads, 1);
        let insert = sql.receipt();
        assert_eq!(
            writer.deliver(
                &mut bridge,
                &mut actor,
                &ownership,
                &insert,
                || DemandEventSqlReply::Written { rows: 1 },
                &mut sql,
            ),
            Ok(DemandEventSerialWriterStep::Branch(
                SchoolBreakStep::CallbackReady
            ))
        );
        drop(borrowed);
        finish_outer(&mut bridge, &mut actor, &ownership, &trace, 1, 1);
    }

    // exact stored values skip every write and clock sample
    {
        let (ownership, mut actor, mut bridge, trace) = staged(173);
        let borrowed = trace.borrow();
        let events: Vec<_> = borrowed.events.iter().map(OwnedEvent::event).collect();
        let event = &borrowed.events[0];
        let mut writer = DemandEventSerialWriter::new(&events, outer(&trace));
        let mut sql = Sql::new(1_800_000_003_000);
        assert_eq!(
            writer.begin(&mut bridge, &mut actor, &ownership, &mut sql),
            Ok(DemandEventSerialWriterStep::Pending)
        );
        let select = sql.receipt();
        assert_eq!(
            writer.deliver(
                &mut bridge,
                &mut actor,
                &ownership,
                &select,
                || DemandEventSqlReply::Selected {
                    row: Some(event.stored(71, 0.08, &event.title)),
                    rows: 1,
                },
                &mut sql,
            ),
            Ok(DemandEventSerialWriterStep::Branch(
                SchoolBreakStep::CallbackReady
            ))
        );
        assert_eq!(sql.plans.len(), 1);
        assert_eq!(sql.reads, 0);
        drop(borrowed);
        finish_outer(&mut bridge, &mut actor, &ownership, &trace, 1, 1);
    }

    // changed pressure emits only its mask, update timestamp and row id
    {
        let (ownership, mut actor, mut bridge, trace) = staged(174);
        let borrowed = trace.borrow();
        let events: Vec<_> = borrowed.events.iter().map(OwnedEvent::event).collect();
        let event = &borrowed.events[0];
        let mut writer = DemandEventSerialWriter::new(&events, outer(&trace));
        let mut sql = Sql::new(1_800_000_004_000);
        assert_eq!(
            writer.begin(&mut bridge, &mut actor, &ownership, &mut sql),
            Ok(DemandEventSerialWriterStep::Pending)
        );
        let select = sql.receipt();
        assert_eq!(
            writer.deliver(
                &mut bridge,
                &mut actor,
                &ownership,
                &select,
                || DemandEventSqlReply::Selected {
                    row: Some(event.stored(72, 0.9, &event.title)),
                    rows: 1,
                },
                &mut sql,
            ),
            Ok(DemandEventSerialWriterStep::Pending)
        );
        let update = &sql.plans[1];
        assert_eq!(
            update.statement,
            "UPDATE \"DemandEvents\" SET \"pressure\" = $1, \"updatedAt\" = $2 WHERE \"id\" = $3"
        );
        assert_eq!(update.phase, Phase::Update);
        assert_eq!(update.rows, DemandEventWriteRows::UpdateAtMostOne);
        assert_eq!(
            update.binds,
            [
                Bind::Pressure(0.08),
                Bind::Updated(1_800_000_004_000),
                Bind::RowId(72),
            ]
        );
        assert_eq!(
            update.types,
            [
                DemandEventWritePostgresType::DoublePrecision,
                DemandEventWritePostgresType::TimestampWithTimeZone,
                DemandEventWritePostgresType::Integer,
            ]
        );
        let update = sql.receipt();
        assert_eq!(
            writer.deliver(
                &mut bridge,
                &mut actor,
                &ownership,
                &update,
                || DemandEventSqlReply::Written { rows: 1 },
                &mut sql,
            ),
            Ok(DemandEventSerialWriterStep::Branch(
                SchoolBreakStep::CallbackReady
            ))
        );
        drop(borrowed);
        finish_outer(&mut bridge, &mut actor, &ownership, &trace, 1, 1);
    }
}

/// Fence staged custody and distinguish database from local writer failures.
#[test]
fn school_break_serial_writer_custody_and_error_kinds_remain_distinct() {
    // raw, duplicate and wrong-actor paths cannot inspect deferred results
    {
        let (ownership, mut actor, mut bridge, trace) = staged(175);
        let borrowed = trace.borrow();
        let events: Vec<_> = borrowed.events.iter().map(OwnedEvent::event).collect();
        let outer = outer(&trace);
        let mut writer = DemandEventSerialWriter::new(&events, outer.clone());
        let mut duplicate = DemandEventSerialWriter::new(&events, outer.clone());
        let raw_read = Cell::new(false);
        assert_eq!(
            bridge.deliver_persist(&mut actor, &ownership, &outer, || {
                raw_read.set(true);
                Ok(())
            }),
            Err(SchoolBreakDeliveryError::WrongActor)
        );
        assert!(!raw_read.get());
        let mut sql = Sql::new(1_800_000_005_000);
        assert_eq!(
            writer.begin(&mut bridge, &mut actor, &ownership, &mut sql),
            Ok(DemandEventSerialWriterStep::Pending)
        );
        let mut duplicate_sql = Sql::new(1_800_000_005_001);
        assert_eq!(
            duplicate.begin(&mut bridge, &mut actor, &ownership, &mut duplicate_sql,),
            Err(DemandEventSerialWriterError::ForeignReceipt)
        );
        assert!(duplicate_sql.plans.is_empty());
        let receipt = sql.receipt();
        let mut other_inputs = lifecycle_inputs(175_100, 0xb5);
        let mut other_database = LeaseDatabase::default();
        let mut other_actor = sports_actor(&ownership, &mut other_inputs, &mut other_database);
        let wrong_actor_read = Cell::new(false);
        assert_eq!(
            writer.deliver(
                &mut bridge,
                &mut other_actor,
                &ownership,
                &receipt,
                || {
                    wrong_actor_read.set(true);
                    DemandEventSqlReply::Failed("wrong actor")
                },
                &mut sql,
            ),
            Err(DemandEventSerialWriterError::WrongActor)
        );
        assert!(!wrong_actor_read.get());
        assert_eq!(
            writer.deliver(
                &mut bridge,
                &mut actor,
                &ownership,
                &receipt,
                || DemandEventSqlReply::Failed("database thrown"),
                &mut sql,
            ),
            Ok(DemandEventSerialWriterStep::Branch(
                SchoolBreakStep::CallbackReady
            ))
        );
        assert!(matches!(
            bridge.take_callback(),
            Some(AdmittedDemandEventCallback::SchoolBreaks {
                outcome: Err(SchoolBreakError::PersistResult("database thrown")),
                ..
            })
        ));
        drop(borrowed);
    }

    // invalid staged title remains a typed local failure, not a driver error
    {
        let (ownership, mut actor, mut bridge, trace) = staged(176);
        let borrowed = trace.borrow();
        let actual = &borrowed.events[0];
        let invalid = [Event {
            ends_at: actual.ends_at,
            event_type: EventType::SchoolBreak,
            location: "washington-state",
            pressure: 0.08,
            source: &actual.source,
            source_id: &actual.source_id,
            starts_at: actual.starts_at,
            title: Title::Array,
        }];
        let mut writer = DemandEventSerialWriter::new(&invalid, outer(&trace));
        let mut sql = Sql::new(1_800_000_006_000);
        assert_eq!(
            writer.begin(&mut bridge, &mut actor, &ownership, &mut sql),
            Ok(DemandEventSerialWriterStep::Pending)
        );
        let select = sql.receipt();
        assert_eq!(
            writer.deliver(
                &mut bridge,
                &mut actor,
                &ownership,
                &select,
                || DemandEventSqlReply::Selected { row: None, rows: 0 },
                &mut sql,
            ),
            Ok(DemandEventSerialWriterStep::Branch(
                SchoolBreakStep::CallbackReady
            ))
        );
        assert_eq!(sql.plans.len(), 1);
        assert!(matches!(
            bridge.take_callback(),
            Some(AdmittedDemandEventCallback::SchoolBreaks {
                outcome: Err(SchoolBreakError::PersistInvalidTitle {
                    phase: Phase::Insert
                }),
                ..
            })
        ));
    }

    // impossible SELECT cardinality remains a local protocol failure
    {
        let (ownership, mut actor, mut bridge, trace) = staged(180);
        let borrowed = trace.borrow();
        let events: Vec<_> = borrowed.events.iter().map(OwnedEvent::event).collect();
        let mut writer = DemandEventSerialWriter::new(&events, outer(&trace));
        let mut sql = Sql::new(1_800_000_010_000);
        assert_eq!(
            writer.begin(&mut bridge, &mut actor, &ownership, &mut sql),
            Ok(DemandEventSerialWriterStep::Pending)
        );
        let select = sql.receipt();
        assert_eq!(
            writer.deliver(
                &mut bridge,
                &mut actor,
                &ownership,
                &select,
                || DemandEventSqlReply::Selected { row: None, rows: 1 },
                &mut sql,
            ),
            Ok(DemandEventSerialWriterStep::Branch(
                SchoolBreakStep::CallbackReady
            ))
        );
        assert_eq!(sql.plans.len(), 1);
        assert!(matches!(
            bridge.take_callback(),
            Some(AdmittedDemandEventCallback::SchoolBreaks {
                outcome: Err(SchoolBreakError::PersistProtocol),
                ..
            })
        ));
    }
}

/// Stop follow-up SQL on owner loss and drain staged or in-flight custody.
#[test]
fn school_break_serial_writer_owner_loss_and_terminal_drains_start_no_new_sql() {
    // serial mode still allows terminal retirement of one staged HTTP receipt
    {
        let ownership = active_scheduler(181);
        let mut inputs = lifecycle_inputs(181_000, 0xc1);
        let mut database = LeaseDatabase::default();
        let mut actor = sports_actor(&ownership, &mut inputs, &mut database);
        let trace = Rc::new(RefCell::new(Trace::default()));
        let mut bridge = bridge(&YEARS, Rc::clone(&trace));
        start(&mut actor, &ownership, &mut bridge, Rc::clone(&trace));
        let request = trace.borrow().request.as_ref().expect("staged GET").clone();
        let mut completed = completed(actor, &ownership, &trace);
        assert_eq!(
            bridge.retire_terminal(&completed, &request).unwrap(),
            SchoolBreakStep::CallbackReady
        );
        assert_eq!(trace.borrow().calls, [Call::Sports, Call::Html]);
        let callback = bridge.take_callback().expect("terminal HTTP callback");
        assert!(matches!(
            completed.observe_detached_callback(callback),
            CompletedDemandEventObservation::Observed(
                DemandEventRefreshProgress::DetachedSettled {
                    branch: DemandEventRefreshBranch::SchoolBreaks,
                    outcome: DetachedDemandEventOutcome::Failed,
                    remaining_branches: 0,
                }
            )
        ));
    }

    // serial mode also allows terminal retirement of one staged cleanup receipt
    {
        let ownership = active_scheduler(182);
        let mut inputs = lifecycle_inputs(182_000, 0xc2);
        let mut database = LeaseDatabase::default();
        let mut actor = sports_actor(&ownership, &mut inputs, &mut database);
        let trace = Rc::new(RefCell::new(Trace::default()));
        let mut bridge = bridge(&YEARS, Rc::clone(&trace));
        start(&mut actor, &ownership, &mut bridge, Rc::clone(&trace));
        let request = trace.borrow().request.as_ref().expect("staged GET").clone();
        assert_eq!(
            bridge
                .deliver_http(&mut actor, &ownership, &request, || {
                    Ok(SchoolBreakHttpResponse {
                        status: 200,
                        body: |_| Ok::<_, &'static str>(b"<p>4/6/26-4/10/26</p>".as_slice()),
                    })
                })
                .unwrap(),
            SchoolBreakStep::Pending
        );
        let cleanup = trace
            .borrow()
            .cleanup
            .as_ref()
            .expect("staged cleanup")
            .clone();
        let mut completed = completed(actor, &ownership, &trace);
        assert_eq!(
            bridge.retire_terminal(&completed, &cleanup).unwrap(),
            SchoolBreakStep::CallbackReady
        );
        assert_eq!(
            trace.borrow().calls,
            [Call::Sports, Call::Html, Call::Cleanup]
        );
        assert!(trace.borrow().persist.is_none());
        let callback = bridge.take_callback().expect("terminal cleanup callback");
        assert!(matches!(
            completed.observe_detached_callback(callback),
            CompletedDemandEventObservation::Observed(
                DemandEventRefreshProgress::DetachedSettled {
                    branch: DemandEventRefreshBranch::SchoolBreaks,
                    outcome: DetachedDemandEventOutcome::Failed,
                    remaining_branches: 0,
                }
            )
        ));
    }

    // loss after SELECT handoff leaves its reply unread and starts no INSERT
    {
        let (mut ownership, mut actor, mut bridge, trace) = staged(177);
        let borrowed = trace.borrow();
        let events: Vec<_> = borrowed.events.iter().map(OwnedEvent::event).collect();
        let mut writer = DemandEventSerialWriter::new(&events, outer(&trace));
        let mut sql = Sql::new(1_800_000_007_000);
        assert_eq!(
            writer.begin(&mut bridge, &mut actor, &ownership, &mut sql),
            Ok(DemandEventSerialWriterStep::Pending)
        );
        let select = sql.receipt();
        ownership.lose_owner(OwnerEpoch::new(177)).unwrap();
        let received = Cell::new(false);
        assert!(matches!(
            writer.deliver(
                &mut bridge,
                &mut actor,
                &ownership,
                &select,
                || {
                    received.set(true);
                    DemandEventSqlReply::Selected { row: None, rows: 0 }
                },
                &mut sql,
            ),
            Ok(DemandEventSerialWriterStep::AuthorityClosed {
                branch: SchoolBreakStep::CallbackReady,
                ..
            })
        ));
        assert!(!received.get());
        assert_eq!(sql.plans.len(), 1);
        assert!(matches!(
            bridge.take_callback(),
            Some(AdmittedDemandEventCallback::SchoolBreaks {
                outcome: Err(SchoolBreakError::ControlledStop),
                ..
            })
        ));
        drop(borrowed);
    }

    // terminal transfer before begin drains staged custody without SQL
    {
        let (ownership, actor, mut bridge, trace) = staged(178);
        let borrowed = trace.borrow();
        let events: Vec<_> = borrowed.events.iter().map(OwnedEvent::event).collect();
        let outer = outer(&trace);
        let mut writer = DemandEventSerialWriter::new(&events, outer.clone());
        let mut completed = completed(actor, &ownership, &trace);
        assert_eq!(
            bridge.retire_terminal(&completed, &outer),
            Err(SchoolBreakDeliveryError::WrongActor)
        );
        assert_eq!(
            writer.retire_terminal_unstarted(&mut bridge, &completed),
            Ok(DemandEventSerialWriterStep::Branch(
                SchoolBreakStep::CallbackReady
            ))
        );
        let callback = bridge.take_callback().expect("unstarted terminal callback");
        assert!(matches!(
            completed.observe_detached_callback(callback),
            CompletedDemandEventObservation::Observed(
                DemandEventRefreshProgress::DetachedSettled {
                    branch: DemandEventRefreshBranch::SchoolBreaks,
                    outcome: DetachedDemandEventOutcome::Failed,
                    remaining_branches: 0,
                }
            )
        ));
        assert_eq!(
            writer.retire_terminal_unstarted(&mut bridge, &completed),
            Err(DemandEventSerialWriterError::Terminal)
        );
        drop(borrowed);
    }

    // terminal transfer with SELECT in flight retires only that SQL receipt
    {
        let (ownership, mut actor, mut bridge, trace) = staged(179);
        let borrowed = trace.borrow();
        let events: Vec<_> = borrowed.events.iter().map(OwnedEvent::event).collect();
        let mut writer = DemandEventSerialWriter::new(&events, outer(&trace));
        let mut sql = Sql::new(1_800_000_009_000);
        assert_eq!(
            writer.begin(&mut bridge, &mut actor, &ownership, &mut sql),
            Ok(DemandEventSerialWriterStep::Pending)
        );
        let select = sql.receipt();
        let raw = outer(&trace);
        let mut completed = completed(actor, &ownership, &trace);
        assert_eq!(
            bridge.retire_terminal(&completed, &raw),
            Err(SchoolBreakDeliveryError::WrongActor)
        );
        assert_eq!(
            writer.retire_terminal(&mut bridge, &completed, &select),
            Ok(DemandEventSerialWriterStep::Branch(
                SchoolBreakStep::CallbackReady
            ))
        );
        assert_eq!(sql.plans.len(), 1);
        let callback = bridge.take_callback().expect("in-flight terminal callback");
        assert!(matches!(
            completed.observe_detached_callback(callback),
            CompletedDemandEventObservation::Observed(
                DemandEventRefreshProgress::DetachedSettled {
                    branch: DemandEventRefreshBranch::SchoolBreaks,
                    outcome: DetachedDemandEventOutcome::Failed,
                    remaining_branches: 0,
                }
            )
        ));
        assert_eq!(
            writer.retire_terminal(&mut bridge, &completed, &select),
            Err(DemandEventSerialWriterError::Terminal)
        );
        drop(borrowed);
    }
}
