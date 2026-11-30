//! Compose the real source bridges with the shared prepared PostgreSQL transport.

use super::*;

use crate::{
    demand_event_pg_prepared_port::{
        DemandEventPgPreparedError, DemandEventPgPreparedExpectation, DemandEventPgPreparedPort,
        DemandEventPgPreparedReceipt, DemandEventPgPreparedRequest, DemandEventPgPreparedTransport,
        map_prepared_reply,
    },
    demand_event_pg_provider_ports::{MajorSportsPgPort, SchoolBreakPgPort, SchoolBreakSourcePort},
    persistence::{
        demand_event_pg_params::DemandEventPgParamError,
        demand_event_pg_results::{
            DemandEventPgResultColumn, DemandEventPgResultCommand, DemandEventPgResultFormat,
            DemandEventPgResultRow, DemandEventPgTextResult,
        },
        demand_event_school_cleanup_sql::{
            DELETE_STALE_SCHOOL_BREAK_EVENTS_SQL, DemandEventSchoolCleanupRows,
        },
        demand_event_write_sql::{
            DemandEventWriteRows, INSERT_DEMAND_EVENT_SQL, SELECT_DEMAND_EVENT_SQL,
        },
    },
};
use demand_event_persist::{Event, EventType, Phase, Title};
use std::{cell::Cell, cell::RefCell, rc::Rc};

const INT4_OID: u32 = 23;
const FLOAT8_OID: u32 = 701;
const VARCHAR_OID: u32 = 1_043;
const TIMESTAMPTZ_OID: u32 = 1_184;

const SELECT_COLUMNS: [DemandEventPgResultColumn<'static>; 11] = [
    result_column("id", INT4_OID),
    result_column("eventType", VARCHAR_OID),
    result_column("title", VARCHAR_OID),
    result_column("location", VARCHAR_OID),
    result_column("startsAt", INT4_OID),
    result_column("endsAt", INT4_OID),
    result_column("pressure", FLOAT8_OID),
    result_column("source", VARCHAR_OID),
    result_column("sourceId", VARCHAR_OID),
    result_column("createdAt", TIMESTAMPTZ_OID),
    result_column("updatedAt", TIMESTAMPTZ_OID),
];

const INSERT_COLUMNS: [DemandEventPgResultColumn<'static>; 11] = [
    result_column("id", INT4_OID),
    result_column("endsAt", INT4_OID),
    result_column("eventType", VARCHAR_OID),
    result_column("location", VARCHAR_OID),
    result_column("pressure", FLOAT8_OID),
    result_column("source", VARCHAR_OID),
    result_column("sourceId", VARCHAR_OID),
    result_column("startsAt", INT4_OID),
    result_column("title", VARCHAR_OID),
    result_column("createdAt", TIMESTAMPTZ_OID),
    result_column("updatedAt", TIMESTAMPTZ_OID),
];

/// Construct one exact text-format result column.
const fn result_column(name: &'static str, oid: u32) -> DemandEventPgResultColumn<'static> {
    DemandEventPgResultColumn {
        name,
        oid,
        format: DemandEventPgResultFormat::Text,
    }
}

/// Borrow one raw driver result without normalizing its metadata or cells.
fn raw_result<'a>(
    command: DemandEventPgResultCommand,
    affected: u64,
    columns: &'a [DemandEventPgResultColumn<'a>],
    rows: &'a [DemandEventPgResultRow<'a>],
) -> DemandEventPgTextResult<'a> {
    DemandEventPgTextResult {
        command,
        affected,
        columns,
        rows,
    }
}

/// Mark an attempted raw driver read behind the prepared source mapper.
fn unread_result(
    received: &Cell<bool>,
) -> impl FnOnce() -> Result<DemandEventPgTextResult<'static>, DemandEventPgPreparedError<&'static str>>
+ '_ {
    map_prepared_reply(move || {
        received.set(true);
        Err("must remain unread")
    })
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct CapturedParameter {
    oid: u32,
    format: i16,
    bytes: Vec<u8>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct CapturedPreparedRequest {
    statement: String,
    parameters: Vec<CapturedParameter>,
    expectation: DemandEventPgPreparedExpectation,
}

#[derive(Default)]
struct PreparedTransportState {
    clock_millis: i64,
    clock_reads: usize,
    attempts: Vec<CapturedPreparedRequest>,
    receipts: Vec<DemandEventPgPreparedReceipt>,
    reject_next: Option<&'static str>,
}

#[derive(Clone)]
struct PreparedTransport {
    state: Rc<RefCell<PreparedTransportState>>,
}

impl PreparedTransport {
    /// Create one shared in-memory transport with a deterministic application clock.
    fn new(clock_millis: i64) -> Self {
        Self {
            state: Rc::new(RefCell::new(PreparedTransportState {
                clock_millis,
                ..PreparedTransportState::default()
            })),
        }
    }

    /// Copy one observed physical request without exposing its retained receipt.
    fn request(&self, index: usize) -> CapturedPreparedRequest {
        self.state.borrow().attempts[index].clone()
    }

    /// Return the number of physical submission attempts.
    fn attempts(&self) -> usize {
        self.state.borrow().attempts.len()
    }

    /// Return the number of accepted receipts still owned by the transport.
    fn pending_receipts(&self) -> usize {
        self.state.borrow().receipts.len()
    }

    /// Remove the oldest accepted cleanup receipt and prove its opaque variant.
    fn take_cleanup(&self) -> SchoolBreakReceipt {
        let receipt = self.state.borrow_mut().receipts.remove(0);
        // the transport must not reinterpret one actor's receipt kind
        match receipt {
            DemandEventPgPreparedReceipt::Cleanup(receipt) => receipt,
            DemandEventPgPreparedReceipt::Writer(_) => panic!("expected cleanup receipt"),
        }
    }

    /// Remove the oldest accepted writer receipt and prove its opaque variant.
    fn take_writer(&self) -> DemandEventSqlReceipt {
        let receipt = self.state.borrow_mut().receipts.remove(0);
        // the transport must not reinterpret one actor's receipt kind
        match receipt {
            DemandEventPgPreparedReceipt::Writer(receipt) => receipt,
            DemandEventPgPreparedReceipt::Cleanup(_) => panic!("expected writer receipt"),
        }
    }

    /// Refuse only the next physical handoff with the supplied native driver error.
    fn reject_next(&self, source: &'static str) {
        self.state.borrow_mut().reject_next = Some(source);
    }

    /// Replace the prepared-writer clock without changing provider projection time.
    fn set_clock(&self, clock_millis: i64) {
        self.state.borrow_mut().clock_millis = clock_millis;
    }
}

impl DemandEventPgPreparedTransport for PreparedTransport {
    type Error = &'static str;

    /// Count every clock sample admitted by an insert or update action.
    fn now_millis(&mut self) -> i64 {
        let mut state = self.state.borrow_mut();
        state.clock_reads += 1;
        state.clock_millis
    }

    /// Copy exact prepared inputs before retaining the original opaque receipt.
    fn start_prepared(
        &mut self,
        request: DemandEventPgPreparedRequest<'_>,
        receipt: DemandEventPgPreparedReceipt,
    ) -> Result<(), Self::Error> {
        let captured = CapturedPreparedRequest {
            statement: request.params.statement.to_owned(),
            parameters: request
                .params
                .parameters
                .iter()
                .map(|parameter| CapturedParameter {
                    oid: parameter.oid(),
                    format: parameter.format_code(),
                    bytes: parameter.bytes().to_vec(),
                })
                .collect(),
            expectation: request.expectation,
        };
        let mut state = self.state.borrow_mut();
        state.attempts.push(captured);
        // a synchronous refusal cannot leave a deliverable prepared receipt
        if let Some(source) = state.reject_next.take() {
            return Err(source);
        }
        state.receipts.push(receipt);
        Ok(())
    }
}

/// Assert exact parameter OIDs, text-format codes, and raw UTF-8 bytes.
fn assert_parameters(request: &CapturedPreparedRequest, expected: &[(u32, &str)]) {
    let actual: Vec<_> = request
        .parameters
        .iter()
        .map(|parameter| {
            assert_eq!(parameter.format, 0);
            (
                parameter.oid,
                std::str::from_utf8(&parameter.bytes).expect("parameter bytes remain UTF-8"),
            )
        })
        .collect();
    assert_eq!(actual, expected);
}

type PreparedSchoolBridge =
    SchoolBreakRefresh<'static, SerialCalendar, SchoolBreakPgPort<Port, PreparedTransport>>;

struct OrderedSchoolSource {
    inner: Port,
    dual_order: Rc<RefCell<Vec<DualStart>>>,
}

impl SchoolBreakSourcePort for OrderedSchoolSource {
    type Error = &'static str;

    /// Preserve the real official request while recording cross-branch start order.
    fn start_html(
        &mut self,
        request: SchoolBreakRequest<'_>,
        receipt: SchoolBreakReceipt,
    ) -> Result<(), Self::Error> {
        self.dual_order.borrow_mut().push(DualStart::School);
        SchoolBreakPort::start_html(&mut self.inner, request, receipt)
    }

    /// Delegate the unchanged unavailable-page warning.
    fn warn_unavailable(&mut self, year: i32, url: &str, status: u16) {
        SchoolBreakPort::warn_unavailable(&mut self.inner, year, url, status);
    }

    /// Delegate staging only, leaving all database work to the prepared writer.
    fn start_persist(
        &mut self,
        rows: &[Event<'_>],
        receipt: SchoolBreakReceipt,
    ) -> Result<(), Self::Error> {
        SchoolBreakPort::start_persist(&mut self.inner, rows, receipt)
    }
}

type DualSchoolBridge = SchoolBreakRefresh<
    'static,
    SerialCalendar,
    SchoolBreakPgPort<OrderedSchoolSource, PreparedTransport>,
>;

/// Drive actual official HTML through the provider wrapper to one prepared cleanup.
fn prepared_school_cleanup_pending(
    epoch: u64,
    transport: PreparedTransport,
    expected_step: SchoolBreakStep,
) -> (
    SchedulerOwnership,
    AdmittedDemandEventRefresh,
    PreparedSchoolBridge,
    Rc<RefCell<Trace>>,
) {
    let ownership = active_scheduler(epoch);
    let mut inputs = lifecycle_inputs(epoch as i64 * 1_000, epoch as u8);
    let mut database = LeaseDatabase::default();
    let mut actor = sports_actor(&ownership, &mut inputs, &mut database);
    let trace = Rc::new(RefCell::new(Trace::default()));
    let provider = SchoolBreakPgPort::new(
        Port {
            trace: Rc::clone(&trace),
        },
        DemandEventPgPreparedPort::new(transport),
    );
    let mut bridge = SchoolBreakRefresh::new_serial_persistence(
        &YEARS,
        ospi_school_job::Window {
            from_ms: i64::MIN,
            to_ms: i64::MAX,
        },
        &CALENDAR,
        school_limits(),
        provider,
    )
    .expect("prepared school fixture must be admitted");
    let mut state = DemandEventRefreshState::new();
    let mut remaining = Remaining {
        trace: Rc::clone(&trace),
    };
    let mut effects = SchoolBreakDemandEventEffects::new(&mut bridge, &mut remaining);
    assert_eq!(
        actor.start(&ownership, &mut state, &mut effects),
        AdmittedDemandEventStart::Started
    );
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
                        Ok::<_, DemandEventPgPreparedError<&'static str>>(
                            b"<p>4/6/26-4/10/26</p>".as_slice(),
                        )
                    },
                })
            })
            .unwrap(),
        expected_step
    );
    (ownership, actor, bridge, trace)
}

/// Acknowledge one prepared cleanup and expose its staged canonical event.
fn finish_prepared_cleanup(
    bridge: &mut PreparedSchoolBridge,
    actor: &mut AdmittedDemandEventRefresh,
    ownership: &SchedulerOwnership,
    transport: &PreparedTransport,
) {
    let cleanup = transport.take_cleanup();
    let no_columns = [];
    let no_rows = [];
    assert_eq!(
        bridge
            .deliver_cleanup_pg(
                actor,
                ownership,
                &cleanup,
                map_prepared_reply(|| {
                    Ok::<_, &'static str>(raw_result(
                        DemandEventPgResultCommand::Delete,
                        47,
                        &no_columns,
                        &no_rows,
                    ))
                }),
            )
            .unwrap(),
        SchoolBreakStep::Pending
    );
}

/// Preserve every projected sports value needed by the actual serial writer.
struct PreparedSportsEvent {
    ends_at: f64,
    event_type: EventType,
    location: String,
    pressure: f64,
    source: String,
    source_id: String,
    starts_at: f64,
    title: String,
}

impl PreparedSportsEvent {
    /// Lend the captured projection to the real demand-event writer.
    fn event(&self) -> Event<'_> {
        Event {
            ends_at: self.ends_at,
            event_type: self.event_type,
            location: &self.location,
            pressure: self.pressure,
            source: &self.source,
            source_id: &self.source_id,
            starts_at: self.starts_at,
            title: Title::Text(&self.title),
        }
    }
}

struct PreparedSportsProvider {
    trace: Rc<RefCell<SportsTrace>>,
    events: Rc<RefCell<Vec<PreparedSportsEvent>>>,
    dual_order: Rc<RefCell<Vec<DualStart>>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DualStart {
    Sports(sports_schedule::Key),
    School,
}

impl MajorSportsPort for PreparedSportsProvider {
    type Error = &'static str;

    /// Preserve the same fixed projection time as the accepted sports fixture.
    fn now_millis(&mut self) -> i64 {
        1_795_564_800_000
    }

    /// Capture each source request in the coordinator's physical start order.
    fn start_json(
        &mut self,
        request: MajorSportsRequest<'_>,
        receipt: MajorSportsHttpReceipt,
    ) -> Result<(), Self::Error> {
        self.dual_order
            .borrow_mut()
            .push(DualStart::Sports(request.key));
        let mut trace = self.trace.borrow_mut();
        trace.calls.push(SportsBridgeCall::Http(request.key));
        trace.requests.push(SportsCapturedRequest {
            method: request.method,
            key: request.key,
            url: request.url.to_owned(),
            accept: request.accept,
            receipt,
        });
        Ok(())
    }

    /// Retain provider warnings without changing their caught-source ordering.
    fn warn(&mut self, team: sports_schedule::Team, message: &str) {
        let mut trace = self.trace.borrow_mut();
        trace.calls.push(SportsBridgeCall::Warning(team));
        trace.warnings.push(message.to_owned());
    }

    /// Stage rows only; database work must start through the prepared writer later.
    fn start_persist(
        &mut self,
        rows: &[sports_schedule::Row],
        receipt: MajorSportsPersistReceipt,
    ) -> Result<(), Self::Error> {
        let events: Vec<_> = rows
            .iter()
            .map(|row| {
                let event = row.event();
                let Title::Text(title) = event.title else {
                    panic!("sports fixture title must remain text")
                };
                PreparedSportsEvent {
                    ends_at: event.ends_at,
                    event_type: event.event_type,
                    location: event.location.to_owned(),
                    pressure: event.pressure,
                    source: event.source.to_owned(),
                    source_id: event.source_id.to_owned(),
                    starts_at: event.starts_at,
                    title: title.to_owned(),
                }
            })
            .collect();
        *self.events.borrow_mut() = events;
        let mut trace = self.trace.borrow_mut();
        trace.calls.push(SportsBridgeCall::Persist);
        trace.persist = Some(receipt);
        Ok(())
    }

    /// Preserve the source runtime's exact error spelling.
    fn render_error(&self, error: &Self::Error) -> String {
        (*error).to_owned()
    }
}

type PreparedSportsBridge = MajorSportsRefresh<
    'static,
    MajorSportsPgPort<PreparedSportsProvider, PreparedTransport>,
    SportsDocuments,
    SportsPacific,
>;

struct PreparedDualFixture {
    ownership: SchedulerOwnership,
    actor: AdmittedDemandEventRefresh,
    sports: PreparedSportsBridge,
    school: DualSchoolBridge,
    sports_trace: Rc<RefCell<SportsTrace>>,
    school_trace: Rc<RefCell<Trace>>,
    sports_events: Rc<RefCell<Vec<PreparedSportsEvent>>>,
    order: Rc<RefCell<Vec<DualStart>>>,
}

struct NoRemainingEffects;

impl DemandEventRefreshEffects for NoRemainingEffects {
    /// Reject delegation because the composed fixture owns the sports branch.
    fn start_major_sports(&mut self, _token: DemandEventRefreshToken) {
        panic!("dual fixture owns sports")
    }

    /// Reject delegation because the composed fixture owns the school branch.
    fn start_school_breaks(&mut self, _token: DemandEventRefreshToken) {
        panic!("dual fixture owns school")
    }
}

/// Start both actual source wrappers under one admitted actor and shared transport.
fn prepared_dual_pending(epoch: u64, transport: PreparedTransport) -> PreparedDualFixture {
    let ownership = active_scheduler(epoch);
    let mut inputs = lifecycle_inputs(epoch as i64 * 1_000, epoch as u8);
    let mut database = LeaseDatabase::default();
    let mut actor = sports_actor(&ownership, &mut inputs, &mut database);
    let order = Rc::new(RefCell::new(Vec::new()));
    let sports_trace = Rc::new(RefCell::new(SportsTrace::default()));
    let sports_events = Rc::new(RefCell::new(Vec::new()));
    let sports_provider = MajorSportsPgPort::new(
        PreparedSportsProvider {
            trace: Rc::clone(&sports_trace),
            events: Rc::clone(&sports_events),
            dual_order: Rc::clone(&order),
        },
        DemandEventPgPreparedPort::new(transport.clone()),
    );
    let mut sports = MajorSportsRefresh::new_serial_persistence(
        sports_schedule::Window {
            from_date: "2026-05-30",
            to_date: "2027-06-30",
            from_year: 2026,
            to_year: 2026,
            from_ms: 1_780_099_200_000,
            to_ms: 1_814_313_600_000,
        },
        sports_provider,
        SportsDocuments,
        SportsPacific,
        sports_provider_wire::Limits {
            text: sports_provider_wire::DecodeLimits {
                received_bytes: 64,
                text_bytes: 64,
            },
            shape: sports_provider_shape::Limits {
                records: 16,
                coercion: js_json_text::Limits {
                    bytes: 512,
                    depth: 16,
                    visits: 256,
                },
            },
        },
        16,
    );
    let school_trace = Rc::new(RefCell::new(Trace::default()));
    let school_provider = SchoolBreakPgPort::new(
        OrderedSchoolSource {
            inner: Port {
                trace: Rc::clone(&school_trace),
            },
            dual_order: Rc::clone(&order),
        },
        DemandEventPgPreparedPort::new(transport),
    );
    let mut school = SchoolBreakRefresh::new_serial_persistence(
        &YEARS,
        ospi_school_job::Window {
            from_ms: i64::MIN,
            to_ms: i64::MAX,
        },
        &CALENDAR,
        school_limits(),
        school_provider,
    )
    .expect("dual school fixture must be admitted");
    let mut state = DemandEventRefreshState::new();
    let mut remaining = NoRemainingEffects;
    let mut school_effects = SchoolBreakDemandEventEffects::new(&mut school, &mut remaining);
    let mut effects = MajorSportsDemandEventEffects::new(&mut sports, &mut school_effects);
    assert_eq!(
        actor.start(&ownership, &mut state, &mut effects),
        AdmittedDemandEventStart::Started
    );
    PreparedDualFixture {
        ownership,
        actor,
        sports,
        school,
        sports_trace,
        school_trace,
        sports_events,
        order,
    }
}

/// Deliver one captured source result through the wrapped sports bridge.
fn deliver_prepared_sports(
    bridge: &mut PreparedSportsBridge,
    actor: &mut AdmittedDemandEventRefresh,
    ownership: &SchedulerOwnership,
    request: SportsCapturedRequest,
    body: &'static [u8],
) -> MajorSportsStep {
    bridge
        .deliver_http(
            actor,
            ownership,
            request.receipt,
            Ok(sports_provider_wire::HttpResponse {
                status: 200,
                read: move |limit| {
                    assert!(body.len() <= limit);
                    Ok(body)
                },
            }),
        )
        .expect("matching prepared-provider receipt")
}

/// Borrow one exact raw SELECT row for a staged event.
fn selected_values<'a>(
    id: &'a str,
    event: &'a Event<'a>,
    starts_at: &'a str,
    ends_at: &'a str,
    pressure: &'a str,
) -> [Option<&'a [u8]>; 11] {
    let Title::Text(title) = event.title else {
        panic!("selected fixture title must be text")
    };
    [
        Some(id.as_bytes()),
        Some(event.event_type.as_str().as_bytes()),
        Some(title.as_bytes()),
        Some(event.location.as_bytes()),
        Some(starts_at.as_bytes()),
        Some(ends_at.as_bytes()),
        Some(pressure.as_bytes()),
        Some(event.source.as_bytes()),
        Some(event.source_id.as_bytes()),
        Some(b"2027-01-15 08:00:00.123 +00:00"),
        Some(b"2027-01-15 08:00:00.123 +00:00"),
    ]
}

/// Borrow one exact raw INSERT row for a staged event.
fn inserted_values<'a>(
    id: &'a str,
    event: &'a Event<'a>,
    starts_at: &'a str,
    ends_at: &'a str,
) -> [Option<&'a [u8]>; 11] {
    let Title::Text(title) = event.title else {
        panic!("inserted fixture title must be text")
    };
    [
        Some(id.as_bytes()),
        Some(ends_at.as_bytes()),
        Some(event.event_type.as_str().as_bytes()),
        Some(event.location.as_bytes()),
        Some(b"0.08"),
        Some(event.source.as_bytes()),
        Some(event.source_id.as_bytes()),
        Some(starts_at.as_bytes()),
        Some(title.as_bytes()),
        Some(b"2027-01-15 08:00:00.123 +00:00"),
        Some(b"2027-01-15 08:00:00.123 +00:00"),
    ]
}

/// Prove actual OSPI HTML cleanup and a school INSERT use one exact prepared transport.
#[test]
fn demand_event_pg_prepared_port_school_cleanup_and_insert_keep_exact_physical_contract() {
    let transport = PreparedTransport::new(1_800_000_000_123);
    let (ownership, mut actor, mut bridge, trace) =
        prepared_school_cleanup_pending(251, transport.clone(), SchoolBreakStep::Pending);
    let cleanup = transport.request(0);
    assert_eq!(cleanup.statement, DELETE_STALE_SCHOOL_BREAK_EVENTS_SQL);
    assert_eq!(
        cleanup.expectation,
        DemandEventPgPreparedExpectation::Cleanup {
            rows: DemandEventSchoolCleanupRows::DeleteAny,
        }
    );
    assert_parameters(
        &cleanup,
        &[
            (25, "school-break"),
            (25, "generated-school-breaks"),
            (25, "ospi-school-breaks"),
            (23, "195004800"),
            (23, "229564800"),
        ],
    );
    finish_prepared_cleanup(&mut bridge, &mut actor, &ownership, &transport);
    assert_eq!(
        trace.borrow().calls,
        [Call::Sports, Call::Html, Call::Persist]
    );
    assert_eq!(trace.borrow().events.len(), 1);

    let borrowed = trace.borrow();
    let events: Vec<_> = borrowed.events.iter().map(OwnedEvent::event).collect();
    let event = events[0];
    let mut writer = DemandEventSerialWriter::new_school_break(&events, outer(&trace));
    let mut database = DemandEventPgPreparedPort::new(transport.clone());
    assert_eq!(
        writer.begin(&mut bridge, &mut actor, &ownership, &mut database),
        Ok(DemandEventSerialWriterStep::Pending)
    );
    let select_request = transport.request(1);
    assert_eq!(select_request.statement, SELECT_DEMAND_EVENT_SQL);
    assert_eq!(
        select_request.expectation,
        DemandEventPgPreparedExpectation::Write {
            phase: Phase::Select,
            rows: DemandEventWriteRows::SelectAtMostOne,
        }
    );
    assert_parameters(
        &select_request,
        &[(25, event.source), (25, event.source_id)],
    );
    let select = transport.take_writer();
    let no_rows = [];
    assert_eq!(
        writer.deliver_pg(
            &mut bridge,
            &mut actor,
            &ownership,
            &select,
            map_prepared_reply(|| {
                Ok::<_, &'static str>(raw_result(
                    DemandEventPgResultCommand::Select,
                    0,
                    &SELECT_COLUMNS,
                    &no_rows,
                ))
            }),
            &mut database,
        ),
        Ok(DemandEventSerialWriterStep::Pending)
    );
    let insert_request = transport.request(2);
    assert_eq!(insert_request.statement, INSERT_DEMAND_EVENT_SQL);
    assert_eq!(
        insert_request.expectation,
        DemandEventPgPreparedExpectation::Write {
            phase: Phase::Insert,
            rows: DemandEventWriteRows::InsertExactlyOne,
        }
    );
    let starts_at = event.starts_at.to_string();
    let ends_at = event.ends_at.to_string();
    let Title::Text(title) = event.title else {
        panic!("school title remains text")
    };
    assert_parameters(
        &insert_request,
        &[
            (23, &ends_at),
            (25, "school-break"),
            (25, "washington-state"),
            (701, "0.08"),
            (25, event.source),
            (25, event.source_id),
            (23, &starts_at),
            (25, title),
            (1_184, "2027-01-15 08:00:00.123 +00:00"),
            (1_184, "2027-01-15 08:00:00.123 +00:00"),
        ],
    );
    let insert = transport.take_writer();
    let insert_values = inserted_values("81", &event, &starts_at, &ends_at);
    let insert_rows = [DemandEventPgResultRow {
        values: &insert_values,
    }];
    assert_eq!(
        writer.deliver_pg(
            &mut bridge,
            &mut actor,
            &ownership,
            &insert,
            map_prepared_reply(|| {
                Ok::<_, &'static str>(raw_result(
                    DemandEventPgResultCommand::Insert,
                    1,
                    &INSERT_COLUMNS,
                    &insert_rows,
                ))
            }),
            &mut database,
        ),
        Ok(DemandEventSerialWriterStep::Branch(
            SchoolBreakStep::CallbackReady
        ))
    );
    assert_eq!(transport.attempts(), 3);
    assert_eq!(transport.pending_receipts(), 0);
    assert_eq!(transport.state.borrow().clock_reads, 1);
    drop(borrowed);
}

/// Prove source-order sports projection drives UPDATE and noop through the same transport.
#[test]
fn demand_event_pg_prepared_port_sports_source_order_updates_then_finishes_without_fallback() {
    use sports_schedule::{Key, Team};

    let transport = PreparedTransport::new(1_800_000_000_456);
    let PreparedDualFixture {
        ownership,
        mut actor,
        sports: mut bridge,
        school: mut school_bridge,
        sports_trace: trace,
        school_trace,
        sports_events: owned,
        order,
    } = prepared_dual_pending(252, transport.clone());
    assert_eq!(
        *order.borrow(),
        [DualStart::Sports(Key::Mlb), DualStart::School]
    );
    let school_request = school_trace
        .borrow()
        .request
        .as_ref()
        .expect("dual official GET")
        .clone();
    assert_eq!(
        school_bridge
            .deliver_http(&mut actor, &ownership, &school_request, || {
                Ok(SchoolBreakHttpResponse {
                    status: 200,
                    body: |_| {
                        Ok::<_, DemandEventPgPreparedError<&'static str>>(
                            b"<p>4/6/26-4/10/26</p>".as_slice(),
                        )
                    },
                })
            })
            .unwrap(),
        SchoolBreakStep::Pending
    );
    let cleanup = transport.take_cleanup();
    let no_cleanup_columns = [];
    let no_cleanup_rows = [];
    assert_eq!(
        school_bridge
            .deliver_cleanup_pg(
                &mut actor,
                &ownership,
                &cleanup,
                map_prepared_reply(|| {
                    Ok::<_, &'static str>(raw_result(
                        DemandEventPgResultCommand::Delete,
                        1,
                        &no_cleanup_columns,
                        &no_cleanup_rows,
                    ))
                }),
            )
            .unwrap(),
        SchoolBreakStep::Pending
    );
    assert_eq!(
        deliver_prepared_sports(
            &mut bridge,
            &mut actor,
            &ownership,
            sports_request(&trace, 0),
            b"mlb-fixture",
        ),
        MajorSportsStep::Pending
    );
    // settle all four sports source lanes after the school cleanup is in writer custody
    for index in 1..5 {
        // retain the one event-bearing ESPN fixture and three empty sources
        let body = if index == 1 {
            b"espn-fixture".as_slice()
        } else {
            b"espn-empty".as_slice()
        };
        assert_eq!(
            deliver_prepared_sports(
                &mut bridge,
                &mut actor,
                &ownership,
                sports_request(&trace, index),
                body,
            ),
            MajorSportsStep::Pending
        );
    }
    assert_eq!(
        trace
            .borrow()
            .requests
            .iter()
            .map(|request| request.key)
            .collect::<Vec<_>>(),
        [
            Key::Mlb,
            Key::Espn {
                team: Team::Nfl,
                year: 2026,
            },
            Key::Espn {
                team: Team::Nhl,
                year: 2026,
            },
            Key::Espn {
                team: Team::Mls,
                year: 2026,
            },
            Key::Espn {
                team: Team::Wnba,
                year: 2026,
            },
        ]
    );
    assert_eq!(owned.borrow().len(), 2);
    assert_eq!(transport.attempts(), 1);
    let borrowed = owned.borrow();
    let events: Vec<_> = borrowed.iter().map(PreparedSportsEvent::event).collect();
    let persist = trace
        .borrow()
        .persist
        .as_ref()
        .expect("sports staging receipt")
        .clone();
    let mut writer = DemandEventSerialWriter::new_major_sports(&events, persist);
    let mut database = DemandEventPgPreparedPort::new(transport.clone());
    assert_eq!(
        writer.begin(&mut bridge, &mut actor, &ownership, &mut database),
        Ok(DemandEventSerialWriterStep::Pending)
    );
    let school_borrowed = school_trace.borrow();
    let school_events: Vec<_> = school_borrowed
        .events
        .iter()
        .map(OwnedEvent::event)
        .collect();
    let mut school_writer =
        DemandEventSerialWriter::new_school_break(&school_events, outer(&school_trace));
    let mut school_database = DemandEventPgPreparedPort::new(transport.clone());
    assert_eq!(
        school_writer.begin(
            &mut school_bridge,
            &mut actor,
            &ownership,
            &mut school_database,
        ),
        Ok(DemandEventSerialWriterStep::Pending)
    );
    let sports_select_request = transport.request(1);
    let school_select_request = transport.request(2);
    assert_parameters(
        &sports_select_request,
        &[(25, events[0].source), (25, events[0].source_id)],
    );
    assert_parameters(
        &school_select_request,
        &[
            (25, school_events[0].source),
            (25, school_events[0].source_id),
        ],
    );
    let first_select = transport.take_writer();
    let school_select = transport.take_writer();
    let school_starts = school_events[0].starts_at.to_string();
    let school_ends = school_events[0].ends_at.to_string();
    let school_values = selected_values(
        "51",
        &school_events[0],
        &school_starts,
        &school_ends,
        "0.08",
    );
    let school_rows = [DemandEventPgResultRow {
        values: &school_values,
    }];
    assert_eq!(
        school_writer.deliver_pg(
            &mut school_bridge,
            &mut actor,
            &ownership,
            &school_select,
            map_prepared_reply(|| {
                Ok::<_, &'static str>(raw_result(
                    DemandEventPgResultCommand::Select,
                    1,
                    &SELECT_COLUMNS,
                    &school_rows,
                ))
            }),
            &mut school_database,
        ),
        Ok(DemandEventSerialWriterStep::Branch(
            SchoolBreakStep::CallbackReady
        ))
    );
    let first_starts = events[0].starts_at.to_string();
    let first_ends = events[0].ends_at.to_string();
    let first_values = selected_values("41", &events[0], &first_starts, &first_ends, "0.9");
    let first_rows = [DemandEventPgResultRow {
        values: &first_values,
    }];
    assert_eq!(
        writer.deliver_pg(
            &mut bridge,
            &mut actor,
            &ownership,
            &first_select,
            map_prepared_reply(|| {
                Ok::<_, &'static str>(raw_result(
                    DemandEventPgResultCommand::Select,
                    1,
                    &SELECT_COLUMNS,
                    &first_rows,
                ))
            }),
            &mut database,
        ),
        Ok(DemandEventSerialWriterStep::Pending)
    );
    let update_request = transport.request(3);
    assert_eq!(
        update_request.statement,
        "UPDATE \"DemandEvents\" SET \"pressure\" = $1, \"updatedAt\" = $2 WHERE \"id\" = $3"
    );
    assert_eq!(
        update_request.expectation,
        DemandEventPgPreparedExpectation::Write {
            phase: Phase::Update,
            rows: DemandEventWriteRows::UpdateAtMostOne,
        }
    );
    assert_parameters(
        &update_request,
        &[
            (701, "0.1"),
            (1_184, "2027-01-15 08:00:00.456 +00:00"),
            (23, "41"),
        ],
    );
    let update = transport.take_writer();
    let no_columns = [];
    let no_rows = [];
    assert_eq!(
        writer.deliver_pg(
            &mut bridge,
            &mut actor,
            &ownership,
            &update,
            map_prepared_reply(|| {
                Ok::<_, &'static str>(raw_result(
                    DemandEventPgResultCommand::Update,
                    1,
                    &no_columns,
                    &no_rows,
                ))
            }),
            &mut database,
        ),
        Ok(DemandEventSerialWriterStep::Pending)
    );
    let second_select = transport.take_writer();
    let second_starts = events[1].starts_at.to_string();
    let second_ends = events[1].ends_at.to_string();
    let second_values = selected_values("42", &events[1], &second_starts, &second_ends, "0.1");
    let second_rows = [DemandEventPgResultRow {
        values: &second_values,
    }];
    assert_eq!(
        writer.deliver_pg(
            &mut bridge,
            &mut actor,
            &ownership,
            &second_select,
            map_prepared_reply(|| {
                Ok::<_, &'static str>(raw_result(
                    DemandEventPgResultCommand::Select,
                    1,
                    &SELECT_COLUMNS,
                    &second_rows,
                ))
            }),
            &mut database,
        ),
        Ok(DemandEventSerialWriterStep::Branch(
            MajorSportsStep::CallbackReady
        ))
    );
    assert_eq!(transport.attempts(), 5);
    assert_eq!(transport.pending_receipts(), 0);
    assert_eq!(trace.borrow().events.len(), 0);
    let sports_callback = bridge.take_callback().expect("dual sports callback");
    assert!(matches!(
        actor.observe_callback(&ownership, sports_callback),
        AdmittedDemandEventObservation::Observed(DemandEventRefreshProgress::Pending)
    ));
    let school_callback = school_bridge.take_callback().expect("dual school callback");
    assert!(matches!(
        actor.observe_callback(&ownership, school_callback),
        AdmittedDemandEventObservation::Observed(DemandEventRefreshProgress::Completed(_))
    ));
}

/// Prove wrong, foreign, replayed, and lost deliveries leave raw results unread.
#[test]
fn demand_event_pg_prepared_port_receipt_and_authority_gates_leave_raw_results_unread() {
    let transport = PreparedTransport::new(1_800_000_000_789);
    let (ownership, mut actor, mut bridge, trace) =
        prepared_school_cleanup_pending(253, transport.clone(), SchoolBreakStep::Pending);
    let cleanup = transport.take_cleanup();
    let replay = cleanup.clone();
    let wrong_kind = trace
        .borrow()
        .request
        .as_ref()
        .expect("retired HTML receipt")
        .clone();
    let received = Cell::new(false);
    assert_eq!(
        bridge.deliver_cleanup_pg(
            &mut actor,
            &ownership,
            &wrong_kind,
            unread_result(&received),
        ),
        Err(SchoolBreakDeliveryError::MissingReceipt)
    );
    assert!(!received.get());

    let foreign_transport = PreparedTransport::new(1_800_000_000_790);
    let (foreign_ownership, mut foreign_actor, mut foreign_bridge, _foreign_trace) =
        prepared_school_cleanup_pending(254, foreign_transport.clone(), SchoolBreakStep::Pending);
    let foreign = foreign_transport.take_cleanup();
    assert_eq!(
        bridge.deliver_cleanup_pg(&mut actor, &ownership, &foreign, unread_result(&received),),
        Err(SchoolBreakDeliveryError::ForeignReceipt)
    );
    assert!(!received.get());
    let no_columns = [];
    let no_rows = [];
    assert_eq!(
        bridge
            .deliver_cleanup_pg(
                &mut actor,
                &ownership,
                &cleanup,
                map_prepared_reply(|| {
                    Ok::<_, &'static str>(raw_result(
                        DemandEventPgResultCommand::Delete,
                        0,
                        &no_columns,
                        &no_rows,
                    ))
                }),
            )
            .unwrap(),
        SchoolBreakStep::Pending
    );
    assert_eq!(
        bridge.deliver_cleanup_pg(&mut actor, &ownership, &replay, unread_result(&received),),
        Err(SchoolBreakDeliveryError::MissingReceipt)
    );
    assert!(!received.get());

    let foreign_no_columns = [];
    let foreign_no_rows = [];
    assert_eq!(
        foreign_bridge
            .deliver_cleanup_pg(
                &mut foreign_actor,
                &foreign_ownership,
                &foreign,
                map_prepared_reply(|| {
                    Ok::<_, &'static str>(raw_result(
                        DemandEventPgResultCommand::Delete,
                        0,
                        &foreign_no_columns,
                        &foreign_no_rows,
                    ))
                }),
            )
            .unwrap(),
        SchoolBreakStep::Pending
    );

    let borrowed = trace.borrow();
    let events: Vec<_> = borrowed.events.iter().map(OwnedEvent::event).collect();
    let mut writer = DemandEventSerialWriter::new(&events, outer(&trace));
    let mut database = DemandEventPgPreparedPort::new(transport.clone());
    assert_eq!(
        writer.begin(&mut bridge, &mut actor, &ownership, &mut database),
        Ok(DemandEventSerialWriterStep::Pending)
    );
    let select = transport.take_writer();
    let mut wrong_inputs = lifecycle_inputs(253_500, 0xfd);
    let mut wrong_database = LeaseDatabase::default();
    let mut wrong_actor = sports_actor(&ownership, &mut wrong_inputs, &mut wrong_database);
    assert_eq!(
        writer.deliver_pg(
            &mut bridge,
            &mut wrong_actor,
            &ownership,
            &select,
            unread_result(&received),
            &mut database,
        ),
        Err(DemandEventSerialWriterError::WrongActor)
    );
    assert!(!received.get());
    let select_no_rows = [];
    assert_eq!(
        writer.deliver_pg(
            &mut bridge,
            &mut actor,
            &ownership,
            &select,
            map_prepared_reply(|| {
                Ok::<_, &'static str>(raw_result(
                    DemandEventPgResultCommand::Select,
                    0,
                    &SELECT_COLUMNS,
                    &select_no_rows,
                ))
            }),
            &mut database,
        ),
        Ok(DemandEventSerialWriterStep::Pending)
    );
    assert_eq!(
        writer.deliver_pg(
            &mut bridge,
            &mut actor,
            &ownership,
            &select,
            unread_result(&received),
            &mut database,
        ),
        Err(DemandEventSerialWriterError::MissingReceipt)
    );
    assert!(!received.get());
    drop(borrowed);

    let loss_transport = PreparedTransport::new(1_800_000_000_791);
    let (mut loss_ownership, mut loss_actor, mut loss_bridge, loss_trace) =
        prepared_school_cleanup_pending(255, loss_transport.clone(), SchoolBreakStep::Pending);
    finish_prepared_cleanup(
        &mut loss_bridge,
        &mut loss_actor,
        &loss_ownership,
        &loss_transport,
    );
    let loss_borrowed = loss_trace.borrow();
    let loss_events: Vec<_> = loss_borrowed.events.iter().map(OwnedEvent::event).collect();
    let mut loss_writer = DemandEventSerialWriter::new(&loss_events, outer(&loss_trace));
    let mut loss_database = DemandEventPgPreparedPort::new(loss_transport.clone());
    assert_eq!(
        loss_writer.begin(
            &mut loss_bridge,
            &mut loss_actor,
            &loss_ownership,
            &mut loss_database,
        ),
        Ok(DemandEventSerialWriterStep::Pending)
    );
    let loss_select = loss_transport.take_writer();
    loss_ownership
        .lose_owner(OwnerEpoch::new(255))
        .expect("fixture owner loss");
    assert!(matches!(
        loss_writer.deliver_pg(
            &mut loss_bridge,
            &mut loss_actor,
            &loss_ownership,
            &loss_select,
            unread_result(&received),
            &mut loss_database,
        ),
        Ok(DemandEventSerialWriterStep::AuthorityClosed { .. })
    ));
    assert!(!received.get());
    assert_eq!(loss_transport.attempts(), 2);
}

/// Prove local encoding and native transport failures cannot fall back or start later work.
#[test]
fn demand_event_pg_prepared_port_encode_and_source_failures_are_distinct_and_terminal() {
    let transport = PreparedTransport::new(1_800_000_000_999);
    let (ownership, mut actor, mut bridge, trace) =
        prepared_school_cleanup_pending(256, transport.clone(), SchoolBreakStep::Pending);
    finish_prepared_cleanup(&mut bridge, &mut actor, &ownership, &transport);
    let borrowed = trace.borrow();
    let events: Vec<_> = borrowed.events.iter().map(OwnedEvent::event).collect();
    let mut writer = DemandEventSerialWriter::new(&events, outer(&trace));
    let mut database = DemandEventPgPreparedPort::new(transport.clone());
    assert_eq!(
        writer.begin(&mut bridge, &mut actor, &ownership, &mut database),
        Ok(DemandEventSerialWriterStep::Pending)
    );
    let select = transport.take_writer();
    transport.set_clock(8_640_000_000_000_001);
    let no_rows = [];
    assert_eq!(
        writer.deliver_pg(
            &mut bridge,
            &mut actor,
            &ownership,
            &select,
            map_prepared_reply(|| {
                Ok::<_, &'static str>(raw_result(
                    DemandEventPgResultCommand::Select,
                    0,
                    &SELECT_COLUMNS,
                    &no_rows,
                ))
            }),
            &mut database,
        ),
        Ok(DemandEventSerialWriterStep::Branch(
            SchoolBreakStep::CallbackReady
        ))
    );
    assert_eq!(transport.attempts(), 2);
    assert_eq!(transport.pending_receipts(), 0);
    assert!(matches!(
        bridge.take_callback(),
        Some(AdmittedDemandEventCallback::SchoolBreaks {
            outcome: Err(SchoolBreakError::PersistResult(
                DemandEventPgPreparedError::Encode(DemandEventPgParamError::TimestampOutOfDateClip)
            )),
            ..
        })
    ));
    assert_eq!(
        writer.begin(&mut bridge, &mut actor, &ownership, &mut database),
        Err(DemandEventSerialWriterError::Terminal)
    );
    assert_eq!(transport.attempts(), 2);
    drop(borrowed);

    let rejected = PreparedTransport::new(1_800_000_001_000);
    let (rejected_ownership, mut rejected_actor, mut rejected_bridge, rejected_trace) =
        prepared_school_cleanup_pending(257, rejected.clone(), SchoolBreakStep::Pending);
    finish_prepared_cleanup(
        &mut rejected_bridge,
        &mut rejected_actor,
        &rejected_ownership,
        &rejected,
    );
    let rejected_borrowed = rejected_trace.borrow();
    let rejected_events: Vec<_> = rejected_borrowed
        .events
        .iter()
        .map(OwnedEvent::event)
        .collect();
    let mut rejected_writer =
        DemandEventSerialWriter::new(&rejected_events, outer(&rejected_trace));
    let mut rejected_database = DemandEventPgPreparedPort::new(rejected.clone());
    rejected.reject_next("native prepared start failed");
    assert_eq!(
        rejected_writer.begin(
            &mut rejected_bridge,
            &mut rejected_actor,
            &rejected_ownership,
            &mut rejected_database,
        ),
        Ok(DemandEventSerialWriterStep::Branch(
            SchoolBreakStep::CallbackReady
        ))
    );
    assert_eq!(rejected.attempts(), 2);
    assert_eq!(rejected.pending_receipts(), 0);
    assert!(matches!(
        rejected_bridge.take_callback(),
        Some(AdmittedDemandEventCallback::SchoolBreaks {
            outcome: Err(SchoolBreakError::PersistResult(
                DemandEventPgPreparedError::Source("native prepared start failed")
            )),
            ..
        })
    ));

    let cleanup_rejected = PreparedTransport::new(1_800_000_001_001);
    cleanup_rejected.reject_next("native cleanup start failed");
    let (_cleanup_ownership, _cleanup_actor, mut cleanup_bridge, cleanup_trace) =
        prepared_school_cleanup_pending(
            258,
            cleanup_rejected.clone(),
            SchoolBreakStep::CallbackReady,
        );
    assert_eq!(cleanup_rejected.attempts(), 1);
    assert_eq!(cleanup_rejected.pending_receipts(), 0);
    assert_eq!(cleanup_trace.borrow().calls, [Call::Sports, Call::Html]);
    assert!(cleanup_trace.borrow().persist.is_none());
    assert!(matches!(
        cleanup_bridge.take_callback(),
        Some(AdmittedDemandEventCallback::SchoolBreaks {
            outcome: Err(SchoolBreakError::CleanupStart(
                DemandEventPgPreparedError::Source("native cleanup start failed")
            )),
            ..
        })
    ));
}
