//! Exercise concurrent endpoint reads through one shared asynchronous JSON client.

use super::*;
use crate::{
    wsf_job_json_provider::{
        WsfJobJsonDocument, WsfJobJsonOutcome, WsfJobJsonParser, WsfJobJsonValue,
    },
    wsf_json_provider::WsfJsonHeaderFailure,
};
use js_json_text::{Json, Kind};
use std::{
    cell::{Cell, RefCell},
    future::Future,
    pin::Pin,
    rc::Rc,
    task::{Context, Poll, Waker},
};

struct GateState<T> {
    value: Option<T>,
    waker: Option<Waker>,
}

struct Gate<T> {
    state: Rc<RefCell<GateState<T>>>,
}

struct GateResolver<T> {
    state: Rc<RefCell<GateState<T>>>,
}

/// Create one manually resolved future without an executor or timer.
fn pending_gate<T>() -> (Gate<T>, GateResolver<T>) {
    let state = Rc::new(RefCell::new(GateState {
        value: None,
        waker: None,
    }));
    (
        Gate {
            state: Rc::clone(&state),
        },
        GateResolver { state },
    )
}

impl<T> Future for Gate<T> {
    type Output = T;

    /// Retain the latest task wake authority until the fixture resolves.
    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let mut state = self.state.borrow_mut();
        // return a resolved value exactly once
        if let Some(value) = state.value.take() {
            return Poll::Ready(value);
        }
        state.waker = Some(context.waker().clone());
        Poll::Pending
    }
}

impl<T> GateResolver<T> {
    /// Resolve one pending gate and wake outside the fixture borrow.
    fn resolve(self, value: T) {
        let wake = {
            let mut state = self.state.borrow_mut();
            assert!(state.value.replace(value).is_none());
            state.waker.take()
        };
        // notify a task that already observed pending
        if let Some(wake) = wake {
            wake.wake();
        }
    }
}

type BodyFuture = Gate<WsfJobJsonAsyncBodyDelivery<&'static str>>;
type RequestFuture = Gate<WsfJobJsonAsyncHeaderDelivery<&'static str, BodyFuture>>;

struct RequestControl {
    body: Option<BodyFuture>,
    body_resolver: Option<GateResolver<WsfJobJsonAsyncBodyDelivery<&'static str>>>,
    header_resolver: Option<GateResolver<WsfJobJsonAsyncHeaderDelivery<&'static str, BodyFuture>>>,
    url: String,
}

struct Transport {
    controls: Rc<RefCell<Vec<RequestControl>>>,
    refuse: bool,
}

impl WsfJobJsonAsyncTransport for Transport {
    type Error = &'static str;
    type BodyFuture = BodyFuture;
    type RequestFuture = RequestFuture;

    /// Capture each exact source start and return independently controlled futures.
    fn start_wsf_job_json_request(
        &mut self,
        request: WsfJsonRequest,
    ) -> Result<Self::RequestFuture, Self::Error> {
        // preserve definite refusal before allocating fixture custody
        if self.refuse {
            return Err("refused");
        }
        let (body, body_resolver) = pending_gate();
        let (header, header_resolver) = pending_gate();
        self.controls.borrow_mut().push(RequestControl {
            body: Some(body),
            body_resolver: Some(body_resolver),
            header_resolver: Some(header_resolver),
            url: request.url().to_owned(),
        });
        Ok(header)
    }
}

#[derive(Clone, Copy)]
struct NullNode;

struct NullJson;

impl Json for NullJson {
    type Node = NullNode;

    /// Expose the single decoded fixture node as JSON null.
    fn kind(&self, _node: Self::Node) -> Kind<'_> {
        Kind::Null
    }

    /// Null has no object fields.
    fn field(&self, _node: Self::Node, _name: &str) -> Option<Self::Node> {
        None
    }

    /// Null has no array length.
    fn array_len(&self, _node: Self::Node) -> Option<usize> {
        None
    }

    /// Null has no array entries.
    fn array_item(&self, _node: Self::Node, _index: usize) -> Option<Self::Node> {
        None
    }
}

struct Parser {
    calls: Rc<Cell<usize>>,
}

impl WsfJobJsonParser for Parser {
    type Error = &'static str;
    type Node = NullNode;
    type View<'body> = NullJson;

    /// Decode the fixture body as one valid JSON null document.
    fn decode<'body>(
        &mut self,
        _bytes: &'body [u8],
    ) -> Result<WsfJobJsonDocument<Self::View<'body>>, Self::Error> {
        self.calls.set(self.calls.get() + 1);
        Ok(WsfJobJsonDocument::new(NullJson, NullNode))
    }
}

/// Poll one future exactly once with a stable inert waker.
fn poll_once<F: Future>(future: Pin<&mut F>) -> Poll<F::Output> {
    future.poll(&mut Context::from_waker(Waker::noop()))
}

/// Admit a response body for one captured request.
fn resolve_headers(controls: &Rc<RefCell<Vec<RequestControl>>>, index: usize, status: u16) {
    let (resolver, body) = {
        let mut controls = controls.borrow_mut();
        let request = &mut controls[index];
        (
            request.header_resolver.take().expect("header resolver"),
            request.body.take().expect("body future"),
        )
    };
    resolver.resolve(WsfJobJsonAsyncHeaderDelivery::Response { status, body });
}

/// Complete one captured response body after its headers are admitted.
fn resolve_body(
    controls: &Rc<RefCell<Vec<RequestControl>>>,
    index: usize,
    delivery: WsfJobJsonAsyncBodyDelivery<&'static str>,
) {
    let resolver = controls.borrow_mut()[index]
        .body_resolver
        .take()
        .expect("body resolver");
    resolver.resolve(delivery);
}

#[test]
fn shared_client_completes_two_pending_reads_in_reverse_order() {
    let controls = Rc::new(RefCell::new(Vec::new()));
    let calls = Rc::new(Cell::new(0));
    let mut provider = WsfJobJsonProvider::new();
    let mut transport = Transport {
        controls: Rc::clone(&controls),
        refuse: false,
    };
    let mut parser = Parser {
        calls: Rc::clone(&calls),
    };
    let client = WsfJobJsonAsyncClient::new(&mut provider, &mut transport, &mut parser);
    let timeout = WsfJsonTimeout::from_number(4_321.0);
    let mut cameras = Box::pin(client.start(WsfJobJsonEndpoint::Cameras, "fixture key", timeout));
    let mut vessels =
        Box::pin(client.start(WsfJobJsonEndpoint::VerboseVessels, "fixture key", timeout));

    // both physical requests begin before either settlement future is polled
    assert_eq!(client.pending_requests(), 2);
    assert_eq!(controls.borrow().len(), 2);
    assert!(poll_once(cameras.as_mut()).is_pending());
    assert!(poll_once(vessels.as_mut()).is_pending());
    assert_eq!(client.pending_requests(), 2);
    client.set_core_ready(true);
    client.set_warming(false);
    assert!(client.status().core_ready());
    assert!(!client.status().warming());
    assert_eq!(controls.borrow().len(), 2);
    assert!(
        controls.borrow()[0]
            .url
            .contains("Cameras.ashx?apiaccesscode=fixture%20key")
    );
    assert!(
        controls.borrow()[1]
            .url
            .contains("vesselverbose?apiaccesscode=fixture%20key")
    );

    resolve_headers(&controls, 1, 200);
    assert!(poll_once(vessels.as_mut()).is_pending());
    resolve_body(
        &controls,
        1,
        WsfJobJsonAsyncBodyDelivery::Bytes(b"null".to_vec()),
    );
    let vessel_completion = match poll_once(vessels.as_mut()) {
        Poll::Ready(Ok(completion)) => completion,
        _ => panic!("vessel completion"),
    };
    assert_eq!(
        vessel_completion.into_parts(),
        (
            WsfJobJsonEndpoint::VerboseVessels,
            WsfJobJsonOutcome::Value(WsfJobJsonValue::VerboseVessels(None)),
        )
    );
    assert_eq!(client.pending_requests(), 1);

    let resolver = controls.borrow_mut()[0]
        .header_resolver
        .take()
        .expect("camera header resolver");
    resolver.resolve(WsfJobJsonAsyncHeaderDelivery::Timeout);
    let camera_completion = match poll_once(cameras.as_mut()) {
        Poll::Ready(Ok(completion)) => completion,
        _ => panic!("camera completion"),
    };
    assert_eq!(
        camera_completion.into_parts(),
        (
            WsfJobJsonEndpoint::Cameras,
            WsfJobJsonOutcome::Unavailable {
                fallback: WsfJobJsonValue::Cameras(None),
                failure: WsfJobJsonAsyncSourceFailure::Header(WsfJsonHeaderFailure::Timeout),
            },
        )
    );
    assert_eq!(client.pending_requests(), 0);
    assert!(client.status().offline());
    assert_eq!(calls.get(), 1);
}

#[test]
fn legacy_entrypoint_delegates_exact_start_refusal_fallback() {
    let controls = Rc::new(RefCell::new(Vec::new()));
    let calls = Rc::new(Cell::new(0));
    let mut provider = WsfJobJsonProvider::new();
    let mut transport = Transport {
        controls,
        refuse: true,
    };
    let mut parser = Parser {
        calls: Rc::clone(&calls),
    };
    let mut fetch = Box::pin(fetch_wsf_job_json(
        &mut provider,
        &mut transport,
        &mut parser,
        WsfJobJsonEndpoint::Cameras,
        "fixture key",
        WsfJsonTimeout::from_number(4_321.0),
    ));
    let completion = match poll_once(fetch.as_mut()) {
        Poll::Ready(Ok(completion)) => completion,
        _ => panic!("definite start refusal"),
    };
    drop(fetch);

    assert_eq!(
        completion.into_parts(),
        (
            WsfJobJsonEndpoint::Cameras,
            WsfJobJsonOutcome::Unavailable {
                fallback: WsfJobJsonValue::Cameras(None),
                failure: WsfJobJsonAsyncSourceFailure::Start(WsfJsonStartError::Transport(
                    "refused",
                )),
            },
        )
    );
    assert!(provider.status().offline());
    assert_eq!(provider.pending_requests(), 0);
    assert_eq!(calls.get(), 0);
}

struct AdmissionGate {
    open: Cell<bool>,
    calls: RefCell<Vec<String>>,
}

impl WsfJobJsonRequestAdmission for AdmissionGate {
    /// Reject authority loss before a new physical request is admitted.
    fn admit_request(&self, endpoint: &WsfJobJsonEndpoint) -> Result<(), WsfJobJsonAdmissionError> {
        self.calls.borrow_mut().push(format!("{endpoint:?}"));
        // a closed operation cannot admit replacement work
        if self.open.get() {
            Ok(())
        } else {
            Err(WsfJobJsonAdmissionError::OperationClosed)
        }
    }
}

/// Authority loss rejects new physical requests but never discards previously accepted receipts.
#[test]
fn admitted_client_rejects_new_start_after_authority_loss_and_settles_old() {
    let controls = Rc::new(RefCell::new(Vec::new()));
    let calls = Rc::new(Cell::new(0));
    let gate = AdmissionGate {
        open: Cell::new(true),
        calls: RefCell::new(Vec::new()),
    };
    let mut provider = WsfJobJsonProvider::new();
    let mut transport = Transport {
        controls: Rc::clone(&controls),
        refuse: false,
    };
    let mut parser = Parser { calls };
    let client =
        WsfJobJsonAsyncClient::new_admitted(&mut provider, &mut transport, &mut parser, &gate);
    let timeout = WsfJsonTimeout::from_number(100.0);
    let mut first = Box::pin(client.start(WsfJobJsonEndpoint::Cameras, "fixture key", timeout));
    assert_eq!(client.pending_requests(), 1);
    let status_before_loss = client.status();
    gate.open.set(false);
    let mut refused =
        Box::pin(client.start(WsfJobJsonEndpoint::VerboseVessels, "fixture key", timeout));
    assert!(matches!(
        poll_once(refused.as_mut()),
        Poll::Ready(Err(WsfJobJsonAsyncLocalFailure::Admission {
            endpoint: WsfJobJsonEndpoint::VerboseVessels,
            source: WsfJobJsonAdmissionError::OperationClosed,
        }))
    ));
    assert_eq!(client.status(), status_before_loss);
    assert_eq!(controls.borrow().len(), 1);
    assert_eq!(client.pending_requests(), 1);
    resolve_headers(&controls, 0, 200);
    assert!(poll_once(first.as_mut()).is_pending());
    resolve_body(
        &controls,
        0,
        WsfJobJsonAsyncBodyDelivery::Bytes(b"null".to_vec()),
    );
    assert!(matches!(poll_once(first.as_mut()), Poll::Ready(Ok(_))));
    assert_eq!(client.pending_requests(), 0);
    assert_eq!(
        gate.calls.borrow().as_slice(),
        &["Cameras", "VerboseVessels"]
    );
}
