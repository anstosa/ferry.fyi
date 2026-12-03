//! Ingest retained WSF vessel snapshots and evaluate aggregate history readiness.

use std::{
    collections::{HashMap, HashSet},
    future::Future,
};

use super::leaderboard_vessel_snapshot_row::{
    DEFAULT_LEADERBOARD_VESSEL_SNAPSHOT_POLICY, LEADERBOARD_VESSEL_DETECTOR_ENABLED,
    LeaderboardVesselSnapshotBuildError, LeaderboardVesselSnapshotLocation,
    LeaderboardVesselSnapshotPolicy, LeaderboardVesselSnapshotPolicyError,
    LeaderboardVesselSnapshotRow, LeaderboardVesselSnapshotRowError,
    build_leaderboard_vessel_snapshot_row, leaderboard_vessel_snapshot_retention_ms,
    validate_leaderboard_vessel_snapshot_policy,
};

/// Preserve the source's fixed retained-row capacity gate.
pub const LEADERBOARD_VESSEL_MAX_ROWS: i64 = 2_000_000;
const JS_MAX_SAFE_INTEGER: i64 = 9_007_199_254_740_991;

/// Name every fixed per-observation ingest result.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LeaderboardVesselSnapshotIngestOutcome {
    InvalidCoordinates,
    InvalidMotion,
    InvalidSourceTime,
    MigrationMissing,
    MissingVessel,
    OlderSourceIgnored,
    SkippedRefresh,
    Stored,
    UnstableSailing,
    WriteFailed,
}

impl From<LeaderboardVesselSnapshotRowError> for LeaderboardVesselSnapshotIngestOutcome {
    /// Map one row guard failure into its fixed aggregate counter.
    fn from(error: LeaderboardVesselSnapshotRowError) -> Self {
        match error {
            LeaderboardVesselSnapshotRowError::InvalidCoordinates => Self::InvalidCoordinates,
            LeaderboardVesselSnapshotRowError::InvalidMotion => Self::InvalidMotion,
            LeaderboardVesselSnapshotRowError::InvalidSourceTime => Self::InvalidSourceTime,
            LeaderboardVesselSnapshotRowError::MissingVessel => Self::MissingVessel,
            LeaderboardVesselSnapshotRowError::UnstableSailing => Self::UnstableSailing,
        }
    }
}

/// Preserve every fixed aggregate counter without retaining entity data.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct LeaderboardVesselSnapshotIngestCounts {
    pub invalid_coordinates: i64,
    pub invalid_motion: i64,
    pub invalid_source_time: i64,
    pub migration_missing: i64,
    pub missing_vessel: i64,
    pub older_source_ignored: i64,
    pub skipped_refresh: i64,
    pub stored: i64,
    pub unstable_sailing: i64,
    pub write_failed: i64,
}

impl LeaderboardVesselSnapshotIngestCounts {
    /// Increment exactly one fixed outcome counter.
    fn increment(&mut self, outcome: LeaderboardVesselSnapshotIngestOutcome) {
        let count = match outcome {
            LeaderboardVesselSnapshotIngestOutcome::InvalidCoordinates => {
                &mut self.invalid_coordinates
            }
            LeaderboardVesselSnapshotIngestOutcome::InvalidMotion => &mut self.invalid_motion,
            LeaderboardVesselSnapshotIngestOutcome::InvalidSourceTime => {
                &mut self.invalid_source_time
            }
            LeaderboardVesselSnapshotIngestOutcome::MigrationMissing => &mut self.migration_missing,
            LeaderboardVesselSnapshotIngestOutcome::MissingVessel => &mut self.missing_vessel,
            LeaderboardVesselSnapshotIngestOutcome::OlderSourceIgnored => {
                &mut self.older_source_ignored
            }
            LeaderboardVesselSnapshotIngestOutcome::SkippedRefresh => &mut self.skipped_refresh,
            LeaderboardVesselSnapshotIngestOutcome::Stored => &mut self.stored,
            LeaderboardVesselSnapshotIngestOutcome::UnstableSailing => &mut self.unstable_sailing,
            LeaderboardVesselSnapshotIngestOutcome::WriteFailed => &mut self.write_failed,
        };
        *count += 1;
    }

    /// Count only outcomes that make a deployed nonempty batch unhealthy.
    const fn unhealthy_count(&self) -> i64 {
        self.invalid_coordinates
            + self.invalid_motion
            + self.invalid_source_time
            + self.migration_missing
            + self.missing_vessel
            + self.unstable_sailing
            + self.write_failed
    }
}

/// Name every fixed aggregate batch result.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LeaderboardVesselSnapshotBatchOutcome {
    Complete,
    Degraded,
    MigrationMissing,
    Skipped,
}

/// Expose aggregate batch health without observation details.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LeaderboardVesselSnapshotBatchHealth {
    pub counts: LeaderboardVesselSnapshotIngestCounts,
    pub ingest_healthy: bool,
    pub outcome: LeaderboardVesselSnapshotBatchOutcome,
    pub received_at_ms: i64,
    pub vessel_detector_enabled: bool,
}

/// Name the process-local last ingest state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LeaderboardVesselSnapshotLastIngestOutcome {
    NotObserved,
    Complete,
    Degraded,
    MigrationMissing,
    Skipped,
}

/// Name the process-local last prune state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LeaderboardVesselSnapshotLastPruneOutcome {
    NotObserved,
    PruneFailed,
    Pruned,
}

/// Expose only fixed aggregate process-local health.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LeaderboardVesselSnapshotRuntimeHealth {
    pub ingest_healthy: bool,
    pub last_ingest_outcome: LeaderboardVesselSnapshotLastIngestOutcome,
    pub last_prune_outcome: LeaderboardVesselSnapshotLastPruneOutcome,
    pub prune_healthy: bool,
    pub vessel_detector_enabled: bool,
}

impl Default for LeaderboardVesselSnapshotRuntimeHealth {
    /// Construct the source's unobserved and disabled initial health.
    fn default() -> Self {
        Self {
            ingest_healthy: false,
            last_ingest_outcome: LeaderboardVesselSnapshotLastIngestOutcome::NotObserved,
            last_prune_outcome: LeaderboardVesselSnapshotLastPruneOutcome::NotObserved,
            prune_healthy: false,
            vessel_detector_enabled: LEADERBOARD_VESSEL_DETECTOR_ENABLED,
        }
    }
}

/// Retain aggregate coverage for one stable sailing only.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LeaderboardVesselSailingCoverage {
    pub max_gap_ms: i64,
    pub row_count: i64,
    pub sailing_id: String,
}

/// Retain only aggregate durable coverage used by readiness.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LeaderboardVesselSnapshotCoverage {
    pub earliest_source_observed_at_ms: Option<i64>,
    pub latest_source_observed_at_ms: Option<i64>,
    pub max_gap_ms: Option<i64>,
    pub max_source_lag_ms: Option<i64>,
    pub sailings: Vec<LeaderboardVesselSailingCoverage>,
    pub total_rows: i64,
}

/// Preserve the conditional newest-source upsert result.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LeaderboardVesselSnapshotUpsertOutcome {
    OlderSourceIgnored,
    Stored,
}

/// Classify persistence errors without exposing their details in health output.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LeaderboardVesselSnapshotPersistenceErrorKind {
    MigrationMissing,
    Other,
}

/// Preserve the one source exception that escapes per-row continuation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LeaderboardVesselSnapshotIngestionError {
    Policy(LeaderboardVesselSnapshotPolicyError),
}

/// Inject durable snapshot operations without selecting a database driver.
pub trait LeaderboardVesselSnapshotPersistence {
    type Error;
    type DeploymentFuture<'a>: Future<Output = Result<bool, Self::Error>>
    where
        Self: 'a;
    type UpsertFuture<'a>: Future<
        Output = Result<LeaderboardVesselSnapshotUpsertOutcome, Self::Error>,
    >
    where
        Self: 'a;
    type PruneFuture<'a>: Future<Output = Result<u64, Self::Error>>
    where
        Self: 'a;
    type CoverageFuture<'a>: Future<Output = Result<LeaderboardVesselSnapshotCoverage, Self::Error>>
    where
        Self: 'a;

    /// Check whether the owned snapshot migration is deployed.
    fn is_deployed(&mut self) -> Self::DeploymentFuture<'_>;

    /// Keep only a strictly newer source observation per vessel-minute key.
    fn upsert_newest<'a>(
        &'a mut self,
        row: &'a LeaderboardVesselSnapshotRow,
    ) -> Self::UpsertFuture<'a>;

    /// Delete every row whose retain-until boundary is less than or equal to this clock.
    fn prune(&mut self, now_ms: i64) -> Self::PruneFuture<'_>;

    /// Read only global and per-sailing aggregate coverage.
    fn read_coverage(&mut self) -> Self::CoverageFuture<'_>;

    /// Map an opaque local error into the only source-visible persistence categories.
    fn classify_error(&self, error: &Self::Error) -> LeaderboardVesselSnapshotPersistenceErrorKind;
}

/// Inject hydrated vessel maintenance metadata after public row validation.
pub trait LeaderboardVesselSnapshotMetadata {
    /// Return maintenance state for one exact validated vessel identifier.
    fn in_maintenance(&mut self, vessel_id: &str) -> Option<bool>;
}

/// Name every fixed readiness reason in source priority order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LeaderboardVesselHistoryReadinessReason {
    CapacityUnhealthy,
    HistoryShort,
    IngestUnhealthy,
    InvalidPolicy,
    MigrationMissing,
    MissingSailing,
    PruneUnhealthy,
    Ready,
    SourceGap,
    SourceLag,
}

/// Expose aggregate readiness while keeping the detector disabled.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LeaderboardVesselHistoryReadiness {
    pub capacity_healthy: bool,
    pub coverage_duration_ms: i64,
    pub gap_healthy: bool,
    pub ingest_healthy: bool,
    pub missing_required_sailing_count: usize,
    pub prune_healthy: bool,
    pub reason: LeaderboardVesselHistoryReadinessReason,
    pub retention_ms: i64,
    pub source_healthy: bool,
    pub vessel_detector_enabled: bool,
    pub vessel_history_ready: bool,
}

/// Own process-local ingest and prune health without global synchronization.
pub struct LeaderboardVesselSnapshotIngestion {
    runtime_health: LeaderboardVesselSnapshotRuntimeHealth,
}

impl LeaderboardVesselSnapshotIngestion {
    /// Construct unobserved process-local health with the detector disabled.
    pub fn new() -> Self {
        Self {
            runtime_health: LeaderboardVesselSnapshotRuntimeHealth::default(),
        }
    }

    /// Return one copy of aggregate process-local health.
    pub const fn runtime_health(&self) -> LeaderboardVesselSnapshotRuntimeHealth {
        self.runtime_health
    }

    /// Reset process-local state for an explicitly isolated actor instance.
    pub fn reset_runtime_health(&mut self) {
        self.runtime_health = LeaderboardVesselSnapshotRuntimeHealth::default();
    }

    /// Record a skipped refresh without manufacturing observations.
    pub fn record_skipped_refresh(
        &mut self,
        received_at_ms: i64,
    ) -> LeaderboardVesselSnapshotBatchHealth {
        let mut counts = LeaderboardVesselSnapshotIngestCounts::default();
        counts.increment(LeaderboardVesselSnapshotIngestOutcome::SkippedRefresh);
        self.set_ingest_health(false, LeaderboardVesselSnapshotBatchOutcome::Skipped);
        LeaderboardVesselSnapshotBatchHealth {
            counts,
            ingest_healthy: false,
            outcome: LeaderboardVesselSnapshotBatchOutcome::Skipped,
            received_at_ms,
            vessel_detector_enabled: LEADERBOARD_VESSEL_DETECTOR_ENABLED,
        }
    }

    /// Ingest one complete public WSF vessel-status response with per-row continuation.
    pub async fn ingest<
        P: LeaderboardVesselSnapshotPersistence,
        M: LeaderboardVesselSnapshotMetadata,
    >(
        &mut self,
        locations: &[LeaderboardVesselSnapshotLocation<'_>],
        received_at_ms: i64,
        policy: &LeaderboardVesselSnapshotPolicy,
        metadata: &mut M,
        persistence: &mut P,
    ) -> Result<LeaderboardVesselSnapshotBatchHealth, LeaderboardVesselSnapshotIngestionError> {
        let mut counts = LeaderboardVesselSnapshotIngestCounts::default();
        let validated_policy = match validate_leaderboard_vessel_snapshot_policy(*policy) {
            Ok(policy) => policy,
            Err(_) => {
                counts.invalid_source_time = locations.len().max(1) as i64;
                return Ok(self.finish_batch(
                    counts,
                    LeaderboardVesselSnapshotBatchOutcome::Degraded,
                    received_at_ms,
                ));
            }
        };
        // a valid empty source is a skipped refresh, not empty healthy history
        if locations.is_empty() {
            return Ok(self.record_skipped_refresh(received_at_ms));
        }
        let deployed = persistence.is_deployed().await.unwrap_or(false);
        // every initial deployment failure takes precedence over row validation
        if !deployed {
            counts.migration_missing = locations.len() as i64;
            return Ok(self.finish_batch(
                counts,
                LeaderboardVesselSnapshotBatchOutcome::MigrationMissing,
                received_at_ms,
            ));
        }
        // isolate validation and persistence for every public observation
        for location in locations {
            let row = build_leaderboard_vessel_snapshot_row(
                location,
                received_at_ms,
                &validated_policy,
                |vessel_id| metadata.in_maintenance(vessel_id),
            );
            let row = match row {
                Ok(row) => row,
                Err(LeaderboardVesselSnapshotBuildError::Row(error)) => {
                    counts.increment(error.into());
                    continue;
                }
                Err(LeaderboardVesselSnapshotBuildError::Policy(error)) => {
                    return Err(LeaderboardVesselSnapshotIngestionError::Policy(error));
                }
            };
            match persistence.upsert_newest(&row).await {
                Ok(LeaderboardVesselSnapshotUpsertOutcome::Stored) => {
                    counts.increment(LeaderboardVesselSnapshotIngestOutcome::Stored);
                }
                Ok(LeaderboardVesselSnapshotUpsertOutcome::OlderSourceIgnored) => {
                    counts.increment(LeaderboardVesselSnapshotIngestOutcome::OlderSourceIgnored);
                }
                Err(error) => {
                    let outcome = match persistence.classify_error(&error) {
                        LeaderboardVesselSnapshotPersistenceErrorKind::MigrationMissing => {
                            LeaderboardVesselSnapshotIngestOutcome::MigrationMissing
                        }
                        LeaderboardVesselSnapshotPersistenceErrorKind::Other => {
                            LeaderboardVesselSnapshotIngestOutcome::WriteFailed
                        }
                    };
                    counts.increment(outcome);
                }
            }
        }
        let outcome = if counts.migration_missing > 0 {
            LeaderboardVesselSnapshotBatchOutcome::MigrationMissing
        } else if counts.unhealthy_count() > 0 {
            LeaderboardVesselSnapshotBatchOutcome::Degraded
        } else {
            LeaderboardVesselSnapshotBatchOutcome::Complete
        };
        Ok(self.finish_batch(counts, outcome, received_at_ms))
    }

    /// Prune only rows whose full configured retain-until boundary has elapsed.
    pub async fn prune<P: LeaderboardVesselSnapshotPersistence>(
        &mut self,
        now_ms: i64,
        policy: &LeaderboardVesselSnapshotPolicy,
        persistence: &mut P,
    ) -> u64 {
        // invalid clocks fail without invoking durable deletion
        if !(1..=JS_MAX_SAFE_INTEGER).contains(&now_ms) {
            self.set_prune_health(false);
            return 0;
        }
        // any invalid or shortened policy fails without a shorter prune
        let policy = match validate_leaderboard_vessel_snapshot_policy(*policy) {
            Ok(policy) => policy,
            Err(_) => {
                self.set_prune_health(false);
                return 0;
            }
        };
        // retention arithmetic must remain within JavaScript safe integers
        if leaderboard_vessel_snapshot_retention_ms(&policy).is_err() {
            self.set_prune_health(false);
            return 0;
        }
        match persistence.prune(now_ms).await {
            Ok(deleted) => {
                self.set_prune_health(true);
                deleted
            }
            Err(_) => {
                self.set_prune_health(false);
                0
            }
        }
    }

    /// Evaluate aggregate durable history without enabling the detector.
    pub async fn evaluate_readiness<P: LeaderboardVesselSnapshotPersistence>(
        &self,
        required_sailing_ids: &[String],
        now_ms: i64,
        max_rows: i64,
        policy: &LeaderboardVesselSnapshotPolicy,
        persistence: &mut P,
    ) -> LeaderboardVesselHistoryReadiness {
        let validated_policy = validate_leaderboard_vessel_snapshot_policy(*policy);
        let retention_ms = validated_policy
            .as_ref()
            .map_err(|error| *error)
            .and_then(leaderboard_vessel_snapshot_retention_ms);
        // invalid inputs short-circuit with the original, non-unique requirement count
        if !(1..=JS_MAX_SAFE_INTEGER).contains(&now_ms)
            || !(1..=JS_MAX_SAFE_INTEGER).contains(&max_rows)
            || validated_policy.is_err()
            || retention_ms.is_err()
        {
            return self.invalid_readiness(required_sailing_ids.len());
        }
        let policy = validated_policy.expect("validated policy checked above");
        let retention_ms = retention_ms.expect("retention checked above");
        let mut migration_deployed = persistence.is_deployed().await.unwrap_or(false);
        let mut coverage = None;
        // coverage is read only after deployment and any read failure revokes deployment evidence
        if migration_deployed {
            match persistence.read_coverage().await {
                Ok(value) => coverage = Some(value),
                Err(_) => migration_deployed = false,
            }
        }
        let earliest = coverage
            .as_ref()
            .and_then(|value| value.earliest_source_observed_at_ms);
        let latest = coverage
            .as_ref()
            .and_then(|value| value.latest_source_observed_at_ms);
        let coverage_duration_ms = match (earliest, latest) {
            (Some(earliest), Some(latest)) => (latest - earliest).max(0),
            _ => 0,
        };
        let duration_healthy = coverage_duration_ms >= retention_ms;
        let source_healthy = coverage.as_ref().is_some_and(|value| {
            value.max_source_lag_ms.is_some_and(|lag| {
                lag <= policy.source_ceiling_ms()
                    && latest.is_some_and(|latest| {
                        i128::from(latest)
                            <= i128::from(now_ms) + i128::from(policy.future_ceiling_ms())
                    })
            })
        });
        let gap_healthy = coverage.as_ref().is_some_and(|value| {
            value.max_gap_ms.is_some_and(|gap| {
                gap <= policy.gap_ceiling_ms()
                    && latest.is_some_and(|latest| {
                        let latest_gap = i128::from(now_ms) - i128::from(latest);
                        latest_gap >= -i128::from(policy.future_ceiling_ms())
                            && latest_gap <= i128::from(policy.gap_ceiling_ms())
                    })
            })
        });
        let capacity_healthy = coverage
            .as_ref()
            .is_some_and(|value| value.total_rows <= max_rows);
        let missing_required_sailing_count = missing_required_sailings(
            required_sailing_ids,
            coverage.as_ref(),
            policy.gap_ceiling_ms(),
        );
        let reason = readiness_reason(ReadinessChecks {
            migration_deployed,
            ingest_healthy: self.runtime_health.ingest_healthy,
            prune_healthy: self.runtime_health.prune_healthy,
            capacity_healthy,
            duration_healthy,
            source_healthy,
            gap_healthy,
            missing_required_sailing_count,
        });
        LeaderboardVesselHistoryReadiness {
            capacity_healthy,
            coverage_duration_ms,
            gap_healthy,
            ingest_healthy: self.runtime_health.ingest_healthy,
            missing_required_sailing_count,
            prune_healthy: self.runtime_health.prune_healthy,
            reason,
            retention_ms,
            source_healthy,
            vessel_detector_enabled: LEADERBOARD_VESSEL_DETECTOR_ENABLED,
            vessel_history_ready: reason == LeaderboardVesselHistoryReadinessReason::Ready,
        }
    }

    /// Finish one aggregate batch and update only ingest-related runtime health.
    fn finish_batch(
        &mut self,
        counts: LeaderboardVesselSnapshotIngestCounts,
        outcome: LeaderboardVesselSnapshotBatchOutcome,
        received_at_ms: i64,
    ) -> LeaderboardVesselSnapshotBatchHealth {
        let ingest_healthy = outcome == LeaderboardVesselSnapshotBatchOutcome::Complete;
        self.set_ingest_health(ingest_healthy, outcome);
        LeaderboardVesselSnapshotBatchHealth {
            counts,
            ingest_healthy,
            outcome,
            received_at_ms,
            vessel_detector_enabled: LEADERBOARD_VESSEL_DETECTOR_ENABLED,
        }
    }

    /// Update only process-local ingest fields.
    fn set_ingest_health(
        &mut self,
        ingest_healthy: bool,
        outcome: LeaderboardVesselSnapshotBatchOutcome,
    ) {
        self.runtime_health.ingest_healthy = ingest_healthy;
        self.runtime_health.last_ingest_outcome = match outcome {
            LeaderboardVesselSnapshotBatchOutcome::Complete => {
                LeaderboardVesselSnapshotLastIngestOutcome::Complete
            }
            LeaderboardVesselSnapshotBatchOutcome::Degraded => {
                LeaderboardVesselSnapshotLastIngestOutcome::Degraded
            }
            LeaderboardVesselSnapshotBatchOutcome::MigrationMissing => {
                LeaderboardVesselSnapshotLastIngestOutcome::MigrationMissing
            }
            LeaderboardVesselSnapshotBatchOutcome::Skipped => {
                LeaderboardVesselSnapshotLastIngestOutcome::Skipped
            }
        };
    }

    /// Update only process-local prune fields.
    fn set_prune_health(&mut self, healthy: bool) {
        self.runtime_health.prune_healthy = healthy;
        self.runtime_health.last_prune_outcome = if healthy {
            LeaderboardVesselSnapshotLastPruneOutcome::Pruned
        } else {
            LeaderboardVesselSnapshotLastPruneOutcome::PruneFailed
        };
    }

    /// Construct the source's fixed invalid-policy readiness response.
    fn invalid_readiness(
        &self,
        missing_required_sailing_count: usize,
    ) -> LeaderboardVesselHistoryReadiness {
        LeaderboardVesselHistoryReadiness {
            capacity_healthy: false,
            coverage_duration_ms: 0,
            gap_healthy: false,
            ingest_healthy: false,
            missing_required_sailing_count,
            prune_healthy: self.runtime_health.prune_healthy,
            reason: LeaderboardVesselHistoryReadinessReason::InvalidPolicy,
            retention_ms: 0,
            source_healthy: false,
            vessel_detector_enabled: LEADERBOARD_VESSEL_DETECTOR_ENABLED,
            vessel_history_ready: false,
        }
    }
}

impl Default for LeaderboardVesselSnapshotIngestion {
    /// Construct an unobserved ingestion actor.
    fn default() -> Self {
        Self::new()
    }
}

/// Count unique required sailings that lack two bounded retained observations.
fn missing_required_sailings(
    required_sailing_ids: &[String],
    coverage: Option<&LeaderboardVesselSnapshotCoverage>,
    gap_ceiling_ms: i64,
) -> usize {
    let sailing_coverage = coverage
        .map(|value| {
            value
                .sailings
                .iter()
                .map(|sailing| (sailing.sailing_id.as_str(), sailing))
                .collect::<HashMap<_, _>>()
        })
        .unwrap_or_default();
    let mut unique = HashSet::new();
    let mut missing = 0;
    // require each distinct sailing identifier exactly once
    for sailing_id in required_sailing_ids {
        // duplicate requirements do not increase the missing count
        if !unique.insert(sailing_id.as_str()) {
            continue;
        }
        let sailing = sailing_coverage.get(sailing_id.as_str());
        // two rows with a bounded maximum gap are the minimum bracket
        if sailing.is_none_or(|value| value.row_count < 2 || value.max_gap_ms > gap_ceiling_ms) {
            missing += 1;
        }
    }
    missing
}

/// Carry every readiness gate into the fixed priority selector.
struct ReadinessChecks {
    migration_deployed: bool,
    ingest_healthy: bool,
    prune_healthy: bool,
    capacity_healthy: bool,
    duration_healthy: bool,
    source_healthy: bool,
    gap_healthy: bool,
    missing_required_sailing_count: usize,
}

/// Select one readiness reason in the exact source priority order.
const fn readiness_reason(input: ReadinessChecks) -> LeaderboardVesselHistoryReadinessReason {
    // migration deployment has highest precedence
    if !input.migration_deployed {
        return LeaderboardVesselHistoryReadinessReason::MigrationMissing;
    }
    // ingestion health precedes every durable coverage gate
    if !input.ingest_healthy {
        return LeaderboardVesselHistoryReadinessReason::IngestUnhealthy;
    }
    // pruning must have succeeded in this process
    if !input.prune_healthy {
        return LeaderboardVesselHistoryReadinessReason::PruneUnhealthy;
    }
    // capacity blocks before history quality checks
    if !input.capacity_healthy {
        return LeaderboardVesselHistoryReadinessReason::CapacityUnhealthy;
    }
    // require the entire conservative warm duration
    if !input.duration_healthy {
        return LeaderboardVesselHistoryReadinessReason::HistoryShort;
    }
    // source lag precedes gap checks
    if !input.source_healthy {
        return LeaderboardVesselHistoryReadinessReason::SourceLag;
    }
    // source and current gaps must both remain bounded
    if !input.gap_healthy {
        return LeaderboardVesselHistoryReadinessReason::SourceGap;
    }
    // active sailing coverage is the final gate
    if input.missing_required_sailing_count > 0 {
        return LeaderboardVesselHistoryReadinessReason::MissingSailing;
    }
    LeaderboardVesselHistoryReadinessReason::Ready
}

/// Return the exact default policy owned by the row validator.
pub const fn default_leaderboard_vessel_snapshot_policy() -> LeaderboardVesselSnapshotPolicy {
    DEFAULT_LEADERBOARD_VESSEL_SNAPSHOT_POLICY
}

#[cfg(test)]
#[path = "leaderboard_vessel_snapshot_ingestion_tests.rs"]
mod tests;
