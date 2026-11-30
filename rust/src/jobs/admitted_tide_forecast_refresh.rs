//! execute only manually authorized forced tide refreshes

use core::mem;

use super::{
    admin_operation::LeaseOutcome,
    admin_operation_run::{
        AdminOperationEffectAdmissionError, AdminOperationFinish, AdminOperationFinishError,
        AdminOperationRenewal, AdminOperationRenewalObservationError, AdminOperationRenewalOutcome,
        AdminOperationRenewalReceipt, AdminOperationRenewalStartError, AdminOperationRun,
        AdminOperationRunDatabase, AdminOperationRunInputs,
    },
    ownership::SchedulerOwnership,
    tide_forecast_refresh::{
        RunningTideForecastRefresh, TIDE_FORECAST_DEFAULT_TTL_HOURS, TideForecastCompletionReceipt,
        TideForecastJoin, TideForecastJoinOutcome, TideForecastRecord, TideForecastRefreshEffects,
        TideForecastRefreshOptions, TideForecastRefreshProgress, TideForecastRefreshReport,
        TideForecastRefreshStart, TideForecastRefreshState, TideForecastStationToken,
        TideForecastWriteToken, start_tide_forecast_refresh,
    },
};
use crate::api::admin_operations_route::AdminOperationName;

#[must_use = "rejected manual tide custody retains its original run"]
pub enum AdmittedManualTideForecastRefreshSelection {
    Accepted(Box<AdmittedTideForecastRefreshBody>),
    Rejected(Box<AdminOperationRun>),
}

/// select only the explicitly authorized dedicated tide operation
pub fn select_admitted_manual_tide_forecast_refresh(
    run: AdminOperationRun,
) -> AdmittedManualTideForecastRefreshSelection {
    // no scheduler source or shared physical row is accepted
    if run.requested_operation() != AdminOperationName::TideForecastRefresh
        || run.lease_operation() != AdminOperationName::TideForecastRefresh
    {
        return AdmittedManualTideForecastRefreshSelection::Rejected(Box::new(run));
    }
    AdmittedManualTideForecastRefreshSelection::Accepted(Box::new(
        AdmittedTideForecastRefreshBody {
            run,
            state: AdmittedTideState::Ready,
        },
    ))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdmittedTideForecastPhase {
    Ready,
    Joined,
    Running,
    Terminal,
}

enum AdmittedTideState {
    Ready,
    Joined(TideForecastJoin),
    Running(RunningTideForecastRefresh),
    Attempting,
    Terminal {
        outcome: LeaseOutcome,
        quarantine: Option<TideForecastQuarantine>,
        receipt: Option<TideForecastCompletionReceipt>,
        report: Option<TideForecastRefreshReport>,
    },
}

#[must_use = "tide body must retain the original run through terminal custody"]
pub struct AdmittedTideForecastRefreshBody {
    run: AdminOperationRun,
    state: AdmittedTideState,
}

impl AdmittedTideForecastRefreshBody {
    /// report exact callback custody
    pub const fn phase(&self) -> AdmittedTideForecastPhase {
        match self.state {
            AdmittedTideState::Ready => AdmittedTideForecastPhase::Ready,
            AdmittedTideState::Joined(_) => AdmittedTideForecastPhase::Joined,
            AdmittedTideState::Running(_) | AdmittedTideState::Attempting => {
                AdmittedTideForecastPhase::Running
            }
            AdmittedTideState::Terminal { .. } => AdmittedTideForecastPhase::Terminal,
        }
    }

    /// issue one join-tracked renewal
    pub fn begin_renewal(
        &mut self,
    ) -> Result<AdminOperationRenewal, AdminOperationRenewalStartError> {
        self.run.begin_renewal()
    }

    /// observe loss and release only an owned core guard
    pub fn observe_renewal<I, D>(
        &mut self,
        receipt: AdminOperationRenewalReceipt<I, D>,
        core: &mut TideForecastRefreshState,
    ) -> Result<AdminOperationRenewalOutcome<I, D>, AdminOperationRenewalObservationError> {
        let observed = self.run.observe_renewal(receipt);
        // loss prevents every later provider-to-store or TTL effect
        if matches!(&observed, Ok(AdminOperationRenewalOutcome::Lost(_))) {
            self.abandon(core);
        }
        observed
    }

    /// delegate exact force true to the source core
    pub fn start<E: TideForecastRefreshEffects>(
        &mut self,
        scheduler: &SchedulerOwnership,
        core: &mut TideForecastRefreshState,
        effects: &mut E,
    ) -> AdmittedTideStep {
        // start is single-use
        if !matches!(self.state, AdmittedTideState::Ready) {
            return AdmittedTideStep::NotReady(self.phase());
        }
        let started = self.run.start_new_effect(scheduler, || {
            start_tide_forecast_refresh(
                core,
                TideForecastRefreshOptions {
                    force: true,
                    ttl_hours: TIDE_FORECAST_DEFAULT_TTL_HOURS,
                },
                effects,
            )
        });
        match started {
            Err(source) => {
                self.terminal(LeaseOutcome::Failed, None, None, None);
                AdmittedTideStep::Failed(source)
            }
            Ok(TideForecastRefreshStart::Joined(join)) => {
                self.state = AdmittedTideState::Joined(join);
                AdmittedTideStep::Joined
            }
            Ok(TideForecastRefreshStart::Running(running)) => {
                self.state = AdmittedTideState::Running(running);
                AdmittedTideStep::Running
            }
            Ok(TideForecastRefreshStart::Completed(report))
            | Ok(TideForecastRefreshStart::Skipped(report)) => {
                self.terminal(LeaseOutcome::Succeeded, Some(report), None, None);
                AdmittedTideStep::Completed(report)
            }
        }
    }

    /// settle a follower only from an opaque core receipt
    pub fn observe_join(
        &mut self,
        scheduler: &SchedulerOwnership,
        receipt: TideForecastCompletionReceipt,
    ) -> AdmittedTideJoinObservation {
        let state = mem::replace(&mut self.state, AdmittedTideState::Attempting);
        let AdmittedTideState::Joined(join) = state else {
            self.state = state;
            return AdmittedTideJoinObservation::Rejected(receipt);
        };
        let joined = match join.observe(receipt) {
            Ok(joined) => joined,
            Err(join) => {
                self.state = AdmittedTideState::Joined(join);
                return AdmittedTideJoinObservation::Rejected(receipt);
            }
        };
        // an exact core receipt cannot publish after the original run loses authority
        if let Err(source) = self.run.start_new_effect(scheduler, || ()) {
            self.terminal(LeaseOutcome::Failed, None, None, None);
            return AdmittedTideJoinObservation::AuthorityLost { receipt, source };
        }
        match joined {
            TideForecastJoinOutcome::Completed(report) => {
                self.terminal(LeaseOutcome::Succeeded, Some(report), None, Some(receipt));
                AdmittedTideJoinObservation::Completed(report)
            }
            TideForecastJoinOutcome::Abandoned => {
                self.terminal(LeaseOutcome::Failed, None, None, Some(receipt));
                AdmittedTideJoinObservation::Abandoned
            }
        }
    }

    /// accept an exact active station callback before starting target writes
    pub fn complete_station<E: TideForecastRefreshEffects>(
        &mut self,
        scheduler: &SchedulerOwnership,
        token: TideForecastStationToken,
        outcome: Result<Vec<TideForecastRecord>, E::Error>,
        core: &mut TideForecastRefreshState,
        effects: &mut E,
    ) -> AdmittedTideStationCallback<E::Error> {
        let state = mem::replace(&mut self.state, AdmittedTideState::Attempting);
        let AdmittedTideState::Running(mut running) = state else {
            self.state = state;
            return AdmittedTideStationCallback::Rejected { outcome, token };
        };
        // foreign generations preserve provider outcome before store starts
        if !running.owns_station_token(token) {
            self.state = AdmittedTideState::Running(running);
            return AdmittedTideStationCallback::Rejected { outcome, token };
        }
        let mut retained_outcome = Some(outcome);
        match self.run.start_new_effect(scheduler, || {
            running.complete_station(
                token,
                retained_outcome
                    .take()
                    .expect("admitted station callback must remain available"),
                core,
                effects,
            )
        }) {
            Err(source) => {
                self.abandon_running(running, core);
                AdmittedTideStationCallback::AuthorityLost {
                    outcome: retained_outcome
                        .take()
                        .expect("denied station callback must remain unconsumed"),
                    source,
                    token,
                }
            }
            Ok(progress) => AdmittedTideStationCallback::Accepted(self.progress(running, progress)),
        }
    }

    /// accept an exact active target-write callback
    pub fn complete_write<E: TideForecastRefreshEffects>(
        &mut self,
        scheduler: &SchedulerOwnership,
        token: TideForecastWriteToken,
        outcome: Result<(), E::Error>,
        core: &mut TideForecastRefreshState,
        effects: &mut E,
    ) -> AdmittedTideWriteCallback<E::Error> {
        let state = mem::replace(&mut self.state, AdmittedTideState::Attempting);
        let AdmittedTideState::Running(mut running) = state else {
            self.state = state;
            return AdmittedTideWriteCallback::Rejected { outcome, token };
        };
        // foreign generations preserve store outcome
        if !running.owns_write_token(token) {
            self.state = AdmittedTideState::Running(running);
            return AdmittedTideWriteCallback::Rejected { outcome, token };
        }
        let mut retained_outcome = Some(outcome);
        match self.run.start_new_effect(scheduler, || {
            running.complete_write(
                token,
                retained_outcome
                    .take()
                    .expect("admitted write callback must remain available"),
                core,
                effects,
            )
        }) {
            Err(source) => {
                self.abandon_running(running, core);
                AdmittedTideWriteCallback::AuthorityLost {
                    outcome: retained_outcome
                        .take()
                        .expect("denied write callback must remain unconsumed"),
                    source,
                    token,
                }
            }
            Ok(progress) => AdmittedTideWriteCallback::Accepted(self.progress(running, progress)),
        }
    }

    /// transfer only stopped terminal custody
    pub fn into_terminal(self) -> AdmittedTideTerminalTransition {
        match self.state {
            AdmittedTideState::Terminal {
                outcome,
                quarantine,
                receipt,
                report,
            } => AdmittedTideTerminalTransition::Ready(CompletedAdmittedTideForecastRefresh {
                outcome,
                quarantine,
                receipt,
                report,
                run: self.run,
            }),
            _ => AdmittedTideTerminalTransition::Pending(self),
        }
    }

    /// map core callback progress and retain unresolved sibling writes
    fn progress(
        &mut self,
        running: RunningTideForecastRefresh,
        progress: TideForecastRefreshProgress,
    ) -> AdmittedTideStep {
        match progress {
            TideForecastRefreshProgress::Ignored
            | TideForecastRefreshProgress::BackgroundSettled => {
                self.state = AdmittedTideState::Running(running);
                AdmittedTideStep::Ignored
            }
            TideForecastRefreshProgress::Running => {
                self.state = AdmittedTideState::Running(running);
                AdmittedTideStep::Running
            }
            TideForecastRefreshProgress::Completed { receipt, report } => {
                let quarantine = TideForecastQuarantine::from_running(running);
                self.terminal(
                    LeaseOutcome::Succeeded,
                    Some(report),
                    quarantine,
                    Some(receipt),
                );
                AdmittedTideStep::Completed(report)
            }
        }
    }

    /// abandon exact owned generation and retain observation-only callbacks
    fn abandon_running(
        &mut self,
        mut running: RunningTideForecastRefresh,
        core: &mut TideForecastRefreshState,
    ) {
        let Some(receipt) = running.abandon_outer(core) else {
            // a foreign core cannot poison the real generation; retain closed local custody
            self.run.stop_heartbeat();
            self.state = AdmittedTideState::Running(running);
            return;
        };
        let quarantine = TideForecastQuarantine::from_running(running);
        self.terminal(LeaseOutcome::Failed, None, quarantine, Some(receipt));
    }

    /// abandon only a running owner, never a joined follower's guard
    fn abandon(&mut self, core: &mut TideForecastRefreshState) {
        let state = mem::replace(&mut self.state, AdmittedTideState::Attempting);
        match state {
            AdmittedTideState::Running(running) => self.abandon_running(running, core),
            AdmittedTideState::Terminal {
                quarantine,
                receipt,
                report,
                ..
            } => self.terminal(LeaseOutcome::Failed, report, quarantine, receipt),
            AdmittedTideState::Ready
            | AdmittedTideState::Joined(_)
            | AdmittedTideState::Attempting => {
                self.terminal(LeaseOutcome::Failed, None, None, None);
            }
        }
    }

    /// stop heartbeat and all new effect admission
    fn terminal(
        &mut self,
        outcome: LeaseOutcome,
        report: Option<TideForecastRefreshReport>,
        quarantine: Option<TideForecastQuarantine>,
        receipt: Option<TideForecastCompletionReceipt>,
    ) {
        self.run.stop_heartbeat();
        self.state = AdmittedTideState::Terminal {
            outcome,
            quarantine,
            receipt,
            report,
        };
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdmittedTideStep {
    Joined,
    Running,
    Ignored,
    Completed(TideForecastRefreshReport),
    Failed(AdminOperationEffectAdmissionError),
    NotReady(AdmittedTideForecastPhase),
}

#[must_use = "rejected station callbacks retain provider outcome"]
pub enum AdmittedTideStationCallback<E> {
    Accepted(AdmittedTideStep),
    AuthorityLost {
        outcome: Result<Vec<TideForecastRecord>, E>,
        source: AdminOperationEffectAdmissionError,
        token: TideForecastStationToken,
    },
    Rejected {
        outcome: Result<Vec<TideForecastRecord>, E>,
        token: TideForecastStationToken,
    },
}

#[must_use = "rejected write callbacks retain store outcome"]
pub enum AdmittedTideWriteCallback<E> {
    Accepted(AdmittedTideStep),
    AuthorityLost {
        outcome: Result<(), E>,
        source: AdminOperationEffectAdmissionError,
        token: TideForecastWriteToken,
    },
    Rejected {
        outcome: Result<(), E>,
        token: TideForecastWriteToken,
    },
}

pub enum AdmittedTideJoinObservation {
    Completed(TideForecastRefreshReport),
    Abandoned,
    AuthorityLost {
        receipt: TideForecastCompletionReceipt,
        source: AdminOperationEffectAdmissionError,
    },
    Rejected(TideForecastCompletionReceipt),
}

/// retain unresolved callbacks for bounded observation-only handoff
pub struct TideForecastQuarantine {
    running: RunningTideForecastRefresh,
}

impl TideForecastQuarantine {
    /// create custody only while callbacks remain unresolved
    fn from_running(running: RunningTideForecastRefresh) -> Option<Self> {
        running
            .has_unresolved_callbacks()
            .then_some(Self { running })
    }

    /// report unresolved callback custody
    pub fn has_unresolved(&self) -> bool {
        self.running.has_unresolved_callbacks()
    }

    /// prove completion or abandonment receipt identity for this detached generation
    fn owns_receipt(&self, receipt: TideForecastCompletionReceipt) -> bool {
        self.running.owns_receipt(receipt)
    }

    /// observe an abandoned station without starting target writes
    pub fn observe_station<E>(
        &mut self,
        token: TideForecastStationToken,
        outcome: Result<Vec<TideForecastRecord>, E>,
    ) -> TideForecastQuarantineObservation<E, Vec<TideForecastRecord>> {
        // exact token retirement never inspects provider contents
        if self.running.observe_abandoned_station(token) {
            TideForecastQuarantineObservation::Observed
        } else {
            TideForecastQuarantineObservation::Rejected(outcome)
        }
    }

    /// observe an already-handed sibling write without telemetry, stores or TTL
    pub fn observe_write<E>(
        &mut self,
        token: TideForecastWriteToken,
        outcome: Result<(), E>,
    ) -> TideForecastQuarantineObservation<E, ()> {
        // exact token retirement never interprets store success or failure
        if self.running.observe_abandoned_write(token) {
            TideForecastQuarantineObservation::Observed
        } else {
            TideForecastQuarantineObservation::Rejected(outcome)
        }
    }
}

pub enum TideForecastQuarantineObservation<E, T> {
    Observed,
    Rejected(Result<T, E>),
}

#[must_use = "completed tide custody still requires fenced finish"]
pub struct CompletedAdmittedTideForecastRefresh {
    outcome: LeaseOutcome,
    quarantine: Option<TideForecastQuarantine>,
    receipt: Option<TideForecastCompletionReceipt>,
    report: Option<TideForecastRefreshReport>,
    run: AdminOperationRun,
}

impl CompletedAdmittedTideForecastRefresh {
    /// return core-minted completion or abandonment receipt
    pub const fn receipt(&self) -> Option<TideForecastCompletionReceipt> {
        self.receipt
    }
    /// return terminal report
    pub const fn report(&self) -> Option<TideForecastRefreshReport> {
        self.report
    }
    /// return the conservative result used by fenced finish
    pub const fn outcome(&self) -> LeaseOutcome {
        self.outcome
    }
    /// transfer unresolved custody to bounded runtime quarantine
    pub fn take_quarantine(&mut self) -> Option<TideForecastQuarantine> {
        // failed or heartbeat-uncertain custody must retain the stopped run
        if self.outcome == LeaseOutcome::Failed || self.run.renewal_in_flight() {
            return None;
        }
        self.quarantine.take()
    }
    /// consume failed unresolved custody into a no-finish quarantine handoff
    pub fn into_unresolved_quarantine(mut self) -> AdmittedTideQuarantineTransition {
        let exact_unresolved =
            self.receipt
                .zip(self.quarantine.as_ref())
                .is_some_and(|(receipt, quarantine)| {
                    quarantine.has_unresolved() && quarantine.owns_receipt(receipt)
                });
        // success and settled failures retain ordinary fenced finish custody
        if self.outcome != LeaseOutcome::Failed || !exact_unresolved {
            return AdmittedTideQuarantineTransition::NotEligible(self);
        }
        AdmittedTideQuarantineTransition::Quarantined(QuarantinedAdmittedTideForecastRefresh {
            quarantine: self
                .quarantine
                .take()
                .expect("eligible tide quarantine must retain callback custody"),
            receipt: self
                .receipt
                .expect("eligible tide quarantine must retain exact core receipt"),
            run: self.run,
        })
    }
    /// observe late renewal loss
    pub fn observe_renewal<I, D>(
        &mut self,
        receipt: AdminOperationRenewalReceipt<I, D>,
    ) -> Result<AdminOperationRenewalOutcome<I, D>, AdminOperationRenewalObservationError> {
        let observed = self.run.observe_renewal(receipt);
        // late loss overrides optimistic success
        if matches!(&observed, Ok(AdminOperationRenewalOutcome::Lost(_))) {
            self.outcome = LeaseOutcome::Failed;
        }
        observed
    }
    /// perform original token-fenced finish
    pub fn finish<I: AdminOperationRunInputs, D: AdminOperationRunDatabase>(
        &mut self,
        inputs: &mut I,
        database: &mut D,
    ) -> Result<AdminOperationFinish, AdmittedTideFinishError<I::Error, D::Error>> {
        let unresolved_failed = self.outcome == LeaseOutcome::Failed
            && self
                .quarantine
                .as_ref()
                .is_some_and(TideForecastQuarantine::has_unresolved);
        // failed unresolved callbacks cannot release their common durable lease early
        if unresolved_failed {
            return Err(AdmittedTideFinishError::PendingQuarantine);
        }
        self.run
            .finish(inputs, database, self.outcome)
            .map_err(AdmittedTideFinishError::Operation)
    }
}

/// preserve the stopped run when failed callbacks require bounded quarantine
pub enum AdmittedTideQuarantineTransition {
    Quarantined(QuarantinedAdmittedTideForecastRefresh),
    NotEligible(CompletedAdmittedTideForecastRefresh),
}

/// retain exact failed callback custody without retry, cancellation or finish authority
pub struct QuarantinedAdmittedTideForecastRefresh {
    quarantine: TideForecastQuarantine,
    receipt: TideForecastCompletionReceipt,
    run: AdminOperationRun,
}

impl QuarantinedAdmittedTideForecastRefresh {
    /// return the conservative quarantined operation outcome
    pub const fn outcome(&self) -> LeaseOutcome {
        LeaseOutcome::Failed
    }

    /// return core-minted exact completion or abandonment proof
    pub const fn receipt(&self) -> TideForecastCompletionReceipt {
        self.receipt
    }

    /// report whether every already-handed callback has been observed
    pub fn callbacks_settled(&self) -> bool {
        !self.quarantine.has_unresolved()
    }

    /// observe one abandoned station without interpreting its provider result
    pub fn observe_station<E>(
        &mut self,
        token: TideForecastStationToken,
        outcome: Result<Vec<TideForecastRecord>, E>,
    ) -> TideForecastQuarantineObservation<E, Vec<TideForecastRecord>> {
        self.quarantine.observe_station(token, outcome)
    }

    /// observe one abandoned write without interpreting its store result
    pub fn observe_write<E>(
        &mut self,
        token: TideForecastWriteToken,
        outcome: Result<(), E>,
    ) -> TideForecastQuarantineObservation<E, ()> {
        self.quarantine.observe_write(token, outcome)
    }

    /// join one already-issued heartbeat without reopening or finishing the run
    pub fn observe_renewal<I, D>(
        &mut self,
        receipt: AdminOperationRenewalReceipt<I, D>,
    ) -> Result<AdminOperationRenewalOutcome<I, D>, AdminOperationRenewalObservationError> {
        self.run.observe_renewal(receipt)
    }
}

/// distinguish unresolved quarantine from existing fenced finish failures
pub enum AdmittedTideFinishError<I, D> {
    PendingQuarantine,
    Operation(AdminOperationFinishError<I, D>),
}

pub enum AdmittedTideTerminalTransition {
    Ready(CompletedAdmittedTideForecastRefresh),
    Pending(AdmittedTideForecastRefreshBody),
}

#[cfg(test)]
#[path = "admitted_tide_forecast_refresh_tests.rs"]
mod tests;
