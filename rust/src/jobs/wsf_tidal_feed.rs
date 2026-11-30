//! Bind the accepted offline WSF tidal flow to one injected event-loop actor.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    future::Future,
    pin::Pin,
    rc::{Rc, Weak},
    sync::Arc,
    task::{Context, Poll, Waker},
};

use html_fixed_selectors::storage::Tree;
use ospi_school_window::OffsetSource;
use wsf_tide_cache::{self as cache, FetchId, Request, Step};
use wsf_tide_flow::{self as tidal, BodyState, Flow};
use wsf_tide_projection::ResolvedHref;
use wsf_tide_schedule::route_allowed;

use crate::pacific_projection::{
    REVIEWED_END_MILLIS, REVIEWED_START_MILLIS, offset_with_next_transition,
};

use super::{
    wsf_prepared_schedule_pool::WsfPreparedScheduleTidalTransport,
    wsf_schedule_tidal_merge::WsfTidalCancellation,
};

/// Preserve the exact provider endpoint used by the current tidal reader.
pub const WSF_TIDAL_CANCELLATIONS_URL: &str =
    "https://wsdot.com/ferries/schedule/AddCancelBySimpleRoute.aspx?routeid=8";

/// Preserve the current response media request without selecting an HTTP client.
pub const WSF_TIDAL_ACCEPT: &str = "text/html";

/// Preserve the exact provider request method without selecting an HTTP client.
pub const WSF_TIDAL_METHOD: &str = "GET";

/// Carry the inert provider request handed to the runtime HTTP adapter.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WsfTidalHttpRequest {
    pub method: &'static str,
    pub url: &'static str,
    pub accept: &'static str,
}

impl WsfTidalHttpRequest {
    /// Build the one reviewed WSF tidal request.
    pub const fn current() -> Self {
        Self {
            method: WSF_TIDAL_METHOD,
            url: WSF_TIDAL_CANCELLATIONS_URL,
            accept: WSF_TIDAL_ACCEPT,
        }
    }
}

/// Return an opaque actor-scoped identity for one initiated physical fetch.
#[derive(Clone)]
pub struct WsfTidalHttpReceipt {
    owner: Weak<()>,
    fetch: FetchId,
}

impl std::fmt::Debug for WsfTidalHttpReceipt {
    /// Hide the internal fetch generation while retaining useful fixture output.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("WsfTidalHttpReceipt").finish()
    }
}

/// Deliver the later HTTP outcome without embedding a client or executor.
pub enum WsfTidalHttpDelivery<'a, E> {
    Transport(E),
    Response {
        status: u16,
        body: Result<&'a [u8], E>,
    },
}

/// Supply only the clock, transport submission and document-driver boundaries.
pub trait WsfTidalFeedPort {
    type HttpError: 'static;
    type DocumentError: 'static;
    type Links: ResolvedHref;

    /// Sample the source-compatible wall clock at the requested boundary.
    fn now_millis(&mut self) -> i64;

    /// Initiate the exact GET and retain the receipt for delivery after this call returns.
    fn start_wsf_tidal_html(
        &mut self,
        request: WsfTidalHttpRequest,
        receipt: WsfTidalHttpReceipt,
    ) -> Result<(), Self::HttpError>;

    /// Drive decoded HTML into the accepted bounded tree representation.
    fn parse_wsf_tidal_html(
        &mut self,
        source: &str,
    ) -> Result<(Tree, Self::Links), Self::DocumentError>;
}

/// Preserve one shared completion failure for every joined scoped reader.
#[derive(Debug, Eq, PartialEq)]
pub enum WsfTidalCompletionError<H, D> {
    Source(H),
    Document(D),
    Provider(cache::Failure),
    Local(tidal::LocalFailure),
    Flow(cache::Error),
}

/// Keep synchronous admission and shared asynchronous failures distinguishable.
#[derive(Debug, Eq, PartialEq)]
pub enum WsfTidalFeedError<H, D> {
    WaiterLimit,
    Flow(cache::Error),
    StateAllocation,
    Submission {
        source: H,
        cleanup: Option<cache::Error>,
    },
    Completion(Rc<WsfTidalCompletionError<H, D>>),
    Selection(tidal::RefreshError),
    ResultAllocation,
    ForeignPending,
}

/// Reject event receipts that cannot name one live attempt in this actor.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfTidalDeliveryError {
    ForeignReceipt,
    MissingAttempt,
    Flow(cache::Error),
    UnexpectedStep,
}

/// Resolve only the reviewed America/Los_Angeles transition range.
#[derive(Clone, Copy, Debug, Default)]
pub struct ReviewedWsfTidalPacificOffset;

impl OffsetSource for ReviewedWsfTidalPacificOffset {
    /// Return the pinned offset for a reviewed Pacific instant only.
    fn offset_seconds(&self, zone: &str, instant_ms: i64) -> Option<i32> {
        // reject substitute zones and unreviewed dates
        if zone != "America/Los_Angeles"
            || !(REVIEWED_START_MILLIS..REVIEWED_END_MILLIS).contains(&instant_ms)
        {
            return None;
        }
        Some(offset_with_next_transition(instant_ms.div_euclid(1_000)).0)
    }
}

type SharedOutcome<H, D> = Result<Arc<tidal::Rows>, Rc<WsfTidalCompletionError<H, D>>>;
type WsfTidalAttempts<P> = HashMap<
    FetchId,
    Rc<WsfTidalAttempt<<P as WsfTidalFeedPort>::HttpError, <P as WsfTidalFeedPort>::DocumentError>>,
>;
type WsfTidalStartResult<H, D> = Result<WsfTidalPending<H, D>, WsfTidalFeedError<H, D>>;
type WsfTidalReadResult<H, D> = Result<Vec<WsfTidalCancellation>, WsfTidalFeedError<H, D>>;

/// Retain one waiter-local task registration without granting settlement authority.
#[derive(Default)]
struct WsfTidalObservation {
    waker: Option<Waker>,
}

/// Retain the physical response and only the tasks currently awaiting it.
struct WsfTidalAttemptState<H, D> {
    outcome: Option<SharedOutcome<H, D>>,
    observers: Vec<Weak<RefCell<WsfTidalObservation>>>,
}

/// Share one physical fetch outcome across every route/date projection.
struct WsfTidalAttempt<H, D> {
    state: RefCell<WsfTidalAttemptState<H, D>>,
}

impl<H, D> WsfTidalAttempt<H, D> {
    /// Create an unsettled physical attempt with no registered tasks.
    fn new() -> Self {
        Self {
            state: RefCell::new(WsfTidalAttemptState {
                outcome: None,
                observers: Vec::new(),
            }),
        }
    }

    /// Publish one result and return task wakes for later re-entrant dispatch.
    fn settle(&self, outcome: SharedOutcome<H, D>) -> Vec<Waker> {
        let observers = {
            let mut state = self.state.borrow_mut();
            // one receipt can settle one physical attempt only
            if state.outcome.is_some() {
                return Vec::new();
            }
            state.outcome = Some(outcome);
            std::mem::take(&mut state.observers)
        };
        let mut wakers = Vec::with_capacity(observers.len());
        // collect live tasks without invoking executor code under a borrow
        for observer in observers {
            // ignore futures dropped before physical completion
            if let Some(observer) = observer.upgrade() {
                wakers.extend(observer.borrow_mut().waker.take());
            }
        }
        wakers
    }

    /// Remove one dropped future's exact weak registration.
    fn unregister(&self, observation: &Rc<RefCell<WsfTidalObservation>>) {
        self.state.borrow_mut().observers.retain(|registered| {
            // remove dead observations and this exact future
            registered
                .upgrade()
                .is_some_and(|registered| !Rc::ptr_eq(&registered, observation))
        });
    }
}

/// Count outstanding pending handles independently of physical cache attempts.
struct WsfTidalWaiterLease {
    count: Weak<Cell<usize>>,
    active: bool,
}

impl WsfTidalWaiterLease {
    /// Represent an unsupported route that consumed no waiter budget.
    fn inactive() -> Self {
        Self {
            count: Weak::new(),
            active: false,
        }
    }

    /// Retain one already-reserved actor waiter slot.
    fn new(count: &Rc<Cell<usize>>) -> Self {
        Self {
            count: Rc::downgrade(count),
            active: true,
        }
    }

    /// Release this slot exactly once.
    fn release(&mut self) {
        // repeated future cleanup cannot release another handle's slot
        if !self.active {
            return;
        }
        self.active = false;
        // a dropped actor already owns no observable waiter count
        if let Some(count) = self.count.upgrade() {
            count.set(count.get().saturating_sub(1));
        }
    }
}

impl Drop for WsfTidalWaiterLease {
    /// Release abandoned pending or future custody.
    fn drop(&mut self) {
        self.release();
    }
}

/// Retain the route/date projection selected by one prepared pair.
struct WsfTidalScope {
    date: String,
    departure_id: String,
    arrival_id: String,
}

/// Distinguish inert unsupported reads, cache hits and joined physical work.
enum WsfTidalPendingSource<H, D> {
    Unsupported,
    Rows(Arc<tidal::Rows>),
    Attempt(Rc<WsfTidalAttempt<H, D>>),
}

/// Carry one move-only, actor-scoped prepared read.
#[must_use = "started tidal reads must be finished or dropped"]
pub struct WsfTidalPending<H, D> {
    owner: Weak<()>,
    scope: WsfTidalScope,
    source: WsfTidalPendingSource<H, D>,
    lease: WsfTidalWaiterLease,
}

/// Own the accepted flow, runtime boundaries and live physical attempts.
struct WsfTidalFeedState<P: WsfTidalFeedPort, O> {
    owner: Rc<()>,
    port: P,
    offset: O,
    flow: Flow,
    attempts: WsfTidalAttempts<P>,
    waiter_count: Rc<Cell<usize>>,
    max_waiters: usize,
    selection_limit: usize,
}

/// Share one provider-wide tidal cache and in-flight request actor.
pub struct WsfTidalFeed<P: WsfTidalFeedPort, O> {
    state: Rc<RefCell<WsfTidalFeedState<P, O>>>,
}

impl<P: WsfTidalFeedPort, O> Clone for WsfTidalFeed<P, O> {
    /// Clone only an actor handle, never its cache or in-flight fetches.
    fn clone(&self) -> Self {
        Self {
            state: Rc::clone(&self.state),
        }
    }
}

impl<P: WsfTidalFeedPort, O: OffsetSource> WsfTidalFeed<P, O> {
    /// Create one provider-wide feed with explicit cache and waiter ceilings.
    pub fn new(
        port: P,
        offset: O,
        limits: tidal::Limits,
        max_waiters: usize,
        selection_limit: usize,
    ) -> Self {
        Self {
            state: Rc::new(RefCell::new(WsfTidalFeedState {
                owner: Rc::new(()),
                port,
                offset,
                flow: Flow::new(limits),
                attempts: HashMap::new(),
                waiter_count: Rc::new(Cell::new(0)),
                max_waiters,
                selection_limit,
            })),
        }
    }

    /// Preserve the canonical detach-without-cancel cache reset behavior.
    pub fn reset(&self) {
        self.state.borrow_mut().flow.reset();
    }

    /// Deliver one deferred HTTP event and wake all current joined readers safely.
    pub fn deliver(
        &self,
        receipt: WsfTidalHttpReceipt,
        delivery: WsfTidalHttpDelivery<'_, P::HttpError>,
    ) -> Result<(), WsfTidalDeliveryError> {
        let wakers = {
            let mut state = self.state.borrow_mut();
            // reject a genuine receipt when it belongs to another feed actor
            if !receipt.owner.ptr_eq(&Rc::downgrade(&state.owner)) {
                return Err(WsfTidalDeliveryError::ForeignReceipt);
            }
            let attempt = state
                .attempts
                .get(&receipt.fetch)
                .cloned()
                .ok_or(WsfTidalDeliveryError::MissingAttempt)?;
            let outcome = settle_delivery(&mut state, receipt.fetch, delivery)?;
            state.attempts.remove(&receipt.fetch);
            attempt.settle(outcome)
        };
        // invoke task code only after releasing actor and attempt borrows
        for waker in wakers {
            waker.wake();
        }
        Ok(())
    }

    /// Reserve one bounded pending handle before consulting the shared flow.
    fn reserve_waiter(
        state: &WsfTidalFeedState<P, O>,
    ) -> Result<WsfTidalWaiterLease, WsfTidalFeedError<P::HttpError, P::DocumentError>> {
        let count = state.waiter_count.get();
        // do not let abandoned or joined callers exceed scheduler custody
        if count == state.max_waiters {
            return Err(WsfTidalFeedError::WaiterLimit);
        }
        let Some(next) = count.checked_add(1) else {
            return Err(WsfTidalFeedError::WaiterLimit);
        };
        state.waiter_count.set(next);
        Ok(WsfTidalWaiterLease::new(&state.waiter_count))
    }

    /// Start one scoped reader while initiating at most one physical request.
    fn start_read(
        &self,
        date: &str,
        departure_id: &str,
        arrival_id: &str,
    ) -> WsfTidalStartResult<P::HttpError, P::DocumentError> {
        let mut state = self.state.borrow_mut();
        // unsupported routes consume neither the clock nor bounded waiter custody
        if !route_allowed(departure_id, arrival_id) {
            return Ok(WsfTidalPending {
                owner: Rc::downgrade(&state.owner),
                scope: WsfTidalScope {
                    date: date.to_owned(),
                    departure_id: departure_id.to_owned(),
                    arrival_id: arrival_id.to_owned(),
                },
                source: WsfTidalPendingSource::Unsupported,
                lease: WsfTidalWaiterLease::inactive(),
            });
        }
        let lease = Self::reserve_waiter(&state)?;
        let owner = Rc::downgrade(&state.owner);
        let scope = WsfTidalScope {
            date: date.to_owned(),
            departure_id: departure_id.to_owned(),
            arrival_id: arrival_id.to_owned(),
        };
        let now_ms = state.port.now_millis();
        let request = state
            .flow
            .begin(now_ms, departure_id, arrival_id)
            .map_err(WsfTidalFeedError::Flow)?;
        let source = match request {
            None => WsfTidalPendingSource::Unsupported,
            Some(Request::Hit(rows)) => WsfTidalPendingSource::Rows(rows),
            Some(Request::Join(fetch)) => {
                let attempt = state
                    .attempts
                    .get(&fetch)
                    .cloned()
                    .ok_or(WsfTidalFeedError::Flow(cache::Error::UnknownFetch))?;
                WsfTidalPendingSource::Attempt(attempt)
            }
            Some(Request::Start(fetch)) => {
                // reserve adapter state before exposing a transport receipt
                if state.attempts.try_reserve(1).is_err() {
                    let cleanup = retire_unsubmitted(&mut state.flow, fetch);
                    return Err(match cleanup {
                        None => WsfTidalFeedError::StateAllocation,
                        Some(source) => WsfTidalFeedError::Flow(source),
                    });
                }
                let attempt = Rc::new(WsfTidalAttempt::new());
                state.attempts.insert(fetch, Rc::clone(&attempt));
                let receipt = WsfTidalHttpReceipt {
                    owner: Rc::downgrade(&state.owner),
                    fetch,
                };
                // a rejected submission must retire the accepted flow generation
                if let Err(source) = state
                    .port
                    .start_wsf_tidal_html(WsfTidalHttpRequest::current(), receipt)
                {
                    state.attempts.remove(&fetch);
                    let cleanup = retire_unsubmitted(&mut state.flow, fetch);
                    return Err(WsfTidalFeedError::Submission { source, cleanup });
                }
                WsfTidalPendingSource::Attempt(attempt)
            }
        };
        Ok(WsfTidalPending {
            owner,
            scope,
            source,
            lease,
        })
    }

    /// Convert a matching pending handle into its independently scoped future.
    fn finish_read(
        &self,
        pending: WsfTidalPending<P::HttpError, P::DocumentError>,
    ) -> WsfTidalRead<P, O> {
        let matches = {
            let state = self.state.borrow();
            pending.owner.ptr_eq(&Rc::downgrade(&state.owner))
        };
        // foreign pending custody never reaches another actor's cache or offsets
        if !matches {
            return WsfTidalRead::ready(Err(WsfTidalFeedError::ForeignPending));
        }
        WsfTidalRead::pending(Rc::clone(&self.state), pending)
    }
}

impl<P: WsfTidalFeedPort, O: OffsetSource> WsfPreparedScheduleTidalTransport
    for WsfTidalFeed<P, O>
{
    type Pending = WsfTidalPending<P::HttpError, P::DocumentError>;
    type Error = WsfTidalFeedError<P::HttpError, P::DocumentError>;

    /// Start the physical request synchronously inside the admitted callback.
    fn start_wsf_schedule_tidal_read(
        &mut self,
        date: &str,
        terminal_id: &str,
        mate_id: &str,
    ) -> Result<Self::Pending, Self::Error> {
        self.start_read(date, terminal_id, mate_id)
    }

    /// Await only the already-started shared attempt and then scope its rows.
    fn finish_wsf_schedule_tidal_read<'a>(
        &'a mut self,
        pending: Self::Pending,
    ) -> impl Future<Output = Result<Vec<WsfTidalCancellation>, Self::Error>> + 'a
    where
        Self::Pending: 'a,
    {
        self.finish_read(pending)
    }
}

/// Retire a fetch whose runtime submission never became observable.
fn retire_unsubmitted(flow: &mut Flow, fetch: FetchId) -> Option<cache::Error> {
    let step = match flow.headers(fetch, Err(())) {
        Ok(step) => step,
        Err(source) => return Some(source),
    };
    // the transport failure transition must make this generation ready
    if step != Step::Ready {
        return Some(cache::Error::WrongPhase);
    }
    flow.retire(fetch).err()
}

/// Apply one valid HTTP event through the accepted flow exactly once.
fn settle_delivery<P: WsfTidalFeedPort, O: OffsetSource>(
    state: &mut WsfTidalFeedState<P, O>,
    fetch: FetchId,
    delivery: WsfTidalHttpDelivery<'_, P::HttpError>,
) -> Result<SharedOutcome<P::HttpError, P::DocumentError>, WsfTidalDeliveryError> {
    match delivery {
        WsfTidalHttpDelivery::Transport(source) => {
            let step = state
                .flow
                .headers(fetch, Err(()))
                .map_err(WsfTidalDeliveryError::Flow)?;
            // a transport terminal never admits a body read
            if step != Step::Ready {
                return Err(WsfTidalDeliveryError::UnexpectedStep);
            }
            // consume the cache sentinel while retaining the typed transport source
            let _settled = state
                .flow
                .retire(fetch)
                .map_err(WsfTidalDeliveryError::Flow)?;
            Ok(Err(Rc::new(WsfTidalCompletionError::Source(source))))
        }
        WsfTidalHttpDelivery::Response { status, body } => {
            let step = state
                .flow
                .headers(fetch, Ok(status))
                .map_err(WsfTidalDeliveryError::Flow)?;
            // non-success status is already a complete provider outcome
            if step == Step::Ready {
                let outcome = state
                    .flow
                    .retire(fetch)
                    .map_err(WsfTidalDeliveryError::Flow)?;
                return Ok(shared_flow_outcome(outcome));
            }
            // successful status is the only transition that may consume bytes
            if step != Step::ReadBody {
                return Err(WsfTidalDeliveryError::UnexpectedStep);
            }
            receive_body(state, fetch, body)
        }
    }
}

/// Decode, parse and project one admitted success body through the accepted flow.
fn receive_body<P: WsfTidalFeedPort, O: OffsetSource>(
    state: &mut WsfTidalFeedState<P, O>,
    fetch: FetchId,
    body: Result<&[u8], P::HttpError>,
) -> Result<SharedOutcome<P::HttpError, P::DocumentError>, WsfTidalDeliveryError> {
    let mut document_error = None;
    let (body_state, source_error) = match body {
        Err(source) => {
            let body_state = state
                .flow
                .receive(
                    fetch,
                    Err(()),
                    &state.offset,
                    0,
                    |_| -> Result<(Tree, P::Links), ()> {
                        unreachable!("failed bodies do not invoke the document driver")
                    },
                )
                .map_err(WsfTidalDeliveryError::Flow)?;
            (body_state, Some(source))
        }
        Ok(bytes) => {
            let now_ms = state.port.now_millis();
            let WsfTidalFeedState {
                port, offset, flow, ..
            } = state;
            let body_state = flow
                .receive(fetch, Ok(bytes), offset, now_ms, |decoded| {
                    port.parse_wsf_tidal_html(decoded).map_err(|source| {
                        document_error = Some(source);
                    })
                })
                .map_err(WsfTidalDeliveryError::Flow)?;
            (body_state, None)
        }
    };
    // local decode or extraction rejection already retired the flow generation
    if let BodyState::Held(source) = body_state {
        return Ok(Err(Rc::new(WsfTidalCompletionError::Local(source))));
    }
    let outcome = state
        .flow
        .retire(fetch)
        .map_err(WsfTidalDeliveryError::Flow)?;
    // preserve the typed runtime body failure instead of its cache sentinel
    if let Some(source) = source_error {
        return Ok(Err(Rc::new(WsfTidalCompletionError::Source(source))));
    }
    // preserve the typed document-driver failure instead of its cache sentinel
    if let Some(source) = document_error {
        return Ok(Err(Rc::new(WsfTidalCompletionError::Document(source))));
    }
    Ok(shared_flow_outcome(outcome))
}

/// Lift the accepted cache result into a fan-out-safe shared outcome.
fn shared_flow_outcome<H, D>(
    outcome: Result<Arc<tidal::Rows>, cache::Failure>,
) -> SharedOutcome<H, D> {
    match outcome {
        Ok(rows) => Ok(rows),
        Err(source) => Err(Rc::new(WsfTidalCompletionError::Provider(source))),
    }
}

/// Resolve one move-only prepared read without retaining a mutable transport borrow.
pub struct WsfTidalRead<P: WsfTidalFeedPort, O> {
    feed: Option<Rc<RefCell<WsfTidalFeedState<P, O>>>>,
    scope: Option<WsfTidalScope>,
    source: Option<WsfTidalPendingSource<P::HttpError, P::DocumentError>>,
    lease: Option<WsfTidalWaiterLease>,
    observation: Rc<RefCell<WsfTidalObservation>>,
    registered: bool,
    ready: Option<WsfTidalReadResult<P::HttpError, P::DocumentError>>,
    completed: bool,
}

impl<P: WsfTidalFeedPort, O> Unpin for WsfTidalRead<P, O> {}

impl<P: WsfTidalFeedPort, O> WsfTidalRead<P, O> {
    /// Build a future already rejected before it touched actor state.
    fn ready(result: WsfTidalReadResult<P::HttpError, P::DocumentError>) -> Self {
        Self {
            feed: None,
            scope: None,
            source: None,
            lease: None,
            observation: Rc::new(RefCell::new(WsfTidalObservation::default())),
            registered: false,
            ready: Some(result),
            completed: false,
        }
    }

    /// Transfer a valid pending handle into its future custody.
    fn pending(
        feed: Rc<RefCell<WsfTidalFeedState<P, O>>>,
        pending: WsfTidalPending<P::HttpError, P::DocumentError>,
    ) -> Self {
        Self {
            feed: Some(feed),
            scope: Some(pending.scope),
            source: Some(pending.source),
            lease: Some(pending.lease),
            observation: Rc::new(RefCell::new(WsfTidalObservation::default())),
            registered: false,
            ready: None,
            completed: false,
        }
    }

    /// Remove this future's task from an unsettled shared attempt.
    fn unregister(&mut self) {
        // futures not yet polled own no attempt registration
        if !self.registered {
            return;
        }
        self.registered = false;
        // only physical attempts maintain observer registrations
        if let Some(WsfTidalPendingSource::Attempt(attempt)) = self.source.as_ref() {
            attempt.unregister(&self.observation);
        }
    }
}

impl<P: WsfTidalFeedPort, O: OffsetSource> Future for WsfTidalRead<P, O> {
    type Output =
        Result<Vec<WsfTidalCancellation>, WsfTidalFeedError<P::HttpError, P::DocumentError>>;

    /// Await shared rows, then apply only this prepared pair's civil-date scope.
    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        // a completed future cannot consume its lease or outcome twice
        assert!(!this.completed, "completed tidal read polled again");
        // foreign-handle rejection is already independent of actor state
        if let Some(result) = this.ready.take() {
            this.completed = true;
            return Poll::Ready(result);
        }
        let rows = match this.source.as_ref().expect("pending source retained") {
            WsfTidalPendingSource::Unsupported => Arc::new(Vec::new()),
            WsfTidalPendingSource::Rows(rows) => Arc::clone(rows),
            WsfTidalPendingSource::Attempt(attempt) => {
                let mut state = attempt.state.borrow_mut();
                // return the identical published failure to every joined reader
                if let Some(outcome) = state.outcome.as_ref() {
                    match outcome {
                        Ok(rows) => Arc::clone(rows),
                        Err(source) => {
                            let result = Err(WsfTidalFeedError::Completion(Rc::clone(source)));
                            drop(state);
                            this.unregister();
                            this.lease.take();
                            this.completed = true;
                            return Poll::Ready(result);
                        }
                    }
                } else {
                    let mut observation = this.observation.borrow_mut();
                    // replace only a materially different task registration
                    match observation.waker.as_ref() {
                        Some(waker) if waker.will_wake(context.waker()) => {}
                        _ => observation.waker = Some(context.waker().clone()),
                    }
                    // one future contributes one removable weak observer
                    if !this.registered {
                        state.observers.push(Rc::downgrade(&this.observation));
                        this.registered = true;
                    }
                    return Poll::Pending;
                }
            }
        };
        this.unregister();
        let scope = this.scope.as_ref().expect("pending scope retained");
        let result = {
            let feed = this.feed.as_ref().expect("pending feed retained").borrow();
            select_rows(&rows, scope, &feed.offset, feed.selection_limit)
        };
        this.lease.take();
        this.completed = true;
        Poll::Ready(result)
    }
}

impl<P: WsfTidalFeedPort, O> Drop for WsfTidalRead<P, O> {
    /// Release task registration and waiter custody on abandonment.
    fn drop(&mut self) {
        self.unregister();
        self.lease.take();
    }
}

/// Apply the accepted direction and Pacific civil-date filter without duplication.
fn select_rows<H, D>(
    rows: &[wsf_tide_projection::Cancellation],
    scope: &WsfTidalScope,
    offset: &impl OffsetSource,
    limit: usize,
) -> Result<Vec<WsfTidalCancellation>, WsfTidalFeedError<H, D>> {
    let selected = tidal::select(
        rows,
        &scope.date,
        &scope.departure_id,
        &scope.arrival_id,
        offset,
        limit,
    )
    .map_err(WsfTidalFeedError::Selection)?;
    let mut result = Vec::new();
    result
        .try_reserve_exact(selected.len())
        .map_err(|_| WsfTidalFeedError::ResultAllocation)?;
    // copy only rows admitted by the accepted shared selector
    for index in selected {
        let row = &rows[index];
        result.push(WsfTidalCancellation {
            arrival_id: row.arrival_id.to_owned(),
            departure_id: row.departure_id.to_owned(),
            departure_time: row.epoch_seconds as f64,
            vessel_id: row.vessel_id.clone(),
            vessel_name: row.vessel_name.clone(),
            vessel_position: row.vessel_position,
        });
    }
    Ok(result)
}
