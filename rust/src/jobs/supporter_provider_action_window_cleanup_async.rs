//! hold one direct Supporter provider-action cleanup statement through observation

use std::sync::atomic::{AtomicU64, Ordering};

use super::{
    current_scheduler_direct_jobs::{CurrentSchedulerDirectJob, CurrentSchedulerDirectOrigin},
    current_scheduler_job_sink::{
        CurrentSchedulerDirectWork, CurrentSchedulerJobMetadata, CurrentSchedulerJobSource,
    },
    current_scheduler_registrations::{
        DirectSchedulerTask, RegistrationTiming, SchedulerMinute, SchedulerTask,
    },
    ownership::{AdmissionError, SchedulerOwnership},
    schedule::TimeZone,
    supporter_provider_action_window_cleanup::SupporterProviderActionWindowCleanupResult,
};
use crate::persistence::supporter_provider_action_window_cleanup_sql::{
    DELETE_EXPIRED_SUPPORTER_PROVIDER_ACTION_WINDOWS, SupporterProviderActionWindowCleanupStatement,
};

static NEXT_SUPPORTER_ACTION_WINDOW_STATEMENT: AtomicU64 = AtomicU64::new(1);

/// preserve unsupported direct custody unchanged
#[must_use = "rejected direct work retains its sealed owner ticket"]
pub enum SupporterProviderActionWindowCleanupAsyncSelection {
    Accepted(SupporterProviderActionWindowCleanupAsync),
    Rejected(CurrentSchedulerDirectWork),
}

/// select only the real tracked hourly cleanup occurrence
pub fn select_supporter_provider_action_window_cleanup_async(
    work: CurrentSchedulerDirectWork,
) -> SupporterProviderActionWindowCleanupAsyncSelection {
    // require the complete source identity before custody transfers
    if work.job() != CurrentSchedulerDirectJob::SupporterActionWindowCleanup
        || work.job().origin() != CurrentSchedulerDirectOrigin::TrackedRecurringCallback
        || !matches_supporter_action_window_cleanup_source(work.metadata())
    {
        return SupporterProviderActionWindowCleanupAsyncSelection::Rejected(work);
    }
    SupporterProviderActionWindowCleanupAsyncSelection::Accepted(
        SupporterProviderActionWindowCleanupAsync {
            state: SupporterProviderActionWindowCleanupAsyncState::Ready,
            work,
        },
    )
}

/// identify one process-unique held statement result
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct SupporterProviderActionWindowCleanupStatementToken(u64);

/// expose the exact statement only during validated submission
pub struct SupporterProviderActionWindowCleanupStatementView<'a> {
    statement: &'a SupporterProviderActionWindowCleanupStatement,
}

impl SupporterProviderActionWindowCleanupStatementView<'_> {
    /// return the accepted immutable SQL contract
    pub const fn statement(&self) -> &SupporterProviderActionWindowCleanupStatement {
        self.statement
    }
}

/// retain only opaque statement identity after submission
#[must_use = "the submitted cleanup statement must yield one observed receipt"]
pub struct SupporterProviderActionWindowCleanupSubmittedStatement {
    token: SupporterProviderActionWindowCleanupStatementToken,
}

impl SupporterProviderActionWindowCleanupSubmittedStatement {
    /// consume the opaque handle into its one observation receipt
    pub fn complete<E>(
        self,
        outcome: Result<u64, E>,
    ) -> SupporterProviderActionWindowCleanupStatementReceipt<E> {
        SupporterProviderActionWindowCleanupStatementReceipt {
            outcome,
            token: self.token,
        }
    }
}

/// retain one external statement result with its opaque identity
#[must_use = "the cleanup statement receipt must be observed exactly once"]
pub struct SupporterProviderActionWindowCleanupStatementReceipt<E> {
    outcome: Result<u64, E>,
    token: SupporterProviderActionWindowCleanupStatementToken,
}

/// report ready, held, or terminal actor custody
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SupporterProviderActionWindowCleanupAsyncPhase {
    Ready,
    AwaitingStatement,
    Terminal,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SupporterProviderActionWindowCleanupAsyncState {
    Ready,
    AwaitingStatement {
        token: SupporterProviderActionWindowCleanupStatementToken,
    },
    Terminal(SupporterProviderActionWindowCleanupAsyncTerminal),
}

/// preserve the exact certain result or conservative failure reason
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SupporterProviderActionWindowCleanupAsyncTerminal {
    Completed(SupporterProviderActionWindowCleanupResult),
    Failed(SupporterProviderActionWindowCleanupAsyncFailure),
}

/// classify every fail-closed boundary without adapter details
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SupporterProviderActionWindowCleanupAsyncFailure {
    Ownership(AdmissionError),
    StatementIdentityExhausted,
    StatementOutcomeUnknown,
    SubmissionOutcomeUnknown,
    CountOutOfRange { observed: u64 },
}

/// retain sealed owner custody across the single statement join
#[must_use = "the async cleanup must retain held or terminal custody"]
pub struct SupporterProviderActionWindowCleanupAsync {
    state: SupporterProviderActionWindowCleanupAsyncState,
    work: CurrentSchedulerDirectWork,
}

impl SupporterProviderActionWindowCleanupAsync {
    /// return immutable source telemetry
    pub const fn metadata(&self) -> CurrentSchedulerJobMetadata {
        self.work.metadata()
    }

    /// report actor state without exposing held statement identity
    pub const fn phase(&self) -> SupporterProviderActionWindowCleanupAsyncPhase {
        match self.state {
            SupporterProviderActionWindowCleanupAsyncState::Ready => {
                SupporterProviderActionWindowCleanupAsyncPhase::Ready
            }
            SupporterProviderActionWindowCleanupAsyncState::AwaitingStatement { .. } => {
                SupporterProviderActionWindowCleanupAsyncPhase::AwaitingStatement
            }
            SupporterProviderActionWindowCleanupAsyncState::Terminal(_) => {
                SupporterProviderActionWindowCleanupAsyncPhase::Terminal
            }
        }
    }

    /// return a terminal decision only after statement custody closes
    pub const fn terminal(&self) -> Option<SupporterProviderActionWindowCleanupAsyncTerminal> {
        match self.state {
            SupporterProviderActionWindowCleanupAsyncState::Terminal(terminal) => Some(terminal),
            SupporterProviderActionWindowCleanupAsyncState::Ready
            | SupporterProviderActionWindowCleanupAsyncState::AwaitingStatement { .. } => None,
        }
    }

    /// submit the single statement after fresh original-owner validation
    ///
    /// the callback must synchronously hand the borrowed view to its executor; an error is an
    /// ambiguous driver outcome and cannot be retried.
    pub fn submit<E>(
        &mut self,
        ownership: &SchedulerOwnership,
        submit: impl FnOnce(SupporterProviderActionWindowCleanupStatementView<'_>) -> Result<(), E>,
    ) -> SupporterProviderActionWindowCleanupAsyncSubmit<E> {
        // only untouched custody may submit the one statement
        if self.state != SupporterProviderActionWindowCleanupAsyncState::Ready {
            return SupporterProviderActionWindowCleanupAsyncSubmit::NotReady(self.phase());
        }
        // use the original sealed owner immediately before effect handoff
        if let Err(source) = self.work.validate_original_owner(ownership) {
            self.fail(SupporterProviderActionWindowCleanupAsyncFailure::Ownership(
                source,
            ));
            return SupporterProviderActionWindowCleanupAsyncSubmit::AuthorityLost(source);
        }
        let Some(token) = next_statement_token() else {
            self.fail(SupporterProviderActionWindowCleanupAsyncFailure::StatementIdentityExhausted);
            return SupporterProviderActionWindowCleanupAsyncSubmit::StatementIdentityExhausted;
        };
        self.state = SupporterProviderActionWindowCleanupAsyncState::AwaitingStatement { token };
        // hold the join before the callback can panic or return an uncertain result
        let statement = DELETE_EXPIRED_SUPPORTER_PROVIDER_ACTION_WINDOWS;
        let submitted = submit(SupporterProviderActionWindowCleanupStatementView {
            statement: &statement,
        });
        match submitted {
            Ok(()) => SupporterProviderActionWindowCleanupAsyncSubmit::Submitted(
                SupporterProviderActionWindowCleanupSubmittedStatement { token },
            ),
            Err(source) => {
                self.fail(
                    SupporterProviderActionWindowCleanupAsyncFailure::SubmissionOutcomeUnknown,
                );
                SupporterProviderActionWindowCleanupAsyncSubmit::DriverFailed { source }
            }
        }
    }

    /// observe the exact held statement without admitting a successor
    pub fn observe<E>(
        &mut self,
        ownership: &SchedulerOwnership,
        receipt: SupporterProviderActionWindowCleanupStatementReceipt<E>,
    ) -> SupporterProviderActionWindowCleanupAsyncObservation<E> {
        let SupporterProviderActionWindowCleanupAsyncState::AwaitingStatement { token } =
            self.state
        else {
            return SupporterProviderActionWindowCleanupAsyncObservation::Rejected(receipt);
        };
        // foreign or replayed receipts cannot clear the held join
        if receipt.token != token {
            return SupporterProviderActionWindowCleanupAsyncObservation::Rejected(receipt);
        }
        // owner loss leaves the arrived result as observation-only evidence
        if let Err(source) = self.work.validate_original_owner(ownership) {
            self.fail(SupporterProviderActionWindowCleanupAsyncFailure::Ownership(
                source,
            ));
            return SupporterProviderActionWindowCleanupAsyncObservation::AuthorityLost {
                outcome: receipt.outcome,
                source,
            };
        }
        let observed = match receipt.outcome {
            Ok(observed) => observed,
            Err(source) => {
                self.fail(
                    SupporterProviderActionWindowCleanupAsyncFailure::StatementOutcomeUnknown,
                );
                return SupporterProviderActionWindowCleanupAsyncObservation::StatementFailed {
                    source,
                };
            }
        };
        // the single limited statement cannot report more than its fixed scope
        if observed > u64::from(DELETE_EXPIRED_SUPPORTER_PROVIDER_ACTION_WINDOWS.max_rows) {
            let failure =
                SupporterProviderActionWindowCleanupAsyncFailure::CountOutOfRange { observed };
            self.fail(failure);
            return SupporterProviderActionWindowCleanupAsyncObservation::InvalidCount(failure);
        }
        let result = SupporterProviderActionWindowCleanupResult {
            deleted: observed as u32,
        };
        self.state = SupporterProviderActionWindowCleanupAsyncState::Terminal(
            SupporterProviderActionWindowCleanupAsyncTerminal::Completed(result),
        );
        SupporterProviderActionWindowCleanupAsyncObservation::Completed(result)
    }

    /// publish one conservative terminal failure
    fn fail(&mut self, failure: SupporterProviderActionWindowCleanupAsyncFailure) {
        self.state = SupporterProviderActionWindowCleanupAsyncState::Terminal(
            SupporterProviderActionWindowCleanupAsyncTerminal::Failed(failure),
        );
    }
}

/// return one held command or a fail-closed disposition
#[must_use = "the submitted cleanup command must remain held until observation"]
pub enum SupporterProviderActionWindowCleanupAsyncSubmit<E> {
    Submitted(SupporterProviderActionWindowCleanupSubmittedStatement),
    DriverFailed { source: E },
    AuthorityLost(AdmissionError),
    StatementIdentityExhausted,
    NotReady(SupporterProviderActionWindowCleanupAsyncPhase),
}

/// preserve adapter results and rejected receipts without replay
#[must_use = "the cleanup observation closes the only statement custody"]
pub enum SupporterProviderActionWindowCleanupAsyncObservation<E> {
    Completed(SupporterProviderActionWindowCleanupResult),
    StatementFailed {
        source: E,
    },
    InvalidCount(SupporterProviderActionWindowCleanupAsyncFailure),
    AuthorityLost {
        outcome: Result<u64, E>,
        source: AdmissionError,
    },
    Rejected(SupporterProviderActionWindowCleanupStatementReceipt<E>),
}

/// allocate a process-unique statement join without stale wraparound
fn next_statement_token() -> Option<SupporterProviderActionWindowCleanupStatementToken> {
    NEXT_SUPPORTER_ACTION_WINDOW_STATEMENT
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |generation| {
            generation.checked_add(1)
        })
        .ok()
        .map(SupporterProviderActionWindowCleanupStatementToken)
}

/// match only the current tracked hourly server-local source
fn matches_supporter_action_window_cleanup_source(metadata: CurrentSchedulerJobMetadata) -> bool {
    let registration = metadata.registration();
    // adjacent direct tasks cannot borrow this actor
    if registration.name != "supporter action window cleanup"
        || registration.task
            != SchedulerTask::Direct(DirectSchedulerTask::SupporterActionWindowCleanup)
    {
        return false;
    }
    matches!(
        (registration.timing, metadata.source()),
        (
            RegistrationTiming::Scheduled(calendar),
            CurrentSchedulerJobSource::Recurring { .. }
        ) if calendar.hour.is_none()
            && calendar.minute == SchedulerMinute::Exact(35)
            && calendar.second == 30
            && calendar.time_zone == TimeZone::ServerLocal
    )
}
