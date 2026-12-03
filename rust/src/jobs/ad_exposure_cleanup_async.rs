//! advance one sealed direct ad-exposure cleanup statement at a time

use std::sync::atomic::{AtomicU64, Ordering};

use super::{
    ad_exposure_cleanup::{
        AD_EXPOSURE_CLEANUP_BATCH_SIZE, AD_EXPOSURE_CLEANUP_MAX_BATCHES, AdExposureCleanupResult,
    },
    current_scheduler_direct_jobs::{CurrentSchedulerDirectJob, CurrentSchedulerDirectOrigin},
    current_scheduler_job_sink::{
        CurrentSchedulerDirectWork, CurrentSchedulerJobMetadata, CurrentSchedulerJobSource,
    },
    current_scheduler_registrations::{
        DirectSchedulerTask, RegistrationTiming, SchedulerMinute, SchedulerTask,
    },
    ownership::{AdmissionError, SchedulerOwnership},
    schedule::TimeZone,
};
use crate::persistence::ad_exposure_cleanup_sql::{
    AdExposureCleanupStatement, DELETE_EXPIRED_AD_EXPOSURES,
};

static NEXT_AD_EXPOSURE_CLEANUP_STATEMENT: AtomicU64 = AtomicU64::new(1);

/// preserve unsupported direct custody unchanged
#[must_use = "rejected direct work retains its sealed owner ticket"]
pub enum AdExposureCleanupAsyncSelection {
    Accepted(AdExposureCleanupAsync),
    Rejected(CurrentSchedulerDirectWork),
}

/// select only the real tracked hourly cleanup occurrence
pub fn select_ad_exposure_cleanup_async(
    work: CurrentSchedulerDirectWork,
) -> AdExposureCleanupAsyncSelection {
    // task, lifetime and exact source registration must agree before custody transfers
    if work.job() != CurrentSchedulerDirectJob::AdExposureCleanup
        || work.job().origin() != CurrentSchedulerDirectOrigin::TrackedRecurringCallback
        || !matches_ad_exposure_cleanup_source(work.metadata())
    {
        return AdExposureCleanupAsyncSelection::Rejected(work);
    }
    AdExposureCleanupAsyncSelection::Accepted(AdExposureCleanupAsync {
        state: AdExposureCleanupAsyncState::Ready {
            deleted: 0,
            next_batch: 0,
        },
        work,
    })
}

/// identify one process-unique held statement result
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct AdExposureCleanupStatementToken(u64);

/// expose statement and bind data only during the validated submit callback
pub struct AdExposureCleanupStatementView<'a> {
    batch_index: u8,
    limit: &'a u32,
    statement: &'a AdExposureCleanupStatement,
}

impl AdExposureCleanupStatementView<'_> {
    /// return the zero-based source batch index
    pub const fn batch_index(&self) -> u8 {
        self.batch_index
    }

    /// return the exact fixed row limit bind
    pub const fn limit(&self) -> u32 {
        *self.limit
    }

    /// return the accepted immutable SQL and bind contract
    pub const fn statement(&self) -> &AdExposureCleanupStatement {
        self.statement
    }
}

/// retain only callback identity after the validated submit returns
#[must_use = "every submitted cleanup statement must yield one observed receipt"]
pub struct AdExposureCleanupSubmittedStatement {
    batch_index: u8,
    token: AdExposureCleanupStatementToken,
}

impl AdExposureCleanupSubmittedStatement {
    /// consume the opaque handle into its one observation receipt
    pub fn complete<E>(self, outcome: Result<u64, E>) -> AdExposureCleanupStatementReceipt<E> {
        AdExposureCleanupStatementReceipt {
            batch_index: self.batch_index,
            outcome,
            token: self.token,
        }
    }
}

/// retain one external statement result with its opaque identity
#[must_use = "every cleanup statement receipt must be observed exactly once"]
pub struct AdExposureCleanupStatementReceipt<E> {
    batch_index: u8,
    outcome: Result<u64, E>,
    token: AdExposureCleanupStatementToken,
}

/// report ready, held, or terminal actor custody
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdExposureCleanupAsyncPhase {
    Ready,
    AwaitingStatement,
    Terminal,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum AdExposureCleanupAsyncState {
    Ready {
        deleted: u64,
        next_batch: u8,
    },
    AwaitingStatement {
        batch_index: u8,
        deleted: u64,
        token: AdExposureCleanupStatementToken,
    },
    Terminal(AdExposureCleanupAsyncTerminal),
}

/// preserve the exact certain result or conservative failure reason
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdExposureCleanupAsyncTerminal {
    Completed(AdExposureCleanupResult),
    Failed(AdExposureCleanupAsyncFailure),
}

/// classify every fail-closed boundary without retaining adapter details
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdExposureCleanupAsyncFailure {
    Ownership(AdmissionError),
    StatementIdentityExhausted,
    StatementOutcomeUnknown {
        batch_index: u8,
        deleted_before_failure: u64,
    },
    SubmissionOutcomeUnknown {
        batch_index: u8,
        deleted_before_failure: u64,
    },
    CountOutOfRange {
        batch_index: u8,
        deleted_before_failure: u64,
        observed: u64,
    },
    CountOverflow {
        batch_index: u8,
        deleted_before_failure: u64,
        observed: u64,
    },
}

/// retain sealed owner custody across sequential statement joins
#[must_use = "the async cleanup must retain held or terminal custody"]
pub struct AdExposureCleanupAsync {
    state: AdExposureCleanupAsyncState,
    work: CurrentSchedulerDirectWork,
}

impl AdExposureCleanupAsync {
    /// return immutable source telemetry
    pub const fn metadata(&self) -> CurrentSchedulerJobMetadata {
        self.work.metadata()
    }

    /// report actor state without exposing held statement identity
    pub const fn phase(&self) -> AdExposureCleanupAsyncPhase {
        match self.state {
            AdExposureCleanupAsyncState::Ready { .. } => AdExposureCleanupAsyncPhase::Ready,
            AdExposureCleanupAsyncState::AwaitingStatement { .. } => {
                AdExposureCleanupAsyncPhase::AwaitingStatement
            }
            AdExposureCleanupAsyncState::Terminal(_) => AdExposureCleanupAsyncPhase::Terminal,
        }
    }

    /// return a terminal decision only after statement custody closes
    pub const fn terminal(&self) -> Option<AdExposureCleanupAsyncTerminal> {
        match self.state {
            AdExposureCleanupAsyncState::Terminal(terminal) => Some(terminal),
            AdExposureCleanupAsyncState::Ready { .. }
            | AdExposureCleanupAsyncState::AwaitingStatement { .. } => None,
        }
    }

    /// submit one inert statement only after fresh original-owner validation
    ///
    /// the callback must synchronously hand the borrowed view to its executor; `Ok` confirms that
    /// handoff, while `Err` is a terminal ambiguous driver outcome and is never retried.
    pub fn submit_next<E>(
        &mut self,
        ownership: &SchedulerOwnership,
        submit: impl FnOnce(AdExposureCleanupStatementView<'_>) -> Result<(), E>,
    ) -> AdExposureCleanupAsyncSubmit<E> {
        let AdExposureCleanupAsyncState::Ready {
            deleted,
            next_batch,
        } = self.state
        else {
            return AdExposureCleanupAsyncSubmit::NotReady(self.phase());
        };
        // every sequential statement is gated by the original sealed owner ticket
        if let Err(source) = self.work.validate_original_owner(ownership) {
            self.fail(AdExposureCleanupAsyncFailure::Ownership(source));
            return AdExposureCleanupAsyncSubmit::AuthorityLost(source);
        }
        let Some(token) = next_statement_token() else {
            self.fail(AdExposureCleanupAsyncFailure::StatementIdentityExhausted);
            return AdExposureCleanupAsyncSubmit::StatementIdentityExhausted;
        };
        self.state = AdExposureCleanupAsyncState::AwaitingStatement {
            batch_index: next_batch,
            deleted,
            token,
        };
        // held state precedes the callback so panic or uncertain return cannot replay submission
        let limit = AD_EXPOSURE_CLEANUP_BATCH_SIZE;
        let statement = DELETE_EXPIRED_AD_EXPOSURES;
        let submitted = submit(AdExposureCleanupStatementView {
            batch_index: next_batch,
            limit: &limit,
            statement: &statement,
        });
        match submitted {
            Ok(()) => {
                AdExposureCleanupAsyncSubmit::Submitted(AdExposureCleanupSubmittedStatement {
                    batch_index: next_batch,
                    token,
                })
            }
            Err(source) => {
                self.fail(AdExposureCleanupAsyncFailure::SubmissionOutcomeUnknown {
                    batch_index: next_batch,
                    deleted_before_failure: deleted,
                });
                AdExposureCleanupAsyncSubmit::DriverFailed {
                    batch_index: next_batch,
                    deleted_before_failure: deleted,
                    source,
                }
            }
        }
    }

    /// observe one exact statement before admitting any successor
    pub fn observe_statement<E>(
        &mut self,
        ownership: &SchedulerOwnership,
        receipt: AdExposureCleanupStatementReceipt<E>,
    ) -> AdExposureCleanupAsyncObservation<E> {
        let AdExposureCleanupAsyncState::AwaitingStatement {
            batch_index,
            deleted,
            token,
        } = self.state
        else {
            return AdExposureCleanupAsyncObservation::Rejected(receipt);
        };
        // foreign or replayed receipts cannot clear the held join
        if receipt.token != token || receipt.batch_index != batch_index {
            return AdExposureCleanupAsyncObservation::Rejected(receipt);
        }
        // owner loss turns the arrived result into observation-only evidence
        if let Err(source) = self.work.validate_original_owner(ownership) {
            self.fail(AdExposureCleanupAsyncFailure::Ownership(source));
            return AdExposureCleanupAsyncObservation::AuthorityLost {
                outcome: receipt.outcome,
                source,
            };
        }
        let deleted_in_batch = match receipt.outcome {
            Ok(deleted_in_batch) => deleted_in_batch,
            Err(source) => {
                let failure = AdExposureCleanupAsyncFailure::StatementOutcomeUnknown {
                    batch_index,
                    deleted_before_failure: deleted,
                };
                self.fail(failure);
                return AdExposureCleanupAsyncObservation::StatementFailed {
                    batch_index,
                    deleted_before_failure: deleted,
                    source,
                };
            }
        };
        let deleted_total = match checked_deleted_total(deleted, deleted_in_batch) {
            Ok(total) => total,
            Err(AdExposureCleanupCountError::OutOfRange) => {
                let failure = AdExposureCleanupAsyncFailure::CountOutOfRange {
                    batch_index,
                    deleted_before_failure: deleted,
                    observed: deleted_in_batch,
                };
                self.fail(failure);
                return AdExposureCleanupAsyncObservation::InvalidCount(failure);
            }
            Err(AdExposureCleanupCountError::Overflow) => {
                let failure = AdExposureCleanupAsyncFailure::CountOverflow {
                    batch_index,
                    deleted_before_failure: deleted,
                    observed: deleted_in_batch,
                };
                self.fail(failure);
                return AdExposureCleanupAsyncObservation::InvalidCount(failure);
            }
        };
        let batches = batch_index + 1;
        // the first partial statement reaches the current expiry edge
        if deleted_in_batch < u64::from(AD_EXPOSURE_CLEANUP_BATCH_SIZE) {
            let result = AdExposureCleanupResult {
                batches,
                deleted: deleted_total,
                exhausted_batch_budget: false,
            };
            self.state = AdExposureCleanupAsyncState::Terminal(
                AdExposureCleanupAsyncTerminal::Completed(result),
            );
            return AdExposureCleanupAsyncObservation::Completed(result);
        }
        // exactly twenty full statements exhaust the current hourly budget
        if batches == AD_EXPOSURE_CLEANUP_MAX_BATCHES {
            let result = AdExposureCleanupResult {
                batches,
                deleted: deleted_total,
                exhausted_batch_budget: true,
            };
            self.state = AdExposureCleanupAsyncState::Terminal(
                AdExposureCleanupAsyncTerminal::Completed(result),
            );
            return AdExposureCleanupAsyncObservation::Completed(result);
        }
        self.state = AdExposureCleanupAsyncState::Ready {
            deleted: deleted_total,
            next_batch: batches,
        };
        AdExposureCleanupAsyncObservation::BatchCompleted {
            batch_index,
            deleted_in_batch,
            deleted_total,
        }
    }

    /// publish one conservative terminal failure
    fn fail(&mut self, failure: AdExposureCleanupAsyncFailure) {
        self.state =
            AdExposureCleanupAsyncState::Terminal(AdExposureCleanupAsyncTerminal::Failed(failure));
    }
}

/// return a held command or one fail-closed submission disposition
#[must_use = "a submitted cleanup command must remain held until observation"]
pub enum AdExposureCleanupAsyncSubmit<E> {
    Submitted(AdExposureCleanupSubmittedStatement),
    DriverFailed {
        batch_index: u8,
        deleted_before_failure: u64,
        source: E,
    },
    AuthorityLost(AdmissionError),
    StatementIdentityExhausted,
    NotReady(AdExposureCleanupAsyncPhase),
}

/// preserve adapter results and rejected receipts without replay
#[must_use = "cleanup observations determine whether another statement is safe"]
pub enum AdExposureCleanupAsyncObservation<E> {
    BatchCompleted {
        batch_index: u8,
        deleted_in_batch: u64,
        deleted_total: u64,
    },
    Completed(AdExposureCleanupResult),
    StatementFailed {
        batch_index: u8,
        deleted_before_failure: u64,
        source: E,
    },
    InvalidCount(AdExposureCleanupAsyncFailure),
    AuthorityLost {
        outcome: Result<u64, E>,
        source: AdmissionError,
    },
    Rejected(AdExposureCleanupStatementReceipt<E>),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum AdExposureCleanupCountError {
    OutOfRange,
    Overflow,
}

/// validate one count before it can influence ordering or aggregate progress
pub(crate) fn checked_deleted_total(
    deleted: u64,
    observed: u64,
) -> Result<u64, AdExposureCleanupCountError> {
    // a statement cannot delete more rows than its exact limit
    if observed > u64::from(AD_EXPOSURE_CLEANUP_BATCH_SIZE) {
        return Err(AdExposureCleanupCountError::OutOfRange);
    }
    deleted
        .checked_add(observed)
        .ok_or(AdExposureCleanupCountError::Overflow)
}

/// allocate a process-unique statement join without wrapping into stale identity
fn next_statement_token() -> Option<AdExposureCleanupStatementToken> {
    NEXT_AD_EXPOSURE_CLEANUP_STATEMENT
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |generation| {
            generation.checked_add(1)
        })
        .ok()
        .map(AdExposureCleanupStatementToken)
}

/// match only the current tracked hourly server-local source
fn matches_ad_exposure_cleanup_source(metadata: CurrentSchedulerJobMetadata) -> bool {
    let registration = metadata.registration();
    // adjacent direct tasks cannot borrow this actor
    if registration.name != "expired ad exposure cleanup"
        || registration.task != SchedulerTask::Direct(DirectSchedulerTask::AdExposureCleanup)
    {
        return false;
    }
    matches!(
        (registration.timing, metadata.source()),
        (
            RegistrationTiming::Scheduled(calendar),
            CurrentSchedulerJobSource::Recurring { .. }
        ) if calendar.hour.is_none()
            && calendar.minute == SchedulerMinute::Exact(45)
            && calendar.second == 0
            && calendar.time_zone == TimeZone::ServerLocal
    )
}
