//! Own one shared asynchronous start, header, and body lifecycle for held WSF jobs.

use std::{cell::RefCell, future::Future};

use super::{
    wsf_job_json_provider::{
        WsfJobJsonBodyReceipt, WsfJobJsonCompletion, WsfJobJsonDeliveryRejection,
        WsfJobJsonEndpoint, WsfJobJsonHeaderOutcome, WsfJobJsonProvider, WsfJobJsonReceipt,
        WsfJobJsonStartFailure, WsfJobJsonStartOutcome, WsfJobJsonTransport,
        WsfJobJsonTransportRejection,
    },
    wsf_json_provider::{
        WsfJsonBodyDelivery, WsfJsonDelivery, WsfJsonFailure, WsfJsonHeaderFailure, WsfJsonRequest,
        WsfJsonStartError, WsfJsonStatus, WsfJsonTimeout,
    },
};

/// Preserve response bytes and definite transport terminal events without retrying.
#[derive(Debug, Eq, PartialEq)]
pub enum WsfJobJsonAsyncBodyDelivery<E> {
    Bytes(Vec<u8>),
    Timeout,
    Body(E),
}

/// Return headers separately so shared offline status changes before the awaited body.
pub enum WsfJobJsonAsyncHeaderDelivery<E, B> {
    Transport(E),
    Timeout,
    Response { status: u16, body: B },
}

/// Preserve body-stage provider evidence without retaining borrowed response bytes.
#[derive(Eq, PartialEq)]
pub enum WsfJobJsonAsyncBodyFailure<E, D> {
    Transport(E),
    Timeout,
    Body(E),
    Http { status: u16, body_len: usize },
    Decode(D),
}

impl<E: std::fmt::Debug, D: std::fmt::Debug> std::fmt::Debug for WsfJobJsonAsyncBodyFailure<E, D> {
    /// Redact response bytes while retaining typed status and length evidence.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Transport(source) => formatter.debug_tuple("Transport").field(source).finish(),
            Self::Timeout => formatter.write_str("Timeout"),
            Self::Body(source) => formatter.debug_tuple("Body").field(source).finish(),
            Self::Http { status, body_len } => formatter
                .debug_struct("Http")
                .field("status", status)
                .field("body_len", body_len)
                .finish(),
            Self::Decode(source) => formatter.debug_tuple("Decode").field(source).finish(),
        }
    }
}

/// Preserve the common-provider phase that made one source unavailable.
#[derive(Debug, Eq, PartialEq)]
pub enum WsfJobJsonAsyncSourceFailure<E, D> {
    Start(WsfJsonStartError<E>),
    Header(WsfJsonHeaderFailure<E>),
    Body(WsfJobJsonAsyncBodyFailure<E, D>),
}

/// Preserve one settled common-provider result without repeating its nested type.
pub type WsfJobJsonAsyncResult<E, D> =
    Result<WsfJobJsonCompletion<WsfJobJsonAsyncSourceFailure<E, D>>, WsfJobJsonAsyncLocalFailure>;

/// Preserve the operation and scheduler boundary that rejected new physical work.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfJobJsonAdmissionError {
    OperationClosed,
    OwnerUnavailable,
    OwnerEpochChanged,
}

/// Revalidate the current operation before every physical request, including refills.
pub trait WsfJobJsonRequestAdmission {
    /// Admit only this immediate endpoint start under the current operation authority.
    fn admit_request(&self, endpoint: &WsfJobJsonEndpoint) -> Result<(), WsfJobJsonAdmissionError>;
}

/// Name definite local lifecycle failures while retaining rejected receipt custody.
#[derive(Debug)]
pub enum WsfJobJsonAsyncLocalFailure {
    Admission {
        endpoint: WsfJobJsonEndpoint,
        source: WsfJobJsonAdmissionError,
    },
    Start(WsfJobJsonStartFailure),
    HeaderDelivery(WsfJobJsonDeliveryRejection<WsfJobJsonReceipt>),
    BodyDelivery(WsfJobJsonDeliveryRejection<WsfJobJsonBodyReceipt>),
}

/// Start one physical attempt and return owned futures for its header and body lifecycle.
///
/// After this port accepts a request, its supervisor must poll the bridge to terminal receipt
/// delivery. Forced teardown must retire the provider actor because no fake cancellation outcome
/// is synthesized.
pub trait WsfJobJsonAsyncTransport {
    type Error: 'static;
    type BodyFuture: Future<Output = WsfJobJsonAsyncBodyDelivery<Self::Error>>;
    type RequestFuture: Future<
        Output = WsfJobJsonAsyncHeaderDelivery<Self::Error, Self::BodyFuture>,
    >;

    /// Accept the endpoint-closed request or refuse it before physical handoff.
    fn start_wsf_job_json_request(
        &mut self,
        request: WsfJsonRequest,
    ) -> Result<Self::RequestFuture, Self::Error>;
}

struct StartTransport<'a, T: WsfJobJsonAsyncTransport> {
    transport: &'a mut T,
    accepted: Option<(T::RequestFuture, WsfJobJsonReceipt)>,
}

impl<T: WsfJobJsonAsyncTransport> WsfJobJsonTransport for StartTransport<'_, T> {
    type Error = T::Error;

    /// Couple physical future custody to the receipt allocated by the common provider.
    fn start_wsf_job_json(
        &mut self,
        request: WsfJsonRequest,
        receipt: WsfJobJsonReceipt,
    ) -> Result<(), WsfJobJsonTransportRejection<Self::Error>> {
        match self.transport.start_wsf_job_json_request(request) {
            Ok(request) => {
                self.accepted = Some((request, receipt));
                Ok(())
            }
            Err(source) => Err(WsfJobJsonTransportRejection::new(source, receipt)),
        }
    }
}

enum StartedRequest<R, F> {
    Pending(R, WsfJobJsonReceipt),
    Completed(WsfJobJsonCompletion<F>),
}

/// Share one provider, transport, and parser across independently pending job futures.
pub struct WsfJobJsonAsyncClient<'a, T, P> {
    admission: Option<&'a dyn WsfJobJsonRequestAdmission>,
    provider: RefCell<&'a mut WsfJobJsonProvider>,
    transport: RefCell<&'a mut T>,
    parser: RefCell<&'a mut P>,
}

impl<'a, T, P> WsfJobJsonAsyncClient<'a, T, P> {
    /// Group held or explicitly non-operation-owned clients without allocating another provider.
    pub fn new(
        provider: &'a mut WsfJobJsonProvider,
        transport: &'a mut T,
        parser: &'a mut P,
    ) -> Self {
        Self {
            admission: None,
            provider: RefCell::new(provider),
            transport: RefCell::new(transport),
            parser: RefCell::new(parser),
        }
    }

    /// Bind the actual operation admission authority for every new physical request.
    pub fn new_admitted(
        provider: &'a mut WsfJobJsonProvider,
        transport: &'a mut T,
        parser: &'a mut P,
        admission: &'a dyn WsfJobJsonRequestAdmission,
    ) -> Self {
        Self {
            admission: Some(admission),
            provider: RefCell::new(provider),
            transport: RefCell::new(transport),
            parser: RefCell::new(parser),
        }
    }

    /// Revalidate authority without starting provider work for an outer stage boundary.
    pub fn admit_request(
        &self,
        endpoint: &WsfJobJsonEndpoint,
    ) -> Result<(), WsfJobJsonAdmissionError> {
        match self.admission {
            Some(admission) => admission.admit_request(endpoint),
            None => Ok(()),
        }
    }

    /// Snapshot the common provider status outside any in-flight transition borrow.
    pub fn status(&self) -> WsfJsonStatus {
        self.provider.borrow().status()
    }

    /// Mutate core readiness without requiring exclusive access to pending fetch futures.
    pub fn set_core_ready(&self, ready: bool) {
        self.provider.borrow_mut().set_core_ready(ready);
    }

    /// Mutate warming state without requiring exclusive access to pending fetch futures.
    pub fn set_warming(&self, warming: bool) {
        self.provider.borrow_mut().set_warming(warming);
    }

    /// Return every shared request still awaiting headers or a terminal body event.
    pub fn pending_requests(&self) -> usize {
        self.provider.borrow().pending_requests()
    }
}

impl<T, P> WsfJobJsonAsyncClient<'_, T, P>
where
    T: WsfJobJsonAsyncTransport,
    P: super::wsf_job_json_provider::WsfJobJsonParser,
{
    /// Run one endpoint lifecycle while releasing every mutable owner borrow before await.
    pub async fn fetch(
        &self,
        endpoint: WsfJobJsonEndpoint,
        access_code: &str,
        timeout: WsfJsonTimeout,
    ) -> Result<
        WsfJobJsonCompletion<WsfJobJsonAsyncSourceFailure<T::Error, P::Error>>,
        WsfJobJsonAsyncLocalFailure,
    > {
        self.start(endpoint, access_code, timeout).await
    }

    /// Initiate a physical request now and return its retained settlement future.
    #[must_use = "an accepted provider request must be supervised to terminal settlement"]
    pub fn start(
        &self,
        endpoint: WsfJobJsonEndpoint,
        access_code: &str,
        timeout: WsfJsonTimeout,
    ) -> impl Future<Output = WsfJobJsonAsyncResult<T::Error, P::Error>> {
        // reject a closed operation before provider status, receipts or physical transport change
        let started = if let Err(source) = self.admit_request(&endpoint) {
            Err(WsfJobJsonAsyncLocalFailure::Admission { endpoint, source })
        } else {
            let mut provider = self.provider.borrow_mut();
            let mut transport = self.transport.borrow_mut();
            let mut start_transport = StartTransport {
                transport: &mut **transport,
                accepted: None,
            };
            match provider.start(&mut start_transport, endpoint, access_code, timeout) {
                Err(source) => Err(WsfJobJsonAsyncLocalFailure::Start(source)),
                Ok(WsfJobJsonStartOutcome::Unavailable(completion)) => {
                    Ok(StartedRequest::Completed(
                        completion.map_failure(WsfJobJsonAsyncSourceFailure::Start),
                    ))
                }
                Ok(WsfJobJsonStartOutcome::Started(_)) => {
                    let (request, receipt) = start_transport
                        .accepted
                        .take()
                        .expect("accepted start retains its matching request future and receipt");
                    Ok(StartedRequest::Pending(request, receipt))
                }
            }
        };
        async move {
            let (request, receipt) = match started? {
                StartedRequest::Completed(completion) => return Ok(completion),
                StartedRequest::Pending(request, receipt) => (request, receipt),
            };
            let (receipt, body) = match request.await {
                WsfJobJsonAsyncHeaderDelivery::Transport(source) => {
                    let completion = self
                        .provider
                        .borrow_mut()
                        .deliver_headers(receipt, WsfJsonDelivery::Transport(source))
                        .map_err(WsfJobJsonAsyncLocalFailure::HeaderDelivery)?;
                    let WsfJobJsonHeaderOutcome::Completion(completion) = completion else {
                        unreachable!("terminal transport delivery cannot admit a body")
                    };
                    return Ok(completion.map_failure(WsfJobJsonAsyncSourceFailure::Header));
                }
                WsfJobJsonAsyncHeaderDelivery::Timeout => {
                    let completion = self
                        .provider
                        .borrow_mut()
                        .deliver_headers(receipt, WsfJsonDelivery::<T::Error>::Timeout)
                        .map_err(WsfJobJsonAsyncLocalFailure::HeaderDelivery)?;
                    let WsfJobJsonHeaderOutcome::Completion(completion) = completion else {
                        unreachable!("terminal timeout delivery cannot admit a body")
                    };
                    return Ok(completion.map_failure(WsfJobJsonAsyncSourceFailure::Header));
                }
                WsfJobJsonAsyncHeaderDelivery::Response { status, body } => {
                    let outcome = self
                        .provider
                        .borrow_mut()
                        .deliver_headers(receipt, WsfJsonDelivery::<T::Error>::Response { status })
                        .map_err(WsfJobJsonAsyncLocalFailure::HeaderDelivery)?;
                    let WsfJobJsonHeaderOutcome::Body(receipt) = outcome else {
                        unreachable!("response headers retain body receipt custody")
                    };
                    (receipt, body)
                }
            };
            match body.await {
                WsfJobJsonAsyncBodyDelivery::Bytes(bytes) => {
                    let completion = self
                        .provider
                        .borrow_mut()
                        .deliver_body(
                            receipt,
                            WsfJsonBodyDelivery::<T::Error>::Bytes,
                            || bytes.as_slice(),
                            &mut **self.parser.borrow_mut(),
                        )
                        .map_err(WsfJobJsonAsyncLocalFailure::BodyDelivery)?;
                    Ok(completion.map_failure(|failure| {
                        WsfJobJsonAsyncSourceFailure::Body(own_body_failure(failure))
                    }))
                }
                WsfJobJsonAsyncBodyDelivery::Timeout => {
                    let completion = self
                        .provider
                        .borrow_mut()
                        .deliver_body(
                            receipt,
                            WsfJsonBodyDelivery::<T::Error>::Timeout,
                            || &[],
                            &mut **self.parser.borrow_mut(),
                        )
                        .map_err(WsfJobJsonAsyncLocalFailure::BodyDelivery)?;
                    Ok(completion.map_failure(|failure| {
                        WsfJobJsonAsyncSourceFailure::Body(own_body_failure(failure))
                    }))
                }
                WsfJobJsonAsyncBodyDelivery::Body(source) => {
                    let completion = self
                        .provider
                        .borrow_mut()
                        .deliver_body(
                            receipt,
                            WsfJsonBodyDelivery::Body(source),
                            || &[],
                            &mut **self.parser.borrow_mut(),
                        )
                        .map_err(WsfJobJsonAsyncLocalFailure::BodyDelivery)?;
                    Ok(completion.map_failure(|failure| {
                        WsfJobJsonAsyncSourceFailure::Body(own_body_failure(failure))
                    }))
                }
            }
        }
    }
}

/// Run one endpoint-bound common-provider lifecycle without retrying a terminal outcome.
// the standalone lifecycle fixture is the only unguarded convenience caller
#[cfg(test)]
pub(super) async fn fetch_wsf_job_json<T, P>(
    provider: &mut WsfJobJsonProvider,
    transport: &mut T,
    parser: &mut P,
    endpoint: WsfJobJsonEndpoint,
    access_code: &str,
    timeout: WsfJsonTimeout,
) -> Result<
    WsfJobJsonCompletion<WsfJobJsonAsyncSourceFailure<T::Error, P::Error>>,
    WsfJobJsonAsyncLocalFailure,
>
where
    T: WsfJobJsonAsyncTransport,
    P: super::wsf_job_json_provider::WsfJobJsonParser,
{
    WsfJobJsonAsyncClient::new(provider, transport, parser)
        .fetch(endpoint, access_code, timeout)
        .await
}

/// Own a borrowed HTTP failure before its transport future storage is released.
fn own_body_failure<E, D>(failure: WsfJsonFailure<'_, E, D>) -> WsfJobJsonAsyncBodyFailure<E, D> {
    match failure {
        WsfJsonFailure::Transport(source) => WsfJobJsonAsyncBodyFailure::Transport(source),
        WsfJsonFailure::Timeout => WsfJobJsonAsyncBodyFailure::Timeout,
        WsfJsonFailure::Body(source) => WsfJobJsonAsyncBodyFailure::Body(source),
        WsfJsonFailure::Http { status, body } => WsfJobJsonAsyncBodyFailure::Http {
            status,
            body_len: body.len(),
        },
        WsfJsonFailure::Decode(source) => WsfJobJsonAsyncBodyFailure::Decode(source),
    }
}

#[cfg(test)]
#[path = "wsf_job_json_async_provider_tests.rs"]
mod tests;
