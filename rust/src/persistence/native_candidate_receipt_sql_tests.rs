use super::*;

const RECEIPT_MODEL_SOURCE: &str =
    include_str!("../../../server/models/LeaderboardAutomaticCandidateReceipt.ts");
const RECEIPT_MIGRATION_SOURCE: &str = include_str!(
    "../../../server/migrations/20260817000300-create-leaderboard-automatic-candidate-receipts.js"
);
const GENERATION_MIGRATION_SOURCE: &str = include_str!(
    "../../../server/migrations/20260817000900-store-final-policy-generation-on-automatic-receipts.js"
);
const POLICY_SOURCE: &str = include_str!("../../../server/lib/leaderboardAutomaticPolicy.ts");
const RECEIPT_SERVICE_SOURCE: &str =
    include_str!("../../../server/services/leaderboardAutomaticCandidateReceipts.ts");
const SEQUELIZE_MODEL_SOURCE: &str = include_str!("../../../node_modules/sequelize/lib/model.js");

const ENROLLMENT_ID: &str = "123e4567-e89b-12d3-a456-426614174000";
const CANDIDATE_KEY: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const PAYLOAD_DIGEST: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const EXPIRES_AT: EnrollmentCleanupDateMilliseconds =
    EnrollmentCleanupDateMilliseconds::new(1_800_000_000_000).unwrap();
const MODEL_CLOCK: NativeEnrollmentModelClock = NativeEnrollmentModelClock::new(
    EnrollmentCleanupDateMilliseconds::new(1_800_000_000_123).unwrap(),
);

/// Build one canonical identity fixture for each plan test.
fn identities() -> (
    NativeEnrollmentSqlUuid<'static>,
    NativeCandidateReceiptDigest<'static>,
    NativeCandidateReceiptDigest<'static>,
) {
    (
        NativeEnrollmentSqlUuid::parse(ENROLLMENT_ID).unwrap(),
        NativeCandidateReceiptDigest::parse(CANDIDATE_KEY).unwrap(),
        NativeCandidateReceiptDigest::parse(PAYLOAD_DIGEST).unwrap(),
    )
}

/// Lock only one enrollment-and-candidate key in stable receipt-id order.
#[test]
fn locked_receipt_is_parameterized_narrow_and_bounded() {
    let (enrollment_id, candidate_key, _) = identities();
    let plan = locked_candidate_receipt_plan(enrollment_id, candidate_key);
    assert_eq!(plan.statement, LOCK_CANDIDATE_RECEIPT_SQL);
    assert_eq!(
        plan.binds,
        [
            NativeCandidateReceiptSqlBind::EnrollmentId(ENROLLMENT_ID),
            NativeCandidateReceiptSqlBind::CandidateKey(CANDIDATE_KEY),
        ]
    );
    assert_eq!(plan.rows, NativeEnrollmentSqlRows::AtMostOne);
    assert!(plan.rows.accepts(0));
    assert!(plan.rows.accepts(1));
    assert!(!plan.rows.accepts(2));
    assert!(
        plan.statement
            .contains("WHERE \"enrollmentId\" = $1 AND \"candidateKey\" = $2")
    );
    assert!(plan.statement.ends_with("ORDER BY \"id\" ASC FOR UPDATE"));
    assert!(!plan.statement.contains("SELECT *"));
    assert!(!plan.statement.contains("checkinId"));
    assert!(!plan.statement.contains("createdAt"));
}

/// Insert exactly the fixed retryable source shape with one shared model clock.
#[test]
fn initial_insert_is_minimal_retryable_and_clock_exact() {
    let (enrollment_id, candidate_key, payload_digest) = identities();
    let plan = insert_initial_candidate_receipt_plan(
        enrollment_id,
        candidate_key,
        payload_digest,
        EXPIRES_AT,
        MODEL_CLOCK,
    );
    assert_eq!(plan.statement, INSERT_INITIAL_CANDIDATE_RECEIPT_SQL);
    assert_eq!(plan.rows, NativeEnrollmentSqlRows::ExactlyOne);
    assert!(!plan.rows.accepts(0));
    assert!(plan.rows.accepts(1));
    assert_eq!(
        plan.binds,
        [
            NativeCandidateReceiptSqlBind::EnrollmentId(ENROLLMENT_ID),
            NativeCandidateReceiptSqlBind::CandidateKey(CANDIDATE_KEY),
            NativeCandidateReceiptSqlBind::PayloadDigest(PAYLOAD_DIGEST),
            NativeCandidateReceiptSqlBind::ExpiryTimestampMilliseconds(EXPIRES_AT.get()),
            NativeCandidateReceiptSqlBind::ModelTimestampMilliseconds(MODEL_CLOCK.get()),
        ]
    );
    assert!(
        plan.statement
            .contains("'retryable', 'temporarily_unavailable', 1, NULL, $4, NULL, $5, $5")
    );
    assert!(plan.statement.ends_with("RETURNING \"id\""));
    assert!(!plan.statement.contains("candidateId"));
}

/// Keep retryable persistence generation-free and non-crediting.
#[test]
fn retryable_persist_has_nullable_generation_and_full_identity_scope() {
    let (enrollment_id, candidate_key, payload_digest) = identities();
    let transition =
        NativeCandidateReceiptTransition::retryable(AutomaticCheckinOutcome::HistoryWarming)
            .unwrap();
    let plan = persist_candidate_receipt_plan(
        NativeCandidateReceiptAttemptCount::new(2).unwrap(),
        transition,
        MODEL_CLOCK,
        NativeCandidateReceiptId::new(41).unwrap(),
        enrollment_id,
        candidate_key,
        payload_digest,
    );
    assert_eq!(plan.statement, PERSIST_CANDIDATE_RECEIPT_SQL);
    assert_eq!(plan.rows, NativeEnrollmentSqlRows::ExactlyOne);
    assert_eq!(
        plan.binds,
        [
            NativeCandidateReceiptSqlBind::AttemptCount(2),
            NativeCandidateReceiptSqlBind::CheckinId(None),
            NativeCandidateReceiptSqlBind::Outcome("history_warming"),
            NativeCandidateReceiptSqlBind::PolicyGeneration(None),
            NativeCandidateReceiptSqlBind::State("retryable"),
            NativeCandidateReceiptSqlBind::ModelTimestampMilliseconds(MODEL_CLOCK.get()),
            NativeCandidateReceiptSqlBind::ReceiptId(41),
            NativeCandidateReceiptSqlBind::EnrollmentId(ENROLLMENT_ID),
            NativeCandidateReceiptSqlBind::CandidateKey(CANDIDATE_KEY),
            NativeCandidateReceiptSqlBind::PayloadDigest(PAYLOAD_DIGEST),
        ]
    );
    assert!(
        plan.statement.contains(
            "WHERE \"id\" = $7 AND \"enrollmentId\" = $8 AND \"candidateKey\" = $9 AND \"payloadDigest\" = $10"
        )
    );
    assert!(plan.statement.contains("AND \"state\" = 'retryable'"));
    assert!(!plan.statement.contains("candidateId"));
}

/// Persist every final rejection with its exact replay generation.
#[test]
fn final_rejected_persist_carries_generation_without_checkin() {
    let (enrollment_id, candidate_key, payload_digest) = identities();
    let transition = NativeCandidateReceiptTransition::final_rejected(
        AutomaticCheckinOutcome::OutsideTerminal,
        NativePolicyGeneration::new(12).unwrap(),
    )
    .unwrap();
    let plan = persist_candidate_receipt_plan(
        NativeCandidateReceiptAttemptCount::new(3).unwrap(),
        transition,
        MODEL_CLOCK,
        NativeCandidateReceiptId::new(42).unwrap(),
        enrollment_id,
        candidate_key,
        payload_digest,
    );
    assert_eq!(
        &plan.binds[..5],
        &[
            NativeCandidateReceiptSqlBind::AttemptCount(3),
            NativeCandidateReceiptSqlBind::CheckinId(None),
            NativeCandidateReceiptSqlBind::Outcome("outside_terminal"),
            NativeCandidateReceiptSqlBind::PolicyGeneration(Some(12)),
            NativeCandidateReceiptSqlBind::State("final_rejected"),
        ]
    );
}

/// Persist the sole credited shape with a check-in and replay generation.
#[test]
fn final_credited_persist_derives_credited_shape() {
    let (enrollment_id, candidate_key, payload_digest) = identities();
    let transition = NativeCandidateReceiptTransition::final_credited(
        NativeCandidateReceiptCheckinId::new(77).unwrap(),
        NativePolicyGeneration::new(13).unwrap(),
    );
    let plan = persist_candidate_receipt_plan(
        NativeCandidateReceiptAttemptCount::new(1).unwrap(),
        transition,
        MODEL_CLOCK,
        NativeCandidateReceiptId::new(43).unwrap(),
        enrollment_id,
        candidate_key,
        payload_digest,
    );
    assert_eq!(
        &plan.binds[..5],
        &[
            NativeCandidateReceiptSqlBind::AttemptCount(1),
            NativeCandidateReceiptSqlBind::CheckinId(Some(77)),
            NativeCandidateReceiptSqlBind::Outcome("credited"),
            NativeCandidateReceiptSqlBind::PolicyGeneration(Some(13)),
            NativeCandidateReceiptSqlBind::State("final_credited"),
        ]
    );
}

/// Reject every invalid digest, identity, counter and transition shape before SQL.
#[test]
fn typed_values_exclude_invalid_persist_shapes() {
    // reject every value outside the migration's lowercase digest constraint
    for invalid in [
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
        "gggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggggg",
    ] {
        assert_eq!(NativeCandidateReceiptDigest::parse(invalid), None);
    }
    assert_eq!(NativeCandidateReceiptId::new(0), None);
    assert_eq!(NativeCandidateReceiptAttemptCount::new(-1), None);
    assert_eq!(NativeCandidateReceiptCheckinId::new(0), None);
    assert_eq!(
        NativeCandidateReceiptTransition::retryable(AutomaticCheckinOutcome::OutsideTerminal),
        None
    );
    assert_eq!(
        NativeCandidateReceiptTransition::final_rejected(
            AutomaticCheckinOutcome::Credited,
            NativePolicyGeneration::new(1).unwrap(),
        ),
        None
    );
    assert_eq!(
        NativeCandidateReceiptTransition::final_rejected(
            AutomaticCheckinOutcome::RateLimited,
            NativePolicyGeneration::new(1).unwrap(),
        ),
        None
    );
}

/// Fail closed on both missing and impossible multi-row writes.
#[test]
fn write_cardinality_must_be_exactly_one() {
    assert_eq!(
        require_candidate_receipt_write(0),
        Err(NativeCandidateReceiptWriteCardinalityError::Missing)
    );
    assert_eq!(require_candidate_receipt_write(1), Ok(()));
    assert_eq!(
        require_candidate_receipt_write(2),
        Err(NativeCandidateReceiptWriteCardinalityError::Multiple)
    );
}

/// Keep every bind's PostgreSQL type and source authority explicit.
#[test]
fn bind_types_and_source_contracts_match_current_schema() {
    let binds = [
        NativeCandidateReceiptSqlBind::EnrollmentId(ENROLLMENT_ID),
        NativeCandidateReceiptSqlBind::CandidateKey(CANDIDATE_KEY),
        NativeCandidateReceiptSqlBind::PayloadDigest(PAYLOAD_DIGEST),
        NativeCandidateReceiptSqlBind::ExpiryTimestampMilliseconds(EXPIRES_AT.get()),
        NativeCandidateReceiptSqlBind::ModelTimestampMilliseconds(MODEL_CLOCK.get()),
        NativeCandidateReceiptSqlBind::AttemptCount(1),
        NativeCandidateReceiptSqlBind::CheckinId(Some(1)),
        NativeCandidateReceiptSqlBind::Outcome("credited"),
        NativeCandidateReceiptSqlBind::PolicyGeneration(Some(1)),
        NativeCandidateReceiptSqlBind::State("final_credited"),
        NativeCandidateReceiptSqlBind::ReceiptId(1),
    ];
    assert_eq!(
        binds.map(NativeCandidateReceiptSqlBind::postgres_type),
        [
            NativeCandidateReceiptPostgresType::Uuid,
            NativeCandidateReceiptPostgresType::Text,
            NativeCandidateReceiptPostgresType::Text,
            NativeCandidateReceiptPostgresType::TimestampWithTimeZone,
            NativeCandidateReceiptPostgresType::TimestampWithTimeZone,
            NativeCandidateReceiptPostgresType::Integer,
            NativeCandidateReceiptPostgresType::Integer,
            NativeCandidateReceiptPostgresType::Text,
            NativeCandidateReceiptPostgresType::BigInt,
            NativeCandidateReceiptPostgresType::Text,
            NativeCandidateReceiptPostgresType::BigInt,
        ]
    );
    assert!(RECEIPT_MODEL_SOURCE.contains("tableName: \"LeaderboardAutomaticCandidateReceipts\""));
    assert!(RECEIPT_MODEL_SOURCE.contains("serverPolicyGeneration: { allowNull: true"));
    assert!(RECEIPT_MIGRATION_SOURCE.contains("CHECK (\"candidateKey\" ~ '^[0-9a-f]{64}$')"));
    assert!(RECEIPT_MIGRATION_SOURCE.contains("CHECK (\"payloadDigest\" ~ '^[0-9a-f]{64}$')"));
    assert!(RECEIPT_MIGRATION_SOURCE.contains("CHECK (\"attemptCount\" > 0)"));
    assert!(GENERATION_MIGRATION_SOURCE.contains("\"serverPolicyGeneration\" IS NULL"));
    assert!(GENERATION_MIGRATION_SOURCE.contains("BETWEEN 0 AND 9007199254740991"));
    assert!(POLICY_SOURCE.contains("order: [[\"id\", \"ASC\"]]"));
    assert!(POLICY_SOURCE.contains("lock: transaction.LOCK.UPDATE"));
    assert!(RECEIPT_SERVICE_SOURCE.contains("attemptCount: 1"));
    assert!(RECEIPT_SERVICE_SOURCE.contains("outcome: \"temporarily_unavailable\""));
    assert!(
        RECEIPT_SERVICE_SOURCE
            .contains("proof.disposition === \"final\" ? serverPolicyGeneration : null")
    );
    assert!(
        SEQUELIZE_MODEL_SOURCE.contains("const now = Utils.now(this.sequelize.options.dialect)")
    );
    assert!(SEQUELIZE_MODEL_SOURCE.contains("this.dataValues[updatedAtAttr] = this.constructor._getDefaultTimestamp(updatedAtAttr) || now"));
    assert!(SEQUELIZE_MODEL_SOURCE.contains("this.dataValues[createdAtAttr] = this.constructor._getDefaultTimestamp(createdAtAttr) || now"));
}
