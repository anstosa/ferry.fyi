//! Bind one authorized manual Supporter reconciliation run to the actual retained async owner.

use std::{future::Future, sync::Arc};

use super::{
    admin_operation::LeaseOutcome,
    admin_operation_run::{
        AdminOperationEffectAdmissionError, AdminOperationFinish, AdminOperationFinishError,
        AdminOperationRenewal, AdminOperationRenewalObservationError, AdminOperationRenewalOutcome,
        AdminOperationRenewalReceipt, AdminOperationRenewalStartError, AdminOperationRun,
        AdminOperationRunDatabase, AdminOperationRunInputs,
    },
    ownership::SchedulerOwnership,
};
use crate::{
    api::admin_operations_route::AdminOperationName,
    persistence::supporter_pending_recovery::{
        PendingRecoveryResult, PendingRecoveryTaskOwner, PendingSupporterRecoveryStore,
        start_pending_supporter_recovery,
    },
};

/// Preserve the original committed run when its logical or physical key is not canonical.
#[must_use = "a rejected manual operation still owns its committed lease"]
pub enum AdmittedSupporterReconcileSelection {
    Accepted(AdmittedSupporterReconcileBody),
    Rejected(AdminOperationRun),
}

/// Select only an already-authorized manual Supporter reconciliation operation.
///
/// Authentication, owner authorization and confirmation belong to the caller that created the
/// committed run; this selector grants none of them and fabricates no scheduler provenance.
pub fn select_admitted_supporter_reconcile(
    run: AdminOperationRun,
) -> AdmittedSupporterReconcileSelection {
    // both logical registry identity and physical lease row must name the exact source operation
    if run.requested_operation() != AdminOperationName::SupporterEntitlementReconcile
        || run.lease_operation() != AdminOperationName::SupporterEntitlementReconcile
    {
        return AdmittedSupporterReconcileSelection::Rejected(run);
    }
    AdmittedSupporterReconcileSelection::Accepted(AdmittedSupporterReconcileBody { run })
}

/// Retain the ready committed controller until the actual task owner accepts one operation.
#[must_use = "the admitted manual body must start or retain its committed lease"]
pub struct AdmittedSupporterReconcileBody {
    run: AdminOperationRun,
}

/// Resolve the error type owned by one actual recovery task owner.
pub type AdmittedSupporterReconcileOwnerError<O> =
    <<O as PendingRecoveryTaskOwner>::Store as PendingSupporterRecoveryStore>::Error;

/// Keep a definite local refusal distinct from the actual recovery terminal.
#[derive(Debug, PartialEq)]
pub enum AdmittedSupporterReconcileTerminal<E> {
    EffectAdmission(AdminOperationEffectAdmissionError),
    Recovery(PendingRecoveryResult<E>),
}

/// Return either independently observable admitted work or a closed local refusal.
#[must_use = "started recovery requires its receipt join; failed recovery requires fenced finish"]
pub enum AdmittedSupporterReconcileStart<R, E> {
    Started {
        pending: AdmittedSupporterReconcilePending,
        observer: AdmittedSupporterReconcileObserver<R>,
    },
    Failed(CompletedAdmittedSupporterReconcile<E>),
}

impl AdmittedSupporterReconcileBody {
    /// Borrow the exact committed controller before effect admission.
    pub const fn run(&self) -> &AdminOperationRun {
        &self.run
    }

    /// Issue one join-tracked heartbeat while no recovery task has started.
    pub fn begin_renewal(
        &mut self,
    ) -> Result<AdminOperationRenewal, AdminOperationRenewalStartError> {
        self.run.begin_renewal()
    }

    /// Observe one exact pre-start heartbeat and close admission on every known loss.
    pub fn observe_renewal<I, D>(
        &mut self,
        receipt: AdminOperationRenewalReceipt<I, D>,
    ) -> Result<AdminOperationRenewalOutcome<I, D>, AdminOperationRenewalObservationError> {
        self.run.observe_renewal(receipt)
    }

    /// Transfer the actual recovery future to its retained owner under the original lease gate.
    pub fn start<O: PendingRecoveryTaskOwner>(
        mut self,
        scheduler: &SchedulerOwnership,
        owner: &O,
    ) -> AdmittedSupporterReconcileStart<O::Receipt, AdmittedSupporterReconcileOwnerError<O>> {
        let admitted = self.run.start_new_effect(scheduler, || {
            let identity = Arc::new(());
            let receipt = start_pending_supporter_recovery(owner);
            (identity, receipt)
        });
        match admitted {
            Ok((identity, receipt)) => AdmittedSupporterReconcileStart::Started {
                pending: AdmittedSupporterReconcilePending {
                    forced_failure: false,
                    identity: Arc::clone(&identity),
                    run: self.run,
                },
                observer: AdmittedSupporterReconcileObserver { identity, receipt },
            },
            Err(source) => {
                self.run.stop_heartbeat();
                AdmittedSupporterReconcileStart::Failed(CompletedAdmittedSupporterReconcile {
                    outcome: LeaseOutcome::Failed,
                    run: self.run,
                    terminal: AdmittedSupporterReconcileTerminal::EffectAdmission(source),
                })
            }
        }
    }
}

/// Observe one owner-retained recovery future without holding the admin controller in that task.
#[must_use = "the admitted recovery observer must settle into its exact join receipt"]
pub struct AdmittedSupporterReconcileObserver<R> {
    identity: Arc<()>,
    receipt: R,
}

impl<R: Future> AdmittedSupporterReconcileObserver<R> {
    /// Await only the task owner's observer and retain its unforgeable local join identity.
    pub async fn wait(self) -> AdmittedSupporterReconcileReceipt<R::Output> {
        let result = self.receipt.await;
        AdmittedSupporterReconcileReceipt {
            identity: self.identity,
            result,
        }
    }
}

/// Carry one settled recovery result back to only its original committed controller.
#[must_use = "the recovery receipt must be joined before terminal finish"]
pub struct AdmittedSupporterReconcileReceipt<T> {
    identity: Arc<()>,
    result: T,
}

/// Retain heartbeat and original finish custody while the actual recovery runs independently.
#[must_use = "pending recovery must join its receipt before terminal finish"]
pub struct AdmittedSupporterReconcilePending {
    forced_failure: bool,
    identity: Arc<()>,
    run: AdminOperationRun,
}

impl AdmittedSupporterReconcilePending {
    /// Borrow the original controller without exposing its lease token.
    pub const fn run(&self) -> &AdminOperationRun {
        &self.run
    }

    /// Issue one non-overlapping heartbeat while the retained recovery task is pending.
    pub fn begin_renewal(
        &mut self,
    ) -> Result<AdminOperationRenewal, AdminOperationRenewalStartError> {
        self.run.begin_renewal()
    }

    /// Observe the exact heartbeat and remember known lease loss across later recovery success.
    pub fn observe_renewal<I, D>(
        &mut self,
        receipt: AdminOperationRenewalReceipt<I, D>,
    ) -> Result<AdminOperationRenewalOutcome<I, D>, AdminOperationRenewalObservationError> {
        let observed = self.run.observe_renewal(receipt);
        // a lost extension makes the admin result failed even if admitted recovery later succeeds
        if matches!(&observed, Ok(AdminOperationRenewalOutcome::Lost(_))) {
            self.forced_failure = true;
        }
        observed
    }

    /// Join only the matching recovery result and close heartbeat before terminal publication.
    pub fn observe_recovery<E>(
        mut self,
        receipt: AdmittedSupporterReconcileReceipt<PendingRecoveryResult<E>>,
    ) -> AdmittedSupporterReconcileObservation<E> {
        // a receipt from another admitted run retains both sides without altering either controller
        if !Arc::ptr_eq(&self.identity, &receipt.identity) {
            return AdmittedSupporterReconcileObservation::Foreign {
                pending: self,
                receipt,
            };
        }
        self.run.stop_heartbeat();
        let outcome = if receipt.result.is_ok() && !self.forced_failure {
            LeaseOutcome::Succeeded
        } else {
            LeaseOutcome::Failed
        };
        AdmittedSupporterReconcileObservation::Completed(CompletedAdmittedSupporterReconcile {
            outcome,
            run: self.run,
            terminal: AdmittedSupporterReconcileTerminal::Recovery(receipt.result),
        })
    }
}

/// Preserve both pending and receipt custody when a cross-run join is rejected.
#[must_use = "foreign receipts leave both admitted operations unconsumed"]
pub enum AdmittedSupporterReconcileObservation<E> {
    Completed(CompletedAdmittedSupporterReconcile<E>),
    Foreign {
        pending: AdmittedSupporterReconcilePending,
        receipt: AdmittedSupporterReconcileReceipt<PendingRecoveryResult<E>>,
    },
}

/// Retain stopped controller, full source terminal and conservative finish outcome together.
#[must_use = "completed recovery custody still requires token-fenced finish"]
pub struct CompletedAdmittedSupporterReconcile<E> {
    outcome: LeaseOutcome,
    run: AdminOperationRun,
    terminal: AdmittedSupporterReconcileTerminal<E>,
}

impl<E> CompletedAdmittedSupporterReconcile<E> {
    /// Return the conservative decision used by the original fenced finish.
    pub const fn outcome(&self) -> LeaseOutcome {
        self.outcome
    }

    /// Borrow the complete typed terminal without discarding recovery progress or cause.
    pub const fn terminal(&self) -> &AdmittedSupporterReconcileTerminal<E> {
        &self.terminal
    }

    /// Borrow the stopped original controller for lifecycle inspection.
    pub const fn run(&self) -> &AdminOperationRun {
        &self.run
    }

    /// Observe an already-issued heartbeat and downgrade success after any known lease loss.
    pub fn observe_renewal<I, D>(
        &mut self,
        receipt: AdminOperationRenewalReceipt<I, D>,
    ) -> Result<AdminOperationRenewalOutcome<I, D>, AdminOperationRenewalObservationError> {
        let observed = self.run.observe_renewal(receipt);
        // terminal source success cannot override an unconfirmed physical lease extension
        if matches!(&observed, Ok(AdminOperationRenewalOutcome::Lost(_))) {
            self.outcome = LeaseOutcome::Failed;
        }
        observed
    }

    /// Finish the exact original physical row after all issued heartbeat joins settle.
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
#[path = "admitted_supporter_reconcile_actual_tests.rs"]
mod tests;
