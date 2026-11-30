//! Manual leaderboard aggregate verification under the shared admin lease.

use super::admin_operation::{
    ADMIN_OPERATION_LEASE_MS, ADMIN_OPERATION_LEASE_RENEWAL_MS, AcquireDecision,
    AdminOperationLease, BusyLease, FinishError, LeaseGuard, LeaseOutcome, LeaseToken,
};
use super::ownership::OwnerEpoch;

pub const LEADERBOARD_REBUILD_LEASE_MS: i64 = ADMIN_OPERATION_LEASE_MS;
pub const LEADERBOARD_REBUILD_LEASE_RENEWAL_MS: i64 = ADMIN_OPERATION_LEASE_RENEWAL_MS;

/// Preserve the manual-only registry and owner-confirmation policy.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LeaderboardRebuildJob {
    pub admin_allowed: bool,
    pub confirmation_action: &'static str,
    pub confirmation_target: &'static str,
    pub description: &'static str,
    pub destructive: bool,
    pub job_id: &'static str,
    pub lease_ms: i64,
    pub lease_renewal_ms: i64,
    pub notifications: &'static str,
    pub registry_operation: &'static str,
    pub retry: &'static str,
    pub shutdown: &'static str,
    pub trigger: &'static str,
}

pub const LEADERBOARD_REBUILD: LeaderboardRebuildJob = LeaderboardRebuildJob {
    admin_allowed: true,
    confirmation_action: "run-operation",
    confirmation_target: "operation:leaderboard-rebuild",
    description: "Rebuilds leaderboard aggregates from retained check-in records.",
    destructive: false,
    job_id: "job.leaderboard-rebuild",
    lease_ms: LEADERBOARD_REBUILD_LEASE_MS,
    lease_renewal_ms: LEADERBOARD_REBUILD_LEASE_RENEWAL_MS,
    notifications: "none",
    registry_operation: "leaderboard-rebuild",
    retry: "manual only; no automatic retry",
    shutdown: "admin HTTP request lifetime; not registered in the background registry",
    trigger: "Manual only.",
};

/// Check the fixed dedicated route against the current admin-operation registry.
pub trait LeaderboardRebuildRegistry {
    /// Return whether the exact operation name remains admitted by the registry.
    fn is_admin_operation_name(&mut self, operation: &str) -> bool;
}

/// Deny the dedicated route when its fixed operation is no longer registered.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UnknownLeaderboardRebuildOperation;

/// Prove the dedicated route passed its exact registry-name guard.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdmittedLeaderboardRebuild {
    _private: (),
}

/// Name the only predicate evaluated by the current rebuild verification.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LeaderboardRebuildPredicate {
    SubjectNotEqualEmptyString,
}

/// Expose only the current read-only verification effect.
pub trait LeaderboardRebuildStore {
    type Error;

    /// Count retained check-ins whose subject is not the empty string.
    fn count_checkins(
        &mut self,
        predicate: LeaderboardRebuildPredicate,
    ) -> Result<u64, Self::Error>;
}

/// Hold the acquired token until the one verification query initiates.
#[derive(Debug, Eq, PartialEq)]
#[must_use = "an acquired leaderboard rebuild must execute or leave its lease to expire"]
pub struct PreparedLeaderboardRebuild {
    guard: LeaseGuard,
}

impl PreparedLeaderboardRebuild {
    /// Expose the token required by a durable persistence adapter.
    pub const fn token(&self) -> LeaseToken {
        self.guard.token()
    }

    /// Renew only the still-running row owned by the original token.
    pub fn renew(&self, lease: &mut AdminOperationLease, now_ms: i64) -> Result<i64, FinishError> {
        lease.renew(self.guard, now_ms)
    }

    /// Execute the single read-only verification outside the lease transaction.
    pub fn execute<S: LeaderboardRebuildStore>(
        self,
        store: &mut S,
    ) -> CompletedLeaderboardRebuild<S::Error> {
        let outcome = store
            .count_checkins(LeaderboardRebuildPredicate::SubjectNotEqualEmptyString)
            .map(|_| ());
        CompletedLeaderboardRebuild {
            guard: self.guard,
            outcome,
        }
    }
}

/// Preserve the verification outcome separately from its terminal lease write.
#[derive(Debug, Eq, PartialEq)]
#[must_use = "a completed leaderboard rebuild must receive a token-fenced terminal decision"]
pub struct CompletedLeaderboardRebuild<E> {
    guard: LeaseGuard,
    outcome: Result<(), E>,
}

impl<E> CompletedLeaderboardRebuild<E> {
    /// Finish through the original token without changing the verification result.
    pub fn finish(
        self,
        lease: &mut AdminOperationLease,
        now_ms: i64,
    ) -> (Result<(), E>, Result<(), FinishError>) {
        // the registry records a fixed success or sanitized failure for the query outcome
        let terminal = match &self.outcome {
            Ok(()) => LeaseOutcome::Succeeded,
            Err(_) => LeaseOutcome::Failed,
        };
        let fenced = lease.finish(self.guard, terminal, now_ms);
        (self.outcome, fenced)
    }
}

/// Return either effect custody or the unmodified live incumbent.
#[derive(Debug, Eq, PartialEq)]
#[must_use = "a started leaderboard rebuild must execute or intentionally remain busy"]
pub enum LeaderboardRebuildStart {
    Started(PreparedLeaderboardRebuild),
    Busy(BusyLease),
}

impl LeaderboardRebuildJob {
    /// Apply the dedicated route's fixed conditional registry admission.
    pub fn admit_dedicated_route<R: LeaderboardRebuildRegistry>(
        self,
        registry: &mut R,
    ) -> Result<AdmittedLeaderboardRebuild, UnknownLeaderboardRebuildOperation> {
        // the route returns 404 rather than acquiring a lease if the fixed name is unavailable
        if !registry.is_admin_operation_name(self.registry_operation) {
            return Err(UnknownLeaderboardRebuildOperation);
        }
        Ok(AdmittedLeaderboardRebuild { _private: () })
    }
}

impl AdmittedLeaderboardRebuild {
    /// Acquire the shared token-fenced lease without initiating the count query.
    pub fn start(
        self,
        lease: &mut AdminOperationLease,
        now_ms: i64,
        token: LeaseToken,
        request_epoch: OwnerEpoch,
    ) -> Result<LeaderboardRebuildStart, FinishError> {
        // the shared Rust lease carries a process-local epoch while durable safety remains token-based
        match lease.acquire(now_ms, token, request_epoch)? {
            AcquireDecision::Started(guard) => Ok(LeaderboardRebuildStart::Started(
                PreparedLeaderboardRebuild { guard },
            )),
            AcquireDecision::Busy(busy) => Ok(LeaderboardRebuildStart::Busy(busy)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::admin_operation::OperationStatus;

    const TOKEN: LeaseToken = LeaseToken([31; 16]);
    const REPLACEMENT_TOKEN: LeaseToken = LeaseToken([32; 16]);
    const ADMIN_SOURCE: &str = include_str!("../../../server/lib/admin/operations.ts");
    const CANONICAL_OPERATIONS: &str =
        include_str!("../../../shared/contracts/backendOperations.ts");
    const DEDICATED_ROUTE: &str =
        include_str!("../../../server/controllers/api/admin/leaderboards.ts");
    const MODERATION_SOURCE: &str =
        include_str!("../../../server/lib/admin/leaderboardModeration.ts");

    struct FakeRegistry {
        calls: Vec<String>,
        registered: bool,
    }

    impl LeaderboardRebuildRegistry for FakeRegistry {
        /// Record the exact operation lookup and return the configured answer.
        fn is_admin_operation_name(&mut self, operation: &str) -> bool {
            self.calls.push(operation.to_owned());
            self.registered
        }
    }

    struct FakeStore {
        calls: Vec<LeaderboardRebuildPredicate>,
        result: Result<u64, &'static str>,
    }

    impl LeaderboardRebuildStore for FakeStore {
        type Error = &'static str;

        /// Record the typed count predicate without opening a database.
        fn count_checkins(
            &mut self,
            predicate: LeaderboardRebuildPredicate,
        ) -> Result<u64, Self::Error> {
            self.calls.push(predicate);
            self.result
        }
    }

    /// Admit the exact fixed route operation for lease-focused tests.
    fn admitted() -> AdmittedLeaderboardRebuild {
        let mut registry = FakeRegistry {
            calls: vec![],
            registered: true,
        };
        LEADERBOARD_REBUILD
            .admit_dedicated_route(&mut registry)
            .unwrap()
    }

    /// Bind manual cadence, route policy and lease metadata to current sources.
    #[test]
    fn metadata_matches_canonical_registry_and_routes() {
        assert!(ADMIN_SOURCE.contains("\"leaderboard-rebuild\": {"));
        assert!(ADMIN_SOURCE.contains("trigger: \"Manual only.\""));
        assert!(ADMIN_SOURCE.contains("await rebuildLeaderboardAggregates();"));
        assert!(CANONICAL_OPERATIONS.contains("id: \"job.leaderboard-rebuild\""));
        assert!(CANONICAL_OPERATIONS.contains(
            "15-minute registry lease with 7.5-minute heartbeat and token-conditional final update"
        ));
        assert!(CANONICAL_OPERATIONS.contains("retry: \"manual only; no automatic retry\""));
        assert!(
            CANONICAL_OPERATIONS
                .contains("admin HTTP request lifetime; not registered in the background registry")
        );
        assert!(
            CANONICAL_OPERATIONS
                .contains("id: \"invoke.admin.leaderboard-rebuild-dedicated-route\"")
        );
        assert!(DEDICATED_ROUTE.contains("action: \"run-operation\""));
        assert!(DEDICATED_ROUTE.contains("getTarget: () => \"operation:leaderboard-rebuild\""));
        assert_eq!(LEADERBOARD_REBUILD.lease_ms, 900_000);
        assert_eq!(LEADERBOARD_REBUILD.lease_renewal_ms, 450_000);
        assert_eq!(LEADERBOARD_REBUILD.trigger, "Manual only.");
    }

    /// Deny the dedicated route before any lease or verification effect is available.
    #[test]
    fn missing_fixed_registry_operation_fails_closed() {
        let mut registry = FakeRegistry {
            calls: vec![],
            registered: false,
        };
        assert_eq!(
            LEADERBOARD_REBUILD.admit_dedicated_route(&mut registry),
            Err(UnknownLeaderboardRebuildOperation)
        );
        assert_eq!(registry.calls, vec!["leaderboard-rebuild"]);
        assert!(DEDICATED_ROUTE.contains(
            "if (!isAdminOperationName(\"leaderboard-rebuild\")) {\n      response.status(404)"
        ));
    }

    /// Acquire first, then execute exactly one nonempty-subject count outside the lease transaction.
    #[test]
    fn admitted_rebuild_runs_the_current_read_only_verification() {
        let mut lease = AdminOperationLease::idle();
        let LeaderboardRebuildStart::Started(prepared) = admitted()
            .start(&mut lease, 1_000, TOKEN, OwnerEpoch::new(71))
            .unwrap()
        else {
            panic!("idle operation row must start");
        };
        assert_eq!(prepared.token(), TOKEN);
        let mut store = FakeStore {
            calls: vec![],
            result: Ok(42),
        };
        let completed = prepared.execute(&mut store);
        assert_eq!(
            store.calls,
            vec![LeaderboardRebuildPredicate::SubjectNotEqualEmptyString]
        );
        assert_eq!(completed.finish(&mut lease, 1_100), (Ok(()), Ok(())));
        assert_eq!(lease.status, OperationStatus::Succeeded);
        assert!(MODERATION_SOURCE.contains(
            "await LeaderboardCheckin.count({ where: { subject: { [Op.ne]: \"\" } } });"
        ));
    }

    /// Keep the current rebuild a count-only verification instead of inventing aggregate writes.
    #[test]
    fn rebuild_source_has_no_inner_transaction_or_mutation() {
        let rebuild = MODERATION_SOURCE
            .split("export const rebuildLeaderboardAggregates")
            .nth(1)
            .expect("current rebuild function exists");
        assert!(rebuild.contains("LeaderboardCheckin.count"));
        assert!(!rebuild.contains("db.transaction"));
        assert!(!rebuild.contains(".create("));
        assert!(!rebuild.contains(".destroy("));
        assert!(!rebuild.contains(".update("));
        assert!(!rebuild.contains(".upsert("));
    }

    /// Return busy without constructing a verification effect handle or mutating the lease.
    #[test]
    fn live_incumbent_closes_rebuild_initiation() {
        let mut lease = AdminOperationLease::idle();
        let incumbent = lease
            .acquire(0, REPLACEMENT_TOKEN, OwnerEpoch::new(70))
            .unwrap();
        assert!(matches!(incumbent, AcquireDecision::Started(_)));
        let acquired = lease;
        assert!(matches!(
            admitted()
                .start(&mut lease, 1, TOKEN, OwnerEpoch::new(71))
                .unwrap(),
            LeaderboardRebuildStart::Busy(_)
        ));
        assert_eq!(lease, acquired);
        assert!(DEDICATED_ROUTE.contains("response.status(result.started ? 200 : 409)"));
    }

    /// Renew and finish only through the still-owned token.
    #[test]
    fn heartbeat_and_terminal_write_reuse_the_shared_fence() {
        let mut lease = AdminOperationLease::idle();
        let LeaderboardRebuildStart::Started(prepared) = admitted()
            .start(&mut lease, 0, TOKEN, OwnerEpoch::new(72))
            .unwrap()
        else {
            panic!("idle operation row must start");
        };
        assert_eq!(prepared.renew(&mut lease, 450_000), Ok(1_350_000));
        let mut store = FakeStore {
            calls: vec![],
            result: Ok(3),
        };
        let completed = prepared.execute(&mut store);
        let replacement = lease
            .acquire(1_350_000, REPLACEMENT_TOKEN, OwnerEpoch::new(73))
            .unwrap();
        assert!(matches!(replacement, AcquireDecision::Started(_)));
        let replaced = lease;
        assert_eq!(
            completed.finish(&mut lease, 1_350_001),
            (Ok(()), Err(FinishError::FenceLost))
        );
        assert_eq!(lease, replaced);
    }

    /// Map a failed count to failed terminal status without retry or a second query.
    #[test]
    fn verification_failure_finishes_once_as_failed() {
        let mut lease = AdminOperationLease::idle();
        let LeaderboardRebuildStart::Started(prepared) = admitted()
            .start(&mut lease, 0, TOKEN, OwnerEpoch::new(74))
            .unwrap()
        else {
            panic!("idle operation row must start");
        };
        let mut store = FakeStore {
            calls: vec![],
            result: Err("count unavailable"),
        };
        let completed = prepared.execute(&mut store);
        assert_eq!(
            completed.finish(&mut lease, 2),
            (Err("count unavailable"), Ok(()))
        );
        assert_eq!(store.calls.len(), 1);
        assert_eq!(lease.status, OperationStatus::Failed);
    }
}
