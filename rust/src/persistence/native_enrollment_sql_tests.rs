use super::*;

const ENROLLMENT_MODEL_SOURCE: &str =
    include_str!("../../../server/models/LeaderboardAutomaticEnrollment.ts");
const FEATURE_FLAG_MODEL_SOURCE: &str = include_str!("../../../server/models/FeatureFlag.ts");
const ENROLLMENT_MIGRATION_SOURCE: &str = include_str!(
    "../../../server/migrations/20260817000200-create-leaderboard-automatic-enrollments.js"
);
const EXPIRY_MIGRATION_SOURCE: &str = include_str!(
    "../../../server/migrations/20260817000700-add-expiry-observed-at-to-leaderboard-automatic-enrollments.js"
);
const GENERATION_MIGRATION_SOURCE: &str = include_str!(
    "../../../server/migrations/20260817000600-add-server-policy-generation-to-feature-flags.js"
);
const ENROLLMENT_SERVICE_SOURCE: &str =
    include_str!("../../../server/services/leaderboardAutomaticEnrollment.ts");
const POLICY_SOURCE: &str = include_str!("../../../server/lib/leaderboardAutomaticPolicy.ts");
const NATIVE_CONTROLLER_SOURCE: &str =
    include_str!("../../../server/controllers/api/leaderboardAutomaticNative.ts");

const ENROLLMENT_ID: &str = "123e4567-e89b-12d3-a456-426614174000";
const DIGEST: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const SUBJECT: &str = "auth0|subject";
const LIFECYCLE_AT: EnrollmentCleanupDateMilliseconds =
    EnrollmentCleanupDateMilliseconds::new(1_800_000_000_000).unwrap();
const MODEL_CLOCK: NativeEnrollmentModelClock = NativeEnrollmentModelClock::new(
    EnrollmentCleanupDateMilliseconds::new(1_800_000_000_123).unwrap(),
);

/// Require the bounded credential lookup to reuse one digest bind and two columns only.
#[test]
fn credential_lookup_is_parameterized_bounded_and_narrow() {
    let digest = NativeEnrollmentTokenDigest::parse(DIGEST).unwrap();
    let plan = credential_matches_plan(digest);
    assert_eq!(plan.statement, FIND_CREDENTIAL_MATCHES_SQL);
    assert_eq!(plan.binds, [NativeEnrollmentSqlBind::TokenDigest(DIGEST)]);
    assert_eq!(plan.rows, NativeEnrollmentSqlRows::AtMostTwo);
    assert_eq!(
        plan.binds[0].postgres_type(),
        NativeEnrollmentPostgresType::Text
    );
    assert_eq!(plan.statement.matches("$1").count(), 2);
    assert!(
        plan.statement
            .contains("\"currentTokenDigest\" = $1 OR \"predecessorTokenDigest\" = $1")
    );
    assert!(plan.statement.ends_with("LIMIT 2"));
    assert!(!plan.statement.contains("SELECT *"));
    assert!(
        !plan
            .statement
            .contains("currentTokenDigest\", \"predecessorTokenDigest")
    );

    // reject every shape outside the migration's lowercase 64-hex constraint
    for invalid in [
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
        "gggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggg",
    ] {
        assert_eq!(NativeEnrollmentTokenDigest::parse(invalid), None);
    }
}

/// Require exact subject scoping, UUID binding, row locking and ascending identity order.
#[test]
fn locked_auth_and_conflict_queries_keep_distinct_minimal_projections() {
    let subject = NativeEnrollmentSubject::new(SUBJECT);
    let enrollment_id = NativeEnrollmentSqlUuid::parse(ENROLLMENT_ID).unwrap();
    let auth = locked_auth_enrollment_plan(subject, enrollment_id);
    assert_eq!(auth.statement, LOCK_AUTH_ENROLLMENT_SQL);
    assert_eq!(auth.rows, NativeEnrollmentSqlRows::AtMostOne);
    assert_eq!(
        auth.binds,
        [
            NativeEnrollmentSqlBind::Subject(SUBJECT),
            NativeEnrollmentSqlBind::EnrollmentId(ENROLLMENT_ID),
        ]
    );
    assert_eq!(
        auth.binds.map(NativeEnrollmentSqlBind::postgres_type),
        [
            NativeEnrollmentPostgresType::Text,
            NativeEnrollmentPostgresType::Uuid,
        ]
    );
    assert!(
        auth.statement
            .contains("WHERE \"subject\" = $1 AND \"enrollmentId\" = $2")
    );
    assert!(
        auth.statement
            .ends_with("ORDER BY \"enrollmentId\" ASC FOR UPDATE")
    );
    assert!(auth.statement.contains("\"currentTokenDigest\""));
    assert!(auth.statement.contains("\"scopes\", \"platform\""));
    assert!(!auth.statement.contains("SELECT *"));

    let conflicts = locked_subject_conflicts_plan(subject);
    assert_eq!(conflicts.statement, LOCK_SUBJECT_CONFLICT_ENROLLMENTS_SQL);
    assert_eq!(conflicts.rows, NativeEnrollmentSqlRows::ZeroOrMore);
    assert_eq!(conflicts.binds, [NativeEnrollmentSqlBind::Subject(SUBJECT)]);
    assert_eq!(
        conflicts.statement,
        "SELECT \"enrollmentId\", \"revokedAt\" FROM \"LeaderboardAutomaticEnrollments\" WHERE \"subject\" = $1 ORDER BY \"enrollmentId\" ASC FOR UPDATE"
    );
}

/// Accept the full persisted UUID domain without widening untrusted self-revoke input.
#[test]
fn locked_auth_does_not_apply_the_public_uuid_version_filter() {
    use super::super::native_enrollment_revocation::NativeEnrollmentId;

    // both values are valid PostgreSQL UUIDs but not valid public self-revoke arguments
    for value in [
        "018e3753-b590-701f-b79e-617bb190e7d5",
        "00000000-0000-0000-0000-000000000000",
    ] {
        assert!(NativeEnrollmentId::parse(value).is_none());
        let id = NativeEnrollmentSqlUuid::parse(value).unwrap();
        let plan = locked_auth_enrollment_plan(NativeEnrollmentSubject::new(SUBJECT), id);
        assert_eq!(plan.binds[1], NativeEnrollmentSqlBind::EnrollmentId(value));
    }
    assert!(NativeEnrollmentSqlUuid::parse("not-a-uuid").is_none());
    assert!(NativeEnrollmentSqlUuid::parse("00000000-0000-0000-0000-00000000000g").is_none());
}

/// Keep lifecycle time and Sequelize's model clock in separate bind positions.
#[test]
fn revocation_and_expiry_updates_are_scoped_repeat_safe_and_clock_separated() {
    let subject = NativeEnrollmentSubject::new(SUBJECT);
    let enrollment_id = NativeEnrollmentSqlUuid::parse(ENROLLMENT_ID).unwrap();
    let revocation = revoke_enrollment_plan(subject, enrollment_id, LIFECYCLE_AT, MODEL_CLOCK);
    assert_eq!(revocation.statement, REVOKE_ENROLLMENT_SQL);
    assert_eq!(revocation.rows, NativeEnrollmentSqlRows::ExactlyOne);
    assert!(!revocation.rows.accepts(0));
    assert!(revocation.rows.accepts(1));
    assert!(!revocation.rows.accepts(2));
    assert_eq!(
        revocation.binds,
        [
            NativeEnrollmentSqlBind::Subject(SUBJECT),
            NativeEnrollmentSqlBind::EnrollmentId(ENROLLMENT_ID),
            NativeEnrollmentSqlBind::LifecycleTimestampMilliseconds(LIFECYCLE_AT.get()),
            NativeEnrollmentSqlBind::ModelUpdatedAtMilliseconds(MODEL_CLOCK.get()),
        ]
    );
    assert!(revocation.statement.contains("\"detectorEnabled\" = FALSE"));
    assert!(revocation.statement.contains("\"health\" = 'disabled'"));
    assert!(revocation.statement.contains("\"healthUpdatedAt\" = $3"));
    assert!(revocation.statement.contains("\"revokedAt\" = $3"));
    assert!(revocation.statement.contains("\"updatedAt\" = $4"));
    assert!(revocation.statement.contains("AND \"revokedAt\" IS NULL"));

    let expiry = observe_enrollment_expiry_plan(subject, enrollment_id, LIFECYCLE_AT, MODEL_CLOCK);
    assert_eq!(expiry.statement, OBSERVE_ENROLLMENT_EXPIRY_SQL);
    assert_eq!(expiry.rows, NativeEnrollmentSqlRows::ExactlyOne);
    assert!(!expiry.rows.accepts(0));
    assert!(expiry.rows.accepts(1));
    assert!(!expiry.statement.contains("\"revokedAt\""));
    assert_eq!(expiry.binds, revocation.binds);
    assert!(expiry.statement.contains("\"detectorEnabled\" = FALSE"));
    assert!(expiry.statement.contains("\"expiryObservedAt\" = $3"));
    assert!(expiry.statement.contains("\"health\" = 'disabled'"));
    assert!(expiry.statement.contains("\"healthUpdatedAt\" = $3"));
    assert!(expiry.statement.contains("\"updatedAt\" = $4"));
    assert!(
        expiry
            .statement
            .contains("AND \"expiryObservedAt\" IS NULL")
    );
    assert!(expiry.statement.contains("AND \"tokenExpiresAt\" <= $3"));
    assert_ne!(LIFECYCLE_AT.get(), MODEL_CLOCK.get());
}

/// Require exact-current generation guarding and one safe monotonic increment.
#[test]
fn feature_generation_update_is_guarded_monotonic_and_clock_separated() {
    let expected = NativePolicyGeneration::new(11).unwrap();
    let plan = advance_automatic_policy_generation_plan(expected, MODEL_CLOCK).unwrap();
    assert_eq!(plan.statement, ADVANCE_AUTOMATIC_POLICY_GENERATION_SQL);
    assert_eq!(plan.rows, NativeEnrollmentSqlRows::ExactlyOne);
    assert_eq!(
        plan.binds,
        [
            NativeEnrollmentSqlBind::FeatureFlagName(AUTOMATIC_LEADERBOARD_CHECKINS_FLAG),
            NativeEnrollmentSqlBind::PolicyGeneration(11),
            NativeEnrollmentSqlBind::PolicyGeneration(12),
            NativeEnrollmentSqlBind::ModelUpdatedAtMilliseconds(MODEL_CLOCK.get()),
        ]
    );
    assert!(
        plan.statement
            .contains("WHERE \"name\" = $1 AND \"serverPolicyGeneration\" = $2")
    );
    assert!(plan.statement.contains("AND $3 = $2 + 1"));
    assert!(plan.statement.contains("\"updatedAt\" = $4"));
    assert_eq!(
        advance_automatic_policy_generation_plan(
            NativePolicyGeneration::new(9_007_199_254_740_991).unwrap(),
            MODEL_CLOCK,
        ),
        None
    );
}

/// Prove untrusted subject text remains a bind and never changes statement text.
#[test]
fn subject_text_cannot_change_the_parameterized_statement() {
    let hostile = NativeEnrollmentSubject::new("x' OR TRUE; --");
    let enrollment_id = NativeEnrollmentSqlUuid::parse(ENROLLMENT_ID).unwrap();
    let plan = locked_auth_enrollment_plan(hostile, enrollment_id);
    assert_eq!(plan.statement, LOCK_AUTH_ENROLLMENT_SQL);
    assert_eq!(
        plan.binds[0],
        NativeEnrollmentSqlBind::Subject("x' OR TRUE; --")
    );
    assert!(!plan.statement.contains("OR TRUE"));
}

/// Keep every bind's PostgreSQL driver type explicit.
#[test]
fn bind_types_match_existing_postgres_columns() {
    let binds = [
        NativeEnrollmentSqlBind::TokenDigest(DIGEST),
        NativeEnrollmentSqlBind::Subject(SUBJECT),
        NativeEnrollmentSqlBind::EnrollmentId(ENROLLMENT_ID),
        NativeEnrollmentSqlBind::LifecycleTimestampMilliseconds(LIFECYCLE_AT.get()),
        NativeEnrollmentSqlBind::ModelUpdatedAtMilliseconds(MODEL_CLOCK.get()),
        NativeEnrollmentSqlBind::FeatureFlagName(AUTOMATIC_LEADERBOARD_CHECKINS_FLAG),
        NativeEnrollmentSqlBind::PolicyGeneration(12),
    ];
    assert_eq!(
        binds.map(NativeEnrollmentSqlBind::postgres_type),
        [
            NativeEnrollmentPostgresType::Text,
            NativeEnrollmentPostgresType::Text,
            NativeEnrollmentPostgresType::Uuid,
            NativeEnrollmentPostgresType::TimestampWithTimeZone,
            NativeEnrollmentPostgresType::TimestampWithTimeZone,
            NativeEnrollmentPostgresType::Text,
            NativeEnrollmentPostgresType::BigInt,
        ]
    );
}

/// Ground every identifier, predicate and selector in current TypeScript sources.
#[test]
fn sql_contract_is_grounded_in_models_migrations_policy_and_native_selector() {
    assert!(ENROLLMENT_MODEL_SOURCE.contains("tableName: \"LeaderboardAutomaticEnrollments\""));
    assert!(ENROLLMENT_MODEL_SOURCE.contains("currentTokenDigest: {"));
    assert!(ENROLLMENT_MODEL_SOURCE.contains("predecessorTokenDigest: {"));
    assert!(ENROLLMENT_MODEL_SOURCE.contains("updatedAt!: Date"));
    assert!(
        ENROLLMENT_MIGRATION_SOURCE.contains("CHECK (\"currentTokenDigest\" ~ '^[0-9a-f]{64}$')")
    );
    assert!(ENROLLMENT_MIGRATION_SOURCE.contains("[\"predecessorTokenDigest\"]"));
    assert!(EXPIRY_MIGRATION_SOURCE.contains("\"expiryObservedAt\""));
    assert!(ENROLLMENT_SERVICE_SOURCE.contains("limit: 2"));
    assert!(ENROLLMENT_SERVICE_SOURCE.contains("{ currentTokenDigest: digest }"));
    assert!(ENROLLMENT_SERVICE_SOURCE.contains("{ predecessorTokenDigest: digest }"));
    assert!(ENROLLMENT_SERVICE_SOURCE.contains("detectorEnabled: false"));
    assert!(ENROLLMENT_SERVICE_SOURCE.contains("expiryObservedAt: now"));
    assert!(ENROLLMENT_SERVICE_SOURCE.contains("revokedAt: now"));
    assert!(POLICY_SOURCE.contains("order: [[\"enrollmentId\", \"ASC\"]]"));
    assert!(POLICY_SOURCE.contains("{ serverPolicyGeneration: next }"));
    assert!(FEATURE_FLAG_MODEL_SOURCE.contains("tableName: \"FeatureFlags\""));
    assert!(FEATURE_FLAG_MODEL_SOURCE.contains("type: DataTypes.BIGINT"));
    assert!(GENERATION_MIGRATION_SOURCE.contains("\"serverPolicyGeneration\""));
    assert!(
        NATIVE_CONTROLLER_SOURCE
            .contains("await authenticateAutomaticEnrollmentBearer(token, requiredScope)")
    );
}
