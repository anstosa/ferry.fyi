//! Direct bounded cleanup for expired anonymous ad measurement exposures.

use super::ownership::{AdmissionError, AdmissionTicket, SchedulerOwnership};
use super::schedule::{HourlyCadence, TimeZone};

pub const AD_EXPOSURE_CLEANUP_BATCH_SIZE: u32 = 5_000;
pub const AD_EXPOSURE_CLEANUP_MAX_BATCHES: u8 = 20;

/// Preserve the direct scheduler metadata without inventing a registry lease.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdExposureCleanupJob {
    pub cadence: HourlyCadence,
    pub entrypoint_selector: &'static str,
    pub invocation_mode: &'static str,
    pub job_id: &'static str,
    pub lease: &'static str,
    pub notifications: &'static str,
    pub retry: &'static str,
    pub shutdown: &'static str,
}

pub const AD_EXPOSURE_CLEANUP: AdExposureCleanupJob = AdExposureCleanupJob {
    cadence: HourlyCadence {
        minute: 45,
        second: 0,
        time_zone: TimeZone::ServerLocal,
    },
    entrypoint_selector: "production-entrypoint",
    invocation_mode: "always",
    job_id: "job.ad-exposure-cleanup",
    lease: "no universal registry lease",
    notifications: "none",
    retry: "up to twenty sequential batches of 5,000 per hourly callback; callback failures are logged, not retried",
    shutdown: "tracked by BackgroundRegistry",
};

/// Keep the single-statement database effect behind a fakeable boundary.
pub trait AdExposureCleanupStore {
    type Error;

    /// Delete one oldest-first batch using the database statement's current `NOW()`.
    fn delete_expired_batch(&mut self, limit: u32) -> Result<u32, Self::Error>;
}

/// Report bounded work without exposing anonymous token hashes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdExposureCleanupResult {
    pub batches: u8,
    pub deleted: u64,
    pub exhausted_batch_budget: bool,
}

/// Stop on the first failed statement without claiming its commit outcome.
#[derive(Debug, Eq, PartialEq)]
pub struct AdExposureCleanupStoreError<E> {
    pub batch_index: u8,
    pub deleted_before_failure: u64,
    pub source: E,
}

/// Retain the scheduler epoch between callback admission and database initiation.
#[derive(Debug, Eq, PartialEq)]
#[must_use = "an admitted direct cleanup must execute or be intentionally discarded"]
pub struct PreparedAdExposureCleanup {
    ticket: AdmissionTicket,
}

impl PreparedAdExposureCleanup {
    /// Revalidate immediately before the first cleanup statement.
    pub fn execute<S: AdExposureCleanupStore>(
        self,
        scheduler: &SchedulerOwnership,
        store: &mut S,
    ) -> Result<AdExposureCleanupResult, AdExposureCleanupExecutionError<S::Error>> {
        // a stopped, lost, passive or newer owner must not initiate direct cleanup
        scheduler
            .validate(self.ticket)
            .map_err(AdExposureCleanupExecutionError::Admission)?;
        run_ad_exposure_cleanup(store).map_err(AdExposureCleanupExecutionError::Store)
    }
}

/// Keep admission failures distinct from statement failures for scheduler logging.
#[derive(Debug, Eq, PartialEq)]
pub enum AdExposureCleanupExecutionError<E> {
    Admission(AdmissionError),
    Store(AdExposureCleanupStoreError<E>),
}

impl AdExposureCleanupJob {
    /// Admit one direct callback without acquiring an admin-operation lease.
    pub fn admit(
        self,
        scheduler: &SchedulerOwnership,
    ) -> Result<PreparedAdExposureCleanup, AdmissionError> {
        scheduler
            .admit()
            .map(|ticket| PreparedAdExposureCleanup { ticket })
    }
}

/// Run at most twenty sequential autocommit cleanup statements.
pub fn run_ad_exposure_cleanup<S: AdExposureCleanupStore>(
    store: &mut S,
) -> Result<AdExposureCleanupResult, AdExposureCleanupStoreError<S::Error>> {
    let mut deleted = 0_u64;
    // keep the direct callback bounded to its current twenty sequential statements
    for batch_index in 0..AD_EXPOSURE_CLEANUP_MAX_BATCHES {
        let deleted_in_batch = store
            .delete_expired_batch(AD_EXPOSURE_CLEANUP_BATCH_SIZE)
            .map_err(|source| AdExposureCleanupStoreError {
                batch_index,
                deleted_before_failure: deleted,
                source,
            })?;
        deleted += u64::from(deleted_in_batch);
        // the first partial result proves this callback reached its current expiry edge
        if deleted_in_batch < AD_EXPOSURE_CLEANUP_BATCH_SIZE {
            return Ok(AdExposureCleanupResult {
                batches: batch_index + 1,
                deleted,
                exhausted_batch_budget: false,
            });
        }
    }
    Ok(AdExposureCleanupResult {
        batches: AD_EXPOSURE_CLEANUP_MAX_BATCHES,
        deleted,
        exhausted_batch_budget: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ownership::{OwnerEpoch, SchedulerState};

    const CANONICAL_OPERATIONS: &str =
        include_str!("../../../shared/contracts/backendOperations.ts");
    const EFFECTS: &str = include_str!("../../../server/contracts/backendEffects.ts");
    const SERVER_SOURCE: &str = include_str!("../../../server/server.ts");
    const TRACKING_SOURCE: &str = include_str!("../../../server/services/public/adTracking.ts");

    // prove the direct job preserves cadence, batching, lease absence and shutdown policy
    #[test]
    fn metadata_matches_canonical_and_current_sources() {
        assert!(CANONICAL_OPERATIONS.contains("id: \"job.ad-exposure-cleanup\""));
        assert!(CANONICAL_OPERATIONS.contains("lease: \"no universal registry lease\""));
        assert!(CANONICAL_OPERATIONS.contains("notifications: \"none\""));
        assert!(CANONICAL_OPERATIONS.contains("shutdown: \"tracked by BackgroundRegistry\""));
        assert!(CANONICAL_OPERATIONS.contains("cadence: \"{ minute: 45, second: 0 }\""));
        assert!(CANONICAL_OPERATIONS.contains("timezone: \"server local time\""));
        assert!(CANONICAL_OPERATIONS.contains("entrypointSelector: \"production-entrypoint\""));
        assert!(CANONICAL_OPERATIONS.contains("mode: \"always\""));
        assert!(CANONICAL_OPERATIONS.contains(
            "up to twenty sequential batches of 5,000 per hourly callback; callback failures are logged, not retried"
        ));
        assert!(SERVER_SOURCE.contains("{ minute: 45, second: 0 }"));
        assert!(SERVER_SOURCE.contains("for (let batch = 0; batch < 20; batch += 1)"));
        assert!(SERVER_SOURCE.contains("if (deleted < 5_000)"));
        assert!(SERVER_SOURCE.contains("serverBackgroundRegistry.runTask(async () =>"));
        assert_eq!(AD_EXPOSURE_CLEANUP.cadence.minute, 45);
        assert_eq!(AD_EXPOSURE_CLEANUP_BATCH_SIZE, 5_000);
        assert_eq!(AD_EXPOSURE_CLEANUP_MAX_BATCHES, 20);
    }

    // prove the effect remains a direct database write with no generic replay promise
    #[test]
    fn effect_policy_matches_current_inventory() {
        assert!(EFFECTS.contains("\"job.ad-exposure-cleanup\""));
        assert!(EFFECTS.contains("effectClass: \"at-least-once-ambiguous\""));
        assert!(EFFECTS.contains("shutdown: \"stop admission and drain bounded in-flight work\""));
        assert!(TRACKING_SOURCE.contains("WHERE \"expiresAt\" <= NOW()"));
        assert!(TRACKING_SOURCE.contains("ORDER BY \"expiresAt\" ASC"));
        assert!(TRACKING_SOURCE.contains("FOR UPDATE SKIP LOCKED"));
    }

    // prove each full batch is awaited in sequence until one partial result stops work
    #[test]
    fn partial_batch_stops_sequential_cleanup() {
        let mut store = FakeStore::new(&[Ok(5_000), Ok(3), Ok(99)]);
        let result = run_ad_exposure_cleanup(&mut store).unwrap();
        assert_eq!(
            result,
            AdExposureCleanupResult {
                batches: 2,
                deleted: 5_003,
                exhausted_batch_budget: false,
            }
        );
        assert_eq!(store.limits, vec![5_000, 5_000]);
    }

    // prove continuously full cleanup stops after exactly twenty statements
    #[test]
    fn full_cleanup_exhausts_twenty_batch_budget() {
        let results = [Ok(5_000); 20];
        let mut store = FakeStore::new(&results);
        let result = run_ad_exposure_cleanup(&mut store).unwrap();
        assert_eq!(
            result,
            AdExposureCleanupResult {
                batches: 20,
                deleted: 100_000,
                exhausted_batch_budget: true,
            }
        );
        assert_eq!(store.limits.len(), 20);
    }

    // prove a statement failure stops without retrying or claiming the failed batch
    #[test]
    fn statement_failure_reports_only_prior_certain_counts() {
        let mut store = FakeStore::new(&[Ok(5_000), Err("commit outcome unknown"), Ok(1)]);
        let result = run_ad_exposure_cleanup(&mut store);
        assert_eq!(
            result,
            Err(AdExposureCleanupStoreError {
                batch_index: 1,
                deleted_before_failure: 5_000,
                source: "commit outcome unknown",
            })
        );
        assert_eq!(store.limits, vec![5_000, 5_000]);
    }

    // prove scheduler loss after callback admission prevents the first statement
    #[test]
    fn lost_owner_closes_direct_cleanup_initiation() {
        let mut scheduler = active_scheduler(30);
        let prepared = AD_EXPOSURE_CLEANUP.admit(&scheduler).unwrap();
        scheduler.lose_owner(OwnerEpoch::new(30)).unwrap();
        let mut store = FakeStore::new(&[Ok(0)]);
        assert_eq!(
            prepared.execute(&scheduler, &mut store),
            Err(AdExposureCleanupExecutionError::Admission(
                AdmissionError::Closed(SchedulerState::SchedulerLost)
            ))
        );
        assert!(store.limits.is_empty());
    }

    // prove shutdown invalidates an admitted callback before its first statement
    #[test]
    fn draining_closes_direct_cleanup_initiation() {
        let mut scheduler = active_scheduler(31);
        let prepared = AD_EXPOSURE_CLEANUP.admit(&scheduler).unwrap();
        scheduler.begin_draining(Some(OwnerEpoch::new(31))).unwrap();
        let mut store = FakeStore::new(&[Ok(0)]);
        assert_eq!(
            prepared.execute(&scheduler, &mut store),
            Err(AdExposureCleanupExecutionError::Admission(
                AdmissionError::Closed(SchedulerState::Draining)
            ))
        );
        assert!(store.limits.is_empty());
    }

    // prove passive web readiness cannot admit this direct scheduled callback
    #[test]
    fn passive_scheduler_does_not_admit_cleanup() {
        let mut scheduler = SchedulerOwnership::booting();
        scheduler.mark_web_ready().unwrap();
        assert_eq!(
            AD_EXPOSURE_CLEANUP.admit(&scheduler),
            Err(AdmissionError::Closed(
                SchedulerState::WebReadySchedulerPassive
            ))
        );
    }

    #[derive(Debug)]
    struct FakeStore<'a> {
        cursor: usize,
        limits: Vec<u32>,
        results: &'a [Result<u32, &'static str>],
    }

    impl<'a> FakeStore<'a> {
        /// Construct a scripted store with no database connection.
        const fn new(results: &'a [Result<u32, &'static str>]) -> Self {
            Self {
                cursor: 0,
                limits: Vec::new(),
                results,
            }
        }
    }

    impl AdExposureCleanupStore for FakeStore<'_> {
        type Error = &'static str;

        /// Record one synthetic statement and return its scripted row count.
        fn delete_expired_batch(&mut self, limit: u32) -> Result<u32, Self::Error> {
            self.limits.push(limit);
            let result = self.results[self.cursor];
            self.cursor += 1;
            result
        }
    }

    // construct an active scheduler with every lifecycle transition visible
    fn active_scheduler(epoch: u64) -> SchedulerOwnership {
        let mut scheduler = SchedulerOwnership::booting();
        scheduler.mark_web_ready().unwrap();
        scheduler.activate(OwnerEpoch::new(epoch)).unwrap();
        scheduler
    }
}
