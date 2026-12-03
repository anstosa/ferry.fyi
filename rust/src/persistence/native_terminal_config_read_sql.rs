//! Prepared PostgreSQL reads for immutable native terminal configuration history.

use super::automatic_enrollment_cleanup::EnrollmentCleanupDateMilliseconds;

const JAVASCRIPT_MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;

pub const SELECT_CURRENT_NATIVE_TERMINAL_CONFIG_SQL: &str = concat!(
    "SELECT \"activatedAt\", \"configGeneration\", \"contentHash\", ",
    "\"generatedAt\", \"regionJson\", \"retainUntil\", \"schemaVersion\" ",
    "FROM \"LeaderboardAutomaticTerminalConfigs\" ",
    "WHERE \"activatedAt\" <= $1 ",
    "ORDER BY \"configGeneration\" DESC LIMIT 1"
);

pub const SELECT_HISTORICAL_NATIVE_TERMINAL_CONFIG_SQL: &str = concat!(
    "SELECT \"activatedAt\", \"configGeneration\", \"contentHash\", ",
    "\"generatedAt\", \"regionJson\", \"retainUntil\", \"schemaVersion\" ",
    "FROM \"LeaderboardAutomaticTerminalConfigs\" ",
    "WHERE \"configGeneration\" = $1 LIMIT 1"
);

/// Carry one exact positive JavaScript-safe BIGINT generation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeTerminalConfigGeneration(u64);

impl NativeTerminalConfigGeneration {
    /// Match the source's positive safe-integer generation normalization.
    pub const fn new(value: u64) -> Option<Self> {
        // terminal generations start at one and remain exactly representable in JavaScript
        if value == 0 || value > JAVASCRIPT_MAX_SAFE_INTEGER {
            return None;
        }
        Some(Self(value))
    }

    /// Return the exact safe generation value.
    pub const fn get(self) -> u64 {
        self.0
    }

    /// Return the exact PostgreSQL BIGINT bind representation.
    const fn database_value(self) -> i64 {
        self.0 as i64
    }
}

/// Name the driver type required by each prepared bind.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeTerminalConfigReadPostgresType {
    BigInt,
    TimestampWithTimeZone,
}

/// Preserve the semantic ownership of one positional bind.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeTerminalConfigReadBind {
    ActivatedAtOrBeforeMilliseconds(i64),
    ConfigGeneration(i64),
}

impl NativeTerminalConfigReadBind {
    /// Return the existing PostgreSQL column type for this bind.
    pub const fn postgres_type(self) -> NativeTerminalConfigReadPostgresType {
        // map only the two source selector fields
        match self {
            Self::ActivatedAtOrBeforeMilliseconds(_) => {
                NativeTerminalConfigReadPostgresType::TimestampWithTimeZone
            }
            Self::ConfigGeneration(_) => NativeTerminalConfigReadPostgresType::BigInt,
        }
    }
}

/// Require every selector to return no more than one immutable row.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeTerminalConfigReadRows {
    AtMostOne,
}

impl NativeTerminalConfigReadRows {
    /// Reject any adapter result that violates primary-key or LIMIT cardinality.
    pub const fn accepts(self, actual: u64) -> bool {
        // both selectors permit absence but never multiple rows
        match self {
            Self::AtMostOne => actual <= 1,
        }
    }
}

/// Preserve whether the source selector must share the receipt transaction.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeTerminalConfigReadScope {
    IndependentRead,
    CallerHeldReceiptTransaction,
}

/// Couple one immutable statement with its bind, scope and row contract.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeTerminalConfigReadPlan {
    pub statement: &'static str,
    pub bind: NativeTerminalConfigReadBind,
    pub rows: NativeTerminalConfigReadRows,
    pub scope: NativeTerminalConfigReadScope,
}

/// Select the latest generation active at the caller's database clock.
pub const fn current_native_terminal_config_plan(
    database_clock: EnrollmentCleanupDateMilliseconds,
) -> NativeTerminalConfigReadPlan {
    NativeTerminalConfigReadPlan {
        statement: SELECT_CURRENT_NATIVE_TERMINAL_CONFIG_SQL,
        bind: NativeTerminalConfigReadBind::ActivatedAtOrBeforeMilliseconds(database_clock.get()),
        rows: NativeTerminalConfigReadRows::AtMostOne,
        scope: NativeTerminalConfigReadScope::IndependentRead,
    }
}

/// Select one exact historical generation inside the held receipt transaction.
pub const fn historical_native_terminal_config_plan(
    generation: NativeTerminalConfigGeneration,
) -> NativeTerminalConfigReadPlan {
    NativeTerminalConfigReadPlan {
        statement: SELECT_HISTORICAL_NATIVE_TERMINAL_CONFIG_SQL,
        bind: NativeTerminalConfigReadBind::ConfigGeneration(generation.database_value()),
        rows: NativeTerminalConfigReadRows::AtMostOne,
        scope: NativeTerminalConfigReadScope::CallerHeldReceiptTransaction,
    }
}

#[cfg(test)]
#[path = "native_terminal_config_read_sql_tests.rs"]
mod tests;
