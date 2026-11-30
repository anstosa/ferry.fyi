//! Bind one authorized manual Supporter action-window cleanup to its committed operation run.

use std::{mem, sync::Arc};

use super::{
    admin_operation::LeaseOutcome,
    admin_operation_run::{
        AdminOperationEffectAdmissionError, AdminOperationFinish, AdminOperationFinishError,
        AdminOperationRenewal, AdminOperationRenewalObservationError, AdminOperationRenewalOutcome,
        AdminOperationRenewalReceipt, AdminOperationRenewalStartError, AdminOperationRun,
        AdminOperationRunDatabase, AdminOperationRunInputs,
    },
    ownership::SchedulerOwnership,
    supporter_provider_action_window_cleanup::SupporterProviderActionWindowCleanupResult,
};
use crate::{
    api::admin_operations_route::AdminOperationName,
    persistence::supporter_provider_action_window_cleanup_sql::{
        DELETE_EXPIRED_SUPPORTER_PROVIDER_ACTION_WINDOWS,
        SupporterProviderActionWindowCleanupStatement,
    },
};

/// Preserve the original committed run when either operation identity is not canonical.
#[must_use = "a rejected manual operation still owns its committed lease"]
pub enum AdmittedSupporterActionWindowCleanupSelection {
    Accepted(AdmittedSupporterActionWindowCleanupBody),
    Rejected(AdminOperationRun),
}

/// Select only an already-authorized manual Supporter action-window cleanup.
///
/// Authentication, owner authorization and confirmation belong to the caller that created the
/// committed run; this selector grants none of them and fabricates no scheduler provenance.
pub fn select_admitted_supporter_action_window_cleanup(
    run: AdminOperationRun,
) -> AdmittedSupporterActionWindowCleanupSelection {
    // logical and physical identities must both name the manual cleanup row
    if run.requested_operation() != AdminOperationName::SupporterProviderActionWindowCleanup
        || run.lease_operation() != AdminOperationName::SupporterProviderActionWindowCleanup
    {
        return AdmittedSupporterActionWindowCleanupSelection::Rejected(run);
    }
    AdmittedSupporterActionWindowCleanupSelection::Accepted(
        AdmittedSupporterActionWindowCleanupBody {
            run,
            state: AdmittedSupporterActionWindowCleanupState::Ready,
        },
    )
}

/// Expose the accepted immutable cleanup statement only during submission.
pub struct AdmittedSupporterActionWindowCleanupStatementView<'a> {
    statement: &'a SupporterProviderActionWindowCleanupStatement,
}

impl AdmittedSupporterActionWindowCleanupStatementView<'_> {
    /// Return the exact existing database-time cleanup statement contract.
    pub const fn statement(&self) -> &SupporterProviderActionWindowCleanupStatement {
        self.statement
    }
}

/// Retain the process-local identity for one successfully submitted statement.
#[must_use = "the submitted cleanup statement must yield one observed receipt"]
pub struct AdmittedSupporterActionWindowCleanupSubmittedStatement {
    identity: Arc<()>,
}

impl AdmittedSupporterActionWindowCleanupSubmittedStatement {
    /// Consume the submitted handle into its exact statement result receipt.
    pub fn complete<E>(
        self,
        outcome: Result<u64, E>,
    ) -> AdmittedSupporterActionWindowCleanupStatementReceipt<E> {
        AdmittedSupporterActionWindowCleanupStatementReceipt {
            identity: self.identity,
            outcome,
        }
    }
}

/// Carry one settled statement result back to only its original committed controller.
#[must_use = "the cleanup statement receipt must be joined before terminal finish"]
pub struct AdmittedSupporterActionWindowCleanupStatementReceipt<E> {
    identity: Arc<()>,
    outcome: Result<u64, E>,
}

/// Report whether the manual actor is ready, joining its statement, or terminal.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdmittedSupporterActionWindowCleanupPhase {
    Ready,
    AwaitingStatement,
    Terminal,
}

enum AdmittedSupporterActionWindowCleanupState {
    Ready,
    AwaitingStatement {
        identity: Arc<()>,
        renewal_lost: bool,
    },
    Attempting,
    Terminal {
        outcome: LeaseOutcome,
        terminal: AdmittedSupporterActionWindowCleanupTerminal,
    },
}

/// Preserve the certain cleanup result or the conservative failure classification.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdmittedSupporterActionWindowCleanupTerminal {
    Completed(SupporterProviderActionWindowCleanupResult),
    Failed(AdmittedSupporterActionWindowCleanupFailure),
}

/// Classify every fail-closed boundary without retaining adapter error values.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdmittedSupporterActionWindowCleanupFailure {
    EffectAdmission(AdminOperationEffectAdmissionError),
    RenewalLost,
    SubmissionOutcomeUnknown,
    StatementOutcomeUnknown,
    CountOutOfRange { observed: u64 },
}

/// Retain the original committed controller around one joined cleanup statement.
#[must_use = "the admitted cleanup must join its statement and retain terminal custody"]
pub struct AdmittedSupporterActionWindowCleanupBody {
    run: AdminOperationRun,
    state: AdmittedSupporterActionWindowCleanupState,
}

impl AdmittedSupporterActionWindowCleanupBody {
    /// Borrow the exact committed controller without exposing its lease token.
    pub const fn run(&self) -> &AdminOperationRun {
        &self.run
    }

    /// Report actor custody without exposing its process-local receipt identity.
    pub const fn phase(&self) -> AdmittedSupporterActionWindowCleanupPhase {
        // each internal state maps to one externally actionable phase
        match self.state {
            AdmittedSupporterActionWindowCleanupState::Ready => {
                AdmittedSupporterActionWindowCleanupPhase::Ready
            }
            AdmittedSupporterActionWindowCleanupState::AwaitingStatement { .. }
            | AdmittedSupporterActionWindowCleanupState::Attempting => {
                AdmittedSupporterActionWindowCleanupPhase::AwaitingStatement
            }
            AdmittedSupporterActionWindowCleanupState::Terminal { .. } => {
                AdmittedSupporterActionWindowCleanupPhase::Terminal
            }
        }
    }

    /// Return the terminal classification only after statement custody closes.
    pub const fn terminal(&self) -> Option<AdmittedSupporterActionWindowCleanupTerminal> {
        match self.state {
            AdmittedSupporterActionWindowCleanupState::Terminal { terminal, .. } => Some(terminal),
            AdmittedSupporterActionWindowCleanupState::Ready
            | AdmittedSupporterActionWindowCleanupState::AwaitingStatement { .. }
            | AdmittedSupporterActionWindowCleanupState::Attempting => None,
        }
    }

    /// Issue one join-tracked heartbeat before terminalization.
    pub fn begin_renewal(
        &mut self,
    ) -> Result<AdminOperationRenewal, AdminOperationRenewalStartError> {
        self.run.begin_renewal()
    }

    /// Observe one exact heartbeat and retain any pending statement join after lease loss.
    pub fn observe_renewal<I, D>(
        &mut self,
        receipt: AdminOperationRenewalReceipt<I, D>,
    ) -> Result<AdminOperationRenewalOutcome<I, D>, AdminOperationRenewalObservationError> {
        let observed = self.run.observe_renewal(receipt);
        // confirmed lease loss blocks success but cannot discard an already-submitted statement
        if matches!(&observed, Ok(AdminOperationRenewalOutcome::Lost(_))) {
            match &mut self.state {
                AdmittedSupporterActionWindowCleanupState::Ready => {
                    self.set_terminal(AdmittedSupporterActionWindowCleanupTerminal::Failed(
                        AdmittedSupporterActionWindowCleanupFailure::RenewalLost,
                    ));
                }
                AdmittedSupporterActionWindowCleanupState::AwaitingStatement {
                    renewal_lost,
                    ..
                } => *renewal_lost = true,
                AdmittedSupporterActionWindowCleanupState::Terminal { outcome, terminal } => {
                    *outcome = LeaseOutcome::Failed;
                    *terminal = AdmittedSupporterActionWindowCleanupTerminal::Failed(
                        AdmittedSupporterActionWindowCleanupFailure::RenewalLost,
                    );
                }
                AdmittedSupporterActionWindowCleanupState::Attempting => {}
            }
        }
        observed
    }

    /// Submit the existing one-statement cleanup after fresh owner and lease admission.
    ///
    /// The callback must synchronously hand the borrowed view to its executor. An error is an
    /// ambiguous driver outcome and therefore permanently suppresses retry.
    pub fn submit<E>(
        &mut self,
        scheduler: &SchedulerOwnership,
        submit: impl FnOnce(AdmittedSupporterActionWindowCleanupStatementView<'_>) -> Result<(), E>,
    ) -> AdmittedSupporterActionWindowCleanupSubmit<E> {
        // only untouched custody may submit the physical cleanup statement
        if !matches!(self.state, AdmittedSupporterActionWindowCleanupState::Ready) {
            return AdmittedSupporterActionWindowCleanupSubmit::NotReady(self.phase());
        }
        let identity = Arc::new(());
        let command_identity = Arc::clone(&identity);
        let state = &mut self.state;
        let submitted = self.run.start_new_effect(scheduler, || {
            // reserve the receipt join before the callback can panic or return uncertainty
            *state = AdmittedSupporterActionWindowCleanupState::AwaitingStatement {
                identity,
                renewal_lost: false,
            };
            submit(AdmittedSupporterActionWindowCleanupStatementView {
                statement: &DELETE_EXPIRED_SUPPORTER_PROVIDER_ACTION_WINDOWS,
            })
        });
        match submitted {
            Err(source) => {
                self.set_terminal(AdmittedSupporterActionWindowCleanupTerminal::Failed(
                    AdmittedSupporterActionWindowCleanupFailure::EffectAdmission(source),
                ));
                AdmittedSupporterActionWindowCleanupSubmit::AuthorityLost(source)
            }
            Ok(Err(source)) => {
                self.set_terminal(AdmittedSupporterActionWindowCleanupTerminal::Failed(
                    AdmittedSupporterActionWindowCleanupFailure::SubmissionOutcomeUnknown,
                ));
                AdmittedSupporterActionWindowCleanupSubmit::DriverFailed { source }
            }
            Ok(Ok(())) => AdmittedSupporterActionWindowCleanupSubmit::Submitted(
                AdmittedSupporterActionWindowCleanupSubmittedStatement {
                    identity: command_identity,
                },
            ),
        }
    }

    /// Join one exact statement receipt and publish its conservative terminal decision.
    pub fn observe<E>(
        &mut self,
        scheduler: &SchedulerOwnership,
        receipt: AdmittedSupporterActionWindowCleanupStatementReceipt<E>,
    ) -> AdmittedSupporterActionWindowCleanupObservation<E> {
        let prior = mem::replace(
            &mut self.state,
            AdmittedSupporterActionWindowCleanupState::Attempting,
        );
        let AdmittedSupporterActionWindowCleanupState::AwaitingStatement {
            identity,
            renewal_lost,
        } = prior
        else {
            self.state = prior;
            return AdmittedSupporterActionWindowCleanupObservation::Rejected(receipt);
        };
        // a foreign receipt preserves the original pending statement custody unchanged
        if !Arc::ptr_eq(&identity, &receipt.identity) {
            self.state = AdmittedSupporterActionWindowCleanupState::AwaitingStatement {
                identity,
                renewal_lost,
            };
            return AdmittedSupporterActionWindowCleanupObservation::Rejected(receipt);
        }
        // receipt publication cannot succeed after owner transition or confirmed renewal loss
        if renewal_lost {
            self.set_terminal(AdmittedSupporterActionWindowCleanupTerminal::Failed(
                AdmittedSupporterActionWindowCleanupFailure::RenewalLost,
            ));
            return AdmittedSupporterActionWindowCleanupObservation::RenewalLost {
                outcome: receipt.outcome,
            };
        }
        if let Err(source) = self.run.start_new_effect(scheduler, || ()) {
            self.set_terminal(AdmittedSupporterActionWindowCleanupTerminal::Failed(
                AdmittedSupporterActionWindowCleanupFailure::EffectAdmission(source),
            ));
            return AdmittedSupporterActionWindowCleanupObservation::AuthorityLost {
                outcome: receipt.outcome,
                source,
            };
        }
        let observed = match receipt.outcome {
            Ok(observed) => observed,
            Err(source) => {
                self.set_terminal(AdmittedSupporterActionWindowCleanupTerminal::Failed(
                    AdmittedSupporterActionWindowCleanupFailure::StatementOutcomeUnknown,
                ));
                return AdmittedSupporterActionWindowCleanupObservation::StatementFailed { source };
            }
        };
        // the accepted SQL contract can never report beyond its fixed physical-row limit
        if observed > u64::from(DELETE_EXPIRED_SUPPORTER_PROVIDER_ACTION_WINDOWS.max_rows) {
            let failure = AdmittedSupporterActionWindowCleanupFailure::CountOutOfRange { observed };
            self.set_terminal(AdmittedSupporterActionWindowCleanupTerminal::Failed(
                failure,
            ));
            return AdmittedSupporterActionWindowCleanupObservation::InvalidCount(failure);
        }
        let result = SupporterProviderActionWindowCleanupResult {
            deleted: observed as u32,
        };
        self.set_terminal(AdmittedSupporterActionWindowCleanupTerminal::Completed(
            result,
        ));
        AdmittedSupporterActionWindowCleanupObservation::Completed(result)
    }

    /// Transfer only stopped terminal custody to the fenced finish wrapper.
    pub fn into_terminal(self) -> AdmittedSupporterActionWindowCleanupTerminalTransition {
        match self.state {
            AdmittedSupporterActionWindowCleanupState::Terminal { outcome, terminal } => {
                AdmittedSupporterActionWindowCleanupTerminalTransition::Ready(
                    CompletedAdmittedSupporterActionWindowCleanup {
                        outcome,
                        run: self.run,
                        terminal,
                    },
                )
            }
            AdmittedSupporterActionWindowCleanupState::Ready
            | AdmittedSupporterActionWindowCleanupState::AwaitingStatement { .. }
            | AdmittedSupporterActionWindowCleanupState::Attempting => {
                AdmittedSupporterActionWindowCleanupTerminalTransition::Pending(self)
            }
        }
    }

    /// Stop heartbeat and new-effect admission before publishing one terminal decision.
    fn set_terminal(&mut self, terminal: AdmittedSupporterActionWindowCleanupTerminal) {
        let outcome = match terminal {
            AdmittedSupporterActionWindowCleanupTerminal::Completed(_) => LeaseOutcome::Succeeded,
            AdmittedSupporterActionWindowCleanupTerminal::Failed(_) => LeaseOutcome::Failed,
        };
        self.run.stop_heartbeat();
        self.state = AdmittedSupporterActionWindowCleanupState::Terminal { outcome, terminal };
    }
}

/// Return one submitted command or a fail-closed local disposition.
#[must_use = "a submitted cleanup statement must remain held until observation"]
pub enum AdmittedSupporterActionWindowCleanupSubmit<E> {
    Submitted(AdmittedSupporterActionWindowCleanupSubmittedStatement),
    DriverFailed { source: E },
    AuthorityLost(AdminOperationEffectAdmissionError),
    NotReady(AdmittedSupporterActionWindowCleanupPhase),
}

/// Preserve adapter outcomes and rejected receipts without replay.
#[must_use = "a cleanup observation closes only its exact statement custody"]
pub enum AdmittedSupporterActionWindowCleanupObservation<E> {
    Completed(SupporterProviderActionWindowCleanupResult),
    StatementFailed {
        source: E,
    },
    InvalidCount(AdmittedSupporterActionWindowCleanupFailure),
    AuthorityLost {
        outcome: Result<u64, E>,
        source: AdminOperationEffectAdmissionError,
    },
    RenewalLost {
        outcome: Result<u64, E>,
    },
    Rejected(AdmittedSupporterActionWindowCleanupStatementReceipt<E>),
}

/// Preserve the still-pending body or its completed finish controller.
#[must_use = "pending cleanup custody cannot be finished"]
pub enum AdmittedSupporterActionWindowCleanupTerminalTransition {
    Ready(CompletedAdmittedSupporterActionWindowCleanup),
    Pending(AdmittedSupporterActionWindowCleanupBody),
}

/// Retain stopped original custody until renewal joins and fenced finish complete.
#[must_use = "completed cleanup custody still requires token-fenced finish"]
pub struct CompletedAdmittedSupporterActionWindowCleanup {
    outcome: LeaseOutcome,
    run: AdminOperationRun,
    terminal: AdmittedSupporterActionWindowCleanupTerminal,
}

impl CompletedAdmittedSupporterActionWindowCleanup {
    /// Return the conservative decision used by the original fenced finish.
    pub const fn outcome(&self) -> LeaseOutcome {
        self.outcome
    }

    /// Return the certain cleanup result or conservative failure classification.
    pub const fn terminal(&self) -> AdmittedSupporterActionWindowCleanupTerminal {
        self.terminal
    }

    /// Borrow the stopped original controller for lifecycle inspection.
    pub const fn run(&self) -> &AdminOperationRun {
        &self.run
    }

    /// Observe a late issued heartbeat and downgrade prior success on known lease loss.
    pub fn observe_renewal<I, D>(
        &mut self,
        receipt: AdminOperationRenewalReceipt<I, D>,
    ) -> Result<AdminOperationRenewalOutcome<I, D>, AdminOperationRenewalObservationError> {
        let observed = self.run.observe_renewal(receipt);
        // late lease loss overrides any earlier successful statement result
        if matches!(&observed, Ok(AdminOperationRenewalOutcome::Lost(_))) {
            self.outcome = LeaseOutcome::Failed;
            self.terminal = AdmittedSupporterActionWindowCleanupTerminal::Failed(
                AdmittedSupporterActionWindowCleanupFailure::RenewalLost,
            );
        }
        observed
    }

    /// Finish the exact original row after every issued heartbeat has been joined.
    pub fn finish<I, D>(
        &mut self,
        inputs: &mut I,
        database: &mut D,
    ) -> Result<AdminOperationFinish, AdminOperationFinishError<I::Error, D::Error>>
    where
        I: AdminOperationRunInputs,
        D: AdminOperationRunDatabase,
    {
        self.run.finish(inputs, database, self.outcome)
    }
}

#[cfg(test)]
#[path = "admitted_supporter_action_window_cleanup_tests.rs"]
mod tests;
