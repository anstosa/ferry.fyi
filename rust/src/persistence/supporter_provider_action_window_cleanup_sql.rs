//! Exact PostgreSQL statement contract for expired Supporter provider-action windows.

/// Couple the current no-bind SQL with its fixed policy constants.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SupporterProviderActionWindowCleanupStatement {
    pub expiry_minutes: u8,
    pub max_rows: u32,
    pub sql: &'static str,
}

/// Delete one database-time batch using the current physical-row selection scope.
pub const DELETE_EXPIRED_SUPPORTER_PROVIDER_ACTION_WINDOWS:
    SupporterProviderActionWindowCleanupStatement = SupporterProviderActionWindowCleanupStatement {
    expiry_minutes: 10,
    max_rows: 5_000,
    sql: "DELETE FROM \"ProviderActionWindows\" WHERE ctid IN (SELECT ctid FROM \"ProviderActionWindows\" WHERE \"fixedWindowStart\" <= NOW() - INTERVAL '10 minutes' LIMIT 5000)",
};

#[cfg(test)]
mod tests {
    use super::*;

    const MIGRATION: &str =
        include_str!("../../../server/migrations/20260823000100-create-supporter-billing.js");
    const MODEL: &str = include_str!("../../../server/models/ProviderActionWindow.ts");
    const SOURCE: &str = include_str!("../../../server/lib/supporter.ts");

    // prove table and fixed-window column names match the current model
    #[test]
    fn statement_matches_current_schema_model() {
        assert!(MODEL.contains("tableName: \"ProviderActionWindows\""));
        assert!(MODEL.contains("fixedWindowStart: {"));
        assert!(MODEL.contains(
            "{ fields: [\"fixedWindowStart\"], name: \"provider_action_windows_cleanup\" }"
        ));
        assert!(MIGRATION.contains("\"ProviderActionWindows\","));
        assert!(MIGRATION.contains(
            "fixedWindowStart: { allowNull: false, primaryKey: true, type: Sequelize.DATE }"
        ));
        assert!(MIGRATION.contains(
            "[\"fixedWindowStart\"],\n        { name: \"provider_action_windows_cleanup\", transaction }"
        ));
        assert!(
            DELETE_EXPIRED_SUPPORTER_PROVIDER_ACTION_WINDOWS
                .sql
                .contains("DELETE FROM \"ProviderActionWindows\"")
        );
    }

    // prove the inclusive database-time expiry predicate remains exactly ten minutes
    #[test]
    fn statement_preserves_current_expiry_predicate() {
        let predicate = "\"fixedWindowStart\" <= NOW() - INTERVAL '10 minutes'";
        assert!(SOURCE.contains(predicate));
        assert!(
            DELETE_EXPIRED_SUPPORTER_PROVIDER_ACTION_WINDOWS
                .sql
                .contains(predicate)
        );
        assert_eq!(
            DELETE_EXPIRED_SUPPORTER_PROVIDER_ACTION_WINDOWS.expiry_minutes,
            10
        );
    }

    // prove the current statement deletes no more than one five-thousand-row ctid batch
    #[test]
    fn statement_preserves_physical_row_batch_scope() {
        assert!(SOURCE.contains("WHERE ctid IN ("));
        assert!(SOURCE.contains("SELECT ctid"));
        assert!(SOURCE.contains("LIMIT 5000"));
        assert!(
            DELETE_EXPIRED_SUPPORTER_PROVIDER_ACTION_WINDOWS
                .sql
                .contains("WHERE ctid IN (SELECT ctid")
        );
        assert_eq!(
            DELETE_EXPIRED_SUPPORTER_PROVIDER_ACTION_WINDOWS.max_rows,
            5_000
        );
    }

    // prove the exact source has no bind, ordering, lock or replay claim not present today
    #[test]
    fn statement_does_not_invent_stronger_coordination() {
        let sql = DELETE_EXPIRED_SUPPORTER_PROVIDER_ACTION_WINDOWS.sql;
        assert!(!sql.contains('$'));
        assert!(!sql.contains("ORDER BY"));
        assert!(!sql.contains("FOR UPDATE"));
        assert!(!sql.contains("SKIP LOCKED"));
        assert_eq!(sql.matches("DELETE FROM").count(), 1);
        assert!(!sql.contains("UPDATE "));
        assert!(!sql.contains("RETURNING"));
    }
}
