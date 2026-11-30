//! Decide candidate service admission before any domain or proof locks.

use crate::{
    native_checkin_policy::{
        AUTOMATIC_CHECKIN_CANDIDATE_RETENTION_MS, AutomaticCheckinNativeScope,
        AutomaticCheckinOutcome,
    },
    persistence::automatic_enrollment_cleanup::EnrollmentCleanupDateMilliseconds as Time,
};

const JAVASCRIPT_MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;

/// Prove that the caller already admitted the candidate-write credential scope.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeCandidateWriteScope(());

impl NativeCandidateWriteScope {
    /// Build the service token only from the exact generated candidate-write scope.
    pub fn from_scopes(scopes: &[AutomaticCheckinNativeScope]) -> Option<Self> {
        // authentication owns missing-scope denial before service policy evaluation
        scopes
            .contains(&AutomaticCheckinNativeScope::CandidatesWrite)
            .then_some(Self(()))
    }
}

/// Preserve one locked flag and its subject allowlist fact.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeCandidateServiceFlag {
    pub enabled: bool,
    pub kill_switch: bool,
    pub allowlisted: bool,
}

impl NativeCandidateServiceFlag {
    /// Apply kill-switch precedence before global or subject admission.
    const fn effective(self) -> bool {
        !self.kill_switch && (self.enabled || self.allowlisted)
    }
}

/// Preserve only profile facts read by automatic candidate policy.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeCandidateServiceProfile {
    pub automatic_checkins_enabled: bool,
    pub opted_out: bool,
}

/// Borrow the addressed locked enrollment without acquiring proof state.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeCandidateServiceEnrollment<'a> {
    pub enrollment_id: &'a str,
    pub detector_enabled: bool,
    pub health_is_healthy: bool,
    pub revoked_at: Option<Time>,
    pub token_expires_at: Time,
}

/// Carry the exact locked facts needed before proof work.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeCandidateServicePolicy<'a> {
    pub parent: NativeCandidateServiceFlag,
    pub automatic: NativeCandidateServiceFlag,
    pub profile: Option<NativeCandidateServiceProfile>,
    pub enrollment: NativeCandidateServiceEnrollment<'a>,
}

/// Match the shared clock classifier's three closed decisions.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeCandidateServerTimeDecision {
    Admitted,
    Expired,
    FutureTimestamp,
}

impl NativeCandidateServerTimeDecision {
    /// Return the exact shared TypeScript decision literal.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Admitted => "admitted",
            Self::Expired => "expired",
            Self::FutureTimestamp => "future_timestamp",
        }
    }

    /// Convert only time denials into their generated response outcome.
    const fn denial(self) -> Option<AutomaticCheckinOutcome> {
        match self {
            Self::Admitted => None,
            Self::Expired => Some(AutomaticCheckinOutcome::Expired),
            Self::FutureTimestamp => Some(AutomaticCheckinOutcome::FutureTimestamp),
        }
    }
}

/// Command the transaction owner to observe inclusive credential expiry.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeCandidateExpiryCommand<'a> {
    pub enrollment_id: &'a str,
    pub expected_token_expires_at: Time,
    pub observed_at: Time,
}

impl NativeCandidateExpiryCommand<'_> {
    /// Return the fixed denial selected after expiry observation completes.
    pub const fn completion_outcome(self) -> AutomaticCheckinOutcome {
        AutomaticCheckinOutcome::EnrollmentExpired
    }
}

/// Separate caller-owned expiry effects from pure denial and proof admission.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeCandidateServiceAdmission<'a> {
    ObserveExpiry(NativeCandidateExpiryCommand<'a>),
    Denied(AutomaticCheckinOutcome),
    Admitted,
}

/// Match JavaScript `Number.isSafeInteger(value) && value >= 0`.
const fn is_safe_timestamp(value: f64) -> bool {
    value.is_finite()
        && value.fract() == 0.0
        && value >= 0.0
        && value <= JAVASCRIPT_MAX_SAFE_INTEGER
}

/// Apply the exact database-clock candidate time policy and inclusive boundaries.
pub fn classify_automatic_candidate_server_time_v1(
    captured_at_ms: f64,
    db_now_ms: f64,
    future_tolerance_ms: f64,
) -> NativeCandidateServerTimeDecision {
    // invalid clock inputs fail closed as a future timestamp
    if !is_safe_timestamp(captured_at_ms)
        || !is_safe_timestamp(db_now_ms)
        || !is_safe_timestamp(future_tolerance_ms)
    {
        return NativeCandidateServerTimeDecision::FutureTimestamp;
    }
    // equality remains admitted at the inclusive future tolerance boundary
    if captured_at_ms > db_now_ms && captured_at_ms - db_now_ms > future_tolerance_ms {
        return NativeCandidateServerTimeDecision::FutureTimestamp;
    }
    // equality expires at the inclusive twelve-hour retention boundary
    if db_now_ms >= captured_at_ms
        && db_now_ms - captured_at_ms >= AUTOMATIC_CHECKIN_CANDIDATE_RETENTION_MS as f64
    {
        return NativeCandidateServerTimeDecision::Expired;
    }
    NativeCandidateServerTimeDecision::Admitted
}

/// Evaluate automatic policy after time, expiry, revocation and detector precedence.
pub fn evaluate_native_candidate_service_admission<'a>(
    _scope: NativeCandidateWriteScope,
    captured_at_ms: f64,
    db_now: Time,
    future_tolerance_ms: f64,
    policy: NativeCandidateServicePolicy<'a>,
) -> NativeCandidateServiceAdmission<'a> {
    let time_decision = classify_automatic_candidate_server_time_v1(
        captured_at_ms,
        db_now.get() as f64,
        future_tolerance_ms,
    );
    // candidate time denial precedes every enrollment observation or proof lock
    if let Some(outcome) = time_decision.denial() {
        return NativeCandidateServiceAdmission::Denied(outcome);
    }
    // credential expiry is observed before revocation and other policy denials
    if policy.enrollment.token_expires_at <= db_now {
        return NativeCandidateServiceAdmission::ObserveExpiry(NativeCandidateExpiryCommand {
            enrollment_id: policy.enrollment.enrollment_id,
            expected_token_expires_at: policy.enrollment.token_expires_at,
            observed_at: db_now,
        });
    }
    // committed revocation precedes detector and feature policy
    if policy.enrollment.revoked_at.is_some() {
        return NativeCandidateServiceAdmission::Denied(AutomaticCheckinOutcome::EnrollmentRevoked);
    }
    // detector disablement remains more specific than general policy denial
    if !policy.enrollment.detector_enabled {
        return NativeCandidateServiceAdmission::Denied(AutomaticCheckinOutcome::DetectorDisabled);
    }
    // all remaining flag, profile and enrollment-health failures share policy_disabled
    if !automatic_policy_enabled(policy, db_now) {
        return NativeCandidateServiceAdmission::Denied(AutomaticCheckinOutcome::PolicyDisabled);
    }
    NativeCandidateServiceAdmission::Admitted
}

/// Match `evaluateLeaderboardAutomaticPolicy(...).automaticEnabled` exactly.
fn automatic_policy_enabled(policy: NativeCandidateServicePolicy<'_>, now: Time) -> bool {
    let parent_enabled = policy.parent.effective();
    let automatic_enabled = policy.automatic.effective();
    let enrollment_active = policy.enrollment.health_is_healthy
        && policy.enrollment.revoked_at.is_none()
        && policy.enrollment.token_expires_at > now
        && policy.enrollment.detector_enabled;
    let manual_enabled = parent_enabled && !policy.profile.is_some_and(|profile| profile.opted_out);
    manual_enabled
        && automatic_enabled
        && policy
            .profile
            .is_some_and(|profile| profile.automatic_checkins_enabled)
        && enrollment_active
}

#[cfg(test)]
#[path = "native_candidate_service_admission_tests.rs"]
mod tests;
