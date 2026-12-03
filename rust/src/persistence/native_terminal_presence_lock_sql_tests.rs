use super::*;

const LEADERBOARD_MIGRATION_SOURCE: &str =
    include_str!("../../../server/migrations/20260723000100-create-leaderboards.js");
const OBSERVATION_MIGRATION_SOURCE: &str = include_str!(
    "../../../server/migrations/20260817000400-add-last-observed-at-to-leaderboard-terminal-presences.js"
);
const POLICY_SOURCE: &str = include_str!("../../../server/lib/leaderboardAutomaticPolicy.ts");
const SEQUELIZE_MODEL_SOURCE: &str = include_str!("../../../node_modules/sequelize/lib/model.js");
const SEQUELIZE_QUERY_GENERATOR_SOURCE: &str =
    include_str!("../../../node_modules/sequelize/lib/dialects/abstract/query-generator.js");
const SEQUELIZE_POSTGRES_QUERY_SOURCE: &str =
    include_str!("../../../node_modules/sequelize/lib/dialects/postgres/query.js");

const SUBJECT: &str = "auth0|opaque-subject";
const TERMINAL_ID: &str = "7";
const MODEL_CLOCK: NativeEnrollmentModelClock = NativeEnrollmentModelClock::new(
    EnrollmentCleanupDateMilliseconds::new(1_800_000_000_123).unwrap(),
);

/// Build the exact opaque identity shared by all three phases.
fn identity() -> (
    NativeEnrollmentSubject<'static>,
    NativeTerminalPresenceTerminalId<'static>,
) {
    (
        NativeEnrollmentSubject::new(SUBJECT),
        NativeTerminalPresenceTerminalId::new(TERMINAL_ID),
    )
}

/// Preserve the source's blind initial lookup without claiming a row lock.
#[test]
fn lookup_is_scoped_unlocked_and_bounded() {
    let (subject, terminal_id) = identity();
    let plan = native_terminal_presence_lookup_plan(subject, terminal_id);
    assert_eq!(plan.statement(), FIND_NATIVE_TERMINAL_PRESENCE_SQL);
    assert_eq!(
        plan.binds(),
        [
            Some(NativeTerminalPresenceLockBind::Subject(SUBJECT)),
            Some(NativeTerminalPresenceLockBind::TerminalId(TERMINAL_ID)),
            None,
        ]
    );
    assert_eq!(plan.bind_count(), 2);
    assert_eq!(plan.rows(), NativeTerminalPresenceLockRows::AtMostOne);
    assert!(plan.rows().accepts(0));
    assert!(plan.rows().accepts(1));
    assert!(!plan.rows().accepts(2));
    assert!(!plan.statement().contains("FOR UPDATE"));
    assert!(!plan.statement().contains("SELECT *"));
}

/// Insert null chronology using one Sequelize-style model timestamp.
#[test]
fn insert_contains_only_unique_conflicts_without_updating_existing_state() {
    let (subject, terminal_id) = identity();
    let plan = native_terminal_presence_insert_plan(subject, terminal_id, MODEL_CLOCK);
    assert_eq!(plan.statement(), INSERT_NATIVE_TERMINAL_PRESENCE_SQL);
    assert_eq!(
        plan.binds(),
        [
            Some(NativeTerminalPresenceLockBind::Subject(SUBJECT)),
            Some(NativeTerminalPresenceLockBind::TerminalId(TERMINAL_ID)),
            Some(NativeTerminalPresenceLockBind::ModelTimestampMilliseconds(
                MODEL_CLOCK.get(),
            )),
        ]
    );
    assert!(plan.statement().contains("NULL, NULL, NULL, $3, $3"));
    assert!(plan.statement().contains("ON CONFLICT DO NOTHING"));
    assert!(!plan.statement().contains("DO UPDATE"));
    assert_eq!(plan.rows(), NativeTerminalPresenceLockRows::AtMostOne);
    assert_eq!(
        plan.scope(),
        NativeTerminalPresenceLockScope::CallerHeldReceiptTransaction
    );
}

/// Lock the selected primary key without widening or substituting identity.
#[test]
fn final_reload_locks_exact_primary_key_and_identity() {
    let (subject, terminal_id) = identity();
    let plan = native_terminal_presence_lock_plan(
        NativeTerminalPresenceRowId::new(-1),
        subject,
        terminal_id,
    );
    assert_eq!(plan.statement(), LOCK_NATIVE_TERMINAL_PRESENCE_SQL);
    assert_eq!(
        plan.binds(),
        [
            Some(NativeTerminalPresenceLockBind::RowId(-1)),
            Some(NativeTerminalPresenceLockBind::Subject(SUBJECT)),
            Some(NativeTerminalPresenceLockBind::TerminalId(TERMINAL_ID)),
        ]
    );
    assert!(plan.statement().ends_with("FOR UPDATE"));
    assert_eq!(plan.rows(), NativeTerminalPresenceLockRows::ExactlyOne);
    assert!(!plan.rows().accepts(0));
    assert!(plan.rows().accepts(1));
    assert!(!plan.rows().accepts(2));
}

/// Ground targetless conflict containment in the complete physical constraint set.
#[test]
fn migration_proves_only_primary_and_scoped_unique_conflicts() {
    let table_start = LEADERBOARD_MIGRATION_SOURCE
        .find("createTable(\"LeaderboardTerminalPresences\"")
        .unwrap();
    let table_end = LEADERBOARD_MIGRATION_SOURCE[table_start..]
        .find("createTable(\"LeaderboardCheckins\"")
        .map(|offset| table_start + offset)
        .unwrap();
    let presence_ddl = &LEADERBOARD_MIGRATION_SOURCE[table_start..table_end];
    assert_eq!(presence_ddl.matches("primaryKey: true").count(), 1);
    assert_eq!(presence_ddl.matches("unique: true").count(), 1);
    assert!(presence_ddl.contains("[\"subject\", \"terminalId\"]"));
    assert!(!presence_ddl.contains("references:"));
    assert!(!OBSERVATION_MIGRATION_SOURCE.contains("unique: true"));
    assert!(!presence_ddl.contains("TRIGGER"));
    assert!(!OBSERVATION_MIGRATION_SOURCE.contains("TRIGGER"));
}

/// Keep prepared phases equivalent to the pinned find-or-create and reload source.
#[test]
fn plans_remain_grounded_in_pinned_source_boundaries() {
    assert!(POLICY_SOURCE.contains("LeaderboardTerminalPresence.findOrCreate"));
    assert!(
        POLICY_SOURCE
            .contains("await presence.reload({ lock: transaction.LOCK.UPDATE, transaction })")
    );
    assert!(POLICY_SOURCE.contains("lastObservedAt: null"));
    assert!(SEQUELIZE_MODEL_SOURCE.contains("const found = await this.findOne"));
    assert!(SEQUELIZE_MODEL_SOURCE.contains("return [otherCreated, false]"));
    assert!(SEQUELIZE_MODEL_SOURCE.contains("this.dataValues[createdAtAttr] ="));
    assert!(
        SEQUELIZE_QUERY_GENERATOR_SOURCE
            .contains("WHEN unique_violation THEN GET STACKED DIAGNOSTICS")
    );
    assert!(SEQUELIZE_POSTGRES_QUERY_SOURCE.contains("code: \"23505\""));
}
