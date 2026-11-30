//! Verify prepared terminal-proof writes against the current model and migration sources.

use super::*;

const LEADERBOARD_MIGRATION_SOURCE: &str =
    include_str!("../../../server/migrations/20260723000100-create-leaderboards.js");
const SAILING_MIGRATION_SOURCE: &str =
    include_str!("../../../server/migrations/20260723000300-add-leaderboard-vessel-sailing-id.js");
const OBSERVATION_MIGRATION_SOURCE: &str = include_str!(
    "../../../server/migrations/20260817000400-add-last-observed-at-to-leaderboard-terminal-presences.js"
);
const PRESENCE_MODEL_SOURCE: &str =
    include_str!("../../../server/models/LeaderboardTerminalPresence.ts");
const CHECKIN_MODEL_SOURCE: &str = include_str!("../../../server/models/LeaderboardCheckin.ts");
const PROOF_SERVICE_SOURCE: &str =
    include_str!("../../../server/services/leaderboardAutomaticTerminalProof.ts");
const POLICY_SOURCE: &str = include_str!("../../../server/lib/leaderboardAutomaticPolicy.ts");

/// Wrap one fixture timestamp in the persisted JavaScript Date domain.
const fn time(value: i64) -> EnrollmentCleanupDateMilliseconds {
    EnrollmentCleanupDateMilliseconds::new(value).unwrap()
}

/// Wrap one independent Sequelize model-clock fixture.
const fn model_time(value: i64) -> NativeEnrollmentModelClock {
    NativeEnrollmentModelClock::new(time(value))
}

/// Preserve exit, observation and model timestamps as distinct typed binds.
#[test]
fn exit_updates_only_the_held_presence_fields_and_returns_one_id() {
    let plan = native_terminal_exit_plan(
        NativeEnrollmentSubject::new("subject"),
        NativeTerminalProofTerminalId::new("7"),
        time(101),
        time(102),
        model_time(103),
    );
    assert_eq!(plan.statement(), UPDATE_NATIVE_TERMINAL_EXIT_SQL);
    assert_eq!(plan.bind_count(), 5);
    assert_eq!(
        plan.binds(),
        [
            Some(NativeTerminalProofWriteBind::EventAtMilliseconds(101)),
            Some(NativeTerminalProofWriteBind::EventAtMilliseconds(102)),
            Some(NativeTerminalProofWriteBind::ModelUpdatedAtMilliseconds(
                103
            )),
            Some(NativeTerminalProofWriteBind::Subject("subject")),
            Some(NativeTerminalProofWriteBind::TerminalId("7")),
            None,
        ]
    );
    assert_eq!(plan.rows(), NativeTerminalProofWriteRows::ExactlyOne);
    assert_eq!(
        plan.scope(),
        NativeTerminalProofWriteScope::CallerHeldReceiptTransaction
    );
    assert!(
        plan.statement()
            .contains("WHERE \"subject\" = $4 AND \"terminalId\" = $5")
    );
    assert!(plan.statement().ends_with("RETURNING \"id\""));
}

/// Fix terminal kind and null sailing while keeping event and model clocks separate.
#[test]
fn checkin_insert_is_terminal_only_and_uses_one_model_clock_for_both_model_fields() {
    let plan = native_terminal_checkin_plan(
        NativeEnrollmentSubject::new("subject"),
        NativeTerminalProofTerminalId::new("7"),
        time(201),
        model_time(202),
    );
    assert_eq!(plan.statement(), INSERT_NATIVE_TERMINAL_CHECKIN_SQL);
    assert_eq!(plan.bind_count(), 4);
    assert_eq!(
        plan.binds(),
        [
            Some(NativeTerminalProofWriteBind::Subject("subject")),
            Some(NativeTerminalProofWriteBind::TerminalId("7")),
            Some(NativeTerminalProofWriteBind::EventAtMilliseconds(201)),
            Some(NativeTerminalProofWriteBind::ModelCreatedAtMilliseconds(
                202
            )),
            None,
            None,
        ]
    );
    assert!(
        plan.statement()
            .contains("$1, 'terminal', $2, $3, NULL, $4, $4")
    );
    assert!(plan.statement().ends_with("RETURNING \"id\""));
}

/// Bind every entry chronology field without replacing the held-row identity.
#[test]
fn entry_update_preserves_nullable_exit_and_exact_chronology_fields() {
    let plan = native_terminal_entry_plan(
        NativeEnrollmentSubject::new("subject"),
        NativeTerminalProofTerminalId::new("7"),
        None,
        time(301),
        time(302),
        model_time(303),
    );
    assert_eq!(plan.statement(), UPDATE_NATIVE_TERMINAL_ENTRY_SQL);
    assert_eq!(plan.bind_count(), 6);
    assert_eq!(
        plan.binds(),
        [
            Some(NativeTerminalProofWriteBind::NullableEventAtMilliseconds(
                None
            )),
            Some(NativeTerminalProofWriteBind::EventAtMilliseconds(301)),
            Some(NativeTerminalProofWriteBind::EventAtMilliseconds(302)),
            Some(NativeTerminalProofWriteBind::ModelUpdatedAtMilliseconds(
                303
            )),
            Some(NativeTerminalProofWriteBind::Subject("subject")),
            Some(NativeTerminalProofWriteBind::TerminalId("7")),
        ]
    );
    assert!(plan.statement().contains("\"exitedAt\" = $1"));
    assert!(
        plan.statement()
            .contains("WHERE \"subject\" = $5 AND \"terminalId\" = $6")
    );
}

/// Require exact-one cardinality and physical parameter types for every plan.
#[test]
fn row_and_bind_contracts_reject_ambiguous_driver_results() {
    let rows = NativeTerminalProofWriteRows::ExactlyOne;
    assert!(!rows.accepts(0));
    assert!(rows.accepts(1));
    assert!(!rows.accepts(2));
    assert_eq!(
        NativeTerminalProofWriteBind::Subject("subject").postgres_type(),
        NativeTerminalProofWritePostgresType::Text
    );
    assert_eq!(
        NativeTerminalProofWriteBind::NullableEventAtMilliseconds(None).postgres_type(),
        NativeTerminalProofWritePostgresType::TimestampWithTimeZone
    );
}

/// Ground table, field, lock and effect ownership in the actual TypeScript sources.
#[test]
fn plans_match_models_migrations_and_locked_proof_service() {
    assert!(LEADERBOARD_MIGRATION_SOURCE.contains("createTable(\"LeaderboardTerminalPresences\""));
    assert!(
        LEADERBOARD_MIGRATION_SOURCE.contains("[\"subject\", \"terminalId\"], { unique: true }")
    );
    assert!(LEADERBOARD_MIGRATION_SOURCE.contains("createTable(\"LeaderboardCheckins\""));
    assert!(SAILING_MIGRATION_SOURCE.contains("addColumn(\"LeaderboardCheckins\", \"sailingId\""));
    assert!(OBSERVATION_MIGRATION_SOURCE.contains("\"lastObservedAt\""));
    assert!(PRESENCE_MODEL_SOURCE.contains("tableName: \"LeaderboardTerminalPresences\""));
    assert!(CHECKIN_MODEL_SOURCE.contains("tableName: \"LeaderboardCheckins\""));
    assert!(
        POLICY_SOURCE
            .contains("await presence.reload({ lock: transaction.LOCK.UPDATE, transaction })")
    );
    assert!(PROOF_SERVICE_SOURCE.contains("sailingId: null"));
    assert!(PROOF_SERVICE_SOURCE.contains("kind: \"terminal\""));
    assert!(PROOF_SERVICE_SOURCE.contains("{ transaction: context.policy.transaction }"));
    assert!(!UPDATE_NATIVE_TERMINAL_EXIT_SQL.contains("INSERT"));
    assert!(!UPDATE_NATIVE_TERMINAL_ENTRY_SQL.contains("INSERT"));
    assert!(!INSERT_NATIVE_TERMINAL_CHECKIN_SQL.contains("SELECT"));
    assert!(!UPDATE_NATIVE_TERMINAL_EXIT_SQL.contains("FOR UPDATE"));
    assert!(!UPDATE_NATIVE_TERMINAL_ENTRY_SQL.contains("FOR UPDATE"));
}
