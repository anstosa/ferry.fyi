//! Typed manual-SQL contracts and pool policy with no database driver or executor.

pub mod ad_exposure_cleanup_sql;
pub mod admin_operation_sql;
pub mod automatic_enrollment_cleanup;
pub mod automatic_leaderboard_cleanup_sql;
pub mod capacity_observation_sql;
pub mod pool_policy;
pub mod pool_timers;
pub mod supporter_provider_action_window_cleanup_sql;

pub use ad_exposure_cleanup_sql::{
    AdExposureCleanupBindType, AdExposureCleanupStatement, DELETE_EXPIRED_AD_EXPOSURES,
};
pub use admin_operation_sql::{
    ACQUIRE_EMISSIONS, AdminOperationStatement, BindType, EmissionPlan, StatementRole,
    TransactionScope,
};
pub use automatic_enrollment_cleanup::{
    AUTOMATIC_ENROLLMENT_CANDIDATE_ORDER, AUTOMATIC_ENROLLMENT_DATE_TIME_CLIP_BOUND_MS,
    AUTOMATIC_ENROLLMENT_DEPENDENCY_RETENTION_MS,
    AUTOMATIC_ENROLLMENT_MINIMUM_DEPENDENCY_RETENTION_MS,
    AUTOMATIC_ENROLLMENT_POLICY_TRANSACTION_MAX_ATTEMPTS, AutomaticEnrollmentCleanupDatabase,
    AutomaticEnrollmentCleanupError, AutomaticEnrollmentCleanupPhase,
    AutomaticEnrollmentCleanupPolicyError, EnrollmentCleanupCandidate,
    EnrollmentCleanupCandidateOrder, EnrollmentCleanupDateMilliseconds, EnrollmentCleanupDiscovery,
    EnrollmentCleanupReceiptOrder, LockedEnrollmentCleanupRow,
    automatic_enrollment_cleanup_eligible, cleanup_automatic_enrollments,
};
pub use automatic_leaderboard_cleanup_sql::{
    AutomaticLeaderboardCleanupBindType, AutomaticLeaderboardCleanupDatabase,
    AutomaticLeaderboardCleanupPersistenceError, AutomaticLeaderboardCleanupPersistencePhase,
    AutomaticLeaderboardCleanupPolicyError, AutomaticLeaderboardCleanupStatement,
    DELETE_EXPIRED_AUTOMATIC_RECEIPTS, DELETE_RETAINED_AUTOMATIC_TERMINAL_CONFIGS,
    JAVASCRIPT_MAX_SAFE_INTEGER, LOCK_AUTOMATIC_TERMINAL_CONFIGS, READ_RECEIPT_DATABASE_CLOCK,
    ReceiptDatabaseClock, SELECT_CURRENT_AUTOMATIC_TERMINAL_CONFIG,
    prune_automatic_terminal_configs, prune_expired_automatic_receipts,
};
pub use capacity_observation_sql::{
    CapacityObservationBindType, CapacityObservationStatement, CapacityObservationStatementRole,
};
pub use supporter_provider_action_window_cleanup_sql::{
    DELETE_EXPIRED_SUPPORTER_PROVIDER_ACTION_WINDOWS, SupporterProviderActionWindowCleanupStatement,
};
