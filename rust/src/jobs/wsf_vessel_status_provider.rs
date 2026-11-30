//! Narrow the shared endpoint-bound WSF JSON provider into vessel-status input.

use std::{future::Future, pin::Pin};

use super::{
    wsf_job_json_async_provider::{
        WsfJobJsonAsyncBodyDelivery, WsfJobJsonAsyncBodyFailure, WsfJobJsonAsyncClient,
        WsfJobJsonAsyncHeaderDelivery, WsfJobJsonAsyncLocalFailure, WsfJobJsonAsyncSourceFailure,
        WsfJobJsonAsyncTransport,
    },
    wsf_job_json_provider::{
        WsfJobJsonBodyReceipt, WsfJobJsonCompletion, WsfJobJsonDeliveryRejection,
        WsfJobJsonEndpoint, WsfJobJsonOutcome, WsfJobJsonProvider, WsfJobJsonReceipt,
        WsfJobJsonStartFailure, WsfJobJsonValue,
    },
    wsf_json_provider::{WsfJsonStatus, WsfJsonTimeout},
    wsf_json_shape::WsfJsonShapeError,
    wsf_short_refresh_json::WsfVesselLocation,
};

#[cfg(test)]
use super::wsf_job_json_async_provider::{WsfJobJsonAdmissionError, WsfJobJsonRequestAdmission};

/// Preserve valid source data, provider unavailability, and invalid decoded shape separately.
#[derive(Debug, PartialEq)]
pub enum WsfVesselLocationsOutcome<F> {
    Value(Option<Vec<WsfVesselLocation>>),
    Unavailable { failure: Option<F> },
    InvalidShape(WsfJsonShapeError),
}

/// Carry one terminal vessel-locations outcome with the shared provider status it produced.
#[derive(Debug, PartialEq)]
pub struct WsfVesselLocationsCompletion<F> {
    status: WsfJsonStatus,
    outcome: WsfVesselLocationsOutcome<F>,
}

impl<F> WsfVesselLocationsCompletion<F> {
    /// Return the common provider status sampled after terminal receipt delivery.
    pub const fn status(&self) -> WsfJsonStatus {
        self.status
    }

    /// Borrow the exact value, unavailable evidence, or invalid decoded shape.
    pub const fn outcome(&self) -> &WsfVesselLocationsOutcome<F> {
        &self.outcome
    }

    /// Return the terminal common status and typed vessel-locations outcome.
    pub fn into_parts(self) -> (WsfJsonStatus, WsfVesselLocationsOutcome<F>) {
        (self.status, self.outcome)
    }

    /// Convert one phase-specific provider failure into an actor-wide failure type.
    pub fn map_failure<G>(self, map: impl FnOnce(F) -> G) -> WsfVesselLocationsCompletion<G> {
        let outcome = match self.outcome {
            WsfVesselLocationsOutcome::Value(value) => WsfVesselLocationsOutcome::Value(value),
            WsfVesselLocationsOutcome::Unavailable { failure } => {
                WsfVesselLocationsOutcome::Unavailable {
                    failure: failure.map(map),
                }
            }
            WsfVesselLocationsOutcome::InvalidShape(source) => {
                WsfVesselLocationsOutcome::InvalidShape(source)
            }
        };
        WsfVesselLocationsCompletion {
            status: self.status,
            outcome,
        }
    }
}

/// Retain a common completion that did not belong to the vessel-locations request.
#[derive(Debug, PartialEq)]
pub struct WsfVesselLocationsCompletionMismatch<F> {
    status: WsfJsonStatus,
    completion: Box<WsfJobJsonCompletion<F>>,
}

/// Preserve body-stage provider failure evidence without borrowing transport storage.
pub type WsfVesselLocationsBodyFailure<E, D> = WsfJobJsonAsyncBodyFailure<E, D>;

/// Preserve the common-provider phase that made the source unavailable.
pub type WsfVesselLocationsSourceFailure<E, D> = WsfJobJsonAsyncSourceFailure<E, D>;

/// Name every definite local bridge failure while retaining rejected receipt custody.
#[derive(Debug)]
pub enum WsfVesselLocationsLocalFailure {
    Admission {
        endpoint: WsfJobJsonEndpoint,
        source: super::wsf_job_json_async_provider::WsfJobJsonAdmissionError,
    },
    Start(WsfJobJsonStartFailure),
    HeaderDelivery(WsfJobJsonDeliveryRejection<WsfJobJsonReceipt>),
    BodyDelivery(WsfJobJsonDeliveryRejection<WsfJobJsonBodyReceipt>),
    UnexpectedCompletion {
        status: WsfJsonStatus,
        endpoint: WsfJobJsonEndpoint,
    },
}

/// Return one terminal body event from an injected no-retry transport future.
pub type WsfVesselLocationsBodyDelivery<E> = WsfJobJsonAsyncBodyDelivery<E>;

/// Return headers separately so shared offline status changes before the awaited body.
pub type WsfVesselLocationsHeaderDelivery<E, B> = WsfJobJsonAsyncHeaderDelivery<E, B>;

/// Bind vessel-location endpoint selection to one shared asynchronous provider client.
pub struct WsfVesselLocationsProvider<'a, 'owner, T, P> {
    client: &'a WsfJobJsonAsyncClient<'owner, T, P>,
    access_code: &'a str,
    timeout: WsfJsonTimeout,
}

impl<'a, 'owner, T, P> WsfVesselLocationsProvider<'a, 'owner, T, P> {
    /// Borrow the shared client and endpoint credential without duplicating its lifecycle.
    pub const fn new(
        client: &'a WsfJobJsonAsyncClient<'owner, T, P>,
        access_code: &'a str,
        timeout: WsfJsonTimeout,
    ) -> Self {
        Self {
            client,
            access_code,
            timeout,
        }
    }
}

impl<F> WsfVesselLocationsCompletionMismatch<F> {
    /// Return the common provider status sampled beside the rejected completion.
    pub const fn status(&self) -> WsfJsonStatus {
        self.status
    }

    /// Borrow the endpoint-bound completion without discarding diagnostic evidence.
    pub const fn completion(&self) -> &WsfJobJsonCompletion<F> {
        &self.completion
    }

    /// Return both the common provider status and rejected completion custody.
    pub fn into_parts(self) -> (WsfJsonStatus, Box<WsfJobJsonCompletion<F>>) {
        (self.status, self.completion)
    }
}

/// Narrow one actual common-provider completion without replacing its bound endpoint.
pub fn finish_wsf_vessel_locations<F>(
    provider: &WsfJobJsonProvider,
    completion: WsfJobJsonCompletion<F>,
) -> Result<WsfVesselLocationsCompletion<F>, WsfVesselLocationsCompletionMismatch<F>> {
    narrow_wsf_vessel_locations(provider.status(), completion)
}

/// Narrow one vessel-location completion using a status snapshot from its shared client.
fn narrow_wsf_vessel_locations<F>(
    status: WsfJsonStatus,
    completion: WsfJobJsonCompletion<F>,
) -> Result<WsfVesselLocationsCompletion<F>, WsfVesselLocationsCompletionMismatch<F>> {
    let belongs_to_vessel_locations = matches!(
        (completion.endpoint(), completion.outcome()),
        (
            WsfJobJsonEndpoint::VesselLocations,
            WsfJobJsonOutcome::Value(WsfJobJsonValue::VesselLocations(_))
                | WsfJobJsonOutcome::Unavailable {
                    fallback: WsfJobJsonValue::VesselLocations(None),
                    ..
                }
                | WsfJobJsonOutcome::InvalidShape(_)
        )
    );
    // reject any different endpoint or impossible fallback without dropping its evidence
    if !belongs_to_vessel_locations {
        return Err(WsfVesselLocationsCompletionMismatch {
            status,
            completion: Box::new(completion),
        });
    }
    let (_, outcome) = completion.into_parts();
    let outcome = match outcome {
        WsfJobJsonOutcome::Value(WsfJobJsonValue::VesselLocations(value)) => {
            WsfVesselLocationsOutcome::Value(value)
        }
        WsfJobJsonOutcome::Unavailable { failure, .. } => WsfVesselLocationsOutcome::Unavailable {
            failure: Some(failure),
        },
        WsfJobJsonOutcome::InvalidShape(source) => WsfVesselLocationsOutcome::InvalidShape(source),
        _ => unreachable!("vessel-locations completion was validated before consumption"),
    };
    Ok(WsfVesselLocationsCompletion { status, outcome })
}

/// Supply one no-retry async vessel-locations request to the status actor.
pub trait WsfVesselLocationsAsyncProvider {
    type LocalFailure;
    type SourceFailure;
    type Request<'a>: Future<
        Output = Result<WsfVesselLocationsCompletion<Self::SourceFailure>, Self::LocalFailure>,
    >
    where
        Self: 'a;

    /// Start exactly one common-provider request and settle its owned receipt once.
    fn fetch_vessel_locations(&mut self) -> Self::Request<'_>;
}

impl<T, P> WsfVesselLocationsAsyncProvider for WsfVesselLocationsProvider<'_, '_, T, P>
where
    T: WsfJobJsonAsyncTransport,
    P: super::wsf_job_json_provider::WsfJobJsonParser,
    P::Error: 'static,
{
    type LocalFailure = WsfVesselLocationsLocalFailure;
    type SourceFailure = WsfVesselLocationsSourceFailure<T::Error, P::Error>;
    type Request<'a>
        = Pin<
        Box<
            dyn Future<
                    Output = Result<
                        WsfVesselLocationsCompletion<Self::SourceFailure>,
                        Self::LocalFailure,
                    >,
                > + 'a,
        >,
    >
    where
        Self: 'a;

    /// Run one actual common-provider lifecycle without retrying any terminal outcome.
    fn fetch_vessel_locations(&mut self) -> Self::Request<'_> {
        Box::pin(fetch_vessel_locations(
            self.client,
            self.access_code,
            self.timeout,
        ))
    }
}

/// Run the exact start, header, and body receipt lifecycle over caller-owned futures.
async fn fetch_vessel_locations<T, P>(
    client: &WsfJobJsonAsyncClient<'_, T, P>,
    access_code: &str,
    timeout: WsfJsonTimeout,
) -> Result<
    WsfVesselLocationsCompletion<WsfVesselLocationsSourceFailure<T::Error, P::Error>>,
    WsfVesselLocationsLocalFailure,
>
where
    T: WsfJobJsonAsyncTransport,
    P: super::wsf_job_json_provider::WsfJobJsonParser,
{
    let completion = client
        .fetch(WsfJobJsonEndpoint::VesselLocations, access_code, timeout)
        .await
        .map_err(|failure| match failure {
            WsfJobJsonAsyncLocalFailure::Admission { endpoint, source } => {
                WsfVesselLocationsLocalFailure::Admission { endpoint, source }
            }
            WsfJobJsonAsyncLocalFailure::Start(source) => {
                WsfVesselLocationsLocalFailure::Start(source)
            }
            WsfJobJsonAsyncLocalFailure::HeaderDelivery(source) => {
                WsfVesselLocationsLocalFailure::HeaderDelivery(source)
            }
            WsfJobJsonAsyncLocalFailure::BodyDelivery(source) => {
                WsfVesselLocationsLocalFailure::BodyDelivery(source)
            }
        })?;
    narrow_or_contract_failure(client.status(), completion)
}

/// Convert an impossible endpoint/value pairing into a typed local contract failure.
fn narrow_or_contract_failure<F>(
    status: WsfJsonStatus,
    completion: WsfJobJsonCompletion<F>,
) -> Result<WsfVesselLocationsCompletion<F>, WsfVesselLocationsLocalFailure> {
    narrow_wsf_vessel_locations(status, completion).map_err(|mismatch| {
        let (status, completion) = mismatch.into_parts();
        let (endpoint, _) = (*completion).into_parts();
        WsfVesselLocationsLocalFailure::UnexpectedCompletion { status, endpoint }
    })
}

#[cfg(test)]
mod tests {
    use std::{
        cell::Cell,
        collections::HashMap,
        future::{Ready, ready},
        pin::Pin,
        rc::Rc,
        task::{Context, Poll, Waker},
    };

    use js_json_text::{Json, Kind};

    use super::*;
    use crate::{
        wsf_job_json_provider::{
            WsfJobJsonDocument, WsfJobJsonHeaderOutcome, WsfJobJsonParser, WsfJobJsonStartOutcome,
            WsfJobJsonTransport, WsfJobJsonTransportRejection,
        },
        wsf_json_provider::{
            WsfJsonBodyDelivery, WsfJsonDelivery, WsfJsonHeaderFailure, WsfJsonRequest,
            WsfJsonStartError,
        },
        wsf_json_shape::{WsfJsonActual, WsfJsonExpected},
    };

    #[derive(Clone, Copy)]
    struct Node(usize);

    enum Value {
        Null,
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

        /// Store one explicit JSON null.
        fn null(&mut self) -> Node {
            self.push(Value::Null)
        }

        /// Store one dense JSON array.
        fn array(&mut self) -> Node {
            self.push(Value::Array(Vec::new()))
        }

        /// Store one own-field-only JSON object.
        fn object(&mut self) -> Node {
            self.push(Value::Object(HashMap::new()))
        }
    }

    impl Json for Fixture {
        type Node = Node;

        /// Return one scripted decoded kind.
        fn kind(&self, node: Self::Node) -> Kind<'_> {
            match &self.values[node.0] {
                Value::Null => Kind::Null,
                Value::Array(_) => Kind::Array,
                Value::Object(_) => Kind::Object,
            }
        }

        /// Read one scripted own object field.
        fn field(&self, node: Self::Node, name: &str) -> Option<Self::Node> {
            match &self.values[node.0] {
                Value::Object(fields) => fields.get(name).copied(),
                Value::Null | Value::Array(_) => None,
            }
        }

        /// Return only scripted dense array lengths.
        fn array_len(&self, node: Self::Node) -> Option<usize> {
            match &self.values[node.0] {
                Value::Array(values) => Some(values.len()),
                Value::Null | Value::Object(_) => None,
            }
        }

        /// Read one scripted dense array item.
        fn array_item(&self, node: Self::Node, index: usize) -> Option<Self::Node> {
            match &self.values[node.0] {
                Value::Array(values) => values.get(index).copied(),
                Value::Null | Value::Object(_) => None,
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

        /// Return exactly one syntax-valid fixture document.
        fn decode<'body>(
            &mut self,
            _bytes: &'body [u8],
        ) -> Result<WsfJobJsonDocument<Self::View<'body>>, Self::Error> {
            let (json, root) = self.document.take().expect("one parser document");
            Ok(WsfJobJsonDocument::new(json, root))
        }
    }

    enum Script {
        Response { status: u16, body: Vec<u8> },
        Timeout,
        Refuse,
    }

    struct RequestFuture {
        ready: Rc<Cell<bool>>,
        delivery: Option<
            WsfVesselLocationsHeaderDelivery<
                &'static str,
                Ready<WsfVesselLocationsBodyDelivery<&'static str>>,
            >,
        >,
    }

    impl Future for RequestFuture {
        type Output = WsfVesselLocationsHeaderDelivery<
            &'static str,
            Ready<WsfVesselLocationsBodyDelivery<&'static str>>,
        >;

        /// Keep the accepted request pending until the fixture releases its terminal event.
        fn poll(mut self: Pin<&mut Self>, _context: &mut Context<'_>) -> Poll<Self::Output> {
            // retain receipt custody while the synthetic physical request is pending
            if !self.ready.get() {
                return Poll::Pending;
            }
            Poll::Ready(self.delivery.take().expect("one terminal delivery"))
        }
    }

    struct Transport {
        script: Option<Script>,
        ready: Rc<Cell<bool>>,
        starts: Rc<Cell<usize>>,
        url: Rc<Cell<Option<&'static str>>>,
    }

    type TestResult<E, D> = Result<
        WsfVesselLocationsCompletion<WsfVesselLocationsSourceFailure<E, D>>,
        WsfVesselLocationsLocalFailure,
    >;

    impl WsfJobJsonAsyncTransport for Transport {
        type Error = &'static str;
        type BodyFuture = Ready<WsfVesselLocationsBodyDelivery<Self::Error>>;
        type RequestFuture = RequestFuture;

        /// Capture the exact physical request and return one owned observation future.
        fn start_wsf_job_json_request(
            &mut self,
            request: WsfJsonRequest,
        ) -> Result<Self::RequestFuture, Self::Error> {
            self.starts.set(self.starts.get() + 1);
            assert_eq!(request.method(), "GET");
            assert_eq!(request.accept(), "application/json");
            assert_eq!(request.timeout().delay_ms(), 2_500);
            assert_eq!(
                request.logged_url(),
                "https://www.wsdot.wa.gov/ferries/api/vessels/rest/vessellocations?apiaccesscode=[redacted]"
            );
            // retain only a noncredential request marker outside the provider boundary
            self.url.set(Some("vessellocations"));
            let delivery = match self.script.take().expect("one request script") {
                Script::Response { status, body } => WsfVesselLocationsHeaderDelivery::Response {
                    status,
                    body: ready(WsfVesselLocationsBodyDelivery::Bytes(body)),
                },
                Script::Timeout => WsfVesselLocationsHeaderDelivery::Timeout,
                Script::Refuse => return Err("refused"),
            };
            Ok(RequestFuture {
                ready: Rc::clone(&self.ready),
                delivery: Some(delivery),
            })
        }
    }

    /// Build one transport fixture without ambient credentials or timers.
    fn transport(script: Script, ready: bool) -> (Transport, Rc<Cell<bool>>, Rc<Cell<usize>>) {
        let ready = Rc::new(Cell::new(ready));
        let starts = Rc::new(Cell::new(0));
        (
            Transport {
                script: Some(script),
                ready: Rc::clone(&ready),
                starts: Rc::clone(&starts),
                url: Rc::new(Cell::new(None)),
            },
            ready,
            starts,
        )
    }

    /// Poll one boxed bridge future with a nonwaking synthetic executor.
    fn poll_bridge<F>(future: Pin<&mut F>) -> Poll<F::Output>
    where
        F: Future + ?Sized,
    {
        let mut context = Context::from_waker(Waker::noop());
        future.poll(&mut context)
    }

    /// Complete one ready bridge and release its provider borrow.
    fn run_ready<T, P>(
        provider: &mut WsfJobJsonProvider,
        transport: &mut T,
        parser: &mut P,
    ) -> TestResult<T::Error, P::Error>
    where
        T: WsfJobJsonAsyncTransport,
        P: WsfJobJsonParser,
        P::Error: 'static,
    {
        let client = WsfJobJsonAsyncClient::new(provider, transport, parser);
        let mut bridge = WsfVesselLocationsProvider::new(
            &client,
            "fixture key",
            WsfJsonTimeout::from_number(2_500.0),
        );
        let mut future = bridge.fetch_vessel_locations();
        match poll_bridge(future.as_mut()) {
            Poll::Ready(outcome) => outcome,
            Poll::Pending => panic!("ready fixture remained pending"),
        }
    }

    /// Use the actual common provider for a valid endpoint-bound vessel response.
    #[test]
    fn valid_response_preserves_status_and_receipt_context() {
        let mut json = Fixture::default();
        let root = json.array();
        let mut parser = Parser {
            document: Some((json, root)),
        };
        let (mut transport, _, starts) = transport(
            Script::Response {
                status: 200,
                body: b"[]".to_vec(),
            },
            true,
        );
        let mut provider = WsfJobJsonProvider::new();
        let completion =
            run_ready(&mut provider, &mut transport, &mut parser).expect("valid source");
        assert_eq!(starts.get(), 1);
        assert!(!completion.status().offline());
        assert!(matches!(
            completion.outcome(),
            WsfVesselLocationsOutcome::Value(Some(values)) if values.is_empty()
        ));
        assert_eq!(provider.pending_requests(), 0);
    }

    /// Preserve decoded falsey input as a valid source no-response branch.
    #[test]
    fn falsey_response_is_value_none() {
        let mut json = Fixture::default();
        let root = json.null();
        let mut parser = Parser {
            document: Some((json, root)),
        };
        let (mut transport, _, _) = transport(
            Script::Response {
                status: 200,
                body: b"null".to_vec(),
            },
            true,
        );
        let mut provider = WsfJobJsonProvider::new();
        let completion =
            run_ready(&mut provider, &mut transport, &mut parser).expect("falsey source");
        assert!(matches!(
            completion.outcome(),
            WsfVesselLocationsOutcome::Value(None)
        ));
        assert!(!completion.status().offline());
    }

    /// Preserve a real terminal timeout as unavailable without fabricating success.
    #[test]
    fn unavailable_timeout_is_typed_and_not_retried() {
        let mut parser = Parser { document: None };
        let (mut transport, _, starts) = transport(Script::Timeout, true);
        let mut provider = WsfJobJsonProvider::new();
        let completion =
            run_ready(&mut provider, &mut transport, &mut parser).expect("timeout outcome");
        assert_eq!(starts.get(), 1);
        assert!(completion.status().offline());
        assert!(matches!(
            completion.outcome(),
            WsfVesselLocationsOutcome::Unavailable {
                failure: Some(WsfVesselLocationsSourceFailure::Header(
                    WsfJsonHeaderFailure::Timeout
                ))
            }
        ));
        assert_eq!(provider.pending_requests(), 0);
    }

    /// Keep valid JSON with invalid vessel shape distinct from provider unavailability.
    #[test]
    fn decoded_shape_failure_stays_distinct_and_online() {
        let mut json = Fixture::default();
        let root = json.object();
        let mut parser = Parser {
            document: Some((json, root)),
        };
        let (mut transport, _, _) = transport(
            Script::Response {
                status: 200,
                body: b"{}".to_vec(),
            },
            true,
        );
        let mut provider = WsfJobJsonProvider::new();
        let completion =
            run_ready(&mut provider, &mut transport, &mut parser).expect("shape outcome");
        assert!(!completion.status().offline());
        assert!(matches!(
            completion.outcome(),
            WsfVesselLocationsOutcome::InvalidShape(WsfJsonShapeError {
                path,
                expected: WsfJsonExpected::Array,
                actual: WsfJsonActual::Object,
            }) if path == "$"
        ));
    }

    /// Keep an accepted receipt pending until its actor-owned future reaches terminal delivery.
    #[test]
    fn pending_request_is_polled_to_terminal_receipt() {
        let mut json = Fixture::default();
        let root = json.array();
        let mut parser = Parser {
            document: Some((json, root)),
        };
        let (mut transport, ready, starts) = transport(
            Script::Response {
                status: 200,
                body: b"[]".to_vec(),
            },
            false,
        );
        let mut provider = WsfJobJsonProvider::new();
        let client = WsfJobJsonAsyncClient::new(&mut provider, &mut transport, &mut parser);
        let mut bridge = WsfVesselLocationsProvider::new(
            &client,
            "fixture key",
            WsfJsonTimeout::from_number(2_500.0),
        );
        let mut future = bridge.fetch_vessel_locations();
        assert!(poll_bridge(future.as_mut()).is_pending());
        assert_eq!(starts.get(), 1);
        assert_eq!(client.pending_requests(), 1);
        ready.set(true);
        let Poll::Ready(outcome) = poll_bridge(future.as_mut()) else {
            panic!("released request must settle")
        };
        assert!(matches!(
            outcome.expect("valid source").outcome(),
            WsfVesselLocationsOutcome::Value(Some(values)) if values.is_empty()
        ));
        drop(future);
        assert_eq!(client.pending_requests(), 0);
    }

    struct RejectAdmission;

    impl WsfJobJsonRequestAdmission for RejectAdmission {
        /// Reject the exact vessel endpoint before provider or transport mutation.
        fn admit_request(
            &self,
            endpoint: &WsfJobJsonEndpoint,
        ) -> Result<(), WsfJobJsonAdmissionError> {
            assert_eq!(endpoint, &WsfJobJsonEndpoint::VesselLocations);
            Err(WsfJobJsonAdmissionError::OwnerEpochChanged)
        }
    }

    /// Preserve rejected admission evidence without allocating a receipt or starting transport.
    #[test]
    fn rejected_admission_starts_no_vessel_request() {
        let mut parser = Parser { document: None };
        let (mut transport, _, starts) = transport(Script::Timeout, true);
        let mut provider = WsfJobJsonProvider::new();
        let admission = RejectAdmission;
        let client = WsfJobJsonAsyncClient::new_admitted(
            &mut provider,
            &mut transport,
            &mut parser,
            &admission,
        );
        let mut bridge = WsfVesselLocationsProvider::new(
            &client,
            "fixture key",
            WsfJsonTimeout::from_number(2_500.0),
        );
        let mut future = bridge.fetch_vessel_locations();
        let Poll::Ready(Err(WsfVesselLocationsLocalFailure::Admission { endpoint, source })) =
            poll_bridge(future.as_mut())
        else {
            panic!("stale admission must reject before transport")
        };
        assert_eq!(endpoint, WsfJobJsonEndpoint::VesselLocations);
        assert_eq!(source, WsfJobJsonAdmissionError::OwnerEpochChanged);
        assert_eq!(starts.get(), 0);
        assert_eq!(client.pending_requests(), 0);
    }

    /// Treat definite local transport refusal as one provider-unavailable start outcome.
    #[test]
    fn definite_refusal_is_unavailable_without_retry() {
        let mut parser = Parser { document: None };
        let (mut transport, _, starts) = transport(Script::Refuse, true);
        let mut provider = WsfJobJsonProvider::new();
        let completion =
            run_ready(&mut provider, &mut transport, &mut parser).expect("refusal outcome");
        assert_eq!(starts.get(), 1);
        assert!(matches!(
            completion.outcome(),
            WsfVesselLocationsOutcome::Unavailable {
                failure: Some(WsfVesselLocationsSourceFailure::Start(
                    WsfJsonStartError::Transport("refused")
                ))
            }
        ));
        assert!(completion.status().offline());
        assert_eq!(provider.pending_requests(), 0);
    }

    struct CommonTransport {
        receipt: Option<WsfJobJsonReceipt>,
    }

    impl WsfJobJsonTransport for CommonTransport {
        type Error = &'static str;

        /// Retain one common receipt for the wrong-endpoint fixture.
        fn start_wsf_job_json(
            &mut self,
            _request: WsfJsonRequest,
            receipt: WsfJobJsonReceipt,
        ) -> Result<(), WsfJobJsonTransportRejection<Self::Error>> {
            self.receipt = Some(receipt);
            Ok(())
        }
    }

    /// Reject a real completion from another closed endpoint without losing its context.
    #[test]
    fn wrong_endpoint_retains_the_common_completion() {
        let mut provider = WsfJobJsonProvider::new();
        let mut transport = CommonTransport { receipt: None };
        let start = provider
            .start(
                &mut transport,
                WsfJobJsonEndpoint::Capacity,
                "fixture key",
                WsfJsonTimeout::from_number(2_500.0),
            )
            .expect("capacity starts");
        assert!(matches!(start, WsfJobJsonStartOutcome::Started(_)));
        let headers = provider
            .deliver_headers(
                transport.receipt.take().expect("capacity receipt"),
                WsfJsonDelivery::<&'static str>::Response { status: 200 },
            )
            .expect("capacity headers");
        let WsfJobJsonHeaderOutcome::Body(receipt) = headers else {
            panic!("capacity body")
        };
        let mut json = Fixture::default();
        let root = json.array();
        let mut parser = Parser {
            document: Some((json, root)),
        };
        let completion = provider
            .deliver_body(
                receipt,
                WsfJsonBodyDelivery::<&'static str>::Bytes,
                || b"[]",
                &mut parser,
            )
            .expect("capacity completion");
        let mismatch =
            finish_wsf_vessel_locations(&provider, completion).expect_err("wrong endpoint");
        assert_eq!(
            mismatch.completion().endpoint(),
            &WsfJobJsonEndpoint::Capacity
        );
        assert!(matches!(
            mismatch.completion().outcome(),
            WsfJobJsonOutcome::Value(WsfJobJsonValue::Capacity(Some(values)))
                if values.is_empty()
        ));
        assert_eq!(provider.pending_requests(), 0);
    }
}
