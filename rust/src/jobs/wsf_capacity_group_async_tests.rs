//! Focused async physical capacity-group lifecycle tests.

use super::*;
use crate::{
    jobs::{
        wsf_capacity_refresh::{CapacityGroupInput, WsfCapacitySpace},
        wsf_capacity_transaction::{CapacityScheduleReceipt, try_prepare_capacity_group},
    },
    persistence::{
        wsf_capacity_crossing_sql::{
            WsfCapacityCrossingCommandResult, WsfCapacityCrossingRepairParams,
            WsfCapacityCrossingRouteParams, WsfCapacityCrossingStatement,
        },
        wsf_capacity_observation_insert::{
            CAPACITY_OBSERVATION_INSERT_FIELD_COUNT, CapacityObservationInsertBind,
        },
    },
};
use std::{
    cell::RefCell,
    collections::VecDeque,
    future::{Future, Ready, ready},
    pin::pin,
    rc::Rc,
    task::{Context, Poll, Waker},
};

const DEPARTURE_TIME: i64 = 1_800_000_000;
const RECEIVED_AT: i64 = 1_800_000_100;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Error {
    Begin,
    Commit,
    Find,
    Observation,
    Rollback,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Call {
    Begin,
    CacheClock,
    Commit,
    CreateClock,
    Find(i32),
    Insert,
    Observation(usize),
    Previous,
    Repair,
    RepairClock,
    Rollback,
    Savepoint,
    Update,
    UpdateClock,
}

#[derive(Clone, Copy)]
enum CommitMode {
    Committed,
    Failed,
    Unknown,
}

struct Transaction {
    calls: Rc<RefCell<Vec<Call>>>,
    fail_observation: Option<usize>,
    observation_calls: usize,
}

impl CapacityObservationInsertTransport for Transaction {
    type Error = Error;
    type ExecuteFuture<'a> = Ready<Result<(), Self::Error>>;

    /// Record one typed immutable insert on the open transaction.
    fn execute<'a>(
        &'a mut self,
        _sql: &'a str,
        binds: &'a [CapacityObservationInsertBind<'a>],
    ) -> Self::ExecuteFuture<'a> {
        self.observation_calls += 1;
        self.calls.borrow_mut().push(Call::Observation(
            binds.len() / CAPACITY_OBSERVATION_INSERT_FIELD_COUNT,
        ));
        // fail only the configured source-order insert
        if self.fail_observation == Some(self.observation_calls) {
            ready(Err(Error::Observation))
        } else {
            ready(Ok(()))
        }
    }
}

struct Persistence {
    calls: Rc<RefCell<Vec<Call>>>,
    commit_mode: CommitMode,
    fail_begin: bool,
    fail_find: bool,
    fail_observation: Option<usize>,
    fail_rollback: bool,
    find_rows: VecDeque<Vec<WsfCapacityCrossingRow>>,
    insert_rows: VecDeque<Vec<WsfCapacityCrossingRow>>,
    update_rows: VecDeque<Vec<WsfCapacityCrossingRow>>,
}

impl Persistence {
    /// Construct one successful owner with scripted SQL rows.
    fn new(
        find_rows: Vec<Vec<WsfCapacityCrossingRow>>,
        insert_rows: Vec<Vec<WsfCapacityCrossingRow>>,
    ) -> Self {
        Self {
            calls: Rc::new(RefCell::new(Vec::new())),
            commit_mode: CommitMode::Committed,
            fail_begin: false,
            fail_find: false,
            fail_observation: None,
            fail_rollback: false,
            find_rows: find_rows.into(),
            insert_rows: insert_rows.into(),
            update_rows: VecDeque::new(),
        }
    }
}

impl WsfCapacityCrossingSqlTransport for Persistence {
    type Error = Error;
    type Transaction = Transaction;
    type SavepointFuture<'a> = Ready<Result<(), Self::Error>>;
    type FindFuture<'a> = Ready<Result<Vec<WsfCapacityCrossingRow>, Self::Error>>;
    type InsertFuture<'a> = Ready<Result<Vec<WsfCapacityCrossingRow>, Self::Error>>;
    type UpdateFuture<'a> = Ready<Result<Vec<WsfCapacityCrossingRow>, Self::Error>>;
    type RepairFuture<'a> = Ready<Result<WsfCapacityCrossingCommandResult, Self::Error>>;

    /// Record the nested find-or-create savepoint.
    fn begin_find_or_create_savepoint<'a>(
        &'a mut self,
        _transaction: &'a mut Self::Transaction,
    ) -> Self::SavepointFuture<'a> {
        self.calls.borrow_mut().push(Call::Savepoint);
        ready(Ok(()))
    }

    /// Return the next scripted nonunique lookup result.
    fn find_crossing<'a>(
        &'a mut self,
        _transaction: &'a mut Self::Transaction,
        _sql: &'static str,
        params: WsfCapacityCrossingRouteParams,
    ) -> Self::FindFuture<'a> {
        self.calls.borrow_mut().push(Call::Find(params.arrival_id));
        // model one typed lookup failure without issuing later SQL
        if self.fail_find {
            ready(Err(Error::Find))
        } else {
            ready(Ok(self.find_rows.pop_front().unwrap_or_default()))
        }
    }

    /// Return the next scripted created row.
    fn insert_crossing<'a>(
        &'a mut self,
        _transaction: &'a mut Self::Transaction,
        _statement: &'a WsfCapacityCrossingStatement<'a>,
    ) -> Self::InsertFuture<'a> {
        self.calls.borrow_mut().push(Call::Insert);
        ready(Ok(self.insert_rows.pop_front().unwrap_or_default()))
    }

    /// Return the next scripted updated row.
    fn update_crossing_by_id<'a>(
        &'a mut self,
        _transaction: &'a mut Self::Transaction,
        _statement: &'a WsfCapacityCrossingStatement<'a>,
    ) -> Self::UpdateFuture<'a> {
        self.calls.borrow_mut().push(Call::Update);
        ready(Ok(self.update_rows.pop_front().unwrap_or_default()))
    }

    /// Record the exact mass predecessor repair.
    fn repair_predecessors<'a>(
        &'a mut self,
        _transaction: &'a mut Self::Transaction,
        _sql: &'static str,
        _params: WsfCapacityCrossingRepairParams,
    ) -> Self::RepairFuture<'a> {
        self.calls.borrow_mut().push(Call::Repair);
        ready(Ok(WsfCapacityCrossingCommandResult { affected_rows: 2 }))
    }
}

impl WsfCapacityGroupTransactionOwner for Persistence {
    type BeginError = Error;
    type CommitError = Error;
    type RollbackError = Error;
    type BeginFuture<'a> = Ready<Result<Self::Transaction, Self::BeginError>>;
    type CommitFuture<'a> = Ready<WsfCapacityGroupCommitSettlement<Self::CommitError>>;
    type RollbackFuture<'a> = Ready<Result<(), Self::RollbackError>>;

    /// Begin one fixture transaction or return the configured local failure.
    fn begin_capacity_group(&mut self) -> Self::BeginFuture<'_> {
        self.calls.borrow_mut().push(Call::Begin);
        // begin rejection never creates rollback custody
        if self.fail_begin {
            ready(Err(Error::Begin))
        } else {
            ready(Ok(Transaction {
                calls: Rc::clone(&self.calls),
                fail_observation: self.fail_observation,
                observation_calls: 0,
            }))
        }
    }

    /// Sample one create timestamp only after an actual SELECT miss.
    fn crossing_create_timestamps(&mut self) -> WsfCapacityCrossingCreateTimestamps {
        self.calls.borrow_mut().push(Call::CreateClock);
        WsfCapacityCrossingCreateTimestamps {
            created_at: timestamp(1),
            updated_at: timestamp(1),
        }
    }

    /// Sample one update timestamp only immediately before actual SQL.
    fn crossing_updated_at(&mut self) -> WsfCapacityCrossingTimestamp {
        let call = if self.calls.borrow().last() == Some(&Call::Observation(1)) {
            Call::RepairClock
        } else {
            Call::UpdateClock
        };
        self.calls.borrow_mut().push(call);
        timestamp(2)
    }

    /// Settle the scripted commit without an actor-owned retry.
    fn commit_capacity_group(&mut self, _transaction: Self::Transaction) -> Self::CommitFuture<'_> {
        self.calls.borrow_mut().push(Call::Commit);
        ready(match self.commit_mode {
            CommitMode::Committed => WsfCapacityGroupCommitSettlement::Committed,
            CommitMode::Failed => WsfCapacityGroupCommitSettlement::Failed(Error::Commit),
            CommitMode::Unknown => WsfCapacityGroupCommitSettlement::Unknown(Error::Commit),
        })
    }

    /// Settle one rollback while retaining a configured cleanup failure.
    fn rollback_capacity_group(
        &mut self,
        _transaction: Self::Transaction,
    ) -> Self::RollbackFuture<'_> {
        self.calls.borrow_mut().push(Call::Rollback);
        // rollback failure remains secondary to the operation source
        if self.fail_rollback {
            ready(Err(Error::Rollback))
        } else {
            ready(Ok(()))
        }
    }
}

struct Cache {
    calls: Rc<RefCell<Vec<Call>>>,
    now_seconds: f64,
    previous: Option<WsfCapacityCachedCrossing<u8>>,
}

impl WsfCapacityGroupCache for Cache {
    type Error = Error;
    type RepairHandle = u8;

    /// Sample the exact has-passed clock after cached predecessor selection.
    fn now_seconds(&mut self) -> f64 {
        self.calls.borrow_mut().push(Call::CacheClock);
        self.now_seconds
    }

    /// Return the original cached object handle beside its retained row evidence.
    fn previous_crossing(
        &mut self,
        _departure_id: &str,
        _arrival_id: &str,
        _departure_time: i64,
    ) -> Result<Option<WsfCapacityCachedCrossing<Self::RepairHandle>>, Self::Error> {
        self.calls.borrow_mut().push(Call::Previous);
        Ok(self.previous.take())
    }
}

/// Drive only immediately ready fixture futures without an async runtime.
fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    let waker = Waker::noop();
    let mut context = Context::from_waker(waker);
    // every injected fixture future is immediately ready
    match future.as_mut().poll(&mut context) {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("fixture future unexpectedly pending"),
    }
}

/// Construct one exact database timestamp.
const fn timestamp(unix_micros: i64) -> WsfCapacityCrossingTimestamp {
    WsfCapacityCrossingTimestamp { unix_micros }
}

/// Construct one complete Crossing row with caller-selected capacity facts.
fn row(
    id: i32,
    arrival_id: i32,
    departure_time: i32,
    drive_up: Option<i32>,
    reservable: Option<i32>,
    total: Option<i32>,
) -> WsfCapacityCrossingRow {
    WsfCapacityCrossingRow {
        id,
        arrival_id: Some(arrival_id),
        departure_delta: None,
        departure_id: Some(1),
        departure_time: Some(departure_time),
        drive_up_capacity: drive_up,
        capacity_report_updated_at: Some(RECEIVED_AT as i32),
        capacity_reporting_started_at: Some(RECEIVED_AT as i32),
        has_drive_up: Some(true),
        has_reservations: Some(true),
        is_cancelled: Some(false),
        reservable_capacity: reservable,
        total_capacity: total,
        vessel_id: Some("9".to_owned()),
        vessel_name: None,
        created_at: timestamp(0),
        updated_at: timestamp(0),
    }
}

/// Construct stable prepared evidence with source-order arrival schedule receipts.
fn prepared_group(arrivals: &[i64]) -> PreparedCapacityGroup<String> {
    let input = CapacityGroupInput {
        allocation_group_id: "11111111-1111-4111-8111-111111111111".to_owned(),
        arrival_ids: arrivals.iter().map(i64::to_string).collect(),
        departure_id: "1".to_owned(),
        departure_time: DEPARTURE_TIME,
        is_cancelled: false,
        poll_id: "22222222-2222-4222-8222-222222222222".to_owned(),
        received_at: RECEIVED_AT,
        reported_available: Some(70.0),
        space: WsfCapacitySpace {
            arrival_terminal_ids: arrivals.to_vec(),
            display_drive_up_space: true,
            display_reservable_space: true,
            drive_up_space_count: Some(50.0),
            max_space_count: 100.0,
            reservable_space_count: Some(20.0),
        },
        vessel_id: Some("9".to_owned()),
    };
    try_prepare_capacity_group(input, |_departure, arrival, _time| {
        Ok::<_, ()>((arrival == "2").then(|| CapacityScheduleReceipt {
            schedule: "schedule-2".to_owned(),
            slot: None,
        }))
    })
    .unwrap()
}

/// Construct one qualifying delayed cached predecessor and its stable object identity.
fn predecessor(calls: &Rc<RefCell<Vec<Call>>>) -> Cache {
    let mut previous = row(70, 2, 1_799_996_400, Some(20), Some(10), Some(100));
    previous.departure_delta = Some(5_000);
    Cache {
        calls: Rc::clone(calls),
        now_seconds: RECEIVED_AT as f64,
        previous: Some(WsfCapacityCachedCrossing {
            handle: 77,
            row: WsfCapacityCachedPredecessorRow {
                arrival_id: previous.arrival_id,
                capacity_reporting_started_at: previous.capacity_reporting_started_at,
                departure_delta: previous.departure_delta,
                departure_id: previous.departure_id,
                departure_time: previous.departure_time,
                drive_up_capacity: previous.drive_up_capacity,
                has_drive_up: previous.has_drive_up,
                has_reservations: previous.has_reservations,
                is_cancelled: previous.is_cancelled,
                reservable_capacity: previous.reservable_capacity,
                total_capacity: previous.total_capacity,
                vessel_id: previous.vessel_id,
            },
        }),
    }
}

/// Preserve direct evidence, serial writes, repair ordering, and post-commit custody.
#[test]
fn commits_complete_group_in_source_order() {
    let prepared = prepared_group(&[2, 3]);
    let current_two = row(2, 2, DEPARTURE_TIME as i32, Some(50), Some(20), Some(100));
    let current_three = row(3, 3, DEPARTURE_TIME as i32, Some(50), Some(20), Some(100));
    let mut persistence = Persistence::new(
        vec![Vec::new(), Vec::new()],
        vec![vec![current_two], vec![current_three]],
    );
    let mut cache = predecessor(&persistence.calls);
    let commit = block_on(execute_wsf_capacity_group(
        &prepared,
        None,
        &mut cache,
        &mut persistence,
    ))
    .unwrap();
    assert_eq!(commit.links.len(), 2);
    assert_eq!(commit.repaired_crossings, vec![77]);
    assert_eq!(
        commit.stats,
        CapacityGroupStats {
            created_crossings: 2,
            marked_previous_full: 1,
            missing_schedule_links: 1,
            updated_crossings: 0,
        }
    );
    assert_eq!(
        *persistence.calls.borrow(),
        vec![
            Call::Begin,
            Call::Observation(2),
            Call::Savepoint,
            Call::Find(2),
            Call::CreateClock,
            Call::Insert,
            Call::Previous,
            Call::CacheClock,
            Call::Observation(1),
            Call::RepairClock,
            Call::Repair,
            Call::Savepoint,
            Call::Find(3),
            Call::CreateClock,
            Call::Insert,
            Call::Commit,
        ]
    );
}

/// Avoid sampling create or update clocks when a found row is unchanged.
#[test]
fn found_unchanged_row_does_not_sample_sql_clock() {
    let prepared = prepared_group(&[3]);
    let found = row(3, 3, DEPARTURE_TIME as i32, Some(50), Some(20), Some(100));
    let mut persistence = Persistence::new(vec![vec![found]], Vec::new());
    let mut cache = Cache {
        calls: Rc::clone(&persistence.calls),
        now_seconds: RECEIVED_AT as f64,
        previous: None,
    };
    let commit = block_on(execute_wsf_capacity_group(
        &prepared,
        None,
        &mut cache,
        &mut persistence,
    ))
    .unwrap();
    assert_eq!(commit.stats.updated_crossings, 1);
    assert_eq!(
        *persistence.calls.borrow(),
        vec![
            Call::Begin,
            Call::Observation(1),
            Call::Savepoint,
            Call::Find(3),
            Call::Commit,
        ]
    );
}

/// Roll back direct-evidence failure before any mutable Crossing work.
#[test]
fn direct_observation_failure_rolls_back_without_crossing_work() {
    let prepared = prepared_group(&[2]);
    let mut persistence = Persistence::new(Vec::new(), Vec::new());
    persistence.fail_observation = Some(1);
    let mut cache = predecessor(&persistence.calls);
    let error = block_on(execute_wsf_capacity_group(
        &prepared,
        None,
        &mut cache,
        &mut persistence,
    ))
    .unwrap_err();
    assert!(matches!(
        error,
        WsfCapacityGroupAsyncError::Operation {
            phase: CapacityTransactionPhase::InsertDirectObservations,
            processed_arrivals: 0,
            rollback: WsfCapacityGroupRollback::RolledBack,
            ..
        }
    ));
    assert_eq!(
        *persistence.calls.borrow(),
        vec![Call::Begin, Call::Observation(1), Call::Rollback]
    );
}

/// Retain both the first SQL rejection and a later rollback rejection.
#[test]
fn crossing_failure_retains_rollback_failure() {
    let prepared = prepared_group(&[2]);
    let mut persistence = Persistence::new(Vec::new(), Vec::new());
    persistence.fail_find = true;
    persistence.fail_rollback = true;
    let mut cache = predecessor(&persistence.calls);
    let error = block_on(execute_wsf_capacity_group(
        &prepared,
        None,
        &mut cache,
        &mut persistence,
    ))
    .unwrap_err();
    assert!(matches!(
        error,
        WsfCapacityGroupAsyncError::Operation {
            phase: CapacityTransactionPhase::FindOrCreateCrossing,
            rollback: WsfCapacityGroupRollback::Failed(Error::Rollback),
            source: WsfCapacityGroupOperationError::Crossing(WsfCapacityGroupCrossingError::Sql(
                WsfCapacityCrossingSqlError::Find(Error::Find)
            )),
            ..
        }
    ));
    assert_eq!(persistence.calls.borrow().last(), Some(&Call::Rollback));
}

/// Stop between repair evidence and mutable repair when the singleton insert rejects.
#[test]
fn repair_observation_failure_rolls_back_before_mass_update() {
    let prepared = prepared_group(&[2]);
    let current = row(2, 2, DEPARTURE_TIME as i32, Some(50), Some(20), Some(100));
    let mut persistence = Persistence::new(vec![Vec::new()], vec![vec![current]]);
    persistence.fail_observation = Some(2);
    let mut cache = predecessor(&persistence.calls);
    let error = block_on(execute_wsf_capacity_group(
        &prepared,
        None,
        &mut cache,
        &mut persistence,
    ))
    .unwrap_err();
    assert!(matches!(
        error,
        WsfCapacityGroupAsyncError::Operation {
            phase: CapacityTransactionPhase::InsertRepairObservation,
            processed_arrivals: 0,
            staged_stats: CapacityGroupStats {
                created_crossings: 1,
                marked_previous_full: 0,
                ..
            },
            ..
        }
    ));
    assert!(!persistence.calls.borrow().contains(&Call::Repair));
    assert_eq!(persistence.calls.borrow().last(), Some(&Call::Rollback));
}

/// Return neither staged links nor repair handles for failed and unknown commits.
#[test]
fn commit_failure_and_unknown_never_roll_back_or_publish() {
    // verify both terminal commit rejection classifications
    for (mode, expected) in [
        (
            CommitMode::Failed,
            WsfCapacityGroupCommitFailureKind::Failed,
        ),
        (
            CommitMode::Unknown,
            WsfCapacityGroupCommitFailureKind::Unknown,
        ),
    ] {
        let prepared = prepared_group(&[3]);
        let current = row(3, 3, DEPARTURE_TIME as i32, Some(50), Some(20), Some(100));
        let mut persistence = Persistence::new(vec![Vec::new()], vec![vec![current]]);
        persistence.commit_mode = mode;
        let mut cache = Cache {
            calls: Rc::clone(&persistence.calls),
            now_seconds: RECEIVED_AT as f64,
            previous: None,
        };
        let error = block_on(execute_wsf_capacity_group(
            &prepared,
            None,
            &mut cache,
            &mut persistence,
        ))
        .unwrap_err();
        assert!(matches!(
            error,
            WsfCapacityGroupAsyncError::Commit {
                kind,
                processed_arrivals: 1,
                ..
            } if kind == expected
        ));
        assert!(!persistence.calls.borrow().contains(&Call::Rollback));
        assert_eq!(persistence.calls.borrow().last(), Some(&Call::Commit));
    }
}

/// Preserve null counts, nullable totals, and missing predecessor time rejection.
#[test]
fn nullable_crossing_semantics_remain_source_exact() {
    let prepared = prepared_group(&[2]);
    let current = row(2, 2, DEPARTURE_TIME as i32, None, None, Some(0));
    let mut persistence = Persistence::new(vec![Vec::new()], vec![vec![current]]);
    let mut cache = predecessor(&persistence.calls);
    let commit = block_on(execute_wsf_capacity_group(
        &prepared,
        None,
        &mut cache,
        &mut persistence,
    ))
    .unwrap();
    assert!(commit.repaired_crossings.is_empty());
    assert_eq!(commit.stats.marked_previous_full, 0);
    assert_eq!(
        persistence
            .calls
            .borrow()
            .iter()
            .filter(|call| matches!(call, Call::Observation(_)))
            .count(),
        1
    );

    let prepared = prepared_group(&[2]);
    let current = row(2, 2, DEPARTURE_TIME as i32, Some(50), Some(20), Some(100));
    let mut persistence = Persistence::new(vec![Vec::new()], vec![vec![current]]);
    let mut cache = predecessor(&persistence.calls);
    cache.previous.as_mut().unwrap().row.total_capacity = None;
    let commit = block_on(execute_wsf_capacity_group(
        &prepared,
        None,
        &mut cache,
        &mut persistence,
    ))
    .unwrap();
    assert_eq!(commit.repaired_crossings, vec![77]);

    let prepared = prepared_group(&[2]);
    let current = row(2, 2, DEPARTURE_TIME as i32, Some(50), Some(20), Some(100));
    let mut persistence = Persistence::new(vec![Vec::new()], vec![vec![current]]);
    let mut cache = predecessor(&persistence.calls);
    cache.previous.as_mut().unwrap().row.departure_time = None;
    let error = block_on(execute_wsf_capacity_group(
        &prepared,
        None,
        &mut cache,
        &mut persistence,
    ))
    .unwrap_err();
    assert!(matches!(
        error,
        WsfCapacityGroupAsyncError::Operation {
            phase: CapacityTransactionPhase::FindPreviousCrossing,
            source: WsfCapacityGroupOperationError::Crossing(
                WsfCapacityGroupCrossingError::MissingStoredField(
                    WsfCapacityGroupStoredField::DepartureTime
                )
            ),
            ..
        }
    ));
    assert!(!persistence.calls.borrow().contains(&Call::CacheClock));
}
