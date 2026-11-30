//! pure automatic enrollment duration policy and credential timing

use super::automatic_enrollment_cleanup::{
    AUTOMATIC_ENROLLMENT_DEPENDENCY_RETENTION_MS,
    AUTOMATIC_ENROLLMENT_MINIMUM_DEPENDENCY_RETENTION_MS, EnrollmentCleanupDateMilliseconds,
};

const ONE_DAY_MS: i64 = 24 * 60 * 60 * 1_000;
pub const AUTOMATIC_ENROLLMENT_TOKEN_TTL_MS: i64 = 30 * ONE_DAY_MS;
pub const AUTOMATIC_ENROLLMENT_ROTATE_BEFORE_MS: i64 = 7 * ONE_DAY_MS;
pub const AUTOMATIC_ENROLLMENT_PREDECESSOR_OVERLAP_MS: i64 = ONE_DAY_MS;
const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;

/// optional service duration overrides with javascript number semantics
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EnrollmentTokenPolicyOverrides {
    pub dependency_retention_ms: Option<f64>,
    pub predecessor_overlap_ms: Option<f64>,
    pub rotate_before_ms: Option<f64>,
    pub token_ttl_ms: Option<f64>,
}

/// validated service duration policy
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EnrollmentTokenPolicy {
    dependency_retention_ms: i64,
    predecessor_overlap_ms: i64,
    rotate_before_ms: i64,
    token_ttl_ms: i64,
}

/// invalid configuration and unrepresentable date arithmetic never issue timing
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EnrollmentTokenTimingError {
    InvalidPolicy,
    DateOutOfRange,
}

/// credential timestamps without credential material
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EnrollmentCredentialTiming {
    pub issued_at: EnrollmentCleanupDateMilliseconds,
    pub expires_at: EnrollmentCleanupDateMilliseconds,
    pub rotate_after: EnrollmentCleanupDateMilliseconds,
}

/// convert only exact nonnegative javascript safe durations
fn duration(value: f64) -> Result<i64, EnrollmentTokenTimingError> {
    // reject fractions and values outside the safe integer contract
    if !(0.0..=MAX_SAFE_INTEGER).contains(&value) || value.fract() != 0.0 {
        return Err(EnrollmentTokenTimingError::InvalidPolicy);
    }
    Ok(value as i64)
}

impl EnrollmentTokenPolicy {
    /// resolve defaults and enforce every canonical duration invariant
    pub fn resolve(
        overrides: EnrollmentTokenPolicyOverrides,
    ) -> Result<Self, EnrollmentTokenTimingError> {
        let policy = Self {
            dependency_retention_ms: duration(
                overrides
                    .dependency_retention_ms
                    .unwrap_or(AUTOMATIC_ENROLLMENT_DEPENDENCY_RETENTION_MS as f64),
            )?,
            predecessor_overlap_ms: duration(
                overrides
                    .predecessor_overlap_ms
                    .unwrap_or(AUTOMATIC_ENROLLMENT_PREDECESSOR_OVERLAP_MS as f64),
            )?,
            rotate_before_ms: duration(
                overrides
                    .rotate_before_ms
                    .unwrap_or(AUTOMATIC_ENROLLMENT_ROTATE_BEFORE_MS as f64),
            )?,
            token_ttl_ms: duration(
                overrides
                    .token_ttl_ms
                    .unwrap_or(AUTOMATIC_ENROLLMENT_TOKEN_TTL_MS as f64),
            )?,
        };
        // reject impossible windows rather than normalizing policy values
        if policy.token_ttl_ms == 0
            || policy.rotate_before_ms >= policy.token_ttl_ms
            || policy.predecessor_overlap_ms == 0
            || policy.predecessor_overlap_ms > policy.token_ttl_ms
            || policy.dependency_retention_ms < AUTOMATIC_ENROLLMENT_MINIMUM_DEPENDENCY_RETENTION_MS
        {
            return Err(EnrollmentTokenTimingError::InvalidPolicy);
        }
        Ok(policy)
    }

    /// retain the same retention policy for cleanup consumers
    pub const fn dependency_retention_ms(self) -> i64 {
        self.dependency_retention_ms
    }

    /// match the canonical active and inclusive rotation-window predicate
    pub fn should_rotate(
        self,
        revoked: bool,
        expires_at: EnrollmentCleanupDateMilliseconds,
        now: EnrollmentCleanupDateMilliseconds,
    ) -> bool {
        !revoked
            && expires_at > now
            && expires_at.get() as f64 - now.get() as f64 <= self.rotate_before_ms as f64
    }

    /// compute issuance timing only when both output dates are representable
    pub fn issue_timing(
        self,
        now: EnrollmentCleanupDateMilliseconds,
    ) -> Result<EnrollmentCredentialTiming, EnrollmentTokenTimingError> {
        let expires_at = add_duration(now, self.token_ttl_ms)?;
        let rotate_after = add_duration(expires_at, -self.rotate_before_ms)?;
        Ok(EnrollmentCredentialTiming {
            issued_at: now,
            expires_at,
            rotate_after,
        })
    }

    /// cap predecessor validity at both expiries and the configured overlap
    pub fn predecessor_valid_until(
        self,
        previous_expiry: EnrollmentCleanupDateMilliseconds,
        next: EnrollmentCredentialTiming,
    ) -> Result<EnrollmentCleanupDateMilliseconds, EnrollmentTokenTimingError> {
        let overlap_end = next.issued_at.get() as f64 + self.predecessor_overlap_ms as f64;
        let end = overlap_end
            .min(previous_expiry.get() as f64)
            .min(next.expires_at.get() as f64);
        EnrollmentCleanupDateMilliseconds::new(end as i64)
            .ok_or(EnrollmentTokenTimingError::DateOutOfRange)
    }
}

/// apply javascript date addition only within the representable date range
fn add_duration(
    now: EnrollmentCleanupDateMilliseconds,
    delta: i64,
) -> Result<EnrollmentCleanupDateMilliseconds, EnrollmentTokenTimingError> {
    let value = now.get() as f64 + delta as f64;
    EnrollmentCleanupDateMilliseconds::new(value as i64)
        .ok_or(EnrollmentTokenTimingError::DateOutOfRange)
}

#[cfg(test)]
#[path = "native_enrollment_token_timing_tests.rs"]
mod tests;
