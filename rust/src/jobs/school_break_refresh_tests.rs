//! Exercise the held school-break bridge through the admitted actor and typed SQL seams.

use super::*;

use crate::{
    admitted_demand_event_refresh::{
        AdmittedDemandEventCallback, AdmittedDemandEventObservation,
        AdmittedDemandEventOwnerObservation, AdmittedDemandEventTerminalTransition,
        CompletedDemandEventObservation,
    },
    demand_event_refresh::{
        DemandEventRefreshBranch, DemandEventRefreshEffects, DemandEventRefreshProgress,
        DemandEventRefreshState, DemandEventRefreshToken, DetachedDemandEventOutcome,
        MajorSportsRefreshResult,
    },
    ownership::OwnerEpoch,
    persistence::demand_event_school_cleanup_sql::{
        DELETE_STALE_SCHOOL_BREAK_EVENTS_SQL, DemandEventSchoolCleanupBind,
        DemandEventSchoolCleanupIntegerBoundary, DemandEventSchoolCleanupPostgresType,
        DemandEventSchoolCleanupRows, DemandEventSchoolCleanupScope, DemandEventSchoolCleanupSql,
        DemandEventSchoolCleanupTextField,
    },
    school_break_refresh::{
        SCHOOL_BREAK_METHOD, SchoolBreakDeliveryError, SchoolBreakDemandEventEffects,
        SchoolBreakError, SchoolBreakHttpResponse, SchoolBreakPort, SchoolBreakReceipt,
        SchoolBreakRefresh, SchoolBreakRequest, SchoolBreakStep,
    },
};
use demand_event_persist::{Action, EventType, Reply, Title, Writer};
use ospi_school_breaks::Date;
use ospi_school_job::{DayBounds, PacificCalendar};
use std::{cell::RefCell, rc::Rc};

/// Resolve deterministic second-aligned days without consulting ambient zone data.
struct SchoolCalendar;

impl PacificCalendar for SchoolCalendar {
    /// Map every valid fixture date to one stable synthetic day.
    fn day(&self, date: Date) -> Option<DayBounds> {
        let day = i64::from(date.year) * 400 + i64::from(date.month) * 32 + i64::from(date.day);
        let start_ms = day * 86_400_000;
        Some(DayBounds {
            start_ms,
            end_ms: start_ms + 86_399_999,
        })
    }
}

static SCHOOL_CALENDAR: SchoolCalendar = SchoolCalendar;

/// Return the synthetic start-of-day seconds used by cleanup assertions.
fn school_day_seconds(year: i32, month: u8, day: u8) -> i64 {
    (i64::from(year) * 400 + i64::from(month) * 32 + i64::from(day)) * 86_400
}

/// Supply reviewed parser and accumulation ceilings to every fixture bridge.
fn school_limits() -> ospi_school_job::Limits {
    ospi_school_job::Limits {
        years: 4,
        ranges: 16,
        school: ospi_school_breaks::Limits {
            ingress: html_ingress_utf8::DecodeLimits {
                received_bytes: 256,
                text_bytes: 256,
            },
            formatter: html_native_formatter::Limits {
                lexer: html_native_lexer::Limits {
                    input_bytes: 256,
                    events: 64,
                    attributes: 32,
                    retained_bytes: 256,
                },
                postlexical: html_formatter_postlexical::Limits {
                    stack: html_text_stack::Limits {
                        tokens: 64,
                        callbacks: 128,
                        input_bytes: 256,
                        open_tags: 16,
                        foreign_contexts: 16,
                    },
                    tree: html_formatter_home_tree::Limits {
                        events: 128,
                        nodes: 64,
                        bytes: 256,
                        attributes: 32,
                        depth: 16,
                    },
                },
                document: html_nowrap_document::Limits {
                    depth: 16,
                    visits: 128,
                    layout: html_nowrap_layout::Limits {
                        depth: 16,
                        events: 128,
                        input_bytes: 256,
                        output_bytes: 256,
                    },
                },
            },
            matches: 16,
            unique_ranges: 8,
        },
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SchoolCall {
    Sports,
    Html(i32),
    Warning(i32, u16),
    Cleanup(i32),
    Persist,
}

#[derive(Clone)]
struct CapturedSchoolRequest {
    method: &'static str,
    year: i32,
    url: String,
    accept: &'static str,
    receipt: SchoolBreakReceipt,
}

#[derive(Debug, PartialEq)]
struct CapturedSchoolEvent {
    event_type: &'static str,
    source: String,
    source_id: String,
    starts_at: f64,
    ends_at: f64,
    title: String,
}

#[derive(Default)]
struct SchoolTrace {
    calls: Vec<SchoolCall>,
    sports: Option<DemandEventRefreshToken>,
    requests: Vec<CapturedSchoolRequest>,
    cleanup_plans: Vec<DemandEventSchoolCleanupSql>,
    cleanup_receipts: Vec<SchoolBreakReceipt>,
    events: Vec<CapturedSchoolEvent>,
    persist_receipt: Option<SchoolBreakReceipt>,
}

struct SchoolPort {
    trace: Rc<RefCell<SchoolTrace>>,
}

impl SchoolBreakPort for SchoolPort {
    type Error = &'static str;

    /// Capture one exact OSPI GET without performing network I/O.
    fn start_html(
        &mut self,
        request: SchoolBreakRequest<'_>,
        receipt: SchoolBreakReceipt,
    ) -> Result<(), Self::Error> {
        let mut trace = self.trace.borrow_mut();
        trace.calls.push(SchoolCall::Html(request.year));
        trace.requests.push(CapturedSchoolRequest {
            method: request.method,
            year: request.year,
            url: request.url.to_owned(),
            accept: request.accept,
            receipt,
        });
        Ok(())
    }

    /// Capture the legacy non-success warning without using a logger.
    fn warn_unavailable(&mut self, year: i32, _url: &str, status: u16) {
        self.trace
            .borrow_mut()
            .calls
            .push(SchoolCall::Warning(year, status));
    }

    /// Retain the exact typed delete plan and its deferred acknowledgement.
    fn start_cleanup(
        &mut self,
        plan: DemandEventSchoolCleanupSql,
        receipt: SchoolBreakReceipt,
    ) -> Result<(), Self::Error> {
        let mut trace = self.trace.borrow_mut();
        trace.calls.push(SchoolCall::Cleanup(plan.year));
        trace.cleanup_plans.push(plan);
        trace.cleanup_receipts.push(receipt);
        Ok(())
    }

    /// Exercise the actual shared writer before retaining the batch receipt.
    fn start_persist(
        &mut self,
        rows: &[demand_event_persist::Event<'_>],
        receipt: SchoolBreakReceipt,
    ) -> Result<(), Self::Error> {
        let mut writer = Writer::new(rows);
        let mut events = Vec::new();
        // acknowledge each serial intent only after observing its canonical event
        loop {
            // preserve the actual writer phase protocol without a fake row sink
            match writer.action() {
                Action::Select { .. } => writer
                    .reply::<&'static str>(Reply::Selected(None))
                    .expect("fixture lookup must admit an insert"),
                Action::Insert(event) => {
                    // retain the canonical scalar title supplied to the insert
                    let title = match event.title {
                        Title::Text(value) | Title::Number(value) => value.to_owned(),
                        Title::Bool(value) => value.to_string(),
                        Title::Array | Title::Object => {
                            panic!("school fixture must not stage a composite title")
                        }
                    };
                    events.push(CapturedSchoolEvent {
                        event_type: event.event_type.as_str(),
                        source: event.source.to_owned(),
                        source_id: event.source_id.to_owned(),
                        starts_at: event.starts_at,
                        ends_at: event.ends_at,
                        title,
                    });
                    writer
                        .reply::<&'static str>(Reply::Written)
                        .expect("fixture insert must advance the serial writer");
                }
                Action::Update { .. } => panic!("empty fixture database cannot update"),
                Action::Done => break,
                Action::Stopped => panic!("successful fixture writer cannot stop early"),
            }
        }
        let mut trace = self.trace.borrow_mut();
        trace.calls.push(SchoolCall::Persist);
        trace.events = events;
        trace.persist_receipt = Some(receipt);
        Ok(())
    }
}

struct SchoolRemainingEffects {
    trace: Rc<RefCell<SchoolTrace>>,
}

impl DemandEventRefreshEffects for SchoolRemainingEffects {
    /// Capture the sports sibling before the school bridge starts.
    fn start_major_sports(&mut self, token: DemandEventRefreshToken) {
        let mut trace = self.trace.borrow_mut();
        trace.calls.push(SchoolCall::Sports);
        trace.sports = Some(token);
    }

    /// Reject accidental delegation of the branch owned by this bridge.
    fn start_school_breaks(&mut self, _token: DemandEventRefreshToken) {
        panic!("school bridge must intercept the school-break branch")
    }
}

type SchoolBridge = SchoolBreakRefresh<'static, SchoolCalendar, SchoolPort>;

/// Construct one dormant bridge with explicit years, window and limits.
fn school_bridge(
    years: &'static [i32],
    window: ospi_school_job::Window,
    trace: Rc<RefCell<SchoolTrace>>,
) -> SchoolBridge {
    SchoolBreakRefresh::new(
        years,
        window,
        &SCHOOL_CALENDAR,
        school_limits(),
        SchoolPort { trace },
    )
    .expect("school fixture must satisfy admission limits")
}

/// Start the school bridge from the real outer sports-then-school callback order.
fn start_school(
    actor: &mut AdmittedDemandEventRefresh,
    ownership: &SchedulerOwnership,
    bridge: &mut SchoolBridge,
    trace: Rc<RefCell<SchoolTrace>>,
) {
    let mut state = DemandEventRefreshState::new();
    let mut remaining = SchoolRemainingEffects { trace };
    let mut effects = SchoolBreakDemandEventEffects::new(bridge, &mut remaining);
    assert_eq!(
        actor.start(ownership, &mut state, &mut effects),
        AdmittedDemandEventStart::Started
    );
}

/// Copy one captured request without exposing the fixture's mutable trace borrow.
fn school_request(trace: &Rc<RefCell<SchoolTrace>>, index: usize) -> CapturedSchoolRequest {
    trace.borrow().requests[index].clone()
}

/// Return one retained cleanup receipt in physical handoff order.
fn school_cleanup_receipt(trace: &Rc<RefCell<SchoolTrace>>, index: usize) -> SchoolBreakReceipt {
    trace.borrow().cleanup_receipts[index].clone()
}

/// Return the one retained shared-writer receipt.
fn school_persist_receipt(trace: &Rc<RefCell<SchoolTrace>>) -> SchoolBreakReceipt {
    trace
        .borrow()
        .persist_receipt
        .as_ref()
        .expect("school persistence handoff must be pending")
        .clone()
}

/// Deliver one successful fixture document through the actual body and parser boundary.
fn school_deliver_html(
    bridge: &mut SchoolBridge,
    actor: &mut AdmittedDemandEventRefresh,
    ownership: &SchedulerOwnership,
    request: CapturedSchoolRequest,
    body: &'static [u8],
) -> SchoolBreakStep {
    bridge
        .deliver_http(actor, ownership, &request.receipt, || {
            Ok(SchoolBreakHttpResponse {
                status: 200,
                body: move |limit| {
                    assert_eq!(limit, 256);
                    assert!(body.len() <= limit);
                    Ok::<_, &'static str>(body)
                },
            })
        })
        .expect("matching school receipt must be accepted")
}

/// Assert one half-open typed cleanup statement and its physical bind types.
fn assert_school_cleanup(plan: DemandEventSchoolCleanupSql, year: i32) {
    let starts_at = school_day_seconds(year, 8, 1);
    let ends_before = school_day_seconds(year + 1, 8, 1);
    assert_eq!(plan.statement, DELETE_STALE_SCHOOL_BREAK_EVENTS_SQL);
    assert_eq!(plan.year, year);
    assert_eq!(plan.rows, DemandEventSchoolCleanupRows::DeleteAny);
    assert_eq!(
        plan.scope,
        DemandEventSchoolCleanupScope::IndependentSerialStatement
    );
    assert_eq!(
        plan.binds,
        [
            DemandEventSchoolCleanupBind::Text {
                field: DemandEventSchoolCleanupTextField::EventType,
                value: "school-break",
            },
            DemandEventSchoolCleanupBind::Text {
                field: DemandEventSchoolCleanupTextField::Source,
                value: "generated-school-breaks",
            },
            DemandEventSchoolCleanupBind::Text {
                field: DemandEventSchoolCleanupTextField::Source,
                value: "ospi-school-breaks",
            },
            DemandEventSchoolCleanupBind::InputInteger {
                boundary: DemandEventSchoolCleanupIntegerBoundary::StartsAtInclusive,
                value: starts_at,
            },
            DemandEventSchoolCleanupBind::InputInteger {
                boundary: DemandEventSchoolCleanupIntegerBoundary::EndsBeforeExclusive,
                value: ends_before,
            },
        ]
    );
    assert_eq!(
        plan.binds.map(DemandEventSchoolCleanupBind::postgres_type),
        [
            DemandEventSchoolCleanupPostgresType::Text,
            DemandEventSchoolCleanupPostgresType::Text,
            DemandEventSchoolCleanupPostgresType::Text,
            DemandEventSchoolCleanupPostgresType::Integer,
            DemandEventSchoolCleanupPostgresType::Integer,
        ]
    );
}

/// Gate every next year on cleanup acknowledgement and count official rows before overlap.
#[test]
fn school_break_official_cleanup_is_half_open_serial_and_counts_outside_window() {
    static YEARS: [i32; 2] = [2025, 2026];
    let ownership = active_scheduler(161);
    let mut inputs = lifecycle_inputs(161_000, 0xa1);
    let mut database = LeaseDatabase::default();
    let mut actor = sports_actor(&ownership, &mut inputs, &mut database);
    let trace = Rc::new(RefCell::new(SchoolTrace::default()));
    let outside = school_day_seconds(2020, 1, 1) * 1_000;
    let mut bridge = school_bridge(
        &YEARS,
        ospi_school_job::Window {
            from_ms: outside,
            to_ms: outside + 1,
        },
        Rc::clone(&trace),
    );
    start_school(&mut actor, &ownership, &mut bridge, Rc::clone(&trace));
    assert_eq!(
        trace.borrow().calls,
        [SchoolCall::Sports, SchoolCall::Html(2025)]
    );
    let first = school_request(&trace, 0);
    assert_eq!(first.method, SCHOOL_BREAK_METHOD);
    assert_eq!(first.year, 2025);
    assert_eq!(first.accept, "text/html");
    assert_eq!(
        first.url,
        "https://ospi.k12.wa.us/about-ospi/about-school-districts/2025-26-school-breaks"
    );
    assert_eq!(
        school_deliver_html(
            &mut bridge,
            &mut actor,
            &ownership,
            first,
            b"<p>4/6/26-4/10/26</p>",
        ),
        SchoolBreakStep::Pending
    );
    assert_eq!(trace.borrow().requests.len(), 1);
    assert_school_cleanup(trace.borrow().cleanup_plans[0], 2025);
    assert_eq!(
        bridge
            .deliver_cleanup(
                &mut actor,
                &ownership,
                &school_cleanup_receipt(&trace, 0),
                || Ok(()),
            )
            .unwrap(),
        SchoolBreakStep::Pending
    );
    let second = school_request(&trace, 1);
    assert_eq!(second.year, 2026);
    assert_eq!(
        second.url,
        "https://ospi.k12.wa.us/about-ospi/about-school-districts/2026-27-school-breaks"
    );
    assert_eq!(
        school_deliver_html(
            &mut bridge,
            &mut actor,
            &ownership,
            second,
            b"<p>12/22/26-1/2/27</p>",
        ),
        SchoolBreakStep::Pending
    );
    assert_eq!(trace.borrow().requests.len(), 2);
    assert_school_cleanup(trace.borrow().cleanup_plans[1], 2026);
    assert_eq!(
        bridge
            .deliver_cleanup(
                &mut actor,
                &ownership,
                &school_cleanup_receipt(&trace, 1),
                || Ok(()),
            )
            .unwrap(),
        SchoolBreakStep::Pending
    );
    assert!(trace.borrow().events.is_empty());
    assert_eq!(
        bridge
            .deliver_persist(
                &mut actor,
                &ownership,
                &school_persist_receipt(&trace),
                || Ok(()),
            )
            .unwrap(),
        SchoolBreakStep::CallbackReady
    );
    let callback = bridge
        .take_callback()
        .expect("school summary must be exposed exactly once");
    assert!(matches!(
        &callback,
        AdmittedDemandEventCallback::SchoolBreaks {
            outcome: Ok(result),
            ..
        } if result.events_written == 0 && result.official_events == 2
    ));
    assert!(matches!(
        actor.observe_callback(&ownership, callback),
        AdmittedDemandEventObservation::Observed(DemandEventRefreshProgress::Pending)
    ));
    let sports = trace.borrow().sports.expect("sports sibling token");
    assert!(matches!(
        actor.observe_callback(
            &ownership,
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

/// Ignore a 404 body, generate fallback rows and pass them through the shared writer.
#[test]
fn school_break_404_never_reads_body_and_persists_generated_writer_inputs() {
    static YEARS: [i32; 1] = [2025];
    let ownership = active_scheduler(162);
    let mut inputs = lifecycle_inputs(162_000, 0xa2);
    let mut database = LeaseDatabase::default();
    let mut actor = sports_actor(&ownership, &mut inputs, &mut database);
    let trace = Rc::new(RefCell::new(SchoolTrace::default()));
    let mut bridge = school_bridge(
        &YEARS,
        ospi_school_job::Window {
            from_ms: i64::MIN,
            to_ms: i64::MAX,
        },
        Rc::clone(&trace),
    );
    start_school(&mut actor, &ownership, &mut bridge, Rc::clone(&trace));
    let request = school_request(&trace, 0);
    let replay = request.receipt.clone();
    assert_eq!(
        bridge
            .deliver_http(&mut actor, &ownership, &request.receipt, || Ok(
                SchoolBreakHttpResponse {
                    status: 404,
                    body: |_| -> Result<&'static [u8], &'static str> {
                        panic!("404 fallback must not read its body")
                    },
                }
            ),)
            .unwrap(),
        SchoolBreakStep::Pending
    );
    assert_eq!(
        bridge.deliver_http(&mut actor, &ownership, &replay, || Err::<
            SchoolBreakHttpResponse<fn(usize) -> Result<&'static [u8], &'static str>>,
            _,
        >("replay"),),
        Err(SchoolBreakDeliveryError::MissingReceipt)
    );
    {
        let trace = trace.borrow();
        assert_eq!(
            trace.calls,
            [
                SchoolCall::Sports,
                SchoolCall::Html(2025),
                SchoolCall::Warning(2025, 404),
                SchoolCall::Persist,
            ]
        );
        assert!(trace.cleanup_plans.is_empty());
        assert_eq!(trace.events.len(), 3);
        assert!(trace.events.iter().all(|event| event.event_type
            == EventType::SchoolBreak.as_str()
            && event.source == "generated-school-breaks"
            && event.source_id.starts_with("generated-school-breaks-")
            && event.starts_at < event.ends_at
            && event.title.starts_with("Washington ")));
    }
    assert_eq!(
        bridge
            .deliver_persist(
                &mut actor,
                &ownership,
                &school_persist_receipt(&trace),
                || Ok(()),
            )
            .unwrap(),
        SchoolBreakStep::CallbackReady
    );
    assert!(matches!(
        bridge.take_callback(),
        Some(AdmittedDemandEventCallback::SchoolBreaks {
            outcome: Ok(result),
            ..
        }) if result.events_written == 3 && result.official_events == 0
    ));
}

/// Keep transport and body collection failures distinct from local HTTP fallback.
#[test]
fn school_break_transport_and_body_errors_are_typed_without_follow_up() {
    static YEARS: [i32; 1] = [2025];
    // transport rejection stops before warning, cleanup or persistence
    {
        let ownership = active_scheduler(163);
        let mut inputs = lifecycle_inputs(163_000, 0xa3);
        let mut database = LeaseDatabase::default();
        let mut actor = sports_actor(&ownership, &mut inputs, &mut database);
        let trace = Rc::new(RefCell::new(SchoolTrace::default()));
        let mut bridge = school_bridge(
            &YEARS,
            ospi_school_job::Window {
                from_ms: i64::MIN,
                to_ms: i64::MAX,
            },
            Rc::clone(&trace),
        );
        start_school(&mut actor, &ownership, &mut bridge, Rc::clone(&trace));
        assert_eq!(
            bridge
                .deliver_http(
                    &mut actor,
                    &ownership,
                    &school_request(&trace, 0).receipt,
                    || Err::<
                        SchoolBreakHttpResponse<fn(usize) -> Result<&'static [u8], &'static str>>,
                        _,
                    >("transport"),
                )
                .unwrap(),
            SchoolBreakStep::CallbackReady
        );
        assert!(matches!(
            bridge.take_callback(),
            Some(AdmittedDemandEventCallback::SchoolBreaks {
                outcome: Err(SchoolBreakError::RequestResult("transport")),
                ..
            })
        ));
        assert_eq!(trace.borrow().calls.len(), 2);
    }

    // successful status with a collection error remains a body failure
    {
        let ownership = active_scheduler(164);
        let mut inputs = lifecycle_inputs(164_000, 0xa4);
        let mut database = LeaseDatabase::default();
        let mut actor = sports_actor(&ownership, &mut inputs, &mut database);
        let trace = Rc::new(RefCell::new(SchoolTrace::default()));
        let mut bridge = school_bridge(
            &YEARS,
            ospi_school_job::Window {
                from_ms: i64::MIN,
                to_ms: i64::MAX,
            },
            Rc::clone(&trace),
        );
        start_school(&mut actor, &ownership, &mut bridge, Rc::clone(&trace));
        assert_eq!(
            bridge
                .deliver_http(
                    &mut actor,
                    &ownership,
                    &school_request(&trace, 0).receipt,
                    || Ok(SchoolBreakHttpResponse {
                        status: 200,
                        body: |_| Err::<&'static [u8], _>("body"),
                    }),
                )
                .unwrap(),
            SchoolBreakStep::CallbackReady
        );
        assert!(matches!(
            bridge.take_callback(),
            Some(AdmittedDemandEventCallback::SchoolBreaks {
                outcome: Err(SchoolBreakError::ResponseBody("body")),
                ..
            })
        ));
        assert_eq!(trace.borrow().calls.len(), 2);
    }
}

/// Dispatch an empty job synchronously and fence every handed receipt exactly once.
#[test]
fn school_break_empty_start_and_receipts_are_actor_kind_and_one_shot_bound() {
    static EMPTY: [i32; 0] = [];
    static YEARS: [i32; 1] = [2025];
    // an empty coordinator still hands persistence off inside the original start gate
    {
        let ownership = active_scheduler(167);
        let mut inputs = lifecycle_inputs(167_000, 0xa8);
        let mut database = LeaseDatabase::default();
        let mut actor = sports_actor(&ownership, &mut inputs, &mut database);
        let trace = Rc::new(RefCell::new(SchoolTrace::default()));
        let mut bridge = school_bridge(
            &EMPTY,
            ospi_school_job::Window {
                from_ms: i64::MIN,
                to_ms: i64::MAX,
            },
            Rc::clone(&trace),
        );
        start_school(&mut actor, &ownership, &mut bridge, Rc::clone(&trace));
        assert_eq!(
            trace.borrow().calls,
            [SchoolCall::Sports, SchoolCall::Persist]
        );
        assert!(trace.borrow().requests.is_empty());
        assert!(trace.borrow().events.is_empty());
        assert_eq!(
            bridge
                .deliver_persist(
                    &mut actor,
                    &ownership,
                    &school_persist_receipt(&trace),
                    || Ok(()),
                )
                .unwrap(),
            SchoolBreakStep::CallbackReady
        );
        assert!(matches!(
            bridge.take_callback(),
            Some(AdmittedDemandEventCallback::SchoolBreaks {
                outcome: Ok(result),
                ..
            }) if result.events_written == 0 && result.official_events == 0
        ));
    }

    let ownership = active_scheduler(165);
    let mut inputs = lifecycle_inputs(165_000, 0xa5);
    let mut database = LeaseDatabase::default();
    let mut actor = sports_actor(&ownership, &mut inputs, &mut database);
    let trace = Rc::new(RefCell::new(SchoolTrace::default()));
    let mut bridge = school_bridge(
        &YEARS,
        ospi_school_job::Window {
            from_ms: i64::MIN,
            to_ms: i64::MAX,
        },
        Rc::clone(&trace),
    );
    start_school(&mut actor, &ownership, &mut bridge, Rc::clone(&trace));
    let receipt = school_request(&trace, 0).receipt;
    let replay = receipt.clone();

    let foreign_trace = Rc::new(RefCell::new(SchoolTrace::default()));
    let mut foreign = school_bridge(
        &YEARS,
        ospi_school_job::Window {
            from_ms: i64::MIN,
            to_ms: i64::MAX,
        },
        foreign_trace,
    );
    assert_eq!(
        foreign.deliver_http(&mut actor, &ownership, &receipt, || Err::<
            SchoolBreakHttpResponse<fn(usize) -> Result<&'static [u8], &'static str>>,
            _,
        >("foreign"),),
        Err(SchoolBreakDeliveryError::ForeignReceipt)
    );

    let mut other_inputs = lifecycle_inputs(165_100, 0xa6);
    let mut other_database = LeaseDatabase::default();
    let mut other_actor = sports_actor(&ownership, &mut other_inputs, &mut other_database);
    assert_eq!(
        bridge.deliver_http(&mut other_actor, &ownership, &receipt, || Err::<
            SchoolBreakHttpResponse<fn(usize) -> Result<&'static [u8], &'static str>>,
            _,
        >(
            "wrong actor"
        ),),
        Err(SchoolBreakDeliveryError::WrongActor)
    );
    assert_eq!(
        bridge.deliver_cleanup(&mut actor, &ownership, &receipt, || Ok(())),
        Err(SchoolBreakDeliveryError::WrongKind)
    );
    assert_eq!(
        bridge
            .deliver_http(&mut actor, &ownership, &receipt, || Ok(
                SchoolBreakHttpResponse {
                    status: 404,
                    body: |_| -> Result<&'static [u8], &'static str> {
                        panic!("wrong-kind attempts cannot force a body read")
                    },
                }
            ),)
            .unwrap(),
        SchoolBreakStep::Pending
    );
    assert_eq!(
        bridge.deliver_http(&mut actor, &ownership, &replay, || Err::<
            SchoolBreakHttpResponse<fn(usize) -> Result<&'static [u8], &'static str>>,
            _,
        >("replay"),),
        Err(SchoolBreakDeliveryError::MissingReceipt)
    );
}

/// Drain only the handed GET after owner loss and never synthesize cleanup work.
#[test]
fn school_break_completed_post_loss_drains_held_get_without_new_cleanup() {
    static YEARS: [i32; 1] = [2025];
    let mut ownership = active_scheduler(166);
    let mut inputs = lifecycle_inputs(166_000, 0xa7);
    let mut database = LeaseDatabase::default();
    let mut actor = sports_actor(&ownership, &mut inputs, &mut database);
    let trace = Rc::new(RefCell::new(SchoolTrace::default()));
    let mut bridge = school_bridge(
        &YEARS,
        ospi_school_job::Window {
            from_ms: i64::MIN,
            to_ms: i64::MAX,
        },
        Rc::clone(&trace),
    );
    start_school(&mut actor, &ownership, &mut bridge, Rc::clone(&trace));
    let receipt = school_request(&trace, 0).receipt;
    let replay = receipt.clone();
    ownership.lose_owner(OwnerEpoch::new(166)).unwrap();
    assert!(matches!(
        actor.observe_owner(&ownership),
        AdmittedDemandEventOwnerObservation::Lost(_)
    ));
    // transfer detached callbacks only after the actor records confirmed loss
    let AdmittedDemandEventTerminalTransition::Ready(mut completed) = actor.into_terminal() else {
        panic!("owner loss must transfer detached school custody")
    };
    assert_eq!(
        bridge.retire_terminal(&completed, &receipt).unwrap(),
        SchoolBreakStep::CallbackReady
    );
    assert_eq!(
        bridge.retire_terminal(&completed, &replay),
        Err(SchoolBreakDeliveryError::MissingReceipt)
    );
    assert_eq!(
        trace.borrow().calls,
        [SchoolCall::Sports, SchoolCall::Html(2025)]
    );
    assert!(trace.borrow().cleanup_plans.is_empty());
    assert!(trace.borrow().persist_receipt.is_none());
    let callback = bridge
        .take_callback()
        .expect("terminal drain must settle school custody once");
    assert!(matches!(
        &callback,
        AdmittedDemandEventCallback::SchoolBreaks {
            outcome: Err(SchoolBreakError::ControlledStop),
            ..
        }
    ));
    assert!(matches!(
        completed.observe_detached_callback(callback),
        CompletedDemandEventObservation::Observed(DemandEventRefreshProgress::Rejected(
            ref failure
        )) if failure.branch == DemandEventRefreshBranch::SchoolBreaks
            && failure.remaining_branches == 1
    ));
    let sports = trace.borrow().sports.expect("detached sports token");
    assert!(matches!(
        completed.observe_detached_callback(AdmittedDemandEventCallback::MajorSports {
            token: sports,
            outcome: Ok::<_, SchoolBreakError<&'static str>>(MajorSportsRefreshResult {
                events_written: 0,
            }),
        }),
        CompletedDemandEventObservation::Observed(DemandEventRefreshProgress::DetachedSettled {
            branch: DemandEventRefreshBranch::MajorSports,
            outcome: DetachedDemandEventOutcome::Completed,
            remaining_branches: 0,
        })
    ));
}
