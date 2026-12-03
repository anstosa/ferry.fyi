//! Bind the exact detached forecast worker to the existing WSF short-refresh guard.

use super::{
    forecast_estimate_async_custody::{ForecastEstimateAsyncState, ForecastEstimateAsyncTerminal},
    forecast_estimate_refresh::ForecastEstimateSkipReason,
    forecast_exact_async_custody::ExactForecastAsyncObservation,
    forecast_postgres_exact_admission::{
        ExactPostgresForecastAdmission, ExactPostgresForecastDetail, ExactPostgresForecastExit,
        ExactPostgresForecastExitReceipt, ExactPostgresForecastIdentityError,
        ExactPostgresForecastOwner, ExactPostgresForecastRejected, ExactPostgresForecastResult,
        ExactPostgresForecastWork, admit_prechecked_exact_postgres_forecast,
        finish_exact_postgres_forecast, finish_exact_postgres_forecast_exit,
        quarantine_exact_postgres_forecast,
    },
    forecast_worker_input::{ForecastWorkerPrivateCrossingPort, ForecastWorkerRouteIdMismatch},
    ownership::{AdmissionError, SchedulerOwnership},
    wsf_public_schedule_cache::WsfPublicScheduleHandle,
    wsf_short_refresh::{
        WSF_SHORT_REFRESH, WsfBackgroundRefresh, WsfBackgroundStart, WsfBackgroundToken,
        WsfShortRefreshAsyncEffects, WsfShortRefreshInvocation, WsfShortRefreshProviderEffects,
        WsfShortRefreshReport, WsfShortRefreshRunError, WsfShortRefreshStart, WsfShortRefreshState,
    },
};

/// Identify one dispatch in its original process-local short-refresh owner.
pub struct WsfScheduledForecastJob {
    token: WsfBackgroundToken,
}

/// Transfer only detached work and the exact listener authorities.
#[must_use = "the estimate supervisor must retain its job and terminal exit receipt"]
pub struct WsfScheduledForecastStart {
    pub job: WsfScheduledForecastJob,
    pub work: ExactPostgresForecastWork,
    pub exit_receipt: ExactPostgresForecastExitReceipt,
}

/// Report input rejection or an inconsistent outer-to-exact admission without launching work.
#[derive(Debug, Eq, PartialEq)]
pub enum WsfScheduledForecastAdmissionFault {
    OwnerOccupied,
    EmptyAfterAdmission,
    ExactSkip(ForecastEstimateSkipReason),
    RejectedInput(ForecastWorkerRouteIdMismatch),
}

/// Keep the same provider work and reserve launch for an exact, already admitted batch.
pub trait WsfScheduledForecastEffects:
    WsfShortRefreshProviderEffects<Schedules = Vec<WsfPublicScheduleHandle>>
    + ForecastWorkerPrivateCrossingPort
{
    /// Transfer custody to the listener, which must report a terminal result or retain unknown.
    fn launch_estimates(&mut self, start: WsfScheduledForecastStart);

    /// Report the actual typed estimate admission failure on the best-effort path.
    fn reject_estimates(&mut self, fault: &WsfScheduledForecastAdmissionFault);
}

/// Keep the actual asynchronous providers and detached forecast handoff in one effect owner.
pub trait WsfScheduledForecastAsyncEffects:
    WsfShortRefreshAsyncEffects<Schedules = Vec<WsfPublicScheduleHandle>>
    + ForecastWorkerPrivateCrossingPort
{
    /// Transfer custody to the listener, which must report a terminal result or retain unknown.
    fn launch_estimates(&mut self, start: WsfScheduledForecastStart);

    /// Report the actual typed estimate admission failure on the best-effort path.
    fn reject_estimates(&mut self, fault: &WsfScheduledForecastAdmissionFault);
}

/// Distinguish a listener mismatch from a worker result mismatch.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfScheduledForecastRejection {
    NoActiveJob,
    ForeignJob,
    OwnerFault,
    Exact(ExactPostgresForecastIdentityError),
}

/// Do not lose a result whose real owner may still be waiting for it.
#[must_use = "return a rejected completion to its actual listener"]
pub struct RejectedWsfScheduledForecastCompletion<C> {
    pub reason: WsfScheduledForecastRejection,
    pub completion: C,
}

/// Keep an impossible owner observation separate from a released terminal task.
pub enum WsfScheduledForecastSettlement<T> {
    Finished {
        terminal: ForecastEstimateAsyncTerminal,
        detail: T,
    },
    OwnerFault(T),
}

type Settlement<T, C> =
    Result<WsfScheduledForecastSettlement<T>, Box<RejectedWsfScheduledForecastCompletion<C>>>;
type ExactSettlement<T, C> =
    Result<(ExactForecastAsyncObservation, T), Box<ExactPostgresForecastRejected<C>>>;

struct Entry {
    token: WsfBackgroundToken,
    owner: Option<ExactPostgresForecastOwner>,
    exact_fault: Option<ExactForecastAsyncObservation>,
}

/// Keep cadence, ownership, and terminal release in one process-local owner.
pub struct WsfScheduledForecasts {
    short: WsfShortRefreshState,
    exact: ForecastEstimateAsyncState,
    active: Option<Entry>,
}

/// retain whether local admission failed before or after the short guard was reserved.
pub(super) enum WsfScheduledForecastRunError<E> {
    StartAdmission(AdmissionError),
    Run(WsfShortRefreshRunError<E>),
}

impl WsfScheduledForecasts {
    /// Initialize the one process-local short-refresh and forecast owner together.
    pub fn new() -> Self {
        Self {
            short: WsfShortRefreshState::idle(),
            exact: ForecastEstimateAsyncState::new(),
            active: None,
        }
    }

    /// Run the guarded short body; the outer operation still owns its registry lease.
    // the unguarded convenience entry is a fixture-only caller
    #[cfg(test)]
    pub(super) fn run_short<E: WsfScheduledForecastEffects>(
        &mut self,
        scheduler: &SchedulerOwnership,
        invocation: WsfShortRefreshInvocation,
        effects: &mut E,
    ) -> Result<Option<WsfShortRefreshReport>, WsfShortRefreshRunError<E::Error>> {
        self.run_short_staged(scheduler, invocation, effects)
            .map_err(|source| match source {
                WsfScheduledForecastRunError::StartAdmission(source) => {
                    WsfShortRefreshRunError::Admission(source)
                }
                WsfScheduledForecastRunError::Run(source) => source,
            })
    }

    /// preserve the short start boundary separately from a reserved guard's run failure.
    pub(super) fn run_short_staged<E: WsfScheduledForecastEffects>(
        &mut self,
        scheduler: &SchedulerOwnership,
        invocation: WsfShortRefreshInvocation,
        effects: &mut E,
    ) -> Result<Option<WsfShortRefreshReport>, WsfScheduledForecastRunError<E::Error>> {
        let start = WSF_SHORT_REFRESH
            .start(scheduler, &mut self.short, invocation)
            .map_err(WsfScheduledForecastRunError::StartAdmission)?;
        // a process-local overlap is a successful skip
        let WsfShortRefreshStart::Started(running) = start else {
            return Ok(None);
        };
        let (exact, active) = (&mut self.exact, &mut self.active);
        running
            .run_with_estimates(
                scheduler,
                &mut self.short,
                effects,
                // WSF has already applied the only cadence clock and reserved this token
                |effects, schedules, token| {
                    start_worker(
                        exact,
                        active,
                        &schedules,
                        token,
                        effects,
                        E::launch_estimates,
                    )
                    .inspect_err(|fault| effects.reject_estimates(fault))
                },
            )
            .map_err(WsfScheduledForecastRunError::Run)
            .map(Some)
    }

    /// Await the guarded short body for callers without an external lease-revocation source.
    // the real scheduled owner uses the guarded staged entry
    #[cfg(test)]
    pub(super) async fn run_short_staged_async<E: WsfScheduledForecastAsyncEffects>(
        &mut self,
        scheduler: &SchedulerOwnership,
        invocation: WsfShortRefreshInvocation,
        effects: &mut E,
    ) -> Result<Option<WsfShortRefreshReport>, WsfScheduledForecastRunError<E::Error>> {
        self.run_short_staged_async_guarded(scheduler, invocation, effects, || false)
            .await
    }

    /// Await the guarded short body while checking the retained lease between outer phases.
    pub(super) async fn run_short_staged_async_guarded<E: WsfScheduledForecastAsyncEffects>(
        &mut self,
        scheduler: &SchedulerOwnership,
        invocation: WsfShortRefreshInvocation,
        effects: &mut E,
        is_revoked: impl FnMut() -> bool,
    ) -> Result<Option<WsfShortRefreshReport>, WsfScheduledForecastRunError<E::Error>> {
        let start = WSF_SHORT_REFRESH
            .start(scheduler, &mut self.short, invocation)
            .map_err(WsfScheduledForecastRunError::StartAdmission)?;
        // a process-local overlap is a successful skip
        let WsfShortRefreshStart::Started(running) = start else {
            return Ok(None);
        };
        let (exact, active) = (&mut self.exact, &mut self.active);
        running
            .run_async_guarded(
                scheduler,
                &mut self.short,
                effects,
                // WSF has already applied the only cadence clock and reserved this token
                |effects, schedules, token| {
                    start_worker(
                        exact,
                        active,
                        &schedules,
                        token,
                        effects,
                        E::launch_estimates,
                    )
                    .inspect_err(|fault| effects.reject_estimates(fault))
                },
                is_revoked,
            )
            .await
            .map_err(WsfScheduledForecastRunError::Run)
            .map(Some)
    }

    /// Settle only tide and weather through their non-forecast supervisors.
    pub fn complete_environment(
        &mut self,
        kind: WsfBackgroundRefresh,
        token: WsfBackgroundToken,
    ) -> bool {
        kind != WsfBackgroundRefresh::Estimates && self.short.complete_background(kind, token)
    }

    /// Mark a dispatch unknown without releasing either guard or modifying the source cache.
    pub fn quarantine(
        &mut self,
        job: &WsfScheduledForecastJob,
        reason: String,
    ) -> Result<(), WsfScheduledForecastRejection> {
        self.validate_job(job)?;
        let entry = self
            .active
            .as_mut()
            .ok_or(WsfScheduledForecastRejection::NoActiveJob)?;
        let owner = entry
            .owner
            .take()
            .ok_or(WsfScheduledForecastRejection::OwnerFault)?;
        match quarantine_exact_postgres_forecast(&self.exact, owner, reason) {
            Ok(owner) => {
                entry.owner = Some(owner);
                Ok(())
            }
            Err(owner) => {
                entry.owner = Some(owner);
                Err(WsfScheduledForecastRejection::Exact(
                    ExactPostgresForecastIdentityError::ForeignState,
                ))
            }
        }
    }

    /// Apply an exact worker result before releasing its original WSF start token.
    pub fn finish<E>(
        &mut self,
        job: &WsfScheduledForecastJob,
        result: ExactPostgresForecastResult<E>,
    ) -> Settlement<ExactPostgresForecastDetail<E>, ExactPostgresForecastResult<E>> {
        self.settle(job, result, |state, owner, result| {
            finish_exact_postgres_forecast(state, owner, result)
                .map(|report| (report.observation, report.detail))
        })
    }

    /// Release a matching definitively exited worker without applying partial output.
    pub fn finish_exit(
        &mut self,
        job: &WsfScheduledForecastJob,
        exit: ExactPostgresForecastExit,
    ) -> Settlement<(), ExactPostgresForecastExit> {
        self.settle(job, exit, |state, owner, result| {
            finish_exact_postgres_forecast_exit(state, owner, result)
                .map(|observation| (observation, ()))
                .map_err(Box::new)
        })
    }

    /// Return exact invariant evidence without granting recovery or release authority.
    pub fn owner_fault(
        &self,
        job: &WsfScheduledForecastJob,
    ) -> Option<&ExactForecastAsyncObservation> {
        self.validate_job(job).ok()?;
        self.active.as_ref()?.exact_fault.as_ref()
    }

    /// Reject cross-owner equal sequence numbers and stale listeners before cache effects.
    fn validate_job(
        &self,
        job: &WsfScheduledForecastJob,
    ) -> Result<(), WsfScheduledForecastRejection> {
        let entry = self
            .active
            .as_ref()
            .ok_or(WsfScheduledForecastRejection::NoActiveJob)?;
        // the token carries its original state identity as well as its sequence
        if entry.token != job.token {
            return Err(WsfScheduledForecastRejection::ForeignJob);
        }
        // validate the original outer guard before invoking the exact settlement
        if !self
            .short
            .owns_background(WsfBackgroundRefresh::Estimates, job.token)
        {
            return Err(WsfScheduledForecastRejection::OwnerFault);
        }
        Ok(())
    }

    /// Authenticate both the WSF listener and the exact worker before terminal release.
    fn settle<T, C>(
        &mut self,
        job: &WsfScheduledForecastJob,
        completion: C,
        apply: impl FnOnce(
            &mut ForecastEstimateAsyncState,
            ExactPostgresForecastOwner,
            C,
        ) -> ExactSettlement<T, C>,
    ) -> Settlement<T, C> {
        // reject a different outer dispatch without touching either worker or owner
        if let Err(reason) = self.validate_job(job) {
            return Err(Box::new(RejectedWsfScheduledForecastCompletion {
                reason,
                completion,
            }));
        }
        // a recorded exact invariant fault retains the outer slot without synthesizing output
        let Some((entry, owner)) = self.active.as_mut().and_then(|entry| {
            let owner = entry.owner.take()?;
            Some((entry, owner))
        }) else {
            return Err(Box::new(RejectedWsfScheduledForecastCompletion {
                reason: WsfScheduledForecastRejection::OwnerFault,
                completion,
            }));
        };
        match apply(&mut self.exact, owner, completion) {
            Ok((ExactForecastAsyncObservation::Terminal(terminal), detail)) => {
                // no code can change the preflighted short guard during synchronous application
                let released = self
                    .short
                    .complete_background(WsfBackgroundRefresh::Estimates, job.token);
                debug_assert!(
                    released,
                    "authenticated short forecast must still own its local slot"
                );
                self.active = None;
                Ok(WsfScheduledForecastSettlement::Finished { terminal, detail })
            }
            Ok((observation, detail)) => {
                // retain all exact evidence when the preflight invariant fails
                entry.exact_fault = Some(observation);
                Ok(WsfScheduledForecastSettlement::OwnerFault(detail))
            }
            Err(rejected) => {
                entry.owner = Some(rejected.owner);
                Err(Box::new(RejectedWsfScheduledForecastCompletion {
                    reason: WsfScheduledForecastRejection::Exact(rejected.reason),
                    completion: rejected.completion,
                }))
            }
        }
    }
}

impl Default for WsfScheduledForecasts {
    /// Default to an idle owner with all cadence and overlap gates intact.
    fn default() -> Self {
        Self::new()
    }
}

/// Bind an already-admitted batch and hand off compute without waiting for it.
fn start_worker<E: ForecastWorkerPrivateCrossingPort>(
    exact: &mut ForecastEstimateAsyncState,
    active: &mut Option<Entry>,
    live: &[WsfPublicScheduleHandle],
    token: WsfBackgroundToken,
    effects: &mut E,
    launch: impl FnOnce(&mut E, WsfScheduledForecastStart),
) -> Result<WsfBackgroundStart, WsfScheduledForecastAdmissionFault> {
    // an existing exact owner is never replaced by an inconsistent admission
    if active.is_some() {
        return Err(WsfScheduledForecastAdmissionFault::OwnerOccupied);
    }
    let (work, owner, exit_receipt) =
        match admit_prechecked_exact_postgres_forecast(exact, live, effects) {
            ExactPostgresForecastAdmission::Held {
                work,
                owner,
                exit_receipt,
            } => (work, owner, exit_receipt),
            ExactPostgresForecastAdmission::SkippedEmpty => {
                return Err(WsfScheduledForecastAdmissionFault::EmptyAfterAdmission);
            }
            ExactPostgresForecastAdmission::Skipped(reason) => {
                return Err(WsfScheduledForecastAdmissionFault::ExactSkip(reason));
            }
            ExactPostgresForecastAdmission::RejectedInput(error) => {
                return Err(WsfScheduledForecastAdmissionFault::RejectedInput(error));
            }
        };
    *active = Some(Entry {
        token,
        owner: Some(owner),
        exact_fault: None,
    });
    launch(
        effects,
        WsfScheduledForecastStart {
            job: WsfScheduledForecastJob { token },
            work,
            exit_receipt,
        },
    );
    Ok(WsfBackgroundStart::Pending)
}

#[cfg(test)]
#[path = "wsf_scheduled_forecast_tests.rs"]
pub(crate) mod tests;
