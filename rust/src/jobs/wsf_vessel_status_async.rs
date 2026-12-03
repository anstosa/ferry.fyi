//! Compose endpoint-bound vessel locations, cache projection, correction barriers, and snapshots.

use std::{collections::HashSet, future::Future};

use super::{
    leaderboard_vessel_snapshot_ingestion::{
        LeaderboardVesselSnapshotBatchHealth, LeaderboardVesselSnapshotIngestion,
        LeaderboardVesselSnapshotIngestionError, LeaderboardVesselSnapshotMetadata,
        LeaderboardVesselSnapshotPersistence,
    },
    leaderboard_vessel_snapshot_row::{
        DEFAULT_LEADERBOARD_VESSEL_SNAPSHOT_POLICY, LeaderboardVesselSnapshotLocation,
    },
    wsf_corrected_departure_async::{
        WsfCorrectedDepartureAggregateSummary, WsfCorrectedDepartureAsyncOutcome,
        await_all_corrected_departures,
    },
    wsf_gps_delay::GpsDelayTerminal,
    wsf_json_provider::WsfJsonStatus,
    wsf_json_shape::WsfJsonShapeError,
    wsf_short_refresh_json::WsfVesselLocation,
    wsf_vessel_status_projection::{
        WsfVesselStatusProjectionEffects, WsfVesselStatusSchedules,
        process_live_wsf_vessel_location,
    },
    wsf_vessel_status_provider::{WsfVesselLocationsAsyncProvider, WsfVesselLocationsOutcome},
    wsf_vessel_status_refresh::{
        WsfVesselHistoryPruneOutcome, WsfVesselStatusCounts, WsfVesselStatusMutation,
    },
};

/// Load current cache context and project locations through the accepted sync owner.
pub trait WsfVesselStatusAsyncCache:
    WsfVesselStatusProjectionEffects + LeaderboardVesselSnapshotMetadata
{
    /// Read the receive clock once immediately after provider settlement.
    fn now_ms(&mut self) -> i64;

    /// Snapshot schedules before terminal context and location processing.
    fn vessel_status_schedules(&mut self) -> WsfVesselStatusSchedules<Self::Schedule>;

    /// Snapshot terminal context after schedules.
    fn vessel_status_terminals(&mut self) -> Vec<GpsDelayTerminal>;
}

/// Distinguish decoded nullish input from typed upstream unavailability.
#[derive(Debug, PartialEq)]
pub enum WsfVesselStatusSkipSource<F> {
    DecodedNoResponse,
    UpstreamUnavailable { failure: Option<F> },
}

/// Return aggregate refresh and snapshot health without observation details.
#[derive(Debug, PartialEq)]
pub enum WsfVesselStatusAsyncResult<F> {
    SkippedNoResponse {
        provider_status: WsfJsonStatus,
        prune: WsfVesselHistoryPruneOutcome,
        snapshot: LeaderboardVesselSnapshotBatchHealth,
        source: WsfVesselStatusSkipSource<F>,
    },
    Refreshed {
        corrections: WsfCorrectedDepartureAggregateSummary,
        counts: WsfVesselStatusCounts,
        departing_terminal_ids: Vec<i64>,
        provider_status: WsfJsonStatus,
        prune: WsfVesselHistoryPruneOutcome,
        snapshot: LeaderboardVesselSnapshotBatchHealth,
    },
}

/// Name every typed outer failure before sanitized telemetry projection.
pub enum WsfVesselStatusAsyncFailure<L, A, C> {
    ProviderLocal(L),
    ProviderInvalidShape(WsfJsonShapeError),
    CorrectedDepartures(WsfCorrectedDepartureAsyncOutcome<A, C>),
    Snapshot(LeaderboardVesselSnapshotIngestionError),
}

/// Preserve only aggregate completed work beside one typed source failure.
pub struct WsfVesselStatusAsyncError<L, A, C> {
    pub counts: WsfVesselStatusCounts,
    pub provider_status: Option<WsfJsonStatus>,
    pub source: WsfVesselStatusAsyncFailure<L, A, C>,
}

/// Strip source and observation details before aggregate telemetry leaves the actor.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WsfVesselStatusAsyncFailureTelemetry {
    pub counts: WsfVesselStatusCounts,
    pub phase: WsfVesselStatusAsyncPhase,
    pub provider_status: Option<WsfJsonStatus>,
}

/// Name every outer failure boundary in source order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfVesselStatusAsyncPhase {
    Provider,
    ProviderShape,
    CorrectedDepartures,
    SnapshotIngest,
}

impl<L, A, C> WsfVesselStatusAsyncError<L, A, C> {
    /// Return only fixed aggregate counters, provider health, and the failure phase.
    pub const fn telemetry(&self) -> WsfVesselStatusAsyncFailureTelemetry {
        let phase = match &self.source {
            WsfVesselStatusAsyncFailure::ProviderLocal(_) => WsfVesselStatusAsyncPhase::Provider,
            WsfVesselStatusAsyncFailure::ProviderInvalidShape(_) => {
                WsfVesselStatusAsyncPhase::ProviderShape
            }
            WsfVesselStatusAsyncFailure::CorrectedDepartures(_) => {
                WsfVesselStatusAsyncPhase::CorrectedDepartures
            }
            WsfVesselStatusAsyncFailure::Snapshot(_) => WsfVesselStatusAsyncPhase::SnapshotIngest,
        };
        WsfVesselStatusAsyncFailureTelemetry {
            counts: self.counts,
            phase,
            provider_status: self.provider_status,
        }
    }
}

/// Own process-local snapshot health for the vessel-status job.
pub struct WsfVesselStatusAsync {
    snapshots: LeaderboardVesselSnapshotIngestion,
}

impl WsfVesselStatusAsync {
    /// Construct an unobserved snapshot lifecycle.
    pub fn new() -> Self {
        Self {
            snapshots: LeaderboardVesselSnapshotIngestion::new(),
        }
    }

    /// Borrow aggregate snapshot runtime health through its owning actor.
    pub const fn snapshots(&self) -> &LeaderboardVesselSnapshotIngestion {
        &self.snapshots
    }

    /// Run the actual provider, cache, correction, snapshot, and prune sequence once.
    pub async fn update<P, C, D>(
        &mut self,
        provider: &mut P,
        cache: &mut C,
        persistence: &mut D,
    ) -> Result<
        WsfVesselStatusAsyncResult<P::SourceFailure>,
        WsfVesselStatusAsyncError<P::LocalFailure, C::UpdateTask, C::Error>,
    >
    where
        P: WsfVesselLocationsAsyncProvider,
        C: WsfVesselStatusAsyncCache,
        C::UpdateTask: Future<Output = Result<(), C::Error>>,
        D: LeaderboardVesselSnapshotPersistence,
    {
        let completion = provider.fetch_vessel_locations().await.map_err(|source| {
            WsfVesselStatusAsyncError {
                counts: empty_counts(),
                provider_status: None,
                source: WsfVesselStatusAsyncFailure::ProviderLocal(source),
            }
        })?;
        let (provider_status, outcome) = completion.into_parts();
        self.apply_completion::<P::LocalFailure, _, _, _>(
            provider_status,
            outcome,
            cache,
            persistence,
        )
        .await
    }

    /// Apply one sealed terminal provider completion in exact source order.
    async fn apply_completion<L, F, C, D>(
        &mut self,
        provider_status: WsfJsonStatus,
        outcome: WsfVesselLocationsOutcome<F>,
        cache: &mut C,
        persistence: &mut D,
    ) -> Result<WsfVesselStatusAsyncResult<F>, WsfVesselStatusAsyncError<L, C::UpdateTask, C::Error>>
    where
        C: WsfVesselStatusAsyncCache,
        C::UpdateTask: Future<Output = Result<(), C::Error>>,
        D: LeaderboardVesselSnapshotPersistence,
    {
        let received_at_ms = cache.now_ms();
        let locations = match outcome {
            WsfVesselLocationsOutcome::Value(Some(locations)) => locations,
            WsfVesselLocationsOutcome::Value(None) => {
                return Ok(self
                    .finish_skipped(
                        WsfVesselStatusSkipSource::DecodedNoResponse,
                        provider_status,
                        received_at_ms,
                        persistence,
                    )
                    .await);
            }
            WsfVesselLocationsOutcome::Unavailable { failure } => {
                return Ok(self
                    .finish_skipped(
                        WsfVesselStatusSkipSource::UpstreamUnavailable { failure },
                        provider_status,
                        received_at_ms,
                        persistence,
                    )
                    .await);
            }
            WsfVesselLocationsOutcome::InvalidShape(source) => {
                return Err(WsfVesselStatusAsyncError {
                    counts: empty_counts(),
                    provider_status: Some(provider_status),
                    source: WsfVesselStatusAsyncFailure::ProviderInvalidShape(source),
                });
            }
        };
        let mut schedules = cache.vessel_status_schedules();
        let terminals = cache.vessel_status_terminals();
        let received_vessels = locations.len();
        let mut skipped_vessels = 0;
        let mut updated_vessels = 0;
        let mut vessels_at_dock = 0;
        let mut corrected_departures = Vec::new();
        // project every public location synchronously before observing correction settlement
        for location in &locations {
            match process_live_wsf_vessel_location(
                cache,
                location,
                &mut schedules,
                &terminals,
                received_at_ms,
            ) {
                WsfVesselStatusMutation::SkippedMissingMetadata => skipped_vessels += 1,
                WsfVesselStatusMutation::Updated {
                    at_dock,
                    corrected_departure,
                } => {
                    updated_vessels += 1;
                    // dock aggregation follows the successful cache save
                    if at_dock {
                        vessels_at_dock += 1;
                    }
                    // every initiated correction enters the later complete barrier
                    if let Some(receipt) = corrected_departure {
                        corrected_departures.push(receipt);
                    }
                }
            }
        }
        let counts = completed_counts(
            received_vessels,
            skipped_vessels,
            updated_vessels,
            vessels_at_dock,
        );
        let corrections =
            await_all_corrected_departures(corrected_departures, |_, _, task| task).await;
        let corrections = match corrections {
            WsfCorrectedDepartureAsyncOutcome::Fulfilled { aggregate, .. } => aggregate,
            source @ (WsfCorrectedDepartureAsyncOutcome::Rejected { .. }
            | WsfCorrectedDepartureAsyncOutcome::Cancelled { .. }) => {
                return Err(WsfVesselStatusAsyncError {
                    counts,
                    provider_status: Some(provider_status),
                    source: WsfVesselStatusAsyncFailure::CorrectedDepartures(source),
                });
            }
        };
        let snapshot_locations = locations
            .iter()
            .map(LeaderboardVesselSnapshotLocation::from)
            .collect::<Vec<_>>();
        let snapshot = self
            .snapshots
            .ingest(
                &snapshot_locations,
                received_at_ms,
                &DEFAULT_LEADERBOARD_VESSEL_SNAPSHOT_POLICY,
                cache,
                persistence,
            )
            .await
            .map_err(|source| WsfVesselStatusAsyncError {
                counts,
                provider_status: Some(provider_status),
                source: WsfVesselStatusAsyncFailure::Snapshot(source),
            })?;
        let prune = self.prune(received_at_ms, persistence).await;
        let departing_terminal_ids = unique_departing_terminal_ids(&locations);
        Ok(WsfVesselStatusAsyncResult::Refreshed {
            corrections,
            counts,
            departing_terminal_ids,
            provider_status,
            prune,
            snapshot,
        })
    }

    /// Record skipped snapshot health before best-effort pruning at the same clock.
    async fn finish_skipped<F, D: LeaderboardVesselSnapshotPersistence>(
        &mut self,
        source: WsfVesselStatusSkipSource<F>,
        provider_status: WsfJsonStatus,
        received_at_ms: i64,
        persistence: &mut D,
    ) -> WsfVesselStatusAsyncResult<F> {
        let snapshot = self.snapshots.record_skipped_refresh(received_at_ms);
        let prune = self.prune(received_at_ms, persistence).await;
        WsfVesselStatusAsyncResult::SkippedNoResponse {
            provider_status,
            prune,
            snapshot,
            source,
        }
    }

    /// Run source-isolated pruning and derive its aggregate outcome.
    async fn prune<D: LeaderboardVesselSnapshotPersistence>(
        &mut self,
        received_at_ms: i64,
        persistence: &mut D,
    ) -> WsfVesselHistoryPruneOutcome {
        self.snapshots
            .prune(
                received_at_ms,
                &DEFAULT_LEADERBOARD_VESSEL_SNAPSHOT_POLICY,
                persistence,
            )
            .await;
        // the snapshot actor sanitizes either persistence or policy failure
        if self.snapshots.runtime_health().prune_healthy {
            WsfVesselHistoryPruneOutcome::Completed
        } else {
            WsfVesselHistoryPruneOutcome::Failed
        }
    }
}

impl Default for WsfVesselStatusAsync {
    /// Construct an unobserved vessel-status actor.
    fn default() -> Self {
        Self::new()
    }
}

/// Construct zero aggregate public-cache counts.
const fn empty_counts() -> WsfVesselStatusCounts {
    WsfVesselStatusCounts {
        at_dock: 0,
        received_vessels: 0,
        skipped_vessels: 0,
        underway: 0,
        updated_vessels: 0,
    }
}

/// Construct final aggregate counts with the source's underway subtraction.
const fn completed_counts(
    received_vessels: usize,
    skipped_vessels: usize,
    updated_vessels: usize,
    at_dock: usize,
) -> WsfVesselStatusCounts {
    WsfVesselStatusCounts {
        at_dock,
        received_vessels,
        skipped_vessels,
        underway: updated_vessels - at_dock,
        updated_vessels,
    }
}

/// Preserve first-seen source order while deduplicating route origins.
fn unique_departing_terminal_ids(locations: &[WsfVesselLocation]) -> Vec<i64> {
    let mut seen = HashSet::new();
    let mut output = Vec::new();
    // JavaScript Set preserves the provider's first-seen insertion order
    for location in locations {
        // only the first occurrence contributes to the log projection
        if seen.insert(location.departing_terminal_id) {
            output.push(location.departing_terminal_id);
        }
    }
    output
}

#[cfg(test)]
#[path = "wsf_vessel_status_async_tests.rs"]
mod tests;
