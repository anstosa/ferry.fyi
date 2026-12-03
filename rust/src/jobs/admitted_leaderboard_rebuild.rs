//! execute one admitted manual leaderboard verification without reacquiring its lease

use std::sync::atomic::{AtomicU64, Ordering};

use super::{
    admin_operation::LeaseOutcome,
    admin_operation_run::{
        AdminOperationEffectAdmissionError, AdminOperationFinish, AdminOperationFinishError,
        AdminOperationRenewal, AdminOperationRenewalObservationError, AdminOperationRenewalOutcome,
        AdminOperationRenewalReceipt, AdminOperationRenewalStartError, AdminOperationRun,
        AdminOperationRunDatabase, AdminOperationRunInputs,
    },
    leaderboard_rebuild::LeaderboardRebuildPredicate,
    ownership::SchedulerOwnership,
};
use crate::api::admin_operations_route::AdminOperationName;

static NEXT_LEADERBOARD_REBUILD_GENERATION: AtomicU64 = AtomicU64::new(1);

/// start the one source-equivalent read-only verification query.
pub trait AdmittedLeaderboardRebuildEffects {
    type Error;

    /// initiate the exact retained-check-in count and retain its callback token.
    ///
    /// `Err` proves the query was not handed off; every handed-off query returns `Ok` and later
    /// supplies one callback, so an unknown start outcome cannot be mistaken for safe retry.
    fn start_count(
        &mut self,
        token: AdmittedLeaderboardRebuildCountToken,
        predicate: LeaderboardRebuildPredicate,
    ) -> Result<(), Self::Error>;
}

/// identify one process-unique already-started count callback.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdmittedLeaderboardRebuildCountToken {
    generation: u64,
}

/// preserve rejected manual custody without granting authority or scheduler provenance.
#[must_use = "a rejected leaderboard rebuild retains its committed run"]
pub enum AdmittedLeaderboardRebuildSelection {
    Accepted(AdmittedLeaderboardRebuildBody),
    Rejected(AdminOperationRun),
}

/// select only the dedicated logical and physical manual operation.
pub fn select_admitted_leaderboard_rebuild(
    run: AdminOperationRun,
) -> AdmittedLeaderboardRebuildSelection {
    // selection never acquires a second lease or accepts a shared physical row
    if run.requested_operation() != AdminOperationName::LeaderboardRebuild
        || run.lease_operation() != AdminOperationName::LeaderboardRebuild
    {
        return AdmittedLeaderboardRebuildSelection::Rejected(run);
    }
    AdmittedLeaderboardRebuildSelection::Accepted(AdmittedLeaderboardRebuildBody {
        run,
        state: AdmittedLeaderboardRebuildState::Ready,
    })
}

/// name ready, held-query, or terminal custody without exposing lease identity.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdmittedLeaderboardRebuildPhase {
    Ready,
    Pending,
    Terminal,
}

enum AdmittedLeaderboardRebuildState {
    Ready,
    Pending(AdmittedLeaderboardRebuildCountToken),
    Terminal {
        detached: Option<AdmittedLeaderboardRebuildCountToken>,
        outcome: LeaseOutcome,
    },
}

/// retain the original run around exactly one held verification query.
#[must_use = "the admitted leaderboard rebuild must retain query or terminal custody"]
pub struct AdmittedLeaderboardRebuildBody {
    run: AdminOperationRun,
    state: AdmittedLeaderboardRebuildState,
}

impl AdmittedLeaderboardRebuildBody {
    /// borrow the committed controller without exposing terminal mutation.
    pub const fn run(&self) -> &AdminOperationRun {
        &self.run
    }

    /// report whether the read is ready, pending, or terminal.
    pub const fn phase(&self) -> AdmittedLeaderboardRebuildPhase {
        // project private callback custody onto a stable public phase
        match self.state {
            AdmittedLeaderboardRebuildState::Ready => AdmittedLeaderboardRebuildPhase::Ready,
            AdmittedLeaderboardRebuildState::Pending(_) => AdmittedLeaderboardRebuildPhase::Pending,
            AdmittedLeaderboardRebuildState::Terminal { .. } => {
                AdmittedLeaderboardRebuildPhase::Terminal
            }
        }
    }

    /// manual-only work never carries scheduler metadata.
    pub const fn has_scheduler_metadata(&self) -> bool {
        false
    }

    /// issue one ordinary join-tracked heartbeat on the original run.
    pub fn begin_renewal(
        &mut self,
    ) -> Result<AdminOperationRenewal, AdminOperationRenewalStartError> {
        self.run.begin_renewal()
    }

    /// observe one exact heartbeat and detach any query already handed to the store.
    pub fn observe_renewal<I, D>(
        &mut self,
        receipt: AdminOperationRenewalReceipt<I, D>,
    ) -> Result<AdminOperationRenewalOutcome<I, D>, AdminOperationRenewalObservationError> {
        let observed = self.run.observe_renewal(receipt);
        // known loss blocks initiation but preserves observation of an in-flight read
        if matches!(&observed, Ok(AdminOperationRenewalOutcome::Lost(_))) {
            self.detach_after_loss();
        }
        observed
    }

    /// start the source's exact subject-not-empty count once under the original gate.
    pub fn start<E: AdmittedLeaderboardRebuildEffects>(
        &mut self,
        scheduler: &SchedulerOwnership,
        effects: &mut E,
    ) -> AdmittedLeaderboardRebuildStart<E::Error> {
        // an actor cannot replay its one read after initiation or terminalization
        if !matches!(self.state, AdmittedLeaderboardRebuildState::Ready) {
            return AdmittedLeaderboardRebuildStart::NotReady(self.phase());
        }
        let Some(token) = next_count_token() else {
            self.set_terminal(LeaseOutcome::Failed, None);
            return AdmittedLeaderboardRebuildStart::GenerationExhausted;
        };
        let started = self.run.start_new_effect(scheduler, || {
            effects.start_count(
                token,
                LeaderboardRebuildPredicate::SubjectNotEqualEmptyString,
            )
        });
        // failure to hand off the query is terminal and never retried
        match started {
            Err(source) => {
                self.set_terminal(LeaseOutcome::Failed, None);
                AdmittedLeaderboardRebuildStart::EffectAdmissionFailed(source)
            }
            Ok(Err(source)) => {
                self.set_terminal(LeaseOutcome::Failed, None);
                AdmittedLeaderboardRebuildStart::StartFailed(source)
            }
            Ok(Ok(())) => {
                self.state = AdmittedLeaderboardRebuildState::Pending(token);
                AdmittedLeaderboardRebuildStart::Started(token)
            }
        }
    }

    /// observe one exact query callback without starting another external effect.
    pub fn observe_count<E>(
        &mut self,
        scheduler: &SchedulerOwnership,
        token: AdmittedLeaderboardRebuildCountToken,
        outcome: Result<u64, E>,
    ) -> AdmittedLeaderboardRebuildObservation<E> {
        let prior = core::mem::replace(
            &mut self.state,
            AdmittedLeaderboardRebuildState::Terminal {
                detached: None,
                outcome: LeaseOutcome::Failed,
            },
        );
        match prior {
            AdmittedLeaderboardRebuildState::Pending(expected) if expected == token => {
                // validation starts no new I/O and prevents stale success publication
                if let Err(source) = self.run.start_new_effect(scheduler, || ()) {
                    self.set_terminal(LeaseOutcome::Failed, None);
                    return AdmittedLeaderboardRebuildObservation::AuthorityLost {
                        outcome,
                        source,
                        token,
                    };
                }
                let lease_outcome = if outcome.is_ok() {
                    LeaseOutcome::Succeeded
                } else {
                    LeaseOutcome::Failed
                };
                self.set_terminal(lease_outcome, None);
                AdmittedLeaderboardRebuildObservation::Observed { outcome, token }
            }
            AdmittedLeaderboardRebuildState::Terminal {
                detached: Some(expected),
                outcome: terminal_outcome,
            } if expected == token => {
                // a lost run observes the handed-off read but can never regain success
                self.set_terminal(terminal_outcome, None);
                AdmittedLeaderboardRebuildObservation::DetachedObserved { outcome, token }
            }
            state => {
                self.state = state;
                AdmittedLeaderboardRebuildObservation::Rejected { outcome, token }
            }
        }
    }

    /// revalidate a pending owner while retaining a handed-off read for later observation.
    pub fn observe_owner(
        &mut self,
        scheduler: &SchedulerOwnership,
    ) -> AdmittedLeaderboardRebuildOwnerObservation {
        // only a pending callback can transition into detached observation custody
        if !matches!(self.state, AdmittedLeaderboardRebuildState::Pending(_)) {
            return AdmittedLeaderboardRebuildOwnerObservation::NotPending(self.phase());
        }
        match self.run.start_new_effect(scheduler, || ()) {
            Ok(()) => AdmittedLeaderboardRebuildOwnerObservation::Current,
            Err(source) => {
                self.detach_after_loss();
                AdmittedLeaderboardRebuildOwnerObservation::Lost(source)
            }
        }
    }

    /// transfer finish custody only after the handed-off query callback is observed.
    pub fn into_terminal(self) -> AdmittedLeaderboardRebuildTerminalTransition {
        match self.state {
            AdmittedLeaderboardRebuildState::Terminal {
                detached: None,
                outcome,
            } => AdmittedLeaderboardRebuildTerminalTransition::Ready(
                CompletedAdmittedLeaderboardRebuild {
                    outcome,
                    run: self.run,
                },
            ),
            AdmittedLeaderboardRebuildState::Ready
            | AdmittedLeaderboardRebuildState::Pending(_)
            | AdmittedLeaderboardRebuildState::Terminal {
                detached: Some(_), ..
            } => AdmittedLeaderboardRebuildTerminalTransition::Pending(self),
        }
    }

    /// preserve an initiated read while permanently downgrading the run to failure.
    fn detach_after_loss(&mut self) {
        let prior = core::mem::replace(
            &mut self.state,
            AdmittedLeaderboardRebuildState::Terminal {
                detached: None,
                outcome: LeaseOutcome::Failed,
            },
        );
        // only the pending state owns an already-started callback token
        let detached = match prior {
            AdmittedLeaderboardRebuildState::Pending(token) => Some(token),
            AdmittedLeaderboardRebuildState::Terminal { detached, .. } => detached,
            AdmittedLeaderboardRebuildState::Ready => None,
        };
        self.set_terminal(LeaseOutcome::Failed, detached);
    }

    /// stop heartbeat and effect admission before publishing terminal custody.
    fn set_terminal(
        &mut self,
        outcome: LeaseOutcome,
        detached: Option<AdmittedLeaderboardRebuildCountToken>,
    ) {
        self.run.stop_heartbeat();
        self.state = AdmittedLeaderboardRebuildState::Terminal { detached, outcome };
    }
}

/// report the only possible start dispositions without exposing lease tokens.
#[derive(Debug, Eq, PartialEq)]
pub enum AdmittedLeaderboardRebuildStart<E> {
    Started(AdmittedLeaderboardRebuildCountToken),
    EffectAdmissionFailed(AdminOperationEffectAdmissionError),
    StartFailed(E),
    GenerationExhausted,
    NotReady(AdmittedLeaderboardRebuildPhase),
}

/// preserve every callback value even when authority or identity rejects it.
#[derive(Debug, Eq, PartialEq)]
pub enum AdmittedLeaderboardRebuildObservation<E> {
    Observed {
        outcome: Result<u64, E>,
        token: AdmittedLeaderboardRebuildCountToken,
    },
    DetachedObserved {
        outcome: Result<u64, E>,
        token: AdmittedLeaderboardRebuildCountToken,
    },
    AuthorityLost {
        outcome: Result<u64, E>,
        source: AdminOperationEffectAdmissionError,
        token: AdmittedLeaderboardRebuildCountToken,
    },
    Rejected {
        outcome: Result<u64, E>,
        token: AdmittedLeaderboardRebuildCountToken,
    },
}

/// report proactive owner validation without cancelling a handed-off query.
#[derive(Debug, Eq, PartialEq)]
pub enum AdmittedLeaderboardRebuildOwnerObservation {
    Current,
    Lost(AdminOperationEffectAdmissionError),
    NotPending(AdmittedLeaderboardRebuildPhase),
}

/// preserve pending callback custody or expose the stopped original run.
#[must_use = "pending leaderboard custody cannot be finished"]
pub enum AdmittedLeaderboardRebuildTerminalTransition {
    Ready(CompletedAdmittedLeaderboardRebuild),
    Pending(AdmittedLeaderboardRebuildBody),
}

/// retain the original stopped controller through token-fenced terminalization.
#[must_use = "completed leaderboard custody still requires token-fenced finish"]
pub struct CompletedAdmittedLeaderboardRebuild {
    outcome: LeaseOutcome,
    run: AdminOperationRun,
}

impl CompletedAdmittedLeaderboardRebuild {
    /// report the conservative lease outcome selected by query observation.
    pub const fn outcome(&self) -> LeaseOutcome {
        self.outcome
    }

    /// observe a late issued heartbeat and downgrade any prior success on loss.
    pub fn observe_renewal<I, D>(
        &mut self,
        receipt: AdminOperationRenewalReceipt<I, D>,
    ) -> Result<AdminOperationRenewalOutcome<I, D>, AdminOperationRenewalObservationError> {
        let observed = self.run.observe_renewal(receipt);
        // a stale success decision cannot survive unconfirmed lease renewal
        if matches!(&observed, Ok(AdminOperationRenewalOutcome::Lost(_))) {
            self.outcome = LeaseOutcome::Failed;
        }
        observed
    }

    /// finish only the original physical row and token after all joins settle.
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

/// allocate one process-unique callback generation without wrapping into stale identity.
fn next_count_token() -> Option<AdmittedLeaderboardRebuildCountToken> {
    NEXT_LEADERBOARD_REBUILD_GENERATION
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |generation| {
            generation.checked_add(1)
        })
        .ok()
        .map(|generation| AdmittedLeaderboardRebuildCountToken { generation })
}
