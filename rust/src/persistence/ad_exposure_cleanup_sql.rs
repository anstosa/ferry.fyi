//! Exact single-statement PostgreSQL contract for expired ad-exposure cleanup.

/// Describe cleanup statement parameters without selecting a driver crate.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdExposureCleanupBindType {
    RowLimit,
}

/// Couple the exact SQL with its ordered bind contract.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdExposureCleanupStatement {
    pub binds: &'static [AdExposureCleanupBindType],
    pub sql: &'static str,
}

/// Select and delete one oldest-first batch in the statement's database transaction.
pub const DELETE_EXPIRED_AD_EXPOSURES: AdExposureCleanupStatement = AdExposureCleanupStatement {
    binds: &[AdExposureCleanupBindType::RowLimit],
    sql: "WITH expired AS (SELECT \"tokenHash\" FROM \"AdMeasurementExposures\" WHERE \"expiresAt\" <= NOW() ORDER BY \"expiresAt\" ASC FOR UPDATE SKIP LOCKED LIMIT $1) DELETE FROM \"AdMeasurementExposures\" exposure USING expired WHERE exposure.\"tokenHash\" = expired.\"tokenHash\" RETURNING exposure.\"tokenHash\" AS \"tokenHash\"",
};

#[cfg(test)]
mod tests {
    use super::*;

    const MIGRATION: &str =
        include_str!("../../../server/migrations/20260804000200-create-ad-tracking.js");
    const MODEL: &str = include_str!("../../../server/models/AdMeasurementExposure.ts");
    const SOURCE: &str = include_str!("../../../server/services/public/adTracking.ts");

    // prove table, primary key, expiry column and index match current schema sources
    #[test]
    fn statement_matches_current_schema() {
        assert!(MODEL.contains("tableName: \"AdMeasurementExposures\""));
        assert!(MODEL.contains("expiresAt: { allowNull: false, type: DataTypes.DATE }"));
        assert!(MODEL.contains("primaryKey: true"));
        assert!(MIGRATION.contains("createTable(\n        \"AdMeasurementExposures\""));
        assert!(MIGRATION.contains("addIndex(\"AdMeasurementExposures\", [\"expiresAt\"]"));
        assert!(
            DELETE_EXPIRED_AD_EXPOSURES
                .sql
                .contains("\"AdMeasurementExposures\"")
        );
    }

    // prove database time is evaluated by each statement at the inclusive boundary
    #[test]
    fn statement_uses_current_database_time_per_batch() {
        assert!(SOURCE.contains("WHERE \"expiresAt\" <= NOW()"));
        assert!(
            DELETE_EXPIRED_AD_EXPOSURES
                .sql
                .contains("WHERE \"expiresAt\" <= NOW()")
        );
        assert!(
            !DELETE_EXPIRED_AD_EXPOSURES
                .sql
                .contains("expiresAt\" < NOW()")
        );
    }

    // prove selection remains oldest-first, locked and skip-locked before deletion
    #[test]
    fn statement_preserves_selection_and_delete_scope() {
        assert!(
            DELETE_EXPIRED_AD_EXPOSURES
                .sql
                .contains("ORDER BY \"expiresAt\" ASC FOR UPDATE SKIP LOCKED LIMIT $1")
        );
        assert!(
            DELETE_EXPIRED_AD_EXPOSURES
                .sql
                .contains("USING expired WHERE exposure.\"tokenHash\" = expired.\"tokenHash\"")
        );
        assert!(
            DELETE_EXPIRED_AD_EXPOSURES
                .sql
                .ends_with("RETURNING exposure.\"tokenHash\" AS \"tokenHash\"")
        );
    }

    // prove the only runtime input is a typed row limit
    #[test]
    fn statement_has_one_typed_limit_bind() {
        assert_eq!(
            DELETE_EXPIRED_AD_EXPOSURES.binds,
            &[AdExposureCleanupBindType::RowLimit]
        );
        assert!(!DELETE_EXPIRED_AD_EXPOSURES.sql.contains(":limit"));
    }

    // prove the bounded cleanup cannot update rows or delete outside selected hashes
    #[test]
    fn statement_has_no_wider_mutation_surface() {
        assert!(!DELETE_EXPIRED_AD_EXPOSURES.sql.starts_with("UPDATE "));
        assert!(!DELETE_EXPIRED_AD_EXPOSURES.sql.contains(" SET "));
        assert!(!DELETE_EXPIRED_AD_EXPOSURES.sql.contains("TRUNCATE"));
        assert!(!DELETE_EXPIRED_AD_EXPOSURES.sql.contains("DROP "));
        assert_eq!(
            DELETE_EXPIRED_AD_EXPOSURES
                .sql
                .matches("DELETE FROM")
                .count(),
            1
        );
    }
}
