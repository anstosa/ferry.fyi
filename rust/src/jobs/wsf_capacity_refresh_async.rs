//! Compose the actual async WSF capacity provider, cache receipts, and physical groups.

use std::collections::HashMap;

use crate::persistence::{
    wsf_capacity_crossing_sql::WsfCapacityCrossingRow,
    wsf_capacity_observation_insert::CapacityObservationInsertTransport,
};

use super::{
    wsf_capacity_group_async::{
        WsfCapacityGroupAsyncFailure, WsfCapacityGroupCache, WsfCapacityGroupTransactionOwner,
        execute_wsf_capacity_group,
    },
    wsf_capacity_provider::{WsfCapacityAsyncProvider, WsfCapacityOutcome},
    wsf_capacity_refresh::{
        CapacityGroupInput, CapacityGroupStats, add_capacity_group_stats,
        reported_available_capacity, set_affected_schedule,
    },
    wsf_capacity_transaction::{
        CapacityScheduleReceipt, CapacityVesselSnapshot, try_prepare_capacity_group,
    },
    wsf_json_provider::WsfJsonStatus,
    wsf_json_shape::WsfJsonShapeError,
};

/// Supply exact schedule and vessel cache effects around the async group actor.
pub trait WsfCapacityRefreshAsyncCache: WsfCapacityGroupCache {
    type AffectedSchedule;
    type Schedule: Clone;
    type Vessel;

    /// Sample the one receive clock only after a present provider response.
    fn now_ms(&mut self) -> i64;

    /// Allocate the poll and per-group UUIDs in source order.
    fn next_uuid(&mut self) -> String;

    /// Read the cached vessel even when the provider identifier is zero.
    fn find_capacity_vessel(&mut self, provider_vessel_id: &str) -> Option<Self::Vessel>;

    /// Project only the vessel fields consumed by the crossing decision.
    fn capacity_vessel_snapshot(
        &mut self,
        vessel: &Self::Vessel,
    ) -> Result<CapacityVesselSnapshot, Self::Error>;

    /// Decode one WSF departure with the accepted date helper and fallback.
    fn parse_capacity_departure(&mut self, departure: &str) -> Result<i64, Self::Error>;

    /// Capture one schedule and exact slot receipt before opening its group transaction.
    fn capacity_schedule_receipt(
        &mut self,
        departure_id: &str,
        arrival_id: &str,
        departure_time: i64,
    ) -> Result<Option<CapacityScheduleReceipt<Self::Schedule>>, Self::Error>;

    /// Publish the original cached predecessor handle only after confirmed commit.
    fn publish_capacity_repair(&mut self, repaired: Self::RepairHandle) -> Result<(), Self::Error>;

    /// Borrow the original directed schedule key before any slot publication.
    fn capacity_schedule_key(&mut self, schedule: &Self::Schedule) -> String;

    /// Publish one committed row only to the captured slot identity.
    fn link_capacity_slot(
        &mut self,
        schedule: &Self::Schedule,
        crossing: &WsfCapacityCrossingRow,
        vessel: Option<&Self::Vessel>,
    ) -> Result<(), Self::Error>;

    /// Move one target clone into the affected-schedule fanout handle.
    fn take_affected_schedule(&mut self, schedule: Self::Schedule) -> Self::AffectedSchedule;
}

/// Distinguish decoded nullish input from typed upstream unavailability.
#[derive(Debug, PartialEq)]
pub enum WsfCapacityRefreshAsyncSkipSource<F> {
    DecodedNoResponse,
    UpstreamUnavailable { failure: Option<F> },
}

/// Return affected schedules only after every physical group and publication succeeds.
#[derive(Debug)]
pub enum WsfCapacityRefreshAsyncResult<F, S> {
    SkippedNoResponse {
        provider_status: WsfJsonStatus,
        source: WsfCapacityRefreshAsyncSkipSource<F>,
    },
    Refreshed {
        affected_schedules: Vec<S>,
        committed_groups: usize,
        linked_slots: usize,
        provider_status: WsfJsonStatus,
        stats: CapacityGroupStats,
        terminals: usize,
    },
}

/// Preserve typed source failures without exposing entity details in aggregate telemetry.
#[derive(Debug)]
pub enum WsfCapacityRefreshAsyncFailure<L, C, G> {
    ProviderLocal(L),
    ProviderInvalidShape(WsfJsonShapeError),
    Cache(C),
    Group(G),
}

/// Name every outer failure boundary in source order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfCapacityRefreshAsyncPhase {
    Provider,
    ProviderShape,
    VesselProjection,
    DepartureTime,
    ScheduleReceipt,
    GroupTransaction,
    PublishRepair,
    LinkSlot,
}

/// Retain only aggregate committed progress beside one typed source failure.
#[derive(Debug)]
pub struct WsfCapacityRefreshAsyncError<L, C, G> {
    pub committed_groups: usize,
    pub phase: WsfCapacityRefreshAsyncPhase,
    pub provider_status: Option<WsfJsonStatus>,
    pub source: WsfCapacityRefreshAsyncFailure<L, C, G>,
    pub stats: CapacityGroupStats,
}

/// Run the actual provider-to-cache capacity sequence without owning runtime activation.
pub async fn refresh_wsf_capacity_async<P, C, D>(
    provider: &mut P,
    cache: &mut C,
    persistence: &mut D,
) -> Result<
    WsfCapacityRefreshAsyncResult<P::SourceFailure, C::AffectedSchedule>,
    WsfCapacityRefreshAsyncError<
        P::LocalFailure,
        C::Error,
        WsfCapacityGroupAsyncFailure<D, C::Error>,
    >,
>
where
    P: WsfCapacityAsyncProvider,
    C: WsfCapacityRefreshAsyncCache,
    D: WsfCapacityGroupTransactionOwner,
    D::Transaction: CapacityObservationInsertTransport,
{
    let completion = provider.fetch_capacity().await.map_err(|source| {
        capacity_error(
            WsfCapacityRefreshAsyncPhase::Provider,
            0,
            CapacityGroupStats::default(),
            None,
            WsfCapacityRefreshAsyncFailure::ProviderLocal(source),
        )
    })?;
    let (provider_status, outcome) = completion.into_parts();
    apply_capacity_outcome::<P::LocalFailure, C, D, P::SourceFailure>(
        provider_status,
        outcome,
        cache,
        persistence,
    )
    .await
}

/// Apply one sealed terminal provider outcome through cache and transaction effects.
async fn apply_capacity_outcome<L, C, D, F>(
    provider_status: WsfJsonStatus,
    outcome: WsfCapacityOutcome<F>,
    cache: &mut C,
    persistence: &mut D,
) -> Result<
    WsfCapacityRefreshAsyncResult<F, C::AffectedSchedule>,
    WsfCapacityRefreshAsyncError<L, C::Error, WsfCapacityGroupAsyncFailure<D, C::Error>>,
>
where
    C: WsfCapacityRefreshAsyncCache,
    D: WsfCapacityGroupTransactionOwner,
    D::Transaction: CapacityObservationInsertTransport,
{
    let terminals = match outcome {
        WsfCapacityOutcome::Value(Some(terminals)) => terminals,
        WsfCapacityOutcome::Value(None) => {
            return Ok(WsfCapacityRefreshAsyncResult::SkippedNoResponse {
                provider_status,
                source: WsfCapacityRefreshAsyncSkipSource::DecodedNoResponse,
            });
        }
        WsfCapacityOutcome::Unavailable { failure } => {
            return Ok(WsfCapacityRefreshAsyncResult::SkippedNoResponse {
                provider_status,
                source: WsfCapacityRefreshAsyncSkipSource::UpstreamUnavailable { failure },
            });
        }
        WsfCapacityOutcome::InvalidShape(source) => {
            // truthy invalid data crosses the source clock and poll-identity boundary
            let _received_at = cache.now_ms().div_euclid(1_000);
            let _poll_id = cache.next_uuid();
            return Err(capacity_error(
                WsfCapacityRefreshAsyncPhase::ProviderShape,
                0,
                CapacityGroupStats::default(),
                Some(provider_status),
                WsfCapacityRefreshAsyncFailure::ProviderInvalidShape(source),
            ));
        }
    };
    let received_at = cache.now_ms().div_euclid(1_000);
    let poll_id = cache.next_uuid();
    let terminal_count = terminals.len();
    let mut affected_schedule_indices = HashMap::new();
    let mut affected_schedules = Vec::new();
    let mut committed_groups = 0;
    let mut linked_slots = 0;
    let mut stats = CapacityGroupStats::default();
    // terminal records retain provider order
    for terminal in terminals {
        let departure_id = terminal.terminal_id.to_string();
        // departure records retain provider order
        for departure in terminal.departures {
            let provider_vessel_id = departure.vessel_id.to_string();
            let vessel = cache.find_capacity_vessel(&provider_vessel_id);
            let vessel_id = (departure.vessel_id != 0).then_some(provider_vessel_id);
            let departure_time = cache
                .parse_capacity_departure(&departure.departure)
                .map_err(|source| {
                    capacity_error(
                        WsfCapacityRefreshAsyncPhase::DepartureTime,
                        committed_groups,
                        stats,
                        Some(provider_status),
                        WsfCapacityRefreshAsyncFailure::Cache(source),
                    )
                })?;
            // every physical group owns one stable identity and receipt set
            for space in departure.spaces {
                let input = CapacityGroupInput {
                    allocation_group_id: cache.next_uuid(),
                    arrival_ids: space
                        .arrival_terminal_ids
                        .iter()
                        .map(i64::to_string)
                        .collect(),
                    departure_id: departure_id.clone(),
                    departure_time,
                    is_cancelled: departure.is_cancelled,
                    poll_id: poll_id.clone(),
                    received_at,
                    reported_available: reported_available_capacity(&space),
                    space,
                    vessel_id: vessel_id.clone(),
                };
                let vessel_snapshot = vessel
                    .as_ref()
                    .map(|vessel| cache.capacity_vessel_snapshot(vessel))
                    .transpose()
                    .map_err(|source| {
                        capacity_error(
                            WsfCapacityRefreshAsyncPhase::VesselProjection,
                            committed_groups,
                            stats,
                            Some(provider_status),
                            WsfCapacityRefreshAsyncFailure::Cache(source),
                        )
                    })?;
                let prepared = try_prepare_capacity_group(input, |departure, arrival, time| {
                    cache.capacity_schedule_receipt(departure, arrival, time)
                })
                .map_err(|source| {
                    capacity_error(
                        WsfCapacityRefreshAsyncPhase::ScheduleReceipt,
                        committed_groups,
                        stats,
                        Some(provider_status),
                        WsfCapacityRefreshAsyncFailure::Cache(source),
                    )
                })?;
                let commit = execute_wsf_capacity_group(
                    &prepared,
                    vessel_snapshot.as_ref(),
                    cache,
                    persistence,
                )
                .await
                .map_err(|source| {
                    capacity_error(
                        WsfCapacityRefreshAsyncPhase::GroupTransaction,
                        committed_groups,
                        stats,
                        Some(provider_status),
                        WsfCapacityRefreshAsyncFailure::Group(source),
                    )
                })?;
                committed_groups += 1;
                add_capacity_group_stats(&mut stats, commit.stats);
                // predecessor repairs publish before the first committed schedule link
                for repaired in commit.repaired_crossings {
                    cache.publish_capacity_repair(repaired).map_err(|source| {
                        capacity_error(
                            WsfCapacityRefreshAsyncPhase::PublishRepair,
                            committed_groups,
                            stats,
                            Some(provider_status),
                            WsfCapacityRefreshAsyncFailure::Cache(source),
                        )
                    })?;
                }
                // schedule links publish only from the confirmed transaction result
                for link in commit.links {
                    let Some(schedule) = link.schedule else {
                        continue;
                    };
                    let schedule_key = cache.capacity_schedule_key(&schedule);
                    let affected = cache.take_affected_schedule(schedule.clone());
                    set_affected_schedule(
                        &mut affected_schedule_indices,
                        &mut affected_schedules,
                        schedule_key,
                        affected,
                    );
                    // a captured slot counts even when its detached replacement rejects publication
                    if link.slot_present {
                        cache
                            .link_capacity_slot(&schedule, &link.crossing, vessel.as_ref())
                            .map_err(|source| {
                                capacity_error(
                                    WsfCapacityRefreshAsyncPhase::LinkSlot,
                                    committed_groups,
                                    stats,
                                    Some(provider_status),
                                    WsfCapacityRefreshAsyncFailure::Cache(source),
                                )
                            })?;
                        linked_slots += 1;
                    }
                }
            }
        }
    }
    Ok(WsfCapacityRefreshAsyncResult::Refreshed {
        affected_schedules,
        committed_groups,
        linked_slots,
        provider_status,
        stats,
        terminals: terminal_count,
    })
}

/// Construct one phase-tagged failure with only aggregate committed progress.
fn capacity_error<L, C, G>(
    phase: WsfCapacityRefreshAsyncPhase,
    committed_groups: usize,
    stats: CapacityGroupStats,
    provider_status: Option<WsfJsonStatus>,
    source: WsfCapacityRefreshAsyncFailure<L, C, G>,
) -> WsfCapacityRefreshAsyncError<L, C, G> {
    WsfCapacityRefreshAsyncError {
        committed_groups,
        phase,
        provider_status,
        source,
        stats,
    }
}

#[cfg(test)]
#[path = "wsf_capacity_refresh_async_tests.rs"]
mod tests;
