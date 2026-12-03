//! Execute notification-capable and manual short refreshes under their admitted leases.

use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
};

use super::{
    admin_operation::LeaseOutcome,
    admin_operation_run::{
        AdminOperationEffectAdmissionError, AdminOperationFinish, AdminOperationFinishError,
        AdminOperationRenewal, AdminOperationRenewalObservationError, AdminOperationRenewalOutcome,
        AdminOperationRenewalReceipt, AdminOperationRenewalStartError, AdminOperationRun,
        AdminOperationRunDatabase, AdminOperationRunInputs,
    },
    current_scheduler_job_sink::{
        CurrentSchedulerAdmittedOwnerOperation, CurrentSchedulerJobMetadata,
    },
    ownership::{AdmissionError, SchedulerOwnership},
    wsf_short_refresh::{
        WSF_SHORT_REFRESH, WsfShortRefreshEffects, WsfShortRefreshInvocation,
        WsfShortRefreshReport, WsfShortRefreshRunError, WsfShortRefreshStart, WsfShortRefreshState,
    },
};
use crate::api::admin_operations_route::AdminOperationName;

/// preserve an unrelated admitted operation without consuming its lease controller.
#[derive(Debug)]
pub enum WsfAdmittedShortBodyStart<E> {
    Mismatch(CurrentSchedulerAdmittedOwnerOperation),
    Executed(WsfAdmittedShortBody<E>),
}

/// Preserve a mismatched manual run or its completed non-notifying body.
#[derive(Debug)]
pub enum WsfAdmittedManualShortBodyStart<E> {
    Mismatch(AdminOperationRun),
    Executed(WsfAdmittedManualShortBody<E>),
}

/// retain the original lease controller with the completed local body outcome.
#[derive(Debug)]
pub struct WsfAdmittedShortBody<E> {
    metadata: CurrentSchedulerJobMetadata,
    outcome: WsfAdmittedShortBodyOutcome<E>,
    run: AdminOperationRun,
}

/// Retain the recurring controller outside the awaited provider future.
#[must_use = "an admitted async short body must settle or retain its lease controller"]
pub struct RunningWsfAdmittedScheduledShort {
    metadata: CurrentSchedulerJobMetadata,
    run: AdminOperationRun,
    revoked: Arc<AtomicBool>,
    token: WsfAdmittedAsyncShortToken,
}

impl RunningWsfAdmittedScheduledShort {
    /// Return immutable source telemetry while the provider future is pending.
    pub const fn metadata(&self) -> CurrentSchedulerJobMetadata {
        self.metadata
    }

    /// Borrow the committed controller without exposing another effect admission.
    pub const fn run(&self) -> &AdminOperationRun {
        &self.run
    }

    /// Issue one ordinary heartbeat without granting another provider start.
    pub fn begin_renewal(
        &mut self,
    ) -> Result<AdminOperationRenewal, AdminOperationRenewalStartError> {
        self.run.begin_renewal()
    }

    /// Join one heartbeat receipt while the provider future remains externally owned.
    pub fn observe_renewal<I, D>(
        &mut self,
        receipt: AdminOperationRenewalReceipt<I, D>,
    ) -> Result<AdminOperationRenewalOutcome<I, D>, AdminOperationRenewalObservationError> {
        let observed = self.run.observe_renewal(receipt);
        // a confirmed loss revokes a lazily polled permit and any later success receipt
        if matches!(&observed, Ok(AdminOperationRenewalOutcome::Lost(_))) {
            self.revoked.store(true, Ordering::Release);
        }
        observed
    }

    /// Stop heartbeat only after the asynchronous body has reached a known result.
    pub fn settle<E>(
        mut self,
        completion: WsfAdmittedScheduledAsyncShortCompletion<E>,
    ) -> WsfAdmittedScheduledAsyncShortSettlement<E> {
        // another controller's result cannot stop or publish this admitted lease
        if completion.token != self.token {
            return WsfAdmittedScheduledAsyncShortSettlement::Mismatch {
                controller: self,
                completion,
            };
        }
        let result = match completion.result {
            // never erase a real provider error that may retain typed custody
            Err(source) => Err(source),
            Ok(_) if self.revoked.load(Ordering::Acquire) => {
                Err(WsfAdmittedShortBodyError::EffectAdmission(
                    AdminOperationEffectAdmissionError::Closed,
                ))
            }
            Ok(outcome) => Ok(outcome),
        };
        let outcome = short_body_outcome(result);
        self.run.stop_heartbeat();
        WsfAdmittedScheduledAsyncShortSettlement::Settled(WsfAdmittedShortBody {
            metadata: self.metadata,
            outcome,
            run: self.run,
        })
    }
}

/// Retain the manual controller outside the awaited non-notifying provider future.
#[must_use = "an admitted async manual short body must settle or retain its lease controller"]
pub struct RunningWsfAdmittedManualShort {
    run: AdminOperationRun,
    revoked: Arc<AtomicBool>,
    token: WsfAdmittedAsyncShortToken,
}

impl RunningWsfAdmittedManualShort {
    /// Borrow the committed controller without exposing another effect admission.
    pub const fn run(&self) -> &AdminOperationRun {
        &self.run
    }

    /// Issue one ordinary heartbeat without granting another provider start.
    pub fn begin_renewal(
        &mut self,
    ) -> Result<AdminOperationRenewal, AdminOperationRenewalStartError> {
        self.run.begin_renewal()
    }

    /// Join one heartbeat receipt while the provider future remains externally owned.
    pub fn observe_renewal<I, D>(
        &mut self,
        receipt: AdminOperationRenewalReceipt<I, D>,
    ) -> Result<AdminOperationRenewalOutcome<I, D>, AdminOperationRenewalObservationError> {
        let observed = self.run.observe_renewal(receipt);
        // a confirmed loss revokes a lazily polled permit and any later success receipt
        if matches!(&observed, Ok(AdminOperationRenewalOutcome::Lost(_))) {
            self.revoked.store(true, Ordering::Release);
        }
        observed
    }

    /// Stop heartbeat only after the asynchronous body has reached a known result.
    pub fn settle<E>(
        mut self,
        completion: WsfAdmittedManualAsyncShortCompletion<E>,
    ) -> WsfAdmittedManualAsyncShortSettlement<E> {
        // another controller's result cannot stop or publish this admitted lease
        if completion.token != self.token {
            return WsfAdmittedManualAsyncShortSettlement::Mismatch {
                controller: self,
                completion,
            };
        }
        let result = match completion.result {
            // never erase a real provider error that may retain typed custody
            Err(source) => Err(source),
            Ok(_) if self.revoked.load(Ordering::Acquire) => {
                Err(WsfAdmittedShortBodyError::EffectAdmission(
                    AdminOperationEffectAdmissionError::Closed,
                ))
            }
            Ok(outcome) => Ok(outcome),
        };
        let outcome = short_body_outcome(result);
        let lease_outcome = outcome.lease_outcome();
        self.run.stop_heartbeat();
        WsfAdmittedManualAsyncShortSettlement::Settled(WsfAdmittedManualShortBody {
            lease_outcome,
            outcome,
            run: self.run,
        })
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
struct WsfAdmittedAsyncShortToken(u64);

static NEXT_WSF_ADMITTED_ASYNC_SHORT_TOKEN: AtomicU64 = AtomicU64::new(1);

/// Permit exactly one recurring provider future after its original lease gate.
#[must_use = "the recurring async permit must be consumed by its short body"]
pub struct WsfAdmittedScheduledAsyncShortPermit {
    revoked: Arc<AtomicBool>,
    token: WsfAdmittedAsyncShortToken,
}

impl WsfAdmittedScheduledAsyncShortPermit {
    /// Reject first poll after the retained controller observes lease loss.
    pub(super) fn is_revoked(&self) -> bool {
        self.revoked.load(Ordering::Acquire)
    }

    /// Bind one known provider result back to the controller that admitted it.
    pub(super) fn complete<E>(
        self,
        result: Result<Option<WsfShortRefreshReport>, WsfAdmittedShortBodyError<E>>,
    ) -> WsfAdmittedScheduledAsyncShortCompletion<E> {
        WsfAdmittedScheduledAsyncShortCompletion {
            token: self.token,
            result,
        }
    }
}

/// Permit exactly one manual provider future after its original lease gate.
#[must_use = "the manual async permit must be consumed by its short body"]
pub struct WsfAdmittedManualAsyncShortPermit {
    revoked: Arc<AtomicBool>,
    token: WsfAdmittedAsyncShortToken,
}

impl WsfAdmittedManualAsyncShortPermit {
    /// Reject first poll after the retained controller observes lease loss.
    pub(super) fn is_revoked(&self) -> bool {
        self.revoked.load(Ordering::Acquire)
    }

    /// Bind one known provider result back to the controller that admitted it.
    pub(super) fn complete<E>(
        self,
        result: Result<Option<WsfShortRefreshReport>, WsfAdmittedShortBodyError<E>>,
    ) -> WsfAdmittedManualAsyncShortCompletion<E> {
        WsfAdmittedManualAsyncShortCompletion {
            token: self.token,
            result,
        }
    }
}

/// Carry one recurring result without exposing its controller identity.
pub struct WsfAdmittedScheduledAsyncShortCompletion<E> {
    token: WsfAdmittedAsyncShortToken,
    result: Result<Option<WsfShortRefreshReport>, WsfAdmittedShortBodyError<E>>,
}

/// Carry one manual result without exposing its controller identity.
pub struct WsfAdmittedManualAsyncShortCompletion<E> {
    token: WsfAdmittedAsyncShortToken,
    result: Result<Option<WsfShortRefreshReport>, WsfAdmittedShortBodyError<E>>,
}

/// Preserve both sides when a recurring result reaches the wrong controller.
#[must_use = "a mismatch retains both lease and completion custody"]
pub enum WsfAdmittedScheduledAsyncShortSettlement<E> {
    Settled(WsfAdmittedShortBody<E>),
    Mismatch {
        controller: RunningWsfAdmittedScheduledShort,
        completion: WsfAdmittedScheduledAsyncShortCompletion<E>,
    },
}

/// Preserve both sides when a manual result reaches the wrong controller.
#[must_use = "a mismatch retains both lease and completion custody"]
pub enum WsfAdmittedManualAsyncShortSettlement<E> {
    Settled(WsfAdmittedManualShortBody<E>),
    Mismatch {
        controller: RunningWsfAdmittedManualShort,
        completion: WsfAdmittedManualAsyncShortCompletion<E>,
    },
}

/// Preserve recurring mismatch, gate failure, or live async-controller custody.
#[must_use = "scheduled async short custody must be handled explicitly"]
pub enum WsfAdmittedScheduledAsyncShortStart {
    Mismatch(CurrentSchedulerAdmittedOwnerOperation),
    Rejected(WsfAdmittedShortBody<core::convert::Infallible>),
    Started {
        controller: RunningWsfAdmittedScheduledShort,
        permit: WsfAdmittedScheduledAsyncShortPermit,
    },
}

/// Preserve manual mismatch, gate failure, or live async-controller custody.
#[must_use = "manual async short custody must be handled explicitly"]
pub enum WsfAdmittedManualAsyncShortStart {
    Mismatch(AdminOperationRun),
    Rejected(WsfAdmittedManualShortBody<core::convert::Infallible>),
    Started {
        controller: RunningWsfAdmittedManualShort,
        permit: WsfAdmittedManualAsyncShortPermit,
    },
}

impl<E> WsfAdmittedShortBody<E> {
    /// return immutable source telemetry for runtime accounting.
    pub const fn metadata(&self) -> CurrentSchedulerJobMetadata {
        self.metadata
    }

    /// borrow the original controller for heartbeat and shutdown inspection.
    pub const fn run(&self) -> &AdminOperationRun {
        &self.run
    }

    /// borrow the original controller for renewal observation and ordered shutdown.
    pub fn run_mut(&mut self) -> &mut AdminOperationRun {
        &mut self.run
    }

    /// borrow the typed body outcome before choosing terminal lease state.
    pub const fn outcome(&self) -> &WsfAdmittedShortBodyOutcome<E> {
        &self.outcome
    }

    /// transfer the original controller, metadata, and outcome to the runtime join path.
    pub fn into_parts(
        self,
    ) -> (
        AdminOperationRun,
        CurrentSchedulerJobMetadata,
        WsfAdmittedShortBodyOutcome<E>,
    ) {
        (self.run, self.metadata, self.outcome)
    }
}

/// Retain one terminal manual body without inventing scheduler-source metadata.
#[derive(Debug)]
pub struct WsfAdmittedManualShortBody<E> {
    lease_outcome: LeaseOutcome,
    outcome: WsfAdmittedShortBodyOutcome<E>,
    run: AdminOperationRun,
}

impl<E> WsfAdmittedManualShortBody<E> {
    /// Borrow the stopped original controller for lifecycle inspection.
    pub const fn run(&self) -> &AdminOperationRun {
        &self.run
    }

    /// Borrow the provider result independently from later lease-loss evidence.
    pub const fn outcome(&self) -> &WsfAdmittedShortBodyOutcome<E> {
        &self.outcome
    }

    /// Return the conservative terminal decision used by the fenced finish.
    pub const fn lease_outcome(&self) -> LeaseOutcome {
        self.lease_outcome
    }

    /// Join one pre-existing heartbeat and downgrade terminal success on lease loss.
    pub fn observe_renewal<I, D>(
        &mut self,
        receipt: AdminOperationRenewalReceipt<I, D>,
    ) -> Result<AdminOperationRenewalOutcome<I, D>, AdminOperationRenewalObservationError> {
        let observed = self.run.observe_renewal(receipt);
        // any unconfirmed extension makes a prior provider success unsafe to publish
        if matches!(&observed, Ok(AdminOperationRenewalOutcome::Lost(_))) {
            self.lease_outcome = LeaseOutcome::Failed;
        }
        observed
    }

    /// Finish the original physical row only after all heartbeat custody is joined.
    pub fn finish<I, D>(
        &mut self,
        inputs: &mut I,
        database: &mut D,
    ) -> Result<AdminOperationFinish, AdminOperationFinishError<I::Error, D::Error>>
    where
        I: AdminOperationRunInputs,
        D: AdminOperationRunDatabase,
    {
        self.run.finish(inputs, database, self.lease_outcome)
    }
}

/// report overlap, successful work, or the exact admission/effect failure boundary.
#[derive(Debug, Eq, PartialEq)]
pub enum WsfAdmittedShortBodyOutcome<E> {
    Overlapping,
    Completed(WsfShortRefreshReport),
    Failed(WsfAdmittedShortBodyError<E>),
}

impl<E> WsfAdmittedShortBodyOutcome<E> {
    /// map only successful overlap or completion to a successful terminal lease outcome.
    pub const fn lease_outcome(&self) -> LeaseOutcome {
        // a process-local overlap is the source function's successful skip
        match self {
            Self::Overlapping | Self::Completed(_) => LeaseOutcome::Succeeded,
            Self::Failed(_) => LeaseOutcome::Failed,
        }
    }
}

/// keep outer lease admission distinct from local short-refresh failures.
#[derive(Debug, Eq, PartialEq)]
pub enum WsfAdmittedShortBodyError<E> {
    EffectAdmission(AdminOperationEffectAdmissionError),
    ShortAdmission(AdmissionError),
    ShortRun(WsfShortRefreshRunError<E>),
}

/// Run the exact manual non-notifying registry key on its committed shared row.
pub fn run_admitted_wsf_manual_short_body<E: WsfShortRefreshEffects>(
    run: AdminOperationRun,
    scheduler: &SchedulerOwnership,
    state: &mut WsfShortRefreshState,
    effects: &mut E,
) -> WsfAdmittedManualShortBodyStart<E::Error> {
    run_admitted_wsf_manual_short_with(run, scheduler, || {
        run_short_body(
            state,
            effects,
            scheduler,
            WsfShortRefreshInvocation::ManualNonNotifying,
        )
    })
}

/// run one exactly matched scheduled short refresh without acquiring another lease.
pub fn run_admitted_wsf_short_body<E: WsfShortRefreshEffects>(
    admitted: CurrentSchedulerAdmittedOwnerOperation,
    scheduler: &SchedulerOwnership,
    state: &mut WsfShortRefreshState,
    effects: &mut E,
) -> WsfAdmittedShortBodyStart<E::Error> {
    run_admitted_wsf_scheduler_short_with(admitted, scheduler, || {
        run_short_body(
            state,
            effects,
            scheduler,
            WsfShortRefreshInvocation::SchedulerActiveNotifying,
        )
    })
}

/// Admit one recurring asynchronous body while leaving its controller outside the future.
pub fn start_admitted_wsf_scheduler_short_async(
    admitted: CurrentSchedulerAdmittedOwnerOperation,
    scheduler: &SchedulerOwnership,
) -> WsfAdmittedScheduledAsyncShortStart {
    // only the active scheduler logical key may admit this notifying effect
    if admitted.run().requested_operation() != AdminOperationName::WsfShortNotifyingRefresh
        || admitted.run().lease_operation() != AdminOperationName::WsfRefresh
    {
        return WsfAdmittedScheduledAsyncShortStart::Mismatch(admitted);
    }
    let (mut run, metadata) = admitted.into_parts();
    // validate the original owner once before the caller constructs its provider future
    if let Err(source) = run.start_new_effect(scheduler, || ()) {
        run.stop_heartbeat();
        return WsfAdmittedScheduledAsyncShortStart::Rejected(WsfAdmittedShortBody {
            metadata,
            outcome: WsfAdmittedShortBodyOutcome::Failed(
                WsfAdmittedShortBodyError::EffectAdmission(source),
            ),
            run,
        });
    }
    let token = next_async_short_token();
    let revoked = Arc::new(AtomicBool::new(false));
    WsfAdmittedScheduledAsyncShortStart::Started {
        controller: RunningWsfAdmittedScheduledShort {
            metadata,
            run,
            revoked: Arc::clone(&revoked),
            token,
        },
        permit: WsfAdmittedScheduledAsyncShortPermit { revoked, token },
    }
}

/// Admit one manual asynchronous body while leaving its controller outside the future.
pub fn start_admitted_wsf_manual_short_async(
    mut run: AdminOperationRun,
    scheduler: &SchedulerOwnership,
) -> WsfAdmittedManualAsyncShortStart {
    // logical and physical identity must both match before provider admission
    if run.requested_operation() != AdminOperationName::WsfShortRefresh
        || run.lease_operation() != AdminOperationName::WsfRefresh
    {
        return WsfAdmittedManualAsyncShortStart::Mismatch(run);
    }
    // validate the original owner once before the caller constructs its provider future
    if let Err(source) = run.start_new_effect(scheduler, || ()) {
        run.stop_heartbeat();
        return WsfAdmittedManualAsyncShortStart::Rejected(WsfAdmittedManualShortBody {
            lease_outcome: LeaseOutcome::Failed,
            outcome: WsfAdmittedShortBodyOutcome::Failed(
                WsfAdmittedShortBodyError::EffectAdmission(source),
            ),
            run,
        });
    }
    let token = next_async_short_token();
    let revoked = Arc::new(AtomicBool::new(false));
    WsfAdmittedManualAsyncShortStart::Started {
        controller: RunningWsfAdmittedManualShort {
            run,
            revoked: Arc::clone(&revoked),
            token,
        },
        permit: WsfAdmittedManualAsyncShortPermit { revoked, token },
    }
}

/// execute the scheduler-only notifying body through its admitted controller.
pub(super) fn run_admitted_wsf_scheduler_short_with<E>(
    admitted: CurrentSchedulerAdmittedOwnerOperation,
    scheduler: &SchedulerOwnership,
    run_body: impl FnOnce() -> Result<Option<WsfShortRefreshReport>, WsfAdmittedShortBodyError<E>>,
) -> WsfAdmittedShortBodyStart<E> {
    // only the active scheduler logical key may admit this notifying effect
    if admitted.run().requested_operation() != AdminOperationName::WsfShortNotifyingRefresh
        || admitted.run().lease_operation() != AdminOperationName::WsfRefresh
    {
        return WsfAdmittedShortBodyStart::Mismatch(admitted);
    }
    let (run, metadata) = admitted.into_parts();
    let (run, outcome) = execute_admitted_wsf_short_body(run, scheduler, run_body);

    WsfAdmittedShortBodyStart::Executed(WsfAdmittedShortBody {
        metadata,
        outcome,
        run,
    })
}

/// execute a manual non-notifying body through its original committed controller.
pub(super) fn run_admitted_wsf_manual_short_with<E>(
    run: AdminOperationRun,
    scheduler: &SchedulerOwnership,
    run_body: impl FnOnce() -> Result<Option<WsfShortRefreshReport>, WsfAdmittedShortBodyError<E>>,
) -> WsfAdmittedManualShortBodyStart<E> {
    // logical and physical identity must both match before provider admission
    if run.requested_operation() != AdminOperationName::WsfShortRefresh
        || run.lease_operation() != AdminOperationName::WsfRefresh
    {
        return WsfAdmittedManualShortBodyStart::Mismatch(run);
    }
    let (run, outcome) = execute_admitted_wsf_short_body(run, scheduler, run_body);
    let lease_outcome = outcome.lease_outcome();
    WsfAdmittedManualShortBodyStart::Executed(WsfAdmittedManualShortBody {
        lease_outcome,
        outcome,
        run,
    })
}

/// run the existing local helper without changing cadence or effect ordering.
fn run_short_body<E: WsfShortRefreshEffects>(
    state: &mut WsfShortRefreshState,
    effects: &mut E,
    scheduler: &SchedulerOwnership,
    invocation: WsfShortRefreshInvocation,
) -> Result<Option<WsfShortRefreshReport>, WsfAdmittedShortBodyError<E::Error>> {
    let start = WSF_SHORT_REFRESH.start(scheduler, state, invocation);
    // preserve failure before the local guard separately from failure while it runs
    let start = start.map_err(WsfAdmittedShortBodyError::ShortAdmission)?;
    // overlap is the source helper's successful no-op
    let WsfShortRefreshStart::Started(running) = start else {
        return Ok(None);
    };
    running
        .run(scheduler, state, effects)
        .map(Some)
        .map_err(WsfAdmittedShortBodyError::ShortRun)
}

/// Execute one matched invocation without acquiring or replacing its controller.
fn execute_admitted_wsf_short_body<E>(
    mut run: AdminOperationRun,
    scheduler: &SchedulerOwnership,
    run_body: impl FnOnce() -> Result<Option<WsfShortRefreshReport>, WsfAdmittedShortBodyError<E>>,
) -> (AdminOperationRun, WsfAdmittedShortBodyOutcome<E>) {
    // gate the complete local body before any provider method can be reached
    let outcome = match run.start_new_effect(scheduler, run_body) {
        Ok(Ok(Some(report))) => WsfAdmittedShortBodyOutcome::Completed(report),
        Ok(Ok(None)) => WsfAdmittedShortBodyOutcome::Overlapping,
        Ok(Err(error)) => WsfAdmittedShortBodyOutcome::Failed(error),
        Err(error) => {
            WsfAdmittedShortBodyOutcome::Failed(WsfAdmittedShortBodyError::EffectAdmission(error))
        }
    };
    // mirror the source finally boundary while retaining any issued renewal for joining
    run.stop_heartbeat();
    (run, outcome)
}

/// Convert the externally awaited short result without changing its failure category.
fn short_body_outcome<E>(
    result: Result<Option<WsfShortRefreshReport>, WsfAdmittedShortBodyError<E>>,
) -> WsfAdmittedShortBodyOutcome<E> {
    // overlap remains a successful source no-op
    match result {
        Ok(Some(report)) => WsfAdmittedShortBodyOutcome::Completed(report),
        Ok(None) => WsfAdmittedShortBodyOutcome::Overlapping,
        Err(error) => WsfAdmittedShortBodyOutcome::Failed(error),
    }
}

/// Allocate one process-local result identity without permitting reuse on overflow.
fn next_async_short_token() -> WsfAdmittedAsyncShortToken {
    WsfAdmittedAsyncShortToken(
        NEXT_WSF_ADMITTED_ASYNC_SHORT_TOKEN
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
                current.checked_add(1)
            })
            .expect("WSF admitted async short token space exhausted"),
    )
}
