//! Bind the accepted sports coordinator to one lease-gated demand-event branch.

use std::{
    collections::{HashMap, VecDeque},
    rc::{Rc, Weak},
};

use sports_provider_iso::Lookup;
use sports_provider_wire::{self as wire, BodyError, HttpResponse, JsonParser};
use sports_schedule::{Action, Job, Key, Phase, Reply, Row, Team, Window};

use super::{
    admitted_demand_event_refresh::{
        AdmittedDemandEventCallback, AdmittedDemandEventMajorSportsEffectError,
        AdmittedDemandEventOwnerObservation, AdmittedDemandEventRefresh,
        CompletedAdmittedDemandEventRefresh,
    },
    demand_event_refresh::{
        DemandEventRefreshBranch, DemandEventRefreshEffects, DemandEventRefreshToken,
        MajorSportsRefreshResult,
    },
    ownership::SchedulerOwnership,
};

/// Preserve the source fetch method rather than leaving it to a runtime default.
pub const MAJOR_SPORTS_METHOD: &str = "GET";

/// Carry one exact coordinator request into an injected HTTP runtime.
#[derive(Clone, Copy, Debug)]
pub struct MajorSportsRequest<'a> {
    pub method: &'static str,
    pub key: Key,
    pub url: &'a str,
    pub accept: &'static str,
}

/// Identify one handed-off provider request without exposing its generation.
#[derive(Clone)]
pub struct MajorSportsHttpReceipt {
    owner: Weak<()>,
    sequence: u64,
}

impl std::fmt::Debug for MajorSportsHttpReceipt {
    /// Hide actor internals while retaining an inspectable receipt type.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("MajorSportsHttpReceipt").finish()
    }
}

/// Identify the single serial demand-event writer handoff.
#[derive(Clone)]
pub struct MajorSportsPersistReceipt {
    owner: Weak<()>,
    sequence: u64,
}

impl std::fmt::Debug for MajorSportsPersistReceipt {
    /// Hide actor internals while retaining an inspectable receipt type.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("MajorSportsPersistReceipt").finish()
    }
}

/// Supply only the clock, HTTP, warning and existing serial-writer boundaries.
pub trait MajorSportsPort {
    type Error: 'static;

    /// Sample the parse-time clock used by the accepted ISO projection.
    fn now_millis(&mut self) -> i64;

    /// Hand one exact GET to the runtime; delivery must occur after this call returns.
    fn start_json(
        &mut self,
        request: MajorSportsRequest<'_>,
        receipt: MajorSportsHttpReceipt,
    ) -> Result<(), Self::Error>;

    /// Preserve the current per-team warning after a caught ESPN failure.
    fn warn(&mut self, team: Team, message: &str);

    /// Copy or synchronously stage the ordered rows for the existing serial writer.
    fn start_persist(
        &mut self,
        rows: &[Row],
        receipt: MajorSportsPersistReceipt,
    ) -> Result<(), Self::Error>;

    /// Render a rejected runtime handoff through the source's `String(error)` seam.
    fn render_error(&self, error: &Self::Error) -> String;
}

/// Preserve local guard failures separately from provider and writer failures.
#[derive(Debug)]
pub enum MajorSportsError<E> {
    InvalidStartToken,
    ControlledStop,
    RequestStart(E),
    PersistStart(E),
    PersistResult(E),
    PersistInvalidTitle { phase: demand_event_persist::Phase },
    PersistProtocol,
    Wire(wire::Error),
    Protocol,
    Limit,
    Coordinator { phase: Phase, cause: String },
}

/// Reject receipts that cannot name one live handoff in this bridge.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MajorSportsDeliveryError {
    ForeignReceipt,
    WrongActor,
    MissingReceipt,
}

/// Report bridge progress without turning authority loss into a source callback.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MajorSportsStep {
    Pending,
    CallbackReady,
    AuthorityClosed(AdmittedDemandEventMajorSportsEffectError),
    ObservedAfterTerminal,
}

/// Preserve exact persist-gate denial without exposing the branch token.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum MajorSportsPersistStepError {
    ForeignReceipt,
    ForeignWriter,
    WrongActor,
    MissingReceipt,
    Closed(MajorSportsStep),
    AuthorityClosed {
        source: AdmittedDemandEventMajorSportsEffectError,
        step: MajorSportsStep,
    },
}

struct PendingHttp {
    key: Key,
    url: String,
}

/// Own one exact major-sports promise and all handed-off subeffects.
pub struct MajorSportsRefresh<'w, P, J, Z>
where
    P: MajorSportsPort,
{
    owner: Rc<()>,
    port: P,
    parser: J,
    zone: Z,
    window: Window<'w>,
    text_limits: wire::DecodeLimits,
    shape_limits: sports_provider_shape::Limits,
    job: Job<'w>,
    token: Option<DemandEventRefreshToken>,
    next_sequence: u64,
    pending_http: HashMap<u64, PendingHttp>,
    pending_persist: Option<u64>,
    pending_persist_writer: Option<Weak<()>>,
    serial_persistence: bool,
    deferred_replies: VecDeque<(Key, Reply)>,
    deferred_error: Option<MajorSportsError<P::Error>>,
    callback: Option<Result<MajorSportsRefreshResult, MajorSportsError<P::Error>>>,
    settled: bool,
    authority_closed: bool,
}

impl<'w, P, J, Z> MajorSportsRefresh<'w, P, J, Z>
where
    P: MajorSportsPort,
    J: JsonParser,
    Z: Lookup,
{
    /// Construct a dormant branch around the reviewed window and safety limits.
    pub fn new(
        window: Window<'w>,
        port: P,
        parser: J,
        zone: Z,
        limits: wire::Limits,
        max_events: usize,
    ) -> Self {
        Self::new_with_persistence_mode(window, port, parser, zone, limits, max_events, false)
    }

    /// Construct a branch whose persist handoff can only finish through the serial writer.
    pub fn new_serial_persistence(
        window: Window<'w>,
        port: P,
        parser: J,
        zone: Z,
        limits: wire::Limits,
        max_events: usize,
    ) -> Self {
        Self::new_with_persistence_mode(window, port, parser, zone, limits, max_events, true)
    }

    /// Share initialization while keeping the legacy raw persistence seam explicit.
    fn new_with_persistence_mode(
        window: Window<'w>,
        port: P,
        parser: J,
        zone: Z,
        limits: wire::Limits,
        max_events: usize,
        serial_persistence: bool,
    ) -> Self {
        Self {
            owner: Rc::new(()),
            port,
            parser,
            zone,
            window,
            text_limits: limits.text,
            shape_limits: limits.shape,
            job: Job::new(window, max_events),
            token: None,
            next_sequence: 1,
            pending_http: HashMap::new(),
            pending_persist: None,
            pending_persist_writer: None,
            serial_persistence,
            deferred_replies: VecDeque::new(),
            deferred_error: None,
            callback: None,
            settled: false,
            authority_closed: false,
        }
    }

    /// Consume one exact HTTP response and gate every newly surfaced effect.
    pub fn deliver_http<B, C>(
        &mut self,
        actor: &mut AdmittedDemandEventRefresh,
        scheduler: &SchedulerOwnership,
        receipt: MajorSportsHttpReceipt,
        fetched: Result<HttpResponse<B>, String>,
    ) -> Result<MajorSportsStep, MajorSportsDeliveryError>
    where
        B: FnOnce(usize) -> Result<C, BodyError>,
        C: AsRef<[u8]>,
    {
        // instance identity prevents equal local sequences from crossing bridges
        if !receipt.owner.ptr_eq(&Rc::downgrade(&self.owner)) {
            return Err(MajorSportsDeliveryError::ForeignReceipt);
        }
        let token = self.token.ok_or(MajorSportsDeliveryError::WrongActor)?;
        // a different admitted actor cannot consume the rightful request receipt
        if !actor.owns_major_sports(token) {
            return Err(MajorSportsDeliveryError::WrongActor);
        }
        let pending = self
            .pending_http
            .remove(&receipt.sequence)
            .ok_or(MajorSportsDeliveryError::MissingReceipt)?;
        // a decided branch only retires known work and can never decide again
        if self.settled {
            return Ok(MajorSportsStep::ObservedAfterTerminal);
        }
        // terminal outer custody closes new work but still resolves the sports branch
        if self.authority_closed || !actor.has_pending_major_sports(token) {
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
        let reply = wire::project(
            wire::Request {
                key: pending.key,
                url: &pending.url,
                now_ms: self.port.now_millis(),
                window: self.window,
            },
            fetched,
            &self.parser,
            &self.zone,
            wire::Limits {
                text: self.text_limits,
                shape: self.shape_limits,
            },
        );
        let reply = match reply {
            Ok(reply) => reply,
            Err(source) => {
                self.settled = true;
                self.callback = Some(Err(MajorSportsError::Wire(source)));
                return Ok(MajorSportsStep::CallbackReady);
            }
        };
        // a consumed exact receipt must always resolve the outer sports promise
        if self.job.settle(pending.key, reply).is_err() {
            self.settled = true;
            self.callback = Some(Err(MajorSportsError::Protocol));
            return Ok(MajorSportsStep::CallbackReady);
        }
        Ok(self.advance(actor, scheduler))
    }

    /// Consume the exact serial-writer result and expose the branch callback.
    pub fn deliver_persist(
        &mut self,
        actor: &mut AdmittedDemandEventRefresh,
        scheduler: &SchedulerOwnership,
        receipt: MajorSportsPersistReceipt,
        result: Result<(), P::Error>,
    ) -> Result<MajorSportsStep, MajorSportsDeliveryError> {
        // bridge identity and exact sequence jointly reject foreign or replayed writes
        if !receipt.owner.ptr_eq(&Rc::downgrade(&self.owner)) {
            return Err(MajorSportsDeliveryError::ForeignReceipt);
        }
        let token = self.token.ok_or(MajorSportsDeliveryError::WrongActor)?;
        // reject the wrong outer actor before consuming writer acknowledgement custody
        if !actor.owns_major_sports(token) {
            return Err(MajorSportsDeliveryError::WrongActor);
        }
        if self.pending_persist != Some(receipt.sequence) {
            return Err(MajorSportsDeliveryError::MissingReceipt);
        }
        // an attached serial writer is the only authority allowed to finish this handoff
        if self.serial_persistence || self.pending_persist_writer.is_some() {
            return Err(MajorSportsDeliveryError::WrongActor);
        }
        self.pending_persist = None;
        // a decided branch only retires known work and can never decide again
        if self.settled {
            return Ok(MajorSportsStep::ObservedAfterTerminal);
        }
        // terminal outer custody closes new work but still resolves the sports branch
        if self.authority_closed || !actor.has_pending_major_sports(token) {
            self.authority_closed = true;
            return Ok(self.finish_controlled_stop_if_drained());
        }
        // owner loss retires the exact writer receipt before inspecting its result
        if !matches!(
            actor.observe_owner(scheduler),
            AdmittedDemandEventOwnerObservation::Current
        ) {
            self.authority_closed = true;
            return Ok(self.finish_controlled_stop_if_drained());
        }
        let projected = match result {
            Ok(()) => Ok(()),
            Err(source) => {
                let rendered = self.port.render_error(&source);
                self.deferred_error = Some(MajorSportsError::PersistResult(source));
                Err(rendered)
            }
        };
        // a consumed writer acknowledgement cannot be surfaced as retryable delivery
        if self.job.persisted(projected).is_err() {
            self.settled = true;
            self.callback = Some(Err(MajorSportsError::Protocol));
            return Ok(MajorSportsStep::CallbackReady);
        }
        Ok(self.advance(actor, scheduler))
    }

    /// Admit one serial-writer statement under the exact outer persist receipt.
    pub(super) fn start_persist_step<T>(
        &mut self,
        actor: &mut AdmittedDemandEventRefresh,
        scheduler: &SchedulerOwnership,
        receipt: &MajorSportsPersistReceipt,
        writer: &Weak<()>,
        start: impl FnOnce() -> T,
    ) -> Result<T, MajorSportsPersistStepError> {
        // a receipt from another bridge cannot consume or close rightful custody
        if !receipt.owner.ptr_eq(&Rc::downgrade(&self.owner)) {
            return Err(MajorSportsPersistStepError::ForeignReceipt);
        }
        let token = self.token.ok_or(MajorSportsPersistStepError::WrongActor)?;
        // a different outer actor cannot authorize this bridge's database work
        if !actor.owns_major_sports(token) {
            return Err(MajorSportsPersistStepError::WrongActor);
        }
        // a stale or replayed outer receipt leaves the current writer untouched
        if self.pending_persist != Some(receipt.sequence) {
            return Err(MajorSportsPersistStepError::MissingReceipt);
        }
        // only the first writer instance bound to this outer receipt can issue steps
        match self.pending_persist_writer.as_ref() {
            Some(bound) if !bound.ptr_eq(writer) => {
                return Err(MajorSportsPersistStepError::ForeignWriter);
            }
            Some(_) => {}
            None => self.pending_persist_writer = Some(writer.clone()),
        }
        // terminal outer custody retires the writer without starting another statement
        if self.settled || self.authority_closed || !actor.has_pending_major_sports(token) {
            self.pending_persist = None;
            self.pending_persist_writer = None;
            self.authority_closed = true;
            let step = self.finish_controlled_stop_if_drained();
            return Err(MajorSportsPersistStepError::Closed(step));
        }
        match actor.start_major_sports_follow_up(scheduler, token, start) {
            Ok(value) => Ok(value),
            Err(source) => {
                // the denied step was never handed off, so the whole writer can retire now
                self.pending_persist = None;
                self.pending_persist_writer = None;
                self.authority_closed = true;
                let step = self.finish_controlled_stop_if_drained();
                Err(MajorSportsPersistStepError::AuthorityClosed { source, step })
            }
        }
    }

    /// Settle a locally rejected writer without inventing a database failure.
    pub(super) fn finish_persist_local(
        &mut self,
        actor: &mut AdmittedDemandEventRefresh,
        scheduler: &SchedulerOwnership,
        receipt: MajorSportsPersistReceipt,
        writer: &Weak<()>,
        source: MajorSportsPersistLocalError,
    ) -> Result<MajorSportsStep, MajorSportsDeliveryError> {
        // validate this exact receipt and current authority before consuming it
        let admitted = self.start_persist_step(actor, scheduler, &receipt, writer, || ());
        if let Err(error) = admitted {
            return match error {
                MajorSportsPersistStepError::Closed(step)
                | MajorSportsPersistStepError::AuthorityClosed { step, .. } => Ok(step),
                MajorSportsPersistStepError::ForeignReceipt => {
                    Err(MajorSportsDeliveryError::ForeignReceipt)
                }
                MajorSportsPersistStepError::ForeignWriter
                | MajorSportsPersistStepError::WrongActor => {
                    Err(MajorSportsDeliveryError::WrongActor)
                }
                MajorSportsPersistStepError::MissingReceipt => {
                    Err(MajorSportsDeliveryError::MissingReceipt)
                }
            };
        }
        self.pending_persist = None;
        self.pending_persist_writer = None;
        self.deferred_error = Some(match source {
            MajorSportsPersistLocalError::InvalidTitle { phase } => {
                MajorSportsError::PersistInvalidTitle { phase }
            }
            MajorSportsPersistLocalError::Protocol => MajorSportsError::PersistProtocol,
        });
        // the coordinator must convert this local failure into its one outer callback
        if self
            .job
            .persisted(Err("local demand-event writer failure".to_owned()))
            .is_err()
        {
            self.settled = true;
            self.callback = Some(Err(MajorSportsError::Protocol));
            return Ok(MajorSportsStep::CallbackReady);
        }
        Ok(self.advance(actor, scheduler))
    }

    /// Finish one bound serial writer while rejecting raw receipt clones.
    pub(super) fn finish_serial_persist(
        &mut self,
        actor: &mut AdmittedDemandEventRefresh,
        scheduler: &SchedulerOwnership,
        receipt: MajorSportsPersistReceipt,
        writer: &Weak<()>,
        result: Result<(), P::Error>,
    ) -> Result<MajorSportsStep, MajorSportsDeliveryError> {
        // the same writer identity must own both the SQL steps and final acknowledgement
        let admitted = self.start_persist_step(actor, scheduler, &receipt, writer, || ());
        if let Err(error) = admitted {
            return match error {
                MajorSportsPersistStepError::Closed(step)
                | MajorSportsPersistStepError::AuthorityClosed { step, .. } => Ok(step),
                MajorSportsPersistStepError::ForeignReceipt => {
                    Err(MajorSportsDeliveryError::ForeignReceipt)
                }
                MajorSportsPersistStepError::ForeignWriter
                | MajorSportsPersistStepError::WrongActor => {
                    Err(MajorSportsDeliveryError::WrongActor)
                }
                MajorSportsPersistStepError::MissingReceipt => {
                    Err(MajorSportsDeliveryError::MissingReceipt)
                }
            };
        }
        self.pending_persist = None;
        self.pending_persist_writer = None;
        let projected = match result {
            Ok(()) => Ok(()),
            Err(source) => {
                let rendered = self.port.render_error(&source);
                self.deferred_error = Some(MajorSportsError::PersistResult(source));
                Err(rendered)
            }
        };
        // a bound writer result advances the same coordinator terminal as the old seam
        if self.job.persisted(projected).is_err() {
            self.settled = true;
            self.callback = Some(Err(MajorSportsError::Protocol));
            return Ok(MajorSportsStep::CallbackReady);
        }
        Ok(self.advance(actor, scheduler))
    }

    /// Return the one typed outer callback without making it replayable.
    pub fn take_callback(
        &mut self,
    ) -> Option<AdmittedDemandEventCallback<MajorSportsError<P::Error>>> {
        let token = self.token?;
        self.callback
            .take()
            .map(|outcome| AdmittedDemandEventCallback::MajorSports { token, outcome })
    }

    /// Retire one exact HTTP receipt after the admitted actor transfers terminal custody.
    pub fn retire_terminal_http(
        &mut self,
        actor: &CompletedAdmittedDemandEventRefresh,
        receipt: MajorSportsHttpReceipt,
    ) -> Result<MajorSportsStep, MajorSportsDeliveryError> {
        if !receipt.owner.ptr_eq(&Rc::downgrade(&self.owner)) {
            return Err(MajorSportsDeliveryError::ForeignReceipt);
        }
        let token = self.token.ok_or(MajorSportsDeliveryError::WrongActor)?;
        // completed actor identity is checked before consuming the rightful receipt
        if !actor.owns_major_sports(token) {
            return Err(MajorSportsDeliveryError::WrongActor);
        }
        self.pending_http
            .remove(&receipt.sequence)
            .ok_or(MajorSportsDeliveryError::MissingReceipt)?;
        self.authority_closed = true;
        Ok(self.finish_controlled_stop_if_drained())
    }

    /// Retire the exact writer receipt after terminal custody transfer without inspection.
    pub fn retire_terminal_persist(
        &mut self,
        actor: &CompletedAdmittedDemandEventRefresh,
        receipt: MajorSportsPersistReceipt,
    ) -> Result<MajorSportsStep, MajorSportsDeliveryError> {
        if !receipt.owner.ptr_eq(&Rc::downgrade(&self.owner)) {
            return Err(MajorSportsDeliveryError::ForeignReceipt);
        }
        let token = self.token.ok_or(MajorSportsDeliveryError::WrongActor)?;
        // completed actor identity is checked before consuming writer custody
        if !actor.owns_major_sports(token) {
            return Err(MajorSportsDeliveryError::WrongActor);
        }
        if self.pending_persist != Some(receipt.sequence) {
            return Err(MajorSportsDeliveryError::MissingReceipt);
        }
        // a completed outer actor still cannot steal a bound serial writer's custody
        if self.serial_persistence || self.pending_persist_writer.is_some() {
            return Err(MajorSportsDeliveryError::WrongActor);
        }
        self.pending_persist = None;
        self.authority_closed = true;
        Ok(self.finish_controlled_stop_if_drained())
    }

    /// Retire a bound serial writer after the outer actor transfers terminal custody.
    pub(super) fn retire_terminal_serial_persist(
        &mut self,
        actor: &CompletedAdmittedDemandEventRefresh,
        receipt: &MajorSportsPersistReceipt,
        writer: &Weak<()>,
    ) -> Result<MajorSportsStep, MajorSportsDeliveryError> {
        if !receipt.owner.ptr_eq(&Rc::downgrade(&self.owner)) {
            return Err(MajorSportsDeliveryError::ForeignReceipt);
        }
        let token = self.token.ok_or(MajorSportsDeliveryError::WrongActor)?;
        // wrong completed actors cannot consume the exact outstanding writer
        if !actor.owns_major_sports(token) {
            return Err(MajorSportsDeliveryError::WrongActor);
        }
        if self.pending_persist != Some(receipt.sequence) {
            return Err(MajorSportsDeliveryError::MissingReceipt);
        }
        // serial mode may bind the exact staged writer if terminal transfer beat first SQL
        match self.pending_persist_writer.as_ref() {
            Some(bound) if !bound.ptr_eq(writer) => {
                return Err(MajorSportsDeliveryError::WrongActor);
            }
            Some(_) => {}
            None if self.serial_persistence => {
                self.pending_persist_writer = Some(writer.clone());
            }
            None => return Err(MajorSportsDeliveryError::WrongActor),
        }
        self.pending_persist = None;
        self.pending_persist_writer = None;
        self.authority_closed = true;
        Ok(self.finish_controlled_stop_if_drained())
    }

    /// Start only from the existing source-order effect call inside the outer gate.
    fn start(&mut self, token: DemandEventRefreshToken) {
        // a second call or cross-branch token becomes a typed rejected promise
        if self.token.is_some() || token.branch() != DemandEventRefreshBranch::MajorSports {
            self.settled = true;
            self.callback = Some(Err(MajorSportsError::InvalidStartToken));
            return;
        }
        self.token = Some(token);
        let Action::Request { key, url, accept } = self.job.poll() else {
            self.settled = true;
            self.callback = Some(Err(MajorSportsError::Protocol));
            return;
        };
        // the initial MLB GET is synchronously handed off inside the outer lease gate
        if let Err(source) = self.submit_request(key, url, accept) {
            let rendered = self.port.render_error(&source);
            let _settled = self.job.settle(key, Reply::Failed(rendered));
            self.settled = true;
            self.callback = Some(Err(MajorSportsError::RequestStart(source)));
        }
    }

    /// Drain coordinator actions while separately admitting every external effect.
    fn advance(
        &mut self,
        actor: &mut AdmittedDemandEventRefresh,
        scheduler: &SchedulerOwnership,
    ) -> MajorSportsStep {
        let token = self.token.expect("started sports bridge retains its token");
        loop {
            // every queued action is consumed only inside the exact branch/lease closure
            let admitted =
                actor.start_major_sports_follow_up(scheduler, token, || self.dispatch_one());
            let dispatched = match admitted {
                Ok(dispatched) => dispatched,
                Err(source) => {
                    self.authority_closed = true;
                    let stopped = self.finish_controlled_stop_if_drained();
                    return if stopped == MajorSportsStep::CallbackReady {
                        stopped
                    } else {
                        MajorSportsStep::AuthorityClosed(source)
                    };
                }
            };
            match dispatched {
                Dispatched::Pending => return MajorSportsStep::Pending,
                Dispatched::Continue => {}
                Dispatched::Callback(outcome) => {
                    self.settled = true;
                    self.callback = Some(outcome);
                    return MajorSportsStep::CallbackReady;
                }
            }
        }
    }

    /// Execute at most one coordinator action after the outer actor admits it.
    fn dispatch_one(&mut self) -> Dispatched<P::Error> {
        match self.job.poll() {
            Action::Request { key, url, accept } => {
                // a rejected ESPN start is caught, warned and advanced by the coordinator
                match self.submit_request(key, url, accept) {
                    Ok(()) => Dispatched::Continue,
                    Err(source) => {
                        let rendered = self.port.render_error(&source);
                        if key == Key::Mlb {
                            Dispatched::Callback(Err(MajorSportsError::RequestStart(source)))
                        } else {
                            // drain sibling request starts before acknowledging this rejection
                            self.deferred_replies
                                .push_back((key, Reply::Failed(rendered)));
                            Dispatched::Continue
                        }
                    }
                }
            }
            Action::Warn { team, message } => {
                self.port.warn(team, &message);
                Dispatched::Continue
            }
            Action::Persist(rows) => {
                // use disjoint fields while `rows` keeps the coordinator borrowed
                let sequence = self.next_sequence;
                self.next_sequence = self
                    .next_sequence
                    .checked_add(1)
                    .expect("major-sports receipt sequence exhausted");
                self.pending_persist = Some(sequence);
                self.pending_persist_writer = None;
                let receipt = MajorSportsPersistReceipt {
                    owner: Rc::downgrade(&self.owner),
                    sequence,
                };
                let started = self.port.start_persist(rows, receipt);
                // a rejected handoff never leaves a writer acknowledgement slot
                if started.is_err() {
                    self.pending_persist = None;
                    self.pending_persist_writer = None;
                }
                match started {
                    Ok(()) => Dispatched::Continue,
                    Err(source) => {
                        let rendered = self.port.render_error(&source);
                        self.deferred_error = Some(MajorSportsError::PersistStart(source));
                        let persisted = self.job.persisted(Err(rendered));
                        if persisted.is_err() {
                            Dispatched::Callback(Err(MajorSportsError::Protocol))
                        } else {
                            Dispatched::Continue
                        }
                    }
                }
            }
            Action::Pending => {
                // only an empty coordinator queue may accept a synchronous start rejection
                if let Some((key, reply)) = self.deferred_replies.pop_front() {
                    if self.job.settle(key, reply).is_err() {
                        Dispatched::Callback(Err(MajorSportsError::Protocol))
                    } else {
                        Dispatched::Continue
                    }
                } else {
                    Dispatched::Pending
                }
            }
            Action::Done { events_written } => {
                Dispatched::Callback(Ok(MajorSportsRefreshResult { events_written }))
            }
            Action::Failed { phase, cause } => {
                let error =
                    self.deferred_error
                        .take()
                        .unwrap_or_else(|| MajorSportsError::Coordinator {
                            phase,
                            cause: cause.to_owned(),
                        });
                Dispatched::Callback(Err(error))
            }
            Action::Limit => Dispatched::Callback(Err(MajorSportsError::Limit)),
        }
    }

    /// Register one request before exposing its receipt to runtime code.
    fn submit_request(
        &mut self,
        key: Key,
        url: String,
        accept: &'static str,
    ) -> Result<(), P::Error> {
        let sequence = self.next_sequence();
        self.pending_http.insert(
            sequence,
            PendingHttp {
                key,
                url: url.clone(),
            },
        );
        let receipt = MajorSportsHttpReceipt {
            owner: Rc::downgrade(&self.owner),
            sequence,
        };
        let started = self.port.start_json(
            MajorSportsRequest {
                method: MAJOR_SPORTS_METHOD,
                key,
                url: &url,
                accept,
            },
            receipt,
        );
        // a rejected handoff never leaves a receipt that could be delivered later
        if started.is_err() {
            self.pending_http.remove(&sequence);
        }
        started
    }

    /// Allocate one nonzero receipt sequence or fail closed on exhaustion.
    fn next_sequence(&mut self) -> u64 {
        let sequence = self.next_sequence;
        self.next_sequence = self
            .next_sequence
            .checked_add(1)
            .expect("major-sports receipt sequence exhausted");
        sequence
    }

    /// Reject a stopped branch once every known external handoff is retired.
    fn finish_controlled_stop_if_drained(&mut self) -> MajorSportsStep {
        // an unknown external outcome is failure evidence, never a synthetic success
        if !self.settled && self.pending_http.is_empty() && self.pending_persist.is_none() {
            self.settled = true;
            self.callback = Some(Err(MajorSportsError::ControlledStop));
            MajorSportsStep::CallbackReady
        } else {
            MajorSportsStep::ObservedAfterTerminal
        }
    }
}

/// Classify local serial-writer rejection separately from driver errors.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum MajorSportsPersistLocalError {
    InvalidTitle { phase: demand_event_persist::Phase },
    Protocol,
}

enum Dispatched<E> {
    Pending,
    Continue,
    Callback(Result<MajorSportsRefreshResult, MajorSportsError<E>>),
}

/// Replace only the sports branch while delegating the existing school effect.
pub struct MajorSportsDemandEventEffects<'a, 'w, P, J, Z, E>
where
    P: MajorSportsPort,
{
    sports: &'a mut MajorSportsRefresh<'w, P, J, Z>,
    remaining: &'a mut E,
}

impl<'a, 'w, P, J, Z, E> MajorSportsDemandEventEffects<'a, 'w, P, J, Z, E>
where
    P: MajorSportsPort,
{
    /// Pair the held sports bridge with the existing school-break starter.
    pub fn new(sports: &'a mut MajorSportsRefresh<'w, P, J, Z>, remaining: &'a mut E) -> Self {
        Self { sports, remaining }
    }
}

impl<P, J, Z, E> DemandEventRefreshEffects for MajorSportsDemandEventEffects<'_, '_, P, J, Z, E>
where
    P: MajorSportsPort,
    J: JsonParser,
    Z: Lookup,
    E: DemandEventRefreshEffects,
{
    /// Submit MLB synchronously from the source-order outer start callback.
    fn start_major_sports(&mut self, token: DemandEventRefreshToken) {
        self.sports.start(token);
    }

    /// Preserve the original school branch implementation and start order.
    fn start_school_breaks(&mut self, token: DemandEventRefreshToken) {
        self.remaining.start_school_breaks(token);
    }
}
