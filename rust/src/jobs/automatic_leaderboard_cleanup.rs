//! Failure-isolated automatic leaderboard cleanup and its two timer policies.

use super::ownership::{AdmissionError, AdmissionTicket, SchedulerOwnership};
use super::schedule::{DailyCadence, TimeZone};

pub const AUTOMATIC_LEADERBOARD_CLEANUP_STARTUP_DELAY_MS: u64 = 60_000;

/// Preserve the deferred startup timer's lifecycle behavior without starting a timer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DeferredStartupPolicy {
    pub delay_ms: u64,
    pub fired_task_tracked: bool,
    pub timer_tracked: bool,
    pub timer_unref: bool,
}

/// Preserve the daily scheduler callback's lifecycle behavior without registering a job.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DailyCleanupPolicy {
    pub cadence: DailyCadence,
    pub callback_tracked: bool,
    pub scheduled_job_tracked: bool,
}

/// Preserve current job and invocation metadata without inventing a universal lease.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AutomaticLeaderboardCleanupJob {
    pub daily: DailyCleanupPolicy,
    pub entrypoint_selector: &'static str,
    pub invocation_mode: &'static str,
    pub job_id: &'static str,
    pub lease: &'static str,
    pub notifications: &'static str,
    pub retry: &'static str,
    pub shutdown: &'static str,
    pub startup: DeferredStartupPolicy,
}

pub const AUTOMATIC_LEADERBOARD_CLEANUP: AutomaticLeaderboardCleanupJob =
    AutomaticLeaderboardCleanupJob {
        daily: DailyCleanupPolicy {
            cadence: DailyCadence {
                hour: 3,
                minute: 30,
                second: 0,
                time_zone: TimeZone::ServerLocal,
            },
            callback_tracked: true,
            scheduled_job_tracked: true,
        },
        entrypoint_selector: "production-entrypoint",
        invocation_mode: "always",
        job_id: "job.automatic-leaderboard-cleanup",
        lease: "no universal registry lease",
        notifications: "none",
        retry: "no automatic retry",
        shutdown: "daily callback tracked; fired deferred-startup promise is not tracked",
        startup: DeferredStartupPolicy {
            delay_ms: AUTOMATIC_LEADERBOARD_CLEANUP_STARTUP_DELAY_MS,
            fired_task_tracked: false,
            timer_tracked: true,
            timer_unref: true,
        },
    };

/// Identify which already-registered invocation admitted this run.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AutomaticLeaderboardCleanupInvocation {
    DeferredStartup,
    DailySchedule,
}

/// Keep each owning cleanup implementation behind one fakeable orchestration boundary.
pub trait AutomaticLeaderboardCleanupEffects {
    type Error;

    /// Prune expired candidate receipts in the owning service transaction.
    fn cleanup_receipts(&mut self) -> Result<u64, Self::Error>;

    /// Remove eligible enrollments after receipt cleanup has returned.
    fn cleanup_enrollments(&mut self) -> Result<u64, Self::Error>;

    /// Remove retained terminal configurations after enrollment cleanup has returned.
    fn cleanup_configs(&mut self) -> Result<u64, Self::Error>;
}

/// Reduce one cleanup result to the two public telemetry outcomes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AutomaticLeaderboardCleanupOutcome {
    Completed,
    Failed,
}

/// Preserve the fixed count and outcome projection for one independent step.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AutomaticLeaderboardCleanupStepResult {
    pub count: u64,
    pub outcome: AutomaticLeaderboardCleanupOutcome,
}

/// Preserve the current result object field ordering and step projections.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AutomaticLeaderboardCleanupResult {
    pub configs: AutomaticLeaderboardCleanupStepResult,
    pub enrollments: AutomaticLeaderboardCleanupStepResult,
    pub receipts: AutomaticLeaderboardCleanupStepResult,
}

/// Expose only the fixed sanitized fields sent to the current info log.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AutomaticLeaderboardCleanupTelemetry {
    pub config_count: u64,
    pub config_outcome: AutomaticLeaderboardCleanupOutcome,
    pub enrollment_count: u64,
    pub enrollment_outcome: AutomaticLeaderboardCleanupOutcome,
    pub receipt_count: u64,
    pub receipt_outcome: AutomaticLeaderboardCleanupOutcome,
}

impl AutomaticLeaderboardCleanupResult {
    /// Project the result into telemetry without carrying any dependency error.
    pub const fn telemetry(self) -> AutomaticLeaderboardCleanupTelemetry {
        AutomaticLeaderboardCleanupTelemetry {
            config_count: self.configs.count,
            config_outcome: self.configs.outcome,
            enrollment_count: self.enrollments.count,
            enrollment_outcome: self.enrollments.outcome,
            receipt_count: self.receipts.count,
            receipt_outcome: self.receipts.outcome,
        }
    }
}

/// Bind a lifecycle invocation and admission ticket until the first effect starts.
#[derive(Debug, Eq, PartialEq)]
#[must_use = "an admitted automatic cleanup must execute or be intentionally discarded"]
pub struct PreparedAutomaticLeaderboardCleanup {
    invocation: AutomaticLeaderboardCleanupInvocation,
    ticket: AdmissionTicket,
}

impl PreparedAutomaticLeaderboardCleanup {
    /// Report which timer policy produced this admitted run.
    pub const fn invocation(&self) -> AutomaticLeaderboardCleanupInvocation {
        self.invocation
    }

    /// Revalidate immediately before receipts initiate the first database effect.
    pub fn execute<E: AutomaticLeaderboardCleanupEffects>(
        self,
        scheduler: &SchedulerOwnership,
        effects: &mut E,
    ) -> Result<AutomaticLeaderboardCleanupResult, AdmissionError> {
        // a lost, passive, stopped or newer scheduler cannot initiate receipt cleanup
        scheduler.validate(self.ticket)?;
        Ok(run_automatic_leaderboard_cleanup(effects))
    }
}

impl AutomaticLeaderboardCleanupJob {
    /// Admit either registered invocation without acquiring a nonexistent universal lease.
    pub fn admit(
        self,
        scheduler: &SchedulerOwnership,
        invocation: AutomaticLeaderboardCleanupInvocation,
    ) -> Result<PreparedAutomaticLeaderboardCleanup, AdmissionError> {
        scheduler
            .admit()
            .map(|ticket| PreparedAutomaticLeaderboardCleanup { invocation, ticket })
    }
}

/// Run receipts, enrollments, and configurations sequentially despite individual failures.
pub fn run_automatic_leaderboard_cleanup<E: AutomaticLeaderboardCleanupEffects>(
    effects: &mut E,
) -> AutomaticLeaderboardCleanupResult {
    let receipts = run_cleanup_step(|| effects.cleanup_receipts());
    let enrollments = run_cleanup_step(|| effects.cleanup_enrollments());
    let configs = run_cleanup_step(|| effects.cleanup_configs());
    AutomaticLeaderboardCleanupResult {
        configs,
        enrollments,
        receipts,
    }
}

/// Sanitize one dependency result before any later step or telemetry observes it.
fn run_cleanup_step<E>(
    task: impl FnOnce() -> Result<u64, E>,
) -> AutomaticLeaderboardCleanupStepResult {
    // discard private failures and continue with the exact fixed zero-count projection
    match task() {
        Ok(count) => AutomaticLeaderboardCleanupStepResult {
            count,
            outcome: AutomaticLeaderboardCleanupOutcome::Completed,
        },
        Err(_) => AutomaticLeaderboardCleanupStepResult {
            count: 0,
            outcome: AutomaticLeaderboardCleanupOutcome::Failed,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ownership::{OwnerEpoch, SchedulerState};

    const CANONICAL_OPERATIONS: &str =
        include_str!("../../../shared/contracts/backendOperations.ts");
    const EFFECTS_CONTRACT: &str = include_str!("../../../server/contracts/backendEffects.ts");
    const NODE_TEST: &str =
        include_str!("../../../tests/server/leaderboard-automatic-cleanup.test.ts");
    const SERVER_SOURCE: &str = include_str!("../../../server/server.ts");

    // prove startup and daily invocation policies remain distinct and source-bound
    #[test]
    fn timer_policies_match_canonical_and_current_sources() {
        assert!(CANONICAL_OPERATIONS.contains("id: \"job.automatic-leaderboard-cleanup\""));
        assert!(CANONICAL_OPERATIONS.contains(
            "no universal registry lease; steps run receipts, enrollments, then configs and reduce failures independently"
        ));
        assert!(
            CANONICAL_OPERATIONS
                .contains("daily callback tracked; fired deferred-startup promise is not tracked")
        );
        assert!(
            CANONICAL_OPERATIONS.contains(
                "cadence: \"60,000 ms after production-entrypoint startup; timer unref'd\""
            )
        );
        assert!(CANONICAL_OPERATIONS.contains("cadence: \"{ hour: 3, minute: 30, second: 0 }\""));
        assert!(SERVER_SOURCE.contains("const STARTUP_MAINTENANCE_DELAY_MS = 60_000;"));
        assert!(SERVER_SOURCE.contains("timeout.unref();"));
        assert!(SERVER_SOURCE.contains("serverBackgroundRegistry.trackTimer(timeout);"));
        assert!(SERVER_SOURCE.contains("{ hour: 3, minute: 30, second: 0 }"));
        assert!(
            SERVER_SOURCE.contains(
                "await serverBackgroundRegistry.runTask(runAutomaticLeaderboardCleanup);"
            )
        );
        assert_eq!(AUTOMATIC_LEADERBOARD_CLEANUP.startup.delay_ms, 60_000);
        assert_eq!(
            (
                AUTOMATIC_LEADERBOARD_CLEANUP.startup.timer_unref,
                AUTOMATIC_LEADERBOARD_CLEANUP.startup.timer_tracked,
                AUTOMATIC_LEADERBOARD_CLEANUP.startup.fired_task_tracked,
            ),
            (true, true, false)
        );
        assert_eq!(
            (
                AUTOMATIC_LEADERBOARD_CLEANUP.daily.scheduled_job_tracked,
                AUTOMATIC_LEADERBOARD_CLEANUP.daily.callback_tracked,
            ),
            (true, true)
        );
    }

    // prove the exact dependency order and fixed successful counts match the Node closure
    #[test]
    fn cleanup_runs_receipts_then_enrollments_then_configs() {
        let mut effects = FakeEffects::new([Ok(1), Ok(2), Ok(3)]);
        let result = run_automatic_leaderboard_cleanup(&mut effects);
        assert_eq!(
            effects.calls,
            vec![Step::Receipts, Step::Enrollments, Step::Configs]
        );
        assert_eq!(
            result,
            AutomaticLeaderboardCleanupResult {
                configs: completed(3),
                enrollments: completed(2),
                receipts: completed(1),
            }
        );
        assert!(SERVER_SOURCE.contains(
            "const receipts = await runAutomaticLeaderboardCleanupStep(\n    deps.cleanupReceipts\n  );"
        ));
        assert!(SERVER_SOURCE.contains(
            "const enrollments = await runAutomaticLeaderboardCleanupStep(\n    deps.cleanupEnrollments\n  );"
        ));
        assert!(SERVER_SOURCE.contains(
            "const configs = await runAutomaticLeaderboardCleanupStep(deps.cleanupConfigs);"
        ));
        assert!(
            NODE_TEST
                .contains("expect(order).toEqual([\"receipts\", \"enrollments\", \"configs\"]);")
        );
    }

    // prove all failure combinations continue later effects and sanitize failed counts
    #[test]
    fn every_individual_failure_combination_is_isolated() {
        let cases = [
            [true, true, true],
            [false, true, true],
            [true, false, true],
            [true, true, false],
            [false, false, true],
            [false, true, false],
            [true, false, false],
            [false, false, false],
        ];
        // cover the complete three-step success/failure truth table
        for successes in cases {
            let scripted = [
                scripted_result(successes[0], 11),
                scripted_result(successes[1], 22),
                scripted_result(successes[2], 33),
            ];
            let mut effects = FakeEffects::new(scripted);
            let result = run_automatic_leaderboard_cleanup(&mut effects);
            assert_eq!(
                effects.calls,
                vec![Step::Receipts, Step::Enrollments, Step::Configs]
            );
            assert_eq!(result.receipts, expected_step(successes[0], 11));
            assert_eq!(result.enrollments, expected_step(successes[1], 22));
            assert_eq!(result.configs, expected_step(successes[2], 33));
        }
    }

    // prove telemetry contains only fixed counts and outcomes, never dependency errors
    #[test]
    fn telemetry_projection_is_fixed_and_sanitized() {
        let private_error = "private cleanup database canary";
        let mut effects = FakeEffects::new([Err(private_error), Ok(2), Err(private_error)]);
        let telemetry = run_automatic_leaderboard_cleanup(&mut effects).telemetry();
        assert_eq!(
            telemetry,
            AutomaticLeaderboardCleanupTelemetry {
                config_count: 0,
                config_outcome: AutomaticLeaderboardCleanupOutcome::Failed,
                enrollment_count: 2,
                enrollment_outcome: AutomaticLeaderboardCleanupOutcome::Completed,
                receipt_count: 0,
                receipt_outcome: AutomaticLeaderboardCleanupOutcome::Failed,
            }
        );
        assert!(!format!("{telemetry:?}").contains(private_error));
        assert!(
            NODE_TEST
                .contains("expect(JSON.stringify(info.mock.calls)).not.toContain(privateError);")
        );
    }

    // prove scheduler loss before receipts prevents every cleanup effect
    #[test]
    fn lost_owner_closes_the_first_effect_boundary() {
        let mut scheduler = active_scheduler(70);
        let prepared = AUTOMATIC_LEADERBOARD_CLEANUP
            .admit(
                &scheduler,
                AutomaticLeaderboardCleanupInvocation::DeferredStartup,
            )
            .unwrap();
        scheduler.lose_owner(OwnerEpoch::new(70)).unwrap();
        let mut effects = FakeEffects::new([Ok(1), Ok(2), Ok(3)]);
        assert_eq!(
            prepared.execute(&scheduler, &mut effects),
            Err(AdmissionError::Closed(SchedulerState::SchedulerLost))
        );
        assert!(effects.calls.is_empty());
    }

    // prove passive readiness cannot admit either automatic cleanup invocation
    #[test]
    fn passive_scheduler_cannot_admit_cleanup() {
        let mut scheduler = SchedulerOwnership::booting();
        scheduler.mark_web_ready().unwrap();
        assert_eq!(
            AUTOMATIC_LEADERBOARD_CLEANUP.admit(
                &scheduler,
                AutomaticLeaderboardCleanupInvocation::DailySchedule,
            ),
            Err(AdmissionError::Closed(
                SchedulerState::WebReadySchedulerPassive
            ))
        );
    }

    // prove the inventory keeps this orchestration at the database and timer boundaries only
    #[test]
    fn effect_inventory_has_no_provider_or_registry_lease() {
        assert!(EFFECTS_CONTRACT.contains("\"job.automatic-leaderboard-cleanup\""));
        assert!(EFFECTS_CONTRACT.contains("effect.db.leaderboard-automatic-commit"));
        assert!(EFFECTS_CONTRACT.contains("effect.timer.scheduler"));
        assert_eq!(
            AUTOMATIC_LEADERBOARD_CLEANUP.lease,
            "no universal registry lease"
        );
        assert_eq!(AUTOMATIC_LEADERBOARD_CLEANUP.retry, "no automatic retry");
        assert_eq!(AUTOMATIC_LEADERBOARD_CLEANUP.notifications, "none");
    }

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    enum Step {
        Receipts,
        Enrollments,
        Configs,
    }

    #[derive(Debug)]
    struct FakeEffects {
        calls: Vec<Step>,
        scripted: [Result<u64, &'static str>; 3],
    }

    impl FakeEffects {
        /// Construct three independent fake database outcomes.
        const fn new(scripted: [Result<u64, &'static str>; 3]) -> Self {
            Self {
                calls: Vec::new(),
                scripted,
            }
        }
    }

    impl AutomaticLeaderboardCleanupEffects for FakeEffects {
        type Error = &'static str;

        /// Record the receipt boundary and return its scripted result.
        fn cleanup_receipts(&mut self) -> Result<u64, Self::Error> {
            self.calls.push(Step::Receipts);
            self.scripted[0]
        }

        /// Record the enrollment boundary and return its scripted result.
        fn cleanup_enrollments(&mut self) -> Result<u64, Self::Error> {
            self.calls.push(Step::Enrollments);
            self.scripted[1]
        }

        /// Record the configuration boundary and return its scripted result.
        fn cleanup_configs(&mut self) -> Result<u64, Self::Error> {
            self.calls.push(Step::Configs);
            self.scripted[2]
        }
    }

    /// Return the successful fixed projection used in expectations.
    const fn completed(count: u64) -> AutomaticLeaderboardCleanupStepResult {
        AutomaticLeaderboardCleanupStepResult {
            count,
            outcome: AutomaticLeaderboardCleanupOutcome::Completed,
        }
    }

    /// Build one fake result without exposing errors to the runner result.
    const fn scripted_result(success: bool, count: u64) -> Result<u64, &'static str> {
        // use a stable private marker only in the fake dependency error
        if success { Ok(count) } else { Err("private") }
    }

    /// Build the exact fixed projection for one truth-table cell.
    const fn expected_step(success: bool, count: u64) -> AutomaticLeaderboardCleanupStepResult {
        // failed steps always erase their dependency count
        if success {
            completed(count)
        } else {
            AutomaticLeaderboardCleanupStepResult {
                count: 0,
                outcome: AutomaticLeaderboardCleanupOutcome::Failed,
            }
        }
    }

    /// Construct an active scheduler with every lifecycle transition visible.
    fn active_scheduler(epoch: u64) -> SchedulerOwnership {
        let mut scheduler = SchedulerOwnership::booting();
        scheduler.mark_web_ready().unwrap();
        scheduler.activate(OwnerEpoch::new(epoch)).unwrap();
        scheduler
    }
}
