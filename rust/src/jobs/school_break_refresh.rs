//! Bind the accepted OSPI school job to one lease-gated demand-event branch.

use std::rc::{Rc, Weak};

use ospi_school_job::{self as school_job, Action, Answer, Effect, Job};

use crate::persistence::demand_event_pg_results::{
    DemandEventPgResultError, DemandEventPgTextResult, decode_school_cleanup_result,
};
use crate::persistence::demand_event_school_cleanup_sql::{
    DemandEventSchoolCleanupPlanError, DemandEventSchoolCleanupSql, DemandEventSchoolEventError,
    plan_school_break_cleanup, school_break_demand_event,
};

use super::{
    admitted_demand_event_refresh::{
        AdmittedDemandEventCallback, AdmittedDemandEventOwnerObservation,
        AdmittedDemandEventRefresh, AdmittedDemandEventSchoolBreakEffectError,
        CompletedAdmittedDemandEventRefresh,
    },
    demand_event_refresh::{
        DemandEventRefreshBranch, DemandEventRefreshEffects, DemandEventRefreshToken,
        SchoolBreakRefreshResult,
    },
    demand_event_serial_writer::{
        self as serial_writer, DemandEventSerialBridge, DemandEventSerialBridgeGate,
        DemandEventSerialPersistOutcome, DemandEventSerialWriterError,
    },
    ownership::SchedulerOwnership,
};

/// Preserve the source fetch method rather than leaving it to a runtime default.
pub const SCHOOL_BREAK_METHOD: &str = "GET";

/// Carry one exact OSPI request into an injected HTTP runtime.
#[derive(Clone, Copy, Debug)]
pub struct SchoolBreakRequest<'a> {
    pub method: &'static str,
    pub year: i32,
    pub url: &'a str,
    pub accept: &'static str,
}

/// Delay successful response collection until exact actor authority is revalidated.
pub struct SchoolBreakHttpResponse<B> {
    pub status: u16,
    pub body: B,
}

/// Identify the kind of one already-handed external operation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SchoolBreakReceiptKind {
    Fetch,
    Cleanup,
    Persist,
}

/// Identify one handed-off school operation without exposing its sequence or kind.
#[derive(Clone)]
pub struct SchoolBreakReceipt {
    owner: Weak<()>,
    sequence: u64,
    kind: SchoolBreakReceiptKind,
}

impl std::fmt::Debug for SchoolBreakReceipt {
    /// Hide actor internals while retaining an inspectable receipt type.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("SchoolBreakReceipt").finish()
    }
}

/// Supply only raw HTTP, warning, cleanup and existing writer boundaries.
pub trait SchoolBreakPort {
    type Error: 'static;

    /// Hand one exact GET to the runtime; delivery must occur after this call returns.
    fn start_html(
        &mut self,
        request: SchoolBreakRequest<'_>,
        receipt: SchoolBreakReceipt,
    ) -> Result<(), Self::Error>;

    /// Preserve the current warning for an unsuccessful official page response.
    fn warn_unavailable(&mut self, year: i32, url: &str, status: u16);

    /// Hand one exact official-range cleanup to an injected PostgreSQL runtime.
    fn start_cleanup(
        &mut self,
        plan: DemandEventSchoolCleanupSql,
        receipt: SchoolBreakReceipt,
    ) -> Result<(), Self::Error>;

    /// Copy ordered rows and the receipt without database work in serial mode.
    ///
    /// The direct constructor retains the accepted inert seam. The serial constructor requires
    /// this call to stage owned inputs only; SQL starts later through the shared writer's `begin`.
    fn start_persist(
        &mut self,
        rows: &[demand_event_persist::Event<'_>],
        receipt: SchoolBreakReceipt,
    ) -> Result<(), Self::Error>;
}

/// Preserve local policy, runtime and accepted OSPI-job failures separately.
#[derive(Debug)]
pub enum SchoolBreakError<E> {
    ControlledStop,
    RequestStart(E),
    RequestResult(E),
    ResponseBody(E),
    CleanupPlan(DemandEventSchoolCleanupPlanError),
    CleanupStart(E),
    CleanupResult(E),
    CleanupReplyShape(DemandEventPgResultError),
    PersistProjection {
        index: usize,
        source: DemandEventSchoolEventError,
    },
    PersistStart(E),
    PersistResult(E),
    PersistInvalidTitle {
        phase: demand_event_persist::Phase,
    },
    PersistProtocol,
    Job(school_job::Error),
    Protocol,
}

/// Reject receipt misuse without consuming rightful operation custody.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SchoolBreakDeliveryError {
    ForeignReceipt,
    WrongActor,
    WrongKind,
    MissingReceipt,
}

/// Report whether a delivery awaits work, exposes a callback or closes authority.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SchoolBreakStep {
    Pending,
    CallbackReady,
    AuthorityClosed(AdmittedDemandEventSchoolBreakEffectError),
    ObservedAfterTerminal,
}

/// Preserve exact persist-gate denial without exposing the branch token.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum SchoolBreakPersistStepError {
    ForeignReceipt,
    ForeignWriter,
    WrongActor,
    MissingReceipt,
    Closed(SchoolBreakStep),
    AuthorityClosed {
        source: AdmittedDemandEventSchoolBreakEffectError,
        step: SchoolBreakStep,
    },
}

/// Classify local shared-writer rejection separately from driver errors.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum SchoolBreakPersistLocalError {
    InvalidTitle { phase: demand_event_persist::Phase },
    Protocol,
}

/// Retain only the data needed to classify one already-handed operation.
enum PendingSchoolBreakOperation {
    Fetch {
        sequence: u64,
        year: i32,
        url: String,
    },
    Cleanup {
        sequence: u64,
    },
    Persist {
        sequence: u64,
    },
}

/// Preserve one admitted cleanup acknowledgement without conflating failure kinds.
enum SchoolBreakCleanupReply<E> {
    Cleaned,
    Driver(E),
    InvalidResult(DemandEventPgResultError),
}

impl PendingSchoolBreakOperation {
    /// Return the opaque sequence used by the matching receipt.
    const fn sequence(&self) -> u64 {
        // every operation variant retains exactly one sequence
        match self {
            Self::Fetch { sequence, .. }
            | Self::Cleanup { sequence }
            | Self::Persist { sequence } => *sequence,
        }
    }

    /// Return the operation kind without exposing variant payloads.
    const fn kind(&self) -> SchoolBreakReceiptKind {
        // delivery methods compare this before consuming the pending operation
        match self {
            Self::Fetch { .. } => SchoolBreakReceiptKind::Fetch,
            Self::Cleanup { .. } => SchoolBreakReceiptKind::Cleanup,
            Self::Persist { .. } => SchoolBreakReceiptKind::Persist,
        }
    }
}

/// Own one exact school-break promise and all handed-off subeffects.
pub struct SchoolBreakRefresh<'y, C, P>
where
    C: school_job::PacificCalendar,
    P: SchoolBreakPort,
{
    owner: Rc<()>,
    port: P,
    job: Job<'y, C>,
    received_bytes: usize,
    token: Option<DemandEventRefreshToken>,
    next_sequence: u64,
    pending: Option<PendingSchoolBreakOperation>,
    pending_persist_writer: Option<Weak<()>>,
    serial_persistence: bool,
    callback: Option<Result<SchoolBreakRefreshResult, SchoolBreakError<P::Error>>>,
    settled: bool,
    authority_closed: bool,
}

impl<'y, C, P> SchoolBreakRefresh<'y, C, P>
where
    C: school_job::PacificCalendar,
    P: SchoolBreakPort,
{
    /// Construct a dormant branch around caller-owned years, calendar and window.
    pub fn new(
        years: &'y [i32],
        window: school_job::Window,
        calendar: &'y C,
        limits: school_job::Limits,
        port: P,
    ) -> Result<Self, school_job::Error> {
        Self::new_with_persistence_mode(years, window, calendar, limits, port, false)
    }

    /// Construct a branch whose persist handoff can finish only through the shared writer.
    pub fn new_serial_persistence(
        years: &'y [i32],
        window: school_job::Window,
        calendar: &'y C,
        limits: school_job::Limits,
        port: P,
    ) -> Result<Self, school_job::Error> {
        Self::new_with_persistence_mode(years, window, calendar, limits, port, true)
    }

    /// Share initialization while keeping the accepted raw persistence seam explicit.
    fn new_with_persistence_mode(
        years: &'y [i32],
        window: school_job::Window,
        calendar: &'y C,
        limits: school_job::Limits,
        port: P,
        serial_persistence: bool,
    ) -> Result<Self, school_job::Error> {
        let received_bytes = limits.school.ingress.received_bytes;
        Ok(Self {
            owner: Rc::new(()),
            port,
            job: Job::new(years, window, calendar, limits)?,
            received_bytes,
            token: None,
            next_sequence: 1,
            pending: None,
            pending_persist_writer: None,
            serial_persistence,
            callback: None,
            settled: false,
            authority_closed: false,
        })
    }

    /// Consume one exact HTTP result and gate every newly surfaced effect.
    pub fn deliver_http<R, B, O>(
        &mut self,
        actor: &mut AdmittedDemandEventRefresh,
        scheduler: &SchedulerOwnership,
        receipt: &SchoolBreakReceipt,
        receive: R,
    ) -> Result<SchoolBreakStep, SchoolBreakDeliveryError>
    where
        R: FnOnce() -> Result<SchoolBreakHttpResponse<B>, P::Error>,
        B: FnOnce(usize) -> Result<O, P::Error>,
        O: AsRef<[u8]>,
    {
        self.validate_delivery(actor, receipt, SchoolBreakReceiptKind::Fetch)?;
        let pending = self
            .pending
            .take()
            .expect("validated school receipt remains pending");
        let PendingSchoolBreakOperation::Fetch { year, url, .. } = pending else {
            unreachable!("validated fetch receipt retains fetch metadata");
        };
        // a decided branch only retires known work and can never decide again
        if self.settled {
            return Ok(SchoolBreakStep::ObservedAfterTerminal);
        }
        // terminal outer custody closes new work without reading a response body
        if self.authority_closed || !actor.has_pending_school_breaks(self.token()) {
            self.authority_closed = true;
            return Ok(self.finish_controlled_stop_if_drained());
        }
        // confirmed owner loss retires this receipt without reading its body
        if !matches!(
            actor.observe_owner(scheduler),
            AdmittedDemandEventOwnerObservation::Current
        ) {
            self.authority_closed = true;
            return Ok(self.finish_controlled_stop_if_drained());
        }
        let response = match receive() {
            Ok(response) => response,
            Err(source) => {
                return Ok(self.finish_external_failure(
                    Effect::Fetch,
                    SchoolBreakError::RequestResult(source),
                ));
            }
        };
        // unsuccessful pages preserve fallback semantics without collecting their body
        if !(200..=299).contains(&response.status) {
            self.port.warn_unavailable(year, &url, response.status);
            return Ok(self.accept_response(actor, scheduler, response.status, &[]));
        }
        let body = match (response.body)(self.received_bytes) {
            Ok(body) => body,
            Err(source) => {
                return Ok(self.finish_external_failure(
                    Effect::Fetch,
                    SchoolBreakError::ResponseBody(source),
                ));
            }
        };
        Ok(self.accept_response(actor, scheduler, response.status, body.as_ref()))
    }

    /// Consume one exact cleanup result without inspecting it before authority passes.
    pub fn deliver_cleanup<R>(
        &mut self,
        actor: &mut AdmittedDemandEventRefresh,
        scheduler: &SchedulerOwnership,
        receipt: &SchoolBreakReceipt,
        receive: R,
    ) -> Result<SchoolBreakStep, SchoolBreakDeliveryError>
    where
        R: FnOnce() -> Result<(), P::Error>,
    {
        // preserve the accepted direct acknowledgement carrier
        self.deliver_cleanup_received(actor, scheduler, receipt, || match receive() {
            Ok(()) => SchoolBreakCleanupReply::Cleaned,
            Err(source) => SchoolBreakCleanupReply::Driver(source),
        })
    }

    /// Decode one raw PostgreSQL cleanup acknowledgement only after authority passes.
    pub fn deliver_cleanup_pg<'r, R>(
        &mut self,
        actor: &mut AdmittedDemandEventRefresh,
        scheduler: &SchedulerOwnership,
        receipt: &SchoolBreakReceipt,
        receive: R,
    ) -> Result<SchoolBreakStep, SchoolBreakDeliveryError>
    where
        R: FnOnce() -> Result<DemandEventPgTextResult<'r>, P::Error>,
    {
        // decode only after the shared cleanup gate invokes this closure
        self.deliver_cleanup_received(actor, scheduler, receipt, || match receive() {
            // reject physical shape locally without inventing a driver failure
            Ok(result) => match decode_school_cleanup_result(result) {
                Ok(_affected) => SchoolBreakCleanupReply::Cleaned,
                Err(source) => SchoolBreakCleanupReply::InvalidResult(source),
            },
            Err(source) => SchoolBreakCleanupReply::Driver(source),
        })
    }

    /// Share exact cleanup receipt and authority validation across reply carriers.
    fn deliver_cleanup_received<R>(
        &mut self,
        actor: &mut AdmittedDemandEventRefresh,
        scheduler: &SchedulerOwnership,
        receipt: &SchoolBreakReceipt,
        receive: R,
    ) -> Result<SchoolBreakStep, SchoolBreakDeliveryError>
    where
        R: FnOnce() -> SchoolBreakCleanupReply<P::Error>,
    {
        self.validate_delivery(actor, receipt, SchoolBreakReceiptKind::Cleanup)?;
        self.pending.take();
        // a decided branch only retires known work and can never decide again
        if self.settled {
            return Ok(SchoolBreakStep::ObservedAfterTerminal);
        }
        // terminal outer custody closes new work without reading a cleanup result
        if self.authority_closed || !actor.has_pending_school_breaks(self.token()) {
            self.authority_closed = true;
            return Ok(self.finish_controlled_stop_if_drained());
        }
        // owner loss retires the exact cleanup receipt before reading its result
        if !matches!(
            actor.observe_owner(scheduler),
            AdmittedDemandEventOwnerObservation::Current
        ) {
            self.authority_closed = true;
            return Ok(self.finish_controlled_stop_if_drained());
        }
        // acknowledge only one valid result carrier after every gate passes
        match receive() {
            SchoolBreakCleanupReply::Cleaned => {
                Ok(self.accept_answer(actor, scheduler, Answer::Cleaned))
            }
            SchoolBreakCleanupReply::Driver(source) => Ok(self
                .finish_external_failure(Effect::Cleanup, SchoolBreakError::CleanupResult(source))),
            SchoolBreakCleanupReply::InvalidResult(source) => Ok(self.finish_external_failure(
                Effect::Cleanup,
                SchoolBreakError::CleanupReplyShape(source),
            )),
        }
    }

    /// Consume one exact writer result without inspecting it before authority passes.
    pub fn deliver_persist<R>(
        &mut self,
        actor: &mut AdmittedDemandEventRefresh,
        scheduler: &SchedulerOwnership,
        receipt: &SchoolBreakReceipt,
        receive: R,
    ) -> Result<SchoolBreakStep, SchoolBreakDeliveryError>
    where
        R: FnOnce() -> Result<(), P::Error>,
    {
        self.validate_delivery(actor, receipt, SchoolBreakReceiptKind::Persist)?;
        // serial mode reserves even an unbound staged receipt for the shared writer
        if self.serial_persistence || self.pending_persist_writer.is_some() {
            return Err(SchoolBreakDeliveryError::WrongActor);
        }
        self.pending.take();
        // a decided branch only retires known work and can never decide again
        if self.settled {
            return Ok(SchoolBreakStep::ObservedAfterTerminal);
        }
        // terminal outer custody closes new work without reading a writer result
        if self.authority_closed || !actor.has_pending_school_breaks(self.token()) {
            self.authority_closed = true;
            return Ok(self.finish_controlled_stop_if_drained());
        }
        // owner loss retires the exact writer receipt before reading its result
        if !matches!(
            actor.observe_owner(scheduler),
            AdmittedDemandEventOwnerObservation::Current
        ) {
            self.authority_closed = true;
            return Ok(self.finish_controlled_stop_if_drained());
        }
        match receive() {
            Ok(()) => Ok(self.accept_answer(actor, scheduler, Answer::Persisted)),
            Err(source) => Ok(self
                .finish_external_failure(Effect::Persist, SchoolBreakError::PersistResult(source))),
        }
    }

    /// Return the one typed outer callback without making it replayable.
    pub fn take_callback(
        &mut self,
    ) -> Option<AdmittedDemandEventCallback<SchoolBreakError<P::Error>>> {
        let token = self.token?;
        self.callback
            .take()
            .map(|outcome| AdmittedDemandEventCallback::SchoolBreaks { token, outcome })
    }

    /// Retire one exact operation after the admitted actor transfers terminal custody.
    pub fn retire_terminal(
        &mut self,
        actor: &CompletedAdmittedDemandEventRefresh,
        receipt: &SchoolBreakReceipt,
    ) -> Result<SchoolBreakStep, SchoolBreakDeliveryError> {
        // instance identity rejects a foreign receipt without consuming current custody
        if !receipt.owner.ptr_eq(&Rc::downgrade(&self.owner)) {
            return Err(SchoolBreakDeliveryError::ForeignReceipt);
        }
        let token = self.token.ok_or(SchoolBreakDeliveryError::WrongActor)?;
        // completed actor identity is checked before consuming the rightful receipt
        if !actor.owns_school_breaks(token) {
            return Err(SchoolBreakDeliveryError::WrongActor);
        }
        let pending = self
            .pending
            .as_ref()
            .ok_or(SchoolBreakDeliveryError::MissingReceipt)?;
        // both sequence and kind must name the one outstanding operation
        if pending.sequence() != receipt.sequence {
            return Err(SchoolBreakDeliveryError::MissingReceipt);
        }
        if pending.kind() != receipt.kind {
            return Err(SchoolBreakDeliveryError::WrongKind);
        }
        // staged serial persistence can retire only through its bound writer identity
        if receipt.kind == SchoolBreakReceiptKind::Persist
            && (self.serial_persistence || self.pending_persist_writer.is_some())
        {
            return Err(SchoolBreakDeliveryError::WrongActor);
        }
        self.pending.take();
        self.authority_closed = true;
        Ok(self.finish_controlled_stop_if_drained())
    }

    /// Start only from the existing source-order effect call inside the outer gate.
    fn start(&mut self, token: DemandEventRefreshToken) {
        // a second call or cross-branch token cannot mutate the rightful branch
        if self.token.is_some() || token.branch() != DemandEventRefreshBranch::SchoolBreaks {
            return;
        }
        self.token = Some(token);
        // the initial GET or empty persistence is handed off inside the outer lease gate
        match self.dispatch_one() {
            Dispatched::Pending => {}
            Dispatched::Callback(outcome) => {
                self.settled = true;
                self.callback = Some(outcome);
            }
        }
    }

    /// Admit every later external operation through the exact school and lease gate.
    fn advance(
        &mut self,
        actor: &mut AdmittedDemandEventRefresh,
        scheduler: &SchedulerOwnership,
    ) -> SchoolBreakStep {
        let token = self.token();
        // terminal actions observe only accepted state and start no external effect
        match self.job.action() {
            Action::Complete(summary) => {
                self.settled = true;
                self.callback = Some(Ok(SchoolBreakRefreshResult {
                    events_written: summary.events_written,
                    official_events: summary.official_events,
                }));
                return SchoolBreakStep::CallbackReady;
            }
            Action::Stopped => {
                self.settled = true;
                self.callback = Some(Err(SchoolBreakError::Protocol));
                return SchoolBreakStep::CallbackReady;
            }
            Action::Fetch { .. } | Action::Cleanup(_) | Action::Persist(_) => {}
        }
        let admitted = actor.start_school_break_follow_up(scheduler, token, || self.dispatch_one());
        match admitted {
            Ok(Dispatched::Pending) => SchoolBreakStep::Pending,
            Ok(Dispatched::Callback(outcome)) => {
                self.settled = true;
                self.callback = Some(outcome);
                SchoolBreakStep::CallbackReady
            }
            Err(source) => {
                self.authority_closed = true;
                let stopped = self.finish_controlled_stop_if_drained();
                // a denied unhanded effect leaves no receipt to observe later
                if stopped == SchoolBreakStep::CallbackReady {
                    stopped
                } else {
                    SchoolBreakStep::AuthorityClosed(source)
                }
            }
        }
    }

    /// Execute at most one accepted OSPI-job action.
    fn dispatch_one(&mut self) -> Dispatched<P::Error> {
        let next = match self.job.action() {
            Action::Fetch { year, url, accept } => NextAction::Fetch {
                year,
                url: url.to_owned(),
                accept,
            },
            Action::Cleanup(cleanup) => NextAction::Cleanup(cleanup),
            Action::Persist(_) => NextAction::Persist,
            Action::Complete(summary) => NextAction::Complete(summary),
            Action::Stopped => NextAction::Stopped,
        };
        // owned fetch metadata ends the job borrow before any mutable dispatch
        match next {
            NextAction::Fetch { year, url, accept } => self.dispatch_fetch(year, url, accept),
            NextAction::Cleanup(cleanup) => self.dispatch_cleanup(cleanup),
            NextAction::Persist => self.dispatch_persist(),
            NextAction::Complete(summary) => Dispatched::Callback(Ok(SchoolBreakRefreshResult {
                events_written: summary.events_written,
                official_events: summary.official_events,
            })),
            NextAction::Stopped => Dispatched::Callback(Err(SchoolBreakError::Protocol)),
        }
    }

    /// Register one exact GET before exposing its receipt to runtime code.
    fn dispatch_fetch(
        &mut self,
        year: i32,
        url: String,
        accept: &'static str,
    ) -> Dispatched<P::Error> {
        let sequence = self.next_sequence();
        self.pending = Some(PendingSchoolBreakOperation::Fetch {
            sequence,
            year,
            url,
        });
        let receipt = self.receipt(sequence, SchoolBreakReceiptKind::Fetch);
        let PendingSchoolBreakOperation::Fetch { url, .. } = self
            .pending
            .as_ref()
            .expect("registered school fetch remains pending")
        else {
            unreachable!("registered school fetch retains fetch metadata");
        };
        let started = self.port.start_html(
            SchoolBreakRequest {
                method: SCHOOL_BREAK_METHOD,
                year,
                url,
                accept,
            },
            receipt,
        );
        // a rejected handoff never leaves a receipt that could be delivered later
        match started {
            Ok(()) => Dispatched::Pending,
            Err(source) => {
                self.pending.take();
                self.fail_job(Effect::Fetch);
                Dispatched::Callback(Err(SchoolBreakError::RequestStart(source)))
            }
        }
    }

    /// Plan and register one exact official-row cleanup.
    fn dispatch_cleanup(&mut self, cleanup: school_job::Cleanup) -> Dispatched<P::Error> {
        let plan = match plan_school_break_cleanup(cleanup) {
            Ok(plan) => plan,
            Err(source) => {
                self.fail_job(Effect::Cleanup);
                return Dispatched::Callback(Err(SchoolBreakError::CleanupPlan(source)));
            }
        };
        let sequence = self.next_sequence();
        self.pending = Some(PendingSchoolBreakOperation::Cleanup { sequence });
        let receipt = self.receipt(sequence, SchoolBreakReceiptKind::Cleanup);
        // cleanup acknowledgement gates the next year fetch through the OSPI job
        match self.port.start_cleanup(plan, receipt) {
            Ok(()) => Dispatched::Pending,
            Err(source) => {
                self.pending.take();
                self.fail_job(Effect::Cleanup);
                Dispatched::Callback(Err(SchoolBreakError::CleanupStart(source)))
            }
        }
    }

    /// Project and register one exact ordered batch for the shared writer.
    fn dispatch_persist(&mut self) -> Dispatched<P::Error> {
        let Action::Persist(rows) = self.job.action() else {
            return Dispatched::Callback(Err(SchoolBreakError::Protocol));
        };
        let mut projected = Vec::new();
        // preserve the OSPI job's exact final overlap and school-year insertion order
        if projected.try_reserve_exact(rows.len()).is_err() {
            drop(projected);
            self.fail_job(Effect::Persist);
            return Dispatched::Callback(Err(SchoolBreakError::Protocol));
        }
        // reject one unprojectable row before handing any partial batch to the writer
        for (index, row) in rows.iter().enumerate() {
            match school_break_demand_event(row) {
                Ok(event) => projected.push(event),
                Err(source) => {
                    drop(projected);
                    self.fail_job(Effect::Persist);
                    return Dispatched::Callback(Err(SchoolBreakError::PersistProjection {
                        index,
                        source,
                    }));
                }
            }
        }
        let sequence = self.next_sequence;
        self.next_sequence = self
            .next_sequence
            .checked_add(1)
            .expect("school-break receipt sequence exhausted");
        self.pending = Some(PendingSchoolBreakOperation::Persist { sequence });
        self.pending_persist_writer = None;
        let receipt = self.receipt(sequence, SchoolBreakReceiptKind::Persist);
        // the port must synchronously copy or stage borrowed rows for the shared writer
        match self.port.start_persist(&projected, receipt) {
            Ok(()) => Dispatched::Pending,
            Err(source) => {
                self.pending.take();
                self.pending_persist_writer = None;
                drop(projected);
                self.fail_job(Effect::Persist);
                Dispatched::Callback(Err(SchoolBreakError::PersistStart(source)))
            }
        }
    }

    /// Feed one accepted response into the OSPI job before dispatching its next action.
    fn accept_response(
        &mut self,
        actor: &mut AdmittedDemandEventRefresh,
        scheduler: &SchedulerOwnership,
        status: u16,
        body: &[u8],
    ) -> SchoolBreakStep {
        self.accept_answer(actor, scheduler, Answer::Response { status, body })
    }

    /// Feed one accepted answer into the OSPI job before dispatching its next action.
    fn accept_answer(
        &mut self,
        actor: &mut AdmittedDemandEventRefresh,
        scheduler: &SchedulerOwnership,
        answer: Answer<'_>,
    ) -> SchoolBreakStep {
        // local selection, calendar and limit failures reject this exact branch
        if let Err(source) = self.job.accept(answer) {
            self.settled = true;
            self.callback = Some(Err(SchoolBreakError::Job(source)));
            return SchoolBreakStep::CallbackReady;
        }
        self.advance(actor, scheduler)
    }

    /// Validate one live delivery without consuming a foreign, wrong-kind or replay receipt.
    fn validate_delivery(
        &self,
        actor: &AdmittedDemandEventRefresh,
        receipt: &SchoolBreakReceipt,
        expected: SchoolBreakReceiptKind,
    ) -> Result<(), SchoolBreakDeliveryError> {
        // instance identity prevents equal local sequences from crossing branches
        if !receipt.owner.ptr_eq(&Rc::downgrade(&self.owner)) {
            return Err(SchoolBreakDeliveryError::ForeignReceipt);
        }
        let token = self.token.ok_or(SchoolBreakDeliveryError::WrongActor)?;
        // a different admitted actor cannot consume the rightful operation receipt
        if !actor.owns_school_breaks(token) {
            return Err(SchoolBreakDeliveryError::WrongActor);
        }
        let pending = self
            .pending
            .as_ref()
            .ok_or(SchoolBreakDeliveryError::MissingReceipt)?;
        // adjacent and replayed sequences leave the rightful receipt pending
        if pending.sequence() != receipt.sequence {
            return Err(SchoolBreakDeliveryError::MissingReceipt);
        }
        // a method mismatch never consumes the receipt even when its sequence is exact
        if pending.kind() != expected || receipt.kind != expected {
            return Err(SchoolBreakDeliveryError::WrongKind);
        }
        Ok(())
    }

    /// Admit one shared-writer statement under the exact outer persist receipt.
    pub(super) fn start_persist_step<T>(
        &mut self,
        actor: &mut AdmittedDemandEventRefresh,
        scheduler: &SchedulerOwnership,
        receipt: &SchoolBreakReceipt,
        writer: &Weak<()>,
        start: impl FnOnce() -> T,
    ) -> Result<T, SchoolBreakPersistStepError> {
        // a receipt from another school bridge cannot consume rightful custody
        if !receipt.owner.ptr_eq(&Rc::downgrade(&self.owner)) {
            return Err(SchoolBreakPersistStepError::ForeignReceipt);
        }
        let token = self.token.ok_or(SchoolBreakPersistStepError::WrongActor)?;
        // a different outer actor cannot authorize this bridge's database work
        if !actor.owns_school_breaks(token) {
            return Err(SchoolBreakPersistStepError::WrongActor);
        }
        let Some(pending) = self.pending.as_ref() else {
            return Err(SchoolBreakPersistStepError::MissingReceipt);
        };
        // only the exact staged persistence receipt may bind a shared writer
        if pending.sequence() != receipt.sequence
            || pending.kind() != SchoolBreakReceiptKind::Persist
            || receipt.kind != SchoolBreakReceiptKind::Persist
        {
            return Err(SchoolBreakPersistStepError::MissingReceipt);
        }
        // only the first writer instance bound to this outer receipt can issue steps
        match self.pending_persist_writer.as_ref() {
            Some(bound) if !bound.ptr_eq(writer) => {
                return Err(SchoolBreakPersistStepError::ForeignWriter);
            }
            Some(_) => {}
            None if self.serial_persistence => {
                self.pending_persist_writer = Some(writer.clone());
            }
            None => return Err(SchoolBreakPersistStepError::ForeignWriter),
        }
        // terminal outer custody retires the writer without starting another statement
        if self.settled || self.authority_closed || !actor.has_pending_school_breaks(token) {
            self.pending.take();
            self.pending_persist_writer = None;
            self.authority_closed = true;
            let step = self.finish_controlled_stop_if_drained();
            return Err(SchoolBreakPersistStepError::Closed(step));
        }
        match actor.start_school_break_follow_up(scheduler, token, start) {
            Ok(value) => Ok(value),
            Err(source) => {
                // a denied unhanded statement retires the whole staged writer now
                self.pending.take();
                self.pending_persist_writer = None;
                self.authority_closed = true;
                let step = self.finish_controlled_stop_if_drained();
                Err(SchoolBreakPersistStepError::AuthorityClosed { source, step })
            }
        }
    }

    /// Settle one locally rejected writer without inventing a database failure.
    pub(super) fn finish_persist_local(
        &mut self,
        actor: &mut AdmittedDemandEventRefresh,
        scheduler: &SchedulerOwnership,
        receipt: &SchoolBreakReceipt,
        writer: &Weak<()>,
        source: SchoolBreakPersistLocalError,
    ) -> Result<SchoolBreakStep, SchoolBreakDeliveryError> {
        // the shared writer identity and original lease remain authoritative at finish
        if let Err(source) = self.start_persist_step(actor, scheduler, receipt, writer, || ()) {
            return persist_finish_gate(source);
        }
        self.pending.take();
        self.pending_persist_writer = None;
        self.fail_job(Effect::Persist);
        self.settled = true;
        self.callback = Some(Err(match source {
            SchoolBreakPersistLocalError::InvalidTitle { phase } => {
                SchoolBreakError::PersistInvalidTitle { phase }
            }
            SchoolBreakPersistLocalError::Protocol => SchoolBreakError::PersistProtocol,
        }));
        Ok(SchoolBreakStep::CallbackReady)
    }

    /// Finish one bound shared writer through the accepted OSPI job acknowledgement.
    pub(super) fn finish_serial_persist(
        &mut self,
        actor: &mut AdmittedDemandEventRefresh,
        scheduler: &SchedulerOwnership,
        receipt: &SchoolBreakReceipt,
        writer: &Weak<()>,
        result: Result<(), P::Error>,
    ) -> Result<SchoolBreakStep, SchoolBreakDeliveryError> {
        // the shared writer identity and original lease remain authoritative at finish
        if let Err(source) = self.start_persist_step(actor, scheduler, receipt, writer, || ()) {
            return persist_finish_gate(source);
        }
        self.pending.take();
        self.pending_persist_writer = None;
        Ok(match result {
            Ok(()) => self.accept_answer(actor, scheduler, Answer::Persisted),
            Err(source) => self
                .finish_external_failure(Effect::Persist, SchoolBreakError::PersistResult(source)),
        })
    }

    /// Retire a bound shared writer after terminal outer custody transfer.
    pub(super) fn retire_terminal_serial_persist(
        &mut self,
        actor: &CompletedAdmittedDemandEventRefresh,
        receipt: &SchoolBreakReceipt,
        writer: &Weak<()>,
    ) -> Result<SchoolBreakStep, SchoolBreakDeliveryError> {
        // a receipt from another school bridge cannot retire current custody
        if !receipt.owner.ptr_eq(&Rc::downgrade(&self.owner)) {
            return Err(SchoolBreakDeliveryError::ForeignReceipt);
        }
        let token = self.token.ok_or(SchoolBreakDeliveryError::WrongActor)?;
        // wrong completed actors cannot consume the exact outstanding writer
        if !actor.owns_school_breaks(token) {
            return Err(SchoolBreakDeliveryError::WrongActor);
        }
        let Some(pending) = self.pending.as_ref() else {
            return Err(SchoolBreakDeliveryError::MissingReceipt);
        };
        // adjacent or non-persist receipts leave staged serial custody untouched
        if pending.sequence() != receipt.sequence
            || pending.kind() != SchoolBreakReceiptKind::Persist
            || receipt.kind != SchoolBreakReceiptKind::Persist
        {
            return Err(SchoolBreakDeliveryError::MissingReceipt);
        }
        // terminal transfer may bind an unstarted serial writer exactly once
        match self.pending_persist_writer.as_ref() {
            Some(bound) if !bound.ptr_eq(writer) => {
                return Err(SchoolBreakDeliveryError::WrongActor);
            }
            Some(_) => {}
            None if self.serial_persistence => {
                self.pending_persist_writer = Some(writer.clone());
            }
            None => return Err(SchoolBreakDeliveryError::WrongActor),
        }
        self.pending.take();
        self.pending_persist_writer = None;
        self.authority_closed = true;
        Ok(self.finish_controlled_stop_if_drained())
    }

    /// Convert a handed-off runtime failure into the source error after stopping the job.
    fn finish_external_failure(
        &mut self,
        effect: Effect,
        error: SchoolBreakError<P::Error>,
    ) -> SchoolBreakStep {
        self.fail_job(effect);
        self.settled = true;
        self.callback = Some(Err(error));
        SchoolBreakStep::CallbackReady
    }

    /// Stop the accepted job after one external operation fails or cannot start.
    fn fail_job(&mut self, effect: Effect) {
        let _terminal = self.job.accept(Answer::Failed(effect));
    }

    /// Return the exact school token retained from the source-order start.
    fn token(&self) -> DemandEventRefreshToken {
        self.token.expect("started school bridge retains its token")
    }

    /// Allocate one nonzero receipt sequence or fail closed on exhaustion.
    fn next_sequence(&mut self) -> u64 {
        let sequence = self.next_sequence;
        self.next_sequence = self
            .next_sequence
            .checked_add(1)
            .expect("school-break receipt sequence exhausted");
        sequence
    }

    /// Build one receipt bound to this branch instance and operation kind.
    fn receipt(&self, sequence: u64, kind: SchoolBreakReceiptKind) -> SchoolBreakReceipt {
        SchoolBreakReceipt {
            owner: Rc::downgrade(&self.owner),
            sequence,
            kind,
        }
    }

    /// Reject a stopped branch once every known external handoff is retired.
    fn finish_controlled_stop_if_drained(&mut self) -> SchoolBreakStep {
        // an unknown external outcome is failure evidence, never synthetic success
        if !self.settled && self.pending.is_none() {
            self.settled = true;
            self.callback = Some(Err(SchoolBreakError::ControlledStop));
            SchoolBreakStep::CallbackReady
        } else {
            SchoolBreakStep::ObservedAfterTerminal
        }
    }
}

/// Preserve either one outstanding operation or one typed branch callback.
enum Dispatched<E> {
    Pending,
    Callback(Result<SchoolBreakRefreshResult, SchoolBreakError<E>>),
}

/// End all OSPI-job borrows before mutating branch dispatch state.
enum NextAction {
    Fetch {
        year: i32,
        url: String,
        accept: &'static str,
    },
    Cleanup(school_job::Cleanup),
    Persist,
    Complete(school_job::Summary),
    Stopped,
}

/// Preserve exact school gate outcomes in the shared branch-neutral contract.
fn serial_gate(
    source: SchoolBreakPersistStepError,
) -> DemandEventSerialBridgeGate<SchoolBreakStep, AdmittedDemandEventSchoolBreakEffectError> {
    // translate only discriminators while retaining authority evidence and branch progress
    match source {
        SchoolBreakPersistStepError::ForeignReceipt => DemandEventSerialBridgeGate::ForeignReceipt,
        SchoolBreakPersistStepError::ForeignWriter => DemandEventSerialBridgeGate::ForeignWriter,
        SchoolBreakPersistStepError::WrongActor => DemandEventSerialBridgeGate::WrongActor,
        SchoolBreakPersistStepError::MissingReceipt => DemandEventSerialBridgeGate::MissingReceipt,
        SchoolBreakPersistStepError::Closed(step) => DemandEventSerialBridgeGate::Closed(step),
        SchoolBreakPersistStepError::AuthorityClosed { source, step } => {
            DemandEventSerialBridgeGate::AuthorityClosed {
                source,
                branch: step,
            }
        }
    }
}

/// Convert a terminal gate result without allowing a writer to retry it.
fn persist_finish_gate(
    source: SchoolBreakPersistStepError,
) -> Result<SchoolBreakStep, SchoolBreakDeliveryError> {
    // closed authority already produced the branch's one controlled-stop transition
    match source {
        SchoolBreakPersistStepError::Closed(step)
        | SchoolBreakPersistStepError::AuthorityClosed { step, .. } => Ok(step),
        SchoolBreakPersistStepError::ForeignReceipt => {
            Err(SchoolBreakDeliveryError::ForeignReceipt)
        }
        SchoolBreakPersistStepError::ForeignWriter | SchoolBreakPersistStepError::WrongActor => {
            Err(SchoolBreakDeliveryError::WrongActor)
        }
        SchoolBreakPersistStepError::MissingReceipt => {
            Err(SchoolBreakDeliveryError::MissingReceipt)
        }
    }
}

/// Map exact school receipt rejection onto the shared writer custody errors.
fn serial_delivery_error(source: SchoolBreakDeliveryError) -> DemandEventSerialWriterError {
    // method-kind mismatch is impossible for the writer's retained persist receipt
    match source {
        SchoolBreakDeliveryError::ForeignReceipt => DemandEventSerialWriterError::ForeignReceipt,
        SchoolBreakDeliveryError::WrongActor => DemandEventSerialWriterError::WrongActor,
        SchoolBreakDeliveryError::WrongKind | SchoolBreakDeliveryError::MissingReceipt => {
            DemandEventSerialWriterError::MissingReceipt
        }
    }
}

impl<C, P> serial_writer::sealed::Sealed for SchoolBreakRefresh<'_, C, P>
where
    C: school_job::PacificCalendar,
    P: SchoolBreakPort,
{
}

impl<C, P> DemandEventSerialBridge for SchoolBreakRefresh<'_, C, P>
where
    C: school_job::PacificCalendar,
    P: SchoolBreakPort,
{
    type Receipt = SchoolBreakReceipt;
    type Error = P::Error;
    type Step = SchoolBreakStep;
    type Authority = AdmittedDemandEventSchoolBreakEffectError;

    /// Delegate each SQL admission to the exact school receipt and lease gate.
    fn start_serial_step<T>(
        &mut self,
        actor: &mut AdmittedDemandEventRefresh,
        scheduler: &SchedulerOwnership,
        receipt: &Self::Receipt,
        writer: &Weak<()>,
        start: impl FnOnce() -> T,
    ) -> Result<T, DemandEventSerialBridgeGate<Self::Step, Self::Authority>> {
        self.start_persist_step(actor, scheduler, receipt, writer, start)
            .map_err(serial_gate)
    }

    /// Delegate one shared typed outcome to the accepted school completion seams.
    fn finish_serial_persist(
        &mut self,
        actor: &mut AdmittedDemandEventRefresh,
        scheduler: &SchedulerOwnership,
        receipt: Self::Receipt,
        writer: &Weak<()>,
        outcome: DemandEventSerialPersistOutcome<Self::Error>,
    ) -> Result<Self::Step, DemandEventSerialWriterError> {
        match outcome {
            DemandEventSerialPersistOutcome::Complete => SchoolBreakRefresh::finish_serial_persist(
                self,
                actor,
                scheduler,
                &receipt,
                writer,
                Ok(()),
            ),
            DemandEventSerialPersistOutcome::Driver(source) => {
                SchoolBreakRefresh::finish_serial_persist(
                    self,
                    actor,
                    scheduler,
                    &receipt,
                    writer,
                    Err(source),
                )
            }
            DemandEventSerialPersistOutcome::InvalidTitle { phase } => self.finish_persist_local(
                actor,
                scheduler,
                &receipt,
                writer,
                SchoolBreakPersistLocalError::InvalidTitle { phase },
            ),
            DemandEventSerialPersistOutcome::Protocol => self.finish_persist_local(
                actor,
                scheduler,
                &receipt,
                writer,
                SchoolBreakPersistLocalError::Protocol,
            ),
        }
        .map_err(serial_delivery_error)
    }

    /// Delegate terminal drain to the exact school writer retirement seam.
    fn retire_terminal_serial_persist(
        &mut self,
        actor: &CompletedAdmittedDemandEventRefresh,
        receipt: &Self::Receipt,
        writer: &Weak<()>,
    ) -> Result<Self::Step, DemandEventSerialWriterError> {
        SchoolBreakRefresh::retire_terminal_serial_persist(self, actor, receipt, writer)
            .map_err(serial_delivery_error)
    }
}

/// Replace only the school branch while delegating the existing sports effect.
pub struct SchoolBreakDemandEventEffects<'a, 'y, C, P, E>
where
    C: school_job::PacificCalendar,
    P: SchoolBreakPort,
{
    school: &'a mut SchoolBreakRefresh<'y, C, P>,
    remaining: &'a mut E,
}

impl<'a, 'y, C, P, E> SchoolBreakDemandEventEffects<'a, 'y, C, P, E>
where
    C: school_job::PacificCalendar,
    P: SchoolBreakPort,
{
    /// Pair the held school bridge with the existing sports starter.
    pub fn new(school: &'a mut SchoolBreakRefresh<'y, C, P>, remaining: &'a mut E) -> Self {
        Self { school, remaining }
    }
}

impl<C, P, E> DemandEventRefreshEffects for SchoolBreakDemandEventEffects<'_, '_, C, P, E>
where
    C: school_job::PacificCalendar,
    P: SchoolBreakPort,
    E: DemandEventRefreshEffects,
{
    /// Preserve the original sports branch implementation and source order.
    fn start_major_sports(&mut self, token: DemandEventRefreshToken) {
        self.remaining.start_major_sports(token);
    }

    /// Submit the first OSPI operation synchronously from the outer start callback.
    fn start_school_breaks(&mut self, token: DemandEventRefreshToken) {
        self.school.start(token);
    }
}
