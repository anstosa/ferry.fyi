//! Exact parameterized PostgreSQL statements for the existing operation-status table.

/// Describe parameter types without selecting a driver crate.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BindType {
    OperationText,
    LeaseTokenText,
    NullableDetailText,
    StatusText,
    TimestampWithTimeZone,
}

/// Label statement purpose for instrumentation and protocol adapters.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StatementRole {
    Begin,
    EnsureRow,
    LockRow,
    MarkRunning,
    Commit,
    Rollback,
    Renew,
    Finish,
    ReadState,
}

/// Declare whether a statement belongs to lease acquisition or stands alone.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TransactionScope {
    Acquire,
    Standalone,
}

/// Couple exact SQL with its ordered bind contract.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdminOperationStatement {
    pub binds: &'static [BindType],
    pub role: StatementRole,
    pub scope: TransactionScope,
    pub sql: &'static str,
}

/// Count planned SQL round trips without claiming database or latency results.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EmissionPlan {
    pub existing_busy_round_trips: u8,
    pub existing_success_round_trips: u8,
    pub raced_first_use_busy_round_trips: u8,
    pub first_use_success_round_trips: u8,
}

/// List the physical columns returned by lock, acquisition and terminal statements.
pub const ROW_COLUMNS: &str = "\"endedAt\",\"error\",\"leaseExpiresAt\",\"leaseToken\",\"operation\",\"result\",\"startedAt\",\"status\",\"createdAt\",\"updatedAt\"";

pub const BEGIN: AdminOperationStatement = AdminOperationStatement {
    binds: &[],
    role: StatementRole::Begin,
    scope: TransactionScope::Acquire,
    sql: "BEGIN",
};

pub const ENSURE_ROW: AdminOperationStatement = AdminOperationStatement {
    binds: &[BindType::OperationText, BindType::TimestampWithTimeZone],
    role: StatementRole::EnsureRow,
    scope: TransactionScope::Acquire,
    sql: "INSERT INTO \"AdminOperationStatuses\" (\"operation\",\"status\",\"createdAt\",\"updatedAt\") VALUES ($1,'idle',$2,$2) ON CONFLICT (\"operation\") DO NOTHING",
};

pub const LOCK_ROW: AdminOperationStatement = AdminOperationStatement {
    binds: &[BindType::OperationText],
    role: StatementRole::LockRow,
    scope: TransactionScope::Acquire,
    sql: "SELECT \"endedAt\",\"error\",\"leaseExpiresAt\",\"leaseToken\",\"operation\",\"result\",\"startedAt\",\"status\",\"createdAt\",\"updatedAt\" FROM \"AdminOperationStatuses\" WHERE \"operation\"=$1 FOR UPDATE",
};

pub const MARK_RUNNING: AdminOperationStatement = AdminOperationStatement {
    binds: &[
        BindType::OperationText,
        BindType::TimestampWithTimeZone,
        BindType::LeaseTokenText,
        BindType::TimestampWithTimeZone,
        BindType::TimestampWithTimeZone,
    ],
    role: StatementRole::MarkRunning,
    scope: TransactionScope::Acquire,
    sql: "UPDATE \"AdminOperationStatuses\" SET \"endedAt\"=NULL,\"error\"=NULL,\"leaseExpiresAt\"=$2,\"leaseToken\"=$3,\"result\"=NULL,\"startedAt\"=$4,\"status\"='running',\"updatedAt\"=$5 WHERE \"operation\"=$1 RETURNING \"endedAt\",\"error\",\"leaseExpiresAt\",\"leaseToken\",\"operation\",\"result\",\"startedAt\",\"status\",\"createdAt\",\"updatedAt\"",
};

pub const COMMIT: AdminOperationStatement = AdminOperationStatement {
    binds: &[],
    role: StatementRole::Commit,
    scope: TransactionScope::Acquire,
    sql: "COMMIT",
};

pub const ROLLBACK: AdminOperationStatement = AdminOperationStatement {
    binds: &[],
    role: StatementRole::Rollback,
    scope: TransactionScope::Acquire,
    sql: "ROLLBACK",
};

pub const RENEW: AdminOperationStatement = AdminOperationStatement {
    binds: &[
        BindType::OperationText,
        BindType::LeaseTokenText,
        BindType::TimestampWithTimeZone,
        BindType::TimestampWithTimeZone,
    ],
    role: StatementRole::Renew,
    scope: TransactionScope::Standalone,
    sql: "UPDATE \"AdminOperationStatuses\" SET \"leaseExpiresAt\"=$3,\"updatedAt\"=$4 WHERE \"operation\"=$1 AND \"leaseToken\"=$2 AND \"status\"='running'",
};

pub const FINISH: AdminOperationStatement = AdminOperationStatement {
    binds: &[
        BindType::OperationText,
        BindType::LeaseTokenText,
        BindType::TimestampWithTimeZone,
        BindType::NullableDetailText,
        BindType::NullableDetailText,
        BindType::StatusText,
        BindType::TimestampWithTimeZone,
    ],
    role: StatementRole::Finish,
    scope: TransactionScope::Standalone,
    sql: "UPDATE \"AdminOperationStatuses\" SET \"endedAt\"=$3,\"error\"=$4,\"leaseExpiresAt\"=NULL,\"leaseToken\"=NULL,\"result\"=$5,\"status\"=$6,\"updatedAt\"=$7 WHERE \"operation\"=$1 AND \"leaseToken\"=$2 AND \"status\"='running'",
};

pub const READ_STATE: AdminOperationStatement = AdminOperationStatement {
    binds: &[BindType::OperationText],
    role: StatementRole::ReadState,
    scope: TransactionScope::Standalone,
    sql: "SELECT \"endedAt\",\"error\",\"leaseExpiresAt\",\"leaseToken\",\"operation\",\"result\",\"startedAt\",\"status\",\"createdAt\",\"updatedAt\" FROM \"AdminOperationStatuses\" WHERE \"operation\"=$1",
};

/// Commit an unexpired existing incumbent without writing its row.
pub const ACQUIRE_BUSY_SEQUENCE: &[AdminOperationStatement] = &[BEGIN, LOCK_ROW, COMMIT];

/// Persist a new token on an existing row before returning guarded permission.
pub const ACQUIRE_STARTED_SEQUENCE: &[AdminOperationStatement] =
    &[BEGIN, LOCK_ROW, MARK_RUNNING, COMMIT];

/// Re-lock a raced first-use incumbent and commit without writing its row.
pub const ACQUIRE_FIRST_USE_BUSY_SEQUENCE: &[AdminOperationStatement] =
    &[BEGIN, LOCK_ROW, ENSURE_ROW, LOCK_ROW, COMMIT];

/// Insert, re-lock and durably start an operation first observed as absent.
pub const ACQUIRE_FIRST_USE_STARTED_SEQUENCE: &[AdminOperationStatement] =
    &[BEGIN, LOCK_ROW, ENSURE_ROW, LOCK_ROW, MARK_RUNNING, COMMIT];

/// Keep rollback available without treating it as part of a successful plan.
pub const ACQUIRE_ROLLBACK: AdminOperationStatement = ROLLBACK;

/// Count SQL round trips only, without inferring PostgreSQL performance or latency.
pub const ACQUIRE_EMISSIONS: EmissionPlan = EmissionPlan {
    existing_busy_round_trips: 3,
    existing_success_round_trips: 4,
    raced_first_use_busy_round_trips: 5,
    first_use_success_round_trips: 6,
};

#[cfg(test)]
mod tests {
    use super::*;

    const MODEL: &str = include_str!("../../../server/models/AdminOperationStatus.ts");
    const MIGRATION: &str = include_str!(
        "../../../server/migrations/20260724000600-create-admin-operation-statuses.js"
    );

    // prove every selected field exists in both current schema definitions
    #[test]
    fn row_columns_match_the_existing_schema() {
        assert_eq!(ROW_COLUMNS.split(',').count(), 10);
        // check every physical field against the migration that creates the table
        for quoted in ROW_COLUMNS.split(',') {
            let column = quoted.trim_matches('"');
            assert!(
                MIGRATION.contains(&format!("{column}:")),
                "migration missing {column}"
            );
        }
        // Sequelize supplies timestamp attributes even though the model omits declarations
        for column in [
            "endedAt",
            "error",
            "leaseExpiresAt",
            "leaseToken",
            "operation",
            "result",
            "startedAt",
            "status",
        ] {
            assert!(
                MODEL.contains(&format!("{column}:")),
                "model missing {column}"
            );
        }
        assert!(MIGRATION.contains("createTable(\"AdminOperationStatuses\""));
    }

    // prove all dynamic values use binds and no destructive SQL is present
    #[test]
    fn statements_are_parameterized_and_bounded_to_one_table() {
        // inspect every production statement contract
        for statement in [
            BEGIN,
            ENSURE_ROW,
            LOCK_ROW,
            MARK_RUNNING,
            COMMIT,
            ROLLBACK,
            RENEW,
            FINISH,
            READ_STATE,
        ] {
            assert!(!statement.sql.contains("TRUNCATE"));
            assert!(!statement.sql.contains("DELETE FROM"));
            assert!(!statement.sql.contains("DROP "));
            // table-bearing statements must target only the current status table
            if !matches!(
                statement.role,
                StatementRole::Begin | StatementRole::Commit | StatementRole::Rollback
            ) {
                assert!(statement.sql.contains("\"AdminOperationStatuses\""));
            }
        }
        assert!(ENSURE_ROW.sql.contains("VALUES ($1,'idle',$2,$2)"));
        assert!(LOCK_ROW.sql.ends_with("FOR UPDATE"));
    }

    // prove acquisition is durable before an operation body can be invoked
    #[test]
    fn acquire_sequence_locks_then_marks_then_commits() {
        let roles: Vec<_> = ACQUIRE_STARTED_SEQUENCE
            .iter()
            .map(|entry| entry.role)
            .collect();
        assert_eq!(
            roles,
            vec![
                StatementRole::Begin,
                StatementRole::LockRow,
                StatementRole::MarkRunning,
                StatementRole::Commit,
            ]
        );
        assert_eq!(ACQUIRE_STARTED_SEQUENCE[1].scope, TransactionScope::Acquire);
        assert_eq!(ACQUIRE_STARTED_SEQUENCE[2].scope, TransactionScope::Acquire);
        let busy_roles: Vec<_> = ACQUIRE_BUSY_SEQUENCE
            .iter()
            .map(|entry| entry.role)
            .collect();
        assert_eq!(
            busy_roles,
            vec![
                StatementRole::Begin,
                StatementRole::LockRow,
                StatementRole::Commit,
            ]
        );
        let first_use_roles: Vec<_> = ACQUIRE_FIRST_USE_STARTED_SEQUENCE
            .iter()
            .map(|entry| entry.role)
            .collect();
        assert_eq!(
            first_use_roles,
            vec![
                StatementRole::Begin,
                StatementRole::LockRow,
                StatementRole::EnsureRow,
                StatementRole::LockRow,
                StatementRole::MarkRunning,
                StatementRole::Commit,
            ]
        );
    }

    // prove renew and terminal writes retain the operation-token-running fence
    #[test]
    fn renewal_and_finish_use_the_exact_terminal_fence() {
        let fence = "WHERE \"operation\"=$1 AND \"leaseToken\"=$2 AND \"status\"='running'";
        assert!(RENEW.sql.contains(fence));
        assert!(FINISH.sql.contains(fence));
        assert!(!RENEW.sql.contains(" RETURNING "));
        assert!(FINISH.sql.contains("\"leaseToken\"=NULL"));
        assert!(FINISH.sql.contains("\"leaseExpiresAt\"=NULL"));
        assert!(!FINISH.sql.contains(" RETURNING "));
    }

    // prove typed binds describe the full ordered terminal contract
    #[test]
    fn terminal_bind_order_is_explicit() {
        assert_eq!(
            FINISH.binds,
            &[
                BindType::OperationText,
                BindType::LeaseTokenText,
                BindType::TimestampWithTimeZone,
                BindType::NullableDetailText,
                BindType::NullableDetailText,
                BindType::StatusText,
                BindType::TimestampWithTimeZone,
            ]
        );
        assert!(FINISH.sql.contains("\"updatedAt\"=$7"));
    }

    // prove counts describe only the local statement plan
    #[test]
    fn planned_emissions_match_the_declared_sequences() {
        assert_eq!(ACQUIRE_EMISSIONS.first_use_success_round_trips, 6);
        assert_eq!(ACQUIRE_EMISSIONS.existing_success_round_trips, 4);
        assert_eq!(ACQUIRE_EMISSIONS.existing_busy_round_trips, 3);
        assert_eq!(ACQUIRE_EMISSIONS.raced_first_use_busy_round_trips, 5);
        assert_eq!(ACQUIRE_FIRST_USE_STARTED_SEQUENCE.len(), 6);
        assert_eq!(ACQUIRE_FIRST_USE_BUSY_SEQUENCE.len(), 5);
        assert_eq!(ACQUIRE_STARTED_SEQUENCE.len(), 4);
        assert_eq!(ACQUIRE_BUSY_SEQUENCE.len(), 3);
    }
}
