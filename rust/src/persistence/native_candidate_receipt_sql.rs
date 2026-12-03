//! Parameterized PostgreSQL plans for privacy-minimal native candidate receipts.

use crate::native_checkin_policy::AutomaticCheckinOutcome;

use super::{
    automatic_enrollment_cleanup::EnrollmentCleanupDateMilliseconds,
    native_enrollment_revocation::NativePolicyGeneration,
    native_enrollment_sql::{
        NativeEnrollmentModelClock, NativeEnrollmentSqlRows, NativeEnrollmentSqlUuid,
    },
};

pub const LOCK_CANDIDATE_RECEIPT_SQL: &str = concat!(
    "SELECT \"id\", \"attemptCount\", \"payloadDigest\", \"state\", ",
    "\"outcome\", \"serverPolicyGeneration\" ",
    "FROM \"LeaderboardAutomaticCandidateReceipts\" ",
    "WHERE \"enrollmentId\" = $1 AND \"candidateKey\" = $2 ",
    "ORDER BY \"id\" ASC FOR UPDATE"
);

pub const INSERT_INITIAL_CANDIDATE_RECEIPT_SQL: &str = concat!(
    "INSERT INTO \"LeaderboardAutomaticCandidateReceipts\" (",
    "\"enrollmentId\", \"candidateKey\", \"payloadDigest\", \"state\", ",
    "\"outcome\", \"attemptCount\", \"checkinId\", \"expiresAt\", ",
    "\"serverPolicyGeneration\", \"createdAt\", \"updatedAt\") VALUES (",
    "$1, $2, $3, 'retryable', 'temporarily_unavailable', 1, NULL, $4, NULL, $5, $5",
    ") RETURNING \"id\""
);

pub const PERSIST_CANDIDATE_RECEIPT_SQL: &str = concat!(
    "UPDATE \"LeaderboardAutomaticCandidateReceipts\" SET ",
    "\"attemptCount\" = $1, \"checkinId\" = $2, \"outcome\" = $3, ",
    "\"serverPolicyGeneration\" = $4, \"state\" = $5, \"updatedAt\" = $6 ",
    "WHERE \"id\" = $7 AND \"enrollmentId\" = $8 ",
    "AND \"candidateKey\" = $9 AND \"payloadDigest\" = $10 ",
    "AND \"state\" = 'retryable' ",
    "RETURNING \"id\""
);

/// Carry one lowercase SHA-256 digest without retaining the raw candidate.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeCandidateReceiptDigest<'a>(&'a str);

impl<'a> NativeCandidateReceiptDigest<'a> {
    /// Parse the migration's exact lowercase 64-hex digest constraint.
    pub fn parse(value: &'a str) -> Option<Self> {
        let bytes = value.as_bytes();
        // require the fixed SHA-256 hexadecimal width
        if bytes.len() != 64 {
            return None;
        }
        // reject uppercase and every non-hexadecimal byte
        if !bytes
            .iter()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
        {
            return None;
        }
        Some(Self(value))
    }

    /// Return the unchanged digest for one text bind.
    pub const fn as_str(self) -> &'a str {
        self.0
    }
}

/// Carry one positive PostgreSQL BIGINT receipt identity.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeCandidateReceiptId(i64);

impl NativeCandidateReceiptId {
    /// Reject identities outside the positive auto-increment domain.
    pub const fn new(value: i64) -> Option<Self> {
        // sequences assign only positive receipt identities
        if value <= 0 {
            return None;
        }
        Some(Self(value))
    }

    /// Return the exact BIGINT bind value.
    pub const fn get(self) -> i64 {
        self.0
    }
}

/// Carry one positive PostgreSQL INTEGER proof-attempt count.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeCandidateReceiptAttemptCount(i32);

impl NativeCandidateReceiptAttemptCount {
    /// Enforce the migration's strictly positive attempt constraint.
    pub const fn new(value: i32) -> Option<Self> {
        // the receipt check constraint excludes zero and negative attempts
        if value <= 0 {
            return None;
        }
        Some(Self(value))
    }

    /// Return the exact INTEGER bind value.
    pub const fn get(self) -> i32 {
        self.0
    }
}

/// Carry one positive PostgreSQL INTEGER credited check-in identity.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeCandidateReceiptCheckinId(i32);

impl NativeCandidateReceiptCheckinId {
    /// Admit only the positive check-in identities produced by the source service.
    pub const fn new(value: i32) -> Option<Self> {
        // auto-incremented leaderboard check-ins are positive
        if value <= 0 {
            return None;
        }
        Some(Self(value))
    }

    /// Return the exact nullable INTEGER payload.
    pub const fn get(self) -> i32 {
        self.0
    }
}

/// Name the three durable receipt states from the migration.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeCandidateReceiptState {
    Retryable,
    FinalCredited,
    FinalRejected,
}

impl NativeCandidateReceiptState {
    /// Return the exact persisted state literal.
    pub const fn as_str(self) -> &'static str {
        // preserve the migration's lowercase state values
        match self {
            Self::Retryable => "retryable",
            Self::FinalCredited => "final_credited",
            Self::FinalRejected => "final_rejected",
        }
    }
}

/// Carry one source-valid retryable or final receipt transition.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeCandidateReceiptTransition {
    checkin_id: Option<NativeCandidateReceiptCheckinId>,
    generation: Option<NativePolicyGeneration>,
    outcome: AutomaticCheckinOutcome,
    state: NativeCandidateReceiptState,
}

impl NativeCandidateReceiptTransition {
    /// Build one retryable transition for the source's three retry outcomes.
    pub const fn retryable(outcome: AutomaticCheckinOutcome) -> Option<Self> {
        // the TypeScript proof validator binds retryability to this exact set
        if !is_retryable_outcome(outcome) {
            return None;
        }
        Some(Self {
            checkin_id: None,
            generation: None,
            outcome,
            state: NativeCandidateReceiptState::Retryable,
        })
    }

    /// Build one immutable non-crediting final transition.
    pub const fn final_rejected(
        outcome: AutomaticCheckinOutcome,
        generation: NativePolicyGeneration,
    ) -> Option<Self> {
        // credited and retryable outcomes cannot inhabit a final rejection
        if matches!(outcome, AutomaticCheckinOutcome::Credited) || is_retryable_outcome(outcome) {
            return None;
        }
        Some(Self {
            checkin_id: None,
            generation: Some(generation),
            outcome,
            state: NativeCandidateReceiptState::FinalRejected,
        })
    }

    /// Build the sole credited final shape with its check-in and generation.
    pub const fn final_credited(
        checkin_id: NativeCandidateReceiptCheckinId,
        generation: NativePolicyGeneration,
    ) -> Self {
        Self {
            checkin_id: Some(checkin_id),
            generation: Some(generation),
            outcome: AutomaticCheckinOutcome::Credited,
            state: NativeCandidateReceiptState::FinalCredited,
        }
    }
}

/// Name the PostgreSQL driver type required by one receipt bind.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeCandidateReceiptPostgresType {
    BigInt,
    Integer,
    Text,
    TimestampWithTimeZone,
    Uuid,
}

/// Preserve semantic ownership and exact positional bind ordering.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeCandidateReceiptSqlBind<'a> {
    EnrollmentId(&'a str),
    CandidateKey(&'a str),
    PayloadDigest(&'a str),
    ExpiryTimestampMilliseconds(i64),
    ModelTimestampMilliseconds(i64),
    AttemptCount(i32),
    CheckinId(Option<i32>),
    Outcome(&'static str),
    PolicyGeneration(Option<i64>),
    State(&'static str),
    ReceiptId(i64),
}

impl NativeCandidateReceiptSqlBind<'_> {
    /// Return the exact database driver type for this semantic bind.
    pub const fn postgres_type(self) -> NativeCandidateReceiptPostgresType {
        // map every bind to its existing Sequelize column type
        match self {
            Self::EnrollmentId(_) => NativeCandidateReceiptPostgresType::Uuid,
            Self::CandidateKey(_) | Self::PayloadDigest(_) | Self::Outcome(_) | Self::State(_) => {
                NativeCandidateReceiptPostgresType::Text
            }
            Self::ExpiryTimestampMilliseconds(_) | Self::ModelTimestampMilliseconds(_) => {
                NativeCandidateReceiptPostgresType::TimestampWithTimeZone
            }
            Self::AttemptCount(_) | Self::CheckinId(_) => {
                NativeCandidateReceiptPostgresType::Integer
            }
            Self::PolicyGeneration(_) | Self::ReceiptId(_) => {
                NativeCandidateReceiptPostgresType::BigInt
            }
        }
    }
}

/// Couple one immutable statement with its ordered binds and row contract.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeCandidateReceiptSqlPlan<'a, const N: usize> {
    pub statement: &'static str,
    pub binds: [NativeCandidateReceiptSqlBind<'a>; N],
    pub rows: NativeEnrollmentSqlRows,
}

/// Distinguish a missing scoped write from an impossible multi-row write.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeCandidateReceiptWriteCardinalityError {
    Missing,
    Multiple,
}

/// Require exactly one returned row before publishing a receipt write.
pub const fn require_candidate_receipt_write(
    actual: u64,
) -> Result<(), NativeCandidateReceiptWriteCardinalityError> {
    // zero rows means the immutable identity scope did not match
    if actual == 0 {
        return Err(NativeCandidateReceiptWriteCardinalityError::Missing);
    }
    // every write statement targets one receipt identity
    if actual > 1 {
        return Err(NativeCandidateReceiptWriteCardinalityError::Multiple);
    }
    Ok(())
}

/// Build the exact enrollment-and-candidate receipt lock.
pub const fn locked_candidate_receipt_plan<'a>(
    enrollment_id: NativeEnrollmentSqlUuid<'a>,
    candidate_key: NativeCandidateReceiptDigest<'a>,
) -> NativeCandidateReceiptSqlPlan<'a, 2> {
    NativeCandidateReceiptSqlPlan {
        statement: LOCK_CANDIDATE_RECEIPT_SQL,
        binds: [
            NativeCandidateReceiptSqlBind::EnrollmentId(enrollment_id.as_str()),
            NativeCandidateReceiptSqlBind::CandidateKey(candidate_key.as_str()),
        ],
        rows: NativeEnrollmentSqlRows::AtMostOne,
    }
}

/// Build the source's initial privacy-minimal retryable receipt insert.
pub const fn insert_initial_candidate_receipt_plan<'a>(
    enrollment_id: NativeEnrollmentSqlUuid<'a>,
    candidate_key: NativeCandidateReceiptDigest<'a>,
    payload_digest: NativeCandidateReceiptDigest<'a>,
    expires_at: EnrollmentCleanupDateMilliseconds,
    model_clock: NativeEnrollmentModelClock,
) -> NativeCandidateReceiptSqlPlan<'a, 5> {
    NativeCandidateReceiptSqlPlan {
        statement: INSERT_INITIAL_CANDIDATE_RECEIPT_SQL,
        binds: [
            NativeCandidateReceiptSqlBind::EnrollmentId(enrollment_id.as_str()),
            NativeCandidateReceiptSqlBind::CandidateKey(candidate_key.as_str()),
            NativeCandidateReceiptSqlBind::PayloadDigest(payload_digest.as_str()),
            NativeCandidateReceiptSqlBind::ExpiryTimestampMilliseconds(expires_at.get()),
            NativeCandidateReceiptSqlBind::ModelTimestampMilliseconds(model_clock.get()),
        ],
        rows: NativeEnrollmentSqlRows::ExactlyOne,
    }
}

/// Transition only a still-retryable row in the immutable receipt identity scope.
pub fn persist_candidate_receipt_plan<'a>(
    attempt_count: NativeCandidateReceiptAttemptCount,
    transition: NativeCandidateReceiptTransition,
    model_clock: NativeEnrollmentModelClock,
    receipt_id: NativeCandidateReceiptId,
    enrollment_id: NativeEnrollmentSqlUuid<'a>,
    candidate_key: NativeCandidateReceiptDigest<'a>,
    payload_digest: NativeCandidateReceiptDigest<'a>,
) -> NativeCandidateReceiptSqlPlan<'a, 10> {
    let generation = transition
        .generation
        .map(NativePolicyGeneration::get)
        .map(|value| i64::try_from(value).expect("safe generation fits PostgreSQL BIGINT"));
    NativeCandidateReceiptSqlPlan {
        statement: PERSIST_CANDIDATE_RECEIPT_SQL,
        binds: [
            NativeCandidateReceiptSqlBind::AttemptCount(attempt_count.get()),
            NativeCandidateReceiptSqlBind::CheckinId(
                transition
                    .checkin_id
                    .map(NativeCandidateReceiptCheckinId::get),
            ),
            NativeCandidateReceiptSqlBind::Outcome(transition.outcome.as_str()),
            NativeCandidateReceiptSqlBind::PolicyGeneration(generation),
            NativeCandidateReceiptSqlBind::State(transition.state.as_str()),
            NativeCandidateReceiptSqlBind::ModelTimestampMilliseconds(model_clock.get()),
            NativeCandidateReceiptSqlBind::ReceiptId(receipt_id.get()),
            NativeCandidateReceiptSqlBind::EnrollmentId(enrollment_id.as_str()),
            NativeCandidateReceiptSqlBind::CandidateKey(candidate_key.as_str()),
            NativeCandidateReceiptSqlBind::PayloadDigest(payload_digest.as_str()),
        ],
        rows: NativeEnrollmentSqlRows::ExactlyOne,
    }
}

/// Match the source service's exact retryable outcome set.
const fn is_retryable_outcome(outcome: AutomaticCheckinOutcome) -> bool {
    matches!(
        outcome,
        AutomaticCheckinOutcome::HistoryWarming
            | AutomaticCheckinOutcome::RateLimited
            | AutomaticCheckinOutcome::TemporarilyUnavailable
    )
}

#[cfg(test)]
#[path = "native_candidate_receipt_sql_tests.rs"]
mod tests;
