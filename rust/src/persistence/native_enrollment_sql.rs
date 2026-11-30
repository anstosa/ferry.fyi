//! Parameterized PostgreSQL plans for bounded native enrollment data access.

use super::automatic_enrollment_cleanup::EnrollmentCleanupDateMilliseconds;
use super::native_enrollment_revocation::NativePolicyGeneration;

pub const AUTOMATIC_LEADERBOARD_CHECKINS_FLAG: &str = "automaticLeaderboardCheckins";

pub const FIND_CREDENTIAL_MATCHES_SQL: &str = concat!(
    "SELECT \"enrollmentId\", \"subject\" ",
    "FROM \"LeaderboardAutomaticEnrollments\" ",
    "WHERE \"currentTokenDigest\" = $1 OR \"predecessorTokenDigest\" = $1 ",
    "LIMIT 2"
);

pub const LOCK_AUTH_ENROLLMENT_SQL: &str = concat!(
    "SELECT \"enrollmentId\", \"subject\", \"currentTokenDigest\", ",
    "\"predecessorTokenDigest\", \"predecessorAcknowledgedAt\", ",
    "\"predecessorValidUntil\", \"tokenExpiresAt\", \"revokedAt\", ",
    "\"expiryObservedAt\", \"scopes\", \"platform\" ",
    "FROM \"LeaderboardAutomaticEnrollments\" ",
    "WHERE \"subject\" = $1 AND \"enrollmentId\" = $2 ",
    "ORDER BY \"enrollmentId\" ASC FOR UPDATE"
);

pub const LOCK_SUBJECT_CONFLICT_ENROLLMENTS_SQL: &str = concat!(
    "SELECT \"enrollmentId\", \"revokedAt\" ",
    "FROM \"LeaderboardAutomaticEnrollments\" ",
    "WHERE \"subject\" = $1 ",
    "ORDER BY \"enrollmentId\" ASC FOR UPDATE"
);

pub const REVOKE_ENROLLMENT_SQL: &str = concat!(
    "UPDATE \"LeaderboardAutomaticEnrollments\" SET ",
    "\"detectorEnabled\" = FALSE, \"health\" = 'disabled', ",
    "\"healthUpdatedAt\" = $3, \"revokedAt\" = $3, \"updatedAt\" = $4 ",
    "WHERE \"subject\" = $1 AND \"enrollmentId\" = $2 ",
    "AND \"revokedAt\" IS NULL RETURNING \"enrollmentId\""
);

pub const OBSERVE_ENROLLMENT_EXPIRY_SQL: &str = concat!(
    "UPDATE \"LeaderboardAutomaticEnrollments\" SET ",
    "\"detectorEnabled\" = FALSE, \"expiryObservedAt\" = $3, ",
    "\"health\" = 'disabled', \"healthUpdatedAt\" = $3, \"updatedAt\" = $4 ",
    "WHERE \"subject\" = $1 AND \"enrollmentId\" = $2 ",
    "AND \"expiryObservedAt\" IS NULL ",
    "AND \"tokenExpiresAt\" <= $3 RETURNING \"enrollmentId\""
);

pub const ADVANCE_AUTOMATIC_POLICY_GENERATION_SQL: &str = concat!(
    "UPDATE \"FeatureFlags\" SET ",
    "\"serverPolicyGeneration\" = $3, \"updatedAt\" = $4 ",
    "WHERE \"name\" = $1 AND \"serverPolicyGeneration\" = $2 ",
    "AND $3 = $2 + 1 RETURNING \"serverPolicyGeneration\""
);

/// Carry one canonical lowercase SHA-256 token digest.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeEnrollmentTokenDigest<'a>(&'a str);

impl<'a> NativeEnrollmentTokenDigest<'a> {
    /// Parse the migration's exact lowercase 64-hex digest shape.
    pub fn parse(value: &'a str) -> Option<Self> {
        let bytes = value.as_bytes();
        // require the exact SHA-256 hexadecimal width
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

    /// Return the unchanged digest for a text bind without logging it.
    pub const fn as_str(self) -> &'a str {
        self.0
    }
}

/// Carry an opaque subject bind without adding a nonexistent schema constraint.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeEnrollmentSubject<'a>(&'a str);

impl<'a> NativeEnrollmentSubject<'a> {
    /// Preserve the exact authenticated subject as a parameter value.
    pub const fn new(value: &'a str) -> Self {
        Self(value)
    }

    /// Return the unchanged subject text.
    pub const fn as_str(self) -> &'a str {
        self.0
    }
}

/// Carry a PostgreSQL UUID without applying the self-revoke request's version restriction.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeEnrollmentSqlUuid<'a>(&'a str);

impl<'a> NativeEnrollmentSqlUuid<'a> {
    /// Admit the hyphenated PostgreSQL output form for any UUID version or variant.
    pub fn parse(value: &'a str) -> Option<Self> {
        // verify every separator and hex byte without narrowing the persisted UUID domain
        let valid = value.len() == 36
            && value
                .bytes()
                .enumerate()
                .all(|(position, byte)| match position {
                    8 | 13 | 18 | 23 => byte == b'-',
                    _ => byte.is_ascii_hexdigit(),
                });
        valid.then_some(Self(value))
    }

    /// Bind the original spelling without modifying subject-owned identity checks.
    pub const fn as_str(self) -> &'a str {
        self.0
    }
}

/// Keep Sequelize's automatic model timestamp distinct from lifecycle time.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeEnrollmentModelClock(EnrollmentCleanupDateMilliseconds);

impl NativeEnrollmentModelClock {
    /// Wrap the separately sampled Sequelize `updatedAt` model clock.
    pub const fn new(value: EnrollmentCleanupDateMilliseconds) -> Self {
        Self(value)
    }

    /// Return the separately sampled model-clock milliseconds.
    pub const fn get(self) -> i64 {
        self.0.get()
    }
}

/// Name the PostgreSQL type required for one bind position.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeEnrollmentPostgresType {
    BigInt,
    Text,
    TimestampWithTimeZone,
    Uuid,
}

/// Bound the rows one statement may return or mutate.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeEnrollmentSqlRows {
    AtMostOne,
    AtMostTwo,
    ExactlyOne,
    ZeroOrMore,
}

impl NativeEnrollmentSqlRows {
    /// Require the adapter to check the exact returned-row contract.
    pub const fn accepts(self, actual: u64) -> bool {
        match self {
            Self::AtMostOne => actual <= 1,
            Self::AtMostTwo => actual <= 2,
            Self::ExactlyOne => actual == 1,
            Self::ZeroOrMore => true,
        }
    }
}

/// Preserve semantic bind ownership and exact positional ordering.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeEnrollmentSqlBind<'a> {
    TokenDigest(&'a str),
    Subject(&'a str),
    EnrollmentId(&'a str),
    LifecycleTimestampMilliseconds(i64),
    ModelUpdatedAtMilliseconds(i64),
    FeatureFlagName(&'a str),
    PolicyGeneration(i64),
}

impl NativeEnrollmentSqlBind<'_> {
    /// Return the driver type required by this semantic bind.
    pub const fn postgres_type(self) -> NativeEnrollmentPostgresType {
        // map semantic ownership to the existing PostgreSQL schema type
        match self {
            Self::TokenDigest(_) | Self::Subject(_) | Self::FeatureFlagName(_) => {
                NativeEnrollmentPostgresType::Text
            }
            Self::EnrollmentId(_) => NativeEnrollmentPostgresType::Uuid,
            Self::LifecycleTimestampMilliseconds(_) | Self::ModelUpdatedAtMilliseconds(_) => {
                NativeEnrollmentPostgresType::TimestampWithTimeZone
            }
            Self::PolicyGeneration(_) => NativeEnrollmentPostgresType::BigInt,
        }
    }
}

/// Couple one immutable statement with its complete ordered bind vector.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeEnrollmentSqlPlan<'a, const N: usize> {
    pub statement: &'static str,
    pub binds: [NativeEnrollmentSqlBind<'a>; N],
    pub rows: NativeEnrollmentSqlRows,
}

/// Build the bounded pre-authentication current-or-predecessor lookup.
pub const fn credential_matches_plan(
    digest: NativeEnrollmentTokenDigest<'_>,
) -> NativeEnrollmentSqlPlan<'_, 1> {
    NativeEnrollmentSqlPlan {
        statement: FIND_CREDENTIAL_MATCHES_SQL,
        binds: [NativeEnrollmentSqlBind::TokenDigest(digest.as_str())],
        rows: NativeEnrollmentSqlRows::AtMostTwo,
    }
}

/// Build the exact subject-and-UUID locked authentication-row lookup.
pub const fn locked_auth_enrollment_plan<'a>(
    subject: NativeEnrollmentSubject<'a>,
    enrollment_id: NativeEnrollmentSqlUuid<'a>,
) -> NativeEnrollmentSqlPlan<'a, 2> {
    NativeEnrollmentSqlPlan {
        statement: LOCK_AUTH_ENROLLMENT_SQL,
        binds: [
            NativeEnrollmentSqlBind::Subject(subject.as_str()),
            NativeEnrollmentSqlBind::EnrollmentId(enrollment_id.as_str()),
        ],
        rows: NativeEnrollmentSqlRows::AtMostOne,
    }
}

/// Build the all-row subject lock used by conflict retirement.
pub const fn locked_subject_conflicts_plan(
    subject: NativeEnrollmentSubject<'_>,
) -> NativeEnrollmentSqlPlan<'_, 1> {
    NativeEnrollmentSqlPlan {
        statement: LOCK_SUBJECT_CONFLICT_ENROLLMENTS_SQL,
        binds: [NativeEnrollmentSqlBind::Subject(subject.as_str())],
        rows: NativeEnrollmentSqlRows::ZeroOrMore,
    }
}

/// Update one locked active row, requiring exactly one returned identity.
pub const fn revoke_enrollment_plan<'a>(
    subject: NativeEnrollmentSubject<'a>,
    enrollment_id: NativeEnrollmentSqlUuid<'a>,
    lifecycle_at: EnrollmentCleanupDateMilliseconds,
    model_clock: NativeEnrollmentModelClock,
) -> NativeEnrollmentSqlPlan<'a, 4> {
    NativeEnrollmentSqlPlan {
        statement: REVOKE_ENROLLMENT_SQL,
        binds: [
            NativeEnrollmentSqlBind::Subject(subject.as_str()),
            NativeEnrollmentSqlBind::EnrollmentId(enrollment_id.as_str()),
            NativeEnrollmentSqlBind::LifecycleTimestampMilliseconds(lifecycle_at.get()),
            NativeEnrollmentSqlBind::ModelUpdatedAtMilliseconds(model_clock.get()),
        ],
        rows: NativeEnrollmentSqlRows::ExactlyOne,
    }
}

/// Observe a newly due expiry on one locked row regardless of its revocation state.
pub const fn observe_enrollment_expiry_plan<'a>(
    subject: NativeEnrollmentSubject<'a>,
    enrollment_id: NativeEnrollmentSqlUuid<'a>,
    lifecycle_at: EnrollmentCleanupDateMilliseconds,
    model_clock: NativeEnrollmentModelClock,
) -> NativeEnrollmentSqlPlan<'a, 4> {
    NativeEnrollmentSqlPlan {
        statement: OBSERVE_ENROLLMENT_EXPIRY_SQL,
        binds: [
            NativeEnrollmentSqlBind::Subject(subject.as_str()),
            NativeEnrollmentSqlBind::EnrollmentId(enrollment_id.as_str()),
            NativeEnrollmentSqlBind::LifecycleTimestampMilliseconds(lifecycle_at.get()),
            NativeEnrollmentSqlBind::ModelUpdatedAtMilliseconds(model_clock.get()),
        ],
        rows: NativeEnrollmentSqlRows::ExactlyOne,
    }
}

/// Build one guarded monotonic automatic-feature generation update.
pub fn advance_automatic_policy_generation_plan(
    expected: NativePolicyGeneration,
    model_clock: NativeEnrollmentModelClock,
) -> Option<NativeEnrollmentSqlPlan<'static, 4>> {
    let next = expected
        .get()
        .checked_add(1)
        .and_then(NativePolicyGeneration::new)?;
    let expected_database_value = i64::try_from(expected.get()).ok()?;
    let next_database_value = i64::try_from(next.get()).ok()?;
    Some(NativeEnrollmentSqlPlan {
        statement: ADVANCE_AUTOMATIC_POLICY_GENERATION_SQL,
        binds: [
            NativeEnrollmentSqlBind::FeatureFlagName(AUTOMATIC_LEADERBOARD_CHECKINS_FLAG),
            NativeEnrollmentSqlBind::PolicyGeneration(expected_database_value),
            NativeEnrollmentSqlBind::PolicyGeneration(next_database_value),
            NativeEnrollmentSqlBind::ModelUpdatedAtMilliseconds(model_clock.get()),
        ],
        rows: NativeEnrollmentSqlRows::ExactlyOne,
    })
}

#[cfg(test)]
#[path = "native_enrollment_sql_tests.rs"]
mod tests;
