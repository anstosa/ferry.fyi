use super::*;

const CONFIG_MODEL_SOURCE: &str =
    include_str!("../../../server/models/LeaderboardAutomaticTerminalConfig.ts");
const CONFIG_MIGRATION_SOURCE: &str = include_str!(
    "../../../server/migrations/20260817000100-create-leaderboard-automatic-terminal-configs.js"
);
const CONFIG_SERVICE_SOURCE: &str =
    include_str!("../../../server/services/leaderboardAutomaticNativeConfig.ts");
const NATIVE_LOADER_SOURCE: &str = include_str!("../http/native_terminal_config_loader.rs");

const DATABASE_CLOCK: EnrollmentCleanupDateMilliseconds =
    EnrollmentCleanupDateMilliseconds::new(1_800_000_000_000).unwrap();

/// Select the latest active row with one database-clock bind and stable order.
#[test]
fn current_read_is_clock_bounded_descending_and_at_most_one() {
    let plan = current_native_terminal_config_plan(DATABASE_CLOCK);
    assert_eq!(plan.statement, SELECT_CURRENT_NATIVE_TERMINAL_CONFIG_SQL);
    assert_eq!(
        plan.bind,
        NativeTerminalConfigReadBind::ActivatedAtOrBeforeMilliseconds(DATABASE_CLOCK.get())
    );
    assert_eq!(plan.rows, NativeTerminalConfigReadRows::AtMostOne);
    assert_eq!(plan.scope, NativeTerminalConfigReadScope::IndependentRead);
    assert!(plan.rows.accepts(0));
    assert!(plan.rows.accepts(1));
    assert!(!plan.rows.accepts(2));
    assert!(plan.statement.contains("WHERE \"activatedAt\" <= $1"));
    assert!(
        plan.statement
            .ends_with("ORDER BY \"configGeneration\" DESC LIMIT 1")
    );
    assert_eq!(
        plan.bind.postgres_type(),
        NativeTerminalConfigReadPostgresType::TimestampWithTimeZone
    );
}

/// Bind exact historical history to the caller's already-held receipt transaction.
#[test]
fn historical_read_is_positive_safe_primary_generation_and_transaction_scoped() {
    let generation = NativeTerminalConfigGeneration::new(7).unwrap();
    let plan = historical_native_terminal_config_plan(generation);
    assert_eq!(plan.statement, SELECT_HISTORICAL_NATIVE_TERMINAL_CONFIG_SQL);
    assert_eq!(plan.bind, NativeTerminalConfigReadBind::ConfigGeneration(7));
    assert_eq!(plan.rows, NativeTerminalConfigReadRows::AtMostOne);
    assert_eq!(
        plan.scope,
        NativeTerminalConfigReadScope::CallerHeldReceiptTransaction
    );
    assert!(plan.statement.contains("WHERE \"configGeneration\" = $1"));
    assert!(plan.statement.ends_with("LIMIT 1"));
    assert!(!plan.statement.contains("FOR UPDATE"));
    assert_eq!(
        plan.bind.postgres_type(),
        NativeTerminalConfigReadPostgresType::BigInt
    );
    assert_eq!(generation.get(), 7);
}

/// Reject zero and every generation outside JavaScript's exact integer range.
#[test]
fn historical_generation_domain_matches_source_normalization() {
    assert_eq!(NativeTerminalConfigGeneration::new(0), None);
    assert_eq!(
        NativeTerminalConfigGeneration::new(9_007_199_254_740_991)
            .unwrap()
            .get(),
        9_007_199_254_740_991
    );
    assert_eq!(
        NativeTerminalConfigGeneration::new(9_007_199_254_740_992),
        None
    );
}

/// Read exactly the immutable model fields without mutation or fallback SQL.
#[test]
fn projections_are_complete_narrow_and_read_only() {
    const EXPECTED_FIELDS: [&str; 7] = [
        "\"activatedAt\"",
        "\"configGeneration\"",
        "\"contentHash\"",
        "\"generatedAt\"",
        "\"regionJson\"",
        "\"retainUntil\"",
        "\"schemaVersion\"",
    ];
    // every immutable model field appears exactly once in each projection
    for statement in [
        SELECT_CURRENT_NATIVE_TERMINAL_CONFIG_SQL,
        SELECT_HISTORICAL_NATIVE_TERMINAL_CONFIG_SQL,
    ] {
        let projection = statement.split(" FROM ").next().unwrap();
        // reject broad or effectful statement shapes
        assert!(statement.starts_with("SELECT "));
        assert!(!statement.contains("SELECT *"));
        assert!(!statement.contains("INSERT"));
        assert!(!statement.contains("UPDATE"));
        assert!(!statement.contains("DELETE"));
        // require each exact model field once
        for field in EXPECTED_FIELDS {
            assert_eq!(projection.matches(field).count(), 1, "{field}");
        }
    }
}

/// Ground selectors, fields and transaction intent in current source authorities.
#[test]
fn plans_match_model_migration_service_and_native_loader() {
    assert!(CONFIG_MODEL_SOURCE.contains("tableName: \"LeaderboardAutomaticTerminalConfigs\""));
    assert!(CONFIG_MODEL_SOURCE.contains("timestamps: false"));
    assert!(CONFIG_MODEL_SOURCE.contains("configGeneration!: number | string"));
    assert!(CONFIG_MIGRATION_SOURCE.contains("primaryKey: true"));
    assert!(CONFIG_MIGRATION_SOURCE.contains("CHECK (\"generatedAt\" <= \"activatedAt\")"));
    assert!(CONFIG_SERVICE_SOURCE.contains("where: { activatedAt: { [Op.lte]: now } }"));
    assert!(CONFIG_SERVICE_SOURCE.contains("order: [[\"configGeneration\", \"DESC\"]]"));
    assert!(CONFIG_SERVICE_SOURCE.contains("findByPk(generation, { transaction })"));
    assert!(CONFIG_SERVICE_SOURCE.contains("without runtime regeneration"));
    assert!(NATIVE_LOADER_SOURCE.contains("ConfigGenerationDescending"));
    assert!(NATIVE_LOADER_SOURCE.contains("find_by_primary_generation(generation, transaction)"));
}
