//! Demand-event refresh scheduling and the sports/school Promise-all barrier.

use super::schedule::{DailyCadence, TimeZone};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_DEMAND_EVENT_CONTEXT: AtomicU64 = AtomicU64::new(1);

pub const DEMAND_EVENT_ADMIN_OPERATION: &str = "demand-events-refresh";
pub const DEMAND_EVENT_DEFERRED_STARTUP_DELAY_MS: i64 = 60_000;
pub const DEMAND_EVENT_LEASE_MS: i64 = 15 * 60 * 1_000;
pub const DEMAND_EVENT_LEASE_RENEWAL_MS: i64 = DEMAND_EVENT_LEASE_MS / 2;

/// Preserve the two scheduler registrations without creating a timer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DemandEventRefreshPolicy {
    pub daily: DailyCadence,
    pub deferred_startup_delay_ms: i64,
    pub deferred_timer_tracked: bool,
    pub deferred_timer_unref: bool,
    pub lease_ms: i64,
    pub lease_renewal_ms: i64,
    pub retry: &'static str,
}

pub const DEMAND_EVENT_REFRESH_POLICY: DemandEventRefreshPolicy = DemandEventRefreshPolicy {
    daily: DailyCadence {
        hour: 4,
        minute: 20,
        second: 0,
        time_zone: TimeZone::ServerLocal,
    },
    deferred_startup_delay_ms: DEMAND_EVENT_DEFERRED_STARTUP_DELAY_MS,
    deferred_timer_tracked: true,
    deferred_timer_unref: true,
    lease_ms: DEMAND_EVENT_LEASE_MS,
    lease_renewal_ms: DEMAND_EVENT_LEASE_RENEWAL_MS,
    retry: "no automatic retry",
};

/// Identify one Promise-all branch without exposing provider or database data.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DemandEventRefreshBranch {
    MajorSports,
    SchoolBreaks,
}

/// Fence one callback to its exact process-local refresh generation and branch.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DemandEventRefreshToken {
    branch: DemandEventRefreshBranch,
    context: u64,
    generation: u64,
}

impl DemandEventRefreshToken {
    /// Expose the branch so an inert adapter can route its completion.
    pub const fn branch(self) -> DemandEventRefreshBranch {
        self.branch
    }

    /// Expose the generation so an adapter can correlate provider callbacks.
    pub const fn generation(self) -> u64 {
        self.generation
    }
}

/// Allocate monotonically increasing process-local refresh generations.
pub struct DemandEventRefreshState {
    context: u64,
    next_generation: u64,
}

impl DemandEventRefreshState {
    /// Construct state with a nonzero first generation.
    pub const fn new() -> Self {
        Self {
            context: 0,
            next_generation: 1,
        }
    }

    /// Allocate one generation for both branches of the same Promise-all call.
    fn next_generation(&mut self) -> u64 {
        // allocate one process-local actor identity without changing per-state generations
        if self.context == 0 {
            self.context = NEXT_DEMAND_EVENT_CONTEXT
                .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |next| {
                    next.checked_add(1)
                })
                .expect("demand-event context space exhausted");
        }
        let generation = self.next_generation;
        self.next_generation = self
            .next_generation
            .checked_add(1)
            .expect("demand-event refresh generation space exhausted");
        generation
    }
}

impl Default for DemandEventRefreshState {
    /// Preserve the same nonzero first generation as explicit construction.
    fn default() -> Self {
        Self::new()
    }
}

/// Start the existing verified sports coordinator and the school-break service.
pub trait DemandEventRefreshEffects {
    /// Start the major-sports promise through the differential-tested sports coordinator adapter.
    fn start_major_sports(&mut self, token: DemandEventRefreshToken);

    /// Start the school-break promise without waiting for the sports promise.
    fn start_school_breaks(&mut self, token: DemandEventRefreshToken);
}

/// Preserve the existing major-sports service result without event contents.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MajorSportsRefreshResult {
    pub events_written: usize,
}

/// Preserve the existing school-break service result without event contents.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SchoolBreakRefreshResult {
    pub events_written: usize,
    pub official_events: usize,
}

/// Report both successful service projections after the Promise-all barrier.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DemandEventRefreshResult {
    pub major_sports: MajorSportsRefreshResult,
    pub school_breaks: SchoolBreakRefreshResult,
}

/// Preserve successful side effects that completed before the first rejection.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct DemandEventRefreshPartialResult {
    pub major_sports: Option<MajorSportsRefreshResult>,
    pub school_breaks: Option<SchoolBreakRefreshResult>,
}

/// Return the first Promise-all rejection while the other branch remains uncancelled.
#[derive(Debug, Eq, PartialEq)]
pub struct DemandEventRefreshFailure<E> {
    pub branch: DemandEventRefreshBranch,
    pub cause: E,
    pub partial: DemandEventRefreshPartialResult,
    pub remaining_branches: usize,
}

/// Sanitize a branch that settled after the outer Promise-all already rejected.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DetachedDemandEventOutcome {
    Completed,
    Failed,
}

/// Report callback progress without pretending that Promise-all cancels sibling work.
#[derive(Debug, Eq, PartialEq)]
pub enum DemandEventRefreshProgress<E> {
    Ignored,
    Pending,
    Completed(DemandEventRefreshResult),
    Rejected(DemandEventRefreshFailure<E>),
    DetachedSettled {
        branch: DemandEventRefreshBranch,
        outcome: DetachedDemandEventOutcome,
        remaining_branches: usize,
    },
}

/// Own one two-branch Promise-all barrier until both callbacks have settled.
pub struct RunningDemandEventRefresh {
    context: u64,
    generation: u64,
    major_sports: Option<MajorSportsRefreshResult>,
    major_sports_pending: bool,
    rejected: bool,
    school_breaks: Option<SchoolBreakRefreshResult>,
    school_breaks_pending: bool,
}

impl RunningDemandEventRefresh {
    /// Return the exact sports token bound to this outer promise barrier.
    pub(super) const fn major_sports_token(&self) -> DemandEventRefreshToken {
        DemandEventRefreshToken {
            branch: DemandEventRefreshBranch::MajorSports,
            context: self.context,
            generation: self.generation,
        }
    }

    /// Return the exact school token bound to this outer promise barrier.
    pub(super) const fn school_break_token(&self) -> DemandEventRefreshToken {
        DemandEventRefreshToken {
            branch: DemandEventRefreshBranch::SchoolBreaks,
            context: self.context,
            generation: self.generation,
        }
    }

    /// Match the originating actor even after its sports branch becomes observation-only.
    #[allow(
        dead_code,
        reason = "held sports bridge has a separate composed checker"
    )]
    pub(super) fn owns_major_sports(&self, token: DemandEventRefreshToken) -> bool {
        token.context == self.context
            && token.generation == self.generation
            && token.branch == DemandEventRefreshBranch::MajorSports
    }

    /// Confirm that one exact actor token still owns the pending sports branch.
    #[allow(
        dead_code,
        reason = "held sports bridge has a separate composed checker"
    )]
    pub(super) fn has_pending_major_sports(&self, token: DemandEventRefreshToken) -> bool {
        self.owns_major_sports(token) && self.major_sports_pending
    }

    /// Match the originating actor even after its school branch becomes observation-only.
    pub(super) fn owns_school_breaks(&self, token: DemandEventRefreshToken) -> bool {
        token.context == self.context
            && token.generation == self.generation
            && token.branch == DemandEventRefreshBranch::SchoolBreaks
    }

    /// Confirm that one exact actor token still owns the pending school branch.
    pub(super) fn has_pending_school_breaks(&self, token: DemandEventRefreshToken) -> bool {
        self.owns_school_breaks(token) && self.school_breaks_pending
    }

    /// Accept the exact major-sports callback and preserve first-rejection behavior.
    pub fn complete_major_sports<E>(
        &mut self,
        token: DemandEventRefreshToken,
        outcome: Result<MajorSportsRefreshResult, E>,
    ) -> DemandEventRefreshProgress<E> {
        // stale, cross-branch and duplicate callbacks cannot mutate this barrier
        if token.context != self.context
            || token.generation != self.generation
            || token.branch != DemandEventRefreshBranch::MajorSports
            || !self.major_sports_pending
        {
            return DemandEventRefreshProgress::Ignored;
        }
        self.major_sports_pending = false;
        match outcome {
            Ok(result) => {
                self.major_sports = Some(result);
                self.finish_success(DemandEventRefreshBranch::MajorSports)
            }
            Err(cause) => self.finish_failure(DemandEventRefreshBranch::MajorSports, cause),
        }
    }

    /// Accept the exact school-break callback and preserve first-rejection behavior.
    pub fn complete_school_breaks<E>(
        &mut self,
        token: DemandEventRefreshToken,
        outcome: Result<SchoolBreakRefreshResult, E>,
    ) -> DemandEventRefreshProgress<E> {
        // stale, cross-branch and duplicate callbacks cannot mutate this barrier
        if token.context != self.context
            || token.generation != self.generation
            || token.branch != DemandEventRefreshBranch::SchoolBreaks
            || !self.school_breaks_pending
        {
            return DemandEventRefreshProgress::Ignored;
        }
        self.school_breaks_pending = false;
        match outcome {
            Ok(result) => {
                self.school_breaks = Some(result);
                self.finish_success(DemandEventRefreshBranch::SchoolBreaks)
            }
            Err(cause) => self.finish_failure(DemandEventRefreshBranch::SchoolBreaks, cause),
        }
    }

    /// Finish one successful branch or complete the still-live outer barrier.
    fn finish_success<E>(
        &mut self,
        branch: DemandEventRefreshBranch,
    ) -> DemandEventRefreshProgress<E> {
        // Promise-all no longer observes sibling completion after its first rejection
        if self.rejected {
            return DemandEventRefreshProgress::DetachedSettled {
                branch,
                outcome: DetachedDemandEventOutcome::Completed,
                remaining_branches: self.remaining_branches(),
            };
        }
        // the first successful branch leaves the Promise-all barrier pending
        if self.major_sports_pending || self.school_breaks_pending {
            return DemandEventRefreshProgress::Pending;
        }
        DemandEventRefreshProgress::Completed(DemandEventRefreshResult {
            major_sports: self
                .major_sports
                .expect("successful sports branch has a result"),
            school_breaks: self
                .school_breaks
                .expect("successful school-break branch has a result"),
        })
    }

    /// Reject on the first branch failure while leaving sibling work uncancelled.
    fn finish_failure<E>(
        &mut self,
        branch: DemandEventRefreshBranch,
        cause: E,
    ) -> DemandEventRefreshProgress<E> {
        // later failures settle under Promise-all's installed handler but cannot reject twice
        if self.rejected {
            return DemandEventRefreshProgress::DetachedSettled {
                branch,
                outcome: DetachedDemandEventOutcome::Failed,
                remaining_branches: self.remaining_branches(),
            };
        }
        self.rejected = true;
        DemandEventRefreshProgress::Rejected(DemandEventRefreshFailure {
            branch,
            cause,
            partial: DemandEventRefreshPartialResult {
                major_sports: self.major_sports,
                school_breaks: self.school_breaks,
            },
            remaining_branches: self.remaining_branches(),
        })
    }

    /// Count callbacks still able to finish after the current settlement.
    const fn remaining_branches(&self) -> usize {
        self.major_sports_pending as usize + self.school_breaks_pending as usize
    }
}

/// Start both source-order services before waiting for either callback.
pub fn start_demand_event_refresh<E: DemandEventRefreshEffects>(
    state: &mut DemandEventRefreshState,
    effects: &mut E,
) -> RunningDemandEventRefresh {
    let generation = state.next_generation();
    let major_sports = DemandEventRefreshToken {
        branch: DemandEventRefreshBranch::MajorSports,
        context: state.context,
        generation,
    };
    let school_breaks = DemandEventRefreshToken {
        branch: DemandEventRefreshBranch::SchoolBreaks,
        context: state.context,
        generation,
    };
    let running = RunningDemandEventRefresh {
        context: state.context,
        generation,
        major_sports: None,
        major_sports_pending: true,
        rejected: false,
        school_breaks: None,
        school_breaks_pending: true,
    };
    // array element evaluation calls sports before school, then Promise.all waits on both
    effects.start_major_sports(major_sports);
    effects.start_school_breaks(school_breaks);
    running
}

#[cfg(test)]
mod tests {
    use super::*;

    const ADMIN_SOURCE: &str = include_str!("../../../server/lib/admin/operations.ts");
    const CANONICAL_OPERATIONS: &str =
        include_str!("../../../shared/contracts/backendOperations.ts");
    const SERVER_SOURCE: &str = include_str!("../../../server/server.ts");
    const SPORTS_COORDINATOR: &str = include_str!("../../spikes/sports_schedule.rs");

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    enum Call {
        Sports(DemandEventRefreshToken),
        School(DemandEventRefreshToken),
    }

    #[derive(Default)]
    struct FakeEffects {
        calls: Vec<Call>,
    }

    impl DemandEventRefreshEffects for FakeEffects {
        /// Record the major-sports coordinator start without provider I/O.
        fn start_major_sports(&mut self, token: DemandEventRefreshToken) {
            self.calls.push(Call::Sports(token));
        }

        /// Record the school-break service start without provider I/O.
        fn start_school_breaks(&mut self, token: DemandEventRefreshToken) {
            self.calls.push(Call::School(token));
        }
    }

    /// Start one inert run and return its exact branch tokens.
    fn started() -> (
        RunningDemandEventRefresh,
        DemandEventRefreshToken,
        DemandEventRefreshToken,
    ) {
        let mut state = DemandEventRefreshState::new();
        let mut effects = FakeEffects::default();
        let running = start_demand_event_refresh(&mut state, &mut effects);
        let [Call::Sports(sports), Call::School(school)] = effects.calls.as_slice() else {
            panic!("both branches start once in source order");
        };
        (running, *sports, *school)
    }

    /// Bind cadence, registry lease and Promise-all composition to current sources.
    #[test]
    fn policy_and_composition_match_current_sources() {
        assert!(ADMIN_SOURCE.contains(
            "await Promise.all([updateMajorSportsEvents(), updateSchoolBreakEvents()]);"
        ));
        assert!(SERVER_SOURCE.contains(
            "deferStartupMaintenance(\"demand events\", () =>\n    runOperationInBackground(\"demand-events-refresh\")"
        ));
        assert!(SERVER_SOURCE.contains("{ hour: 4, minute: 20, second: 0 }"));
        assert!(SERVER_SOURCE.contains("const STARTUP_MAINTENANCE_DELAY_MS = 60_000;"));
        assert!(SERVER_SOURCE.contains("timeout.unref();"));
        assert!(SERVER_SOURCE.contains("serverBackgroundRegistry.trackTimer(timeout);"));
        assert!(CANONICAL_OPERATIONS.contains("id: \"job.demand-events-refresh\""));
        assert!(CANONICAL_OPERATIONS.contains(
            "15-minute registry lease with 7.5-minute heartbeat and token-conditional final update"
        ));
        assert!(CANONICAL_OPERATIONS.contains("retry: \"no automatic retry\""));
        assert_eq!(DEMAND_EVENT_REFRESH_POLICY.daily.hour, 4);
        assert_eq!(DEMAND_EVENT_REFRESH_POLICY.daily.minute, 20);
        assert_eq!(
            DEMAND_EVENT_REFRESH_POLICY.daily.time_zone,
            TimeZone::ServerLocal
        );
        assert_eq!(DEMAND_EVENT_REFRESH_POLICY.lease_ms, 900_000);
        assert_eq!(DEMAND_EVENT_REFRESH_POLICY.lease_renewal_ms, 450_000);
    }

    /// Keep provider normalization in the existing differential-tested sports state machine.
    #[test]
    fn major_sports_effect_targets_the_existing_verified_coordinator() {
        assert!(SPORTS_COORDINATOR.contains("pub struct Job<'a>"));
        assert!(SPORTS_COORDINATOR.contains("pub enum Action<'a>"));
        assert!(SPORTS_COORDINATOR.contains("Self::Mlb => f.write_str(\"mlb\")"));
        assert!(SPORTS_COORDINATOR.contains("Self::Espn { team, year }"));
        assert!(SPORTS_COORDINATOR.contains("Persist(&'a [Row])"));
    }

    /// Start sports then school immediately with one shared generation.
    #[test]
    fn start_matches_array_evaluation_before_the_promise_barrier() {
        let mut state = DemandEventRefreshState::new();
        let mut effects = FakeEffects::default();
        let _running = start_demand_event_refresh(&mut state, &mut effects);
        let [Call::Sports(sports), Call::School(school)] = effects.calls.as_slice() else {
            panic!("both branches start once in source order");
        };
        assert_eq!(sports.branch(), DemandEventRefreshBranch::MajorSports);
        assert_eq!(school.branch(), DemandEventRefreshBranch::SchoolBreaks);
        assert_eq!(sports.generation(), school.generation());
        assert_eq!(sports.generation(), 1);
    }

    /// Resolve only after both service promises succeed and retain their exact counts.
    #[test]
    fn success_waits_for_both_services() {
        let (mut running, sports, school) = started();
        assert_eq!(
            running.complete_school_breaks(
                school,
                Ok::<_, &'static str>(SchoolBreakRefreshResult {
                    events_written: 8,
                    official_events: 5,
                })
            ),
            DemandEventRefreshProgress::Pending
        );
        assert_eq!(
            running.complete_major_sports(
                sports,
                Ok::<_, &'static str>(MajorSportsRefreshResult { events_written: 12 })
            ),
            DemandEventRefreshProgress::Completed(DemandEventRefreshResult {
                major_sports: MajorSportsRefreshResult { events_written: 12 },
                school_breaks: SchoolBreakRefreshResult {
                    events_written: 8,
                    official_events: 5,
                },
            })
        );
    }

    /// Reject immediately but allow the already-started sibling to settle detached.
    #[test]
    fn first_failure_does_not_cancel_the_other_branch() {
        let (mut running, sports, school) = started();
        assert_eq!(
            running.complete_major_sports(sports, Err("mlb unavailable")),
            DemandEventRefreshProgress::Rejected(DemandEventRefreshFailure {
                branch: DemandEventRefreshBranch::MajorSports,
                cause: "mlb unavailable",
                partial: DemandEventRefreshPartialResult::default(),
                remaining_branches: 1,
            })
        );
        assert_eq!(
            running.complete_school_breaks(
                school,
                Ok::<_, &'static str>(SchoolBreakRefreshResult {
                    events_written: 4,
                    official_events: 2,
                })
            ),
            DemandEventRefreshProgress::DetachedSettled {
                branch: DemandEventRefreshBranch::SchoolBreaks,
                outcome: DetachedDemandEventOutcome::Completed,
                remaining_branches: 0,
            }
        );
    }

    /// Preserve a completed sports write when school breaks reject second.
    #[test]
    fn second_failure_reports_already_committed_partial_effects() {
        let (mut running, sports, school) = started();
        let sports_result = MajorSportsRefreshResult { events_written: 9 };
        assert_eq!(
            running.complete_major_sports(sports, Ok::<_, &'static str>(sports_result)),
            DemandEventRefreshProgress::Pending
        );
        assert_eq!(
            running.complete_school_breaks(school, Err("school parse failed")),
            DemandEventRefreshProgress::Rejected(DemandEventRefreshFailure {
                branch: DemandEventRefreshBranch::SchoolBreaks,
                cause: "school parse failed",
                partial: DemandEventRefreshPartialResult {
                    major_sports: Some(sports_result),
                    school_breaks: None,
                },
                remaining_branches: 0,
            })
        );
    }

    /// Ignore duplicated, stale and cross-branch callbacks without moving the barrier.
    #[test]
    fn callback_tokens_are_generation_and_branch_fenced() {
        let (mut running, sports, school) = started();
        let stale = DemandEventRefreshToken {
            branch: DemandEventRefreshBranch::MajorSports,
            context: sports.context,
            generation: sports.generation() + 1,
        };
        assert_eq!(
            running.complete_major_sports(
                stale,
                Ok::<_, &'static str>(MajorSportsRefreshResult { events_written: 99 })
            ),
            DemandEventRefreshProgress::Ignored
        );
        assert_eq!(
            running.complete_major_sports(
                school,
                Ok::<_, &'static str>(MajorSportsRefreshResult { events_written: 99 })
            ),
            DemandEventRefreshProgress::Ignored
        );
        assert_eq!(
            running.complete_major_sports(
                sports,
                Ok::<_, &'static str>(MajorSportsRefreshResult { events_written: 1 })
            ),
            DemandEventRefreshProgress::Pending
        );
        assert_eq!(
            running.complete_major_sports(
                sports,
                Ok::<_, &'static str>(MajorSportsRefreshResult { events_written: 2 })
            ),
            DemandEventRefreshProgress::Ignored
        );
    }
}
