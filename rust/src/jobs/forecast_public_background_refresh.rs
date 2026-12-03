//! Own one detached public forecast per schedule key, independent of request waiters.

use std::{collections::HashMap, sync::Arc};

use crate::jobs::{
    forecast_estimate_async_custody::{ForecastEstimateAsyncState, ForecastEstimateAsyncTerminal},
    forecast_exact_async_custody::ExactForecastAsyncObservation,
    forecast_postgres_exact_admission::{
        ExactPostgresForecastAdmission, ExactPostgresForecastDetail, ExactPostgresForecastExit,
        ExactPostgresForecastExitReceipt, ExactPostgresForecastIdentityError,
        ExactPostgresForecastOwner, ExactPostgresForecastRejected, ExactPostgresForecastResult,
        ExactPostgresForecastWork, admit_exact_public_postgres_forecast,
        finish_exact_postgres_forecast, finish_exact_postgres_forecast_exit,
        quarantine_exact_postgres_forecast,
    },
    forecast_public_request::PublicForecastLiveSchedule,
    forecast_public_wait::{PublicForecastNotifier, PublicForecastSignal},
    forecast_worker_input::{ForecastWorkerPrivateCrossingPort, ForecastWorkerRouteIdMismatch},
};

/// Carry the active key and its opaque generation for the supervisor, not the request waiter.
pub struct PublicForecastJob {
    key: String,
    identity: Arc<()>,
}

impl PublicForecastJob {
    /// Name the source schedule key for transport routing and diagnostics.
    pub fn key(&self) -> &str {
        &self.key
    }
}

/// Submit detached compute with the matching supervisor authorities.
#[must_use = "the started public refresh must retain its supervisor custody"]
pub struct PublicForecastWorkerStart {
    pub job: PublicForecastJob,
    pub work: ExactPostgresForecastWork,
    pub exit_receipt: ExactPostgresForecastExitReceipt,
}

/// Separate sharing a current refresh from launching one new worker.
#[must_use = "handle the public forecast claim without dropping a newly admitted worker"]
pub(super) enum PublicForecastClaim {
    Started {
        worker: PublicForecastWorkerStart,
        signal: PublicForecastSignal,
    },
    Joined(PublicForecastSignal),
    RejectedInput(ForecastWorkerRouteIdMismatch),
    AdmissionFault,
}

struct Entry {
    identity: Arc<()>,
    signal: PublicForecastSignal,
    notifier: PublicForecastNotifier,
    state: ForecastEstimateAsyncState,
    owner: Option<ExactPostgresForecastOwner>,
    exact_fault: Option<ExactForecastAsyncObservation>,
}

/// Keep source public refreshes keyed without the scheduled WSF cadence.
#[derive(Default)]
pub struct PublicForecastBackgroundRefreshes {
    pending: HashMap<String, Entry>,
}

/// Distinguish a stale or wrong supervisor from a wrong worker receipt.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PublicForecastRejection {
    NoActiveKey,
    WrongJob,
    OwnerFault,
    Exact(ExactPostgresForecastIdentityError),
}

/// Retain the incoming observation while the registry retains its own original owner.
#[must_use = "a rejected completion may still belong to another active public worker"]
pub struct RejectedPublicForecastCompletion<T> {
    pub reason: PublicForecastRejection,
    pub completion: T,
}

/// Report whether a terminal was published or an impossible exact invariant failed closed.
pub enum PublicForecastSettlement<T> {
    Finished {
        terminal: ForecastEstimateAsyncTerminal,
        detail: T,
    },
    OwnerFault(T),
}

/// Return a terminal report or preserve the rejected worker observation.
pub type PublicSettlement<T, C> =
    Result<PublicForecastSettlement<T>, Box<RejectedPublicForecastCompletion<C>>>;

/// Hold the post-release notification until the supervisor releases its registry borrow.
#[must_use = "notify observers after releasing the registry borrow"]
pub(crate) struct DeferredPublicForecastSettlement<T> {
    settlement: PublicForecastSettlement<T>,
    notifier: Option<PublicForecastNotifier>,
}

impl<T> DeferredPublicForecastSettlement<T> {
    /// Publish a terminal result only after owner reentry is safe.
    pub(crate) fn notify(self) -> PublicForecastSettlement<T> {
        // a typed owner fault is not terminal and must not wake observers as finished
        if let Some(notifier) = self.notifier {
            notifier.mark_finished();
        }
        self.settlement
    }
}

type DeferredPublicSettlement<T, C> =
    Result<DeferredPublicForecastSettlement<T>, Box<RejectedPublicForecastCompletion<C>>>;
type ExactSettlement<T, C> =
    Result<(ExactForecastAsyncObservation, T), Box<ExactPostgresForecastRejected<C>>>;

impl PublicForecastBackgroundRefreshes {
    /// Join an active key or capture the exact original object for one unthrottled dispatch.
    pub(super) fn claim(
        &mut self,
        original: &impl PublicForecastLiveSchedule,
        private: &mut impl ForecastWorkerPrivateCrossingPort,
    ) -> PublicForecastClaim {
        // same-key callers share the current signal without recapturing any private input
        if let Some(signal) = original
            .with_forecast_key(|key| self.pending.get(key).map(|entry| entry.signal.clone()))
        {
            return PublicForecastClaim::Joined(signal);
        }
        let key = original.with_forecast_key(str::to_owned);
        let mut state = ForecastEstimateAsyncState::new();
        let (work, owner, exit_receipt) =
            match admit_exact_public_postgres_forecast(&mut state, original, private) {
                ExactPostgresForecastAdmission::Held {
                    work,
                    owner,
                    exit_receipt,
                } => (work, owner, exit_receipt),
                ExactPostgresForecastAdmission::RejectedInput(error) => {
                    return PublicForecastClaim::RejectedInput(error);
                }
                // a new per-key state with one schedule cannot have an existing admission
                _ => return PublicForecastClaim::AdmissionFault,
            };
        let identity = Arc::new(());
        let (signal, notifier) = PublicForecastSignal::channel();
        self.pending.insert(
            key.clone(),
            Entry {
                identity: Arc::clone(&identity),
                signal: signal.clone(),
                notifier,
                state,
                owner: Some(owner),
                exact_fault: None,
            },
        );
        PublicForecastClaim::Started {
            worker: PublicForecastWorkerStart {
                job: PublicForecastJob { key, identity },
                work,
                exit_receipt,
            },
            signal,
        }
    }

    /// Keep the still-active key and all observers on an unknown supervisor observation.
    pub fn quarantine(
        &mut self,
        job: &PublicForecastJob,
        reason: String,
    ) -> Result<(), PublicForecastRejection> {
        let entry = self.current(job)?;
        let owner = entry
            .owner
            .take()
            .ok_or(PublicForecastRejection::OwnerFault)?;
        match quarantine_exact_postgres_forecast(&entry.state, owner, reason) {
            Ok(owner) => {
                entry.owner = Some(owner);
                Ok(())
            }
            Err(owner) => {
                entry.owner = Some(owner);
                Err(PublicForecastRejection::Exact(
                    ExactPostgresForecastIdentityError::ForeignState,
                ))
            }
        }
    }

    /// Reconcile the real worker output before notifying callers that joined this key.
    pub fn finish<E>(
        &mut self,
        job: &PublicForecastJob,
        completion: ExactPostgresForecastResult<E>,
    ) -> PublicSettlement<ExactPostgresForecastDetail<E>, ExactPostgresForecastResult<E>> {
        self.retire(job, completion)
            .map(DeferredPublicForecastSettlement::notify)
    }

    /// Reconcile and release matching work without waking under the surrounding borrow.
    pub(crate) fn retire<E>(
        &mut self,
        job: &PublicForecastJob,
        completion: ExactPostgresForecastResult<E>,
    ) -> DeferredPublicSettlement<ExactPostgresForecastDetail<E>, ExactPostgresForecastResult<E>>
    {
        self.settle(job, completion, |state, owner, completion| {
            finish_exact_postgres_forecast(state, owner, completion)
                .map(|report| (report.observation, report.detail))
        })
    }

    /// Apply a caller-observed terminal exit with no response, never an HTTP timeout.
    pub fn finish_exit(
        &mut self,
        job: &PublicForecastJob,
        completion: ExactPostgresForecastExit,
    ) -> PublicSettlement<(), ExactPostgresForecastExit> {
        self.retire_exit(job, completion)
            .map(DeferredPublicForecastSettlement::notify)
    }

    /// Reconcile and release one terminal exit before waking any waiter.
    pub(crate) fn retire_exit(
        &mut self,
        job: &PublicForecastJob,
        completion: ExactPostgresForecastExit,
    ) -> DeferredPublicSettlement<(), ExactPostgresForecastExit> {
        self.settle(job, completion, |state, owner, completion| {
            finish_exact_postgres_forecast_exit(state, owner, completion)
                .map(|observation| (observation, ()))
                .map_err(Box::new)
        })
    }

    /// Expose exact invariant evidence without granting a terminal or release action.
    pub fn owner_fault(&self, job: &PublicForecastJob) -> Option<&ExactForecastAsyncObservation> {
        self.pending.get(&job.key).and_then(|entry| {
            Arc::ptr_eq(&entry.identity, &job.identity)
                .then_some(entry.exact_fault.as_ref())
                .flatten()
        })
    }

    /// Validate the generation even when a later dispatch uses the same schedule key.
    fn current(&mut self, job: &PublicForecastJob) -> Result<&mut Entry, PublicForecastRejection> {
        let entry = self
            .pending
            .get_mut(&job.key)
            .ok_or(PublicForecastRejection::NoActiveKey)?;
        // an old exit or callback cannot touch a newer same-key worker
        if !Arc::ptr_eq(&entry.identity, &job.identity) {
            return Err(PublicForecastRejection::WrongJob);
        }
        Ok(entry)
    }

    /// Delete only a proven terminal key, before notifying its original observers.
    fn settle<T, C>(
        &mut self,
        job: &PublicForecastJob,
        completion: C,
        apply: impl FnOnce(
            &mut ForecastEstimateAsyncState,
            ExactPostgresForecastOwner,
            C,
        ) -> ExactSettlement<T, C>,
    ) -> DeferredPublicSettlement<T, C> {
        let entry = match self.current(job) {
            Ok(entry) => entry,
            Err(reason) => {
                return Err(Box::new(RejectedPublicForecastCompletion {
                    reason,
                    completion,
                }));
            }
        };
        // a fail-closed owner fault retains the key and cannot manufacture a completion
        let Some(owner) = entry.owner.take() else {
            return Err(Box::new(RejectedPublicForecastCompletion {
                reason: PublicForecastRejection::OwnerFault,
                completion,
            }));
        };
        match apply(&mut entry.state, owner, completion) {
            Err(rejected) => {
                entry.owner = Some(rejected.owner);
                Err(Box::new(RejectedPublicForecastCompletion {
                    reason: PublicForecastRejection::Exact(rejected.reason),
                    completion: rejected.completion,
                }))
            }
            Ok((ExactForecastAsyncObservation::Terminal(terminal), detail)) => {
                // synchronous settlement cannot remove the already validated key
                let finished = self
                    .pending
                    .remove(&job.key)
                    .expect("current forecast entry remains present until terminal release");
                Ok(DeferredPublicForecastSettlement {
                    settlement: PublicForecastSettlement::Finished { terminal, detail },
                    notifier: Some(finished.notifier),
                })
            }
            Ok((fault, detail)) => {
                // retain the original evidence and listener rather than opening a duplicate worker
                entry.exact_fault = Some(fault);
                Ok(DeferredPublicForecastSettlement {
                    settlement: PublicForecastSettlement::OwnerFault(detail),
                    notifier: None,
                })
            }
        }
    }
}
