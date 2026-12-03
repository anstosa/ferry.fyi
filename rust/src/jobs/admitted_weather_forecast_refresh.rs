//! Force one manual weather refresh through an already-committed dedicated operation run.

use super::{
    admin_operation::LeaseOutcome,
    admin_operation_run::{
        AdminOperationEffectAdmissionError, AdminOperationFinish, AdminOperationFinishError,
        AdminOperationRenewal, AdminOperationRenewalObservationError, AdminOperationRenewalOutcome,
        AdminOperationRenewalReceipt, AdminOperationRenewalStartError, AdminOperationRun,
        AdminOperationRunDatabase, AdminOperationRunInputs,
    },
    current_scheduler_job_sink::CurrentSchedulerJobMetadata,
    weather_forecast_refresh::{
        AbandonedWeatherForecastRefresh, RunningWeatherForecastRefresh,
        WEATHER_FORECAST_DEFAULT_TTL_HOURS, WeatherForecastCompletionOutcome,
        WeatherForecastCompletionReceipt, WeatherForecastFetchToken, WeatherForecastRecord,
        WeatherForecastRefreshEffects, WeatherForecastRefreshGeneration,
        WeatherForecastRefreshOptions, WeatherForecastRefreshProgress,
        WeatherForecastRefreshReport, WeatherForecastRefreshStart, WeatherForecastRefreshState,
        WeatherForecastWriteToken, start_weather_forecast_refresh,
    },
};
use crate::api::admin_operations_route::AdminOperationName;

/// Name the only supported source without inventing scheduler registration telemetry.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdmittedWeatherForecastProvenance {
    ManualAdmin,
}

/// Preserve the original committed run when the manual identity is unsupported.
#[must_use = "a rejected manual weather operation still owns its committed run"]
pub enum AdmittedWeatherForecastSelection {
    Accepted(AdmittedWeatherForecastRefresh),
    Rejected(AdminOperationRun),
}

/// Report actor state without exposing mutable callback or finish custody.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdmittedWeatherForecastPhase {
    Ready,
    PendingOwned,
    PendingJoined,
    Terminal,
}

/// Carry one generation-bound callback with fetch, write, and shared-join kinds separated.
#[derive(Debug, PartialEq)]
pub enum AdmittedWeatherForecastCallback<E> {
    Fetch {
        token: WeatherForecastFetchToken,
        outcome: Result<Vec<WeatherForecastRecord>, E>,
    },
    Write {
        token: WeatherForecastWriteToken,
        outcome: Result<(), E>,
    },
    Joined {
        receipt: WeatherForecastCompletionReceipt,
    },
}

enum AdmittedWeatherForecastPending {
    Owned(RunningWeatherForecastRefresh),
    Joined(WeatherForecastRefreshGeneration),
}

enum AdmittedWeatherForecastState {
    Ready,
    Pending(AdmittedWeatherForecastPending),
    Terminal {
        completion_receipt: Option<WeatherForecastCompletionReceipt>,
        detached: Option<AbandonedWeatherForecastRefresh>,
        outcome: LeaseOutcome,
        report: Option<WeatherForecastRefreshReport>,
    },
}

/// Retain the original operation run while the full terminal barrier or joined generation settles.
#[must_use = "the admitted weather refresh must retain callback or terminal custody"]
pub struct AdmittedWeatherForecastRefresh {
    run: AdminOperationRun,
    state: AdmittedWeatherForecastState,
}

impl AdmittedWeatherForecastRefresh {
    /// Select one already-authorized manual run on the dedicated physical operation row.
    ///
    /// Authentication, owner authorization, and any confirmation policy belong to the caller that
    /// produced this committed run; this local selector grants none of them.
    pub fn select_authorized_manual(run: AdminOperationRun) -> AdmittedWeatherForecastSelection {
        // both logical request and physical lease identity must be the dedicated weather row
        if run.requested_operation() != AdminOperationName::WeatherForecastRefresh
            || run.lease_operation() != AdminOperationName::WeatherForecastRefresh
        {
            return AdmittedWeatherForecastSelection::Rejected(run);
        }
        AdmittedWeatherForecastSelection::Accepted(Self {
            run,
            state: AdmittedWeatherForecastState::Ready,
        })
    }

    /// Return the explicit manual-only source classification.
    pub const fn provenance(&self) -> AdmittedWeatherForecastProvenance {
        AdmittedWeatherForecastProvenance::ManualAdmin
    }

    /// Return no scheduler telemetry because this actor has no scheduled source.
    pub const fn scheduler_metadata(&self) -> Option<CurrentSchedulerJobMetadata> {
        None
    }

    /// Borrow the original committed controller without exposing mutable finish custody.
    pub const fn run(&self) -> &AdminOperationRun {
        &self.run
    }

    /// Report whether this actor owns work, awaits a shared generation, or is terminal.
    pub const fn phase(&self) -> AdmittedWeatherForecastPhase {
        // map private callback custody onto one copyable public discriminator
        match self.state {
            AdmittedWeatherForecastState::Ready => AdmittedWeatherForecastPhase::Ready,
            AdmittedWeatherForecastState::Pending(AdmittedWeatherForecastPending::Owned(_)) => {
                AdmittedWeatherForecastPhase::PendingOwned
            }
            AdmittedWeatherForecastState::Pending(AdmittedWeatherForecastPending::Joined(_)) => {
                AdmittedWeatherForecastPhase::PendingJoined
            }
            AdmittedWeatherForecastState::Terminal { .. } => AdmittedWeatherForecastPhase::Terminal,
        }
    }

    /// Force the real core with its default TTL while retaining join or terminal custody.
    pub fn start<E: WeatherForecastRefreshEffects>(
        &mut self,
        scheduler: &super::ownership::SchedulerOwnership,
        refresh_state: &mut WeatherForecastRefreshState,
        effects: &mut E,
    ) -> AdmittedWeatherForecastStart {
        // a pending or terminal actor cannot replay provider initiation
        if !matches!(self.state, AdmittedWeatherForecastState::Ready) {
            return AdmittedWeatherForecastStart::NotReady {
                phase: self.phase(),
            };
        }
        let started = self.run.start_new_effect(scheduler, || {
            start_weather_forecast_refresh(
                refresh_state,
                WeatherForecastRefreshOptions {
                    force: true,
                    ttl_hours: WEATHER_FORECAST_DEFAULT_TTL_HOURS,
                },
                effects,
            )
        });
        // only owner admission failure may precede the real core call
        match started {
            Err(source) => {
                self.set_terminal(LeaseOutcome::Failed, None, None, None);
                AdmittedWeatherForecastStart::EffectAdmissionFailed(source)
            }
            Ok(WeatherForecastRefreshStart::Joined { generation }) => {
                self.state = AdmittedWeatherForecastState::Pending(
                    AdmittedWeatherForecastPending::Joined(generation),
                );
                AdmittedWeatherForecastStart::Joined { generation }
            }
            Ok(WeatherForecastRefreshStart::Running(running)) => {
                let generation = running.generation();
                self.state = AdmittedWeatherForecastState::Pending(
                    AdmittedWeatherForecastPending::Owned(running),
                );
                AdmittedWeatherForecastStart::Running { generation }
            }
            Ok(WeatherForecastRefreshStart::Completed(report))
            | Ok(WeatherForecastRefreshStart::Skipped(report)) => {
                self.set_terminal(LeaseOutcome::Succeeded, Some(report), None, None);
                AdmittedWeatherForecastStart::Completed(report)
            }
        }
    }

    /// Observe one callback only after revalidating the original run gate.
    pub fn observe_callback<E: WeatherForecastRefreshEffects>(
        &mut self,
        scheduler: &super::ownership::SchedulerOwnership,
        refresh_state: &mut WeatherForecastRefreshState,
        effects: &mut E,
        callback: AdmittedWeatherForecastCallback<E::Error>,
    ) -> AdmittedWeatherForecastObservation<E::Error> {
        let prior = core::mem::replace(&mut self.state, AdmittedWeatherForecastState::Ready);
        let AdmittedWeatherForecastState::Pending(pending) = prior else {
            self.state = prior;
            return AdmittedWeatherForecastObservation::NotPending {
                callback,
                phase: self.phase(),
            };
        };
        // callback kind fixes which exact validation-bound transition may consume it
        match (pending, callback) {
            (
                AdmittedWeatherForecastPending::Owned(mut running),
                AdmittedWeatherForecastCallback::Fetch { token, outcome },
            ) => {
                let mut retained_outcome = Some(outcome);
                let executed = self.run.start_new_effect(scheduler, || {
                    running.complete_fetch(
                        token,
                        retained_outcome
                            .take()
                            .expect("validated fetch callback must remain available"),
                        refresh_state,
                        effects,
                    )
                });
                // denied admission never consumes the callback or starts a store successor
                match executed {
                    Ok(progress) => self.apply_owned_progress(running, progress),
                    Err(source) => {
                        let detached = running.abandon(refresh_state);
                        let receipt = detached.completion_receipt();
                        self.set_terminal(LeaseOutcome::Failed, None, receipt, Some(detached));
                        AdmittedWeatherForecastObservation::AuthorityLost {
                            callback: AdmittedWeatherForecastCallback::Fetch {
                                token,
                                outcome: retained_outcome
                                    .take()
                                    .expect("denied fetch callback must remain unconsumed"),
                            },
                            source,
                        }
                    }
                }
            }
            (
                AdmittedWeatherForecastPending::Owned(mut running),
                AdmittedWeatherForecastCallback::Write { token, outcome },
            ) => {
                let mut retained_outcome = Some(outcome);
                let executed = self.run.start_new_effect(scheduler, || {
                    running.complete_write(
                        token,
                        retained_outcome
                            .take()
                            .expect("validated write callback must remain available"),
                        refresh_state,
                        effects,
                    )
                });
                // denied admission retains already-handed store settlement for detached join
                match executed {
                    Ok(progress) => self.apply_owned_progress(running, progress),
                    Err(source) => {
                        let detached = running.abandon(refresh_state);
                        let receipt = detached.completion_receipt();
                        self.set_terminal(LeaseOutcome::Failed, None, receipt, Some(detached));
                        AdmittedWeatherForecastObservation::AuthorityLost {
                            callback: AdmittedWeatherForecastCallback::Write {
                                token,
                                outcome: retained_outcome
                                    .take()
                                    .expect("denied write callback must remain unconsumed"),
                            },
                            source,
                        }
                    }
                }
            }
            (
                AdmittedWeatherForecastPending::Joined(expected),
                AdmittedWeatherForecastCallback::Joined { receipt },
            ) if receipt.generation() == expected => {
                let admitted = self.run.start_new_effect(scheduler, || ());
                // an exact receipt still cannot publish success after outer authority closes
                if let Err(source) = admitted {
                    self.set_terminal(LeaseOutcome::Failed, None, None, None);
                    return AdmittedWeatherForecastObservation::AuthorityLost {
                        callback: AdmittedWeatherForecastCallback::Joined { receipt },
                        source,
                    };
                }
                // only the core can mint completed or explicitly abandoned shared proof
                match receipt.outcome() {
                    WeatherForecastCompletionOutcome::Completed(report) => {
                        self.set_terminal(
                            LeaseOutcome::Succeeded,
                            Some(report),
                            Some(receipt),
                            None,
                        );
                    }
                    WeatherForecastCompletionOutcome::Abandoned => {
                        self.set_terminal(LeaseOutcome::Failed, None, Some(receipt), None);
                    }
                }
                AdmittedWeatherForecastObservation::Joined { receipt }
            }
            (pending, callback) => {
                self.state = AdmittedWeatherForecastState::Pending(pending);
                AdmittedWeatherForecastObservation::Ignored { callback }
            }
        }
    }

    /// Revalidate pending authority without consuming a provider, store, or join callback.
    pub fn observe_owner(
        &mut self,
        scheduler: &super::ownership::SchedulerOwnership,
        refresh_state: &mut WeatherForecastRefreshState,
    ) -> AdmittedWeatherForecastOwnerObservation {
        // only pending work has a local generation or shared result still to settle
        if !matches!(self.state, AdmittedWeatherForecastState::Pending(_)) {
            return AdmittedWeatherForecastOwnerObservation::NotPending {
                phase: self.phase(),
            };
        }
        // a current owner retains the exact pending boundary without mutation
        match self.run.start_new_effect(scheduler, || ()) {
            Ok(()) => AdmittedWeatherForecastOwnerObservation::Current,
            Err(source) => {
                self.fail_pending(refresh_state);
                AdmittedWeatherForecastOwnerObservation::Lost(source)
            }
        }
    }

    /// Issue one ordinary join-tracked renewal on the original operation run.
    pub fn begin_renewal(
        &mut self,
    ) -> Result<AdminOperationRenewal, AdminOperationRenewalStartError> {
        self.run.begin_renewal()
    }

    /// Observe one exact renewal and abandon the local generation on confirmed loss.
    pub fn observe_renewal<I, D>(
        &mut self,
        receipt: AdminOperationRenewalReceipt<I, D>,
        refresh_state: &mut WeatherForecastRefreshState,
    ) -> Result<AdminOperationRenewalOutcome<I, D>, AdminOperationRenewalObservationError> {
        let observed = self.run.observe_renewal(receipt);
        // non-confirmed extension closes new work and releases only owned local generation
        if matches!(&observed, Ok(AdminOperationRenewalOutcome::Lost(_))) {
            self.fail_pending(refresh_state);
        }
        observed
    }

    /// Return the terminal outcome only after the full barrier or exact join settles.
    pub const fn terminal_outcome(&self) -> Option<LeaseOutcome> {
        // pending ownership and join states cannot reach fenced finish
        match self.state {
            AdmittedWeatherForecastState::Terminal { outcome, .. } => Some(outcome),
            AdmittedWeatherForecastState::Ready | AdmittedWeatherForecastState::Pending(_) => None,
        }
    }

    /// Transfer only stopped terminal custody to the callback-join and finish wrapper.
    pub fn into_terminal(self) -> AdmittedWeatherForecastTerminalTransition {
        // ready and pending actors retain the original run and callback custody
        match self.state {
            AdmittedWeatherForecastState::Terminal {
                completion_receipt,
                detached,
                outcome,
                report,
            } => AdmittedWeatherForecastTerminalTransition::Ready(
                CompletedAdmittedWeatherForecastRefresh {
                    completion_receipt,
                    detached,
                    outcome,
                    report,
                    run: self.run,
                },
            ),
            AdmittedWeatherForecastState::Ready | AdmittedWeatherForecastState::Pending(_) => {
                AdmittedWeatherForecastTerminalTransition::Pending(self)
            }
        }
    }

    /// Retain or close owned running custody after one exact core callback.
    fn apply_owned_progress<E>(
        &mut self,
        running: RunningWeatherForecastRefresh,
        progress: WeatherForecastRefreshProgress,
    ) -> AdmittedWeatherForecastObservation<E> {
        // only full terminal completion closes the operation successfully
        match progress {
            WeatherForecastRefreshProgress::Completed(report) => {
                let receipt = running
                    .completion_receipt()
                    .expect("completed weather barrier must mint its exact receipt");
                self.set_terminal(LeaseOutcome::Succeeded, Some(report), Some(receipt), None);
            }
            WeatherForecastRefreshProgress::Ignored | WeatherForecastRefreshProgress::Running => {
                self.state = AdmittedWeatherForecastState::Pending(
                    AdmittedWeatherForecastPending::Owned(running),
                );
            }
        }
        AdmittedWeatherForecastObservation::Owned(progress)
    }

    /// Fail pending work while retaining every callback already handed to a port.
    fn fail_pending(&mut self, refresh_state: &mut WeatherForecastRefreshState) {
        let prior = core::mem::replace(&mut self.state, AdmittedWeatherForecastState::Ready);
        // only an owned generation needs exact release and detached callback custody
        match prior {
            AdmittedWeatherForecastState::Pending(pending) => {
                let detached = abandon_pending(pending, refresh_state);
                let receipt = detached
                    .as_ref()
                    .and_then(AbandonedWeatherForecastRefresh::completion_receipt);
                self.set_terminal(LeaseOutcome::Failed, None, receipt, detached);
            }
            AdmittedWeatherForecastState::Terminal {
                completion_receipt,
                detached,
                report,
                ..
            } => {
                self.set_terminal(LeaseOutcome::Failed, report, completion_receipt, detached);
            }
            AdmittedWeatherForecastState::Ready => {
                self.set_terminal(LeaseOutcome::Failed, None, None, None);
            }
        }
    }

    /// Stop heartbeat and new-effect admission before publishing terminal custody.
    fn set_terminal(
        &mut self,
        outcome: LeaseOutcome,
        report: Option<WeatherForecastRefreshReport>,
        completion_receipt: Option<WeatherForecastCompletionReceipt>,
        detached: Option<AbandonedWeatherForecastRefresh>,
    ) {
        self.run.stop_heartbeat();
        self.state = AdmittedWeatherForecastState::Terminal {
            completion_receipt,
            detached,
            outcome,
            report,
        };
    }
}

/// Release only an owned core generation while a joined follower leaves ownership untouched.
fn abandon_pending(
    pending: AdmittedWeatherForecastPending,
    refresh_state: &mut WeatherForecastRefreshState,
) -> Option<AbandonedWeatherForecastRefresh> {
    // a joined actor never owns the shared generation or its provider callbacks
    match pending {
        AdmittedWeatherForecastPending::Owned(running) => Some(running.abandon(refresh_state)),
        AdmittedWeatherForecastPending::Joined(_) => None,
    }
}

/// Report the first manual start boundary without treating a join as completion.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdmittedWeatherForecastStart {
    Running {
        generation: WeatherForecastRefreshGeneration,
    },
    Joined {
        generation: WeatherForecastRefreshGeneration,
    },
    Completed(WeatherForecastRefreshReport),
    EffectAdmissionFailed(AdminOperationEffectAdmissionError),
    NotReady {
        phase: AdmittedWeatherForecastPhase,
    },
}

/// Preserve callbacks that wrong phase, kind, generation, or lost authority cannot consume.
#[derive(Debug, PartialEq)]
pub enum AdmittedWeatherForecastObservation<E> {
    Owned(WeatherForecastRefreshProgress),
    Joined {
        receipt: WeatherForecastCompletionReceipt,
    },
    Ignored {
        callback: AdmittedWeatherForecastCallback<E>,
    },
    AuthorityLost {
        callback: AdmittedWeatherForecastCallback<E>,
        source: AdminOperationEffectAdmissionError,
    },
    NotPending {
        callback: AdmittedWeatherForecastCallback<E>,
        phase: AdmittedWeatherForecastPhase,
    },
}

/// Report explicit pending owner validation without implying provider cancellation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdmittedWeatherForecastOwnerObservation {
    Current,
    Lost(AdminOperationEffectAdmissionError),
    NotPending { phase: AdmittedWeatherForecastPhase },
}

/// Preserve actor custody until the full core barrier, exact join, or failure becomes terminal.
#[must_use = "pending weather work still owns its admitted operation run"]
pub enum AdmittedWeatherForecastTerminalTransition {
    Ready(CompletedAdmittedWeatherForecastRefresh),
    Pending(AdmittedWeatherForecastRefresh),
}

/// Retain the stopped run and any observation-only callbacks through fenced finish.
#[must_use = "completed weather work still requires callback joins and token-fenced finish"]
pub struct CompletedAdmittedWeatherForecastRefresh {
    completion_receipt: Option<WeatherForecastCompletionReceipt>,
    detached: Option<AbandonedWeatherForecastRefresh>,
    outcome: LeaseOutcome,
    report: Option<WeatherForecastRefreshReport>,
    run: AdminOperationRun,
}

impl CompletedAdmittedWeatherForecastRefresh {
    /// Return core-minted proof for a completed or explicitly abandoned shared generation.
    pub const fn completion_receipt(&self) -> Option<WeatherForecastCompletionReceipt> {
        self.completion_receipt
    }

    /// Return the conservative operation result used by fenced finish.
    pub const fn outcome(&self) -> LeaseOutcome {
        self.outcome
    }

    /// Return the full core report only when the source barrier supplied one.
    pub const fn report(&self) -> Option<WeatherForecastRefreshReport> {
        self.report
    }

    /// Borrow the stopped original run without reopening effect admission.
    pub const fn run(&self) -> &AdminOperationRun {
        &self.run
    }

    /// Report whether every provider and store callback handed before loss has joined.
    pub fn callbacks_settled(&self) -> bool {
        self.detached
            .as_ref()
            .is_none_or(AbandonedWeatherForecastRefresh::is_settled)
    }

    /// Return the remaining provider and store join counts after authority loss.
    pub fn pending_callback_counts(&self) -> (usize, usize) {
        // normal terminal completion and joined followers retain no detached callbacks
        match self.detached.as_ref() {
            Some(detached) => (detached.pending_fetches(), detached.pending_writes()),
            None => (0, 0),
        }
    }

    /// Consume only failed exact-generation unresolved custody into manual quarantine.
    pub fn into_unresolved_quarantine(mut self) -> AdmittedWeatherForecastQuarantineTransition {
        let exact_abandonment = self
            .completion_receipt
            .zip(self.detached.as_ref())
            .is_some_and(|(receipt, detached)| {
                receipt.generation() == detached.generation()
                    && receipt.outcome() == WeatherForecastCompletionOutcome::Abandoned
            });
        let has_unresolved_callbacks = self
            .detached
            .as_ref()
            .is_some_and(|detached| !detached.is_settled());
        // success, missing proof, foreign state, or settled custody stays directly finishable
        if self.outcome != LeaseOutcome::Failed || !exact_abandonment || !has_unresolved_callbacks {
            return AdmittedWeatherForecastQuarantineTransition::NotEligible(self);
        }
        let detached = self
            .detached
            .take()
            .expect("eligible quarantine must retain unresolved callback custody");
        AdmittedWeatherForecastQuarantineTransition::Quarantined(
            QuarantinedAdmittedWeatherForecastRefresh {
                completion_receipt: self
                    .completion_receipt
                    .expect("eligible quarantine must retain exact abandonment proof"),
                detached,
                run: self.run,
            },
        )
    }

    /// Join one already-handed callback without interpreting its outcome or starting effects.
    pub fn observe_detached_callback<E>(
        &mut self,
        callback: AdmittedWeatherForecastCallback<E>,
    ) -> AdmittedWeatherForecastDetachedObservation<E> {
        let Some(detached) = self.detached.as_mut() else {
            return AdmittedWeatherForecastDetachedObservation::NotDetached { callback };
        };
        // callback kind and generation-bound token select only existing detached custody
        let observed = match callback {
            AdmittedWeatherForecastCallback::Fetch { token, .. } => detached.observe_fetch(token),
            AdmittedWeatherForecastCallback::Write { token, .. } => detached.observe_write(token),
            AdmittedWeatherForecastCallback::Joined { .. } => false,
        };
        AdmittedWeatherForecastDetachedObservation::Observed { observed }
    }

    /// Observe late renewal loss before the existing join-gated finish call.
    pub fn observe_renewal<I, D>(
        &mut self,
        receipt: AdminOperationRenewalReceipt<I, D>,
    ) -> Result<AdminOperationRenewalOutcome<I, D>, AdminOperationRenewalObservationError> {
        let observed = self.run.observe_renewal(receipt);
        // matched late loss overrides optimistic full-barrier success
        if matches!(&observed, Ok(AdminOperationRenewalOutcome::Lost(_))) {
            self.outcome = LeaseOutcome::Failed;
        }
        observed
    }

    /// Finish only after every callback handed before authority loss has joined.
    pub fn finish<I, D>(
        &mut self,
        inputs: &mut I,
        database: &mut D,
    ) -> Result<AdminOperationFinish, AdmittedWeatherForecastFinishError<I::Error, D::Error>>
    where
        I: AdminOperationRunInputs,
        D: AdminOperationRunDatabase,
    {
        // an unsettled external callback is not cancelled merely because authority closed
        if !self.callbacks_settled() {
            return Err(AdmittedWeatherForecastFinishError::PendingCallbacks);
        }
        self.run
            .finish(inputs, database, self.outcome)
            .map_err(AdmittedWeatherForecastFinishError::Operation)
    }
}

/// Preserve direct finish custody unless strict failed-unresolved quarantine eligibility holds.
#[must_use = "quarantine transition retains the stopped original operation run"]
pub enum AdmittedWeatherForecastQuarantineTransition {
    Quarantined(QuarantinedAdmittedWeatherForecastRefresh),
    NotEligible(CompletedAdmittedWeatherForecastRefresh),
}

/// Hold failed unresolved callback and renewal joins without finish or effect authority.
///
/// This explicit handoff does not claim callbacks were cancelled, the lease was released, or a
/// takeover is safe. A later integration must apply bounded drain and manual reconciliation policy.
#[must_use = "quarantined custody requires explicit external reconciliation"]
pub struct QuarantinedAdmittedWeatherForecastRefresh {
    completion_receipt: WeatherForecastCompletionReceipt,
    detached: AbandonedWeatherForecastRefresh,
    run: AdminOperationRun,
}

impl QuarantinedAdmittedWeatherForecastRefresh {
    /// Return the only outcome eligible for unresolved quarantine custody.
    pub const fn outcome(&self) -> LeaseOutcome {
        LeaseOutcome::Failed
    }

    /// Return the exact abandoned generation retained by this unresolved handoff.
    pub const fn generation(&self) -> WeatherForecastRefreshGeneration {
        self.detached.generation()
    }

    /// Return core-minted proof that this exact generation was explicitly abandoned.
    pub const fn completion_receipt(&self) -> WeatherForecastCompletionReceipt {
        self.completion_receipt
    }

    /// Return the unresolved provider and store callback counts without cancelling either.
    pub fn pending_callback_counts(&self) -> (usize, usize) {
        (
            self.detached.pending_fetches(),
            self.detached.pending_writes(),
        )
    }

    /// Report whether every retained callback has eventually been observed in quarantine.
    pub fn callbacks_settled(&self) -> bool {
        self.detached.is_settled()
    }

    /// Borrow the already-stopped failed run without exposing finish or new-effect methods.
    pub const fn run(&self) -> &AdminOperationRun {
        &self.run
    }

    /// Observe one already-handed callback without provider, store, retry, or lease effects.
    pub fn observe_callback<E>(
        &mut self,
        callback: AdmittedWeatherForecastCallback<E>,
    ) -> AdmittedWeatherForecastDetachedObservation<E> {
        // only exact generation-bound fetch and write tokens can reduce quarantine counts
        let observed = match callback {
            AdmittedWeatherForecastCallback::Fetch { token, .. } => {
                self.detached.observe_fetch(token)
            }
            AdmittedWeatherForecastCallback::Write { token, .. } => {
                self.detached.observe_write(token)
            }
            AdmittedWeatherForecastCallback::Joined { .. } => false,
        };
        AdmittedWeatherForecastDetachedObservation::Observed { observed }
    }

    /// Join one already-issued heartbeat receipt without reopening or finishing the run.
    pub fn observe_renewal<I, D>(
        &mut self,
        receipt: AdminOperationRenewalReceipt<I, D>,
    ) -> Result<AdminOperationRenewalOutcome<I, D>, AdminOperationRenewalObservationError> {
        self.run.observe_renewal(receipt)
    }
}

/// Report whether one detached callback token belonged to the abandoned generation.
#[derive(Debug, PartialEq)]
pub enum AdmittedWeatherForecastDetachedObservation<E> {
    Observed {
        observed: bool,
    },
    NotDetached {
        callback: AdmittedWeatherForecastCallback<E>,
    },
}

/// Keep callback-join readiness separate from the existing fenced finish failures.
#[derive(Debug)]
pub enum AdmittedWeatherForecastFinishError<I, D> {
    PendingCallbacks,
    Operation(AdminOperationFinishError<I, D>),
}
