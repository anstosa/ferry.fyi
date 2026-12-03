//! Exercise the admitted major-sports bridge with inert provider and database boundaries.

use super::*;

use ospi_school_window::{OffsetSource, Zone};
use sports_provider_iso::Lookup;
use sports_provider_shape::{Json, Kind};
use sports_provider_wire::{JsonParser, ParseError, Parsed};

use crate::{
    admitted_demand_event_refresh::{
        AdmittedDemandEventCallback, AdmittedDemandEventManualSelection,
        AdmittedDemandEventObservation, AdmittedDemandEventRefresh,
        CompletedDemandEventPartsTransition,
    },
    demand_event_refresh::{
        DemandEventRefreshEffects, DemandEventRefreshProgress, DemandEventRefreshState,
        DemandEventRefreshToken, SchoolBreakRefreshResult,
    },
    major_sports_refresh::{
        MAJOR_SPORTS_METHOD, MajorSportsDeliveryError, MajorSportsDemandEventEffects,
        MajorSportsError, MajorSportsHttpReceipt, MajorSportsPersistReceipt, MajorSportsPort,
        MajorSportsRefresh, MajorSportsRequest, MajorSportsStep,
    },
};

use std::{cell::RefCell, rc::Rc};

/// Represent only JSON values explicitly declared by the provider fixtures.
#[derive(Clone, Copy)]
enum SportsJsonValue {
    Null,
    Number(f64),
    String(&'static str),
    Array(&'static [SportsJsonValue]),
    Object(&'static [(&'static str, SportsJsonValue)]),
}

/// Borrow one immutable fixture tree through the real provider-shape interface.
struct SportsJsonTree(&'static SportsJsonValue);

impl Json for SportsJsonTree {
    type Node = &'static SportsJsonValue;

    /// Classify the exact fixture node without coercing provider kinds.
    fn kind(&self, node: Self::Node) -> Kind<'_> {
        match node {
            SportsJsonValue::Null => Kind::Null,
            SportsJsonValue::Number(value) => Kind::Number(*value),
            SportsJsonValue::String(value) => Kind::String(value),
            SportsJsonValue::Array(_) => Kind::Array,
            SportsJsonValue::Object(_) => Kind::Object,
        }
    }

    /// Read one own object field from the fixture.
    fn field(&self, node: Self::Node, name: &str) -> Option<Self::Node> {
        match node {
            SportsJsonValue::Object(fields) => fields
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| value),
            SportsJsonValue::Null
            | SportsJsonValue::Number(_)
            | SportsJsonValue::String(_)
            | SportsJsonValue::Array(_) => None,
        }
    }

    /// Return the exact dense fixture-array length.
    fn array_len(&self, node: Self::Node) -> Option<usize> {
        match node {
            SportsJsonValue::Array(children) => Some(children.len()),
            SportsJsonValue::Null
            | SportsJsonValue::Number(_)
            | SportsJsonValue::String(_)
            | SportsJsonValue::Object(_) => None,
        }
    }

    /// Select one dense fixture-array child without synthesizing holes.
    fn array_item(&self, node: Self::Node, index: usize) -> Option<Self::Node> {
        match node {
            SportsJsonValue::Array(children) => children.get(index),
            SportsJsonValue::Null
            | SportsJsonValue::Number(_)
            | SportsJsonValue::String(_)
            | SportsJsonValue::Object(_) => None,
        }
    }
}

const SPORTS_MLB_ROOT: SportsJsonValue = SportsJsonValue::Object(&[(
    "dates",
    SportsJsonValue::Array(&[SportsJsonValue::Object(&[(
        "games",
        SportsJsonValue::Array(&[SportsJsonValue::Object(&[
            ("gamePk", SportsJsonValue::Number(47.0)),
            ("gameDate", SportsJsonValue::String("2026-06-01T20:00:00Z")),
            (
                "teams",
                SportsJsonValue::Object(&[
                    (
                        "away",
                        SportsJsonValue::Object(&[(
                            "team",
                            SportsJsonValue::Object(&[(
                                "name",
                                SportsJsonValue::String("Portland Pioneers"),
                            )]),
                        )]),
                    ),
                    (
                        "home",
                        SportsJsonValue::Object(&[(
                            "team",
                            SportsJsonValue::Object(&[("id", SportsJsonValue::Number(136.0))]),
                        )]),
                    ),
                ]),
            ),
        ])]),
    )])]),
)]);

const SPORTS_HOME_COMPETITION: SportsJsonValue = SportsJsonValue::Object(&[(
    "competitors",
    SportsJsonValue::Array(&[SportsJsonValue::Object(&[(
        "homeAway",
        SportsJsonValue::String("home"),
    )])]),
)]);

const SPORTS_ESPN_ROOT: SportsJsonValue = SportsJsonValue::Object(&[(
    "events",
    SportsJsonValue::Array(&[
        SportsJsonValue::Object(&[
            ("id", SportsJsonValue::String("home-9")),
            ("date", SportsJsonValue::String("2026-06-02T02:00:00Z")),
            (
                "competitions",
                SportsJsonValue::Array(&[SPORTS_HOME_COMPETITION]),
            ),
            ("name", SportsJsonValue::String("Fixture home game")),
        ]),
        SportsJsonValue::Null,
    ]),
)]);

const SPORTS_EMPTY_ESPN_ROOT: SportsJsonValue =
    SportsJsonValue::Object(&[("events", SportsJsonValue::Array(&[]))]);

/// Select a bounded inert tree after the real byte ingress decodes its fixture label.
struct SportsDocuments;

impl JsonParser for SportsDocuments {
    type View<'a> = SportsJsonTree;

    /// Route only known fixture labels and make parser absence explicit.
    fn parse<'a>(&'a self, text: &'a str) -> Result<Parsed<Self::View<'a>>, ParseError> {
        let root = match text {
            "mlb-fixture" => &SPORTS_MLB_ROOT,
            "espn-fixture" => &SPORTS_ESPN_ROOT,
            "espn-empty" => &SPORTS_EMPTY_ESPN_ROOT,
            _ => {
                return Err(ParseError::Local(
                    sports_provider_wire::Error::ParserUnavailable,
                ));
            }
        };
        Ok(Parsed {
            view: SportsJsonTree(root),
            root,
        })
    }
}

/// Supply the reviewed fixed-offset fixture without consulting an ambient timezone database.
struct SportsPacific;

impl OffsetSource for SportsPacific {
    /// Resolve only the Pacific zone used by omitted-offset provider timestamps.
    fn offset_seconds(&self, name: &str, _instant_ms: i64) -> Option<i32> {
        (name == "America/Los_Angeles").then_some(-25_200)
    }
}

impl Lookup for SportsPacific {
    /// Return only the one named zone admitted by this inert fixture.
    fn named_zone<'a>(
        &self,
        name: &'a str,
    ) -> Result<Option<Zone<'a>>, sports_provider_iso::Error> {
        Ok((name == "America/Los_Angeles").then_some(Zone::Named(name)))
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum SportsBridgeCall {
    Http(sports_schedule::Key),
    Warning(sports_schedule::Team),
    Persist,
    School,
}

struct SportsCapturedRequest {
    method: &'static str,
    key: sports_schedule::Key,
    url: String,
    accept: &'static str,
    receipt: MajorSportsHttpReceipt,
}

#[derive(Debug, Eq, PartialEq)]
struct SportsCapturedEvent {
    source: String,
    source_id: String,
    title: String,
}

#[derive(Default)]
struct SportsTrace {
    calls: Vec<SportsBridgeCall>,
    requests: Vec<SportsCapturedRequest>,
    warnings: Vec<String>,
    events: Vec<SportsCapturedEvent>,
    persist: Option<MajorSportsPersistReceipt>,
    reject_request: Option<sports_schedule::Key>,
    school: Option<DemandEventRefreshToken>,
}

struct SportsPort {
    trace: Rc<RefCell<SportsTrace>>,
}

impl MajorSportsPort for SportsPort {
    type Error = &'static str;

    /// Use one fixed parse-time instant for every provider fixture.
    fn now_millis(&mut self) -> i64 {
        1_795_564_800_000
    }

    /// Capture the handed request and its opaque receipt without performing I/O.
    fn start_json(
        &mut self,
        request: MajorSportsRequest<'_>,
        receipt: MajorSportsHttpReceipt,
    ) -> Result<(), Self::Error> {
        let mut trace = self.trace.borrow_mut();
        trace.calls.push(SportsBridgeCall::Http(request.key));
        // synchronous ESPN rejection still records its attempted source-order handoff
        if trace.reject_request == Some(request.key) {
            trace.reject_request = None;
            return Err("fixture start rejected");
        }
        trace.requests.push(SportsCapturedRequest {
            method: request.method,
            key: request.key,
            url: request.url.to_owned(),
            accept: request.accept,
            receipt,
        });
        Ok(())
    }

    /// Retain the exact caught-team warning without using a logger.
    fn warn(&mut self, team: sports_schedule::Team, message: &str) {
        let mut trace = self.trace.borrow_mut();
        trace.calls.push(SportsBridgeCall::Warning(team));
        trace.warnings.push(message.to_owned());
    }

    /// Exercise the real serial writer before retaining its deferred acknowledgement.
    fn start_persist(
        &mut self,
        rows: &[sports_schedule::Row],
        receipt: MajorSportsPersistReceipt,
    ) -> Result<(), Self::Error> {
        use demand_event_persist::{Action, Reply, Title, Writer};

        let events: Vec<_> = rows.iter().map(sports_schedule::Row::event).collect();
        let mut writer = Writer::new(&events);
        let mut captured = Vec::new();
        // acknowledge each serial intent only after observing its exact action
        loop {
            match writer.action() {
                Action::Select { .. } => writer
                    .reply::<&'static str>(Reply::Selected(None))
                    .expect("fixture lookup must admit an insert"),
                Action::Insert(event) => {
                    // keep the title kind visible at the writer boundary
                    let title = match event.title {
                        Title::Text(value) | Title::Number(value) => value.to_owned(),
                        Title::Bool(value) => value.to_string(),
                        Title::Array | Title::Object => {
                            panic!("sports fixture must not stage a composite title")
                        }
                    };
                    captured.push(SportsCapturedEvent {
                        source: event.source.to_owned(),
                        source_id: event.source_id.to_owned(),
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
        trace.calls.push(SportsBridgeCall::Persist);
        trace.events = captured;
        trace.persist = Some(receipt);
        Ok(())
    }

    /// Preserve the inert runtime error's exact source text.
    fn render_error(&self, error: &Self::Error) -> String {
        (*error).to_owned()
    }
}

struct SportsRemainingEffects {
    trace: Rc<RefCell<SportsTrace>>,
}

impl DemandEventRefreshEffects for SportsRemainingEffects {
    /// Reject accidental delegation of the branch owned by the bridge.
    fn start_major_sports(&mut self, _token: DemandEventRefreshToken) {
        panic!("sports bridge must intercept the major-sports branch")
    }

    /// Capture the unchanged school branch after the initial MLB handoff.
    fn start_school_breaks(&mut self, token: DemandEventRefreshToken) {
        let mut trace = self.trace.borrow_mut();
        trace.calls.push(SportsBridgeCall::School);
        trace.school = Some(token);
    }
}

type SportsBridge = MajorSportsRefresh<'static, SportsPort, SportsDocuments, SportsPacific>;

/// Construct the held bridge with explicit provider and allocation ceilings.
fn sports_bridge(trace: Rc<RefCell<SportsTrace>>, two_years: bool) -> SportsBridge {
    let window = sports_schedule::Window {
        from_date: "2026-05-30",
        to_date: "2027-06-30",
        from_year: 2026,
        to_year: if two_years { 2027 } else { 2026 },
        from_ms: 1_780_099_200_000,
        to_ms: 1_814_313_600_000,
    };
    MajorSportsRefresh::new(
        window,
        SportsPort { trace },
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
    )
}

/// Acquire and select one real manual demand-event actor.
fn sports_actor(
    ownership: &SchedulerOwnership,
    inputs: &mut AcquisitionInputs,
    database: &mut LeaseDatabase,
) -> AdmittedDemandEventRefresh {
    let run = acquire_manual_run(
        AdminOperationName::DemandEventsRefresh,
        ownership,
        inputs,
        database,
    );
    let AdmittedDemandEventManualSelection::Accepted(actor) =
        AdmittedDemandEventRefresh::select_manual(run)
    else {
        panic!("manual demand actor must select the sports bridge")
    };
    actor
}

/// Start the sports bridge from the real outer source-order callback.
fn start_sports(
    actor: &mut AdmittedDemandEventRefresh,
    ownership: &SchedulerOwnership,
    bridge: &mut SportsBridge,
    trace: Rc<RefCell<SportsTrace>>,
) {
    let mut state = DemandEventRefreshState::new();
    let mut remaining = SportsRemainingEffects { trace };
    let mut effects = MajorSportsDemandEventEffects::new(bridge, &mut remaining);
    assert_eq!(
        actor.start(ownership, &mut state, &mut effects),
        AdmittedDemandEventStart::Started
    );
}

/// Return one captured request by stable insertion index.
fn sports_request(trace: &Rc<RefCell<SportsTrace>>, index: usize) -> SportsCapturedRequest {
    let trace = trace.borrow();
    let request = &trace.requests[index];
    SportsCapturedRequest {
        method: request.method,
        key: request.key,
        url: request.url.clone(),
        accept: request.accept,
        receipt: request.receipt.clone(),
    }
}

/// Deliver one successful fixture body through the actual byte and shape projection.
fn sports_deliver(
    bridge: &mut SportsBridge,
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
        .expect("matching provider receipt must be accepted")
}

/// Drive one one-year provider sequence through the writer handoff.
fn sports_drive_to_persist(
    bridge: &mut SportsBridge,
    actor: &mut AdmittedDemandEventRefresh,
    ownership: &SchedulerOwnership,
    trace: &Rc<RefCell<SportsTrace>>,
) {
    assert_eq!(
        sports_deliver(
            bridge,
            actor,
            ownership,
            sports_request(trace, 0),
            b"mlb-fixture",
        ),
        MajorSportsStep::Pending
    );
    // settle the four first-year team lanes after all were synchronously submitted
    for index in 1..5 {
        let body = if index == 1 {
            b"espn-fixture".as_slice()
        } else {
            b"espn-empty".as_slice()
        };
        assert_eq!(
            sports_deliver(bridge, actor, ownership, sports_request(trace, index), body,),
            MajorSportsStep::Pending
        );
    }
    assert!(trace.borrow().persist.is_some());
}

/// Run both provider families and the real serial writer under the original actor.
#[test]
fn major_sports_success_preserves_source_order_year_lanes_and_serial_writer() {
    use sports_schedule::{Key, Team};

    let ownership = active_scheduler(151);
    let mut inputs = lifecycle_inputs(151_000, 0x97);
    let mut database = LeaseDatabase::default();
    let mut actor = sports_actor(&ownership, &mut inputs, &mut database);
    let trace = Rc::new(RefCell::new(SportsTrace::default()));
    let mut bridge = sports_bridge(Rc::clone(&trace), true);
    start_sports(&mut actor, &ownership, &mut bridge, Rc::clone(&trace));
    assert_eq!(
        trace.borrow().calls,
        [SportsBridgeCall::Http(Key::Mlb), SportsBridgeCall::School]
    );
    let mlb = sports_request(&trace, 0);
    assert_eq!(mlb.method, MAJOR_SPORTS_METHOD);
    assert_eq!(mlb.accept, "application/json");
    assert_eq!(
        mlb.url,
        "https://statsapi.mlb.com/api/v1/schedule?endDate=2027-06-30&sportId=1&startDate=2026-05-30&teamId=136"
    );
    assert_eq!(
        sports_deliver(&mut bridge, &mut actor, &ownership, mlb, b"mlb-fixture"),
        MajorSportsStep::Pending
    );
    let ordered_teams = [Team::Nfl, Team::Nhl, Team::Mls, Team::Wnba];
    let first_year: Vec<_> = (1..5)
        .map(|index| sports_request(&trace, index).key)
        .collect();
    assert_eq!(
        first_year,
        ordered_teams.map(|team| Key::Espn { team, year: 2026 })
    );
    // each lane admits its second year only after its own first response
    for (offset, team) in ordered_teams.into_iter().enumerate() {
        let index = offset + 1;
        let body = if index == 1 {
            b"espn-fixture".as_slice()
        } else {
            b"espn-empty".as_slice()
        };
        assert_eq!(
            sports_deliver(
                &mut bridge,
                &mut actor,
                &ownership,
                sports_request(&trace, index),
                body,
            ),
            MajorSportsStep::Pending
        );
        assert_eq!(
            sports_request(&trace, index + 4).key,
            Key::Espn { team, year: 2027 }
        );
    }
    for index in 5..9 {
        assert_eq!(
            sports_deliver(
                &mut bridge,
                &mut actor,
                &ownership,
                sports_request(&trace, index),
                b"espn-empty",
            ),
            MajorSportsStep::Pending
        );
    }
    {
        let trace = trace.borrow();
        assert_eq!(trace.warnings.len(), 1);
        assert!(trace.warnings[0].starts_with("Skipped Seattle Seahawks schedule:"));
        assert_eq!(
            trace.events,
            [
                SportsCapturedEvent {
                    source: "mlb-stats-api".to_owned(),
                    source_id: "mlb-47".to_owned(),
                    title: "Portland Pioneers at Seattle Mariners".to_owned(),
                },
                SportsCapturedEvent {
                    source: "espn-site-api".to_owned(),
                    source_id: "nfl-home-9".to_owned(),
                    title: "Fixture home game".to_owned(),
                },
            ]
        );
    }
    let persist = trace
        .borrow()
        .persist
        .as_ref()
        .expect("ordered writer handoff must be pending")
        .clone();
    assert_eq!(
        bridge
            .deliver_persist(&mut actor, &ownership, persist, Ok(()))
            .unwrap(),
        MajorSportsStep::CallbackReady
    );
    let callback = bridge
        .take_callback()
        .expect("sports result must settle once");
    assert!(matches!(
        &callback,
        AdmittedDemandEventCallback::MajorSports {
            outcome: Ok(crate::demand_event_refresh::MajorSportsRefreshResult {
                events_written: 2,
            }),
            ..
        }
    ));
    assert!(matches!(
        actor.observe_callback(&ownership, callback),
        AdmittedDemandEventObservation::Observed(DemandEventRefreshProgress::Pending)
    ));
    let school = trace.borrow().school.expect("school branch token");
    assert!(matches!(
        actor.observe_callback(
            &ownership,
            AdmittedDemandEventCallback::SchoolBreaks {
                token: school,
                outcome: Ok::<_, MajorSportsError<&'static str>>(SchoolBreakRefreshResult {
                    events_written: 1,
                    official_events: 1,
                }),
            },
        ),
        AdmittedDemandEventObservation::Observed(DemandEventRefreshProgress::Completed(_))
    ));
    assert_eq!(actor.terminal_outcome(), Some(LeaseOutcome::Succeeded));
}

/// Reject MLB status before body read and consume the exact receipt only once.
#[test]
fn major_sports_http_status_precedes_body_and_replay_cannot_resettle() {
    use std::cell::Cell;

    let ownership = active_scheduler(152);
    let mut inputs = lifecycle_inputs(152_000, 0x98);
    let mut database = LeaseDatabase::default();
    let mut actor = sports_actor(&ownership, &mut inputs, &mut database);
    let trace = Rc::new(RefCell::new(SportsTrace::default()));
    let mut bridge = sports_bridge(Rc::clone(&trace), false);
    start_sports(&mut actor, &ownership, &mut bridge, Rc::clone(&trace));
    let receipt = sports_request(&trace, 0).receipt;
    let replay = receipt.clone();
    let reads = Cell::new(0);
    assert_eq!(
        bridge
            .deliver_http(
                &mut actor,
                &ownership,
                receipt,
                Ok(sports_provider_wire::HttpResponse {
                    status: 503,
                    read: |_| -> Result<&'static [u8], sports_provider_wire::BodyError> {
                        reads.set(reads.get() + 1);
                        panic!("non-success status must not read its body")
                    },
                }),
            )
            .unwrap(),
        MajorSportsStep::CallbackReady
    );
    assert_eq!(reads.get(), 0);
    assert_eq!(
        bridge.deliver_http(
            &mut actor,
            &ownership,
            replay,
            Err::<
                sports_provider_wire::HttpResponse<
                    fn(usize) -> Result<&'static [u8], sports_provider_wire::BodyError>,
                >,
                _,
            >("replay".to_owned()),
        ),
        Err(MajorSportsDeliveryError::MissingReceipt)
    );
    let callback = bridge
        .take_callback()
        .expect("HTTP failure must settle sports");
    assert!(matches!(
        callback,
        AdmittedDemandEventCallback::MajorSports {
            outcome: Err(MajorSportsError::Coordinator {
                phase: sports_schedule::Phase::Mlb,
                ref cause,
            }),
            ..
        } if cause.contains("Sports schedule request failed 503")
    ));

    // one synchronous ESPN start failure drains every sibling request before its warning
    {
        use sports_schedule::{Key, Team};

        let ownership = active_scheduler(156);
        let mut inputs = lifecycle_inputs(156_000, 0x9d);
        let mut database = LeaseDatabase::default();
        let mut actor = sports_actor(&ownership, &mut inputs, &mut database);
        let trace = Rc::new(RefCell::new(SportsTrace::default()));
        let mut bridge = sports_bridge(Rc::clone(&trace), true);
        start_sports(&mut actor, &ownership, &mut bridge, Rc::clone(&trace));
        trace.borrow_mut().reject_request = Some(Key::Espn {
            team: Team::Nfl,
            year: 2026,
        });
        assert_eq!(
            sports_deliver(
                &mut bridge,
                &mut actor,
                &ownership,
                sports_request(&trace, 0),
                b"mlb-fixture",
            ),
            MajorSportsStep::Pending
        );
        let trace = trace.borrow();
        assert_eq!(
            &trace.calls[2..8],
            &[
                SportsBridgeCall::Http(Key::Espn {
                    team: Team::Nfl,
                    year: 2026,
                }),
                SportsBridgeCall::Http(Key::Espn {
                    team: Team::Nhl,
                    year: 2026,
                }),
                SportsBridgeCall::Http(Key::Espn {
                    team: Team::Mls,
                    year: 2026,
                }),
                SportsBridgeCall::Http(Key::Espn {
                    team: Team::Wnba,
                    year: 2026,
                }),
                SportsBridgeCall::Warning(Team::Nfl),
                SportsBridgeCall::Http(Key::Espn {
                    team: Team::Nfl,
                    year: 2027,
                }),
            ]
        );
        assert_eq!(trace.requests.len(), 5);
        assert_eq!(trace.warnings.len(), 1);
        drop(trace);
        assert!(bridge.take_callback().is_none());
    }

    // one fatal local wire result seals the bridge before another handed response is read
    {
        let ownership = active_scheduler(157);
        let mut inputs = lifecycle_inputs(157_000, 0x9e);
        let mut database = LeaseDatabase::default();
        let mut actor = sports_actor(&ownership, &mut inputs, &mut database);
        let trace = Rc::new(RefCell::new(SportsTrace::default()));
        let mut bridge = sports_bridge(Rc::clone(&trace), false);
        start_sports(&mut actor, &ownership, &mut bridge, Rc::clone(&trace));
        assert_eq!(
            sports_deliver(
                &mut bridge,
                &mut actor,
                &ownership,
                sports_request(&trace, 0),
                b"mlb-fixture",
            ),
            MajorSportsStep::Pending
        );
        let fatal = sports_request(&trace, 1);
        let outstanding = sports_request(&trace, 2).receipt;
        let replay = outstanding.clone();
        let oversized = [b'x'; 65];
        assert_eq!(
            bridge
                .deliver_http(
                    &mut actor,
                    &ownership,
                    fatal.receipt,
                    Ok(sports_provider_wire::HttpResponse {
                        status: 200,
                        read: |_| Ok::<_, sports_provider_wire::BodyError>(&oversized),
                    }),
                )
                .unwrap(),
            MajorSportsStep::CallbackReady
        );
        assert!(matches!(
            bridge.take_callback(),
            Some(AdmittedDemandEventCallback::MajorSports {
                outcome: Err(MajorSportsError::Wire(_)),
                ..
            })
        ));
        let calls = trace.borrow().calls.clone();
        assert_eq!(
            bridge
                .deliver_http(
                    &mut actor,
                    &ownership,
                    outstanding,
                    Ok(sports_provider_wire::HttpResponse {
                        status: 200,
                        read: |_| -> Result<&'static [u8], sports_provider_wire::BodyError> {
                            panic!("sealed sports branch must not read another body")
                        },
                    }),
                )
                .unwrap(),
            MajorSportsStep::ObservedAfterTerminal
        );
        assert_eq!(trace.borrow().calls, calls);
        assert_eq!(
            bridge.deliver_http(
                &mut actor,
                &ownership,
                replay,
                Err::<
                    sports_provider_wire::HttpResponse<
                        fn(usize) -> Result<&'static [u8], sports_provider_wire::BodyError>,
                    >,
                    _,
                >("replay".to_owned()),
            ),
            Err(MajorSportsDeliveryError::MissingReceipt)
        );
        assert!(bridge.take_callback().is_none());
    }
}

/// Retire already-handed work without parsing or dispatch after either terminal fence.
#[test]
fn major_sports_owner_loss_and_school_rejection_only_drain_known_receipts() {
    use std::cell::Cell;

    // confirmed owner loss consumes the handed MLB receipt without reading its body
    {
        let mut ownership = active_scheduler(153);
        let mut inputs = lifecycle_inputs(153_000, 0x99);
        let mut database = LeaseDatabase::default();
        let mut actor = sports_actor(&ownership, &mut inputs, &mut database);
        let trace = Rc::new(RefCell::new(SportsTrace::default()));
        let mut bridge = sports_bridge(Rc::clone(&trace), false);
        start_sports(&mut actor, &ownership, &mut bridge, Rc::clone(&trace));
        let receipt = sports_request(&trace, 0).receipt;
        let replay = receipt.clone();
        ownership.lose_owner(OwnerEpoch::new(153)).unwrap();
        let reads = Cell::new(0);
        assert_eq!(
            bridge
                .deliver_http(
                    &mut actor,
                    &ownership,
                    receipt,
                    Ok(sports_provider_wire::HttpResponse {
                        status: 200,
                        read: |_| -> Result<&'static [u8], sports_provider_wire::BodyError> {
                            reads.set(reads.get() + 1);
                            panic!("lost owner must retire before body read")
                        },
                    }),
                )
                .unwrap(),
            MajorSportsStep::CallbackReady
        );
        assert_eq!(reads.get(), 0);
        assert_eq!(trace.borrow().requests.len(), 1);
        let callback = bridge
            .take_callback()
            .expect("last lost-owner receipt must settle detached sports custody");
        assert!(matches!(
            callback,
            AdmittedDemandEventCallback::MajorSports {
                outcome: Err(MajorSportsError::ControlledStop),
                ..
            }
        ));
        let AdmittedDemandEventTerminalTransition::Ready(mut completed) = actor.into_terminal()
        else {
            panic!("owner loss must expose detached sports custody")
        };
        assert!(completed.has_detached_callbacks());
        assert!(matches!(
            completed.observe_detached_callback(callback),
            CompletedDemandEventObservation::Observed(DemandEventRefreshProgress::Rejected(
                ref failure
            )) if failure.branch == DemandEventRefreshBranch::MajorSports
                && failure.remaining_branches == 1
        ));
        assert!(completed.has_detached_callbacks());
        assert_eq!(
            bridge.retire_terminal_http(&completed, replay),
            Err(MajorSportsDeliveryError::MissingReceipt)
        );
        let school = trace
            .borrow()
            .school
            .expect("lost actor retains its school receipt");
        assert!(matches!(
            completed.observe_detached_callback(AdmittedDemandEventCallback::SchoolBreaks {
                token: school,
                outcome: Ok::<_, MajorSportsError<&'static str>>(SchoolBreakRefreshResult {
                    events_written: 0,
                    official_events: 0,
                }),
            }),
            CompletedDemandEventObservation::Observed(
                DemandEventRefreshProgress::DetachedSettled {
                    branch: DemandEventRefreshBranch::SchoolBreaks,
                    outcome: DetachedDemandEventOutcome::Completed,
                    remaining_branches: 0,
                }
            )
        ));
        assert!(!completed.has_detached_callbacks());
        assert!(matches!(
            completed.into_parts(),
            CompletedDemandEventPartsTransition::Ready {
                outcome: LeaseOutcome::Failed,
                ..
            }
        ));
    }

    // a school rejection terminalizes the outer actor before its handed MLB response
    {
        let ownership = active_scheduler(154);
        let mut inputs = lifecycle_inputs(154_000, 0x9a);
        let mut database = LeaseDatabase::default();
        let mut actor = sports_actor(&ownership, &mut inputs, &mut database);
        let trace = Rc::new(RefCell::new(SportsTrace::default()));
        let mut bridge = sports_bridge(Rc::clone(&trace), false);
        start_sports(&mut actor, &ownership, &mut bridge, Rc::clone(&trace));
        let receipt = sports_request(&trace, 0).receipt;
        let replay = receipt.clone();
        let school = trace.borrow().school.expect("school branch token");
        assert!(matches!(
            actor.observe_callback(
                &ownership,
                AdmittedDemandEventCallback::SchoolBreaks {
                    token: school,
                    outcome: Err::<SchoolBreakRefreshResult, _>(
                        MajorSportsError::<&'static str>::Limit
                    ),
                },
            ),
            AdmittedDemandEventObservation::Observed(DemandEventRefreshProgress::Rejected(_))
        ));
        let AdmittedDemandEventTerminalTransition::Ready(mut completed) = actor.into_terminal()
        else {
            panic!("school rejection must expose terminal drain custody")
        };
        assert!(completed.has_detached_callbacks());
        assert_eq!(
            bridge.retire_terminal_http(&completed, receipt).unwrap(),
            MajorSportsStep::CallbackReady
        );
        let callback = bridge
            .take_callback()
            .expect("last terminal receipt must settle detached sports custody");
        assert!(matches!(
            &callback,
            AdmittedDemandEventCallback::MajorSports {
                outcome: Err(MajorSportsError::ControlledStop),
                ..
            }
        ));
        assert!(matches!(
            completed.observe_detached_callback(callback),
            CompletedDemandEventObservation::Observed(
                DemandEventRefreshProgress::DetachedSettled {
                    branch: DemandEventRefreshBranch::MajorSports,
                    outcome: DetachedDemandEventOutcome::Failed,
                    remaining_branches: 0,
                }
            )
        ));
        assert!(!completed.has_detached_callbacks());
        assert_eq!(
            bridge.retire_terminal_http(&completed, replay),
            Err(MajorSportsDeliveryError::MissingReceipt)
        );
        assert_eq!(trace.borrow().requests.len(), 1);
        assert!(bridge.take_callback().is_none());
        assert!(matches!(
            completed.into_parts(),
            CompletedDemandEventPartsTransition::Ready {
                outcome: LeaseOutcome::Failed,
                ..
            }
        ));
    }
}

/// Fence writer acknowledgements and preserve their typed failure through the outer branch.
#[test]
fn major_sports_persist_receipt_is_actor_bound_typed_and_one_shot() {
    let ownership = active_scheduler(155);
    let mut inputs = lifecycle_inputs(155_000, 0x9b);
    let mut database = LeaseDatabase::default();
    let mut actor = sports_actor(&ownership, &mut inputs, &mut database);
    let trace = Rc::new(RefCell::new(SportsTrace::default()));
    let mut bridge = sports_bridge(Rc::clone(&trace), false);
    start_sports(&mut actor, &ownership, &mut bridge, Rc::clone(&trace));
    sports_drive_to_persist(&mut bridge, &mut actor, &ownership, &trace);
    let receipt = trace
        .borrow()
        .persist
        .as_ref()
        .expect("serial writer handoff must retain its receipt")
        .clone();
    let replay = receipt.clone();

    let foreign_trace = Rc::new(RefCell::new(SportsTrace::default()));
    let mut foreign = sports_bridge(foreign_trace, false);
    assert_eq!(
        foreign.deliver_persist(&mut actor, &ownership, receipt.clone(), Ok(())),
        Err(MajorSportsDeliveryError::ForeignReceipt)
    );

    let mut other_inputs = lifecycle_inputs(155_100, 0x9c);
    let mut other_database = LeaseDatabase::default();
    let mut other_actor = sports_actor(&ownership, &mut other_inputs, &mut other_database);
    assert_eq!(
        bridge.deliver_persist(&mut other_actor, &ownership, receipt.clone(), Ok(())),
        Err(MajorSportsDeliveryError::WrongActor)
    );
    assert_eq!(
        bridge
            .deliver_persist(&mut actor, &ownership, receipt, Err("23505"))
            .unwrap(),
        MajorSportsStep::CallbackReady
    );
    assert_eq!(
        bridge.deliver_persist(&mut actor, &ownership, replay, Ok(())),
        Err(MajorSportsDeliveryError::MissingReceipt)
    );
    let callback = bridge
        .take_callback()
        .expect("writer error must reject the sports branch");
    assert!(matches!(
        callback,
        AdmittedDemandEventCallback::MajorSports {
            outcome: Err(MajorSportsError::PersistResult("23505")),
            ..
        }
    ));
    assert!(bridge.take_callback().is_none());
}
