//! execute one capacity-observation retention batch in an exact held transaction

use std::collections::HashSet;

use crate::{
    jobs::capacity_observation_retention::{CapacityObservationRetentionStore, RetentionBatch},
    persistence::capacity_observation_sql::{
        BATCH_ROLLBACK, BEGIN, COMMIT, CapacityObservationStatement, DELETE_SELECTED_IDS,
        SELECT_EXPIRED_IDS,
    },
};

/// expose only the driver calls used by one held retention transaction
pub trait CapacityObservationRetentionDatabase {
    type Error;

    /// begin one independent transaction
    fn begin(&mut self, statement: CapacityObservationStatement) -> Result<(), Self::Error>;

    /// discard uncertain connection state after failed begin
    fn discard_failed_begin(&mut self) -> Result<(), Self::Error>;

    /// select ordered locked bigint ids under the held transaction
    fn select_expired_ids(
        &mut self,
        statement: CapacityObservationStatement,
        cutoff_seconds: i64,
        limit: u32,
    ) -> Result<Vec<i64>, Self::Error>;

    /// delete only the exact selected bigint ids
    fn delete_selected_ids(
        &mut self,
        statement: CapacityObservationStatement,
        ids: &[i64],
    ) -> Result<u64, Self::Error>;

    /// commit the held transaction
    fn commit(&mut self, statement: CapacityObservationStatement) -> Result<(), Self::Error>;

    /// discard uncertain connection state after failed commit
    fn discard_failed_commit(&mut self) -> Result<(), Self::Error>;

    /// roll back one known pre-commit failure
    fn rollback(&mut self, statement: CapacityObservationStatement) -> Result<(), Self::Error>;

    /// discard connection state when rollback itself fails
    fn discard_failed_rollback(&mut self) -> Result<(), Self::Error>;
}

/// name each driver boundary with distinct cleanup behavior
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CapacityObservationRetentionAdapterPhase {
    Begin,
    SelectExpiredIds,
    DeleteSelectedIds,
    Commit,
}

/// reject decoded rows or affected counts outside the locked scope
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CapacityObservationRetentionAdapterPolicyError {
    SelectedCardinality { limit: u32, observed: usize },
    DuplicateSelectedId { id: i64 },
    DeleteCardinality { expected: usize, observed: u64 },
}

/// preserve original driver or policy failure and exact cleanup outcome
#[derive(Debug, Eq, PartialEq)]
pub enum CapacityObservationRetentionAdapterError<E> {
    Begin {
        source: E,
        discard_failure: Option<E>,
    },
    Driver {
        phase: CapacityObservationRetentionAdapterPhase,
        source: E,
        rollback_failure: Option<E>,
        discard_failure: Option<E>,
    },
    Policy {
        source: CapacityObservationRetentionAdapterPolicyError,
        rollback_failure: Option<E>,
        discard_failure: Option<E>,
    },
    CommitUnknown {
        source: E,
        discard_failure: Option<E>,
    },
}

/// lend one database port to the existing bounded retention loop
pub struct CapacityObservationRetentionAdapter<'a, D> {
    database: &'a mut D,
}

impl<'a, D> CapacityObservationRetentionAdapter<'a, D> {
    /// bind one injected transaction port
    pub const fn new(database: &'a mut D) -> Self {
        Self { database }
    }
}

impl<D> CapacityObservationRetentionStore for CapacityObservationRetentionAdapter<'_, D>
where
    D: CapacityObservationRetentionDatabase,
{
    type Error = CapacityObservationRetentionAdapterError<D::Error>;

    /// execute one independent select-delete transaction without retry
    fn delete_expired_batch(&mut self, batch: RetentionBatch) -> Result<u32, Self::Error> {
        execute_capacity_observation_retention_batch(self.database, batch)
    }
}

/// execute one exact held transaction for the existing batch request
pub fn execute_capacity_observation_retention_batch<D>(
    database: &mut D,
    batch: RetentionBatch,
) -> Result<u32, CapacityObservationRetentionAdapterError<D::Error>>
where
    D: CapacityObservationRetentionDatabase,
{
    // failed begin owns uncertain connection state rather than a rollback attempt
    if let Err(source) = database.begin(BEGIN) {
        return Err(CapacityObservationRetentionAdapterError::Begin {
            source,
            discard_failure: database.discard_failed_begin().err(),
        });
    }
    let ids =
        match database.select_expired_ids(SELECT_EXPIRED_IDS, batch.cutoff_seconds, batch.limit) {
            Ok(ids) => ids,
            Err(source) => {
                return Err(rollback_driver_failure(
                    database,
                    CapacityObservationRetentionAdapterPhase::SelectExpiredIds,
                    source,
                ));
            }
        };
    // selected rows cannot exceed the bound used by the locked query
    if ids.len() > batch.limit as usize {
        return Err(rollback_policy_failure(
            database,
            CapacityObservationRetentionAdapterPolicyError::SelectedCardinality {
                limit: batch.limit,
                observed: ids.len(),
            },
        ));
    }
    let mut unique = HashSet::with_capacity(ids.len());
    // duplicate decoded ids could widen affected-count interpretation
    for id in &ids {
        if !unique.insert(*id) {
            return Err(rollback_policy_failure(
                database,
                CapacityObservationRetentionAdapterPolicyError::DuplicateSelectedId { id: *id },
            ));
        }
    }
    // an empty locked selection commits without issuing delete
    if ids.is_empty() {
        commit_capacity_observation_batch(database)?;
        return Ok(0);
    }
    let deleted = match database.delete_selected_ids(DELETE_SELECTED_IDS, &ids) {
        Ok(deleted) => deleted,
        Err(source) => {
            return Err(rollback_driver_failure(
                database,
                CapacityObservationRetentionAdapterPhase::DeleteSelectedIds,
                source,
            ));
        }
    };
    // the pinned table has no delete filter or trigger, so count drift fails closed
    if deleted != ids.len() as u64 {
        return Err(rollback_policy_failure(
            database,
            CapacityObservationRetentionAdapterPolicyError::DeleteCardinality {
                expected: ids.len(),
                observed: deleted,
            },
        ));
    }
    commit_capacity_observation_batch(database)?;
    Ok(ids.len() as u32)
}

/// commit once and discard unknown commit state without rollback
fn commit_capacity_observation_batch<D>(
    database: &mut D,
) -> Result<(), CapacityObservationRetentionAdapterError<D::Error>>
where
    D: CapacityObservationRetentionDatabase,
{
    // a commit error is ambiguous and cannot be retried or rolled back
    if let Err(source) = database.commit(COMMIT) {
        return Err(CapacityObservationRetentionAdapterError::CommitUnknown {
            source,
            discard_failure: database.discard_failed_commit().err(),
        });
    }
    Ok(())
}

/// roll back one known driver failure while preserving cleanup failure
fn rollback_driver_failure<D>(
    database: &mut D,
    phase: CapacityObservationRetentionAdapterPhase,
    source: D::Error,
) -> CapacityObservationRetentionAdapterError<D::Error>
where
    D: CapacityObservationRetentionDatabase,
{
    let rollback_failure = database.rollback(BATCH_ROLLBACK).err();
    // a failed rollback leaves the connection unsafe for reuse
    let discard_failure = rollback_failure
        .as_ref()
        .and_then(|_| database.discard_failed_rollback().err());
    CapacityObservationRetentionAdapterError::Driver {
        phase,
        source,
        rollback_failure,
        discard_failure,
    }
}

/// roll back one decoded-scope policy failure
fn rollback_policy_failure<D>(
    database: &mut D,
    source: CapacityObservationRetentionAdapterPolicyError,
) -> CapacityObservationRetentionAdapterError<D::Error>
where
    D: CapacityObservationRetentionDatabase,
{
    let rollback_failure = database.rollback(BATCH_ROLLBACK).err();
    // a failed rollback leaves the connection unsafe for reuse
    let discard_failure = rollback_failure
        .as_ref()
        .and_then(|_| database.discard_failed_rollback().err());
    CapacityObservationRetentionAdapterError::Policy {
        source,
        rollback_failure,
        discard_failure,
    }
}

#[cfg(test)]
#[path = "capacity_observation_retention_adapter_tests.rs"]
mod tests;
