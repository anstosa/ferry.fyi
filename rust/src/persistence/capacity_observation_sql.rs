//! Typed manual-SQL transaction contract for capacity-observation retention.

/// Describe retention statement parameters without selecting a driver crate.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CapacityObservationBindType {
    BigIntIdArray,
    CutoffEpochSeconds,
    RowLimit,
}

/// Label the exact transaction roles used by one bounded batch.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CapacityObservationStatementRole {
    Begin,
    SelectExpiredIds,
    DeleteSelectedIds,
    Commit,
    Rollback,
}

/// Couple exact SQL with its ordered bind contract.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CapacityObservationStatement {
    pub binds: &'static [CapacityObservationBindType],
    pub role: CapacityObservationStatementRole,
    pub sql: &'static str,
}

pub const BEGIN: CapacityObservationStatement = CapacityObservationStatement {
    binds: &[],
    role: CapacityObservationStatementRole::Begin,
    sql: "BEGIN",
};

pub const SELECT_EXPIRED_IDS: CapacityObservationStatement = CapacityObservationStatement {
    binds: &[
        CapacityObservationBindType::CutoffEpochSeconds,
        CapacityObservationBindType::RowLimit,
    ],
    role: CapacityObservationStatementRole::SelectExpiredIds,
    sql: "SELECT \"id\" FROM \"CapacityObservations\" WHERE \"receivedAt\" < $1 ORDER BY \"receivedAt\" ASC LIMIT $2 FOR UPDATE SKIP LOCKED",
};

pub const DELETE_SELECTED_IDS: CapacityObservationStatement = CapacityObservationStatement {
    binds: &[CapacityObservationBindType::BigIntIdArray],
    role: CapacityObservationStatementRole::DeleteSelectedIds,
    sql: "DELETE FROM \"CapacityObservations\" WHERE \"id\" = ANY($1::bigint[])",
};

pub const COMMIT: CapacityObservationStatement = CapacityObservationStatement {
    binds: &[],
    role: CapacityObservationStatementRole::Commit,
    sql: "COMMIT",
};

pub const ROLLBACK: CapacityObservationStatement = CapacityObservationStatement {
    binds: &[],
    role: CapacityObservationStatementRole::Rollback,
    sql: "ROLLBACK",
};

/// Commit an empty selection without issuing a delete.
pub const EMPTY_BATCH_SEQUENCE: &[CapacityObservationStatement] =
    &[BEGIN, SELECT_EXPIRED_IDS, COMMIT];

/// Delete only ids returned by the locked selection before committing.
pub const DELETE_BATCH_SEQUENCE: &[CapacityObservationStatement] =
    &[BEGIN, SELECT_EXPIRED_IDS, DELETE_SELECTED_IDS, COMMIT];

/// Roll back the selected transaction after any statement failure.
pub const BATCH_ROLLBACK: CapacityObservationStatement = ROLLBACK;

#[cfg(test)]
mod tests {
    use super::*;

    const MODEL: &str = include_str!("../../../server/models/CapacityObservation.ts");
    const MIGRATION: &str =
        include_str!("../../../server/migrations/20261003000100-create-capacity-observations.js");
    const SOURCE: &str = include_str!("../../../server/lib/capacityObservations.ts");

    // prove the SQL targets the current immutable table and retention index columns
    #[test]
    fn table_and_columns_match_current_schema_sources() {
        assert!(MODEL.contains("tableName: \"CapacityObservations\""));
        assert!(MODEL.contains("receivedAt: { allowNull: false, type: DataTypes.BIGINT }"));
        assert!(MODEL.contains("fields: [\"receivedAt\"]"));
        assert!(MIGRATION.contains("name: \"capacity_observations_retention\""));
        assert!(MIGRATION.contains("receivedAt: { allowNull: false, type: Sequelize.BIGINT }"));
        // bind the id array cast to the selected primary key in both schema sources
        for (source, big_int) in [(MODEL, "DataTypes.BIGINT"), (MIGRATION, "Sequelize.BIGINT")] {
            let id = source
                .split_once("id: {")
                .unwrap()
                .1
                .split_once('}')
                .unwrap()
                .0;
            assert!(id.contains("primaryKey: true,"));
            assert!(
                id.lines()
                    .any(|line| line.trim() == format!("type: {big_int},"))
            );
        }
        assert!(SELECT_EXPIRED_IDS.sql.contains("\"CapacityObservations\""));
        assert!(DELETE_SELECTED_IDS.sql.contains("\"CapacityObservations\""));
    }

    // prove selection preserves strict cutoff, oldest-first order and skip-locked locking
    #[test]
    fn selection_matches_current_transaction_semantics() {
        assert!(SOURCE.contains("where: { receivedAt: { [Op.lt]: cutoff } }"));
        assert!(SOURCE.contains("order: [[\"receivedAt\", \"ASC\"]]"));
        assert!(SOURCE.contains("skipLocked: true"));
        assert!(SELECT_EXPIRED_IDS.sql.contains("\"receivedAt\" < $1"));
        assert!(!SELECT_EXPIRED_IDS.sql.contains("\"receivedAt\" <= $1"));
        assert!(
            SELECT_EXPIRED_IDS
                .sql
                .contains("ORDER BY \"receivedAt\" ASC")
        );
        assert!(SELECT_EXPIRED_IDS.sql.ends_with("FOR UPDATE SKIP LOCKED"));
    }

    // prove dynamic cutoff, limit and ids are parameterized with explicit types
    #[test]
    fn binds_are_typed_and_parameterized() {
        assert_eq!(
            SELECT_EXPIRED_IDS.binds,
            &[
                CapacityObservationBindType::CutoffEpochSeconds,
                CapacityObservationBindType::RowLimit,
            ]
        );
        assert_eq!(
            DELETE_SELECTED_IDS.binds,
            &[CapacityObservationBindType::BigIntIdArray]
        );
        assert!(DELETE_SELECTED_IDS.sql.contains("ANY($1::bigint[])"));
    }

    // prove empty and deleting transaction paths differ only by the delete statement
    #[test]
    fn transaction_sequences_preserve_current_scope() {
        let empty_roles: Vec<_> = EMPTY_BATCH_SEQUENCE
            .iter()
            .map(|statement| statement.role)
            .collect();
        assert_eq!(
            empty_roles,
            vec![
                CapacityObservationStatementRole::Begin,
                CapacityObservationStatementRole::SelectExpiredIds,
                CapacityObservationStatementRole::Commit,
            ]
        );
        let delete_roles: Vec<_> = DELETE_BATCH_SEQUENCE
            .iter()
            .map(|statement| statement.role)
            .collect();
        assert_eq!(
            delete_roles,
            vec![
                CapacityObservationStatementRole::Begin,
                CapacityObservationStatementRole::SelectExpiredIds,
                CapacityObservationStatementRole::DeleteSelectedIds,
                CapacityObservationStatementRole::Commit,
            ]
        );
    }

    // prove retention SQL cannot update immutable evidence or widen deletion scope
    #[test]
    fn statements_do_not_update_or_delete_by_cutoff_directly() {
        // inspect every table-bearing retention statement
        for statement in [SELECT_EXPIRED_IDS, DELETE_SELECTED_IDS] {
            assert!(!statement.sql.starts_with("UPDATE "));
            assert!(!statement.sql.contains(" SET "));
            assert!(!statement.sql.contains("TRUNCATE"));
            assert!(!statement.sql.contains("DROP "));
        }
        assert!(!DELETE_SELECTED_IDS.sql.contains("receivedAt"));
        assert!(DELETE_SELECTED_IDS.sql.contains("\"id\" = ANY"));
    }
}
