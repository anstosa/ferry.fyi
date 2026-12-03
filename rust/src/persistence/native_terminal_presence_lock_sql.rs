//! Prepared PostgreSQL plans for candidate terminal-presence materialization and locking.

extern crate alloc;

use alloc::string::String;

use super::{
    automatic_enrollment_cleanup::EnrollmentCleanupDateMilliseconds,
    native_enrollment_sql::{NativeEnrollmentModelClock, NativeEnrollmentSubject},
};

pub const FIND_NATIVE_TERMINAL_PRESENCE_SQL: &str = concat!(
    "SELECT \"id\", \"subject\", \"terminalId\", \"exitedAt\", ",
    "\"lastCreditedAt\", \"lastObservedAt\" ",
    "FROM \"LeaderboardTerminalPresences\" ",
    "WHERE \"subject\" = $1 AND \"terminalId\" = $2"
);

pub const INSERT_NATIVE_TERMINAL_PRESENCE_SQL: &str = concat!(
    "INSERT INTO \"LeaderboardTerminalPresences\" (",
    "\"subject\", \"terminalId\", \"exitedAt\", \"lastCreditedAt\", ",
    "\"lastObservedAt\", \"createdAt\", \"updatedAt\") VALUES (",
    "$1, $2, NULL, NULL, NULL, $3, $3) ",
    // contain both migration-proven uniqueness cases before the exact scoped reread
    "ON CONFLICT DO NOTHING RETURNING ",
    "\"id\", \"subject\", \"terminalId\", \"exitedAt\", ",
    "\"lastCreditedAt\", \"lastObservedAt\""
);

pub const LOCK_NATIVE_TERMINAL_PRESENCE_SQL: &str = concat!(
    "SELECT \"id\", \"subject\", \"terminalId\", \"exitedAt\", ",
    "\"lastCreditedAt\", \"lastObservedAt\" ",
    "FROM \"LeaderboardTerminalPresences\" ",
    "WHERE \"id\" = $1 AND \"subject\" = $2 AND \"terminalId\" = $3 FOR UPDATE"
);

/// Preserve an opaque terminal identifier already bound by candidate admission.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeTerminalPresenceTerminalId<'a>(&'a str);

impl<'a> NativeTerminalPresenceTerminalId<'a> {
    /// Bind the original terminal identifier without imposing a new storage constraint.
    pub const fn new(value: &'a str) -> Self {
        Self(value)
    }

    /// Return the exact terminal text used by every plan phase.
    pub const fn as_str(self) -> &'a str {
        self.0
    }
}

/// Carry any PostgreSQL INTEGER primary key accepted by the existing table schema.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeTerminalPresenceRowId(i32);

impl NativeTerminalPresenceRowId {
    /// Preserve the raw row identity because the migration has no positivity check.
    pub const fn new(value: i32) -> Self {
        Self(value)
    }

    /// Return the unchanged INTEGER bind.
    pub const fn get(self) -> i32 {
        self.0
    }
}

/// Represent one fully identified presence row returned by a prepared phase.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StoredNativeTerminalPresenceRow {
    pub id: NativeTerminalPresenceRowId,
    pub subject: String,
    pub terminal_id: String,
    pub exited_at: Option<EnrollmentCleanupDateMilliseconds>,
    pub last_credited_at: Option<EnrollmentCleanupDateMilliseconds>,
    pub last_observed_at: Option<EnrollmentCleanupDateMilliseconds>,
}

/// Name the physical PostgreSQL types used by the three presence plans.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeTerminalPresenceLockPostgresType {
    Integer,
    Text,
    TimestampWithTimeZone,
}

/// Preserve semantic bind ownership and exact positional order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeTerminalPresenceLockBind<'a> {
    RowId(i32),
    Subject(&'a str),
    TerminalId(&'a str),
    ModelTimestampMilliseconds(i64),
}

impl NativeTerminalPresenceLockBind<'_> {
    /// Return the existing database type for this semantic bind.
    pub const fn postgres_type(self) -> NativeTerminalPresenceLockPostgresType {
        // keep all identity and model-time conversions explicit
        match self {
            Self::RowId(_) => NativeTerminalPresenceLockPostgresType::Integer,
            Self::Subject(_) | Self::TerminalId(_) => NativeTerminalPresenceLockPostgresType::Text,
            Self::ModelTimestampMilliseconds(_) => {
                NativeTerminalPresenceLockPostgresType::TimestampWithTimeZone
            }
        }
    }
}

/// Bound the number of rows each phase may return.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeTerminalPresenceLockRows {
    AtMostOne,
    ExactlyOne,
}

impl NativeTerminalPresenceLockRows {
    /// Reject ambiguous selectors and missing final locks.
    pub const fn accepts(self, actual: usize) -> bool {
        match self {
            Self::AtMostOne => actual <= 1,
            Self::ExactlyOne => actual == 1,
        }
    }
}

/// Require every phase to execute on the already held candidate-receipt transaction.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeTerminalPresenceLockScope {
    CallerHeldReceiptTransaction,
}

/// Couple each source-ordered phase to its exact typed values.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeTerminalPresenceLockPlan<'a> {
    Lookup {
        subject: NativeEnrollmentSubject<'a>,
        terminal_id: NativeTerminalPresenceTerminalId<'a>,
    },
    Insert {
        subject: NativeEnrollmentSubject<'a>,
        terminal_id: NativeTerminalPresenceTerminalId<'a>,
        model_clock: NativeEnrollmentModelClock,
    },
    Lock {
        row_id: NativeTerminalPresenceRowId,
        subject: NativeEnrollmentSubject<'a>,
        terminal_id: NativeTerminalPresenceTerminalId<'a>,
    },
}

impl<'a> NativeTerminalPresenceLockPlan<'a> {
    /// Return the immutable prepared statement for this phase.
    pub const fn statement(self) -> &'static str {
        // preserve the blind lookup, optional insert and mandatory reload order
        match self {
            Self::Lookup { .. } => FIND_NATIVE_TERMINAL_PRESENCE_SQL,
            Self::Insert { .. } => INSERT_NATIVE_TERMINAL_PRESENCE_SQL,
            Self::Lock { .. } => LOCK_NATIVE_TERMINAL_PRESENCE_SQL,
        }
    }

    /// Return all typed binds in PostgreSQL placeholder order.
    pub fn binds(self) -> [Option<NativeTerminalPresenceLockBind<'a>>; 3] {
        // pad the two-bind lookup without allocating
        match self {
            Self::Lookup {
                subject,
                terminal_id,
            } => [
                Some(NativeTerminalPresenceLockBind::Subject(subject.as_str())),
                Some(NativeTerminalPresenceLockBind::TerminalId(
                    terminal_id.as_str(),
                )),
                None,
            ],
            Self::Insert {
                subject,
                terminal_id,
                model_clock,
            } => [
                Some(NativeTerminalPresenceLockBind::Subject(subject.as_str())),
                Some(NativeTerminalPresenceLockBind::TerminalId(
                    terminal_id.as_str(),
                )),
                Some(NativeTerminalPresenceLockBind::ModelTimestampMilliseconds(
                    model_clock.get(),
                )),
            ],
            Self::Lock {
                row_id,
                subject,
                terminal_id,
            } => [
                Some(NativeTerminalPresenceLockBind::RowId(row_id.get())),
                Some(NativeTerminalPresenceLockBind::Subject(subject.as_str())),
                Some(NativeTerminalPresenceLockBind::TerminalId(
                    terminal_id.as_str(),
                )),
            ],
        }
    }

    /// Return the number of concrete placeholders for this phase.
    pub const fn bind_count(self) -> usize {
        match self {
            Self::Lookup { .. } => 2,
            Self::Insert { .. } | Self::Lock { .. } => 3,
        }
    }

    /// Return the exact phase cardinality contract.
    pub const fn rows(self) -> NativeTerminalPresenceLockRows {
        match self {
            Self::Lookup { .. } | Self::Insert { .. } => NativeTerminalPresenceLockRows::AtMostOne,
            Self::Lock { .. } => NativeTerminalPresenceLockRows::ExactlyOne,
        }
    }

    /// Keep every statement on the outer receipt transaction.
    pub const fn scope(self) -> NativeTerminalPresenceLockScope {
        NativeTerminalPresenceLockScope::CallerHeldReceiptTransaction
    }
}

/// Build the initial unblocked identity lookup used by source `findOrCreate`.
pub const fn native_terminal_presence_lookup_plan<'a>(
    subject: NativeEnrollmentSubject<'a>,
    terminal_id: NativeTerminalPresenceTerminalId<'a>,
) -> NativeTerminalPresenceLockPlan<'a> {
    NativeTerminalPresenceLockPlan::Lookup {
        subject,
        terminal_id,
    }
}

/// Build one null-chronology insert whose unique conflicts remain transaction-safe.
pub const fn native_terminal_presence_insert_plan<'a>(
    subject: NativeEnrollmentSubject<'a>,
    terminal_id: NativeTerminalPresenceTerminalId<'a>,
    model_clock: NativeEnrollmentModelClock,
) -> NativeTerminalPresenceLockPlan<'a> {
    NativeTerminalPresenceLockPlan::Insert {
        subject,
        terminal_id,
        model_clock,
    }
}

/// Reload and lock the same primary key under the same candidate identity.
pub const fn native_terminal_presence_lock_plan<'a>(
    row_id: NativeTerminalPresenceRowId,
    subject: NativeEnrollmentSubject<'a>,
    terminal_id: NativeTerminalPresenceTerminalId<'a>,
) -> NativeTerminalPresenceLockPlan<'a> {
    NativeTerminalPresenceLockPlan::Lock {
        row_id,
        subject,
        terminal_id,
    }
}

#[cfg(test)]
#[path = "native_terminal_presence_lock_sql_tests.rs"]
mod tests;
