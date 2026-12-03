use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque},
    future::{Future, Ready, ready},
    pin::Pin,
    rc::Rc,
    task::{Context, Poll, Waker},
};

use js_json_text::{Json, Kind};

use super::*;
use crate::wsf_job_json_provider::{WsfJobJsonDocument, WsfJobJsonParser, WsfJobJsonProvider};
use crate::wsf_json_provider::{WsfJsonHeaderFailure, WsfJsonRequest};
use crate::wsf_json_shape::{WsfJsonActual, WsfJsonExpected};

#[derive(Clone, Copy)]
struct Node(usize);

enum Value {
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
    /// Store one decoded fixture value and return its stable node.
    fn push(&mut self, value: Value) -> Node {
        let node = Node(self.values.len());
        self.values.push(value);
        node
    }
}

impl Json for Fixture {
    type Node = Node;

    /// Return the exact scripted JSON kind.
    fn kind(&self, node: Self::Node) -> Kind<'_> {
        match &self.values[node.0] {
            Value::Bool(value) => Kind::Bool(*value),
            Value::Number(value) => Kind::Number(*value),
            Value::String(value) => Kind::String(value),
            Value::Array(_) => Kind::Array,
            Value::Object(_) => Kind::Object,
        }
    }

    /// Read one own scripted object field.
    fn field(&self, node: Self::Node, name: &str) -> Option<Self::Node> {
        match &self.values[node.0] {
            Value::Object(fields) => fields.get(name).copied(),
            Value::String(_) | Value::Array(_) | Value::Bool(_) | Value::Number(_) => None,
        }
    }

    /// Return a dense scripted array length.
    fn array_len(&self, node: Self::Node) -> Option<usize> {
        match &self.values[node.0] {
            Value::Array(values) => Some(values.len()),
            Value::String(_) | Value::Object(_) | Value::Bool(_) | Value::Number(_) => None,
        }
    }

    /// Read one dense scripted array element.
    fn array_item(&self, node: Self::Node, index: usize) -> Option<Self::Node> {
        match &self.values[node.0] {
            Value::Array(values) => values.get(index).copied(),
            Value::String(_) | Value::Object(_) | Value::Bool(_) | Value::Number(_) => None,
        }
    }
}

struct Parser {
    documents: VecDeque<Result<(Fixture, Node), &'static str>>,
}

impl WsfJobJsonParser for Parser {
    type Error = &'static str;
    type Node = Node;
    type View<'body> = Fixture;

    /// Return one syntax result without reading response bytes.
    fn decode<'body>(
        &mut self,
        _bytes: &'body [u8],
    ) -> Result<WsfJobJsonDocument<Self::View<'body>>, Self::Error> {
        let (json, root) = self
            .documents
            .pop_front()
            .expect("one parser result per response")?;
        Ok(WsfJobJsonDocument::new(json, root))
    }
}

enum Script {
    Response { status: u16, body: Vec<u8> },
    Timeout,
    Refuse(&'static str),
}

struct RequestFuture {
    gate: Rc<Cell<bool>>,
    delivery: Option<
        WsfTerminalRefreshHeaderDelivery<
            &'static str,
            Ready<WsfTerminalRefreshBodyDelivery<&'static str>>,
        >,
    >,
}

impl Future for RequestFuture {
    type Output = WsfTerminalRefreshHeaderDelivery<
        &'static str,
        Ready<WsfTerminalRefreshBodyDelivery<&'static str>>,
    >;

    /// Retain request receipt custody until the explicit fixture gate opens.
    fn poll(mut self: Pin<&mut Self>, _context: &mut Context<'_>) -> Poll<Self::Output> {
        // a closed gate proves later endpoint work cannot overtake this request
        if !self.gate.get() {
            return Poll::Pending;
        }
        Poll::Ready(self.delivery.take().expect("one terminal delivery"))
    }
}

type Trace = Rc<RefCell<Vec<String>>>;

struct Transport {
    scripts: VecDeque<Script>,
    gates: VecDeque<Rc<Cell<bool>>>,
    trace: Trace,
}

impl WsfJobJsonAsyncTransport for Transport {
    type Error = &'static str;
    type BodyFuture = Ready<WsfTerminalRefreshBodyDelivery<Self::Error>>;
    type RequestFuture = RequestFuture;

    /// Capture exact endpoint, method, media type, timeout, and physical URL.
    fn start_wsf_job_json_request(
        &mut self,
        request: WsfJsonRequest,
    ) -> Result<Self::RequestFuture, Self::Error> {
        let endpoint = if request.url().contains("/cacheflushdate") {
            WsfTerminalRefreshProviderEndpoint::CacheFlush
        } else {
            assert!(request.url().contains("/terminalverbose"));
            WsfTerminalRefreshProviderEndpoint::VerboseTerminals
        };
        self.trace.borrow_mut().push(format!(
            "request:{endpoint:?}:{}:{}:{}:{}",
            request.method(),
            request.accept(),
            request.timeout().delay_ms(),
            request.url()
        ));
        let script = self.scripts.pop_front().expect("one request script");
        // definite local refusal never allocates physical future custody
        if let Script::Refuse(source) = script {
            return Err(source);
        }
        let delivery = match script {
            Script::Response { status, body } => WsfTerminalRefreshHeaderDelivery::Response {
                status,
                body: ready(WsfTerminalRefreshBodyDelivery::Bytes(body)),
            },
            Script::Timeout => WsfTerminalRefreshHeaderDelivery::Timeout,
            Script::Refuse(_) => unreachable!("refusal returned before future construction"),
        };
        Ok(RequestFuture {
            gate: self
                .gates
                .pop_front()
                .unwrap_or_else(|| Rc::new(Cell::new(true))),
            delivery: Some(delivery),
        })
    }
}

struct Persistence {
    trace: Trace,
    results: VecDeque<Result<(), &'static str>>,
}

impl WsfTerminalRefreshBulletinPersistence<String> for Persistence {
    type Error = &'static str;

    /// Record the exact mutable bulletin delegated by the provider bridge.
    fn persist_active<'a>(
        &'a mut self,
        bulletin: &'a mut String,
        seen_at_seconds: i64,
    ) -> impl Future<Output = Result<(), Self::Error>> + 'a {
        self.trace
            .borrow_mut()
            .push(format!("persist:{bulletin}:{seen_at_seconds}"));
        ready(self.results.pop_front().unwrap_or(Ok(())))
    }

    /// Record exact inactive membership and terminal identity.
    fn mark_inactive<'a>(
        &'a mut self,
        terminal_id: &'a str,
        active_ids: &'a [String],
        seen_at_seconds: i64,
    ) -> impl Future<Output = Result<(), Self::Error>> + 'a {
        self.trace.borrow_mut().push(format!(
            "inactive:{terminal_id}:{}:{seen_at_seconds}",
            active_ids.join(",")
        ));
        ready(self.results.pop_front().unwrap_or(Ok(())))
    }
}

/// Drive a ready or self-waking fixture future without selecting an async runtime.
fn block_on_ready<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    // fixture futures either settle or make deterministic progress on every poll
    loop {
        if let Poll::Ready(output) = future.as_mut().poll(&mut context) {
            return output;
        }
    }
}

/// Construct one decoded scalar cache-flush timestamp.
fn cache_flush_document(value: &str) -> (Fixture, Node) {
    let mut json = Fixture::default();
    let root = json.push(Value::String(value.to_owned()));
    (json, root)
}

/// Construct one decoded empty verbose-terminal list.
fn verbose_document() -> (Fixture, Node) {
    let mut json = Fixture::default();
    let root = json.push(Value::Array(Vec::new()));
    (json, root)
}

/// Construct one provider bridge around caller-selected scripts and decoded documents.
fn fixture(
    scripts: impl IntoIterator<Item = Script>,
    documents: impl IntoIterator<Item = Result<(Fixture, Node), &'static str>>,
) -> (WsfJobJsonProvider, Transport, Parser, Persistence, Trace) {
    let trace = Trace::default();
    (
        WsfJobJsonProvider::new(),
        Transport {
            scripts: scripts.into_iter().collect(),
            gates: VecDeque::new(),
            trace: trace.clone(),
        },
        Parser {
            documents: documents.into_iter().collect(),
        },
        Persistence {
            trace: trace.clone(),
            results: VecDeque::new(),
        },
        trace,
    )
}

/// Prove exact endpoint order, physical request policy, value projection, and SQL delegation.
#[test]
fn terminal_endpoints_and_persistence_delegate_without_duplicate_state() {
    let (mut provider, mut transport, mut parser, mut persistence, trace) = fixture(
        [
            Script::Response {
                status: 200,
                body: b"cache".to_vec(),
            },
            Script::Response {
                status: 200,
                body: b"terminals".to_vec(),
            },
        ],
        [
            Ok(cache_flush_document("/Date(100000-0700)/")),
            Ok(verbose_document()),
        ],
    );
    // scope all borrowed owners before inspecting common provider receipt state
    {
        let client = WsfJobJsonAsyncClient::new(&mut provider, &mut transport, &mut parser);
        let mut bridge = WsfTerminalRefreshProvider::new(
            &client,
            &mut persistence,
            "fixture key",
            WsfJsonTimeout::from_number(2_500.0),
        );

        let flush = block_on_ready(bridge.fetch_cache_flush_completion()).expect("cache flush");
        assert!(matches!(
            flush.outcome(),
            WsfTerminalRefreshProviderOutcome::Value(100.0)
        ));
        let terminals =
            block_on_ready(bridge.fetch_verbose_terminals_completion()).expect("terminals");
        assert!(matches!(
            terminals.outcome(),
            WsfTerminalRefreshProviderOutcome::Value(Some(values)) if values.is_empty()
        ));
        let mut bulletin = "bulletin-a".to_owned();
        block_on_ready(
            WsfTerminalRefreshAsyncEffects::<String>::persist_active_bulletin(
                &mut bridge,
                &mut bulletin,
                1234,
            ),
        )
        .expect("active persistence");
        block_on_ready(
            WsfTerminalRefreshAsyncEffects::<String>::mark_inactive_bulletins(
                &mut bridge,
                "5",
                &["a".to_owned(), "b".to_owned()],
                1234,
            ),
        )
        .expect("inactive persistence");
        assert!(!bridge.status().offline());
    }

    assert_eq!(provider.pending_requests(), 0);
    assert_eq!(
        trace.borrow().as_slice(),
        [
            "request:CacheFlush:GET:application/json:2500:https://www.wsdot.wa.gov/ferries/api/terminals/rest/cacheflushdate",
            "request:VerboseTerminals:GET:application/json:2500:https://www.wsdot.wa.gov/ferries/api/terminals/rest/terminalverbose?apiaccesscode=fixture%20key",
            "persist:bulletin-a:1234",
            "inactive:5:a,b:1234",
        ]
    );
}

/// Preserve timeout and definite local refusal as typed source fallbacks without retry.
#[test]
fn unavailable_completions_keep_phase_evidence_and_exact_fallbacks() {
    let (mut provider, mut transport, mut parser, mut persistence, trace) =
        fixture([Script::Timeout, Script::Refuse("refused")], []);
    // scope all borrowed owners before inspecting common provider receipt state
    {
        let client = WsfJobJsonAsyncClient::new(&mut provider, &mut transport, &mut parser);
        let bridge = WsfTerminalRefreshProvider::new(
            &client,
            &mut persistence,
            "key",
            WsfJsonTimeout::from_number(10_000.0),
        );

        let flush =
            block_on_ready(bridge.fetch_cache_flush_completion()).expect("timeout fallback");
        assert!(flush.status().offline());
        assert!(matches!(
            flush.outcome(),
            WsfTerminalRefreshProviderOutcome::Unavailable {
                fallback: 0.0,
                failure: WsfTerminalRefreshSourceFailure::Header(WsfJsonHeaderFailure::Timeout),
            }
        ));
        let terminals =
            block_on_ready(bridge.fetch_verbose_terminals_completion()).expect("refusal fallback");
        assert!(matches!(
            terminals.outcome(),
            WsfTerminalRefreshProviderOutcome::Unavailable {
                fallback: None,
                failure: WsfTerminalRefreshSourceFailure::Start(_),
            }
        ));
    }
    assert_eq!(trace.borrow().len(), 2);
    assert_eq!(provider.pending_requests(), 0);
}

/// Keep syntax unavailability distinct from an online decoded-shape rejection.
#[test]
fn syntax_failure_falls_back_but_shape_failure_is_not_offline() {
    let mut object = Fixture::default();
    let object_root = object.push(Value::Object(HashMap::new()));
    let (mut provider, mut transport, mut parser, mut persistence, _) = fixture(
        [
            Script::Response {
                status: 200,
                body: b"not-json".to_vec(),
            },
            Script::Response {
                status: 200,
                body: b"{}".to_vec(),
            },
        ],
        [Err("syntax"), Ok((object, object_root))],
    );
    let client = WsfJobJsonAsyncClient::new(&mut provider, &mut transport, &mut parser);
    let bridge = WsfTerminalRefreshProvider::new(
        &client,
        &mut persistence,
        "key",
        WsfJsonTimeout::from_number(10_000.0),
    );

    let syntax = block_on_ready(bridge.fetch_cache_flush_completion()).expect("syntax fallback");
    assert!(matches!(
        syntax.outcome(),
        WsfTerminalRefreshProviderOutcome::Unavailable {
            fallback: 0.0,
            failure: WsfTerminalRefreshSourceFailure::Body(WsfTerminalRefreshBodyFailure::Decode(
                "syntax"
            )),
        }
    ));
    let shape = block_on_ready(bridge.fetch_verbose_terminals_completion()).expect("shape result");
    assert!(!shape.status().offline());
    assert!(matches!(
        shape.outcome(),
        WsfTerminalRefreshProviderOutcome::InvalidShape(WsfJsonShapeError {
            path,
            expected: WsfJsonExpected::Array,
            actual: WsfJsonActual::Object,
        }) if path == "$"
    ));
}

/// Apply source fallback values but reject decoded shape through the actor provider boundary.
#[test]
fn actor_effects_apply_fallback_and_preserve_shape_error() {
    let mut object = Fixture::default();
    let object_root = object.push(Value::Object(HashMap::new()));
    let (mut provider, mut transport, mut parser, mut persistence, _) = fixture(
        [
            Script::Timeout,
            Script::Response {
                status: 200,
                body: b"{}".to_vec(),
            },
        ],
        [Ok((object, object_root))],
    );
    let client = WsfJobJsonAsyncClient::new(&mut provider, &mut transport, &mut parser);
    let mut bridge = WsfTerminalRefreshProvider::new(
        &client,
        &mut persistence,
        "key",
        WsfJsonTimeout::from_number(10_000.0),
    );

    assert_eq!(
        block_on_ready(WsfTerminalRefreshAsyncEffects::<String>::fetch_cache_flush(
            &mut bridge
        ))
        .expect("source-compatible fallback"),
        0.0
    );
    let error = block_on_ready(
        WsfTerminalRefreshAsyncEffects::<String>::fetch_verbose_terminals(&mut bridge),
    )
    .expect_err("decoded shape must reject");
    assert!(matches!(
        error,
        WsfTerminalRefreshProviderError::InvalidShape {
            endpoint: WsfTerminalRefreshProviderEndpoint::VerboseTerminals,
            status,
            source: WsfJsonShapeError {
                expected: WsfJsonExpected::Array,
                actual: WsfJsonActual::Object,
                ..
            },
        } if !status.offline()
    ));
    let evidence = bridge.take_unavailable();
    assert!(matches!(
        evidence.flush,
        Some(WsfTerminalRefreshSourceFailure::Header(
            WsfJsonHeaderFailure::Timeout
        ))
    ));
    assert!(evidence.verbose.is_none());
}

/// Retain an accepted receipt while pending and settle it exactly once after release.
#[test]
fn pending_physical_request_reaches_one_terminal_receipt() {
    let gate = Rc::new(Cell::new(false));
    let (mut provider, mut transport, mut parser, mut persistence, trace) = fixture(
        [Script::Response {
            status: 200,
            body: b"cache".to_vec(),
        }],
        [Ok(cache_flush_document("/Date(100000-0700)/"))],
    );
    transport.gates.push_back(gate.clone());
    // scope the bridge and future so provider custody returns only after terminal settlement
    {
        let client = WsfJobJsonAsyncClient::new(&mut provider, &mut transport, &mut parser);
        let bridge = WsfTerminalRefreshProvider::new(
            &client,
            &mut persistence,
            "key",
            WsfJsonTimeout::from_number(10_000.0),
        );
        {
            let mut future = std::pin::pin!(bridge.fetch_cache_flush_completion());
            let mut context = Context::from_waker(Waker::noop());
            assert!(future.as_mut().poll(&mut context).is_pending());
            assert_eq!(trace.borrow().len(), 1);
            gate.set(true);
            assert!(matches!(
                future.as_mut().poll(&mut context),
                Poll::Ready(Ok(WsfTerminalRefreshProviderCompletion {
                    outcome: WsfTerminalRefreshProviderOutcome::Value(100.0),
                    ..
                }))
            ));
        }
    }
    assert_eq!(provider.pending_requests(), 0);
    assert_eq!(trace.borrow().len(), 1);
}

/// Preserve delegated persistence rejection without attempting a provider request.
#[test]
fn persistence_rejection_returns_from_the_same_authority() {
    let (mut provider, mut transport, mut parser, mut persistence, trace) = fixture([], []);
    persistence.results.push_back(Err("sql rejected"));
    let client = WsfJobJsonAsyncClient::new(&mut provider, &mut transport, &mut parser);
    let mut bridge = WsfTerminalRefreshProvider::new(
        &client,
        &mut persistence,
        "key",
        WsfJsonTimeout::from_number(10_000.0),
    );
    let mut bulletin = "bulletin-a".to_owned();

    assert_eq!(
        block_on_ready(
            WsfTerminalRefreshAsyncEffects::<String>::persist_active_bulletin(
                &mut bridge,
                &mut bulletin,
                1234,
            )
        ),
        Err("sql rejected")
    );
    assert_eq!(trace.borrow().as_slice(), ["persist:bulletin-a:1234"]);
}

/// Build actual decoded WSF terminal rows for the cross-cache integration test.
fn populated_verbose_document() -> (Fixture, Node) {
    let mut json = Fixture::default();
    let mut terminals = Vec::new();
    // include a retired terminal and two active terminals in source order
    for (id, name) in [
        (19, "Removed"),
        (14, "Provider Mukilteo"),
        (5, "Provider Clinton"),
    ] {
        let mut fields = HashMap::new();
        fields.insert(
            "TerminalID".to_owned(),
            json.push(Value::Number(f64::from(id))),
        );
        fields.insert(
            "TerminalAbbrev".to_owned(),
            json.push(Value::String(format!("T{id}"))),
        );
        fields.insert(
            "TerminalName".to_owned(),
            json.push(Value::String(name.to_owned())),
        );
        // required provider flags are present in every decoded row
        for key in [
            "Elevator",
            "FoodService",
            "OverheadPassengerLoading",
            "Restroom",
            "WaitingRoom",
        ] {
            fields.insert(key.to_owned(), json.push(Value::Bool(false)));
        }
        let mut bulletins = Vec::new();
        // one active bulletin exercises the real SQL and cache actor boundaries
        if id == 14 {
            let bulletin = HashMap::from([
                (
                    "BulletinTitle".to_owned(),
                    json.push(Value::String("Service alert".to_owned())),
                ),
                (
                    "BulletinText".to_owned(),
                    json.push(Value::String("<p>Original body</p>".to_owned())),
                ),
                (
                    "BulletinLastUpdated".to_owned(),
                    json.push(Value::String("/Date(1795550400000-0700)/".to_owned())),
                ),
            ]);
            bulletins.push(json.push(Value::Object(bulletin)));
        }
        fields.insert("Bulletins".to_owned(), json.push(Value::Array(bulletins)));
        fields.insert("WaitTimes".to_owned(), json.push(Value::Array(Vec::new())));
        terminals.push(json.push(Value::Object(fields)));
    }
    let root = json.push(Value::Array(terminals));
    (json, root)
}

/// Reuse the physical endpoint fixture while exercising full nonempty decoded rows.
pub(crate) fn terminal_integration_fixture() -> (
    WsfJobJsonProvider,
    impl WsfJobJsonAsyncTransport<Error = &'static str>,
    impl WsfJobJsonParser<Error = &'static str>,
    Trace,
) {
    let (provider, transport, parser, _, trace) = fixture(
        [
            Script::Response {
                status: 200,
                body: Vec::new(),
            },
            Script::Response {
                status: 200,
                body: Vec::new(),
            },
        ],
        [
            Ok(cache_flush_document("/Date(100000-0700)/")),
            Ok(populated_verbose_document()),
        ],
    );
    (provider, transport, parser, trace)
}
