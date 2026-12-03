use super::*;
use std::{
    collections::VecDeque,
    future::{Future, Ready, ready},
    task::{Context, Poll, Waker},
};

const SOURCE_MS: i64 = 1_800_000_000_000;
const RECEIVED_MS: i64 = SOURCE_MS + 1_000;
const SOURCE_TIMESTAMP: &str = "/Date(1800000000000-0700)/";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Failure {
    Migration,
    Other,
}

struct Persistence {
    coverage: VecDeque<Result<LeaderboardVesselSnapshotCoverage, Failure>>,
    deployments: VecDeque<Result<bool, Failure>>,
    deployment_calls: usize,
    prune_calls: Vec<i64>,
    prunes: VecDeque<Result<u64, Failure>>,
    upsert_calls: usize,
    upserts: VecDeque<Result<LeaderboardVesselSnapshotUpsertOutcome, Failure>>,
}

impl Persistence {
    /// Construct one deployed inert persistence fixture.
    fn deployed() -> Self {
        Self {
            coverage: VecDeque::new(),
            deployments: VecDeque::from([Ok(true)]),
            deployment_calls: 0,
            prune_calls: Vec::new(),
            prunes: VecDeque::new(),
            upsert_calls: 0,
            upserts: VecDeque::new(),
        }
    }
}

impl LeaderboardVesselSnapshotPersistence for Persistence {
    type Error = Failure;
    type DeploymentFuture<'a> = Ready<Result<bool, Self::Error>>;
    type UpsertFuture<'a> = Ready<Result<LeaderboardVesselSnapshotUpsertOutcome, Self::Error>>;
    type PruneFuture<'a> = Ready<Result<u64, Self::Error>>;
    type CoverageFuture<'a> = Ready<Result<LeaderboardVesselSnapshotCoverage, Self::Error>>;

    /// Return the next deployment fixture.
    fn is_deployed(&mut self) -> Self::DeploymentFuture<'_> {
        self.deployment_calls += 1;
        ready(self.deployments.pop_front().expect("deployment fixture"))
    }

    /// Return the next conditional upsert fixture.
    fn upsert_newest<'a>(
        &'a mut self,
        _row: &'a LeaderboardVesselSnapshotRow,
    ) -> Self::UpsertFuture<'a> {
        self.upsert_calls += 1;
        ready(self.upserts.pop_front().expect("upsert fixture"))
    }

    /// Capture the exact inclusive prune boundary.
    fn prune(&mut self, now_ms: i64) -> Self::PruneFuture<'_> {
        self.prune_calls.push(now_ms);
        ready(self.prunes.pop_front().expect("prune fixture"))
    }

    /// Return the next aggregate coverage fixture.
    fn read_coverage(&mut self) -> Self::CoverageFuture<'_> {
        ready(self.coverage.pop_front().expect("coverage fixture"))
    }

    /// Reduce opaque fixture failures to the source's two categories.
    fn classify_error(&self, error: &Self::Error) -> LeaderboardVesselSnapshotPersistenceErrorKind {
        match error {
            Failure::Migration => LeaderboardVesselSnapshotPersistenceErrorKind::MigrationMissing,
            Failure::Other => LeaderboardVesselSnapshotPersistenceErrorKind::Other,
        }
    }
}

#[derive(Default)]
struct Metadata {
    calls: Vec<String>,
}

impl LeaderboardVesselSnapshotMetadata for Metadata {
    /// Record only lookups reached after public row guards.
    fn in_maintenance(&mut self, vessel_id: &str) -> Option<bool> {
        self.calls.push(vessel_id.to_owned());
        Some(false)
    }
}

/// Poll one ready-only actor future without selecting an async runtime.
fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    match future.as_mut().poll(&mut context) {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("ready fixture cannot pend"),
    }
}

/// Build one valid docked public observation.
fn location() -> LeaderboardVesselSnapshotLocation<'static> {
    LeaderboardVesselSnapshotLocation {
        arriving_terminal_id: None,
        at_dock: true,
        departing_terminal_id: 1,
        heading: 270.0,
        in_service: true,
        latitude: 47.61,
        left_dock: None,
        longitude: -122.43,
        speed: 0.0,
        time_stamp: SOURCE_TIMESTAMP,
        vessel_id: 123,
    }
}

/// Return the validated default retention duration.
fn retention_ms() -> i64 {
    let policy =
        validate_leaderboard_vessel_snapshot_policy(DEFAULT_LEADERBOARD_VESSEL_SNAPSHOT_POLICY)
            .expect("default policy");
    leaderboard_vessel_snapshot_retention_ms(&policy).expect("default retention")
}

#[test]
fn policy_validation_precedes_empty_refresh() {
    let mut actor = LeaderboardVesselSnapshotIngestion::new();
    let mut persistence = Persistence::deployed();
    let mut metadata = Metadata::default();
    let mut invalid = DEFAULT_LEADERBOARD_VESSEL_SNAPSHOT_POLICY;
    invalid.gap_ceiling_ms -= 1;

    let degraded =
        block_on(actor.ingest(&[], RECEIVED_MS, &invalid, &mut metadata, &mut persistence))
            .expect("fixed invalid-policy health");
    assert_eq!(
        degraded.outcome,
        LeaderboardVesselSnapshotBatchOutcome::Degraded
    );
    assert_eq!(degraded.counts.invalid_source_time, 1);
    assert_eq!(persistence.deployment_calls, 0);

    let skipped = block_on(actor.ingest(
        &[],
        RECEIVED_MS,
        &DEFAULT_LEADERBOARD_VESSEL_SNAPSHOT_POLICY,
        &mut metadata,
        &mut persistence,
    ))
    .expect("skipped health");
    assert_eq!(
        skipped.outcome,
        LeaderboardVesselSnapshotBatchOutcome::Skipped
    );
    assert_eq!(skipped.counts.skipped_refresh, 1);
}

#[test]
fn migration_gate_precedes_rows_and_metadata() {
    let mut actor = LeaderboardVesselSnapshotIngestion::new();
    let mut persistence = Persistence::deployed();
    persistence.deployments = VecDeque::from([Err(Failure::Other)]);
    let mut metadata = Metadata::default();

    let health = block_on(actor.ingest(
        &[location(), location()],
        RECEIVED_MS,
        &DEFAULT_LEADERBOARD_VESSEL_SNAPSHOT_POLICY,
        &mut metadata,
        &mut persistence,
    ))
    .expect("migration health");

    assert_eq!(
        health.outcome,
        LeaderboardVesselSnapshotBatchOutcome::MigrationMissing
    );
    assert_eq!(health.counts.migration_missing, 2);
    assert!(metadata.calls.is_empty());
    assert_eq!(persistence.upsert_calls, 0);
}

#[test]
fn rows_continue_and_metadata_stays_lazy() {
    let mut actor = LeaderboardVesselSnapshotIngestion::new();
    let mut persistence = Persistence::deployed();
    persistence.upserts = VecDeque::from([Ok(LeaderboardVesselSnapshotUpsertOutcome::Stored)]);
    let mut metadata = Metadata::default();
    let mut invalid_source = location();
    invalid_source.time_stamp = "invalid";
    let mut invalid_coordinate = location();
    invalid_coordinate.latitude = f64::NAN;
    let mut invalid_motion = location();
    invalid_motion.speed = f64::INFINITY;
    let mut unstable = location();
    unstable.vessel_id = 0;

    let health = block_on(actor.ingest(
        &[
            invalid_source,
            invalid_coordinate,
            invalid_motion,
            unstable,
            location(),
        ],
        RECEIVED_MS,
        &DEFAULT_LEADERBOARD_VESSEL_SNAPSHOT_POLICY,
        &mut metadata,
        &mut persistence,
    ))
    .expect("continued batch");

    assert_eq!(health.counts.invalid_source_time, 1);
    assert_eq!(health.counts.invalid_coordinates, 1);
    assert_eq!(health.counts.invalid_motion, 1);
    assert_eq!(health.counts.unstable_sailing, 1);
    assert_eq!(health.counts.stored, 1);
    assert_eq!(metadata.calls, ["123"]);
    assert_eq!(
        health.outcome,
        LeaderboardVesselSnapshotBatchOutcome::Degraded
    );
}

#[test]
fn persistence_migration_failure_has_batch_precedence() {
    let mut actor = LeaderboardVesselSnapshotIngestion::new();
    let mut persistence = Persistence::deployed();
    persistence.upserts = VecDeque::from([
        Ok(LeaderboardVesselSnapshotUpsertOutcome::OlderSourceIgnored),
        Err(Failure::Other),
        Err(Failure::Migration),
    ]);
    let mut metadata = Metadata::default();

    let health = block_on(actor.ingest(
        &[location(), location(), location()],
        RECEIVED_MS,
        &DEFAULT_LEADERBOARD_VESSEL_SNAPSHOT_POLICY,
        &mut metadata,
        &mut persistence,
    ))
    .expect("aggregate health");

    assert_eq!(health.counts.older_source_ignored, 1);
    assert_eq!(health.counts.write_failed, 1);
    assert_eq!(health.counts.migration_missing, 1);
    assert_eq!(
        health.outcome,
        LeaderboardVesselSnapshotBatchOutcome::MigrationMissing
    );
}

#[test]
fn row_policy_overflow_escapes_without_terminal_health() {
    let mut actor = LeaderboardVesselSnapshotIngestion::new();
    let mut persistence = Persistence::deployed();
    let mut metadata = Metadata::default();
    let policy = LeaderboardVesselSnapshotPolicy {
        candidate_retention_ms: JS_MAX_SAFE_INTEGER,
        ..DEFAULT_LEADERBOARD_VESSEL_SNAPSHOT_POLICY
    };

    let result = block_on(actor.ingest(
        &[location()],
        RECEIVED_MS,
        &policy,
        &mut metadata,
        &mut persistence,
    ));

    assert!(matches!(
        result,
        Err(LeaderboardVesselSnapshotIngestionError::Policy(_))
    ));
    assert_eq!(
        actor.runtime_health(),
        LeaderboardVesselSnapshotRuntimeHealth::default()
    );
    assert_eq!(metadata.calls, ["123"]);
    assert_eq!(persistence.upsert_calls, 0);
}

#[test]
fn prune_passes_exact_boundary_and_tracks_failure_then_success() {
    let mut actor = LeaderboardVesselSnapshotIngestion::new();
    let mut persistence = Persistence::deployed();
    persistence.prunes = VecDeque::from([Err(Failure::Other), Ok(3)]);

    assert_eq!(
        block_on(actor.prune(
            0,
            &DEFAULT_LEADERBOARD_VESSEL_SNAPSHOT_POLICY,
            &mut persistence,
        )),
        0
    );
    assert!(persistence.prune_calls.is_empty());
    assert_eq!(
        block_on(actor.prune(
            RECEIVED_MS,
            &DEFAULT_LEADERBOARD_VESSEL_SNAPSHOT_POLICY,
            &mut persistence,
        )),
        0
    );
    assert_eq!(
        block_on(actor.prune(
            RECEIVED_MS + 1,
            &DEFAULT_LEADERBOARD_VESSEL_SNAPSHOT_POLICY,
            &mut persistence,
        )),
        3
    );
    assert_eq!(persistence.prune_calls, [RECEIVED_MS, RECEIVED_MS + 1]);
    assert_eq!(
        actor.runtime_health().last_prune_outcome,
        LeaderboardVesselSnapshotLastPruneOutcome::Pruned
    );
}

#[test]
fn readiness_accepts_exact_boundary_and_unique_required_sailing() {
    let mut actor = LeaderboardVesselSnapshotIngestion::new();
    let mut persistence = Persistence::deployed();
    persistence.upserts = VecDeque::from([Ok(LeaderboardVesselSnapshotUpsertOutcome::Stored)]);
    persistence.prunes = VecDeque::from([Ok(0)]);
    let mut metadata = Metadata::default();
    block_on(actor.ingest(
        &[location()],
        RECEIVED_MS,
        &DEFAULT_LEADERBOARD_VESSEL_SNAPSHOT_POLICY,
        &mut metadata,
        &mut persistence,
    ))
    .expect("healthy ingest");
    block_on(actor.prune(
        RECEIVED_MS,
        &DEFAULT_LEADERBOARD_VESSEL_SNAPSHOT_POLICY,
        &mut persistence,
    ));
    persistence.deployments.push_back(Ok(true));
    persistence
        .coverage
        .push_back(Ok(LeaderboardVesselSnapshotCoverage {
            earliest_source_observed_at_ms: Some(RECEIVED_MS - retention_ms()),
            latest_source_observed_at_ms: Some(RECEIVED_MS),
            max_gap_ms: Some(DEFAULT_LEADERBOARD_VESSEL_SNAPSHOT_POLICY.gap_ceiling_ms),
            max_source_lag_ms: Some(DEFAULT_LEADERBOARD_VESSEL_SNAPSHOT_POLICY.source_ceiling_ms),
            sailings: vec![LeaderboardVesselSailingCoverage {
                max_gap_ms: DEFAULT_LEADERBOARD_VESSEL_SNAPSHOT_POLICY.gap_ceiling_ms,
                row_count: 2,
                sailing_id: "sailing".to_owned(),
            }],
            total_rows: LEADERBOARD_VESSEL_MAX_ROWS,
        }));

    let readiness = block_on(actor.evaluate_readiness(
        &["sailing".to_owned(), "sailing".to_owned()],
        RECEIVED_MS,
        LEADERBOARD_VESSEL_MAX_ROWS,
        &DEFAULT_LEADERBOARD_VESSEL_SNAPSHOT_POLICY,
        &mut persistence,
    ));

    assert_eq!(
        readiness.reason,
        LeaderboardVesselHistoryReadinessReason::Ready
    );
    assert_eq!(readiness.missing_required_sailing_count, 0);
    assert_eq!(readiness.coverage_duration_ms, retention_ms());
    assert!(readiness.vessel_history_ready);
    assert!(!readiness.vessel_detector_enabled);
}

#[test]
fn invalid_readiness_and_reason_priority_remain_fixed() {
    let actor = LeaderboardVesselSnapshotIngestion::new();
    let mut persistence = Persistence::deployed();
    let invalid = block_on(actor.evaluate_readiness(
        &["same".to_owned(), "same".to_owned()],
        JS_MAX_SAFE_INTEGER + 1,
        LEADERBOARD_VESSEL_MAX_ROWS,
        &DEFAULT_LEADERBOARD_VESSEL_SNAPSHOT_POLICY,
        &mut persistence,
    ));
    assert_eq!(
        invalid.reason,
        LeaderboardVesselHistoryReadinessReason::InvalidPolicy
    );
    assert_eq!(invalid.missing_required_sailing_count, 2);
    assert_eq!(persistence.deployment_calls, 0);

    let ready = ReadinessChecks {
        migration_deployed: true,
        ingest_healthy: true,
        prune_healthy: true,
        capacity_healthy: true,
        duration_healthy: true,
        source_healthy: true,
        gap_healthy: true,
        missing_required_sailing_count: 0,
    };
    assert_eq!(
        readiness_reason(ReadinessChecks {
            migration_deployed: false,
            ingest_healthy: false,
            ..ready
        }),
        LeaderboardVesselHistoryReadinessReason::MigrationMissing
    );
    assert_eq!(
        readiness_reason(ReadinessChecks {
            ingest_healthy: false,
            prune_healthy: false,
            ..ready
        }),
        LeaderboardVesselHistoryReadinessReason::IngestUnhealthy
    );
    assert_eq!(
        readiness_reason(ReadinessChecks {
            prune_healthy: false,
            capacity_healthy: false,
            ..ready
        }),
        LeaderboardVesselHistoryReadinessReason::PruneUnhealthy
    );
    assert_eq!(
        readiness_reason(ReadinessChecks {
            capacity_healthy: false,
            duration_healthy: false,
            ..ready
        }),
        LeaderboardVesselHistoryReadinessReason::CapacityUnhealthy
    );
    assert_eq!(
        readiness_reason(ReadinessChecks {
            duration_healthy: false,
            source_healthy: false,
            ..ready
        }),
        LeaderboardVesselHistoryReadinessReason::HistoryShort
    );
    assert_eq!(
        readiness_reason(ReadinessChecks {
            source_healthy: false,
            gap_healthy: false,
            ..ready
        }),
        LeaderboardVesselHistoryReadinessReason::SourceLag
    );
    assert_eq!(
        readiness_reason(ReadinessChecks {
            gap_healthy: false,
            missing_required_sailing_count: 1,
            ..ready
        }),
        LeaderboardVesselHistoryReadinessReason::SourceGap
    );
    assert_eq!(
        readiness_reason(ReadinessChecks {
            missing_required_sailing_count: 1,
            ..ready
        }),
        LeaderboardVesselHistoryReadinessReason::MissingSailing
    );
    assert_eq!(
        readiness_reason(ready),
        LeaderboardVesselHistoryReadinessReason::Ready
    );
}
