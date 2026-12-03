//! Drive the accepted demand-event writer through one lease-gated SQL step at a time.

use std::rc::{Rc, Weak};

use demand_event_persist::{Action, Error as WriterError, Event, Phase, Reply, Stored, Writer};
use sports_provider_iso::Lookup;
use sports_provider_wire::JsonParser;

use crate::persistence::demand_event_pg_results::{
    DemandEventPgResultError, DemandEventPgTextResult, DemandEventPgWriteReply, decode_write_result,
};
use crate::persistence::demand_event_write_sql::{
    DemandEventWritePlanError, DemandEventWriteRows, DemandEventWriteSql, plan_demand_event_action,
};

use super::{
    admitted_demand_event_refresh::{
        AdmittedDemandEventRefresh, CompletedAdmittedDemandEventRefresh,
    },
    major_sports_refresh::{
        MajorSportsDeliveryError, MajorSportsPersistLocalError, MajorSportsPersistReceipt,
        MajorSportsPersistStepError, MajorSportsPort, MajorSportsRefresh, MajorSportsStep,
    },
    ownership::SchedulerOwnership,
    school_break_refresh::{
        SchoolBreakPort, SchoolBreakReceipt, SchoolBreakRefresh, SchoolBreakStep,
    },
};

/// Hand one already-planned statement to an injected PostgreSQL runtime.
pub trait DemandEventSerialSqlPort {
    type Error: 'static;

    /// Sample the application clock only for an insert or update plan.
    fn now_millis(&mut self) -> i64;

    /// Submit one statement; its receipt may be delivered only after this call returns.
    fn start_demand_event_sql(
        &mut self,
        plan: DemandEventWriteSql<'_>,
        receipt: DemandEventSqlReceipt,
    ) -> Result<(), Self::Error>;
}

/// Carry one move-only statement identity without exposing its sequence.
pub struct DemandEventSqlReceipt {
    owner: Weak<()>,
    sequence: u64,
}

impl std::fmt::Debug for DemandEventSqlReceipt {
    /// Hide actor internals while retaining an inspectable receipt type.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("DemandEventSqlReceipt").finish()
    }
}

/// Preserve the exact result shape expected by the current writer action.
#[derive(Debug)]
pub enum DemandEventSqlReply<'a, E> {
    Selected { row: Option<Stored<'a>>, rows: u64 },
    Written { rows: u64 },
    Failed(E),
}

/// Report either another outstanding statement or the exact outer branch transition.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DemandEventSerialWriterStep<Step, Authority> {
    Pending,
    Branch(Step),
    AuthorityClosed { source: Authority, branch: Step },
}

/// Preserve one branch's exact gate denial without exposing its private token.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum DemandEventSerialBridgeGate<Step, Authority> {
    ForeignReceipt,
    ForeignWriter,
    WrongActor,
    MissingReceipt,
    Closed(Step),
    AuthorityClosed { source: Authority, branch: Step },
}

/// Preserve local writer failures separately from one branch's database error.
#[derive(Debug)]
pub(super) enum DemandEventSerialPersistOutcome<E> {
    Complete,
    Driver(E),
    InvalidTitle { phase: Phase },
    Protocol,
}

/// Reject only custody or delivery misuse; source failures resolve the sports branch.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DemandEventSerialWriterError {
    ForeignReceipt,
    MissingReceipt,
    WrongActor,
    WrongReply,
    Terminal,
}

/// Prevent branches outside this jobs module from implementing the serial bridge.
pub(super) mod sealed {
    pub trait Sealed {}
}

/// Adapt one admitted demand-event branch to the shared exact SQL engine.
pub(super) trait DemandEventSerialBridge: sealed::Sealed {
    type Receipt: Clone;
    type Error: 'static;
    type Step;
    type Authority;

    /// Check and bind the exact outer receipt before evaluating one SQL handoff.
    fn start_serial_step<T>(
        &mut self,
        actor: &mut AdmittedDemandEventRefresh,
        scheduler: &SchedulerOwnership,
        receipt: &Self::Receipt,
        writer: &Weak<()>,
        start: impl FnOnce() -> T,
    ) -> Result<T, DemandEventSerialBridgeGate<Self::Step, Self::Authority>>;

    /// Settle the exact outer receipt with one typed writer outcome.
    fn finish_serial_persist(
        &mut self,
        actor: &mut AdmittedDemandEventRefresh,
        scheduler: &SchedulerOwnership,
        receipt: Self::Receipt,
        writer: &Weak<()>,
        outcome: DemandEventSerialPersistOutcome<Self::Error>,
    ) -> Result<Self::Step, DemandEventSerialWriterError>;

    /// Retire the exact bound outer receipt after terminal actor transfer.
    fn retire_terminal_serial_persist(
        &mut self,
        actor: &CompletedAdmittedDemandEventRefresh,
        receipt: &Self::Receipt,
        writer: &Weak<()>,
    ) -> Result<Self::Step, DemandEventSerialWriterError>;
}

/// Retain only the contract required to decode one handed-off SQL result.
struct PendingDemandEventSql {
    sequence: u64,
    phase: Phase,
    rows: DemandEventWriteRows,
}

/// Preserve a decoded reply or one local physical-result rejection.
enum ReceivedDemandEventSqlReply<'a, E> {
    Reply(DemandEventSqlReply<'a, E>),
    InvalidResult(DemandEventPgResultError),
}

/// Own the serial writer and its exact outer branch persistence receipt.
pub struct DemandEventSerialWriter<'a, R> {
    owner: Rc<()>,
    writer: Writer<'a>,
    outer_receipt: Option<R>,
    next_sequence: u64,
    pending: Option<PendingDemandEventSql>,
    terminal: bool,
}

impl<'a, R> DemandEventSerialWriter<'a, R>
where
    R: Clone,
{
    /// Preserve the generic fixture constructor only for sealed bridge tests.
    #[cfg(test)]
    #[allow(
        dead_code,
        reason = "the separate decoded-writer source fixtures use this constructor"
    )]
    pub(super) fn new(events: &'a [Event<'a>], outer_receipt: R) -> Self {
        Self::stage(events, outer_receipt)
    }

    /// Stage one borrowed event batch and the bridge receipt that owns it.
    fn stage(events: &'a [Event<'a>], outer_receipt: R) -> Self {
        Self {
            owner: Rc::new(()),
            writer: Writer::new(events),
            outer_receipt: Some(outer_receipt),
            next_sequence: 1,
            pending: None,
            terminal: false,
        }
    }

    /// Start the first identity lookup under the original demand-event lease.
    fn begin_sealed<B, D>(
        &mut self,
        bridge: &mut B,
        actor: &mut AdmittedDemandEventRefresh,
        scheduler: &SchedulerOwnership,
        database: &mut D,
    ) -> Result<DemandEventSerialWriterStep<B::Step, B::Authority>, DemandEventSerialWriterError>
    where
        B: DemandEventSerialBridge<Receipt = R>,
        D: DemandEventSerialSqlPort<Error = B::Error>,
    {
        // a second begin cannot overlap or replay the first statement
        if self.terminal {
            return Err(DemandEventSerialWriterError::Terminal);
        }
        if self.pending.is_some() || self.next_sequence != 1 {
            return Err(DemandEventSerialWriterError::MissingReceipt);
        }
        self.dispatch(bridge, actor, scheduler, database)
    }

    /// Consume one exact SQL result and admit at most one following statement.
    #[cfg(test)]
    #[allow(
        dead_code,
        reason = "the separate decoded-writer source fixtures use this delivery helper"
    )]
    pub(super) fn deliver<'r, B, D, Receive>(
        &mut self,
        bridge: &mut B,
        actor: &mut AdmittedDemandEventRefresh,
        scheduler: &SchedulerOwnership,
        receipt: &DemandEventSqlReceipt,
        receive: Receive,
        database: &mut D,
    ) -> Result<DemandEventSerialWriterStep<B::Step, B::Authority>, DemandEventSerialWriterError>
    where
        B: DemandEventSerialBridge<Receipt = R>,
        D: DemandEventSerialSqlPort<Error = B::Error>,
        Receive: FnOnce() -> DemandEventSqlReply<'r, D::Error>,
    {
        self.deliver_received(
            bridge,
            actor,
            scheduler,
            receipt,
            |_| ReceivedDemandEventSqlReply::Reply(receive()),
            database,
        )
    }

    /// Decode one raw PostgreSQL result only after the exact delivery gate passes.
    fn deliver_pg_sealed<'r, B, D, Receive>(
        &mut self,
        bridge: &mut B,
        actor: &mut AdmittedDemandEventRefresh,
        scheduler: &SchedulerOwnership,
        receipt: &DemandEventSqlReceipt,
        receive: Receive,
        database: &mut D,
    ) -> Result<DemandEventSerialWriterStep<B::Step, B::Authority>, DemandEventSerialWriterError>
    where
        B: DemandEventSerialBridge<Receipt = R>,
        D: DemandEventSerialSqlPort<Error = B::Error>,
        Receive: FnOnce() -> Result<DemandEventPgTextResult<'r>, D::Error>,
    {
        self.deliver_received(
            bridge,
            actor,
            scheduler,
            receipt,
            // keep source failures distinct from physical result rejections
            |expected| match receive() {
                // decode only against the exact pending statement contract
                Ok(result) => match decode_write_result(expected, result) {
                    Ok(DemandEventPgWriteReply::Selected { row, rows }) => {
                        ReceivedDemandEventSqlReply::Reply(DemandEventSqlReply::Selected {
                            row,
                            rows,
                        })
                    }
                    Ok(DemandEventPgWriteReply::Written { rows }) => {
                        ReceivedDemandEventSqlReply::Reply(DemandEventSqlReply::Written { rows })
                    }
                    Err(source) => ReceivedDemandEventSqlReply::InvalidResult(source),
                },
                Err(source) => {
                    ReceivedDemandEventSqlReply::Reply(DemandEventSqlReply::Failed(source))
                }
            },
            database,
        )
    }

    /// Share exact receipt and authority validation across typed and raw results.
    fn deliver_received<'r, B, D, Receive>(
        &mut self,
        bridge: &mut B,
        actor: &mut AdmittedDemandEventRefresh,
        scheduler: &SchedulerOwnership,
        receipt: &DemandEventSqlReceipt,
        receive: Receive,
        database: &mut D,
    ) -> Result<DemandEventSerialWriterStep<B::Step, B::Authority>, DemandEventSerialWriterError>
    where
        B: DemandEventSerialBridge<Receipt = R>,
        D: DemandEventSerialSqlPort<Error = B::Error>,
        Receive: FnOnce(DemandEventWriteRows) -> ReceivedDemandEventSqlReply<'r, D::Error>,
    {
        // a receipt from another serial writer cannot consume current SQL custody
        if !receipt.owner.ptr_eq(&Rc::downgrade(&self.owner)) {
            return Err(DemandEventSerialWriterError::ForeignReceipt);
        }
        if self.terminal {
            return Err(DemandEventSerialWriterError::Terminal);
        }
        let Some(pending) = self.pending.as_ref() else {
            return Err(DemandEventSerialWriterError::MissingReceipt);
        };
        // a stale sequence cannot consume the rightful outstanding statement
        if pending.sequence != receipt.sequence {
            return Err(DemandEventSerialWriterError::MissingReceipt);
        }
        let outer_receipt = self
            .outer_receipt
            .as_ref()
            .ok_or(DemandEventSerialWriterError::Terminal)?;
        // authority is checked before reading or classifying the received database result
        let writer_owner = Rc::downgrade(&self.owner);
        match bridge.start_serial_step(actor, scheduler, outer_receipt, &writer_owner, || ()) {
            Ok(()) => {}
            Err(error) => {
                return match error {
                    DemandEventSerialBridgeGate::Closed(_)
                    | DemandEventSerialBridgeGate::AuthorityClosed { .. } => {
                        self.pending = None;
                        self.outer_receipt = None;
                        self.terminal = true;
                        gate_step(error)
                    }
                    _ => gate_step(error),
                };
            }
        }
        // a denied authority gate leaves both the receipt and unread reply with the runtime
        // an invalid physical result fails locally without advancing the writer
        let reply = match receive(pending.rows) {
            ReceivedDemandEventSqlReply::Reply(reply) => reply,
            ReceivedDemandEventSqlReply::InvalidResult(_source) => {
                self.pending.take();
                return self.finish(
                    bridge,
                    actor,
                    scheduler,
                    DemandEventSerialPersistOutcome::Protocol,
                );
            }
        };
        if !reply_kind_matches(&reply, pending) {
            return Err(DemandEventSerialWriterError::WrongReply);
        }
        let pending = self
            .pending
            .take()
            .expect("validated SQL receipt remains pending");
        // impossible cardinality consumes the physical reply and fails the batch closed
        if !reply_cardinality_matches(&reply, &pending) {
            return self.finish(
                bridge,
                actor,
                scheduler,
                DemandEventSerialPersistOutcome::Protocol,
            );
        }
        let outcome = match reply {
            DemandEventSqlReply::Selected { row, .. } => self.writer.reply(Reply::Selected(row)),
            DemandEventSqlReply::Written { .. } => self.writer.reply(Reply::Written),
            DemandEventSqlReply::Failed(source) => self.writer.reply(Reply::Failed(source)),
        };
        match outcome {
            Ok(()) => self.dispatch(bridge, actor, scheduler, database),
            Err(WriterError::External { cause, .. }) => self.finish(
                bridge,
                actor,
                scheduler,
                DemandEventSerialPersistOutcome::Driver(cause),
            ),
            Err(WriterError::InvalidTitle { phase }) => self.finish(
                bridge,
                actor,
                scheduler,
                DemandEventSerialPersistOutcome::InvalidTitle { phase },
            ),
            Err(WriterError::UnexpectedReply) => self.finish(
                bridge,
                actor,
                scheduler,
                DemandEventSerialPersistOutcome::Protocol,
            ),
        }
    }

    /// Retire one handed-off SQL reply after the outer actor becomes terminal.
    fn retire_terminal_sealed<B>(
        &mut self,
        bridge: &mut B,
        actor: &CompletedAdmittedDemandEventRefresh,
        receipt: &DemandEventSqlReceipt,
    ) -> Result<DemandEventSerialWriterStep<B::Step, B::Authority>, DemandEventSerialWriterError>
    where
        B: DemandEventSerialBridge<Receipt = R>,
    {
        // a receipt from another serial writer cannot retire current custody
        if !receipt.owner.ptr_eq(&Rc::downgrade(&self.owner)) {
            return Err(DemandEventSerialWriterError::ForeignReceipt);
        }
        if self.terminal {
            return Err(DemandEventSerialWriterError::Terminal);
        }
        let Some(pending) = self.pending.as_ref() else {
            return Err(DemandEventSerialWriterError::MissingReceipt);
        };
        // an adjacent or replayed sequence cannot consume the rightful SQL handoff
        if pending.sequence != receipt.sequence {
            return Err(DemandEventSerialWriterError::MissingReceipt);
        }
        let outer_receipt = self
            .outer_receipt
            .as_ref()
            .ok_or(DemandEventSerialWriterError::Terminal)?;
        let writer_owner = Rc::downgrade(&self.owner);
        let step = bridge.retire_terminal_serial_persist(actor, outer_receipt, &writer_owner)?;
        self.pending = None;
        self.outer_receipt = None;
        self.terminal = true;
        Ok(DemandEventSerialWriterStep::Branch(step))
    }

    /// Retire outer serial custody when terminal transfer precedes the first SQL handoff.
    fn retire_terminal_unstarted_sealed<B>(
        &mut self,
        bridge: &mut B,
        actor: &CompletedAdmittedDemandEventRefresh,
    ) -> Result<DemandEventSerialWriterStep<B::Step, B::Authority>, DemandEventSerialWriterError>
    where
        B: DemandEventSerialBridge<Receipt = R>,
    {
        // only a writer that has never handed off SQL may use the receipt-free terminal path
        if self.terminal {
            return Err(DemandEventSerialWriterError::Terminal);
        }
        if self.pending.is_some() || self.next_sequence != 1 {
            return Err(DemandEventSerialWriterError::MissingReceipt);
        }
        let outer_receipt = self
            .outer_receipt
            .as_ref()
            .ok_or(DemandEventSerialWriterError::Terminal)?;
        let writer_owner = Rc::downgrade(&self.owner);
        let step = bridge.retire_terminal_serial_persist(actor, outer_receipt, &writer_owner)?;
        self.outer_receipt = None;
        self.terminal = true;
        Ok(DemandEventSerialWriterStep::Branch(step))
    }

    /// Plan and hand off exactly one current writer action.
    fn dispatch<B, D>(
        &mut self,
        bridge: &mut B,
        actor: &mut AdmittedDemandEventRefresh,
        scheduler: &SchedulerOwnership,
        database: &mut D,
    ) -> Result<DemandEventSerialWriterStep<B::Step, B::Authority>, DemandEventSerialWriterError>
    where
        B: DemandEventSerialBridge<Receipt = R>,
        D: DemandEventSerialSqlPort<Error = B::Error>,
    {
        let action = self.writer.action();
        // terminal writer actions settle the one exact outer persistence receipt
        if matches!(action, Action::Done) {
            return self.finish(
                bridge,
                actor,
                scheduler,
                DemandEventSerialPersistOutcome::Complete,
            );
        }
        if matches!(action, Action::Stopped) {
            return self.finish(
                bridge,
                actor,
                scheduler,
                DemandEventSerialPersistOutcome::Protocol,
            );
        }
        let sequence = self.next_sequence;
        let Some(next_sequence) = sequence.checked_add(1) else {
            return self.finish(
                bridge,
                actor,
                scheduler,
                DemandEventSerialPersistOutcome::Protocol,
            );
        };
        let outer_receipt = self
            .outer_receipt
            .as_ref()
            .ok_or(DemandEventSerialWriterError::Terminal)?;
        let owner = Rc::downgrade(&self.owner);
        let writer_owner = Rc::downgrade(&self.owner);
        let started =
            bridge.start_serial_step(actor, scheduler, outer_receipt, &writer_owner, || {
                // writes sample time only after the outer lease admits this statement
                let clock = match action {
                    Action::Insert(_) | Action::Update { .. } => Some(database.now_millis()),
                    Action::Select { .. } => None,
                    Action::Done | Action::Stopped => {
                        unreachable!("terminal actions handled above")
                    }
                };
                let plan = plan_demand_event_action(action, clock)?
                    .ok_or(DemandEventWritePlanError::EmptyUpdate)?;
                let pending = PendingDemandEventSql {
                    sequence,
                    phase: plan.phase,
                    rows: plan.rows,
                };
                self.pending = Some(pending);
                let receipt = DemandEventSqlReceipt { owner, sequence };
                let submitted = database.start_demand_event_sql(plan, receipt);
                // a rejected handoff leaves no SQL receipt that can arrive later
                if submitted.is_err() {
                    self.pending = None;
                }
                submitted.map_err(DispatchError::Submission)
            });
        match started {
            Ok(Ok(())) => {
                self.next_sequence = next_sequence;
                Ok(DemandEventSerialWriterStep::Pending)
            }
            Ok(Err(DispatchError::Plan(source))) => {
                let local = match source {
                    DemandEventWritePlanError::InvalidTitle => {
                        DemandEventSerialPersistOutcome::InvalidTitle {
                            phase: action_phase(action),
                        }
                    }
                    _ => DemandEventSerialPersistOutcome::Protocol,
                };
                self.finish(bridge, actor, scheduler, local)
            }
            Ok(Err(DispatchError::Submission(source))) => self.finish(
                bridge,
                actor,
                scheduler,
                DemandEventSerialPersistOutcome::Driver(source),
            ),
            Err(error) => match error {
                DemandEventSerialBridgeGate::Closed(_)
                | DemandEventSerialBridgeGate::AuthorityClosed { .. } => {
                    self.pending = None;
                    self.outer_receipt = None;
                    self.terminal = true;
                    gate_step(error)
                }
                _ => gate_step(error),
            },
        }
    }

    /// Convert one terminal writer outcome into the branch's single typed callback.
    fn finish<B>(
        &mut self,
        bridge: &mut B,
        actor: &mut AdmittedDemandEventRefresh,
        scheduler: &SchedulerOwnership,
        outcome: DemandEventSerialPersistOutcome<B::Error>,
    ) -> Result<DemandEventSerialWriterStep<B::Step, B::Authority>, DemandEventSerialWriterError>
    where
        B: DemandEventSerialBridge<Receipt = R>,
    {
        let receipt = self
            .outer_receipt
            .as_ref()
            .cloned()
            .ok_or(DemandEventSerialWriterError::Terminal)?;
        let writer_owner = Rc::downgrade(&self.owner);
        let step =
            bridge.finish_serial_persist(actor, scheduler, receipt, &writer_owner, outcome)?;
        self.outer_receipt = None;
        self.terminal = true;
        Ok(DemandEventSerialWriterStep::Branch(step))
    }
}

impl<'a> DemandEventSerialWriter<'a, MajorSportsPersistReceipt> {
    /// Stage one sports persistence receipt without starting any physical effect.
    pub fn new_major_sports(
        events: &'a [Event<'a>],
        outer_receipt: MajorSportsPersistReceipt,
    ) -> Self {
        Self::stage(events, outer_receipt)
    }

    /// Start the sports writer through its sealed receipt, actor, writer and lease gates.
    pub fn begin<P, J, Z, D>(
        &mut self,
        bridge: &mut MajorSportsRefresh<'_, P, J, Z>,
        actor: &mut AdmittedDemandEventRefresh,
        scheduler: &SchedulerOwnership,
        database: &mut D,
    ) -> Result<
        DemandEventSerialWriterStep<
            MajorSportsStep,
            super::admitted_demand_event_refresh::AdmittedDemandEventMajorSportsEffectError,
        >,
        DemandEventSerialWriterError,
    >
    where
        P: MajorSportsPort,
        J: JsonParser,
        Z: Lookup,
        D: DemandEventSerialSqlPort<Error = P::Error>,
    {
        self.begin_sealed(bridge, actor, scheduler, database)
    }

    /// Deliver one raw sports PostgreSQL result through the exact pending receipt gate.
    pub fn deliver_pg<'r, P, J, Z, D, Receive>(
        &mut self,
        bridge: &mut MajorSportsRefresh<'_, P, J, Z>,
        actor: &mut AdmittedDemandEventRefresh,
        scheduler: &SchedulerOwnership,
        receipt: &DemandEventSqlReceipt,
        receive: Receive,
        database: &mut D,
    ) -> Result<
        DemandEventSerialWriterStep<
            MajorSportsStep,
            super::admitted_demand_event_refresh::AdmittedDemandEventMajorSportsEffectError,
        >,
        DemandEventSerialWriterError,
    >
    where
        P: MajorSportsPort,
        J: JsonParser,
        Z: Lookup,
        D: DemandEventSerialSqlPort<Error = P::Error>,
        Receive: FnOnce() -> Result<DemandEventPgTextResult<'r>, D::Error>,
    {
        self.deliver_pg_sealed(bridge, actor, scheduler, receipt, receive, database)
    }

    /// Retire a pending sports handoff after the admitted actor transfers terminal custody.
    pub fn retire_terminal<P, J, Z>(
        &mut self,
        bridge: &mut MajorSportsRefresh<'_, P, J, Z>,
        actor: &CompletedAdmittedDemandEventRefresh,
        receipt: &DemandEventSqlReceipt,
    ) -> Result<
        DemandEventSerialWriterStep<
            MajorSportsStep,
            super::admitted_demand_event_refresh::AdmittedDemandEventMajorSportsEffectError,
        >,
        DemandEventSerialWriterError,
    >
    where
        P: MajorSportsPort,
        J: JsonParser,
        Z: Lookup,
    {
        self.retire_terminal_sealed(bridge, actor, receipt)
    }

    /// Retire an unstarted sports writer only through its bound outer persistence receipt.
    pub fn retire_terminal_unstarted<P, J, Z>(
        &mut self,
        bridge: &mut MajorSportsRefresh<'_, P, J, Z>,
        actor: &CompletedAdmittedDemandEventRefresh,
    ) -> Result<
        DemandEventSerialWriterStep<
            MajorSportsStep,
            super::admitted_demand_event_refresh::AdmittedDemandEventMajorSportsEffectError,
        >,
        DemandEventSerialWriterError,
    >
    where
        P: MajorSportsPort,
        J: JsonParser,
        Z: Lookup,
    {
        self.retire_terminal_unstarted_sealed(bridge, actor)
    }
}

impl<'a> DemandEventSerialWriter<'a, SchoolBreakReceipt> {
    /// Stage one school persistence receipt without starting any physical effect.
    pub fn new_school_break(events: &'a [Event<'a>], outer_receipt: SchoolBreakReceipt) -> Self {
        Self::stage(events, outer_receipt)
    }

    /// Start the school writer through its sealed receipt, actor, writer and lease gates.
    pub fn begin<C, P, D>(
        &mut self,
        bridge: &mut SchoolBreakRefresh<'_, C, P>,
        actor: &mut AdmittedDemandEventRefresh,
        scheduler: &SchedulerOwnership,
        database: &mut D,
    ) -> Result<
        DemandEventSerialWriterStep<
            SchoolBreakStep,
            super::admitted_demand_event_refresh::AdmittedDemandEventSchoolBreakEffectError,
        >,
        DemandEventSerialWriterError,
    >
    where
        C: ospi_school_job::PacificCalendar,
        P: SchoolBreakPort,
        D: DemandEventSerialSqlPort<Error = P::Error>,
    {
        self.begin_sealed(bridge, actor, scheduler, database)
    }

    /// Deliver one raw school PostgreSQL result through the exact pending receipt gate.
    pub fn deliver_pg<'r, C, P, D, Receive>(
        &mut self,
        bridge: &mut SchoolBreakRefresh<'_, C, P>,
        actor: &mut AdmittedDemandEventRefresh,
        scheduler: &SchedulerOwnership,
        receipt: &DemandEventSqlReceipt,
        receive: Receive,
        database: &mut D,
    ) -> Result<
        DemandEventSerialWriterStep<
            SchoolBreakStep,
            super::admitted_demand_event_refresh::AdmittedDemandEventSchoolBreakEffectError,
        >,
        DemandEventSerialWriterError,
    >
    where
        C: ospi_school_job::PacificCalendar,
        P: SchoolBreakPort,
        D: DemandEventSerialSqlPort<Error = P::Error>,
        Receive: FnOnce() -> Result<DemandEventPgTextResult<'r>, D::Error>,
    {
        self.deliver_pg_sealed(bridge, actor, scheduler, receipt, receive, database)
    }

    /// Retire a pending school handoff after the admitted actor transfers terminal custody.
    pub fn retire_terminal<C, P>(
        &mut self,
        bridge: &mut SchoolBreakRefresh<'_, C, P>,
        actor: &CompletedAdmittedDemandEventRefresh,
        receipt: &DemandEventSqlReceipt,
    ) -> Result<
        DemandEventSerialWriterStep<
            SchoolBreakStep,
            super::admitted_demand_event_refresh::AdmittedDemandEventSchoolBreakEffectError,
        >,
        DemandEventSerialWriterError,
    >
    where
        C: ospi_school_job::PacificCalendar,
        P: SchoolBreakPort,
    {
        self.retire_terminal_sealed(bridge, actor, receipt)
    }

    /// Retire an unstarted school writer only through its bound outer persistence receipt.
    pub fn retire_terminal_unstarted<C, P>(
        &mut self,
        bridge: &mut SchoolBreakRefresh<'_, C, P>,
        actor: &CompletedAdmittedDemandEventRefresh,
    ) -> Result<
        DemandEventSerialWriterStep<
            SchoolBreakStep,
            super::admitted_demand_event_refresh::AdmittedDemandEventSchoolBreakEffectError,
        >,
        DemandEventSerialWriterError,
    >
    where
        C: ospi_school_job::PacificCalendar,
        P: SchoolBreakPort,
    {
        self.retire_terminal_unstarted_sealed(bridge, actor)
    }
}

/// Preserve planner and driver failure kinds inside one admitted closure.
enum DispatchError<E> {
    Plan(DemandEventWritePlanError),
    Submission(E),
}

impl<E> From<DemandEventWritePlanError> for DispatchError<E> {
    /// Lift a local planning failure without relabeling it as a driver rejection.
    fn from(source: DemandEventWritePlanError) -> Self {
        Self::Plan(source)
    }
}

/// Reject a physical result kind that cannot match the outstanding writer phase.
fn reply_kind_matches<E>(
    reply: &DemandEventSqlReply<'_, E>,
    pending: &PendingDemandEventSql,
) -> bool {
    match reply {
        DemandEventSqlReply::Selected { .. } => pending.phase == Phase::Select,
        DemandEventSqlReply::Written { .. } => {
            matches!(pending.phase, Phase::Insert | Phase::Update)
        }
        DemandEventSqlReply::Failed(_) => true,
    }
}

/// Validate cardinality after accepting the physical result kind.
fn reply_cardinality_matches<E>(
    reply: &DemandEventSqlReply<'_, E>,
    pending: &PendingDemandEventSql,
) -> bool {
    match reply {
        DemandEventSqlReply::Selected { row, rows } => {
            pending.rows.accepts(*rows) && *rows == u64::from(row.is_some())
        }
        DemandEventSqlReply::Written { rows } => pending.rows.accepts(*rows),
        DemandEventSqlReply::Failed(_) => true,
    }
}

/// Return the phase named by one nonterminal writer action.
fn action_phase(action: Action<'_>) -> Phase {
    match action {
        Action::Select { .. } => Phase::Select,
        Action::Insert(_) => Phase::Insert,
        Action::Update { .. } => Phase::Update,
        Action::Done | Action::Stopped => unreachable!("terminal actions have no SQL phase"),
    }
}

/// Convert an internal bridge gate result without losing authority evidence.
fn gate_step<Step, Authority>(
    error: DemandEventSerialBridgeGate<Step, Authority>,
) -> Result<DemandEventSerialWriterStep<Step, Authority>, DemandEventSerialWriterError> {
    match error {
        DemandEventSerialBridgeGate::ForeignReceipt => {
            Err(DemandEventSerialWriterError::ForeignReceipt)
        }
        DemandEventSerialBridgeGate::ForeignWriter => {
            Err(DemandEventSerialWriterError::ForeignReceipt)
        }
        DemandEventSerialBridgeGate::WrongActor => Err(DemandEventSerialWriterError::WrongActor),
        DemandEventSerialBridgeGate::MissingReceipt => {
            Err(DemandEventSerialWriterError::MissingReceipt)
        }
        DemandEventSerialBridgeGate::Closed(step) => Ok(DemandEventSerialWriterStep::Branch(step)),
        DemandEventSerialBridgeGate::AuthorityClosed { source, branch } => {
            Ok(DemandEventSerialWriterStep::AuthorityClosed { source, branch })
        }
    }
}

/// Convert the existing sports gate into the shared branch-neutral contract.
fn sports_gate(
    error: MajorSportsPersistStepError,
) -> DemandEventSerialBridgeGate<
    MajorSportsStep,
    super::admitted_demand_event_refresh::AdmittedDemandEventMajorSportsEffectError,
> {
    match error {
        MajorSportsPersistStepError::ForeignReceipt => DemandEventSerialBridgeGate::ForeignReceipt,
        MajorSportsPersistStepError::ForeignWriter => DemandEventSerialBridgeGate::ForeignWriter,
        MajorSportsPersistStepError::WrongActor => DemandEventSerialBridgeGate::WrongActor,
        MajorSportsPersistStepError::MissingReceipt => DemandEventSerialBridgeGate::MissingReceipt,
        MajorSportsPersistStepError::Closed(step) => DemandEventSerialBridgeGate::Closed(step),
        MajorSportsPersistStepError::AuthorityClosed { source, step } => {
            DemandEventSerialBridgeGate::AuthorityClosed {
                source,
                branch: step,
            }
        }
    }
}

/// Map the bridge's exact persist receipt rejection onto writer custody errors.
fn delivery_error(source: MajorSportsDeliveryError) -> DemandEventSerialWriterError {
    match source {
        MajorSportsDeliveryError::ForeignReceipt => DemandEventSerialWriterError::ForeignReceipt,
        MajorSportsDeliveryError::WrongActor => DemandEventSerialWriterError::WrongActor,
        MajorSportsDeliveryError::MissingReceipt => DemandEventSerialWriterError::MissingReceipt,
    }
}

impl<P, J, Z> sealed::Sealed for MajorSportsRefresh<'_, P, J, Z>
where
    P: MajorSportsPort,
    J: JsonParser,
    Z: Lookup,
{
}

impl<P, J, Z> DemandEventSerialBridge for MajorSportsRefresh<'_, P, J, Z>
where
    P: MajorSportsPort,
    J: JsonParser,
    Z: Lookup,
{
    type Receipt = MajorSportsPersistReceipt;
    type Error = P::Error;
    type Step = MajorSportsStep;
    type Authority =
        super::admitted_demand_event_refresh::AdmittedDemandEventMajorSportsEffectError;

    /// Delegate each SQL admission to the accepted sports receipt and lease gate.
    fn start_serial_step<T>(
        &mut self,
        actor: &mut AdmittedDemandEventRefresh,
        scheduler: &SchedulerOwnership,
        receipt: &Self::Receipt,
        writer: &Weak<()>,
        start: impl FnOnce() -> T,
    ) -> Result<T, DemandEventSerialBridgeGate<Self::Step, Self::Authority>> {
        self.start_persist_step(actor, scheduler, receipt, writer, start)
            .map_err(sports_gate)
    }

    /// Delegate the shared typed outcome to the accepted sports completion seams.
    fn finish_serial_persist(
        &mut self,
        actor: &mut AdmittedDemandEventRefresh,
        scheduler: &SchedulerOwnership,
        receipt: Self::Receipt,
        writer: &Weak<()>,
        outcome: DemandEventSerialPersistOutcome<Self::Error>,
    ) -> Result<Self::Step, DemandEventSerialWriterError> {
        match outcome {
            DemandEventSerialPersistOutcome::Complete => MajorSportsRefresh::finish_serial_persist(
                self,
                actor,
                scheduler,
                receipt,
                writer,
                Ok(()),
            ),
            DemandEventSerialPersistOutcome::Driver(source) => {
                MajorSportsRefresh::finish_serial_persist(
                    self,
                    actor,
                    scheduler,
                    receipt,
                    writer,
                    Err(source),
                )
            }
            DemandEventSerialPersistOutcome::InvalidTitle { phase } => self.finish_persist_local(
                actor,
                scheduler,
                receipt,
                writer,
                MajorSportsPersistLocalError::InvalidTitle { phase },
            ),
            DemandEventSerialPersistOutcome::Protocol => self.finish_persist_local(
                actor,
                scheduler,
                receipt,
                writer,
                MajorSportsPersistLocalError::Protocol,
            ),
        }
        .map_err(delivery_error)
    }

    /// Delegate terminal drain to the accepted exact sports writer retirement.
    fn retire_terminal_serial_persist(
        &mut self,
        actor: &CompletedAdmittedDemandEventRefresh,
        receipt: &Self::Receipt,
        writer: &Weak<()>,
    ) -> Result<Self::Step, DemandEventSerialWriterError> {
        MajorSportsRefresh::retire_terminal_serial_persist(self, actor, receipt, writer)
            .map_err(delivery_error)
    }
}
