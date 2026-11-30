//! Exercise the complete fare adapter over endpoint-bound common-provider completions.

#![forbid(unsafe_code)]

use crate::contract::{FareLineItemSelection, FareQuoteRequest, FareTotalType, FareTripRequest};
use crate::wsf_fare_adapter::{
    WsfFareAdapterCatalogResult, WsfFareAdapterEffects, WsfFareAdapterError,
    WsfFareAdapterInvalidSource, WsfFareAdapterQuoteResult, WsfFareAdapterSourceKind,
    WsfFareUnavailableEvidence, WsfFareUnavailableReason, get_wsf_fare_catalog, get_wsf_fare_quote,
};
use crate::wsf_fare_endpoint::{
    WsfFareAdapterSourceValue, WsfFareEndpoint, WsfFareEndpointCompletion, WsfFareEndpointError,
    WsfFareEndpointField, WsfFareEndpointOutcome, WsfFareInvalidSource, WsfFareSourceFallback,
};
use crate::wsf_fare_policy::{
    DEFAULT_WSF_FARE_COLLECTION_POLICY, WsfFarePolicyEntry, WsfFarePolicyError,
};
use crate::wsf_fare_source::WsfFareTotalsUrlError;
use crate::wsf_job_json_provider::{
    WsfJobJsonDocument, WsfJobJsonEndpoint, WsfJobJsonHeaderOutcome, WsfJobJsonLocalStartFailure,
    WsfJobJsonParser, WsfJobJsonProvider, WsfJobJsonReceipt, WsfJobJsonStartOutcome,
    WsfJobJsonTransport, WsfJobJsonTransportRejection,
};
use crate::wsf_json_provider::{WsfJsonBodyDelivery, WsfJsonRequest, WsfJsonTimeout};
use js_json_text::{Json, Kind};
use std::collections::{HashMap, VecDeque};
use std::future::{Future, Ready, ready};
use std::pin::Pin;
use std::task::{Context, Poll, Waker};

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

struct Parser {
    document: Option<(Fixture, Node)>,
}

impl WsfJobJsonParser for Parser {
    type Error = &'static str;
    type Node = Node;
    type View<'body> = Fixture;

    /// Return the one syntax-valid decoded fixture.
    fn decode<'body>(
        &mut self,
        _bytes: &'body [u8],
    ) -> Result<WsfJobJsonDocument<Self::View<'body>>, Self::Error> {
        let (json, root) = self.document.take().expect("fare parser document");
        Ok(WsfJobJsonDocument::new(json, root))
    }
}

#[derive(Debug, PartialEq)]
enum SourceFailure {
    BodyTimeout,
    TransportRefused,
}

#[derive(Debug, PartialEq)]
enum LocalFailure {
    Start(WsfJobJsonLocalStartFailure),
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct RequestRecord {
    accept: String,
    method: String,
    timeout_ms: u32,
    url: String,
}

#[derive(Default)]
struct Transport {
    fail: bool,
    receipt: Option<WsfJobJsonReceipt>,
    requests: Vec<RequestRecord>,
}

impl WsfJobJsonTransport for Transport {
    type Error = &'static str;

    /// Capture one physical fare request without network activity.
    fn start_wsf_job_json(
        &mut self,
        request: WsfJsonRequest,
        receipt: WsfJobJsonReceipt,
    ) -> Result<(), WsfJobJsonTransportRejection<Self::Error>> {
        self.requests.push(RequestRecord {
            accept: request.accept().into(),
            method: request.method().into(),
            timeout_ms: request.timeout().delay_ms(),
            url: request.url().into(),
        });
        // a selected refusal returns the exact endpoint-bound receipt
        if self.fail {
            return Err(WsfJobJsonTransportRejection::new("refused", receipt));
        }
        self.receipt = Some(receipt);
        Ok(())
    }
}

enum StepResult {
    BodyTimeout,
    Document(Fixture, Node),
    LocalRefusal,
}

struct Step {
    endpoint: WsfFareEndpoint,
    result: StepResult,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Event {
    Clock(i64),
    Request(&'static str),
}

struct ProviderEffects {
    clocks: VecDeque<i64>,
    events: Vec<Event>,
    provider: WsfJobJsonProvider,
    steps: VecDeque<Step>,
    transport: Transport,
}

impl ProviderEffects {
    /// Construct one exact endpoint script and clock sequence.
    fn new(steps: Vec<Step>, clocks: Vec<i64>) -> Self {
        Self {
            clocks: clocks.into(),
            events: Vec::new(),
            provider: WsfJobJsonProvider::new(),
            steps: steps.into(),
            transport: Transport::default(),
        }
    }

    /// Return whether all scripted requests and clocks were consumed.
    fn is_complete(&self) -> bool {
        self.steps.is_empty() && self.clocks.is_empty() && self.provider.pending_requests() == 0
    }

    /// Drive one actual common-provider fare completion synchronously.
    fn complete_endpoint(
        &mut self,
        endpoint: WsfFareEndpoint,
    ) -> Result<WsfFareEndpointCompletion<SourceFailure>, LocalFailure> {
        let step = self.steps.pop_front().expect("fare provider step");
        assert_eq!(step.endpoint, endpoint);
        self.events.push(Event::Request(endpoint_name(&endpoint)));
        self.transport.fail = matches!(&step.result, StepResult::LocalRefusal);
        let start = self
            .provider
            .start(
                &mut self.transport,
                WsfJobJsonEndpoint::fare(endpoint),
                "fake key",
                WsfJsonTimeout::from_number(7_654.0),
            )
            .map_err(|failure| {
                let (_, source) = failure.into_parts();
                LocalFailure::Start(source)
            })?;
        match start {
            WsfJobJsonStartOutcome::Unavailable(completion) => map_job_completion(
                completion
                    .into_fare()
                    .map_err(|_| panic!("fare refusal completion"))?,
                |_| SourceFailure::TransportRefused,
            ),
            WsfJobJsonStartOutcome::Started(_) => {
                let receipt = self.transport.receipt.take().expect("fare receipt");
                let WsfJobJsonHeaderOutcome::Body(receipt) = self
                    .provider
                    .deliver_headers(
                        receipt,
                        crate::wsf_json_provider::WsfJsonDelivery::<&'static str>::Response {
                            status: 200,
                        },
                    )
                    .expect("fare headers")
                else {
                    panic!("successful fare headers")
                };
                match step.result {
                    StepResult::BodyTimeout => {
                        let mut parser = Parser { document: None };
                        let completion = self
                            .provider
                            .deliver_body(
                                receipt,
                                WsfJsonBodyDelivery::<&'static str>::Timeout,
                                || b"unused",
                                &mut parser,
                            )
                            .expect("fare body timeout")
                            .into_fare()
                            .map_err(|_| panic!("fare timeout completion"))?;
                        map_job_completion(completion, |_| SourceFailure::BodyTimeout)
                    }
                    StepResult::Document(json, root) => {
                        let mut parser = Parser {
                            document: Some((json, root)),
                        };
                        let completion = self
                            .provider
                            .deliver_body(
                                receipt,
                                WsfJsonBodyDelivery::<&'static str>::Bytes,
                                || b"fixture",
                                &mut parser,
                            )
                            .expect("fare body")
                            .into_fare()
                            .map_err(|_| panic!("fare value completion"))?;
                        map_job_completion(completion, |_| unreachable!("successful body"))
                    }
                    StepResult::LocalRefusal => unreachable!("refusal has no body receipt"),
                }
            }
        }
    }
}

impl WsfFareAdapterEffects for ProviderEffects {
    type LocalFailure = LocalFailure;
    type SourceFailure = SourceFailure;
    type Request<'a> =
        Ready<Result<WsfFareEndpointCompletion<Self::SourceFailure>, Self::LocalFailure>>;

    /// Resolve one scripted request through the actual common provider.
    fn request(&mut self, endpoint: WsfFareEndpoint) -> Self::Request<'_> {
        ready(self.complete_endpoint(endpoint))
    }

    /// Return one source-ordered fixture clock.
    fn now_epoch_millis(&mut self) -> i64 {
        let value = self.clocks.pop_front().expect("fare clock");
        self.events.push(Event::Clock(value));
        value
    }
}

/// Erase common-provider failure shapes into one actor source-failure type.
fn map_job_completion<F>(
    completion: WsfFareEndpointCompletion<F>,
    map: impl FnOnce(F) -> SourceFailure,
) -> Result<WsfFareEndpointCompletion<SourceFailure>, LocalFailure> {
    let (endpoint, outcome) = completion.into_parts();
    let outcome = match outcome {
        WsfFareEndpointOutcome::Value(value) => WsfFareEndpointOutcome::Value(value),
        WsfFareEndpointOutcome::Unavailable { fallback, failure } => {
            WsfFareEndpointOutcome::Unavailable {
                fallback,
                failure: failure.map(map),
            }
        }
        WsfFareEndpointOutcome::InvalidSource(source) => {
            WsfFareEndpointOutcome::InvalidSource(source)
        }
    };
    Ok(WsfFareEndpointCompletion::new(endpoint, outcome))
}

/// Poll one ready-only actor future without an executor or timer runtime.
fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = Box::pin(future);
    let mut context = Context::from_waker(Waker::noop());
    match Pin::as_mut(&mut future).poll(&mut context) {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("fixture effects return ready futures"),
    }
}

/// Name one endpoint for concise source-order traces.
fn endpoint_name(endpoint: &WsfFareEndpoint) -> &'static str {
    match endpoint {
        WsfFareEndpoint::Generation => "generation",
        WsfFareEndpoint::DateRange => "range",
        WsfFareEndpoint::Terminals { .. } => "terminals",
        WsfFareEndpoint::Mates { .. } => "mates",
        WsfFareEndpoint::Combos { .. } => "combos",
        WsfFareEndpoint::LineItems { .. } => "lines",
        WsfFareEndpoint::Totals { .. } => "totals",
    }
}

/// Construct the stable collected-fare policy fixture.
fn collected_policy() -> [WsfFarePolicyEntry<'static>; 1] {
    [WsfFarePolicyEntry {
        arriving_terminal_id: "10",
        departing_terminal_id: "1",
        fare_collected: true,
        no_fare_message: None,
        no_fare_source_url: None,
        policy_version: "fixture-v1",
        reviewed_at: "2026-11-24T00:00:00.000Z",
        reviewed_by: "fixture",
        reviewed_for_cache_flush_generation: Some("g1"),
        round_trip: true,
        source_url: "https://example.invalid/policy",
    }]
}

/// Construct the official-explanation no-fare policy fixture.
fn no_fare_policy() -> [WsfFarePolicyEntry<'static>; 1] {
    [WsfFarePolicyEntry {
        arriving_terminal_id: "10",
        departing_terminal_id: "1",
        fare_collected: false,
        no_fare_message: Some("No fare is collected."),
        no_fare_source_url: Some("https://wsdot.wa.gov/no-fare"),
        policy_version: "fixture-no-fare",
        reviewed_at: "2026-11-24T00:00:00.000Z",
        reviewed_by: "fixture",
        reviewed_for_cache_flush_generation: Some("g1"),
        round_trip: false,
        source_url: "https://example.invalid/no-fare-policy",
    }]
}

/// Construct the stable trip request used by fare fixtures.
fn trip_request() -> FareTripRequest {
    FareTripRequest {
        arriving_terminal_id: "10".into(),
        departing_terminal_id: "1".into(),
        round_trip: false,
        trip_date: "2026-11-24".into(),
    }
}

/// Construct a quote whose duplicates, ordering, and zero require normalization.
fn quote_request() -> FareQuoteRequest {
    FareQuoteRequest {
        arriving_terminal_id: "10".into(),
        departing_terminal_id: "1".into(),
        line_items: vec![
            FareLineItemSelection {
                fare_line_item_id: 5.0,
                quantity: 1.0,
            },
            FareLineItemSelection {
                fare_line_item_id: 2.0,
                quantity: 1.0,
            },
            FareLineItemSelection {
                fare_line_item_id: 2.0,
                quantity: 2.0,
            },
            FareLineItemSelection {
                fare_line_item_id: 7.0,
                quantity: 0.0,
            },
        ],
        round_trip: false,
        trip_date: "2026-11-24".into(),
    }
}

/// Construct one syntax-valid generation document.
fn generation_document(value: &str) -> (Fixture, Node) {
    let mut json = Fixture::default();
    let root = json.string(value);
    (json, root)
}

/// Construct one inclusive date-range document.
fn range_document() -> (Fixture, Node) {
    let mut json = Fixture::default();
    let start = json.string("2026-11-01");
    let end = json.string("2026-12-31");
    let root = json.object(vec![("StartDate", start), ("EndDate", end)]);
    (json, root)
}

/// Construct terminal-directory evidence for both requested IDs.
fn terminals_document() -> (Fixture, Node) {
    let mut json = Fixture::default();
    let departing_id = json.number(1.0);
    let departing = json.object(vec![("TerminalID", departing_id)]);
    let arriving_id = json.string("10");
    let arriving = json.object(vec![("TerminalID", arriving_id)]);
    let root = json.array(vec![departing, arriving]);
    (json, root)
}

/// Construct mate evidence for the requested arrival.
fn mates_document() -> (Fixture, Node) {
    let mut json = Fixture::default();
    let arriving_id = json.number(10.0);
    let mate = json.object(vec![("ArrivingTerminalID", arriving_id)]);
    let root = json.array(vec![mate]);
    (json, root)
}

/// Construct one exact terminal-combination row.
fn combos_document() -> (Fixture, Node) {
    let mut json = Fixture::default();
    let departing_id = json.number(1.0);
    let arriving_id = json.number(10.0);
    let combo = json.object(vec![
        ("DepartingTerminalID", departing_id),
        ("ArrivingTerminalID", arriving_id),
    ]);
    let root = json.array(vec![combo]);
    (json, root)
}

/// Construct two documented fare line-item rows.
fn lines_document() -> (Fixture, Node) {
    let mut json = Fixture::default();
    let first_amount = json.number(5.0);
    let first_category = json.string("Passenger");
    let first_direction = json.bool(true);
    let first_id = json.number(2.0);
    let first_label = json.string("Adult");
    let first = json.object(vec![
        ("Amount", first_amount),
        ("Category", first_category),
        ("DirectionIndependent", first_direction),
        ("FareLineItemID", first_id),
        ("FareLineItem", first_label),
    ]);
    let second_amount = json.number(8.0);
    let second_category = json.string("Vehicle");
    let second_direction = json.bool(false);
    let second_id = json.number(5.0);
    let second_label = json.string("Car");
    let second = json.object(vec![
        ("Amount", second_amount),
        ("Category", second_category),
        ("DirectionIndependent", second_direction),
        ("FareLineItemID", second_id),
        ("FareLineItem", second_label),
    ]);
    let root = json.array(vec![first, second]);
    (json, root)
}

/// Construct one canonical total row.
fn totals_document() -> (Fixture, Node) {
    let mut json = Fixture::default();
    let amount = json.number(23.0);
    let brief = json.string("Total");
    let description = json.string("Fare total");
    let total_type = json.number(4.0);
    let total = json.object(vec![
        ("Amount", amount),
        ("BriefDescription", brief),
        ("Description", description),
        ("TotalType", total_type),
    ]);
    let root = json.array(vec![total]);
    (json, root)
}

/// Construct one decoded null document.
fn null_document() -> (Fixture, Node) {
    let mut json = Fixture::default();
    let root = json.null();
    (json, root)
}

/// Wrap one decoded document in a provider step.
fn document_step(endpoint: WsfFareEndpoint, document: (Fixture, Node)) -> Step {
    Step {
        endpoint,
        result: StepResult::Document(document.0, document.1),
    }
}

/// Build generation plus all four shared context reads.
fn context_steps(generation: &str) -> Vec<Step> {
    vec![
        document_step(WsfFareEndpoint::Generation, generation_document(generation)),
        document_step(WsfFareEndpoint::DateRange, range_document()),
        document_step(
            WsfFareEndpoint::Terminals {
                trip_date: "2026-11-24".into(),
                departing_terminal_id: "1".into(),
                arriving_terminal_id: "10".into(),
            },
            terminals_document(),
        ),
        document_step(
            WsfFareEndpoint::Mates {
                trip_date: "2026-11-24".into(),
                departing_terminal_id: "1".into(),
                arriving_terminal_id: "10".into(),
            },
            mates_document(),
        ),
        document_step(
            WsfFareEndpoint::Combos {
                trip_date: "2026-11-24".into(),
                departing_terminal_id: "1".into(),
                arriving_terminal_id: "10".into(),
            },
            combos_document(),
        ),
    ]
}

/// Append the collected-fare catalog and closing generation reads.
fn catalog_steps(generation: &str, final_generation: &str) -> Vec<Step> {
    let mut steps = context_steps(generation);
    steps.push(document_step(
        WsfFareEndpoint::LineItems {
            trip_date: "2026-11-24".into(),
            departing_terminal_id: "1".into(),
            arriving_terminal_id: "10".into(),
            round_trip: true,
        },
        lines_document(),
    ));
    steps.push(document_step(
        WsfFareEndpoint::Generation,
        generation_document(final_generation),
    ));
    steps
}

/// Append the collected-fare quote, totals, and closing generation reads.
fn quote_steps(generation: &str, final_generation: &str) -> Vec<Step> {
    let mut steps = context_steps(generation);
    steps.push(document_step(
        WsfFareEndpoint::LineItems {
            trip_date: "2026-11-24".into(),
            departing_terminal_id: "1".into(),
            arriving_terminal_id: "10".into(),
            round_trip: true,
        },
        lines_document(),
    ));
    steps.push(document_step(
        WsfFareEndpoint::Totals {
            trip_date: "2026-11-24".into(),
            departing_terminal_id: "1".into(),
            arriving_terminal_id: "10".into(),
            round_trip: true,
            selections: quote_request().line_items,
        },
        totals_document(),
    ));
    steps.push(document_step(
        WsfFareEndpoint::Generation,
        generation_document(final_generation),
    ));
    steps
}

const POLICY_NOW: i64 = 1_795_478_400_000;

/// Run the full catalog sequence with exact source order and negative clock flooring.
#[test]
fn catalog_runs_actual_provider_sequence_and_projects_freshness() {
    let mut effects = ProviderEffects::new(catalog_steps("g1", "g1"), vec![POLICY_NOW, -1]);
    let result = block_on(get_wsf_fare_catalog(
        &mut effects,
        &collected_policy(),
        trip_request(),
    ))
    .expect("catalog actor");
    let WsfFareAdapterCatalogResult::Catalog(catalog) = result else {
        panic!("catalog result")
    };
    assert_eq!(catalog.fares.len(), 2);
    assert_eq!(catalog.fares[0].id, 2.0);
    assert_eq!(catalog.freshness.fetched_at, -1.0);
    assert_eq!(catalog.freshness.policy_version, "fixture-v1");
    assert_eq!(
        catalog.freshness.source_cache_flush_date.as_deref(),
        Some("g1")
    );
    assert_eq!(catalog.freshness.valid_from, "2026-11-01");
    assert_eq!(catalog.freshness.valid_through, "2026-12-31");
    assert!(catalog.request.round_trip);
    assert_eq!(
        effects.events,
        [
            Event::Request("generation"),
            Event::Request("range"),
            Event::Request("terminals"),
            Event::Request("mates"),
            Event::Request("combos"),
            Event::Clock(POLICY_NOW),
            Event::Clock(-1),
            Event::Request("lines"),
            Event::Request("generation"),
        ]
    );
    assert_eq!(
        effects
            .transport
            .requests
            .iter()
            .map(|request| request.url.as_str())
            .collect::<Vec<_>>(),
        [
            "https://www.wsdot.wa.gov/ferries/api/fares/rest/cacheflushdate",
            "https://www.wsdot.wa.gov/ferries/api/fares/rest/validdaterange?apiaccesscode=fake%20key",
            "https://www.wsdot.wa.gov/ferries/api/fares/rest/terminals/2026-11-24?apiaccesscode=fake%20key",
            "https://www.wsdot.wa.gov/ferries/api/fares/rest/terminalmates/2026-11-24/1?apiaccesscode=fake%20key",
            "https://www.wsdot.wa.gov/ferries/api/fares/rest/terminalcomboverbose/2026-11-24?apiaccesscode=fake%20key",
            "https://www.wsdot.wa.gov/ferries/api/fares/rest/farelineitems/2026-11-24/1/10/true?apiaccesscode=fake%20key",
            "https://www.wsdot.wa.gov/ferries/api/fares/rest/cacheflushdate",
        ]
    );
    assert!(effects.transport.requests.iter().all(|request| {
        request.method == "GET"
            && request.accept == "application/json"
            && request.timeout_ms == 7_654
    }));
    assert!(effects.is_complete());
}

/// Normalize quote selections, preserve totals, and use all seven fare endpoints.
#[test]
fn quote_normalizes_input_and_projects_exact_total() {
    let input = quote_request();
    let mut effects = ProviderEffects::new(
        quote_steps("g1", "g1"),
        vec![POLICY_NOW, POLICY_NOW + 1_234],
    );
    let result = block_on(get_wsf_fare_quote(&mut effects, &collected_policy(), input))
        .expect("quote actor");
    let WsfFareAdapterQuoteResult::Quote(quote) = result else {
        panic!("quote result")
    };
    assert_eq!(quote.freshness.fetched_at, 1_795_478_401.0);
    assert_eq!(
        quote.request.line_items,
        [
            FareLineItemSelection {
                fare_line_item_id: 2.0,
                quantity: 3.0,
            },
            FareLineItemSelection {
                fare_line_item_id: 5.0,
                quantity: 1.0,
            },
        ]
    );
    assert!(quote.request.round_trip);
    assert_eq!(quote.totals.len(), 1);
    assert_eq!(quote.totals[0].amount, 23.0);
    assert_eq!(quote.totals[0].r#type, FareTotalType::Total);
    assert_eq!(
        effects.transport.requests[6].url,
        "https://www.wsdot.wa.gov/ferries/api/fares/rest/faretotals/2026-11-24/1/10/true/2%2C5/3%2C1?apiaccesscode=fake%20key"
    );
    assert_eq!(
        effects.events,
        [
            Event::Request("generation"),
            Event::Request("range"),
            Event::Request("terminals"),
            Event::Request("mates"),
            Event::Request("combos"),
            Event::Clock(POLICY_NOW),
            Event::Clock(POLICY_NOW + 1_234),
            Event::Request("lines"),
            Event::Request("totals"),
            Event::Request("generation"),
        ]
    );
    assert!(effects.is_complete());
}

/// Preserve the original quote selections when policy returns canonical no-fare.
#[test]
fn no_fare_quote_preserves_original_line_items_and_skips_fare_sources() {
    let mut input = quote_request();
    input.line_items = vec![FareLineItemSelection {
        fare_line_item_id: -1.0,
        quantity: 0.5,
    }];
    let original = input.clone();
    let mut steps = context_steps("g1");
    steps.push(document_step(
        WsfFareEndpoint::Generation,
        generation_document("g1"),
    ));
    let mut effects = ProviderEffects::new(steps, vec![POLICY_NOW, POLICY_NOW + 2_000]);
    let result = block_on(get_wsf_fare_quote(&mut effects, &no_fare_policy(), input))
        .expect("no-fare actor");
    let WsfFareAdapterQuoteResult::NoFare(result) = result else {
        panic!("no-fare result")
    };
    assert_eq!(result.original_request, original);
    assert!(!result.no_fare.request.round_trip);
    assert_eq!(
        result.no_fare.message.as_deref(),
        Some("No fare is collected.")
    );
    assert_eq!(
        result.no_fare.source_url.as_deref(),
        Some("https://wsdot.wa.gov/no-fare")
    );
    assert_eq!(
        effects
            .events
            .iter()
            .filter(|event| matches!(event, Event::Request("lines" | "totals")))
            .count(),
        0
    );
    assert!(effects.is_complete());
}

/// Retry one complete catalog attempt and stop after the second generation mismatch.
#[test]
fn second_complete_generation_change_returns_generation_race() {
    let mut retry_steps = catalog_steps("g1", "g2");
    retry_steps.extend(catalog_steps("g2", "g2"));
    let mut retry_effects = ProviderEffects::new(
        retry_steps,
        vec![
            POLICY_NOW,
            POLICY_NOW + 1_000,
            POLICY_NOW + 2_000,
            POLICY_NOW + 3_000,
        ],
    );
    let result = block_on(get_wsf_fare_catalog(
        &mut retry_effects,
        &collected_policy(),
        trip_request(),
    ))
    .expect("retry-success actor");
    assert!(matches!(result, WsfFareAdapterCatalogResult::Catalog(_)));
    assert_eq!(retry_effects.transport.requests.len(), 14);
    assert!(retry_effects.is_complete());

    let mut steps = catalog_steps("g1", "g2");
    steps.extend(catalog_steps("g3", "g4"));
    let mut effects = ProviderEffects::new(
        steps,
        vec![
            POLICY_NOW,
            POLICY_NOW + 1_000,
            POLICY_NOW + 2_000,
            POLICY_NOW + 3_000,
        ],
    );
    let result = block_on(get_wsf_fare_catalog(
        &mut effects,
        &collected_policy(),
        trip_request(),
    ))
    .expect("generation-race actor");
    let WsfFareAdapterCatalogResult::Unavailable(unavailable) = result else {
        panic!("generation-race unavailable")
    };
    assert_eq!(unavailable.reason, WsfFareUnavailableReason::GenerationRace);
    assert_eq!(unavailable.evidence, None);
    assert_eq!(
        effects
            .events
            .iter()
            .filter(|event| matches!(event, Event::Request("generation")))
            .count(),
        4
    );
    assert_eq!(effects.transport.requests.len(), 14);
    assert!(effects.is_complete());
}

/// Distinguish invalid input, falsey context, and malformed line or total data.
#[test]
fn early_request_and_source_boundaries_keep_distinct_reasons() {
    let mut invalid_input = trip_request();
    invalid_input.trip_date = "2026/11/24".into();
    let mut invalid_effects = ProviderEffects::new(Vec::new(), Vec::new());
    let result = block_on(get_wsf_fare_catalog(
        &mut invalid_effects,
        &collected_policy(),
        invalid_input.clone(),
    ))
    .expect("invalid request result");
    let WsfFareAdapterCatalogResult::Unavailable(unavailable) = result else {
        panic!("invalid request unavailable")
    };
    assert_eq!(unavailable.reason, WsfFareUnavailableReason::InvalidRequest);
    assert_eq!(unavailable.request, invalid_input);
    assert_eq!(unavailable.evidence, None);
    assert!(invalid_effects.is_complete());

    let mut unavailable_context_steps = vec![document_step(
        WsfFareEndpoint::Generation,
        generation_document("g1"),
    )];
    unavailable_context_steps.push(document_step(WsfFareEndpoint::DateRange, null_document()));
    let mut context_effects = ProviderEffects::new(unavailable_context_steps, Vec::new());
    let result = block_on(get_wsf_fare_catalog(
        &mut context_effects,
        &collected_policy(),
        trip_request(),
    ))
    .expect("falsey context result");
    let WsfFareAdapterCatalogResult::Unavailable(unavailable) = result else {
        panic!("falsey context unavailable")
    };
    assert_eq!(
        unavailable.reason,
        WsfFareUnavailableReason::UpstreamUnavailable
    );
    assert!(matches!(
        unavailable.evidence,
        Some(WsfFareUnavailableEvidence::SourceUnavailable {
            fallback: WsfFareSourceFallback::DateRange,
            failure: None,
        })
    ));
    assert!(!context_effects.provider.status().offline());
    assert!(context_effects.is_complete());

    let mut line_steps = context_steps("g1");
    line_steps.push(document_step(
        WsfFareEndpoint::LineItems {
            trip_date: "2026-11-24".into(),
            departing_terminal_id: "1".into(),
            arriving_terminal_id: "10".into(),
            round_trip: true,
        },
        null_document(),
    ));
    let mut line_effects = ProviderEffects::new(line_steps, vec![POLICY_NOW, POLICY_NOW + 1_000]);
    let result = block_on(get_wsf_fare_catalog(
        &mut line_effects,
        &collected_policy(),
        trip_request(),
    ))
    .expect("invalid line source result");
    let WsfFareAdapterCatalogResult::Unavailable(unavailable) = result else {
        panic!("invalid lines unavailable")
    };
    assert_eq!(unavailable.reason, WsfFareUnavailableReason::InvalidSource);
    assert!(matches!(
        unavailable.evidence,
        Some(WsfFareUnavailableEvidence::InvalidSource(
            WsfFareAdapterInvalidSource::Endpoint(WsfFareInvalidSource::LineItems(_))
        ))
    ));
    assert!(!line_effects.provider.status().offline());
    assert!(line_effects.is_complete());

    let mut total_steps = context_steps("g1");
    total_steps.push(document_step(
        WsfFareEndpoint::LineItems {
            trip_date: "2026-11-24".into(),
            departing_terminal_id: "1".into(),
            arriving_terminal_id: "10".into(),
            round_trip: true,
        },
        lines_document(),
    ));
    total_steps.push(document_step(
        WsfFareEndpoint::Totals {
            trip_date: "2026-11-24".into(),
            departing_terminal_id: "1".into(),
            arriving_terminal_id: "10".into(),
            round_trip: true,
            selections: quote_request().line_items,
        },
        null_document(),
    ));
    let mut total_effects = ProviderEffects::new(total_steps, vec![POLICY_NOW, POLICY_NOW + 1_000]);
    let result = block_on(get_wsf_fare_quote(
        &mut total_effects,
        &collected_policy(),
        quote_request(),
    ))
    .expect("invalid totals source result");
    let WsfFareAdapterQuoteResult::Unavailable(unavailable) = result else {
        panic!("invalid totals unavailable")
    };
    assert_eq!(unavailable.reason, WsfFareUnavailableReason::InvalidSource);
    assert!(matches!(
        unavailable.evidence,
        Some(WsfFareUnavailableEvidence::InvalidSource(
            WsfFareAdapterInvalidSource::Endpoint(WsfFareInvalidSource::Totals(_))
        ))
    ));
    assert!(!total_effects.provider.status().offline());
    assert!(total_effects.is_complete());
}

/// Reject the generated default policy at the current fixture date as stale.
#[test]
fn default_policy_is_stale_while_current_fixture_policy_succeeds() {
    let mut effects = ProviderEffects::new(context_steps("g1"), vec![POLICY_NOW]);
    let result = block_on(get_wsf_fare_catalog(
        &mut effects,
        DEFAULT_WSF_FARE_COLLECTION_POLICY,
        trip_request(),
    ))
    .expect("stale default result");
    let WsfFareAdapterCatalogResult::Unavailable(unavailable) = result else {
        panic!("stale policy unavailable")
    };
    assert_eq!(unavailable.reason, WsfFareUnavailableReason::Policy);
    assert!(matches!(
        unavailable.evidence,
        Some(WsfFareUnavailableEvidence::Policy(
            WsfFarePolicyError::NotRecentlyAudited
        ))
    ));
    assert!(effects.is_complete());
}

enum BoundaryMode {
    Local,
    Mismatch,
    ValueMismatch,
}

struct BoundaryEffects {
    mode: BoundaryMode,
    requests: usize,
}

impl WsfFareAdapterEffects for BoundaryEffects {
    type LocalFailure = &'static str;
    type SourceFailure = ();
    type Request<'a> =
        Ready<Result<WsfFareEndpointCompletion<Self::SourceFailure>, Self::LocalFailure>>;

    /// Return one local failure or endpoint-mismatched completion.
    fn request(&mut self, _endpoint: WsfFareEndpoint) -> Self::Request<'_> {
        self.requests += 1;
        match self.mode {
            BoundaryMode::Local => ready(Err("gate")),
            BoundaryMode::Mismatch => ready(Ok(WsfFareEndpointCompletion::new(
                WsfFareEndpoint::DateRange,
                WsfFareEndpointOutcome::Value(WsfFareAdapterSourceValue::Generation("g1".into())),
            ))),
            BoundaryMode::ValueMismatch => ready(Ok(WsfFareEndpointCompletion::new(
                WsfFareEndpoint::Generation,
                WsfFareEndpointOutcome::Value(WsfFareAdapterSourceValue::DateRange(
                    crate::wsf_fare_source::WsfFareDateRange {
                        end: "2026-12-31".into(),
                        start: "2026-11-01".into(),
                    },
                )),
            ))),
        }
    }

    /// Boundary failures occur before any clock read.
    fn now_epoch_millis(&mut self) -> i64 {
        panic!("boundary failure reads no clock")
    }
}

/// Preserve transport, body-timeout, local-gate, and endpoint-mismatch boundaries.
#[test]
fn provider_and_actor_failures_remain_typed_and_stop_immediately() {
    let mut refusal = ProviderEffects::new(
        vec![Step {
            endpoint: WsfFareEndpoint::Generation,
            result: StepResult::LocalRefusal,
        }],
        Vec::new(),
    );
    let result = block_on(get_wsf_fare_catalog(
        &mut refusal,
        &collected_policy(),
        trip_request(),
    ))
    .expect("refusal result");
    let WsfFareAdapterCatalogResult::Unavailable(unavailable) = result else {
        panic!("refusal unavailable")
    };
    assert_eq!(
        unavailable.reason,
        WsfFareUnavailableReason::UpstreamUnavailable
    );
    assert!(matches!(
        unavailable.evidence,
        Some(WsfFareUnavailableEvidence::SourceUnavailable {
            fallback: WsfFareSourceFallback::Generation,
            failure: Some(SourceFailure::TransportRefused),
        })
    ));
    assert!(refusal.provider.status().offline());
    assert!(refusal.is_complete());

    let mut timeout = ProviderEffects::new(
        vec![Step {
            endpoint: WsfFareEndpoint::Generation,
            result: StepResult::BodyTimeout,
        }],
        Vec::new(),
    );
    let result = block_on(get_wsf_fare_catalog(
        &mut timeout,
        &collected_policy(),
        trip_request(),
    ))
    .expect("timeout result");
    let WsfFareAdapterCatalogResult::Unavailable(unavailable) = result else {
        panic!("timeout unavailable")
    };
    assert!(matches!(
        unavailable.evidence,
        Some(WsfFareUnavailableEvidence::SourceUnavailable {
            failure: Some(SourceFailure::BodyTimeout),
            ..
        })
    ));
    assert!(timeout.provider.status().offline());
    assert!(timeout.is_complete());

    let mut mismatch = BoundaryEffects {
        mode: BoundaryMode::Mismatch,
        requests: 0,
    };
    let error = block_on(get_wsf_fare_catalog(
        &mut mismatch,
        &collected_policy(),
        trip_request(),
    ))
    .expect_err("endpoint mismatch");
    assert!(matches!(
        error,
        WsfFareAdapterError::EndpointMismatch {
            expected: WsfFareEndpoint::Generation,
            actual: WsfFareEndpoint::DateRange,
        }
    ));
    assert_eq!(mismatch.requests, 1);

    let mut value_mismatch = BoundaryEffects {
        mode: BoundaryMode::ValueMismatch,
        requests: 0,
    };
    let error = block_on(get_wsf_fare_catalog(
        &mut value_mismatch,
        &collected_policy(),
        trip_request(),
    ))
    .expect_err("source value mismatch");
    assert!(matches!(
        error,
        WsfFareAdapterError::SourceValueMismatch {
            endpoint: WsfFareEndpoint::Generation,
            expected: WsfFareAdapterSourceKind::Generation,
            actual: WsfFareAdapterSourceKind::DateRange,
        }
    ));
    assert_eq!(value_mismatch.requests, 1);

    let mut local = BoundaryEffects {
        mode: BoundaryMode::Local,
        requests: 0,
    };
    let error = block_on(get_wsf_fare_catalog(
        &mut local,
        &collected_policy(),
        trip_request(),
    ))
    .expect_err("local request gate");
    assert!(matches!(
        error,
        WsfFareAdapterError::Local {
            endpoint: WsfFareEndpoint::Generation,
            source: "gate",
        }
    ));
    assert_eq!(local.requests, 1);

    let invalid_endpoints = [
        WsfFareEndpoint::LineItems {
            trip_date: "2026-11-24".into(),
            departing_terminal_id: " 1".into(),
            arriving_terminal_id: "10".into(),
            round_trip: true,
        },
        WsfFareEndpoint::Totals {
            trip_date: "2026-11-24".into(),
            departing_terminal_id: "1".into(),
            arriving_terminal_id: "10".into(),
            round_trip: true,
            selections: Vec::new(),
        },
        WsfFareEndpoint::Totals {
            trip_date: "2026-11-24".into(),
            departing_terminal_id: "1".into(),
            arriving_terminal_id: "10".into(),
            round_trip: true,
            selections: vec![FareLineItemSelection {
                fare_line_item_id: 2.0,
                quantity: -1.0,
            }],
        },
    ];
    let mut provider = WsfJobJsonProvider::new();
    let mut transport = Transport::default();
    // every invalid fare component fails before physical handoff
    for (index, endpoint) in invalid_endpoints.into_iter().enumerate() {
        let failure = provider
            .start(
                &mut transport,
                WsfJobJsonEndpoint::fare(endpoint),
                "fake key",
                WsfJsonTimeout::from_number(7_654.0),
            )
            .expect_err("invalid fare endpoint");
        let (_, source) = failure.into_parts();
        assert!(matches!(
            (index, source),
            (
                0,
                WsfJobJsonLocalStartFailure::FareEndpoint(WsfFareEndpointError::InvalidField(
                    WsfFareEndpointField::DepartingTerminalId,
                )),
            ) | (
                1,
                WsfJobJsonLocalStartFailure::FareEndpoint(WsfFareEndpointError::InvalidTotals(
                    WsfFareTotalsUrlError::InvalidRequest,
                )),
            ) | (
                2,
                WsfJobJsonLocalStartFailure::FareEndpoint(WsfFareEndpointError::InvalidTotals(
                    WsfFareTotalsUrlError::InvalidSelections(_),
                )),
            )
        ));
    }
    assert!(transport.requests.is_empty());
    assert_eq!(provider.pending_requests(), 0);
    assert!(!provider.status().offline());
}
