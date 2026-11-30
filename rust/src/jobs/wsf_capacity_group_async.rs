//! Own one WSF physical capacity group through an explicit async transaction lifecycle.

use std::future::Future;

use crate::persistence::{
    wsf_capacity_crossing_sql::{
        WsfCapacityCrossingAcceptedModel, WsfCapacityCrossingCreateTimestamps,
        WsfCapacityCrossingFindOrCreate, WsfCapacityCrossingModelInput,
        WsfCapacityCrossingNumericError, WsfCapacityCrossingRouteKey, WsfCapacityCrossingRow,
        WsfCapacityCrossingSqlError, WsfCapacityCrossingSqlTransport, WsfCapacityCrossingTimestamp,
        find_or_create_wsf_capacity_crossing, mark_wsf_capacity_predecessors_full,
        prepare_wsf_capacity_crossing_model, update_existing_wsf_capacity_crossing,
    },
    wsf_capacity_observation_insert::{
        CapacityObservationInsertError, CapacityObservationInsertTransport,
        insert_capacity_observations,
    },
};

use super::{
    wsf_capacity_refresh::{CapacityCommittedLink, CapacityGroupStats},
    wsf_capacity_transaction::{
        CapacityCrossingMutation, CapacityRepairObservationState, CapacityTransactionPhase,
        CapacityVesselSnapshot, PreparedCapacityGroup, crossing_departure_delta, crossing_mutation,
        existing_crossing_mutation_values, repair_observation_from_state,
    },
};

/// Identify one route identifier rejected before any Crossing SQL is issued.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfCapacityGroupRouteIdField {
    ArrivalId,
    DepartureId,
}

/// Name one nullable stored field required to write derived repair evidence.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfCapacityGroupStoredField {
    ArrivalId,
    DepartureId,
    DepartureTime,
    HasDriveUp,
    HasReservations,
    IsCancelled,
}

/// Separate actor-side identity rejection from the typed Crossing adapter.
#[derive(Debug, PartialEq)]
pub enum WsfCapacityGroupCrossingError<E> {
    InvalidRouteId(WsfCapacityGroupRouteIdField),
    MissingStoredField(WsfCapacityGroupStoredField),
    Numeric(WsfCapacityCrossingNumericError),
    Sql(WsfCapacityCrossingSqlError<E>),
}

/// Preserve whether an operation failure came from immutable evidence or mutable state.
#[derive(Debug, PartialEq)]
pub enum WsfCapacityGroupOperationError<O, C, K> {
    Observation(CapacityObservationInsertError<O>),
    Crossing(WsfCapacityGroupCrossingError<C>),
    Cache(K),
}

/// Distinguish a confirmed commit from either noncommitted or indeterminate settlement.
#[derive(Debug, PartialEq)]
pub enum WsfCapacityGroupCommitSettlement<E> {
    Committed,
    Failed(E),
    Unknown(E),
}

/// Preserve rollback settlement without replacing the operation that caused it.
#[derive(Debug, PartialEq)]
pub enum WsfCapacityGroupRollback<E> {
    RolledBack,
    Failed(E),
}

/// Identify commit failures that must never expose staged cache publication handles.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfCapacityGroupCommitFailureKind {
    Failed,
    Unknown,
}

/// Retain typed lifecycle evidence and only aggregate staged progress.
#[derive(Debug, PartialEq)]
pub enum WsfCapacityGroupAsyncError<B, O, C, K, M, R> {
    Begin {
        source: B,
    },
    Operation {
        phase: CapacityTransactionPhase,
        processed_arrivals: usize,
        rollback: WsfCapacityGroupRollback<R>,
        source: WsfCapacityGroupOperationError<O, C, K>,
        staged_stats: CapacityGroupStats,
    },
    Commit {
        kind: WsfCapacityGroupCommitFailureKind,
        processed_arrivals: usize,
        source: M,
        staged_stats: CapacityGroupStats,
    },
}

/// Own begin, commit, rollback, and timestamp sampling around typed SQL adapters.
///
/// Dropped operation futures must retire their connection or be driven to a terminal rollback;
/// callers must never reuse an indeterminate transaction or manufacture a retry.
pub trait WsfCapacityGroupTransactionOwner: WsfCapacityCrossingSqlTransport {
    type BeginError;
    type CommitError;
    type RollbackError;
    type BeginFuture<'a>: Future<Output = Result<Self::Transaction, Self::BeginError>> + 'a
    where
        Self: 'a;
    type CommitFuture<'a>: Future<Output = WsfCapacityGroupCommitSettlement<Self::CommitError>> + 'a
    where
        Self: 'a;
    type RollbackFuture<'a>: Future<Output = Result<(), Self::RollbackError>> + 'a
    where
        Self: 'a;

    /// Begin the one managed transaction for this physical arrival group.
    fn begin_capacity_group(&mut self) -> Self::BeginFuture<'_>;

    /// Sample the driver timestamps used by one possible Crossing creation.
    fn crossing_create_timestamps(&mut self) -> WsfCapacityCrossingCreateTimestamps;

    /// Sample the driver timestamp used by one Crossing update or mass repair.
    fn crossing_updated_at(&mut self) -> WsfCapacityCrossingTimestamp;

    /// Settle the transaction exactly once after every arrival succeeds.
    fn commit_capacity_group(&mut self, transaction: Self::Transaction) -> Self::CommitFuture<'_>;

    /// Roll back exactly once after a callback operation rejects.
    fn rollback_capacity_group(
        &mut self,
        transaction: Self::Transaction,
    ) -> Self::RollbackFuture<'_>;
}

/// Bind cached predecessor evidence to the original object published after commit.
pub struct WsfCapacityCachedCrossing<H> {
    pub handle: H,
    pub row: WsfCapacityCachedPredecessorRow,
}

/// Preserve only cached predecessor fields consumed by source predicates and repair evidence.
pub struct WsfCapacityCachedPredecessorRow {
    pub arrival_id: Option<i32>,
    pub capacity_reporting_started_at: Option<i32>,
    pub departure_delta: Option<i32>,
    pub departure_id: Option<i32>,
    pub departure_time: Option<i32>,
    pub drive_up_capacity: Option<i32>,
    pub has_drive_up: Option<bool>,
    pub has_reservations: Option<bool>,
    pub is_cancelled: Option<bool>,
    pub reservable_capacity: Option<i32>,
    pub total_capacity: Option<i32>,
    pub vessel_id: Option<String>,
}

/// Resolve predecessor identity and model predicates from the existing cache only.
pub trait WsfCapacityGroupCache {
    type Error;
    type RepairHandle;

    /// Read the source clock when the cached predecessor's `hasPassed` method runs.
    fn now_seconds(&mut self) -> f64;

    /// Select the prior cached slot without querying persistence.
    fn previous_crossing(
        &mut self,
        departure_id: &str,
        arrival_id: &str,
        departure_time: i64,
    ) -> Result<Option<WsfCapacityCachedCrossing<Self::RepairHandle>>, Self::Error>;
}

/// Hold staged SQL rows and original cached repair handles only after confirmed commit.
#[derive(Debug)]
pub struct WsfCapacityGroupAsyncCommit<S, H> {
    pub links: Vec<CapacityCommittedLink<S, WsfCapacityCrossingRow>>,
    pub repaired_crossings: Vec<H>,
    pub stats: CapacityGroupStats,
}

/// Name the concrete actor result while preserving every injected failure type.
pub type WsfCapacityGroupAsyncFailure<P, K> = WsfCapacityGroupAsyncError<
    <P as WsfCapacityGroupTransactionOwner>::BeginError,
    <<P as WsfCapacityCrossingSqlTransport>::Transaction as CapacityObservationInsertTransport>::Error,
    <P as WsfCapacityCrossingSqlTransport>::Error,
    K,
    <P as WsfCapacityGroupTransactionOwner>::CommitError,
    <P as WsfCapacityGroupTransactionOwner>::RollbackError,
>;

/// Bind one confirmed group commit to its exact persistence failure graph.
pub type WsfCapacityGroupAsyncResult<S, H, P, K> =
    Result<WsfCapacityGroupAsyncCommit<S, H>, WsfCapacityGroupAsyncFailure<P, K>>;

/// Execute one physical group without publishing staged cache handles before commit.
pub async fn execute_wsf_capacity_group<S, P, C>(
    prepared: &PreparedCapacityGroup<S>,
    vessel: Option<&CapacityVesselSnapshot>,
    cache: &mut C,
    persistence: &mut P,
) -> WsfCapacityGroupAsyncResult<S, C::RepairHandle, P, C::Error>
where
    S: Clone,
    P: WsfCapacityGroupTransactionOwner,
    P::Transaction: CapacityObservationInsertTransport,
    C: WsfCapacityGroupCache,
{
    let mut transaction = persistence
        .begin_capacity_group()
        .await
        .map_err(|source| WsfCapacityGroupAsyncError::Begin { source })?;
    let mut stats = CapacityGroupStats::default();
    let direct_observations = prepared
        .arrivals
        .iter()
        .map(|arrival| arrival.direct_observation.clone())
        .collect::<Vec<_>>();
    // all immutable direct evidence precedes every mutable Crossing operation
    if let Err(source) = insert_capacity_observations(&direct_observations, &mut transaction).await
    {
        return Err(rollback_operation(
            persistence,
            transaction,
            CapacityTransactionPhase::InsertDirectObservations,
            0,
            stats,
            WsfCapacityGroupOperationError::Observation(source),
        )
        .await);
    }
    let departure_delta = crossing_departure_delta(
        vessel,
        prepared.input.departure_time,
        &prepared.input.departure_id,
        prepared.input.received_at,
    );
    let mut links = Vec::with_capacity(prepared.arrivals.len());
    let mut repaired_crossings = Vec::new();
    // preserve the source's serial per-arrival mutation order
    for arrival in &prepared.arrivals {
        let base = crossing_mutation(prepared, arrival, vessel, departure_delta);
        let model = match accepted_model(&base) {
            Ok(model) => model,
            Err(source) => {
                return Err(rollback_operation(
                    persistence,
                    transaction,
                    CapacityTransactionPhase::FindOrCreateCrossing,
                    links.len(),
                    stats,
                    WsfCapacityGroupOperationError::Crossing(source),
                )
                .await);
            }
        };
        let found =
            find_or_create_wsf_capacity_crossing(persistence, &mut transaction, &model, |owner| {
                owner.crossing_create_timestamps()
            })
            .await;
        let (mut crossing, was_created) = match found {
            Ok(WsfCapacityCrossingFindOrCreate::Created(crossing)) => (crossing, true),
            Ok(WsfCapacityCrossingFindOrCreate::Found(crossing)) => (crossing, false),
            Err(source) => {
                return Err(rollback_operation(
                    persistence,
                    transaction,
                    CapacityTransactionPhase::FindOrCreateCrossing,
                    links.len(),
                    stats,
                    WsfCapacityGroupOperationError::Crossing(WsfCapacityGroupCrossingError::Sql(
                        source,
                    )),
                )
                .await);
            }
        };
        // created rows already contain defaults while selected rows update in place
        if was_created {
            stats.created_crossings += 1;
        } else {
            let update = existing_crossing_mutation_values(
                base,
                crossing.departure_delta.map(f64::from),
                crossing.capacity_reporting_started_at.map(f64::from),
                prepared,
                departure_delta,
            );
            let model = match accepted_model(&update) {
                Ok(model) => model,
                Err(source) => {
                    return Err(rollback_operation(
                        persistence,
                        transaction,
                        CapacityTransactionPhase::UpdateCrossing,
                        links.len(),
                        stats,
                        WsfCapacityGroupOperationError::Crossing(source),
                    )
                    .await);
                }
            };
            crossing = match update_existing_wsf_capacity_crossing(
                persistence,
                &mut transaction,
                &crossing,
                &model,
                |owner| owner.crossing_updated_at(),
            )
            .await
            {
                Ok(crossing) => crossing,
                Err(source) => {
                    return Err(rollback_operation(
                        persistence,
                        transaction,
                        CapacityTransactionPhase::UpdateCrossing,
                        links.len(),
                        stats,
                        WsfCapacityGroupOperationError::Crossing(
                            WsfCapacityGroupCrossingError::Sql(source),
                        ),
                    )
                    .await);
                }
            };
            stats.updated_crossings += 1;
        }
        let current_is_empty = crossing_is_empty(&crossing);
        // missing schedules retain database state but never inspect a predecessor
        let previous = if arrival.schedule.is_none() {
            stats.missing_schedule_links += 1;
            None
        } else {
            match cache.previous_crossing(
                &prepared.input.departure_id,
                &arrival.arrival_id,
                prepared.input.departure_time,
            ) {
                Ok(previous) => previous,
                Err(source) => {
                    return Err(rollback_operation(
                        persistence,
                        transaction,
                        CapacityTransactionPhase::FindPreviousCrossing,
                        links.len(),
                        stats,
                        WsfCapacityGroupOperationError::Cache(source),
                    )
                    .await);
                }
            }
        };
        // repair only an unpassed nonfull predecessor before a nonempty current row
        if let Some(previous) = previous {
            let has_passed = match crossing_has_passed(&previous.row, || cache.now_seconds()) {
                Ok(has_passed) => has_passed,
                Err(source) => {
                    return Err(rollback_operation(
                        persistence,
                        transaction,
                        CapacityTransactionPhase::FindPreviousCrossing,
                        links.len(),
                        stats,
                        WsfCapacityGroupOperationError::Crossing(source),
                    )
                    .await);
                }
            };
            // every source predicate gates both immutable repair evidence and mutable repair
            if !has_passed && !crossing_is_full(&previous.row) && !current_is_empty {
                let previous_state = match repair_state(&previous.row) {
                    Ok(state) => state,
                    Err(source) => {
                        return Err(rollback_operation(
                            persistence,
                            transaction,
                            CapacityTransactionPhase::InsertRepairObservation,
                            links.len(),
                            stats,
                            WsfCapacityGroupOperationError::Crossing(source),
                        )
                        .await);
                    }
                };
                let repair = repair_observation_from_state(
                    &previous_state,
                    prepared.input.received_at,
                    &prepared.input.allocation_group_id,
                    &prepared.input.poll_id,
                );
                // one derived observation precedes the corresponding mass update
                if let Err(source) = insert_capacity_observations(&[repair], &mut transaction).await
                {
                    return Err(rollback_operation(
                        persistence,
                        transaction,
                        CapacityTransactionPhase::InsertRepairObservation,
                        links.len(),
                        stats,
                        WsfCapacityGroupOperationError::Observation(source),
                    )
                    .await);
                }
                let route = match route_key(&previous_state) {
                    Ok(route) => route,
                    Err(source) => {
                        return Err(rollback_operation(
                            persistence,
                            transaction,
                            CapacityTransactionPhase::MarkPreviousCrossingFull,
                            links.len(),
                            stats,
                            WsfCapacityGroupOperationError::Crossing(source),
                        )
                        .await);
                    }
                };
                let updated_at = persistence.crossing_updated_at();
                // the SQL adapter updates every duplicate key match without selecting again
                if let Err(source) = mark_wsf_capacity_predecessors_full(
                    persistence,
                    &mut transaction,
                    route,
                    updated_at,
                )
                .await
                {
                    return Err(rollback_operation(
                        persistence,
                        transaction,
                        CapacityTransactionPhase::MarkPreviousCrossingFull,
                        links.len(),
                        stats,
                        WsfCapacityGroupOperationError::Crossing(
                            WsfCapacityGroupCrossingError::Sql(source),
                        ),
                    )
                    .await);
                }
                repaired_crossings.push(previous.handle);
                stats.marked_previous_full += 1;
            }
        }
        links.push(CapacityCommittedLink {
            crossing,
            schedule: arrival.schedule.clone(),
            slot_present: arrival.slot_present,
        });
    }
    // only a confirmed commit releases staged handles for cache publication
    match persistence.commit_capacity_group(transaction).await {
        WsfCapacityGroupCommitSettlement::Committed => Ok(WsfCapacityGroupAsyncCommit {
            links,
            repaired_crossings,
            stats,
        }),
        WsfCapacityGroupCommitSettlement::Failed(source) => {
            Err(WsfCapacityGroupAsyncError::Commit {
                kind: WsfCapacityGroupCommitFailureKind::Failed,
                processed_arrivals: links.len(),
                source,
                staged_stats: stats,
            })
        }
        WsfCapacityGroupCommitSettlement::Unknown(source) => {
            Err(WsfCapacityGroupAsyncError::Commit {
                kind: WsfCapacityGroupCommitFailureKind::Unknown,
                processed_arrivals: links.len(),
                source,
                staged_stats: stats,
            })
        }
    }
}

/// Roll back one rejected callback operation and retain both typed failures.
async fn rollback_operation<P, O, C, K>(
    persistence: &mut P,
    transaction: P::Transaction,
    phase: CapacityTransactionPhase,
    processed_arrivals: usize,
    staged_stats: CapacityGroupStats,
    source: WsfCapacityGroupOperationError<O, C, K>,
) -> WsfCapacityGroupAsyncError<P::BeginError, O, C, K, P::CommitError, P::RollbackError>
where
    P: WsfCapacityGroupTransactionOwner,
{
    let rollback = match persistence.rollback_capacity_group(transaction).await {
        Ok(()) => WsfCapacityGroupRollback::RolledBack,
        Err(source) => WsfCapacityGroupRollback::Failed(source),
    };
    WsfCapacityGroupAsyncError::Operation {
        phase,
        processed_arrivals,
        rollback,
        source,
        staged_stats,
    }
}

/// Validate one accepted mutation through the concrete Crossing SQL boundary.
fn accepted_model<E>(
    mutation: &CapacityCrossingMutation,
) -> Result<WsfCapacityCrossingAcceptedModel<'_>, WsfCapacityGroupCrossingError<E>> {
    let route = route_key_from_values(
        &mutation.arrival_id,
        &mutation.departure_id,
        mutation.departure_time,
    )?;
    prepare_wsf_capacity_crossing_model(WsfCapacityCrossingModelInput {
        route,
        departure_delta: mutation.departure_delta,
        drive_up_capacity: mutation.drive_up_capacity,
        capacity_report_updated_at: mutation.capacity_report_updated_at,
        capacity_reporting_started_at: mutation.capacity_reporting_started_at,
        has_drive_up: mutation.has_drive_up,
        has_reservations: mutation.has_reservations,
        is_cancelled: mutation.is_cancelled,
        reservable_capacity: mutation.reservable_capacity,
        total_capacity: mutation.total_capacity,
        vessel_id: mutation.vessel_id.as_deref(),
        vessel_name: mutation.vessel_name.as_deref(),
    })
    .map_err(WsfCapacityGroupCrossingError::Numeric)
}

/// Validate one cached predecessor key without inventing a uniqueness contract.
fn route_key<E>(
    state: &CapacityRepairObservationState,
) -> Result<WsfCapacityCrossingRouteKey, WsfCapacityGroupCrossingError<E>> {
    route_key_from_values(&state.arrival_id, &state.departure_id, state.departure_time)
}

/// Parse only the decimal identifiers originally produced from provider integers.
fn route_key_from_values<E>(
    arrival_id: &str,
    departure_id: &str,
    departure_time: i64,
) -> Result<WsfCapacityCrossingRouteKey, WsfCapacityGroupCrossingError<E>> {
    let arrival_id = arrival_id.parse::<i64>().map_err(|_| {
        WsfCapacityGroupCrossingError::InvalidRouteId(WsfCapacityGroupRouteIdField::ArrivalId)
    })?;
    let departure_id = departure_id.parse::<i64>().map_err(|_| {
        WsfCapacityGroupCrossingError::InvalidRouteId(WsfCapacityGroupRouteIdField::DepartureId)
    })?;
    WsfCapacityCrossingRouteKey::try_new(arrival_id, departure_id, departure_time)
        .map_err(WsfCapacityGroupCrossingError::Numeric)
}

/// Reproduce strict numeric equality after JavaScript null-to-zero addition.
fn crossing_is_empty(row: &WsfCapacityCrossingRow) -> bool {
    let available = i64::from(row.drive_up_capacity.unwrap_or(0))
        + i64::from(row.reservable_capacity.unwrap_or(0));
    row.total_capacity
        .is_some_and(|total| available == i64::from(total))
}

/// Reproduce strict zero checks without treating stored nulls as zero.
fn crossing_is_full(row: &WsfCapacityCachedPredecessorRow) -> bool {
    row.drive_up_capacity == Some(0) && row.reservable_capacity == Some(0)
}

/// Reproduce the cached model's truthy delay addition and strict earlier-than clock check.
fn crossing_has_passed<E>(
    row: &WsfCapacityCachedPredecessorRow,
    now_seconds: impl FnOnce() -> f64,
) -> Result<bool, WsfCapacityGroupCrossingError<E>> {
    let departure_time = required_integer(
        row.departure_time,
        WsfCapacityGroupStoredField::DepartureTime,
    )?;
    let delay = row.departure_delta.filter(|delay| *delay != 0).unwrap_or(0);
    Ok(f64::from(departure_time) + f64::from(delay) < now_seconds())
}

/// Require every nullable stored value needed by the typed repair observation.
fn repair_state<E>(
    row: &WsfCapacityCachedPredecessorRow,
) -> Result<CapacityRepairObservationState, WsfCapacityGroupCrossingError<E>> {
    Ok(CapacityRepairObservationState {
        arrival_id: required_integer(row.arrival_id, WsfCapacityGroupStoredField::ArrivalId)?
            .to_string(),
        capacity_reporting_started_at: row.capacity_reporting_started_at.map(f64::from),
        departure_delta: row.departure_delta.map(f64::from),
        departure_id: required_integer(row.departure_id, WsfCapacityGroupStoredField::DepartureId)?
            .to_string(),
        departure_time: i64::from(required_integer(
            row.departure_time,
            WsfCapacityGroupStoredField::DepartureTime,
        )?),
        has_drive_up: required_boolean(row.has_drive_up, WsfCapacityGroupStoredField::HasDriveUp)?,
        has_reservations: required_boolean(
            row.has_reservations,
            WsfCapacityGroupStoredField::HasReservations,
        )?,
        is_cancelled: required_boolean(row.is_cancelled, WsfCapacityGroupStoredField::IsCancelled)?,
        max_space_count: row.total_capacity.map(f64::from),
        vessel_id: row.vessel_id.clone(),
    })
}

/// Reject a missing stored integer rather than inventing a model default.
fn required_integer<E>(
    value: Option<i32>,
    field: WsfCapacityGroupStoredField,
) -> Result<i32, WsfCapacityGroupCrossingError<E>> {
    value.ok_or(WsfCapacityGroupCrossingError::MissingStoredField(field))
}

/// Reject a missing stored boolean rather than inventing JavaScript truthiness.
fn required_boolean<E>(
    value: Option<bool>,
    field: WsfCapacityGroupStoredField,
) -> Result<bool, WsfCapacityGroupCrossingError<E>> {
    value.ok_or(WsfCapacityGroupCrossingError::MissingStoredField(field))
}

#[cfg(test)]
#[path = "wsf_capacity_group_async_tests.rs"]
mod tests;
