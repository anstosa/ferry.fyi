//! Bind the detached source worker to the scheduler's exact completion custody.

use std::sync::Arc;

use crate::jobs::{
    forecast_candidate_telemetry::ForecastCandidateTelemetry,
    forecast_estimate_async_custody::{
        ForecastEstimateAsyncClock, ForecastEstimateAsyncState, ForecastEstimateComputeFailure,
    },
    forecast_estimate_refresh::ForecastEstimateSkipReason,
    forecast_exact_async_custody::{
        ExactForecastAsyncObservation, ExactForecastAsyncStart, ExactForecastAuthoritativeOutcome,
        ExactForecastCompletionCustody, ExactForecastCompletionReceipt,
        ExactForecastComputeOutcome, ExactForecastLiveScheduleHandle, ExactForecastLiveSource,
        ExactForecastUnknownCustody, complete_exact_forecast_async,
        quarantine_exact_forecast_dispatch, start_exact_forecast_for_sources,
        start_exact_prechecked_forecast_async, start_exact_public_forecast_async,
    },
    forecast_worker_input::{ForecastWorkerPrivateCrossingPort, ForecastWorkerRouteIdMismatch},
};

#[path = "forecast_postgres_exact_compute.rs"]
mod compute;

pub use compute::{
    ExactPostgresForecastControls, ExactPostgresForecastResult, ExactPostgresForecastWork,
    execute_exact_postgres_forecast_work,
};

/// Share a private identity without passing a live schedule or a completion receipt to compute.
type ForecastExecutionIdentity = Arc<()>;

/// Keep a pending or quarantined exact request on the owner side.
enum OwnerCustody {
    Pending {
        custody: ExactForecastCompletionCustody,
        receipt: ExactForecastCompletionReceipt,
    },
    Quarantined(ExactForecastUnknownCustody),
}

/// Retain the only owner-side completion authority while detached computation is pending.
#[must_use = "the original live forecast custody must be settled or retained"]
pub struct ExactPostgresForecastOwner {
    identity: ForecastExecutionIdentity,
    custody: OwnerCustody,
}

impl ExactPostgresForecastOwner {
    /// Expose the original quarantine reason without changing the active guard.
    pub fn unknown_reason(&self) -> Option<&str> {
        match &self.custody {
            OwnerCustody::Pending { .. } => None,
            OwnerCustody::Quarantined(unknown) => Some(unknown.reason()),
        }
    }

    /// Check the scheduler state without consuming either the receipt or a result.
    fn belongs_to(&self, state: &ForecastEstimateAsyncState) -> bool {
        match &self.custody {
            OwnerCustody::Pending { custody, receipt } => custody.owns_receipt(state, receipt),
            OwnerCustody::Quarantined(unknown) => unknown.belongs_to(state),
        }
    }

    /// Reject crossed worker results or crossed scheduler owners separately.
    fn identity_error(
        &self,
        state: &ForecastEstimateAsyncState,
        completed: &ForecastExecutionIdentity,
    ) -> Option<ExactPostgresForecastIdentityError> {
        // a result must name the exact dispatch that produced its worker input
        if !Arc::ptr_eq(&self.identity, completed) {
            return Some(ExactPostgresForecastIdentityError::ForeignResult);
        }
        // the bound owner's still-active scheduler state must also be the same
        if !self.belongs_to(state) {
            return Some(ExactPostgresForecastIdentityError::ForeignState);
        }
        None
    }

    /// Apply only authoritative terminal results through the existing exact owner.
    fn finish(
        self,
        state: &mut ForecastEstimateAsyncState,
        outcome: ExactForecastAuthoritativeOutcome,
    ) -> ExactForecastAsyncObservation {
        let (custody, completion) = match self.custody {
            OwnerCustody::Pending { custody, receipt } => {
                let observed = match outcome {
                    ExactForecastAuthoritativeOutcome::Success(snapshots) => {
                        ExactForecastComputeOutcome::Success(snapshots)
                    }
                    ExactForecastAuthoritativeOutcome::Failed(error) => {
                        ExactForecastComputeOutcome::Failed(error)
                    }
                };
                (custody, receipt.observe(observed))
            }
            OwnerCustody::Quarantined(unknown) => unknown.observe_authoritative(outcome),
        };
        complete_exact_forecast_async(state, custody, completion)
    }
}

/// Keep one dispatch-bound receipt for an independently observed terminal worker exit.
#[must_use = "retain this receipt with the corresponding external worker listener"]
pub struct ExactPostgresForecastExitReceipt(ForecastExecutionIdentity);

/// Carry a terminal exit tied to its dispatch without exposing a success constructor.
#[must_use = "an observed terminal exit settles only its original dispatch"]
pub struct ExactPostgresForecastExit {
    identity: ForecastExecutionIdentity,
    exit_code: i32,
}

impl ExactPostgresForecastExitReceipt {
    /// Bind a caller-supplied exit known by its listener to have no response.
    ///
    /// This associates the observation with the dispatch; it does not verify a runtime exit.
    /// A timeout or a missing poll must be handled as unknown instead.
    pub fn observe_terminal_exit(self, exit_code: i32) -> ExactPostgresForecastExit {
        ExactPostgresForecastExit {
            identity: self.0,
            exit_code,
        }
    }
}

/// Preserve source admission skips and return exact separate custody only on admission.
#[must_use = "handle admission before releasing any original forecast custody"]
pub enum ExactPostgresForecastAdmission {
    SkippedEmpty,
    Skipped(ForecastEstimateSkipReason),
    RejectedInput(ForecastWorkerRouteIdMismatch),
    Held {
        work: ExactPostgresForecastWork,
        owner: ExactPostgresForecastOwner,
        exit_receipt: ExactPostgresForecastExitReceipt,
    },
}

/// Reserve the existing guard before preparing any worker or raw input read.
pub fn admit_exact_postgres_forecast(
    state: &mut ForecastEstimateAsyncState,
    live: &[ExactForecastLiveScheduleHandle],
    clock: &mut impl ForecastEstimateAsyncClock,
    private: &mut impl ForecastWorkerPrivateCrossingPort,
) -> ExactPostgresForecastAdmission {
    admit_exact_postgres_forecast_for_sources(state, live, clock, private)
}

/// Bind scheduled producer-owned sources to the existing cadence and detached Postgres worker.
pub fn admit_exact_postgres_forecast_for_sources(
    state: &mut ForecastEstimateAsyncState,
    live: &[impl ExactForecastLiveSource],
    clock: &mut impl ForecastEstimateAsyncClock,
    private: &mut impl ForecastWorkerPrivateCrossingPort,
) -> ExactPostgresForecastAdmission {
    bind_exact_postgres_forecast(start_exact_forecast_for_sources(
        state, live, clock, private,
    ))
}

/// Bind a nonempty batch whose source owner already applied cadence and overlap checks.
pub(super) fn admit_prechecked_exact_postgres_forecast(
    state: &mut ForecastEstimateAsyncState,
    live: &[impl ExactForecastLiveSource],
    private: &mut impl ForecastWorkerPrivateCrossingPort,
) -> ExactPostgresForecastAdmission {
    bind_exact_postgres_forecast(start_exact_prechecked_forecast_async(state, live, private))
}

/// Admit a public single-key worker without the scheduled dispatcher cadence.
pub(super) fn admit_exact_public_postgres_forecast(
    state: &mut ForecastEstimateAsyncState,
    live: &impl ExactForecastLiveSource,
    private: &mut impl ForecastWorkerPrivateCrossingPort,
) -> ExactPostgresForecastAdmission {
    bind_exact_postgres_forecast(start_exact_public_forecast_async(state, live, private))
}

/// Bind detached work and its owner to the same opaque dispatch.
fn bind_exact_postgres_forecast(start: ExactForecastAsyncStart) -> ExactPostgresForecastAdmission {
    match start {
        ExactForecastAsyncStart::SkippedEmpty => ExactPostgresForecastAdmission::SkippedEmpty,
        ExactForecastAsyncStart::Skipped(reason) => ExactPostgresForecastAdmission::Skipped(reason),
        ExactForecastAsyncStart::RejectedInput(error) => {
            ExactPostgresForecastAdmission::RejectedInput(error)
        }
        ExactForecastAsyncStart::Held(task) => {
            let (request, custody) = task.split();
            let (worker, receipt) = request.into_parts();
            let identity = Arc::new(());
            ExactPostgresForecastAdmission::Held {
                work: ExactPostgresForecastWork {
                    identity: Arc::clone(&identity),
                    worker,
                },
                owner: ExactPostgresForecastOwner {
                    identity: Arc::clone(&identity),
                    custody: OwnerCustody::Pending { custody, receipt },
                },
                exit_receipt: ExactPostgresForecastExitReceipt(identity),
            }
        }
    }
}

/// Preserve the original owner on an unknown observation without ending the generation.
pub fn quarantine_exact_postgres_forecast(
    state: &ForecastEstimateAsyncState,
    owner: ExactPostgresForecastOwner,
    reason: String,
) -> Result<ExactPostgresForecastOwner, ExactPostgresForecastOwner> {
    let ExactPostgresForecastOwner { identity, custody } = owner;
    match custody {
        OwnerCustody::Pending { custody, receipt } => {
            match quarantine_exact_forecast_dispatch(state, custody, receipt, reason) {
                Ok(unknown) => Ok(ExactPostgresForecastOwner {
                    identity,
                    custody: OwnerCustody::Quarantined(unknown),
                }),
                Err((custody, receipt)) => Err(ExactPostgresForecastOwner {
                    identity,
                    custody: OwnerCustody::Pending { custody, receipt },
                }),
            }
        }
        OwnerCustody::Quarantined(unknown) => {
            let matches = unknown.belongs_to(state);
            let owner = ExactPostgresForecastOwner {
                identity,
                custody: OwnerCustody::Quarantined(unknown),
            };
            // repeat observations do not replace an existing quarantine
            if matches { Ok(owner) } else { Err(owner) }
        }
    }
}

/// Distinguish the worker dispatch identity from the active scheduler state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExactPostgresForecastIdentityError {
    ForeignResult,
    ForeignState,
}

/// Return both untouched tokens after a provenance rejection.
#[must_use = "a foreign observation does not consume the original owner or result"]
pub struct ExactPostgresForecastRejected<T> {
    pub reason: ExactPostgresForecastIdentityError,
    pub owner: ExactPostgresForecastOwner,
    pub completion: T,
}

/// Retain typed worker evidence outside the scheduler's original terminal status.
pub enum ExactPostgresForecastDetail<E> {
    Telemetry(ForecastCandidateTelemetry),
    WorkerError(E),
}

/// Return the exact observation and the original computation evidence.
pub struct ExactPostgresForecastReport<E> {
    pub observation: ExactForecastAsyncObservation,
    pub detail: ExactPostgresForecastDetail<E>,
}

/// Finish a detached result only on its original still-active owner.
pub fn finish_exact_postgres_forecast<E>(
    state: &mut ForecastEstimateAsyncState,
    owner: ExactPostgresForecastOwner,
    completion: ExactPostgresForecastResult<E>,
) -> Result<
    ExactPostgresForecastReport<E>,
    Box<ExactPostgresForecastRejected<ExactPostgresForecastResult<E>>>,
> {
    // reject a crossed result before moving either token
    if let Some(reason) = owner.identity_error(state, &completion.identity) {
        return Err(Box::new(ExactPostgresForecastRejected {
            reason,
            owner,
            completion,
        }));
    }
    let (outcome, detail) = match completion.result {
        Ok(output) => (
            ExactForecastAuthoritativeOutcome::Success(output.snapshots),
            ExactPostgresForecastDetail::Telemetry(output.telemetry),
        ),
        Err(error) => (
            // preserve the typed detail without putting driver values in a terminal log string
            ExactForecastAuthoritativeOutcome::Failed(ForecastEstimateComputeFailure::Worker(
                "forecast worker calculation failed".to_owned(),
            )),
            ExactPostgresForecastDetail::WorkerError(error),
        ),
    };
    Ok(ExactPostgresForecastReport {
        observation: owner.finish(state, outcome),
        detail,
    })
}

/// Close a definitively exited worker without applying a partial result.
pub fn finish_exact_postgres_forecast_exit(
    state: &mut ForecastEstimateAsyncState,
    owner: ExactPostgresForecastOwner,
    completion: ExactPostgresForecastExit,
) -> Result<ExactForecastAsyncObservation, ExactPostgresForecastRejected<ExactPostgresForecastExit>>
{
    // an exit belonging to another listener cannot release the original owner
    if let Some(reason) = owner.identity_error(state, &completion.identity) {
        return Err(ExactPostgresForecastRejected {
            reason,
            owner,
            completion,
        });
    }
    Ok(owner.finish(
        state,
        ExactForecastAuthoritativeOutcome::Failed(
            ForecastEstimateComputeFailure::MissingResponse {
                exit_code: completion.exit_code,
            },
        ),
    ))
}
