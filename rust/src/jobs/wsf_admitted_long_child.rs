//! Run the asynchronous WSF long child under one already-committed operation lease.

use super::{
    admin_operation_run::{AdminOperationEffectAdmissionError, AdminOperationRun},
    ownership::{AdmissionError, SchedulerOwnership},
    wsf_long_refresh::{
        WSF_LONG_REFRESH, WsfLongCompletion, WsfLongParallelBranch, WsfLongRefreshEffects,
        WsfLongRefreshError, WsfLongRefreshInvocation, WsfLongRefreshProgress,
        WsfLongRefreshRunError, WsfLongRefreshStart, WsfLongRefreshState, WsfLongRefreshToken,
    },
};

/// Retain the exact pending generation without taking custody of its shared lease.
#[derive(Debug, Eq, PartialEq)]
#[must_use = "a pending long child must observe its provider completions"]
pub struct AdmittedWsfLongChild {
    active: bool,
    token: WsfLongRefreshToken,
}

impl AdmittedWsfLongChild {
    /// Return the exact generation provider callbacks must echo.
    pub const fn token(&self) -> WsfLongRefreshToken {
        self.token
    }

    /// Retire this exact local generation after observed shared-authority loss.
    pub fn retire_after_authority_loss<E: WsfLongRefreshEffects>(
        &mut self,
        state: &mut WsfLongRefreshState,
        effects: &mut E,
    ) -> WsfAdmittedLongChildRetirement {
        // repeated or stale retirement cannot cool or release another generation
        if !self.active {
            return WsfAdmittedLongChildRetirement::Ignored;
        }
        self.active = false;
        // abandon performs only exact local guard and warming cleanup
        if state.abandon(effects, self.token) {
            WsfAdmittedLongChildRetirement::Retired
        } else {
            WsfAdmittedLongChildRetirement::Ignored
        }
    }

    /// Settle one exact provider branch under the original operation authority.
    pub fn complete_branch<E: WsfLongRefreshEffects>(
        &mut self,
        run: &mut AdminOperationRun,
        scheduler: &SchedulerOwnership,
        state: &mut WsfLongRefreshState,
        effects: &mut E,
        completion: WsfAdmittedLongBranchCompletion<E::Error>,
    ) -> WsfAdmittedLongChildCompletion<E::Error> {
        let WsfAdmittedLongBranchCompletion {
            token: callback_token,
            branch,
            result,
        } = completion;
        // terminal, stale, and duplicate callbacks cannot touch shared authority
        if !self.active
            || callback_token != self.token
            || !state.accepts_completion(callback_token, branch)
        {
            return WsfAdmittedLongChildCompletion::Ignored;
        }

        let completion = run.start_new_effect(scheduler, || {
            state.complete_branch(effects, callback_token, branch, result)
        });
        // authority loss terminates only this exact local generation without provider work
        let completion = match completion {
            Err(source) => {
                state.abandon(effects, self.token);
                self.active = false;
                return WsfAdmittedLongChildCompletion::Failed(
                    WsfAdmittedLongChildError::EffectAdmission(source),
                );
            }
            Ok(completion) => completion,
        };
        // preserve the source barrier distinction and suppress every terminal replay
        match completion {
            Ok(WsfLongCompletion::StillPending) => WsfAdmittedLongChildCompletion::StillPending,
            Ok(WsfLongCompletion::Completed) => {
                self.active = false;
                WsfAdmittedLongChildCompletion::Completed
            }
            Ok(WsfLongCompletion::Ignored) => WsfAdmittedLongChildCompletion::Ignored,
            Err(source) => {
                self.active = false;
                WsfAdmittedLongChildCompletion::Failed(WsfAdmittedLongChildError::LongCompletion(
                    source,
                ))
            }
        }
    }
}

/// Carry one provider settlement with the generation it was launched under.
#[derive(Debug, Eq, PartialEq)]
pub struct WsfAdmittedLongBranchCompletion<E> {
    pub token: WsfLongRefreshToken,
    pub branch: WsfLongParallelBranch,
    pub result: Result<(), E>,
}

/// Report synchronous success, overlap, pending work, or one terminal failure.
#[derive(Debug, Eq, PartialEq)]
#[must_use = "the long-child start decides whether the composite may advance"]
pub enum WsfAdmittedLongChildStart<E> {
    Overlapping,
    Completed,
    Pending(AdmittedWsfLongChild),
    Failed(WsfAdmittedLongChildError<E>),
}

/// Report one asynchronous barrier transition without implying a retry.
#[derive(Debug, Eq, PartialEq)]
#[must_use = "the callback result decides whether the composite remains blocked"]
pub enum WsfAdmittedLongChildCompletion<E> {
    StillPending,
    Completed,
    Ignored,
    Failed(WsfAdmittedLongChildError<E>),
}

/// Report whether authority-loss retirement owned the active local generation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfAdmittedLongChildRetirement {
    Retired,
    Ignored,
}

/// Keep shared-run admission failures distinct from long-refresh failures.
#[derive(Debug, Eq, PartialEq)]
pub enum WsfAdmittedLongChildError<E> {
    EffectAdmission(AdminOperationEffectAdmissionError),
    LongAdmission(AdmissionError),
    LongRun(WsfLongRefreshRunError<E>),
    LongCompletion(WsfLongRefreshError<E>),
}

/// Start one long child without acquiring, stopping, or transferring its registry lease.
pub fn start_admitted_wsf_long_child<E: WsfLongRefreshEffects>(
    run: &mut AdminOperationRun,
    scheduler: &SchedulerOwnership,
    state: &mut WsfLongRefreshState,
    effects: &mut E,
) -> WsfAdmittedLongChildStart<E::Error> {
    let started = run.start_new_effect(scheduler, || {
        let local =
            WSF_LONG_REFRESH.start(scheduler, state, WsfLongRefreshInvocation::SchedulerActive);
        // preserve local admission and overlap while launching effects inside this gate
        let local = match local {
            Err(source) => {
                return WsfAdmittedLongChildStart::Failed(
                    WsfAdmittedLongChildError::LongAdmission(source),
                );
            }
            Ok(WsfLongRefreshStart::Overlapping) => {
                return WsfAdmittedLongChildStart::Overlapping;
            }
            Ok(WsfLongRefreshStart::Started(running)) => running,
        };
        // source helper owns warming cleanup and the exact pending generation
        match local.run(scheduler, state, effects) {
            Ok(WsfLongRefreshProgress::Completed) => WsfAdmittedLongChildStart::Completed,
            Ok(WsfLongRefreshProgress::Pending(token)) => {
                WsfAdmittedLongChildStart::Pending(AdmittedWsfLongChild {
                    active: true,
                    token,
                })
            }
            Err(source) => {
                WsfAdmittedLongChildStart::Failed(WsfAdmittedLongChildError::LongRun(source))
            }
        }
    });
    // outer authority failure happens before local reservation or provider launch
    match started {
        Ok(started) => started,
        Err(source) => {
            WsfAdmittedLongChildStart::Failed(WsfAdmittedLongChildError::EffectAdmission(source))
        }
    }
}
