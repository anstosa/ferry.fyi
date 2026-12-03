//! Narrow the shared asynchronous WSF JSON provider into capacity refresh input.

use std::{future::Future, pin::Pin};

use super::{
    wsf_capacity_refresh::WsfCapacityTerminal,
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
};

#[cfg(test)]
use super::wsf_job_json_async_provider::{WsfJobJsonAdmissionError, WsfJobJsonRequestAdmission};

/// Preserve valid capacity data, provider unavailability, and invalid shape separately.
#[derive(Debug, PartialEq)]
pub enum WsfCapacityOutcome<F> {
    Value(Option<Vec<WsfCapacityTerminal>>),
    Unavailable { failure: Option<F> },
    InvalidShape(WsfJsonShapeError),
}

/// Carry one terminal capacity outcome with the shared provider status it produced.
#[derive(Debug, PartialEq)]
pub struct WsfCapacityCompletion<F> {
    status: WsfJsonStatus,
    outcome: WsfCapacityOutcome<F>,
}

impl<F> WsfCapacityCompletion<F> {
    /// Return the common provider status sampled after terminal receipt delivery.
    pub const fn status(&self) -> WsfJsonStatus {
        self.status
    }

    /// Borrow the exact value, unavailable evidence, or invalid decoded shape.
    pub const fn outcome(&self) -> &WsfCapacityOutcome<F> {
        &self.outcome
    }

    /// Return the terminal status and typed capacity outcome.
    pub fn into_parts(self) -> (WsfJsonStatus, WsfCapacityOutcome<F>) {
        (self.status, self.outcome)
    }
}

/// Retain a common completion that did not belong to the capacity request.
#[derive(Debug, PartialEq)]
pub struct WsfCapacityCompletionMismatch<F> {
    status: WsfJsonStatus,
    completion: Box<WsfJobJsonCompletion<F>>,
}

impl<F> WsfCapacityCompletionMismatch<F> {
    /// Return the status sampled beside the rejected completion.
    pub const fn status(&self) -> WsfJsonStatus {
        self.status
    }

    /// Borrow the endpoint-bound completion without discarding evidence.
    pub const fn completion(&self) -> &WsfJobJsonCompletion<F> {
        &self.completion
    }

    /// Return status and rejected completion custody.
    pub fn into_parts(self) -> (WsfJsonStatus, Box<WsfJobJsonCompletion<F>>) {
        (self.status, self.completion)
    }
}

/// Preserve body-stage source evidence without retaining response bytes.
pub type WsfCapacityBodyFailure<E, D> = WsfJobJsonAsyncBodyFailure<E, D>;
/// Preserve the exact common-provider phase that made capacity unavailable.
pub type WsfCapacitySourceFailure<E, D> = WsfJobJsonAsyncSourceFailure<E, D>;
/// Return one terminal body event from an injected no-retry transport future.
pub type WsfCapacityBodyDelivery<E> = WsfJobJsonAsyncBodyDelivery<E>;
/// Return capacity headers separately from the owned body future.
pub type WsfCapacityHeaderDelivery<E, B> = WsfJobJsonAsyncHeaderDelivery<E, B>;

/// Name definite local capacity bridge failures while retaining rejected receipts.
#[derive(Debug)]
pub enum WsfCapacityLocalFailure {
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

/// Bind capacity endpoint selection to one shared asynchronous provider client.
pub struct WsfCapacityProvider<'a, 'owner, T, P> {
    client: &'a WsfJobJsonAsyncClient<'owner, T, P>,
    access_code: &'a str,
    timeout: WsfJsonTimeout,
}

impl<'a, 'owner, T, P> WsfCapacityProvider<'a, 'owner, T, P> {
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

/// Narrow one actual common-provider completion without replacing its endpoint.
pub fn finish_wsf_capacity<F>(
    provider: &WsfJobJsonProvider,
    completion: WsfJobJsonCompletion<F>,
) -> Result<WsfCapacityCompletion<F>, WsfCapacityCompletionMismatch<F>> {
    narrow_wsf_capacity(provider.status(), completion)
}

/// Narrow one capacity completion using a status snapshot from its owning shared client.
fn narrow_wsf_capacity<F>(
    status: WsfJsonStatus,
    completion: WsfJobJsonCompletion<F>,
) -> Result<WsfCapacityCompletion<F>, WsfCapacityCompletionMismatch<F>> {
    let belongs_to_capacity = matches!(
        (completion.endpoint(), completion.outcome()),
        (
            WsfJobJsonEndpoint::Capacity,
            WsfJobJsonOutcome::Value(WsfJobJsonValue::Capacity(_))
                | WsfJobJsonOutcome::Unavailable {
                    fallback: WsfJobJsonValue::Capacity(None),
                    ..
                }
                | WsfJobJsonOutcome::InvalidShape(_)
        )
    );
    // reject a foreign endpoint or impossible fallback without dropping evidence
    if !belongs_to_capacity {
        return Err(WsfCapacityCompletionMismatch {
            status,
            completion: Box::new(completion),
        });
    }
    let (_, outcome) = completion.into_parts();
    let outcome = match outcome {
        WsfJobJsonOutcome::Value(WsfJobJsonValue::Capacity(value)) => {
            WsfCapacityOutcome::Value(value)
        }
        WsfJobJsonOutcome::Unavailable { failure, .. } => WsfCapacityOutcome::Unavailable {
            failure: Some(failure),
        },
        WsfJobJsonOutcome::InvalidShape(source) => WsfCapacityOutcome::InvalidShape(source),
        _ => unreachable!("capacity completion was validated before consumption"),
    };
    Ok(WsfCapacityCompletion { status, outcome })
}

/// Supply one no-retry asynchronous capacity request to the refresh actor.
pub trait WsfCapacityAsyncProvider {
    type LocalFailure;
    type SourceFailure;
    type Request<'a>: Future<
        Output = Result<WsfCapacityCompletion<Self::SourceFailure>, Self::LocalFailure>,
    >
    where
        Self: 'a;

    /// Start exactly one common-provider request and settle its receipt once.
    fn fetch_capacity(&mut self) -> Self::Request<'_>;
}

impl<T, P> WsfCapacityAsyncProvider for WsfCapacityProvider<'_, '_, T, P>
where
    T: WsfJobJsonAsyncTransport,
    P: super::wsf_job_json_provider::WsfJobJsonParser,
    P::Error: 'static,
{
    type LocalFailure = WsfCapacityLocalFailure;
    type SourceFailure = WsfCapacitySourceFailure<T::Error, P::Error>;
    type Request<'a>
        = Pin<
        Box<
            dyn Future<
                    Output = Result<WsfCapacityCompletion<Self::SourceFailure>, Self::LocalFailure>,
                > + 'a,
        >,
    >
    where
        Self: 'a;

    /// Run one common-provider lifecycle without retrying a terminal outcome.
    fn fetch_capacity(&mut self) -> Self::Request<'_> {
        Box::pin(fetch_capacity(self.client, self.access_code, self.timeout))
    }
}

/// Bind the closed Capacity endpoint to the shared asynchronous lifecycle.
async fn fetch_capacity<T, P>(
    client: &WsfJobJsonAsyncClient<'_, T, P>,
    access_code: &str,
    timeout: WsfJsonTimeout,
) -> Result<
    WsfCapacityCompletion<WsfCapacitySourceFailure<T::Error, P::Error>>,
    WsfCapacityLocalFailure,
>
where
    T: WsfJobJsonAsyncTransport,
    P: super::wsf_job_json_provider::WsfJobJsonParser,
{
    let completion = client
        .fetch(WsfJobJsonEndpoint::Capacity, access_code, timeout)
        .await
        .map_err(|failure| match failure {
            WsfJobJsonAsyncLocalFailure::Admission { endpoint, source } => {
                WsfCapacityLocalFailure::Admission { endpoint, source }
            }
            WsfJobJsonAsyncLocalFailure::Start(source) => WsfCapacityLocalFailure::Start(source),
            WsfJobJsonAsyncLocalFailure::HeaderDelivery(source) => {
                WsfCapacityLocalFailure::HeaderDelivery(source)
            }
            WsfJobJsonAsyncLocalFailure::BodyDelivery(source) => {
                WsfCapacityLocalFailure::BodyDelivery(source)
            }
        })?;
    narrow_wsf_capacity(client.status(), completion).map_err(|mismatch| {
        let (status, completion) = mismatch.into_parts();
        let (endpoint, _) = (*completion).into_parts();
        WsfCapacityLocalFailure::UnexpectedCompletion { status, endpoint }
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
        },
        wsf_json_shape::{WsfJsonActual, WsfJsonExpected},
    };

    #[derive(Clone, Copy)]
    struct Node(usize);

    enum Value {
        Null,
        Array,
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
    }

    impl Json for Fixture {
        type Node = Node;

        /// Return one scripted decoded kind.
        fn kind(&self, node: Self::Node) -> Kind<'_> {
            match &self.values[node.0] {
                Value::Null => Kind::Null,
                Value::Array => Kind::Array,
                Value::Object(_) => Kind::Object,
            }
        }

        /// Read one scripted own object field.
        fn field(&self, node: Self::Node, name: &str) -> Option<Self::Node> {
            match &self.values[node.0] {
                Value::Object(fields) => fields.get(name).copied(),
                Value::Null | Value::Array => None,
            }
        }

        /// Return the empty scripted array length.
        fn array_len(&self, node: Self::Node) -> Option<usize> {
            matches!(self.values[node.0], Value::Array).then_some(0)
        }

        /// Empty arrays never expose an item.
        fn array_item(&self, _node: Self::Node, _index: usize) -> Option<Self::Node> {
            None
        }
    }

    struct Parser {
        document: Option<(Fixture, Node)>,
    }

    impl WsfJobJsonParser for Parser {
        type Error = &'static str;
        type Node = Node;
        type View<'body> = Fixture;

        /// Return one syntax-valid fixture document.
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
    }

    struct RequestFuture {
        ready: Rc<Cell<bool>>,
        delivery: Option<
            WsfCapacityHeaderDelivery<&'static str, Ready<WsfCapacityBodyDelivery<&'static str>>>,
        >,
    }

    impl Future for RequestFuture {
        type Output =
            WsfCapacityHeaderDelivery<&'static str, Ready<WsfCapacityBodyDelivery<&'static str>>>;

        /// Retain the accepted receipt until the fixture releases a terminal event.
        fn poll(mut self: Pin<&mut Self>, _context: &mut Context<'_>) -> Poll<Self::Output> {
            // keep provider custody while the synthetic physical request is pending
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
    }

    impl WsfJobJsonAsyncTransport for Transport {
        type Error = &'static str;
        type BodyFuture = Ready<WsfCapacityBodyDelivery<Self::Error>>;
        type RequestFuture = RequestFuture;

        /// Capture the exact closed Capacity request and return its owned future.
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
                "https://www.wsdot.wa.gov/ferries/api/terminals/rest/terminalsailingspace?apiaccesscode=[redacted]"
            );
            let delivery = match self.script.take().expect("one request script") {
                Script::Response { status, body } => WsfCapacityHeaderDelivery::Response {
                    status,
                    body: ready(WsfCapacityBodyDelivery::Bytes(body)),
                },
                Script::Timeout => WsfCapacityHeaderDelivery::Timeout,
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

    /// Complete one ready capacity bridge.
    fn run_ready(
        provider: &mut WsfJobJsonProvider,
        transport: &mut Transport,
        parser: &mut Parser,
    ) -> Result<
        WsfCapacityCompletion<WsfCapacitySourceFailure<&'static str, &'static str>>,
        WsfCapacityLocalFailure,
    > {
        let client = WsfJobJsonAsyncClient::new(provider, transport, parser);
        let mut bridge =
            WsfCapacityProvider::new(&client, "fixture key", WsfJsonTimeout::from_number(2_500.0));
        let mut future = bridge.fetch_capacity();
        match poll_bridge(future.as_mut()) {
            Poll::Ready(outcome) => outcome,
            Poll::Pending => panic!("ready fixture remained pending"),
        }
    }

    /// Preserve valid empty capacity data and exact terminal receipt context.
    #[test]
    fn valid_response_preserves_status_and_receipt_context() {
        let mut json = Fixture::default();
        let root = json.push(Value::Array);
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
        let completion = run_ready(&mut provider, &mut transport, &mut parser).expect("valid");
        assert_eq!(starts.get(), 1);
        assert!(!completion.status().offline());
        assert!(matches!(
            completion.outcome(),
            WsfCapacityOutcome::Value(Some(values)) if values.is_empty()
        ));
        assert_eq!(provider.pending_requests(), 0);
    }

    /// Preserve decoded falsey input as a valid no-response value.
    #[test]
    fn falsey_response_is_value_none() {
        let mut json = Fixture::default();
        let root = json.push(Value::Null);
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
        let completion = run_ready(&mut provider, &mut transport, &mut parser).expect("falsey");
        assert!(matches!(
            completion.outcome(),
            WsfCapacityOutcome::Value(None)
        ));
        assert!(!completion.status().offline());
    }

    /// Preserve a terminal timeout as unavailable without retry.
    #[test]
    fn unavailable_timeout_is_typed_and_not_retried() {
        let mut parser = Parser { document: None };
        let (mut transport, _, starts) = transport(Script::Timeout, true);
        let mut provider = WsfJobJsonProvider::new();
        let completion = run_ready(&mut provider, &mut transport, &mut parser).expect("timeout");
        assert_eq!(starts.get(), 1);
        assert!(completion.status().offline());
        assert!(matches!(
            completion.outcome(),
            WsfCapacityOutcome::Unavailable {
                failure: Some(WsfCapacitySourceFailure::Header(
                    WsfJsonHeaderFailure::Timeout
                ))
            }
        ));
        assert_eq!(provider.pending_requests(), 0);
    }

    /// Keep valid JSON with invalid capacity shape separate from unavailability.
    #[test]
    fn decoded_shape_failure_stays_distinct_and_online() {
        let mut json = Fixture::default();
        let root = json.push(Value::Object(HashMap::new()));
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
        let completion = run_ready(&mut provider, &mut transport, &mut parser).expect("shape");
        assert!(!completion.status().offline());
        assert!(matches!(
            completion.outcome(),
            WsfCapacityOutcome::InvalidShape(WsfJsonShapeError {
                path,
                expected: WsfJsonExpected::Array,
                actual: WsfJsonActual::Object,
            }) if path == "$"
        ));
    }

    /// Keep an accepted receipt pending until its actor-owned future settles.
    #[test]
    fn pending_request_reaches_terminal_receipt() {
        let mut json = Fixture::default();
        let root = json.push(Value::Array);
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
        let mut bridge =
            WsfCapacityProvider::new(&client, "fixture key", WsfJsonTimeout::from_number(2_500.0));
        let mut future = bridge.fetch_capacity();
        assert!(poll_bridge(future.as_mut()).is_pending());
        assert_eq!(starts.get(), 1);
        assert_eq!(client.pending_requests(), 1);
        ready.set(true);
        let Poll::Ready(outcome) = poll_bridge(future.as_mut()) else {
            panic!("released request must settle")
        };
        assert!(matches!(
            outcome.expect("valid").outcome(),
            WsfCapacityOutcome::Value(Some(values)) if values.is_empty()
        ));
        drop(future);
        assert_eq!(client.pending_requests(), 0);
    }

    struct RejectAdmission;

    impl WsfJobJsonRequestAdmission for RejectAdmission {
        /// Reject the exact capacity endpoint before provider or transport mutation.
        fn admit_request(
            &self,
            endpoint: &WsfJobJsonEndpoint,
        ) -> Result<(), WsfJobJsonAdmissionError> {
            assert_eq!(endpoint, &WsfJobJsonEndpoint::Capacity);
            Err(WsfJobJsonAdmissionError::OperationClosed)
        }
    }

    /// Preserve rejected admission evidence without allocating a receipt or starting transport.
    #[test]
    fn rejected_admission_starts_no_capacity_request() {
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
        let mut bridge =
            WsfCapacityProvider::new(&client, "fixture key", WsfJsonTimeout::from_number(2_500.0));
        let mut future = bridge.fetch_capacity();
        let Poll::Ready(Err(WsfCapacityLocalFailure::Admission { endpoint, source })) =
            poll_bridge(future.as_mut())
        else {
            panic!("closed admission must reject before transport")
        };
        assert_eq!(endpoint, WsfJobJsonEndpoint::Capacity);
        assert_eq!(source, WsfJobJsonAdmissionError::OperationClosed);
        assert_eq!(starts.get(), 0);
        assert_eq!(client.pending_requests(), 0);
    }

    struct CommonTransport {
        receipt: Option<WsfJobJsonReceipt>,
    }

    impl WsfJobJsonTransport for CommonTransport {
        type Error = &'static str;

        /// Retain one receipt for the wrong-endpoint fixture.
        fn start_wsf_job_json(
            &mut self,
            _request: WsfJsonRequest,
            receipt: WsfJobJsonReceipt,
        ) -> Result<(), WsfJobJsonTransportRejection<Self::Error>> {
            self.receipt = Some(receipt);
            Ok(())
        }
    }

    /// Reject another closed endpoint without losing its completion context.
    #[test]
    fn wrong_endpoint_retains_common_completion() {
        let mut provider = WsfJobJsonProvider::new();
        let mut transport = CommonTransport { receipt: None };
        let start = provider
            .start(
                &mut transport,
                WsfJobJsonEndpoint::VesselLocations,
                "fixture key",
                WsfJsonTimeout::from_number(2_500.0),
            )
            .expect("vessel starts");
        assert!(matches!(start, WsfJobJsonStartOutcome::Started(_)));
        let headers = provider
            .deliver_headers(
                transport.receipt.take().expect("vessel receipt"),
                WsfJsonDelivery::<&'static str>::Response { status: 200 },
            )
            .expect("vessel headers");
        let WsfJobJsonHeaderOutcome::Body(receipt) = headers else {
            panic!("vessel body")
        };
        let mut json = Fixture::default();
        let root = json.push(Value::Array);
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
            .expect("vessel completion");
        let mismatch = finish_wsf_capacity(&provider, completion).expect_err("wrong endpoint");
        assert_eq!(
            mismatch.completion().endpoint(),
            &WsfJobJsonEndpoint::VesselLocations
        );
        assert_eq!(provider.pending_requests(), 0);
    }
}
