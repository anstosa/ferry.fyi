//! fence the asynchronous WSF schedule-cache child to one admitted scheduler owner.

use super::{
    admin_operation_run::{AdminOperationEffectAdmissionError, AdminOperationRun},
    ownership::{AdmissionError, AdmissionTicket, SchedulerOwnership},
    wsf_schedule_refresh::{
        RunningWsfScheduleRefresh, WsfSchedulePairPoolEvent, WsfSchedulePairToken,
        WsfScheduleRefreshEffects, WsfScheduleRefreshError, WsfScheduleRefreshFinishError,
        WsfScheduleRefreshGeneration, WsfScheduleRefreshResult, WsfScheduleRefreshStart,
        WsfScheduleRefreshState, WsfScheduleRefreshTarget, start_wsf_schedule_refresh,
    },
};

/// supply the source WSF service date at the admitted child boundary.
pub trait WsfAdmittedScheduleEffects: WsfScheduleRefreshEffects {
    /// return the Pacific service date after the source's 03:00 rollback.
    fn current_wsf_service_date(&mut self) -> Result<String, Self::Error>;
}

/// preserve every failure before asynchronous pair custody is returned.
#[derive(Debug, Eq, PartialEq)]
pub enum WsfAdmittedScheduleStartError<E> {
    EffectAdmission(AdminOperationEffectAdmissionError),
    ServiceDate(E),
    OwnerAdmission(AdmissionError),
    Schedule(WsfScheduleRefreshError<E>),
}

/// reject a tidal follow-up before it can submit work outside exact pair custody.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfSchedulePairFollowUpError {
    NotRunning,
    NoSurvivors,
    ForeignCallback,
    RenewalJoinRequired,
    EffectAdmission(AdminOperationEffectAdmissionError),
    OwnerAdmission(AdmissionError),
}

/// distinguish synchronous completion, a true join, and owned pair work.
#[must_use = "joined and running schedule children still require observation"]
pub enum WsfAdmittedScheduleStart {
    SkippedFresh,
    CompletedEmpty(WsfScheduleRefreshResult),
    Joined(WsfAdmittedScheduleJoin),
    Running(WsfAdmittedScheduleRunning),
}

/// preserve the source promise's terminal state without cloning provider errors.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WsfAdmittedScheduleCompletion {
    Completed(WsfScheduleRefreshResult),
    Rejected,
    Unknown,
}

/// bind one published completion to the exact shared single-flight generation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WsfAdmittedScheduleCompletionReceipt {
    generation: WsfScheduleRefreshGeneration,
    outcome: WsfAdmittedScheduleCompletion,
}

impl WsfAdmittedScheduleCompletionReceipt {
    /// return the completed source-promise state.
    pub const fn outcome(&self) -> &WsfAdmittedScheduleCompletion {
        &self.outcome
    }

    /// return successful telemetry without assuming the receipt variant
    pub const fn completed_result(&self) -> Option<&WsfScheduleRefreshResult> {
        // non-success receipts carry no completion telemetry
        match &self.outcome {
            WsfAdmittedScheduleCompletion::Completed(result) => Some(result),
            WsfAdmittedScheduleCompletion::Rejected | WsfAdmittedScheduleCompletion::Unknown => {
                None
            }
        }
    }
}

/// retain a same-target caller until its exact source promise publishes completion.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WsfAdmittedScheduleJoin {
    generation: WsfScheduleRefreshGeneration,
}

impl WsfAdmittedScheduleJoin {
    /// observe only a receipt from the exact generation this caller joined.
    pub fn observe<'a>(
        &self,
        receipt: &'a WsfAdmittedScheduleCompletionReceipt,
    ) -> Option<&'a WsfAdmittedScheduleCompletion> {
        // mismatched generations remain pending
        if receipt.generation != self.generation {
            return None;
        }
        Some(receipt.outcome())
    }
}

/// report one normal callback while preserving ownership and provider evidence.
#[must_use = "callback results carry completion receipts or surviving custody"]
pub enum WsfAdmittedSchedulePairObservation<E, P = Result<usize, E>> {
    Ignored,
    Running,
    Completed {
        receipt: WsfAdmittedScheduleCompletionReceipt,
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
}

/// reject survivor draining before a first failure or after owner loss.
#[must_use = "survivor observations carry unconsumed callback or owner-loss evidence"]
pub enum WsfAdmittedScheduleSurvivorObservation<E, P = Result<usize, E>> {
    Ignored,
    Running,
    Rejected { background_settled: bool, source: E },
    Settled,
    NotRejected { outcome: P },
    OwnerLost(AdmissionError),
    AlreadySettled,
}

/// hold exact pool and owner-epoch custody across the asynchronous pair barrier.
#[must_use = "the schedule pair pool must complete, drain, or be explicitly abandoned"]
pub struct WsfAdmittedScheduleRunning {
    completion_published: bool,
    descendant_ticket: AdmissionTicket,
    generation: WsfScheduleRefreshGeneration,
    inner: Option<Box<RunningWsfScheduleRefresh>>,
}

impl WsfAdmittedScheduleRunning {
    /// return the exact generation required by callback routing.
    pub const fn generation(&self) -> WsfScheduleRefreshGeneration {
        self.generation
    }

    /// report whether only the captured-owner survivor path may continue.
    pub const fn survivor_drain_required(&self) -> bool {
        self.completion_published && self.inner.is_some()
    }

    /// start one normal pair follow-up without consuming its callback or worker slot.
    pub(super) fn start_pair_follow_up<T>(
        &self,
        run: &mut AdminOperationRun,
        scheduler: &SchedulerOwnership,
        state: &WsfScheduleRefreshState,
        token: WsfSchedulePairToken,
        start: impl FnOnce() -> T,
    ) -> Result<T, WsfSchedulePairFollowUpError> {
        // published or released custody cannot submit normal pair work
        if self.completion_published || self.inner.is_none() {
            return Err(WsfSchedulePairFollowUpError::NotRunning);
        }
        let accepts_callback = self
            .inner
            .as_ref()
            .is_some_and(|running| running.accepts_pair_callback(state, token));
        // replayed or foreign callbacks must remain inert before owner validation
        if !accepts_callback {
            return Err(WsfSchedulePairFollowUpError::ForeignCallback);
        }
        run.start_new_effect(scheduler, start)
            .map_err(WsfSchedulePairFollowUpError::EffectAdmission)
    }

    /// start one survivor follow-up under the captured original scheduler epoch.
    pub(super) fn start_survivor_follow_up<T>(
        &self,
        scheduler: &SchedulerOwnership,
        state: &WsfScheduleRefreshState,
        token: WsfSchedulePairToken,
        start: impl FnOnce() -> T,
    ) -> Result<T, WsfSchedulePairFollowUpError> {
        // only a published failed barrier can retain survivor custody
        if !self.completion_published || self.inner.is_none() {
            return Err(WsfSchedulePairFollowUpError::NoSurvivors);
        }
        let accepts_callback = self
            .inner
            .as_ref()
            .is_some_and(|running| running.accepts_pair_callback(state, token));
        // replayed or foreign callbacks cannot reveal or mutate owner state
        if !accepts_callback {
            return Err(WsfSchedulePairFollowUpError::ForeignCallback);
        }
        scheduler
            .validate(self.descendant_ticket)
            .map_err(WsfSchedulePairFollowUpError::OwnerAdmission)?;
        Ok(start())
    }

    /// observe a callback and all resulting starts under the original run gate.
    pub fn observe_pair<E: WsfAdmittedScheduleEffects>(
        &mut self,
        run: &mut AdminOperationRun,
        scheduler: &SchedulerOwnership,
        state: &mut WsfScheduleRefreshState,
        effects: &mut E,
        token: WsfSchedulePairToken,
        outcome: Result<usize, E::Error>,
    ) -> WsfAdmittedSchedulePairObservation<E::Error> {
        self.observe_pair_with(
            run,
            scheduler,
            state,
            effects,
            (token, outcome),
            |outcome, _effects| outcome,
        )
    }

    /// Materialize an owned callback only inside the validated run and pair gates.
    pub(super) fn observe_pair_with<E: WsfAdmittedScheduleEffects, P>(
        &mut self,
        run: &mut AdminOperationRun,
        scheduler: &SchedulerOwnership,
        state: &mut WsfScheduleRefreshState,
        effects: &mut E,
        callback: (WsfSchedulePairToken, P),
        materialize: impl FnOnce(P, &mut E) -> Result<usize, E::Error>,
    ) -> WsfAdmittedSchedulePairObservation<E::Error, P> {
        let (token, payload) = callback;
        // settled handles reject replay before owner validation
        if self.inner.is_none() {
            return WsfAdmittedSchedulePairObservation::AlreadySettled;
        }
        // rejected barriers use captured descendant authority instead
        if self.completion_published {
            return WsfAdmittedSchedulePairObservation::SurvivorDrainRequired { outcome: payload };
        }
        let accepts_callback = self
            .inner
            .as_ref()
            .is_some_and(|running| running.accepts_pair_callback(state, token));
        // foreign callbacks cannot use owner loss to retire valid local custody
        if !accepts_callback {
            return WsfAdmittedSchedulePairObservation::Ignored;
        }
        let admitted = run.start_new_effect(scheduler, || {
            let event = self.inner.as_mut().map(|running| {
                running.complete_pair_with(token, payload, state, effects, materialize)
            });
            self.observe_normal_event(event, state, effects)
        });
        // owner loss retires local custody without another provider or timing effect
        match admitted {
            Ok(observation) => observation,
            Err(source) => WsfAdmittedSchedulePairObservation::AuthorityLost {
                receipt: self.retire_unknown(state),
                source,
            },
        }
    }

    /// continue only already-admitted survivors under the captured original owner epoch.
    pub fn observe_survivor_pair<E: WsfAdmittedScheduleEffects>(
        &mut self,
        scheduler: &SchedulerOwnership,
        state: &mut WsfScheduleRefreshState,
        effects: &mut E,
        token: WsfSchedulePairToken,
        outcome: Result<usize, E::Error>,
    ) -> WsfAdmittedScheduleSurvivorObservation<E::Error> {
        self.observe_survivor_pair_with(
            scheduler,
            state,
            effects,
            token,
            outcome,
            |outcome, _effects| outcome,
        )
    }

    /// Materialize an owned survivor only under its captured original owner epoch.
    pub(super) fn observe_survivor_pair_with<E: WsfAdmittedScheduleEffects, P>(
        &mut self,
        scheduler: &SchedulerOwnership,
        state: &mut WsfScheduleRefreshState,
        effects: &mut E,
        token: WsfSchedulePairToken,
        payload: P,
        materialize: impl FnOnce(P, &mut E) -> Result<usize, E::Error>,
    ) -> WsfAdmittedScheduleSurvivorObservation<E::Error, P> {
        // normal barriers must use the shared run gate
        if !self.completion_published {
            return WsfAdmittedScheduleSurvivorObservation::NotRejected { outcome: payload };
        }
        // settled survivor custody rejects replay before owner validation
        if self.inner.is_none() {
            return WsfAdmittedScheduleSurvivorObservation::AlreadySettled;
        }
        let accepts_callback = self
            .inner
            .as_ref()
            .is_some_and(|running| running.accepts_pair_callback(state, token));
        // foreign callbacks cannot use owner loss to retire valid survivor custody
        if !accepts_callback {
            return WsfAdmittedScheduleSurvivorObservation::Ignored;
        }
        // owner handoff forbids callback publication and shared-index refill
        if let Err(source) = scheduler.validate(self.descendant_ticket) {
            self.retire_without_receipt(state);
            return WsfAdmittedScheduleSurvivorObservation::OwnerLost(source);
        }
        let event = self
            .inner
            .as_mut()
            .map(|running| running.complete_pair_with(token, payload, state, effects, materialize));
        self.observe_survivor_event(event)
    }

    /// retire exact local custody after externally observed lease or owner loss.
    pub fn abandon(
        mut self,
        state: &mut WsfScheduleRefreshState,
    ) -> Option<WsfAdmittedScheduleCompletionReceipt> {
        self.retire_unknown(state)
    }

    /// convert one pre-rejection pool event into the admitted child contract.
    fn observe_normal_event<E: WsfAdmittedScheduleEffects, P>(
        &mut self,
        event: Option<WsfSchedulePairPoolEvent<E::Error>>,
        state: &mut WsfScheduleRefreshState,
        effects: &mut E,
    ) -> WsfAdmittedSchedulePairObservation<E::Error, P> {
        // a missing pool is terminal rather than replayable
        let Some(event) = event else {
            return WsfAdmittedSchedulePairObservation::AlreadySettled;
        };
        match event {
            WsfSchedulePairPoolEvent::Ignored => WsfAdmittedSchedulePairObservation::Ignored,
            WsfSchedulePairPoolEvent::Running => WsfAdmittedSchedulePairObservation::Running,
            WsfSchedulePairPoolEvent::Succeeded => {
                let Some(running) = self.inner.take() else {
                    return WsfAdmittedSchedulePairObservation::AlreadySettled;
                };
                // timing remains inside the same validated callback boundary
                match running.finish(state, effects) {
                    Ok(result) => WsfAdmittedSchedulePairObservation::Completed {
                        receipt: self.publish(WsfAdmittedScheduleCompletion::Completed(result)),
                    },
                    Err(source) => WsfAdmittedSchedulePairObservation::CompletionFailed {
                        receipt: self.publish(WsfAdmittedScheduleCompletion::Rejected),
                        source,
                    },
                }
            }
            WsfSchedulePairPoolEvent::Failure {
                background_settled,
                first,
                source,
            } => {
                // the first rejection publishes the source promise immediately
                if first {
                    let receipt = self.publish(WsfAdmittedScheduleCompletion::Rejected);
                    // no survivor custody remains once every worker is settled
                    if background_settled {
                        self.inner.take();
                    }
                    return WsfAdmittedSchedulePairObservation::Rejected {
                        background_settled,
                        receipt,
                        source,
                    };
                }
                // only the survivor gate can observe a pool after its first failure
                unreachable!("normal schedule gate observed a repeated pair failure")
            }
            WsfSchedulePairPoolEvent::SettledAfterFailure => {
                self.inner.take();
                WsfAdmittedSchedulePairObservation::AlreadySettled
            }
        }
    }

    /// convert one failed-barrier survivor event without timing or another receipt.
    fn observe_survivor_event<E, P>(
        &mut self,
        event: Option<WsfSchedulePairPoolEvent<E>>,
    ) -> WsfAdmittedScheduleSurvivorObservation<E, P> {
        // a missing pool is terminal rather than replayable
        let Some(event) = event else {
            return WsfAdmittedScheduleSurvivorObservation::AlreadySettled;
        };
        match event {
            WsfSchedulePairPoolEvent::Ignored => WsfAdmittedScheduleSurvivorObservation::Ignored,
            WsfSchedulePairPoolEvent::Running => WsfAdmittedScheduleSurvivorObservation::Running,
            WsfSchedulePairPoolEvent::Failure {
                background_settled,
                source,
                ..
            } => {
                // final rejection ends local survivor custody
                if background_settled {
                    self.inner.take();
                }
                WsfAdmittedScheduleSurvivorObservation::Rejected {
                    background_settled,
                    source,
                }
            }
            WsfSchedulePairPoolEvent::SettledAfterFailure => {
                self.inner.take();
                WsfAdmittedScheduleSurvivorObservation::Settled
            }
            WsfSchedulePairPoolEvent::Succeeded => {
                self.inner.take();
                WsfAdmittedScheduleSurvivorObservation::Settled
            }
        }
    }

    /// publish at most one exact-generation source-promise receipt.
    fn publish(
        &mut self,
        outcome: WsfAdmittedScheduleCompletion,
    ) -> WsfAdmittedScheduleCompletionReceipt {
        self.completion_published = true;
        WsfAdmittedScheduleCompletionReceipt {
            generation: self.generation,
            outcome,
        }
    }

    /// retire custody and publish uncertainty only before a terminal receipt exists.
    fn retire_unknown(
        &mut self,
        state: &mut WsfScheduleRefreshState,
    ) -> Option<WsfAdmittedScheduleCompletionReceipt> {
        self.retire_without_receipt(state);
        // a rejected source promise already has its sole receipt
        if self.completion_published {
            return None;
        }
        Some(self.publish(WsfAdmittedScheduleCompletion::Unknown))
    }

    /// release exact local generation custody without any external effect.
    fn retire_without_receipt(&mut self, state: &mut WsfScheduleRefreshState) {
        // only a live pool can retain a single-flight claim
        if let Some(running) = self.inner.take() {
            running.abandon(state);
        }
    }
}

/// name the synchronous prefix failure before returning the public start contract.
enum WsfAdmittedScheduleBoundaryError<E> {
    ServiceDate(E),
    OwnerAdmission(AdmissionError),
    Schedule(WsfScheduleRefreshError<E>),
}

/// start the source-default all-pairs schedule child under one committed lease.
pub fn start_admitted_wsf_schedule_child<E: WsfAdmittedScheduleEffects>(
    run: &mut AdminOperationRun,
    scheduler: &SchedulerOwnership,
    state: &mut WsfScheduleRefreshState,
    effects: &mut E,
) -> Result<WsfAdmittedScheduleStart, WsfAdmittedScheduleStartError<E::Error>> {
    let admitted = run.start_new_effect(scheduler, || {
        let descendant_ticket = scheduler
            .admit()
            .map_err(WsfAdmittedScheduleBoundaryError::OwnerAdmission)?;
        let date = effects
            .current_wsf_service_date()
            .map_err(WsfAdmittedScheduleBoundaryError::ServiceDate)?;
        let target = WsfScheduleRefreshTarget {
            date,
            mate_id: None,
            terminal_id: None,
        };
        let started = start_wsf_schedule_refresh(state, target, effects)
            .map_err(WsfAdmittedScheduleBoundaryError::Schedule)?;
        Ok((descendant_ticket, started))
    });
    let (descendant_ticket, started) = match admitted {
        Err(source) => return Err(WsfAdmittedScheduleStartError::EffectAdmission(source)),
        Ok(Err(WsfAdmittedScheduleBoundaryError::ServiceDate(source))) => {
            return Err(WsfAdmittedScheduleStartError::ServiceDate(source));
        }
        Ok(Err(WsfAdmittedScheduleBoundaryError::OwnerAdmission(source))) => {
            return Err(WsfAdmittedScheduleStartError::OwnerAdmission(source));
        }
        Ok(Err(WsfAdmittedScheduleBoundaryError::Schedule(source))) => {
            return Err(WsfAdmittedScheduleStartError::Schedule(source));
        }
        Ok(Ok(started)) => started,
    };
    Ok(match started {
        WsfScheduleRefreshStart::SkippedFresh => WsfAdmittedScheduleStart::SkippedFresh,
        WsfScheduleRefreshStart::CompletedEmpty(result) => {
            WsfAdmittedScheduleStart::CompletedEmpty(result)
        }
        WsfScheduleRefreshStart::Joined { generation } => {
            WsfAdmittedScheduleStart::Joined(WsfAdmittedScheduleJoin { generation })
        }
        WsfScheduleRefreshStart::Running(running) => {
            let generation = running.generation();
            WsfAdmittedScheduleStart::Running(WsfAdmittedScheduleRunning {
                completion_published: false,
                descendant_ticket,
                generation,
                inner: Some(running),
            })
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        api::admin_operations_route::AdminOperationName,
        jobs::{
            admin_operation::{LeaseToken, OperationStatus},
            admin_operation_acquisition::{
                AdminOperationAcquisition, AdminOperationAcquisitionDatabase,
                AdminOperationAcquisitionInputs, AdminOperationLeaseRow, MarkAdminOperationRunning,
                acquire_admin_operation_lease,
            },
            ownership::OwnerEpoch,
            wsf_schedule_refresh::{WsfSchedulePair, WsfScheduleValidRange},
        },
        persistence::admin_operation_sql::AdminOperationStatement,
    };

    const NOW_MS: i64 = 1_767_240_300_000;

    struct AcquisitionInputs;

    impl AdminOperationAcquisitionInputs for AcquisitionInputs {
        type Error = &'static str;

        /// return one deterministic acquisition time
        fn acquisition_now_ms(&mut self) -> Result<i64, Self::Error> {
            Ok(NOW_MS)
        }

        /// return one deterministic model time
        fn model_now_ms(&mut self) -> Result<i64, Self::Error> {
            Ok(NOW_MS + 1)
        }

        /// return one deterministic opaque token
        fn new_lease_token(&mut self) -> Result<LeaseToken, Self::Error> {
            Ok(LeaseToken([0x41; 16]))
        }
    }

    struct AcquisitionDatabase {
        row: AdminOperationLeaseRow,
    }

    impl AdminOperationAcquisitionDatabase for AcquisitionDatabase {
        type Error = &'static str;

        /// accept the deterministic begin
        fn begin(&mut self, _statement: AdminOperationStatement) -> Result<(), Self::Error> {
            Ok(())
        }

        /// reject unused failed-begin disposal
        fn discard_failed_begin(&mut self) -> Result<(), Self::Error> {
            Err("unexpected failed begin")
        }

        /// return the one idle shared row
        fn lock_row(
            &mut self,
            _statement: AdminOperationStatement,
            operation: &'static str,
        ) -> Result<Vec<AdminOperationLeaseRow>, Self::Error> {
            assert_eq!(operation, self.row.operation);
            Ok(vec![self.row.clone()])
        }

        /// reject unused first-row insertion
        fn ensure_row(
            &mut self,
            _statement: AdminOperationStatement,
            _operation: &'static str,
            _created_and_updated_at_ms: i64,
        ) -> Result<u64, Self::Error> {
            Err("unexpected insert")
        }

        /// materialize the source running row
        fn mark_running(
            &mut self,
            _statement: AdminOperationStatement,
            mutation: MarkAdminOperationRunning<'_>,
        ) -> Result<Vec<AdminOperationLeaseRow>, Self::Error> {
            self.row.ended_at_ms = None;
            self.row.error = None;
            self.row.lease_expires_at_ms = Some(mutation.lease_expires_at_ms);
            self.row.lease_token = Some(mutation.lease_token.to_owned());
            self.row.result = None;
            self.row.started_at_ms = Some(mutation.started_at_ms);
            self.row.status = OperationStatus::Running;
            self.row.updated_at_ms = mutation.updated_at_ms;
            Ok(vec![self.row.clone()])
        }

        /// accept the deterministic commit
        fn commit(&mut self, _statement: AdminOperationStatement) -> Result<(), Self::Error> {
            Ok(())
        }

        /// reject unused failed-commit disposal
        fn discard_failed_commit(&mut self) -> Result<(), Self::Error> {
            Err("unexpected failed commit")
        }

        /// reject unused rollback
        fn rollback(&mut self, _statement: AdminOperationStatement) -> Result<(), Self::Error> {
            Err("unexpected rollback")
        }

        /// reject unused failed-rollback disposal
        fn discard_failed_rollback(&mut self) -> Result<(), Self::Error> {
            Err("unexpected failed rollback")
        }
    }

    struct Effects {
        date_calls: usize,
        pairs: Vec<WsfSchedulePair>,
        starts: Vec<(usize, usize, String, WsfSchedulePairToken)>,
        timing_calls: usize,
    }

    impl Effects {
        /// build one ordered all-pairs fixture
        fn with_pair_count(count: usize) -> Self {
            Self {
                date_calls: 0,
                pairs: (0..count)
                    .map(|index| WsfSchedulePair {
                        mate_id: format!("m{index}"),
                        terminal_id: format!("t{index}"),
                    })
                    .collect(),
                starts: Vec::new(),
                timing_calls: 0,
            }
        }

        /// snapshot current pair tokens in launch order
        fn tokens(&self) -> Vec<WsfSchedulePairToken> {
            self.starts.iter().map(|start| start.3).collect()
        }
    }

    impl WsfScheduleRefreshEffects for Effects {
        type Error = &'static str;

        /// return one changed provider marker
        fn fetch_cache_flush_date(&mut self) -> Result<f64, Self::Error> {
            Ok(10.0)
        }

        /// keep explicit lookup absent in this all-pairs fixture
        fn has_explicit_schedule(
            &mut self,
            _terminal_id: &str,
            _mate_id: &str,
            _date: &str,
        ) -> bool {
            false
        }

        /// force the full-refresh branch
        fn has_fetched_date(&mut self, _date: &str) -> bool {
            false
        }

        /// reject an unreachable fresh-cache call
        fn refresh_cached_tidal_cancellations(
            &mut self,
            _target: &WsfScheduleRefreshTarget,
        ) -> Result<(), Self::Error> {
            Err("unexpected tidal refresh")
        }

        /// return one deterministic valid range
        fn fetch_valid_range(&mut self) -> Result<Option<WsfScheduleValidRange>, Self::Error> {
            Ok(Some(WsfScheduleValidRange { from: 1.0, to: 2.0 }))
        }

        /// return the ordered all-pairs inventory
        fn all_schedule_pairs(&mut self) -> Vec<WsfSchedulePair> {
            self.pairs.clone()
        }

        /// capture each handed-off pair and exact token
        fn start_schedule_pair(
            &mut self,
            worker_index: usize,
            pair_index: usize,
            _pair: &WsfSchedulePair,
            date: &str,
            _valid_range: Option<WsfScheduleValidRange>,
            token: WsfSchedulePairToken,
        ) {
            self.starts
                .push((worker_index, pair_index, date.to_owned(), token));
        }

        /// record successful barrier timing publication
        fn update_timing(&mut self) -> Result<(), Self::Error> {
            self.timing_calls += 1;
            Ok(())
        }
    }

    impl WsfAdmittedScheduleEffects for Effects {
        /// return the source service date and count exact sampling
        fn current_wsf_service_date(&mut self) -> Result<String, Self::Error> {
            self.date_calls += 1;
            Ok("2026-06-27".to_owned())
        }
    }

    /// prove exact join receipt and four-worker success behavior
    #[test]
    fn joins_exact_generation_and_finishes_after_the_worker_barrier() {
        let scheduler = active_scheduler(7);
        let mut run = admitted_run(&scheduler);
        let mut state = WsfScheduleRefreshState::new();
        let mut effects = Effects::with_pair_count(5);
        let WsfAdmittedScheduleStart::Running(mut running) =
            start_admitted_wsf_schedule_child(&mut run, &scheduler, &mut state, &mut effects)
                .unwrap()
        else {
            panic!("first call must own the pair pool");
        };
        assert_eq!(effects.date_calls, 1);
        assert_eq!(effects.starts.len(), 4);
        assert!(effects.starts.iter().all(|start| start.2 == "2026-06-27"));
        let WsfAdmittedScheduleStart::Joined(join) =
            start_admitted_wsf_schedule_child(&mut run, &scheduler, &mut state, &mut effects)
                .unwrap()
        else {
            panic!("second call must await the same generation");
        };
        assert_eq!(effects.date_calls, 2);
        let initial = effects.tokens();
        assert!(matches!(
            running.observe_pair(
                &mut run,
                &scheduler,
                &mut state,
                &mut effects,
                initial[0],
                Ok(10),
            ),
            WsfAdmittedSchedulePairObservation::Running
        ));
        let fifth = effects.tokens()[4];
        // the remaining initial callbacks preserve their worker slots
        for (token, count) in initial[1..].iter().copied().zip(11..) {
            assert!(matches!(
                running.observe_pair(
                    &mut run,
                    &scheduler,
                    &mut state,
                    &mut effects,
                    token,
                    Ok(count),
                ),
                WsfAdmittedSchedulePairObservation::Running
            ));
        }
        let WsfAdmittedSchedulePairObservation::Completed { receipt } = running.observe_pair(
            &mut run,
            &scheduler,
            &mut state,
            &mut effects,
            fifth,
            Ok(14),
        ) else {
            panic!("last callback must publish exact completion");
        };
        assert_eq!(effects.timing_calls, 1);
        assert!(matches!(
            join.observe(&receipt),
            Some(WsfAdmittedScheduleCompletion::Completed(result))
                if result.slot_counts == vec![10, 11, 12, 13, 14]
        ));
    }

    /// prove stopped outer runs do not cancel active-owner survivors
    #[test]
    fn rejected_barrier_retains_active_owner_survivor_custody() {
        let mut scheduler = active_scheduler(8);
        let mut run = admitted_run(&scheduler);
        let mut state = WsfScheduleRefreshState::new();
        let mut effects = Effects::with_pair_count(5);
        let WsfAdmittedScheduleStart::Running(mut running) =
            start_admitted_wsf_schedule_child(&mut run, &scheduler, &mut state, &mut effects)
                .unwrap()
        else {
            panic!("fixture must own the pair pool");
        };
        let initial = effects.tokens();
        let WsfAdmittedSchedulePairObservation::Rejected {
            background_settled,
            receipt,
            source,
        } = running.observe_pair(
            &mut run,
            &scheduler,
            &mut state,
            &mut effects,
            initial[1],
            Err("pair failed"),
        )
        else {
            panic!("first rejection must publish the outer failure");
        };
        assert!(!background_settled);
        assert_eq!(receipt.outcome(), &WsfAdmittedScheduleCompletion::Rejected);
        assert_eq!(source, "pair failed");
        run.stop_heartbeat();
        assert!(matches!(
            running.observe_survivor_pair(&scheduler, &mut state, &mut effects, initial[0], Ok(1),),
            WsfAdmittedScheduleSurvivorObservation::Running
        ));
        assert_eq!(effects.starts.len(), 5);
        scheduler.lose_owner(OwnerEpoch::new(8)).unwrap();
        let mut replay_materializations = 0;
        let replay = running.observe_survivor_pair_with(
            &scheduler,
            &mut state,
            &mut effects,
            initial[1],
            (),
            |(), _effects| {
                replay_materializations += 1;
                Ok(2)
            },
        );
        assert!(matches!(
            replay,
            WsfAdmittedScheduleSurvivorObservation::Ignored
        ));
        assert_eq!(replay_materializations, 0);
        assert!(running.survivor_drain_required());
        assert!(matches!(
            running.observe_survivor_pair(&scheduler, &mut state, &mut effects, initial[2], Ok(2),),
            WsfAdmittedScheduleSurvivorObservation::OwnerLost(_)
        ));
        assert_eq!(effects.starts.len(), 5);
        assert_eq!(effects.timing_calls, 0);
    }

    /// prove closed runs do not sample service dates or start providers
    #[test]
    fn closed_run_rejects_before_the_service_date_port() {
        let scheduler = active_scheduler(9);
        let mut run = admitted_run(&scheduler);
        run.stop_heartbeat();
        let mut state = WsfScheduleRefreshState::new();
        let mut effects = Effects::with_pair_count(1);
        assert!(matches!(
            start_admitted_wsf_schedule_child(&mut run, &scheduler, &mut state, &mut effects,),
            Err(WsfAdmittedScheduleStartError::EffectAdmission(
                AdminOperationEffectAdmissionError::Closed
            ))
        ));
        assert_eq!(effects.date_calls, 0);
        assert!(effects.starts.is_empty());
    }

    /// prove lazy callbacks preflight tokens before owner-loss retirement or publication
    #[test]
    fn lazy_pair_preflight_is_inert_for_foreign_tokens_and_denied_owners() {
        let mut scheduler = active_scheduler(10);
        let mut run = admitted_run(&scheduler);
        let mut state = WsfScheduleRefreshState::new();
        let target = WsfScheduleRefreshTarget {
            date: "2026-06-27".to_owned(),
            mate_id: None,
            terminal_id: None,
        };
        let mut effects = Effects::with_pair_count(1);
        let WsfAdmittedScheduleStart::Running(mut running) =
            start_admitted_wsf_schedule_child(&mut run, &scheduler, &mut state, &mut effects)
                .unwrap()
        else {
            panic!("fixture must own the pair pool");
        };
        let owned_token = effects.tokens()[0];
        let mut foreign_run = admitted_run(&scheduler);
        let mut foreign_state = WsfScheduleRefreshState::new();
        let mut foreign_effects = Effects::with_pair_count(1);
        let WsfAdmittedScheduleStart::Running(_foreign_running) =
            start_admitted_wsf_schedule_child(
                &mut foreign_run,
                &scheduler,
                &mut foreign_state,
                &mut foreign_effects,
            )
            .unwrap()
        else {
            panic!("foreign fixture must own its pair pool");
        };
        let foreign_token = foreign_effects.tokens()[0];
        scheduler.lose_owner(OwnerEpoch::new(10)).unwrap();
        let mut materializations = 0;
        let foreign = running.observe_pair_with(
            &mut run,
            &scheduler,
            &mut state,
            &mut effects,
            (foreign_token, ()),
            |(), _effects| {
                materializations += 1;
                Ok(1)
            },
        );
        assert!(matches!(
            foreign,
            WsfAdmittedSchedulePairObservation::Ignored
        ));
        assert_eq!(materializations, 0);
        assert!(state.is_active(&target));
        let denied = running.observe_pair_with(
            &mut run,
            &scheduler,
            &mut state,
            &mut effects,
            (owned_token, ()),
            |(), _effects| {
                materializations += 1;
                Ok(1)
            },
        );
        assert!(matches!(
            denied,
            WsfAdmittedSchedulePairObservation::AuthorityLost { .. }
        ));
        assert_eq!(materializations, 0);
        assert!(!state.is_active(&target));
    }

    /// prove owner loss retires the exact generation without refill or timing
    #[test]
    fn owner_loss_marks_unfinished_generation_unknown() {
        let mut scheduler = active_scheduler(10);
        let mut run = admitted_run(&scheduler);
        let mut state = WsfScheduleRefreshState::new();
        let target = WsfScheduleRefreshTarget {
            date: "2026-06-27".to_owned(),
            mate_id: None,
            terminal_id: None,
        };
        let mut effects = Effects::with_pair_count(5);
        let WsfAdmittedScheduleStart::Running(mut running) =
            start_admitted_wsf_schedule_child(&mut run, &scheduler, &mut state, &mut effects)
                .unwrap()
        else {
            panic!("fixture must own the pair pool");
        };
        let first = effects.tokens()[0];
        scheduler.lose_owner(OwnerEpoch::new(10)).unwrap();
        let WsfAdmittedSchedulePairObservation::AuthorityLost {
            receipt: Some(receipt),
            ..
        } = running.observe_pair(&mut run, &scheduler, &mut state, &mut effects, first, Ok(1))
        else {
            panic!("lost owner must publish uncertain completion");
        };
        assert_eq!(receipt.outcome(), &WsfAdmittedScheduleCompletion::Unknown);
        assert_eq!(effects.starts.len(), 4);
        assert_eq!(effects.timing_calls, 0);
        assert!(!state.is_active(&target));
    }

    /// construct one active scheduler through public transitions
    fn active_scheduler(epoch: u64) -> SchedulerOwnership {
        let mut scheduler = SchedulerOwnership::booting();
        scheduler.mark_web_ready().unwrap();
        scheduler.activate(OwnerEpoch::new(epoch)).unwrap();
        scheduler
    }

    /// acquire one real shared-row run controller
    fn admitted_run(scheduler: &SchedulerOwnership) -> AdminOperationRun {
        let mut inputs = AcquisitionInputs;
        let mut database = AcquisitionDatabase {
            row: AdminOperationLeaseRow {
                created_at_ms: NOW_MS - 1,
                ended_at_ms: None,
                error: None,
                lease_expires_at_ms: None,
                lease_token: None,
                operation: AdminOperationName::WsfRefresh.as_str().to_owned(),
                result: None,
                started_at_ms: None,
                status: OperationStatus::Idle,
                updated_at_ms: NOW_MS - 1,
            },
        };
        let acquisition = acquire_admin_operation_lease(
            scheduler,
            AdminOperationName::ScheduleRefresh,
            &mut inputs,
            &mut database,
        )
        .unwrap();
        let AdminOperationAcquisition::Acquired(committed) = acquisition else {
            panic!("idle fixture must acquire");
        };
        committed
            .start(scheduler, AdminOperationRun::from_permit)
            .unwrap()
    }
}
