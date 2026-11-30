//! verify exact held capacity-observation retention transactions

use super::*;
use crate::persistence::capacity_observation_sql::CapacityObservationStatementRole;
use std::collections::VecDeque;

#[derive(Clone, Debug, Eq, PartialEq)]
enum Event {
    Begin,
    Select { cutoff: i64, limit: u32 },
    Delete(Vec<i64>),
    Commit,
    DiscardBegin,
    DiscardCommit,
    DiscardRollback,
    Rollback,
}

struct Database {
    begin: VecDeque<Result<(), &'static str>>,
    commit: VecDeque<Result<(), &'static str>>,
    delete: VecDeque<Result<u64, &'static str>>,
    discard_begin: VecDeque<Result<(), &'static str>>,
    discard_commit: VecDeque<Result<(), &'static str>>,
    discard_rollback: VecDeque<Result<(), &'static str>>,
    events: Vec<Event>,
    rollback: VecDeque<Result<(), &'static str>>,
    select: VecDeque<Result<Vec<i64>, &'static str>>,
}

impl Database {
    /// construct one fully successful scripted port
    fn new(selections: impl IntoIterator<Item = Vec<i64>>) -> Self {
        let select = selections.into_iter().map(Ok).collect::<VecDeque<_>>();
        let count = select.len();
        Self {
            begin: (0..count).map(|_| Ok(())).collect(),
            commit: (0..count).map(|_| Ok(())).collect(),
            delete: VecDeque::new(),
            discard_begin: VecDeque::new(),
            discard_commit: VecDeque::new(),
            discard_rollback: VecDeque::new(),
            events: Vec::new(),
            rollback: VecDeque::new(),
            select,
        }
    }
}

impl CapacityObservationRetentionDatabase for Database {
    type Error = &'static str;

    /// observe exact begin SQL
    fn begin(&mut self, statement: CapacityObservationStatement) -> Result<(), Self::Error> {
        assert_eq!(statement.role, CapacityObservationStatementRole::Begin);
        self.events.push(Event::Begin);
        self.begin.pop_front().unwrap_or(Ok(()))
    }

    /// observe failed-begin disposal
    fn discard_failed_begin(&mut self) -> Result<(), Self::Error> {
        self.events.push(Event::DiscardBegin);
        self.discard_begin.pop_front().unwrap_or(Ok(()))
    }

    /// observe strict cutoff and ordered limit selection
    fn select_expired_ids(
        &mut self,
        statement: CapacityObservationStatement,
        cutoff_seconds: i64,
        limit: u32,
    ) -> Result<Vec<i64>, Self::Error> {
        assert_eq!(
            statement.role,
            CapacityObservationStatementRole::SelectExpiredIds
        );
        assert!(statement.sql.contains("\"receivedAt\" < $1"));
        assert!(statement.sql.contains("ORDER BY \"receivedAt\" ASC"));
        assert!(statement.sql.ends_with("FOR UPDATE SKIP LOCKED"));
        self.events.push(Event::Select {
            cutoff: cutoff_seconds,
            limit,
        });
        self.select.pop_front().unwrap_or(Ok(Vec::new()))
    }

    /// observe only exact selected ids
    fn delete_selected_ids(
        &mut self,
        statement: CapacityObservationStatement,
        ids: &[i64],
    ) -> Result<u64, Self::Error> {
        assert_eq!(
            statement.role,
            CapacityObservationStatementRole::DeleteSelectedIds
        );
        assert!(statement.sql.contains("ANY($1::bigint[])"));
        self.events.push(Event::Delete(ids.to_vec()));
        self.delete.pop_front().unwrap_or(Ok(ids.len() as u64))
    }

    /// observe exact commit SQL
    fn commit(&mut self, statement: CapacityObservationStatement) -> Result<(), Self::Error> {
        assert_eq!(statement.role, CapacityObservationStatementRole::Commit);
        self.events.push(Event::Commit);
        self.commit.pop_front().unwrap_or(Ok(()))
    }

    /// observe unknown-commit disposal
    fn discard_failed_commit(&mut self) -> Result<(), Self::Error> {
        self.events.push(Event::DiscardCommit);
        self.discard_commit.pop_front().unwrap_or(Ok(()))
    }

    /// observe known-error rollback
    fn rollback(&mut self, statement: CapacityObservationStatement) -> Result<(), Self::Error> {
        assert_eq!(statement.role, CapacityObservationStatementRole::Rollback);
        self.events.push(Event::Rollback);
        self.rollback.pop_front().unwrap_or(Ok(()))
    }

    /// observe failed-rollback disposal
    fn discard_failed_rollback(&mut self) -> Result<(), Self::Error> {
        self.events.push(Event::DiscardRollback);
        self.discard_rollback.pop_front().unwrap_or(Ok(()))
    }
}

/// construct one exact batch fixture
fn batch(limit: u32) -> RetentionBatch {
    RetentionBatch {
        batch_index: 0,
        cutoff_seconds: 1_965_440_000,
        limit,
    }
}

/// prove exact locked ids are deleted and committed once
#[test]
fn deletes_only_selected_ids_in_one_transaction() {
    let mut database = Database::new([vec![7, 3]]);
    assert_eq!(
        execute_capacity_observation_retention_batch(&mut database, batch(2)),
        Ok(2)
    );
    assert_eq!(
        database.events,
        vec![
            Event::Begin,
            Event::Select {
                cutoff: 1_965_440_000,
                limit: 2,
            },
            Event::Delete(vec![7, 3]),
            Event::Commit,
        ]
    );
}

/// prove empty selection commits without delete
#[test]
fn empty_selection_commits_without_delete() {
    let mut database = Database::new([Vec::new()]);
    assert_eq!(
        execute_capacity_observation_retention_batch(&mut database, batch(2)),
        Ok(0)
    );
    assert_eq!(
        database.events,
        vec![
            Event::Begin,
            Event::Select {
                cutoff: 1_965_440_000,
                limit: 2,
            },
            Event::Commit,
        ]
    );
}

/// prove each store call owns an independent transaction
#[test]
fn adapter_reopens_each_bounded_batch() {
    let mut database = Database::new([vec![1, 2], vec![3]]);
    let mut adapter = CapacityObservationRetentionAdapter::new(&mut database);
    assert_eq!(adapter.delete_expired_batch(batch(2)), Ok(2));
    assert_eq!(adapter.delete_expired_batch(batch(2)), Ok(1));
    assert_eq!(
        database
            .events
            .iter()
            .filter(|event| matches!(event, Event::Begin))
            .count(),
        2
    );
    assert_eq!(
        database
            .events
            .iter()
            .filter(|event| matches!(event, Event::Commit))
            .count(),
        2
    );
}

/// prove over-limit selection rolls back without delete
#[test]
fn over_limit_selection_rolls_back() {
    let mut database = Database::new([vec![1, 2, 3]]);
    assert_eq!(
        execute_capacity_observation_retention_batch(&mut database, batch(2)),
        Err(CapacityObservationRetentionAdapterError::Policy {
            source: CapacityObservationRetentionAdapterPolicyError::SelectedCardinality {
                limit: 2,
                observed: 3,
            },
            rollback_failure: None,
            discard_failure: None,
        })
    );
    assert_eq!(database.events.last(), Some(&Event::Rollback));
    assert!(
        !database
            .events
            .iter()
            .any(|event| matches!(event, Event::Delete(_)))
    );
}

/// prove duplicate ids roll back without delete
#[test]
fn duplicate_ids_roll_back() {
    let mut database = Database::new([vec![9, 9]]);
    assert_eq!(
        execute_capacity_observation_retention_batch(&mut database, batch(2)),
        Err(CapacityObservationRetentionAdapterError::Policy {
            source: CapacityObservationRetentionAdapterPolicyError::DuplicateSelectedId { id: 9 },
            rollback_failure: None,
            discard_failure: None,
        })
    );
    assert_eq!(database.events.last(), Some(&Event::Rollback));
}

/// prove delete cardinality mismatch rolls back
#[test]
fn delete_cardinality_mismatch_rolls_back() {
    let mut database = Database::new([vec![1, 2]]);
    database.delete.push_back(Ok(1));
    assert_eq!(
        execute_capacity_observation_retention_batch(&mut database, batch(2)),
        Err(CapacityObservationRetentionAdapterError::Policy {
            source: CapacityObservationRetentionAdapterPolicyError::DeleteCardinality {
                expected: 2,
                observed: 1,
            },
            rollback_failure: None,
            discard_failure: None,
        })
    );
    assert_eq!(database.events.last(), Some(&Event::Rollback));
}

/// prove known driver failure rolls back once
#[test]
fn select_failure_rolls_back_once() {
    let mut database = Database::new([]);
    database.select.push_back(Err("select failed"));
    assert_eq!(
        execute_capacity_observation_retention_batch(&mut database, batch(2)),
        Err(CapacityObservationRetentionAdapterError::Driver {
            phase: CapacityObservationRetentionAdapterPhase::SelectExpiredIds,
            source: "select failed",
            rollback_failure: None,
            discard_failure: None,
        })
    );
    assert_eq!(database.events.last(), Some(&Event::Rollback));
}

/// prove a failed rollback discards the unsafe connection
#[test]
fn rollback_failure_discards_connection_state() {
    let mut database = Database::new([]);
    database.select.push_back(Err("select failed"));
    database.rollback.push_back(Err("rollback failed"));
    database.discard_rollback.push_back(Err("discard failed"));
    assert_eq!(
        execute_capacity_observation_retention_batch(&mut database, batch(2)),
        Err(CapacityObservationRetentionAdapterError::Driver {
            phase: CapacityObservationRetentionAdapterPhase::SelectExpiredIds,
            source: "select failed",
            rollback_failure: Some("rollback failed"),
            discard_failure: Some("discard failed"),
        })
    );
    assert_eq!(
        database.events,
        vec![
            Event::Begin,
            Event::Select {
                cutoff: 1_965_440_000,
                limit: 2,
            },
            Event::Rollback,
            Event::DiscardRollback,
        ]
    );
}

/// prove unknown commit discards without rollback or retry
#[test]
fn commit_failure_discards_without_rollback() {
    let mut database = Database::new([vec![1]]);
    database.commit.clear();
    database.commit.push_back(Err("commit unknown"));
    assert_eq!(
        execute_capacity_observation_retention_batch(&mut database, batch(2)),
        Err(CapacityObservationRetentionAdapterError::CommitUnknown {
            source: "commit unknown",
            discard_failure: None,
        })
    );
    assert_eq!(database.events.last(), Some(&Event::DiscardCommit));
    assert!(
        !database
            .events
            .iter()
            .any(|event| matches!(event, Event::Rollback))
    );
    assert_eq!(
        database
            .events
            .iter()
            .filter(|event| matches!(event, Event::Begin))
            .count(),
        1
    );
}

/// prove failed begin discards without transaction statements
#[test]
fn begin_failure_discards_connection_state() {
    let mut database = Database::new([]);
    database.begin.push_back(Err("begin unknown"));
    assert_eq!(
        execute_capacity_observation_retention_batch(&mut database, batch(2)),
        Err(CapacityObservationRetentionAdapterError::Begin {
            source: "begin unknown",
            discard_failure: None,
        })
    );
    assert_eq!(database.events, vec![Event::Begin, Event::DiscardBegin]);
}
