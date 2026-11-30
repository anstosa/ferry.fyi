//! Exercise actual Camera and vessel metadata branches over one shared gated client.

use super::*;
use crate::{
    wsf_camera_refresh::{ConfiguredCameraRecord, WsfCameraRefreshResult},
    wsf_job_json_async_provider::{WsfJobJsonAsyncBodyDelivery, WsfJobJsonAsyncHeaderDelivery},
    wsf_job_json_provider::{WsfJobJsonDocument, WsfJobJsonProvider},
    wsf_json_provider::WsfJsonRequest,
    wsf_vessel_metadata_refresh::WsfVesselMetadataResult,
};
use js_json_text::{Json, Kind};
use std::{
    cell::RefCell,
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

struct Resolver<T> {
    state: Rc<RefCell<GateState<T>>>,
}

/// Construct one fixture future with externally retained completion custody.
fn gate<T>() -> (Gate<T>, Resolver<T>) {
    let state = Rc::new(RefCell::new(GateState {
        value: None,
        waker: None,
    }));
    (
        Gate {
            state: Rc::clone(&state),
        },
        Resolver { state },
    )
}

impl<T> Future for Gate<T> {
    type Output = T;

    /// Return one resolved value or retain current wake authority.
    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let mut state = self.state.borrow_mut();
        // transfer the synthetic completion exactly once
        if let Some(value) = state.value.take() {
            return Poll::Ready(value);
        }
        state.waker = Some(context.waker().clone());
        Poll::Pending
    }
}

impl<T> Resolver<T> {
    /// Settle one gate and wake after releasing fixture state.
    fn resolve(self, value: T) {
        let wake = {
            let mut state = self.state.borrow_mut();
            assert!(state.value.replace(value).is_none());
            state.waker.take()
        };
        // notify a branch that already reached its await
        if let Some(wake) = wake {
            wake.wake();
        }
    }
}

type BodyFuture = Gate<WsfJobJsonAsyncBodyDelivery<&'static str>>;
type HeaderFuture = Gate<WsfJobJsonAsyncHeaderDelivery<&'static str, BodyFuture>>;

struct RequestControl {
    body: Option<BodyFuture>,
    body_resolver: Option<Resolver<WsfJobJsonAsyncBodyDelivery<&'static str>>>,
    header_resolver: Option<Resolver<WsfJobJsonAsyncHeaderDelivery<&'static str, BodyFuture>>>,
    url: String,
}

#[derive(Default)]
struct Transport {
    controls: Rc<RefCell<Vec<RequestControl>>>,
}

impl WsfJobJsonAsyncTransport for Transport {
    type Error = &'static str;
    type BodyFuture = BodyFuture;
    type RequestFuture = HeaderFuture;

    /// Capture every physical start in invocation order and return independent gates.
    fn start_wsf_job_json_request(
        &mut self,
        request: WsfJsonRequest,
    ) -> Result<Self::RequestFuture, Self::Error> {
        let (body, body_resolver) = gate();
        let (header, header_resolver) = gate();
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
struct Node;

enum Value {
    Null,
    Bool(bool),
    String(String),
}

struct Fixture(Value);

impl Json for Fixture {
    type Node = Node;

    /// Expose only the scalar fixture kind selected by response bytes.
    fn kind(&self, _node: Self::Node) -> Kind<'_> {
        match &self.0 {
            Value::Null => Kind::Null,
            Value::Bool(value) => Kind::Bool(*value),
            Value::String(value) => Kind::String(value),
        }
    }

    /// Scalar fixtures have no object fields.
    fn field(&self, _node: Self::Node, _name: &str) -> Option<Self::Node> {
        None
    }

    /// Scalar fixtures have no array length.
    fn array_len(&self, _node: Self::Node) -> Option<usize> {
        None
    }

    /// Scalar fixtures have no array entries.
    fn array_item(&self, _node: Self::Node, _index: usize) -> Option<Self::Node> {
        None
    }
}

struct Parser;

impl WsfJobJsonParser for Parser {
    type Error = &'static str;
    type Node = Node;
    type View<'body> = Fixture;

    /// Decode one of the exact synthetic scalar bodies used by the long branches.
    fn decode<'body>(
        &mut self,
        bytes: &'body [u8],
    ) -> Result<WsfJobJsonDocument<Self::View<'body>>, Self::Error> {
        let value = match bytes {
            b"null" => Value::Null,
            b"true" => Value::Bool(true),
            b"flush" => Value::String("/Date(100000-0700)/".to_owned()),
            _ => return Err("unexpected fixture body"),
        };
        Ok(WsfJobJsonDocument::new(Fixture(value), Node))
    }
}

#[derive(Default)]
struct Configured;

impl WsfConfiguredCameraSource for Configured {
    /// Supply no configured fallback rows for scalar provider fixtures.
    fn configured_cameras(&mut self) -> Vec<ConfiguredCameraRecord> {
        Vec::new()
    }
}

struct Overrides;

impl WsfCameraOverrideAuthority for Overrides {
    type Error = &'static str;

    /// Supply no configured save override for the empty Camera fixtures.
    fn camera_override(
        &mut self,
        _camera_id: &str,
    ) -> Result<Option<ConfiguredCameraRecord>, Self::Error> {
        Ok(None)
    }
}

/// Poll one retained next-event future exactly once.
fn poll_once<F: Future>(future: Pin<&mut F>) -> Poll<F::Output> {
    future.poll(&mut Context::from_waker(Waker::noop()))
}

/// Admit successful headers while keeping the response body independently pending.
fn headers(controls: &Rc<RefCell<Vec<RequestControl>>>, index: usize) {
    let (resolver, body) = {
        let mut controls = controls.borrow_mut();
        let request = &mut controls[index];
        (
            request.header_resolver.take().expect("header resolver"),
            request.body.take().expect("body future"),
        )
    };
    resolver.resolve(WsfJobJsonAsyncHeaderDelivery::Response { status: 200, body });
}

/// Resolve one admitted response body with exact parser fixture bytes.
fn body(controls: &Rc<RefCell<Vec<RequestControl>>>, index: usize, bytes: &'static [u8]) {
    let resolver = controls.borrow_mut()[index]
        .body_resolver
        .take()
        .expect("body resolver");
    resolver.resolve(WsfJobJsonAsyncBodyDelivery::Bytes(bytes.to_vec()));
}

struct Setup {
    provider: WsfJobJsonProvider,
    transport: Transport,
    parser: Parser,
    configured: Configured,
    camera_cache: WsfCameraModelCache,
    overrides: Overrides,
    vessel_state: WsfVesselMetadataState,
    vessel_cache: WsfVesselModelCache,
}

impl Setup {
    /// Construct independent mutable owners for one actual long metadata barrier.
    fn new() -> Self {
        Self {
            provider: WsfJobJsonProvider::new(),
            transport: Transport::default(),
            parser: Parser,
            configured: Configured,
            camera_cache: WsfCameraModelCache::new(),
            overrides: Overrides,
            vessel_state: WsfVesselMetadataState::new(),
            vessel_cache: WsfVesselModelCache::new(),
        }
    }
}

#[test]
/// Start both physical Promise.all branches before either branch is first polled.
fn actual_branches_start_camera_then_vessel_and_route_only_after_both_success() {
    let mut setup = Setup::new();
    let controls = Rc::clone(&setup.transport.controls);
    let client =
        WsfJobJsonAsyncClient::new(&mut setup.provider, &mut setup.transport, &mut setup.parser);
    let mut barrier = start_wsf_long_metadata_parallel(
        &client,
        WsfLongMetadataParallelInputs {
            access_code: "fixture key",
            timeout: WsfJsonTimeout::from_number(5_000.0),
            configured_cameras: &mut setup.configured,
            camera_cache: &mut setup.camera_cache,
            camera_overrides: &mut setup.overrides,
            vessel_state: &mut setup.vessel_state,
            vessel_cache: &mut setup.vessel_cache,
        },
    );
    assert_eq!(controls.borrow().len(), 2);
    assert_eq!(client.pending_requests(), 2);
    let mut next = Box::pin(barrier.next_event());

    assert!(poll_once(next.as_mut()).is_pending());
    assert_eq!(client.pending_requests(), 2);
    assert_eq!(
        controls.borrow()[0].url,
        "https://www.wsdot.wa.gov/ferries/vesselwatch/Cameras.ashx?apiaccesscode=fixture%20key"
    );
    assert_eq!(
        controls.borrow()[1].url,
        "https://www.wsdot.wa.gov/ferries/api/vessels/rest/cacheflushdate"
    );
    drop(next);
    let mut next = Box::pin(barrier.next_event());

    headers(&controls, 1);
    assert!(poll_once(next.as_mut()).is_pending());
    body(&controls, 1, b"flush");
    assert!(poll_once(next.as_mut()).is_pending());
    assert_eq!(controls.borrow().len(), 3);
    assert_eq!(
        controls.borrow()[2].url,
        "https://www.wsdot.wa.gov/ferries/api/vessels/rest/vesselverbose?apiaccesscode=fixture%20key"
    );
    headers(&controls, 2);
    assert!(poll_once(next.as_mut()).is_pending());
    body(&controls, 2, b"null");
    assert!(poll_once(next.as_mut()).is_pending());
    assert_eq!(client.pending_requests(), 1);

    headers(&controls, 0);
    assert!(poll_once(next.as_mut()).is_pending());
    body(&controls, 0, b"null");
    let event = match poll_once(next.as_mut()) {
        Poll::Ready(Some(event)) => event,
        _ => panic!("both successful branches permit routes"),
    };
    let WsfLongMetadataParallelEvent::Ready { camera, vessel } = event else {
        panic!("route decision")
    };
    assert_eq!(camera.result, WsfCameraRefreshResult::SkippedNoResponse);
    assert_eq!(vessel.result, WsfVesselMetadataResult::SkippedNoData);
    assert!(!client.status().core_ready());
    assert!(client.status().warming());
    assert_eq!(client.pending_requests(), 0);
}

#[test]
fn first_failure_returns_while_dropped_poller_keeps_sibling_for_drain() {
    let mut setup = Setup::new();
    let controls = Rc::clone(&setup.transport.controls);
    let client =
        WsfJobJsonAsyncClient::new(&mut setup.provider, &mut setup.transport, &mut setup.parser);
    let mut barrier = start_wsf_long_metadata_parallel(
        &client,
        WsfLongMetadataParallelInputs {
            access_code: "fixture key",
            timeout: WsfJsonTimeout::from_number(5_000.0),
            configured_cameras: &mut setup.configured,
            camera_cache: &mut setup.camera_cache,
            camera_overrides: &mut setup.overrides,
            vessel_state: &mut setup.vessel_state,
            vessel_cache: &mut setup.vessel_cache,
        },
    );
    let mut decision = Box::pin(barrier.next_event());

    assert!(poll_once(decision.as_mut()).is_pending());
    assert_eq!(client.pending_requests(), 2);
    headers(&controls, 0);
    assert!(poll_once(decision.as_mut()).is_pending());
    body(&controls, 0, b"true");
    let event = match poll_once(decision.as_mut()) {
        Poll::Ready(Some(event)) => event,
        _ => panic!("camera shape failure"),
    };
    assert!(matches!(
        event,
        WsfLongMetadataParallelEvent::Failed(WsfLongMetadataFailure::Camera(_))
    ));
    drop(decision);
    assert_eq!(client.pending_requests(), 1);

    let mut drain = Box::pin(barrier.next_event());
    assert!(poll_once(drain.as_mut()).is_pending());
    headers(&controls, 1);
    assert!(poll_once(drain.as_mut()).is_pending());
    body(&controls, 1, b"flush");
    assert!(poll_once(drain.as_mut()).is_pending());
    headers(&controls, 2);
    assert!(poll_once(drain.as_mut()).is_pending());
    body(&controls, 2, b"null");
    let event = match poll_once(drain.as_mut()) {
        Poll::Ready(Some(event)) => event,
        _ => panic!("retained vessel drain"),
    };
    let WsfLongMetadataParallelEvent::Drained(WsfLongMetadataDrain::Vessel(Ok(vessel))) = event
    else {
        panic!("vessel sibling result")
    };
    assert_eq!(vessel.result, WsfVesselMetadataResult::SkippedNoData);
    assert_eq!(client.pending_requests(), 0);
    assert!(!client.status().core_ready());
    assert!(client.status().warming());
}
