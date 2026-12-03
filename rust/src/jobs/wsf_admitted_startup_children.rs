//! Drive concrete composite WSF children through one committed operation run.

use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
};

use super::{
    admin_operation::{LeaseOutcome, OperationStatus},
    admin_operation_run::{
        AdminOperationEffectAdmissionError, AdminOperationFinish, AdminOperationFinishError,
        AdminOperationRenewal, AdminOperationRenewalObservationError, AdminOperationRenewalOutcome,
        AdminOperationRenewalReceipt, AdminOperationRenewalStartError, AdminOperationRun,
        AdminOperationRunDatabase, AdminOperationRunFailure, AdminOperationRunInputs,
        AdminOperationRunPhase,
    },
    current_scheduler_job_sink::{
        CurrentSchedulerAdmittedOwnerOperation, CurrentSchedulerJobMetadata,
        CurrentSchedulerJobSource,
    },
    current_scheduler_registrations::{RegistrationTiming, SchedulerTask},
    current_scheduler_startup::CurrentSchedulerStartupExecution,
    ownership::{AdmissionError, SchedulerOwnership},
    wsf_admitted_long_child::{
        AdmittedWsfLongChild, WsfAdmittedLongBranchCompletion, WsfAdmittedLongChildCompletion,
        WsfAdmittedLongChildError, WsfAdmittedLongChildRetirement, WsfAdmittedLongChildStart,
        start_admitted_wsf_long_child,
    },
    wsf_admitted_notifying_body::{AdmittedWsfNotifyingBody, AdmittedWsfNotifyingStartupTransfer},
    wsf_admitted_schedule_child::{
        WsfAdmittedScheduleCompletion, WsfAdmittedScheduleCompletionReceipt,
        WsfAdmittedScheduleEffects, WsfAdmittedScheduleJoin, WsfAdmittedSchedulePairObservation,
        WsfAdmittedScheduleRunning, WsfAdmittedScheduleStart, WsfAdmittedScheduleStartError,
        WsfAdmittedScheduleSurvivorObservation, start_admitted_wsf_schedule_child,
    },
    wsf_long_refresh::{WsfLongRefreshEffects, WsfLongRefreshState},
    wsf_schedule_refresh::{
        WsfSchedulePairToken, WsfScheduleRefreshFinishError, WsfScheduleRefreshResult,
        WsfScheduleRefreshState,
    },
    wsf_short_refresh::{
        WSF_SHORT_REFRESH, WsfShortRefreshEffects, WsfShortRefreshInvocation,
        WsfShortRefreshRunError, WsfShortRefreshStart, WsfShortRefreshState,
    },
};

pub(super) use super::wsf_admitted_schedule_child::WsfSchedulePairFollowUpError;

/// Name the concrete child or cleanup gate currently retaining actor custody.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfStartupChildrenPhase {
    LongReady,
    LongPending,
    LongRetirementRequired,
    ShortReady,
    ShortPending,
    ScheduleReady,
    ScheduleJoined,
    ScheduleRunning,
    ScheduleRetirementRequired,
    Terminal,
}

/// Preserve the only two authorized sources without fabricating scheduler telemetry.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfAdmittedChildrenProvenance {
    Scheduler(CurrentSchedulerJobMetadata),
    ManualAdmin,
}

/// Record the exact concrete child sequence selected by the admitted logical operation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfAdmittedChildrenSequence {
    Full {
        short_invocation: WsfShortRefreshInvocation,
    },
    ScheduleOnly,
}

/// Retain one pending asynchronous child without exposing the operation finish boundary.
enum WsfStartupChildrenState {
    LongReady,
    LongPending(AdmittedWsfLongChild),
    LongRetirementRequired(AdmittedWsfLongChild),
    ShortReady,
    ShortPending {
        revoked: Arc<AtomicBool>,
        token: WsfStartupAsyncShortToken,
    },
    ScheduleReady,
    ScheduleJoined(WsfAdmittedScheduleJoin),
    ScheduleRunning(WsfAdmittedScheduleRunning),
    ScheduleRetirementRequired {
        child: WsfAdmittedScheduleRunning,
        outcome: LeaseOutcome,
    },
    Terminal {
        outcome: LeaseOutcome,
        schedule_survivors: Option<WsfAdmittedScheduleRunning>,
    },
}

/// Own the original committed controller while concrete WSF children advance.
#[must_use = "admitted WSF children must reach a terminal decision or retain child custody"]
pub struct AdmittedWsfStartupChildren {
    state_id: u64,
    next_short_sequence: u64,
    provenance: WsfAdmittedChildrenProvenance,
    run: AdminOperationRun,
    sequence: WsfAdmittedChildrenSequence,
    state: WsfStartupChildrenState,
}

static NEXT_WSF_STARTUP_CHILDREN_STATE_ID: AtomicU64 = AtomicU64::new(1);

impl AdmittedWsfStartupChildren {
    /// Transfer only an untouched notifying body's original run into concrete children.
    pub fn select(body: AdmittedWsfNotifyingBody) -> AdmittedWsfStartupChildrenSelection {
        // the legacy step path remains owner when any child was already attempted
        match body.into_startup_children_parts() {
            AdmittedWsfNotifyingStartupTransfer::Ready { run, metadata } => {
                AdmittedWsfStartupChildrenSelection::Accepted(Self::new(
                    run,
                    WsfAdmittedChildrenProvenance::Scheduler(metadata),
                    WsfAdmittedChildrenSequence::Full {
                        short_invocation: WsfShortRefreshInvocation::SchedulerActiveNotifying,
                    },
                ))
            }
            AdmittedWsfNotifyingStartupTransfer::Rejected(body) => {
                AdmittedWsfStartupChildrenSelection::Rejected(body)
            }
        }
    }

    /// Select current-owner notifying startup or standalone schedule work by exact logical key.
    pub fn select_scheduler_operation(
        admitted: CurrentSchedulerAdmittedOwnerOperation,
    ) -> AdmittedWsfSchedulerChildrenSelection {
        let run = admitted.run();
        // every supported scheduler sequence must already own the shared physical WSF row
        if run.lease_operation()
            != crate::api::admin_operations_route::AdminOperationName::WsfRefresh
        {
            return AdmittedWsfSchedulerChildrenSelection::Rejected(admitted);
        }
        let Some(sequence) = scheduler_sequence(admitted.metadata(), run.requested_operation())
        else {
            return AdmittedWsfSchedulerChildrenSelection::Rejected(admitted);
        };
        let (run, metadata) = admitted.into_parts();
        AdmittedWsfSchedulerChildrenSelection::Accepted(Self::new(
            run,
            WsfAdmittedChildrenProvenance::Scheduler(metadata),
            sequence,
        ))
    }

    /// Select an explicitly manual full or schedule-only operation from its admitted run.
    pub fn select_manual_operation(run: AdminOperationRun) -> AdmittedWsfManualChildrenSelection {
        // every supported manual sequence must already own the common physical WSF row
        if run.lease_operation()
            != crate::api::admin_operations_route::AdminOperationName::WsfRefresh
        {
            return AdmittedWsfManualChildrenSelection::Rejected(run);
        }
        let sequence = match run.requested_operation() {
            crate::api::admin_operations_route::AdminOperationName::WsfRefresh => {
                WsfAdmittedChildrenSequence::Full {
                    short_invocation: WsfShortRefreshInvocation::ManualNonNotifying,
                }
            }
            crate::api::admin_operations_route::AdminOperationName::ScheduleRefresh => {
                WsfAdmittedChildrenSequence::ScheduleOnly
            }
            _ => return AdmittedWsfManualChildrenSelection::Rejected(run),
        };
        AdmittedWsfManualChildrenSelection::Accepted(Self::new(
            run,
            WsfAdmittedChildrenProvenance::ManualAdmin,
            sequence,
        ))
    }

    /// Return explicit scheduler or manual provenance without synthesizing metadata.
    pub const fn provenance(&self) -> WsfAdmittedChildrenProvenance {
        self.provenance
    }

    /// Return scheduler metadata only when the admitted source actually supplied it.
    pub const fn scheduler_metadata(&self) -> Option<CurrentSchedulerJobMetadata> {
        // manual admin work deliberately has no scheduler registration or fire metadata
        match self.provenance {
            WsfAdmittedChildrenProvenance::Scheduler(metadata) => Some(metadata),
            WsfAdmittedChildrenProvenance::ManualAdmin => None,
        }
    }

    /// Return the exact full or schedule-only child plan selected at admission.
    pub const fn sequence(&self) -> WsfAdmittedChildrenSequence {
        self.sequence
    }

    /// Borrow the exact committed lease controller without exposing terminal mutation.
    pub const fn run(&self) -> &AdminOperationRun {
        &self.run
    }

    /// Construct one actor state from a validated logical operation and explicit source.
    fn new(
        run: AdminOperationRun,
        provenance: WsfAdmittedChildrenProvenance,
        sequence: WsfAdmittedChildrenSequence,
    ) -> Self {
        // schedule-only work enters its actual child directly and cannot traverse long or short
        let state = match sequence {
            WsfAdmittedChildrenSequence::Full { .. } => WsfStartupChildrenState::LongReady,
            WsfAdmittedChildrenSequence::ScheduleOnly => WsfStartupChildrenState::ScheduleReady,
        };
        Self {
            state_id: NEXT_WSF_STARTUP_CHILDREN_STATE_ID
                .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
                    current.checked_add(1)
                })
                .expect("WSF startup-children identity space exhausted"),
            next_short_sequence: 1,
            provenance,
            run,
            sequence,
            state,
        }
    }

    /// Report the concrete child or local cleanup gate currently retaining custody.
    pub const fn phase(&self) -> WsfStartupChildrenPhase {
        // project internal handles onto one copyable runtime discriminator
        match self.state {
            WsfStartupChildrenState::LongReady => WsfStartupChildrenPhase::LongReady,
            WsfStartupChildrenState::LongPending(_) => WsfStartupChildrenPhase::LongPending,
            WsfStartupChildrenState::LongRetirementRequired(_) => {
                WsfStartupChildrenPhase::LongRetirementRequired
            }
            WsfStartupChildrenState::ShortReady => WsfStartupChildrenPhase::ShortReady,
            WsfStartupChildrenState::ShortPending { .. } => WsfStartupChildrenPhase::ShortPending,
            WsfStartupChildrenState::ScheduleReady => WsfStartupChildrenPhase::ScheduleReady,
            WsfStartupChildrenState::ScheduleJoined(_) => WsfStartupChildrenPhase::ScheduleJoined,
            WsfStartupChildrenState::ScheduleRunning(_) => WsfStartupChildrenPhase::ScheduleRunning,
            WsfStartupChildrenState::ScheduleRetirementRequired { .. } => {
                WsfStartupChildrenPhase::ScheduleRetirementRequired
            }
            WsfStartupChildrenState::Terminal { .. } => WsfStartupChildrenPhase::Terminal,
        }
    }

    /// Issue one ordinary join-tracked heartbeat while the original run remains open.
    pub fn begin_renewal(
        &mut self,
    ) -> Result<AdminOperationRenewal, AdminOperationRenewalStartError> {
        self.run.begin_renewal()
    }

    /// Observe one heartbeat receipt and retain any pending child needing local retirement.
    pub fn observe_renewal<I, D>(
        &mut self,
        receipt: AdminOperationRenewalReceipt<I, D>,
    ) -> Result<AdminOperationRenewalOutcome<I, D>, AdminOperationRenewalObservationError> {
        let observed = self.run.observe_renewal(receipt);
        // confirmed token-fence loss closes the body but cannot discard a pending child handle
        if matches!(&observed, Ok(AdminOperationRenewalOutcome::Lost(_))) {
            self.mark_authority_lost();
        }
        observed
    }

    /// Start the actual long helper and block short work behind its complete barrier.
    pub fn start_long<E: WsfLongRefreshEffects>(
        &mut self,
        scheduler: &SchedulerOwnership,
        state: &mut WsfLongRefreshState,
        effects: &mut E,
    ) -> WsfStartupLongStart<E::Error> {
        // only the untouched first phase can reserve or launch long-refresh work
        if !matches!(self.state, WsfStartupChildrenState::LongReady) {
            return WsfStartupLongStart::NotReady {
                phase: self.phase(),
            };
        }
        // delegate every provider and barrier rule to the actual admitted child adapter
        match start_admitted_wsf_long_child(&mut self.run, scheduler, state, effects) {
            WsfAdmittedLongChildStart::Overlapping | WsfAdmittedLongChildStart::Completed => {
                self.state = WsfStartupChildrenState::ShortReady;
                WsfStartupLongStart::AdvancedToShort
            }
            WsfAdmittedLongChildStart::Pending(child) => {
                self.state = WsfStartupChildrenState::LongPending(child);
                WsfStartupLongStart::AwaitingBarrier
            }
            WsfAdmittedLongChildStart::Failed(source) => {
                self.set_terminal(LeaseOutcome::Failed);
                WsfStartupLongStart::Failed(source)
            }
        }
    }

    /// Observe one exact long-provider callback without advancing before both fulfill.
    pub fn complete_long_branch<E: WsfLongRefreshEffects>(
        &mut self,
        scheduler: &SchedulerOwnership,
        state: &mut WsfLongRefreshState,
        effects: &mut E,
        completion: WsfAdmittedLongBranchCompletion<E::Error>,
    ) -> WsfStartupLongCompletion<E::Error> {
        let WsfStartupChildrenState::LongPending(child) = &mut self.state else {
            return WsfStartupLongCompletion::NotPending {
                phase: self.phase(),
            };
        };
        let completion =
            child.complete_branch(&mut self.run, scheduler, state, effects, completion);
        // only the actual full barrier may expose the selected short child
        match completion {
            WsfAdmittedLongChildCompletion::StillPending => WsfStartupLongCompletion::StillPending,
            WsfAdmittedLongChildCompletion::Ignored => WsfStartupLongCompletion::Ignored,
            WsfAdmittedLongChildCompletion::Completed => {
                self.state = WsfStartupChildrenState::ShortReady;
                WsfStartupLongCompletion::AdvancedToShort
            }
            WsfAdmittedLongChildCompletion::Failed(source) => {
                self.set_terminal(LeaseOutcome::Failed);
                WsfStartupLongCompletion::Failed(source)
            }
        }
    }

    /// Clear only the pending long generation after an observed authority loss.
    pub fn retire_long_after_authority_loss<E: WsfLongRefreshEffects>(
        &mut self,
        state: &mut WsfLongRefreshState,
        effects: &mut E,
    ) -> WsfStartupLongRetirement {
        let prior = core::mem::replace(
            &mut self.state,
            WsfStartupChildrenState::Terminal {
                outcome: LeaseOutcome::Failed,
                schedule_survivors: None,
            },
        );
        // only the explicitly retained loss state owns a local generation to retire
        match prior {
            WsfStartupChildrenState::LongRetirementRequired(mut child) => {
                let retired = child.retire_after_authority_loss(state, effects);
                self.state = WsfStartupChildrenState::Terminal {
                    outcome: LeaseOutcome::Failed,
                    schedule_survivors: None,
                };
                WsfStartupLongRetirement::Retired(retired)
            }
            other => {
                self.state = other;
                WsfStartupLongRetirement::NotRequired {
                    phase: self.phase(),
                }
            }
        }
    }

    /// Run the selected notifying or non-notifying short helper without another lease.
    pub fn run_short<E: WsfShortRefreshEffects>(
        &mut self,
        scheduler: &SchedulerOwnership,
        state: &mut WsfShortRefreshState,
        effects: &mut E,
    ) -> WsfStartupShortRun<E::Error> {
        self.run_short_with(scheduler, |short_invocation| {
            let started = WSF_SHORT_REFRESH.start(scheduler, state, short_invocation);
            // process-local overlap remains a fulfilled source child
            let running = match started {
                Ok(WsfShortRefreshStart::Overlapping) => return Ok(()),
                Ok(WsfShortRefreshStart::Started(running)) => running,
                Err(source) => return Err(WsfStartupShortError::Admission(source)),
            };
            running
                .run(scheduler, state, effects)
                .map(|_| ())
                .map_err(WsfStartupShortError::Run)
        })
    }

    /// Admit the selected short child while retaining this controller outside its future.
    pub fn start_short_async(
        &mut self,
        scheduler: &SchedulerOwnership,
    ) -> WsfStartupAsyncShortStart {
        // serial full-refresh order forbids short until long completes or overlaps
        if !matches!(self.state, WsfStartupChildrenState::ShortReady) {
            return WsfStartupAsyncShortStart::NotReady {
                phase: self.phase(),
            };
        }
        let WsfAdmittedChildrenSequence::Full { short_invocation } = self.sequence else {
            return WsfStartupAsyncShortStart::NotReady {
                phase: self.phase(),
            };
        };
        // validate the original lease before the caller constructs its provider future
        if let Err(source) = self.run.start_new_effect(scheduler, || ()) {
            self.set_terminal(LeaseOutcome::Failed);
            return WsfStartupAsyncShortStart::Failed(WsfStartupShortError::EffectAdmission(
                source,
            ));
        }
        let token = WsfStartupAsyncShortToken {
            state_id: self.state_id,
            sequence: self.next_short_sequence,
        };
        let revoked = Arc::new(AtomicBool::new(false));
        self.next_short_sequence = self
            .next_short_sequence
            .checked_add(1)
            .expect("WSF startup short sequence exhausted");
        self.state = WsfStartupChildrenState::ShortPending {
            revoked: Arc::clone(&revoked),
            token,
        };
        WsfStartupAsyncShortStart::Started(WsfStartupAsyncShortReady {
            invocation: short_invocation,
            revoked,
            token,
        })
    }

    /// Advance to schedules only after the exact asynchronous short receipt settles.
    pub fn complete_short_async<E>(
        &mut self,
        completion: WsfStartupAsyncShortReceipt<E>,
    ) -> WsfStartupAsyncShortCompletion<E> {
        let WsfStartupChildrenState::ShortPending {
            revoked,
            token: expected,
        } = &self.state
        else {
            return WsfStartupAsyncShortCompletion::NotPending {
                phase: self.phase(),
                completion,
            };
        };
        // another actor or delayed generation cannot settle this pending child
        if *expected != completion.token {
            return WsfStartupAsyncShortCompletion::ReceiptMismatch(completion);
        }
        let revoked = revoked.load(Ordering::Acquire);
        // a known async result is the only transition out of short-pending custody
        match completion.result {
            // a lease loss cannot publish success or advance into schedule work
            Ok(()) if revoked => {
                let source = WsfStartupShortError::EffectAdmission(
                    AdminOperationEffectAdmissionError::Closed,
                );
                self.set_terminal(LeaseOutcome::Failed);
                WsfStartupAsyncShortCompletion::Failed(source)
            }
            Ok(()) => {
                self.state = WsfStartupChildrenState::ScheduleReady;
                WsfStartupAsyncShortCompletion::AdvancedToSchedule
            }
            Err(source) => {
                self.set_terminal(LeaseOutcome::Failed);
                WsfStartupAsyncShortCompletion::Failed(source)
            }
        }
    }

    /// run the selected short child through one supplied process-scoped supervisor.
    pub(super) fn run_short_with<E>(
        &mut self,
        scheduler: &SchedulerOwnership,
        run_short: impl FnOnce(WsfShortRefreshInvocation) -> Result<(), WsfStartupShortError<E>>,
    ) -> WsfStartupShortRun<E> {
        // serial full-refresh order forbids short until long completes or overlaps
        if !matches!(self.state, WsfStartupChildrenState::ShortReady) {
            return WsfStartupShortRun::NotReady {
                phase: self.phase(),
            };
        }
        let WsfAdmittedChildrenSequence::Full { short_invocation } = self.sequence else {
            return WsfStartupShortRun::NotReady {
                phase: self.phase(),
            };
        };
        let executed = self
            .run
            .start_new_effect(scheduler, || run_short(short_invocation));
        // every guard or actual short failure permanently suppresses schedules
        match executed {
            Ok(Ok(())) => {
                self.state = WsfStartupChildrenState::ScheduleReady;
                WsfStartupShortRun::AdvancedToSchedule
            }
            Ok(Err(source)) => {
                self.set_terminal(LeaseOutcome::Failed);
                WsfStartupShortRun::Failed(source)
            }
            Err(source) => {
                self.set_terminal(LeaseOutcome::Failed);
                WsfStartupShortRun::Failed(WsfStartupShortError::EffectAdmission(source))
            }
        }
    }

    /// Start the source-default service-date schedule child after actual short completion.
    pub fn start_schedule<E: WsfAdmittedScheduleEffects>(
        &mut self,
        scheduler: &SchedulerOwnership,
        state: &mut WsfScheduleRefreshState,
        effects: &mut E,
    ) -> WsfStartupScheduleStart<E::Error> {
        // the schedule service date and all-pairs work are forbidden before short fulfillment
        if !matches!(self.state, WsfStartupChildrenState::ScheduleReady) {
            return WsfStartupScheduleStart::NotReady {
                phase: self.phase(),
            };
        }
        let started = start_admitted_wsf_schedule_child(&mut self.run, scheduler, state, effects);
        // synchronous completion is the final source child; joins and pair work retain custody
        match started {
            Ok(WsfAdmittedScheduleStart::SkippedFresh) => {
                self.set_terminal(LeaseOutcome::Succeeded);
                WsfStartupScheduleStart::Completed(WsfStartupScheduleResult::SkippedFresh)
            }
            Ok(WsfAdmittedScheduleStart::CompletedEmpty(result)) => {
                self.set_terminal(LeaseOutcome::Succeeded);
                WsfStartupScheduleStart::Completed(WsfStartupScheduleResult::Completed(result))
            }
            Ok(WsfAdmittedScheduleStart::Joined(join)) => {
                self.state = WsfStartupChildrenState::ScheduleJoined(join);
                WsfStartupScheduleStart::AwaitingJoinedGeneration
            }
            Ok(WsfAdmittedScheduleStart::Running(child)) => {
                self.state = WsfStartupChildrenState::ScheduleRunning(child);
                WsfStartupScheduleStart::AwaitingPairBarrier
            }
            Err(source) => {
                self.set_terminal(LeaseOutcome::Failed);
                WsfStartupScheduleStart::Failed(source)
            }
        }
    }

    /// Observe an exact-generation join receipt without completing on mere initiation.
    pub fn observe_schedule_join(
        &mut self,
        scheduler: &SchedulerOwnership,
        receipt: &WsfAdmittedScheduleCompletionReceipt,
    ) -> WsfStartupScheduleJoinObservation {
        let WsfStartupChildrenState::ScheduleJoined(join) = &self.state else {
            return WsfStartupScheduleJoinObservation::NotJoined {
                phase: self.phase(),
            };
        };
        let Some(outcome) = join.observe(receipt).cloned() else {
            return WsfStartupScheduleJoinObservation::StillPending;
        };
        // a matching receipt still cannot settle the actor after its original owner is stale
        if let Err(source) = self.run.start_new_effect(scheduler, || ()) {
            self.set_terminal(LeaseOutcome::Failed);
            return WsfStartupScheduleJoinObservation::AuthorityLost(source);
        }
        // only a matching published source-promise receipt resolves the joined schedule child
        match outcome {
            WsfAdmittedScheduleCompletion::Completed(result) => {
                self.set_terminal(LeaseOutcome::Succeeded);
                WsfStartupScheduleJoinObservation::Completed(result)
            }
            WsfAdmittedScheduleCompletion::Rejected => {
                self.set_terminal(LeaseOutcome::Failed);
                WsfStartupScheduleJoinObservation::Rejected
            }
            WsfAdmittedScheduleCompletion::Unknown => {
                self.set_terminal(LeaseOutcome::Failed);
                WsfStartupScheduleJoinObservation::Unknown
            }
        }
    }

    /// Observe one normal schedule-pair callback through the original shared run gate.
    pub fn observe_schedule_pair<E: WsfAdmittedScheduleEffects>(
        &mut self,
        scheduler: &SchedulerOwnership,
        state: &mut WsfScheduleRefreshState,
        effects: &mut E,
        token: WsfSchedulePairToken,
        outcome: Result<usize, E::Error>,
    ) -> WsfStartupSchedulePairObservation<E::Error> {
        self.observe_schedule_pair_with(
            scheduler,
            state,
            effects,
            token,
            outcome,
            |outcome, _effects| outcome,
        )
    }

    /// start one asynchronous pair follow-up without consuming its callback custody.
    pub(super) fn start_schedule_pair_follow_up<T>(
        &mut self,
        scheduler: &SchedulerOwnership,
        state: &WsfScheduleRefreshState,
        token: WsfSchedulePairToken,
        start: impl FnOnce() -> T,
    ) -> Result<T, WsfSchedulePairFollowUpError> {
        // only the live normal pair barrier can submit a new follow-up
        let WsfStartupChildrenState::ScheduleRunning(child) = &self.state else {
            return Err(WsfSchedulePairFollowUpError::NotRunning);
        };
        child.start_pair_follow_up(&mut self.run, scheduler, state, token, start)
    }

    /// Materialize one prepared pair only after the actor and pair gates accept it.
    pub(super) fn observe_schedule_pair_with<E: WsfAdmittedScheduleEffects, P>(
        &mut self,
        scheduler: &SchedulerOwnership,
        state: &mut WsfScheduleRefreshState,
        effects: &mut E,
        token: WsfSchedulePairToken,
        payload: P,
        materialize: impl FnOnce(P, &mut E) -> Result<usize, E::Error>,
    ) -> WsfStartupSchedulePairObservation<E::Error, P> {
        let prior = core::mem::replace(
            &mut self.state,
            WsfStartupChildrenState::Terminal {
                outcome: LeaseOutcome::Failed,
                schedule_survivors: None,
            },
        );
        let WsfStartupChildrenState::ScheduleRunning(mut child) = prior else {
            self.state = prior;
            return WsfStartupSchedulePairObservation::NotRunning {
                phase: self.phase(),
                outcome: payload,
            };
        };
        let observed = child.observe_pair_with(
            &mut self.run,
            scheduler,
            state,
            effects,
            (token, payload),
            materialize,
        );
        // first rejection publishes terminal failure but transfers any survivor pool explicitly
        match observed {
            WsfAdmittedSchedulePairObservation::Ignored => {
                self.state = WsfStartupChildrenState::ScheduleRunning(child);
                WsfStartupSchedulePairObservation::Ignored
            }
            WsfAdmittedSchedulePairObservation::Running => {
                self.state = WsfStartupChildrenState::ScheduleRunning(child);
                WsfStartupSchedulePairObservation::Running
            }
            WsfAdmittedSchedulePairObservation::Completed { receipt } => {
                let Some(result) = receipt.completed_result().cloned() else {
                    self.set_terminal(LeaseOutcome::Failed);
                    return WsfStartupSchedulePairObservation::ReceiptMismatch { receipt };
                };
                self.set_terminal(LeaseOutcome::Succeeded);
                WsfStartupSchedulePairObservation::Completed { receipt, result }
            }
            WsfAdmittedSchedulePairObservation::Rejected {
                background_settled,
                receipt,
                source,
            } => {
                let schedule_survivors = (!background_settled).then_some(child);
                self.set_terminal_with_schedule_survivors(LeaseOutcome::Failed, schedule_survivors);
                WsfStartupSchedulePairObservation::Rejected {
                    background_settled,
                    receipt,
                    source,
                }
            }
            WsfAdmittedSchedulePairObservation::CompletionFailed { receipt, source } => {
                self.set_terminal(LeaseOutcome::Failed);
                WsfStartupSchedulePairObservation::CompletionFailed { receipt, source }
            }
            WsfAdmittedSchedulePairObservation::AuthorityLost { receipt, source } => {
                self.set_terminal(LeaseOutcome::Failed);
                WsfStartupSchedulePairObservation::AuthorityLost { receipt, source }
            }
            WsfAdmittedSchedulePairObservation::SurvivorDrainRequired { outcome } => {
                self.state = WsfStartupChildrenState::ScheduleRunning(child);
                WsfStartupSchedulePairObservation::SurvivorDrainRequired { outcome }
            }
            WsfAdmittedSchedulePairObservation::AlreadySettled => {
                self.state = WsfStartupChildrenState::ScheduleRunning(child);
                WsfStartupSchedulePairObservation::AlreadySettled
            }
        }
    }

    /// Retire exact schedule-pool custody after observed shared authority loss.
    pub fn retire_schedule_after_authority_loss(
        &mut self,
        state: &mut WsfScheduleRefreshState,
    ) -> WsfStartupScheduleRetirement {
        let prior = core::mem::replace(
            &mut self.state,
            WsfStartupChildrenState::Terminal {
                outcome: LeaseOutcome::Failed,
                schedule_survivors: None,
            },
        );
        // only the explicit loss state may release its exact local single-flight generation
        match prior {
            WsfStartupChildrenState::ScheduleRetirementRequired { child, outcome } => {
                let receipt = child.abandon(state);
                self.state = WsfStartupChildrenState::Terminal {
                    outcome,
                    schedule_survivors: None,
                };
                WsfStartupScheduleRetirement::Retired { receipt }
            }
            other => {
                self.state = other;
                WsfStartupScheduleRetirement::NotRequired {
                    phase: self.phase(),
                }
            }
        }
    }

    /// Return a terminal decision only after no concrete child handle remains attached.
    pub const fn terminal_outcome(&self) -> Option<LeaseOutcome> {
        // pending concrete children cannot expose the token-fenced finish boundary
        match self.state {
            WsfStartupChildrenState::Terminal { outcome, .. } => Some(outcome),
            _ => None,
        }
    }

    /// Transfer terminal custody or preserve the still-pending concrete driver unchanged.
    pub fn into_terminal(self) -> AdmittedWsfStartupChildrenTerminalTransition {
        // only a terminal state may expose the original run to existing finish logic
        match self.state {
            WsfStartupChildrenState::Terminal {
                outcome,
                schedule_survivors,
            } => AdmittedWsfStartupChildrenTerminalTransition::Ready(
                CompletedAdmittedWsfStartupChildren {
                    outcome,
                    provenance: self.provenance,
                    run: self.run,
                    schedule_survivors,
                },
            ),
            _ => AdmittedWsfStartupChildrenTerminalTransition::Pending(self),
        }
    }

    /// Retain asynchronous child custody while closing all shared authority immediately.
    fn mark_authority_lost(&mut self) {
        // a pending async short permit must reject its next not-yet-started phase
        if let WsfStartupChildrenState::ShortPending { revoked, .. } = &self.state {
            revoked.store(true, Ordering::Release);
        }
        self.run.stop_heartbeat();
        let prior = core::mem::replace(
            &mut self.state,
            WsfStartupChildrenState::Terminal {
                outcome: LeaseOutcome::Failed,
                schedule_survivors: None,
            },
        );
        // only an active long barrier needs a later effects-aware local cleanup call
        self.state = match prior {
            WsfStartupChildrenState::LongPending(child) => {
                WsfStartupChildrenState::LongRetirementRequired(child)
            }
            WsfStartupChildrenState::LongRetirementRequired(child) => {
                WsfStartupChildrenState::LongRetirementRequired(child)
            }
            WsfStartupChildrenState::ShortPending { revoked, token } => {
                WsfStartupChildrenState::ShortPending { revoked, token }
            }
            WsfStartupChildrenState::ScheduleRunning(child) => {
                WsfStartupChildrenState::ScheduleRetirementRequired {
                    child,
                    outcome: LeaseOutcome::Failed,
                }
            }
            WsfStartupChildrenState::ScheduleRetirementRequired { child, outcome } => {
                WsfStartupChildrenState::ScheduleRetirementRequired { child, outcome }
            }
            WsfStartupChildrenState::Terminal {
                outcome,
                schedule_survivors: Some(child),
            } => WsfStartupChildrenState::ScheduleRetirementRequired { child, outcome },
            _ => WsfStartupChildrenState::Terminal {
                outcome: LeaseOutcome::Failed,
                schedule_survivors: None,
            },
        };
    }

    /// Close heartbeat and new-effect admission before publishing a body decision.
    fn set_terminal(&mut self, outcome: LeaseOutcome) {
        self.run.stop_heartbeat();
        self.state = WsfStartupChildrenState::Terminal {
            outcome,
            schedule_survivors: None,
        };
    }

    /// Publish a terminal body result while retaining already-handed schedule survivors.
    fn set_terminal_with_schedule_survivors(
        &mut self,
        outcome: LeaseOutcome,
        schedule_survivors: Option<WsfAdmittedScheduleRunning>,
    ) {
        self.run.stop_heartbeat();
        self.state = WsfStartupChildrenState::Terminal {
            outcome,
            schedule_survivors,
        };
    }
}

/// Select only the two sealed scheduler sources that own this concrete actor.
fn scheduler_sequence(
    metadata: CurrentSchedulerJobMetadata,
    operation: crate::api::admin_operations_route::AdminOperationName,
) -> Option<WsfAdmittedChildrenSequence> {
    let registration = metadata.registration();
    // the sealed registration task must agree with the acquired logical operation
    if registration.task != SchedulerTask::OwnerOperation(operation) {
        return None;
    }
    // timing, source class and canonical name jointly exclude passive or adjacent triggers
    match (operation, registration.timing, metadata.source()) {
        (
            crate::api::admin_operations_route::AdminOperationName::WsfNotifyingRefresh,
            RegistrationTiming::Immediate,
            CurrentSchedulerJobSource::Startup {
                execution: CurrentSchedulerStartupExecution::TrackedBackground,
            },
        ) if registration.name == "warm scheduler caches" => {
            Some(WsfAdmittedChildrenSequence::Full {
                short_invocation: WsfShortRefreshInvocation::SchedulerActiveNotifying,
            })
        }
        (
            crate::api::admin_operations_route::AdminOperationName::ScheduleRefresh,
            RegistrationTiming::Scheduled(_),
            CurrentSchedulerJobSource::Recurring { .. },
        ) if registration.name == "daily WSF schedule refresh" => {
            Some(WsfAdmittedChildrenSequence::ScheduleOnly)
        }
        _ => None,
    }
}

/// Return concrete startup custody or the untouched legacy body on invalid transfer.
#[must_use = "a rejected body still owns its committed operation run"]
pub enum AdmittedWsfStartupChildrenSelection {
    Accepted(AdmittedWsfStartupChildren),
    Rejected(AdmittedWsfNotifyingBody),
}

/// Return selected scheduler custody or the untouched admitted operation on mismatch.
#[must_use = "a rejected scheduler operation still owns its committed run"]
pub enum AdmittedWsfSchedulerChildrenSelection {
    Accepted(AdmittedWsfStartupChildren),
    Rejected(CurrentSchedulerAdmittedOwnerOperation),
}

/// Return selected manual custody or the untouched admitted run on mismatch.
#[must_use = "a rejected manual operation still owns its committed run"]
pub enum AdmittedWsfManualChildrenSelection {
    Accepted(AdmittedWsfStartupChildren),
    Rejected(AdminOperationRun),
}

/// Report whether the actual long helper advanced or retained its full barrier.
#[derive(Debug, Eq, PartialEq)]
pub enum WsfStartupLongStart<E> {
    AwaitingBarrier,
    AdvancedToShort,
    Failed(WsfAdmittedLongChildError<E>),
    NotReady { phase: WsfStartupChildrenPhase },
}

/// Report one exact long callback without implying completion for a partial barrier.
#[derive(Debug, Eq, PartialEq)]
pub enum WsfStartupLongCompletion<E> {
    StillPending,
    AdvancedToShort,
    Ignored,
    Failed(WsfAdmittedLongChildError<E>),
    NotPending { phase: WsfStartupChildrenPhase },
}

/// Report explicit local retirement after the shared lease was observed lost.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfStartupLongRetirement {
    Retired(WsfAdmittedLongChildRetirement),
    NotRequired { phase: WsfStartupChildrenPhase },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct WsfStartupAsyncShortToken {
    state_id: u64,
    sequence: u64,
}

/// Bind the selected invocation to the exact startup actor that admitted its future.
#[must_use = "the async startup-short permit must be consumed or retained"]
pub struct WsfStartupAsyncShortReady {
    invocation: WsfShortRefreshInvocation,
    revoked: Arc<AtomicBool>,
    token: WsfStartupAsyncShortToken,
}

impl WsfStartupAsyncShortReady {
    /// Return the original notifying or manual source without exposing token identity.
    pub const fn invocation(&self) -> WsfShortRefreshInvocation {
        self.invocation
    }

    /// Reject first poll after the retained startup controller observes lease loss.
    pub(super) fn is_revoked(&self) -> bool {
        self.revoked.load(Ordering::Acquire)
    }

    /// Bind one known provider result back to the startup actor that admitted it.
    pub(super) fn complete<E>(
        self,
        result: Result<(), WsfStartupShortError<E>>,
    ) -> WsfStartupAsyncShortReceipt<E> {
        WsfStartupAsyncShortReceipt {
            result,
            token: self.token,
        }
    }
}

/// Carry one startup-short result without exposing its actor identity.
pub struct WsfStartupAsyncShortReceipt<E> {
    result: Result<(), WsfStartupShortError<E>>,
    token: WsfStartupAsyncShortToken,
}

/// Report admission of an externally awaited short child without hiding its controller.
#[must_use = "a started async short permit still requires a terminal receipt"]
pub enum WsfStartupAsyncShortStart {
    Started(WsfStartupAsyncShortReady),
    Failed(WsfStartupShortError<core::convert::Infallible>),
    NotReady { phase: WsfStartupChildrenPhase },
}

/// Preserve a delayed or foreign permit instead of settling the wrong startup actor.
#[must_use = "async short completion retains unmatched permit custody"]
pub enum WsfStartupAsyncShortCompletion<E> {
    AdvancedToSchedule,
    Failed(WsfStartupShortError<E>),
    ReceiptMismatch(WsfStartupAsyncShortReceipt<E>),
    NotPending {
        phase: WsfStartupChildrenPhase,
        completion: WsfStartupAsyncShortReceipt<E>,
    },
}

/// Keep shared-run, local admission, and actual short-helper failure boundaries distinct.
#[derive(Debug, Eq, PartialEq)]
pub enum WsfStartupShortError<E> {
    EffectAdmission(AdminOperationEffectAdmissionError),
    Admission(AdmissionError),
    Run(WsfShortRefreshRunError<E>),
}

/// Report the serial transition from actual short work to schedule-cache work.
#[derive(Debug, Eq, PartialEq)]
pub enum WsfStartupShortRun<E> {
    AdvancedToSchedule,
    Failed(WsfStartupShortError<E>),
    NotReady { phase: WsfStartupChildrenPhase },
}

/// Preserve the final schedule child's source completion telemetry.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WsfStartupScheduleResult {
    SkippedFresh,
    Completed(WsfScheduleRefreshResult),
}

/// Report schedule initiation without treating a join as immediate completion.
pub enum WsfStartupScheduleStart<E> {
    Completed(WsfStartupScheduleResult),
    AwaitingJoinedGeneration,
    AwaitingPairBarrier,
    Failed(WsfAdmittedScheduleStartError<E>),
    NotReady { phase: WsfStartupChildrenPhase },
}

/// Report only an exact-generation source-promise receipt as joined completion.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WsfStartupScheduleJoinObservation {
    StillPending,
    Completed(WsfScheduleRefreshResult),
    Rejected,
    Unknown,
    AuthorityLost(AdminOperationEffectAdmissionError),
    NotJoined { phase: WsfStartupChildrenPhase },
}

/// Preserve pair-barrier, terminal receipt, and retained survivor-custody evidence.
pub enum WsfStartupSchedulePairObservation<E, P = Result<usize, E>> {
    Ignored,
    Running,
    Completed {
        receipt: WsfAdmittedScheduleCompletionReceipt,
        result: WsfScheduleRefreshResult,
    },
    Rejected {
        background_settled: bool,
        receipt: WsfAdmittedScheduleCompletionReceipt,
        source: E,
    },
    CompletionFailed {
        receipt: WsfAdmittedScheduleCompletionReceipt,
        source: WsfScheduleRefreshFinishError<E>,
    },
    AuthorityLost {
        receipt: Option<WsfAdmittedScheduleCompletionReceipt>,
        source: AdminOperationEffectAdmissionError,
    },
    SurvivorDrainRequired {
        outcome: P,
    },
    AlreadySettled,
    ReceiptMismatch {
        receipt: WsfAdmittedScheduleCompletionReceipt,
    },
    NotRunning {
        phase: WsfStartupChildrenPhase,
        outcome: P,
    },
}

/// Report exact schedule-pool cleanup after an observed lease or owner loss.
pub enum WsfStartupScheduleRetirement {
    Retired {
        receipt: Option<WsfAdmittedScheduleCompletionReceipt>,
    },
    NotRequired {
        phase: WsfStartupChildrenPhase,
    },
}

/// Preserve custody when terminal conversion is attempted before all work stops.
#[must_use = "a pending transition still owns the concrete WSF children"]
pub enum AdmittedWsfStartupChildrenTerminalTransition {
    Ready(CompletedAdmittedWsfStartupChildren),
    Pending(AdmittedWsfStartupChildren),
}

/// Carry the original stopped controller and terminal decision to existing finish logic.
#[must_use = "the completed WSF body still requires token-fenced lease finish"]
pub struct CompletedAdmittedWsfStartupChildren {
    outcome: LeaseOutcome,
    provenance: WsfAdmittedChildrenProvenance,
    run: AdminOperationRun,
    schedule_survivors: Option<WsfAdmittedScheduleRunning>,
}

impl CompletedAdmittedWsfStartupChildren {
    /// Return explicit scheduler or manual provenance retained through terminalization.
    pub const fn provenance(&self) -> WsfAdmittedChildrenProvenance {
        self.provenance
    }

    /// Return scheduler metadata only when the original admitted source supplied it.
    pub const fn scheduler_metadata(&self) -> Option<CurrentSchedulerJobMetadata> {
        // manual admin work deliberately remains free of invented scheduler telemetry
        match self.provenance {
            WsfAdmittedChildrenProvenance::Scheduler(metadata) => Some(metadata),
            WsfAdmittedChildrenProvenance::ManualAdmin => None,
        }
    }

    /// Return the concrete child sequence's terminal lease decision.
    pub const fn outcome(&self) -> LeaseOutcome {
        self.outcome
    }

    /// Borrow the stopped original controller for join inspection.
    pub const fn run(&self) -> &AdminOperationRun {
        &self.run
    }

    /// Report whether failed schedule workers still retain already-handed custody.
    pub const fn has_schedule_survivors(&self) -> bool {
        self.schedule_survivors.is_some()
    }

    /// Observe a renewal before survivor work and retire survivors on confirmed lease loss.
    pub fn observe_renewal<I, D>(
        &mut self,
        receipt: AdminOperationRenewalReceipt<I, D>,
        schedule_state: &mut WsfScheduleRefreshState,
    ) -> Result<AdminOperationRenewalOutcome<I, D>, AdminOperationRenewalObservationError> {
        let observed = self.run.observe_renewal(receipt);
        // a delivered loss receipt must close retained descendant custody before it can run
        if matches!(&observed, Ok(AdminOperationRenewalOutcome::Lost(_))) {
            self.outcome = LeaseOutcome::Failed;
            if let Some(child) = self.schedule_survivors.take() {
                child.abandon(schedule_state);
            }
        }
        observed
    }

    /// Continue one already-handed survivor only after any renewal receipt is joined.
    pub fn observe_schedule_survivor<E: WsfAdmittedScheduleEffects>(
        &mut self,
        scheduler: &SchedulerOwnership,
        state: &mut WsfScheduleRefreshState,
        effects: &mut E,
        token: WsfSchedulePairToken,
        outcome: Result<usize, E::Error>,
    ) -> CompletedWsfScheduleSurvivorObservation<E::Error> {
        self.observe_schedule_survivor_with(
            scheduler,
            state,
            effects,
            token,
            outcome,
            |outcome, _effects| outcome,
        )
    }

    /// start one asynchronous survivor follow-up after renewal and custody preflight.
    pub(super) fn start_schedule_pair_follow_up<T>(
        &mut self,
        scheduler: &SchedulerOwnership,
        state: &WsfScheduleRefreshState,
        token: WsfSchedulePairToken,
        start: impl FnOnce() -> T,
    ) -> Result<T, WsfSchedulePairFollowUpError> {
        // a possibly delivered renewal must be joined before survivor submission
        if self.run.renewal_in_flight() {
            return Err(WsfSchedulePairFollowUpError::RenewalJoinRequired);
        }
        let Some(child) = self.schedule_survivors.as_ref() else {
            return Err(WsfSchedulePairFollowUpError::NoSurvivors);
        };
        child.start_survivor_follow_up(scheduler, state, token, start)
    }

    /// Materialize one survivor only after renewal, custody, owner, state, and token gates.
    pub(super) fn observe_schedule_survivor_with<E: WsfAdmittedScheduleEffects, P>(
        &mut self,
        scheduler: &SchedulerOwnership,
        state: &mut WsfScheduleRefreshState,
        effects: &mut E,
        token: WsfSchedulePairToken,
        payload: P,
        materialize: impl FnOnce(P, &mut E) -> Result<usize, E::Error>,
    ) -> CompletedWsfScheduleSurvivorObservation<E::Error, P> {
        // a possibly delivered renewal must be observed before descendant owner validation
        if self.run.renewal_in_flight() {
            return CompletedWsfScheduleSurvivorObservation::RenewalJoinRequired {
                outcome: payload,
            };
        }
        let Some(child) = self.schedule_survivors.as_mut() else {
            return CompletedWsfScheduleSurvivorObservation::NoSurvivors { outcome: payload };
        };
        let observed = child.observe_survivor_pair_with(
            scheduler,
            state,
            effects,
            token,
            payload,
            materialize,
        );
        // settled or owner-lost pools no longer retain any local worker custody
        if !child.survivor_drain_required() {
            self.schedule_survivors.take();
        }
        CompletedWsfScheduleSurvivorObservation::Observed(observed)
    }

    /// Explicitly release exact survivor custody without claiming provider cancellation.
    pub fn abandon_schedule_survivors(
        &mut self,
        state: &mut WsfScheduleRefreshState,
    ) -> Option<WsfAdmittedScheduleCompletionReceipt> {
        self.schedule_survivors
            .take()
            .and_then(|child| child.abandon(state))
    }

    /// Perform the existing token-fenced terminal write while retaining survivor custody.
    pub fn finish<I, D>(
        &mut self,
        inputs: &mut I,
        database: &mut D,
        schedule_state: &mut WsfScheduleRefreshState,
    ) -> Result<AdminOperationFinish, AdminOperationFinishError<I::Error, D::Error>>
    where
        I: AdminOperationRunInputs,
        D: AdminOperationRunDatabase,
    {
        let original_started_at_ms = self.run.state().started_at_ms;
        let result = self.run.finish(inputs, database, self.outcome);
        let expected_status = match self.outcome {
            LeaseOutcome::Succeeded => OperationStatus::Succeeded,
            LeaseOutcome::Failed => OperationStatus::Failed,
        };
        // known fence loss, observed replacement, or irreversible uncertainty closes survivors
        let retire_survivors = match &result {
            Ok(finished) => {
                !finished.updated
                    || finished.state.started_at_ms != original_started_at_ms
                    || finished.state.status != expected_status
            }
            Err(AdminOperationFinishError::Failure(source)) => {
                finish_failure_crossed_irreversible_boundary(source)
            }
            Err(
                AdminOperationFinishError::NotStopped
                | AdminOperationFinishError::RenewalOutstanding
                | AdminOperationFinishError::AlreadyAttempted,
            ) => false,
        };
        // exact local cleanup never claims already-handed provider calls were cancelled
        if retire_survivors && let Some(child) = self.schedule_survivors.take() {
            child.abandon(schedule_state);
        }
        result
    }

    /// Transfer the original controller only after detached survivor custody is settled.
    pub fn into_parts(self) -> CompletedAdmittedWsfStartupChildrenParts {
        // callers cannot split the run from a still-usable descendant handle
        if self.schedule_survivors.is_some() {
            return CompletedAdmittedWsfStartupChildrenParts::SurvivorCustody(self);
        }
        CompletedAdmittedWsfStartupChildrenParts::Ready {
            outcome: self.outcome,
            provenance: self.provenance,
            run: self.run,
        }
    }
}

/// Return split terminal parts only when no descendant schedule handle remains usable.
pub enum CompletedAdmittedWsfStartupChildrenParts {
    Ready {
        outcome: LeaseOutcome,
        provenance: WsfAdmittedChildrenProvenance,
        run: AdminOperationRun,
    },
    SurvivorCustody(CompletedAdmittedWsfStartupChildren),
}

/// Keep unjoined receipts and missing survivor custody distinct from actual drain events.
pub enum CompletedWsfScheduleSurvivorObservation<E, P = Result<usize, E>> {
    Observed(WsfAdmittedScheduleSurvivorObservation<E, P>),
    RenewalJoinRequired { outcome: P },
    NoSurvivors { outcome: P },
}

/// Identify finish failures occurring at or after the first irreversible database call.
fn finish_failure_crossed_irreversible_boundary<I, D>(
    failure: &AdminOperationRunFailure<I, D>,
) -> bool {
    // only finish mutation and authoritative readback phases may have changed token ownership
    match failure {
        AdminOperationRunFailure::Database { phase, .. }
        | AdminOperationRunFailure::FenceLost { phase }
        | AdminOperationRunFailure::Cardinality { phase, .. }
        | AdminOperationRunFailure::RowMismatch { phase, .. } => {
            matches!(
                phase,
                AdminOperationRunPhase::Finish | AdminOperationRunPhase::ReadState
            )
        }
        AdminOperationRunFailure::Admission(_)
        | AdminOperationRunFailure::Input { .. }
        | AdminOperationRunFailure::InvalidDate { .. }
        | AdminOperationRunFailure::LeaseDeadlineOverflow => false,
    }
}
