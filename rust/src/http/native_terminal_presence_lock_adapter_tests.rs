use super::*;
use crate::persistence::{
    automatic_enrollment_cleanup::EnrollmentCleanupDateMilliseconds,
    native_terminal_presence_lock_sql::{
        NativeTerminalPresenceLockBind, NativeTerminalPresenceLockScope,
    },
};

const SUBJECT: &str = "auth0|opaque-subject";
const TERMINAL_ID: &str = "7";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Scenario {
    Found,
    Created,
    ConflictRecovered,
    ConflictMissing,
    AmbiguousLookup,
    InsertFailure,
    LockMissing,
    LockSubstitute,
    WrongLookupIdentity,
}

#[derive(Default)]
struct Transaction {
    active: bool,
}

struct Driver {
    lookup_count: usize,
    scenario: Scenario,
    trace: Vec<&'static str>,
}

impl Driver {
    /// Create one driver whose transaction lifecycle remains external.
    fn new(scenario: Scenario) -> Self {
        Self {
            lookup_count: 0,
            scenario,
            trace: Vec::new(),
        }
    }
}

/// Build one stored row with distinguishable locked chronology.
fn row(id: i32, subject: &str, terminal_id: &str) -> StoredNativeTerminalPresenceRow {
    StoredNativeTerminalPresenceRow {
        id: NativeTerminalPresenceRowId::new(id),
        subject: subject.into(),
        terminal_id: terminal_id.into(),
        exited_at: Some(EnrollmentCleanupDateMilliseconds::new(11).unwrap()),
        last_credited_at: Some(EnrollmentCleanupDateMilliseconds::new(12).unwrap()),
        last_observed_at: Some(EnrollmentCleanupDateMilliseconds::new(13).unwrap()),
    }
}

impl NativeTerminalPresenceLockSqlDriver for Driver {
    type Error = &'static str;
    type Transaction = Transaction;

    /// Execute one deterministic phase while asserting the same active transaction and scope.
    fn execute(
        &mut self,
        transaction: &mut Transaction,
        plan: NativeTerminalPresenceLockPlan<'_>,
    ) -> Result<Vec<StoredNativeTerminalPresenceRow>, Self::Error> {
        assert!(transaction.active);
        assert_eq!(
            plan.scope(),
            NativeTerminalPresenceLockScope::CallerHeldReceiptTransaction
        );
        match plan {
            NativeTerminalPresenceLockPlan::Lookup { .. } => {
                self.trace.push("lookup");
                self.lookup_count += 1;
                // ambiguous evidence is rejected before any insert or lock
                if self.scenario == Scenario::AmbiguousLookup {
                    return Ok(vec![
                        row(1, SUBJECT, TERMINAL_ID),
                        row(2, SUBJECT, TERMINAL_ID),
                    ]);
                }
                // expose a mismatched decode only to prove the adapter rejects it
                if self.scenario == Scenario::WrongLookupIdentity {
                    return Ok(vec![row(5, "auth0|other", TERMINAL_ID)]);
                }
                let found = match self.scenario {
                    Scenario::Found => {
                        (self.lookup_count == 1).then(|| row(-8, SUBJECT, TERMINAL_ID))
                    }
                    Scenario::ConflictRecovered => {
                        (self.lookup_count == 2).then(|| row(4, SUBJECT, TERMINAL_ID))
                    }
                    Scenario::Created
                    | Scenario::ConflictMissing
                    | Scenario::InsertFailure
                    | Scenario::LockMissing
                    | Scenario::LockSubstitute
                    | Scenario::WrongLookupIdentity
                    | Scenario::AmbiguousLookup => None,
                };
                Ok(found.into_iter().collect())
            }
            NativeTerminalPresenceLockPlan::Insert { model_clock, .. } => {
                self.trace.push("insert");
                assert_eq!(model_clock.get(), 1_800_000_000_123);
                // propagate transport or statement failures without conflict recovery
                if self.scenario == Scenario::InsertFailure {
                    return Err("insert failed");
                }
                let inserted = match self.scenario {
                    Scenario::Created | Scenario::LockMissing | Scenario::LockSubstitute => {
                        Some(row(3, SUBJECT, TERMINAL_ID))
                    }
                    Scenario::ConflictRecovered | Scenario::ConflictMissing => None,
                    Scenario::Found | Scenario::AmbiguousLookup | Scenario::InsertFailure => {
                        panic!("unexpected insert")
                    }
                    Scenario::WrongLookupIdentity => panic!("unexpected insert"),
                };
                Ok(inserted.into_iter().collect())
            }
            NativeTerminalPresenceLockPlan::Lock {
                row_id,
                subject,
                terminal_id,
            } => {
                self.trace.push("lock");
                assert_eq!(subject.as_str(), SUBJECT);
                assert_eq!(terminal_id.as_str(), TERMINAL_ID);
                let locked = match self.scenario {
                    Scenario::Found => Some(row(-8, SUBJECT, TERMINAL_ID)),
                    Scenario::Created | Scenario::ConflictRecovered => {
                        Some(row(row_id.get(), SUBJECT, TERMINAL_ID))
                    }
                    Scenario::LockMissing => None,
                    Scenario::LockSubstitute => Some(row(99, SUBJECT, TERMINAL_ID)),
                    Scenario::ConflictMissing
                    | Scenario::AmbiguousLookup
                    | Scenario::InsertFailure => panic!("unexpected lock"),
                    Scenario::WrongLookupIdentity => panic!("unexpected lock"),
                };
                Ok(locked.into_iter().collect())
            }
        }
    }
}

#[derive(Default)]
struct Clock {
    fail: bool,
    samples: usize,
}

impl NativeTerminalPresenceLockModelClock for Clock {
    type Error = &'static str;

    /// Return the sole model timestamp permitted by the fixture.
    fn sample_model_clock(&mut self) -> Result<NativeEnrollmentModelClock, Self::Error> {
        self.samples += 1;
        // clock failure stops before the insert plan exists
        if self.fail {
            return Err("clock failed");
        }
        Ok(NativeEnrollmentModelClock::new(
            EnrollmentCleanupDateMilliseconds::new(1_800_000_000_123).unwrap(),
        ))
    }
}

/// Existing rows skip model time and lock the exact raw primary key.
#[test]
fn existing_presence_locks_without_sampling_insert_clock() {
    let mut transaction = Transaction { active: true };
    let mut adapter =
        NativeTerminalPresenceLockAdapter::new(Driver::new(Scenario::Found), Clock::default());
    let locked = adapter
        .materialize_and_lock(&mut transaction, SUBJECT, TERMINAL_ID)
        .unwrap();
    assert_eq!(locked.id(), NativeTerminalPresenceRowId::new(-8));
    assert_eq!(
        (locked.subject(), locked.terminal_id()),
        (SUBJECT, TERMINAL_ID)
    );
    assert_eq!(
        (
            locked.exited_at(),
            locked.last_credited_at(),
            locked.last_observed_at(),
        ),
        (Some(11), Some(12), Some(13))
    );
    let (driver, clock) = adapter.into_parts();
    assert_eq!(driver.trace, ["lookup", "lock"]);
    assert_eq!(clock.samples, 0);
    assert!(transaction.active);
}

/// Missing rows use one clock sample, insert null chronology and lock the returned key.
#[test]
fn missing_presence_inserts_once_then_locks() {
    let mut transaction = Transaction { active: true };
    let mut adapter =
        NativeTerminalPresenceLockAdapter::new(Driver::new(Scenario::Created), Clock::default());
    let locked = adapter
        .materialize_and_lock(&mut transaction, SUBJECT, TERMINAL_ID)
        .unwrap();
    assert_eq!(locked.id(), NativeTerminalPresenceRowId::new(3));
    let (driver, clock) = adapter.into_parts();
    assert_eq!(driver.trace, ["lookup", "insert", "lock"]);
    assert_eq!(clock.samples, 1);
}

/// A contained uniqueness result rereads only the requested identity before locking it.
#[test]
fn contained_conflict_requires_scoped_recovery() {
    let mut transaction = Transaction { active: true };
    let mut adapter = NativeTerminalPresenceLockAdapter::new(
        Driver::new(Scenario::ConflictRecovered),
        Clock::default(),
    );
    let locked = adapter
        .materialize_and_lock(&mut transaction, SUBJECT, TERMINAL_ID)
        .unwrap();
    assert_eq!(locked.id(), NativeTerminalPresenceRowId::new(4));
    let (driver, clock) = adapter.into_parts();
    assert_eq!(driver.trace, ["lookup", "insert", "lookup", "lock"]);
    assert_eq!(driver.lookup_count, 2);
    assert_eq!(clock.samples, 1);
}

/// An empty conflict reread cannot fabricate a presence or fall back to another key.
#[test]
fn conflict_without_scoped_row_fails_closed() {
    let mut transaction = Transaction { active: true };
    let mut adapter = NativeTerminalPresenceLockAdapter::new(
        Driver::new(Scenario::ConflictMissing),
        Clock::default(),
    );
    assert_eq!(
        adapter.materialize_and_lock(&mut transaction, SUBJECT, TERMINAL_ID),
        Err(NativeTerminalPresenceLockAdapterError::MissingConflictRecovery)
    );
    let (driver, clock) = adapter.into_parts();
    assert_eq!(driver.trace, ["lookup", "insert", "lookup"]);
    assert_eq!(clock.samples, 1);
}

/// Ambiguous lookup and infrastructure failure stop before downstream lock work.
#[test]
fn ambiguous_or_failed_phases_do_not_continue() {
    // check cardinality and infrastructure failures independently
    for (scenario, expected, trace) in [
        (
            Scenario::AmbiguousLookup,
            NativeTerminalPresenceLockAdapterError::UnexpectedRowCount {
                phase: NativeTerminalPresenceLockPhase::Lookup,
                actual: 2,
            },
            &["lookup"][..],
        ),
        (
            Scenario::InsertFailure,
            NativeTerminalPresenceLockAdapterError::Driver {
                phase: NativeTerminalPresenceLockPhase::Insert,
                error: "insert failed",
            },
            &["lookup", "insert"][..],
        ),
    ] {
        let mut transaction = Transaction { active: true };
        let mut adapter =
            NativeTerminalPresenceLockAdapter::new(Driver::new(scenario), Clock::default());
        assert_eq!(
            adapter.materialize_and_lock(&mut transaction, SUBJECT, TERMINAL_ID),
            Err(expected)
        );
        let (driver, _) = adapter.into_parts();
        assert_eq!(driver.trace, trace);
    }
}

/// Clock and decoded-identity failures stop before any insert or final lock.
#[test]
fn clock_or_identity_failure_cannot_materialize_a_presence() {
    let mut transaction = Transaction { active: true };
    let mut clock_failure = NativeTerminalPresenceLockAdapter::new(
        Driver::new(Scenario::Created),
        Clock {
            fail: true,
            samples: 0,
        },
    );
    assert_eq!(
        clock_failure.materialize_and_lock(&mut transaction, SUBJECT, TERMINAL_ID),
        Err(NativeTerminalPresenceLockAdapterError::Clock(
            "clock failed"
        ))
    );
    let (driver, clock) = clock_failure.into_parts();
    assert_eq!(driver.trace, ["lookup"]);
    assert_eq!(clock.samples, 1);

    let mut identity_failure = NativeTerminalPresenceLockAdapter::new(
        Driver::new(Scenario::WrongLookupIdentity),
        Clock::default(),
    );
    assert_eq!(
        identity_failure.materialize_and_lock(&mut transaction, SUBJECT, TERMINAL_ID),
        Err(NativeTerminalPresenceLockAdapterError::IdentityMismatch(
            NativeTerminalPresenceLockPhase::Lookup,
        ))
    );
    let (driver, clock) = identity_failure.into_parts();
    assert_eq!(driver.trace, ["lookup"]);
    assert_eq!(clock.samples, 0);
}

/// Final reload absence and primary-key substitution both abort the outer transaction.
#[test]
fn mandatory_final_lock_cannot_disappear_or_substitute_identity() {
    // check absence and identity substitution at the mandatory reload boundary
    for (scenario, expected) in [
        (
            Scenario::LockMissing,
            NativeTerminalPresenceLockAdapterError::UnexpectedRowCount {
                phase: NativeTerminalPresenceLockPhase::Lock,
                actual: 0,
            },
        ),
        (
            Scenario::LockSubstitute,
            NativeTerminalPresenceLockAdapterError::LockedRowMismatch,
        ),
    ] {
        let mut transaction = Transaction { active: true };
        let mut adapter =
            NativeTerminalPresenceLockAdapter::new(Driver::new(scenario), Clock::default());
        assert_eq!(
            adapter.materialize_and_lock(&mut transaction, SUBJECT, TERMINAL_ID),
            Err(expected)
        );
        let (driver, clock) = adapter.into_parts();
        assert_eq!(driver.trace, ["lookup", "insert", "lock"]);
        assert_eq!(clock.samples, 1);
    }
}

/// The typed plans preserve exact physical PostgreSQL bind categories.
#[test]
fn bind_types_match_the_existing_schema() {
    assert_eq!(
        NativeTerminalPresenceLockBind::RowId(-1).postgres_type(),
        crate::persistence::native_terminal_presence_lock_sql::NativeTerminalPresenceLockPostgresType::Integer
    );
    assert_eq!(
        NativeTerminalPresenceLockBind::Subject(SUBJECT).postgres_type(),
        crate::persistence::native_terminal_presence_lock_sql::NativeTerminalPresenceLockPostgresType::Text
    );
    assert_eq!(
        NativeTerminalPresenceLockBind::ModelTimestampMilliseconds(1).postgres_type(),
        crate::persistence::native_terminal_presence_lock_sql::NativeTerminalPresenceLockPostgresType::TimestampWithTimeZone
    );
}
