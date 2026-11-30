//! advance one sealed automatic leaderboard cleanup unit at a time

use std::sync::atomic::{AtomicU64, Ordering};

use super::{
    automatic_leaderboard_cleanup::{
        AUTOMATIC_LEADERBOARD_CLEANUP, AutomaticLeaderboardCleanupInvocation,
        AutomaticLeaderboardCleanupOutcome, AutomaticLeaderboardCleanupResult,
        AutomaticLeaderboardCleanupStepResult,
    },
    current_scheduler_direct_jobs::{CurrentSchedulerDirectJob, CurrentSchedulerDirectOrigin},
    current_scheduler_job_sink::{
        CurrentSchedulerDirectWork, CurrentSchedulerJobMetadata, CurrentSchedulerJobSource,
    },
    current_scheduler_registrations::{
        DirectSchedulerTask, RegistrationTiming, SchedulerMinute, SchedulerTask,
    },
    current_scheduler_startup::CurrentSchedulerStartupExecution,
    ownership::{AdmissionError, SchedulerOwnership},
};

static NEXT_AUTOMATIC_LEADERBOARD_CLEANUP_RESULT: AtomicU64 = AtomicU64::new(1);

/// preserve unsupported direct custody unchanged
#[must_use = "rejected direct work retains its sealed owner ticket"]
pub enum AutomaticLeaderboardCleanupAsyncSelection {
    Accepted(AutomaticLeaderboardCleanupAsync),
    Rejected(CurrentSchedulerDirectWork),
}

/// select only the exact deferred or tracked daily cleanup occurrence
pub fn select_automatic_leaderboard_cleanup_async(
    work: CurrentSchedulerDirectWork,
) -> AutomaticLeaderboardCleanupAsyncSelection {
    let CurrentSchedulerDirectJob::AutomaticLeaderboardCleanup(invocation) = work.job() else {
        return AutomaticLeaderboardCleanupAsyncSelection::Rejected(work);
    };
    let expected_origin = match invocation {
        AutomaticLeaderboardCleanupInvocation::DeferredStartup => {
            CurrentSchedulerDirectOrigin::UntrackedDeferredCallback
        }
        AutomaticLeaderboardCleanupInvocation::DailySchedule => {
            CurrentSchedulerDirectOrigin::TrackedRecurringCallback
        }
    };
    // invocation, lifetime and exact source registration must agree before custody transfers
    if work.job().origin() != expected_origin
        || !matches_automatic_leaderboard_cleanup_source(work.metadata(), invocation)
    {
        return AutomaticLeaderboardCleanupAsyncSelection::Rejected(work);
    }
    AutomaticLeaderboardCleanupAsyncSelection::Accepted(AutomaticLeaderboardCleanupAsync {
        state: AutomaticLeaderboardCleanupAsyncState::Ready(
            AutomaticLeaderboardCleanupProgress::Receipts,
        ),
        work,
    })
}

/// name one aggregate owning storage operation without inventing its adapter
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AutomaticLeaderboardCleanupUnit {
    Receipts,
    Enrollments,
    Configurations,
}

/// identify one process-unique held cleanup result
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct AutomaticLeaderboardCleanupResultToken(u64);

/// expose only the ordered aggregate operation during the validated submit callback
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AutomaticLeaderboardCleanupUnitView {
    unit: AutomaticLeaderboardCleanupUnit,
}

impl AutomaticLeaderboardCleanupUnitView {
    /// return the exact aggregate operation admitted for this handoff
    pub const fn unit(self) -> AutomaticLeaderboardCleanupUnit {
        self.unit
    }
}

/// distinguish a known count, a certain sanitized failure, and an ambiguous result
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AutomaticLeaderboardCleanupUnitOutcome {
    Completed(u64),
    Failed,
    OutcomeUnknown,
}

/// retain only callback identity after the validated submit returns
#[must_use = "every submitted cleanup unit must yield one observed receipt"]
pub struct AutomaticLeaderboardCleanupSubmittedUnit {
    token: AutomaticLeaderboardCleanupResultToken,
    unit: AutomaticLeaderboardCleanupUnit,
}

impl AutomaticLeaderboardCleanupSubmittedUnit {
    /// consume the opaque handle into its one observation receipt
    pub fn complete(
        self,
        outcome: AutomaticLeaderboardCleanupUnitOutcome,
    ) -> AutomaticLeaderboardCleanupUnitReceipt {
        AutomaticLeaderboardCleanupUnitReceipt {
            outcome,
            token: self.token,
            unit: self.unit,
        }
    }
}

/// retain one external cleanup result with its opaque actor identity
#[must_use = "every cleanup unit receipt must be observed exactly once"]
pub struct AutomaticLeaderboardCleanupUnitReceipt {
    outcome: AutomaticLeaderboardCleanupUnitOutcome,
    token: AutomaticLeaderboardCleanupResultToken,
    unit: AutomaticLeaderboardCleanupUnit,
}

/// report ready, held, or terminal actor custody
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AutomaticLeaderboardCleanupAsyncPhase {
    Ready(AutomaticLeaderboardCleanupUnit),
    AwaitingResult(AutomaticLeaderboardCleanupUnit),
    Terminal,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum AutomaticLeaderboardCleanupProgress {
    Receipts,
    Enrollments {
        receipts: AutomaticLeaderboardCleanupStepResult,
    },
    Configurations {
        enrollments: AutomaticLeaderboardCleanupStepResult,
        receipts: AutomaticLeaderboardCleanupStepResult,
    },
}

impl AutomaticLeaderboardCleanupProgress {
    /// return the only operation that may follow this completed prefix
    const fn unit(self) -> AutomaticLeaderboardCleanupUnit {
        // each private prefix maps to exactly one public handoff
        match self {
            Self::Receipts => AutomaticLeaderboardCleanupUnit::Receipts,
            Self::Enrollments { .. } => AutomaticLeaderboardCleanupUnit::Enrollments,
            Self::Configurations { .. } => AutomaticLeaderboardCleanupUnit::Configurations,
        }
    }

    /// preserve every certain result completed before the current handoff
    const fn completed_steps(self) -> AutomaticLeaderboardCleanupCompletedSteps {
        // prefixes contain no placeholder result for the pending unit
        match self {
            Self::Receipts => AutomaticLeaderboardCleanupCompletedSteps::None,
            Self::Enrollments { receipts } => {
                AutomaticLeaderboardCleanupCompletedSteps::Receipts { receipts }
            }
            Self::Configurations {
                enrollments,
                receipts,
            } => AutomaticLeaderboardCleanupCompletedSteps::Enrollments {
                enrollments,
                receipts,
            },
        }
    }
}

/// preserve only the certain ordered prefix available before a terminal hold
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AutomaticLeaderboardCleanupCompletedSteps {
    None,
    Receipts {
        receipts: AutomaticLeaderboardCleanupStepResult,
    },
    Enrollments {
        enrollments: AutomaticLeaderboardCleanupStepResult,
        receipts: AutomaticLeaderboardCleanupStepResult,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum AutomaticLeaderboardCleanupAsyncState {
    Ready(AutomaticLeaderboardCleanupProgress),
    AwaitingResult {
        progress: AutomaticLeaderboardCleanupProgress,
        token: AutomaticLeaderboardCleanupResultToken,
    },
    Terminal(AutomaticLeaderboardCleanupAsyncTerminal),
}

/// preserve the exact certain result or conservative failure reason
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AutomaticLeaderboardCleanupAsyncTerminal {
    Completed {
        invocation: AutomaticLeaderboardCleanupInvocation,
        result: AutomaticLeaderboardCleanupResult,
    },
    Failed {
        completed: AutomaticLeaderboardCleanupCompletedSteps,
        failure: AutomaticLeaderboardCleanupAsyncFailure,
    },
}

/// classify every fail-closed boundary without retaining adapter details
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AutomaticLeaderboardCleanupAsyncFailure {
    Ownership(AdmissionError),
    ResultIdentityExhausted {
        unit: AutomaticLeaderboardCleanupUnit,
    },
    ResultOutcomeUnknown {
        unit: AutomaticLeaderboardCleanupUnit,
    },
    SubmissionOutcomeUnknown {
        unit: AutomaticLeaderboardCleanupUnit,
    },
}

/// retain sealed owner custody across the three sequential cleanup joins
#[must_use = "the async cleanup must retain held or terminal custody"]
pub struct AutomaticLeaderboardCleanupAsync {
    state: AutomaticLeaderboardCleanupAsyncState,
    work: CurrentSchedulerDirectWork,
}

impl AutomaticLeaderboardCleanupAsync {
    /// return immutable source and lifetime telemetry
    pub const fn metadata(&self) -> CurrentSchedulerJobMetadata {
        self.work.metadata()
    }

    /// return the exact source invocation retained with this actor
    pub const fn invocation(&self) -> AutomaticLeaderboardCleanupInvocation {
        // selection admits no other direct job variant
        match self.work.job() {
            CurrentSchedulerDirectJob::AutomaticLeaderboardCleanup(invocation) => invocation,
            _ => unreachable!(),
        }
    }

    /// report actor state without exposing held result identity
    pub const fn phase(&self) -> AutomaticLeaderboardCleanupAsyncPhase {
        // phase exposes only the next ordered aggregate unit
        match self.state {
            AutomaticLeaderboardCleanupAsyncState::Ready(progress) => {
                AutomaticLeaderboardCleanupAsyncPhase::Ready(progress.unit())
            }
            AutomaticLeaderboardCleanupAsyncState::AwaitingResult { progress, .. } => {
                AutomaticLeaderboardCleanupAsyncPhase::AwaitingResult(progress.unit())
            }
            AutomaticLeaderboardCleanupAsyncState::Terminal(_) => {
                AutomaticLeaderboardCleanupAsyncPhase::Terminal
            }
        }
    }

    /// return a terminal decision only after cleanup custody closes
    pub const fn terminal(&self) -> Option<AutomaticLeaderboardCleanupAsyncTerminal> {
        // ready and awaiting states retain nonterminal custody
        match self.state {
            AutomaticLeaderboardCleanupAsyncState::Terminal(terminal) => Some(terminal),
            AutomaticLeaderboardCleanupAsyncState::Ready(_)
            | AutomaticLeaderboardCleanupAsyncState::AwaitingResult { .. } => None,
        }
    }

    /// submit one aggregate operation only after fresh original-owner validation
    ///
    /// the callback must synchronously hand the unit to its executor; `Ok` confirms that handoff,
    /// while `Err` is a terminal ambiguous driver outcome and is never retried.
    pub fn submit_next<E>(
        &mut self,
        ownership: &SchedulerOwnership,
        submit: impl FnOnce(AutomaticLeaderboardCleanupUnitView) -> Result<(), E>,
    ) -> AutomaticLeaderboardCleanupAsyncSubmit {
        let AutomaticLeaderboardCleanupAsyncState::Ready(progress) = self.state else {
            return AutomaticLeaderboardCleanupAsyncSubmit::NotReady(self.phase());
        };
        let unit = progress.unit();
        // every new effect handoff is gated by the original sealed owner ticket
        if let Err(source) = self.work.validate_original_owner(ownership) {
            self.fail(
                progress,
                AutomaticLeaderboardCleanupAsyncFailure::Ownership(source),
            );
            return AutomaticLeaderboardCleanupAsyncSubmit::AuthorityLost(source);
        }
        let Some(token) = next_result_token() else {
            self.fail(
                progress,
                AutomaticLeaderboardCleanupAsyncFailure::ResultIdentityExhausted { unit },
            );
            return AutomaticLeaderboardCleanupAsyncSubmit::ResultIdentityExhausted { unit };
        };
        self.state = AutomaticLeaderboardCleanupAsyncState::AwaitingResult { progress, token };
        // held state precedes the callback so panic or uncertain return cannot replay submission
        let submitted = submit(AutomaticLeaderboardCleanupUnitView { unit });
        // submission failure cannot establish whether the effect started
        match submitted {
            Ok(()) => AutomaticLeaderboardCleanupAsyncSubmit::Submitted(
                AutomaticLeaderboardCleanupSubmittedUnit { token, unit },
            ),
            Err(_) => {
                self.fail(
                    progress,
                    AutomaticLeaderboardCleanupAsyncFailure::SubmissionOutcomeUnknown { unit },
                );
                AutomaticLeaderboardCleanupAsyncSubmit::DriverFailed { unit }
            }
        }
    }

    /// observe one exact result before admitting any successor
    pub fn observe_result(
        &mut self,
        ownership: &SchedulerOwnership,
        receipt: AutomaticLeaderboardCleanupUnitReceipt,
    ) -> AutomaticLeaderboardCleanupAsyncObservation {
        let AutomaticLeaderboardCleanupAsyncState::AwaitingResult { progress, token } = self.state
        else {
            return AutomaticLeaderboardCleanupAsyncObservation::Rejected(receipt);
        };
        let unit = progress.unit();
        // foreign, stale or cross-run receipts cannot clear the authentic held join
        if receipt.token != token || receipt.unit != unit {
            return AutomaticLeaderboardCleanupAsyncObservation::Rejected(receipt);
        }
        // owner loss makes the matching arrived result observation-only evidence
        if let Err(source) = self.work.validate_original_owner(ownership) {
            self.fail(
                progress,
                AutomaticLeaderboardCleanupAsyncFailure::Ownership(source),
            );
            return AutomaticLeaderboardCleanupAsyncObservation::AuthorityLost {
                outcome: receipt.outcome,
                source,
                unit,
            };
        }
        // only an explicitly known result may advance the ordered prefix
        let result = match receipt.outcome {
            AutomaticLeaderboardCleanupUnitOutcome::Completed(count) => {
                AutomaticLeaderboardCleanupStepResult {
                    count,
                    outcome: AutomaticLeaderboardCleanupOutcome::Completed,
                }
            }
            AutomaticLeaderboardCleanupUnitOutcome::Failed => {
                AutomaticLeaderboardCleanupStepResult {
                    count: 0,
                    outcome: AutomaticLeaderboardCleanupOutcome::Failed,
                }
            }
            AutomaticLeaderboardCleanupUnitOutcome::OutcomeUnknown => {
                self.fail(
                    progress,
                    AutomaticLeaderboardCleanupAsyncFailure::ResultOutcomeUnknown { unit },
                );
                return AutomaticLeaderboardCleanupAsyncObservation::ResultFailed { unit };
            }
        };
        self.advance(progress, result)
    }

    /// record one certain step and expose only its ordered successor or final result
    fn advance(
        &mut self,
        progress: AutomaticLeaderboardCleanupProgress,
        step_result: AutomaticLeaderboardCleanupStepResult,
    ) -> AutomaticLeaderboardCleanupAsyncObservation {
        let unit = progress.unit();
        // each completed prefix has one exact successor
        match progress {
            AutomaticLeaderboardCleanupProgress::Receipts => {
                self.state = AutomaticLeaderboardCleanupAsyncState::Ready(
                    AutomaticLeaderboardCleanupProgress::Enrollments {
                        receipts: step_result,
                    },
                );
                AutomaticLeaderboardCleanupAsyncObservation::UnitCompleted {
                    result: step_result,
                    unit,
                }
            }
            AutomaticLeaderboardCleanupProgress::Enrollments { receipts } => {
                self.state = AutomaticLeaderboardCleanupAsyncState::Ready(
                    AutomaticLeaderboardCleanupProgress::Configurations {
                        enrollments: step_result,
                        receipts,
                    },
                );
                AutomaticLeaderboardCleanupAsyncObservation::UnitCompleted {
                    result: step_result,
                    unit,
                }
            }
            AutomaticLeaderboardCleanupProgress::Configurations {
                enrollments,
                receipts,
            } => {
                let invocation = self.invocation();
                let result = AutomaticLeaderboardCleanupResult {
                    configs: step_result,
                    enrollments,
                    receipts,
                };
                self.state = AutomaticLeaderboardCleanupAsyncState::Terminal(
                    AutomaticLeaderboardCleanupAsyncTerminal::Completed { invocation, result },
                );
                AutomaticLeaderboardCleanupAsyncObservation::Completed { invocation, result }
            }
        }
    }

    /// publish one conservative terminal failure
    fn fail(
        &mut self,
        progress: AutomaticLeaderboardCleanupProgress,
        failure: AutomaticLeaderboardCleanupAsyncFailure,
    ) {
        self.state = AutomaticLeaderboardCleanupAsyncState::Terminal(
            AutomaticLeaderboardCleanupAsyncTerminal::Failed {
                completed: progress.completed_steps(),
                failure,
            },
        );
    }
}

/// return a held command or one fail-closed submission disposition
#[must_use = "a submitted cleanup unit must remain held until observation"]
pub enum AutomaticLeaderboardCleanupAsyncSubmit {
    Submitted(AutomaticLeaderboardCleanupSubmittedUnit),
    DriverFailed {
        unit: AutomaticLeaderboardCleanupUnit,
    },
    AuthorityLost(AdmissionError),
    ResultIdentityExhausted {
        unit: AutomaticLeaderboardCleanupUnit,
    },
    NotReady(AutomaticLeaderboardCleanupAsyncPhase),
}

/// preserve adapter results and rejected receipts without replay
#[must_use = "cleanup observations determine whether another unit is safe"]
pub enum AutomaticLeaderboardCleanupAsyncObservation {
    UnitCompleted {
        result: AutomaticLeaderboardCleanupStepResult,
        unit: AutomaticLeaderboardCleanupUnit,
    },
    Completed {
        invocation: AutomaticLeaderboardCleanupInvocation,
        result: AutomaticLeaderboardCleanupResult,
    },
    ResultFailed {
        unit: AutomaticLeaderboardCleanupUnit,
    },
    AuthorityLost {
        outcome: AutomaticLeaderboardCleanupUnitOutcome,
        source: AdmissionError,
        unit: AutomaticLeaderboardCleanupUnit,
    },
    Rejected(AutomaticLeaderboardCleanupUnitReceipt),
}

/// allocate a process-unique result join without wrapping into stale identity
fn next_result_token() -> Option<AutomaticLeaderboardCleanupResultToken> {
    NEXT_AUTOMATIC_LEADERBOARD_CLEANUP_RESULT
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |generation| {
            generation.checked_add(1)
        })
        .ok()
        .map(AutomaticLeaderboardCleanupResultToken)
}

/// match only the exact current deferred and daily source policies
fn matches_automatic_leaderboard_cleanup_source(
    metadata: CurrentSchedulerJobMetadata,
    invocation: AutomaticLeaderboardCleanupInvocation,
) -> bool {
    let registration = metadata.registration();
    // adjacent direct tasks and names cannot borrow this actor
    if registration.name != "automatic leaderboard cleanup"
        || registration.task
            != SchedulerTask::Direct(DirectSchedulerTask::AutomaticLeaderboardCleanup)
    {
        return false;
    }
    // startup and daily lifetimes remain distinct even though they share one job name
    match invocation {
        AutomaticLeaderboardCleanupInvocation::DeferredStartup => {
            matches!(
                (registration.timing, metadata.source()),
                (
                    RegistrationTiming::Deferred {
                        delay_ms,
                        tracked,
                        unref,
                    },
                    CurrentSchedulerJobSource::Startup {
                        execution: CurrentSchedulerStartupExecution::UntrackedDeferredCallback,
                    },
                ) if delay_ms == AUTOMATIC_LEADERBOARD_CLEANUP.startup.delay_ms
                    && tracked == AUTOMATIC_LEADERBOARD_CLEANUP.startup.timer_tracked
                    && unref == AUTOMATIC_LEADERBOARD_CLEANUP.startup.timer_unref
                    && !AUTOMATIC_LEADERBOARD_CLEANUP.startup.fired_task_tracked
            )
        }
        AutomaticLeaderboardCleanupInvocation::DailySchedule => {
            let cadence = AUTOMATIC_LEADERBOARD_CLEANUP.daily.cadence;
            matches!(
                (registration.timing, metadata.source()),
                (
                    RegistrationTiming::Scheduled(calendar),
                    CurrentSchedulerJobSource::Recurring { .. },
                ) if calendar.hour == Some(cadence.hour)
                    && calendar.minute == SchedulerMinute::Exact(cadence.minute)
                    && calendar.second == cadence.second
                    && calendar.time_zone == cadence.time_zone
                    && AUTOMATIC_LEADERBOARD_CLEANUP.daily.callback_tracked
                    && AUTOMATIC_LEADERBOARD_CLEANUP.daily.scheduled_job_tracked
            )
        }
    }
}
