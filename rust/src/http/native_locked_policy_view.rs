//! Project status and bootstrap policy from the same locked enrollment facts.

use super::native_policy_status::{NativeCredentialExpiryBucket, ValidatedNativePolicyStatus};
use crate::{
    native_checkin_policy::{AUTOMATIC_CHECKIN_SCHEMA_VERSION, AutomaticCheckinNativeScope},
    persistence::{
        automatic_enrollment_cleanup::EnrollmentCleanupDateMilliseconds as Time,
        native_enrollment_revocation::{LockedNativePolicyGeneration, NativePolicyGeneration},
    },
};

const ONE_DAY_MS: i64 = 86_400_000;
const ONE_WEEK_MS: i64 = 7 * ONE_DAY_MS;

/// Preserve the kill-switch precedence over global and subject admission.
#[derive(Clone, Copy)]
pub struct LockedNativeFlag {
    pub enabled: bool,
    pub kill_switch: bool,
    pub allowlisted: bool,
}

impl LockedNativeFlag {
    /// Resolve one flag without substituting another subject's allowlist.
    const fn effective(self) -> bool {
        !self.kill_switch && (self.enabled || self.allowlisted)
    }
}

/// Project only profile flags used by status and bootstrap config.
#[derive(Clone, Copy)]
pub struct LockedNativePolicyProfile {
    pub opted_out: bool,
    pub automatic_checkins_enabled: bool,
}

/// The matched row remains locked for this policy view.
#[derive(Clone, Copy)]
pub struct LockedNativePolicyEnrollment<'a> {
    pub health_is_healthy: bool,
    pub detector_enabled: bool,
    pub revoked_at: Option<Time>,
    pub token_expires_at: Time,
    pub scopes: &'a [AutomaticCheckinNativeScope],
}

impl LockedNativePolicyEnrollment<'_> {
    /// Read credential activity independently of detector health or preferences.
    fn credential_active(self, now: Time) -> bool {
        self.revoked_at.is_none() && self.token_expires_at > now
    }

    /// Recommend rotation only for live non-revoked credentials in the inclusive window.
    fn rotate_recommended(self, now: Time) -> bool {
        self.credential_active(now) && self.token_expires_at.get() - now.get() <= ONE_WEEK_MS
    }

    /// Classify expiry without exposing the underlying time.
    fn expiry_bucket(self, now: Time) -> NativeCredentialExpiryBucket {
        let remaining = self.token_expires_at.get() - now.get();
        // equality belongs to the later bucket at both positive boundaries
        match remaining {
            ..=0 => NativeCredentialExpiryBucket::Expired,
            1..ONE_DAY_MS => NativeCredentialExpiryBucket::LessThan1Day,
            ONE_DAY_MS..ONE_WEEK_MS => NativeCredentialExpiryBucket::LessThan7Days,
            _ => NativeCredentialExpiryBucket::SevenDaysOrMore,
        }
    }
}

/// Reuse one lock-scoped policy snapshot for both native operations.
#[derive(Clone, Copy)]
pub struct LockedNativePolicyView<'a> {
    pub parent: LockedNativeFlag,
    pub automatic: LockedNativeFlag,
    pub profile: Option<LockedNativePolicyProfile>,
    pub enrollment: LockedNativePolicyEnrollment<'a>,
    pub generation: LockedNativePolicyGeneration,
}

/// Reject malformed generation before the locked service can publish a policy.
#[derive(Debug, Eq, PartialEq)]
pub struct InvalidLockedNativePolicyGeneration;

/// Deliberately omit endpoints and regions from the enrollment bootstrap decision.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NativeEnrollmentBootstrapPolicy {
    pub terminal_enabled: bool,
    pub server_policy_generation: NativePolicyGeneration,
}

impl NativeEnrollmentBootstrapPolicy {
    /// This bootstrap policy never advertises the vessel path.
    pub const fn vessel_enabled(self) -> bool {
        false
    }
}

impl LockedNativePolicyView<'_> {
    /// Check that the current generation belongs to JavaScript's safe range.
    fn safe_generation(
        self,
    ) -> Result<NativePolicyGeneration, InvalidLockedNativePolicyGeneration> {
        match self.generation {
            LockedNativePolicyGeneration::Safe(generation) => Ok(generation),
            LockedNativePolicyGeneration::Invalid => Err(InvalidLockedNativePolicyGeneration),
        }
    }

    /// Evaluate policy flags and profile opt-out without requiring detector readiness.
    fn feature_admits(self) -> bool {
        self.parent.effective()
            && self.automatic.effective()
            && !self.profile.is_some_and(|profile| profile.opted_out)
    }

    /// Serialize status after any required expiry observation in the enclosing transaction.
    pub fn status(
        self,
        now: Time,
    ) -> Result<ValidatedNativePolicyStatus, InvalidLockedNativePolicyGeneration> {
        let generation = self.safe_generation()?;
        let automatic_enabled = self.feature_admits()
            && self
                .profile
                .is_some_and(|profile| profile.automatic_checkins_enabled)
            && self.enrollment.credential_active(now)
            && self.enrollment.health_is_healthy
            && self.enrollment.detector_enabled;
        Ok(ValidatedNativePolicyStatus {
            automatic_enabled,
            credential_expiry_bucket: self.enrollment.expiry_bucket(now),
            rotate_recommended: self.enrollment.rotate_recommended(now),
            schema_version: AUTOMATIC_CHECKIN_SCHEMA_VERSION,
            server_policy_generation: generation.get() as f64,
        })
    }

    /// Admit terminal bootstrap independent of current detector health or preference.
    pub fn bootstrap(
        self,
        now: Time,
    ) -> Result<NativeEnrollmentBootstrapPolicy, InvalidLockedNativePolicyGeneration> {
        let server_policy_generation = self.safe_generation()?;
        let terminal_enabled = self.feature_admits()
            && self.enrollment.credential_active(now)
            && self
                .enrollment
                .scopes
                .contains(&AutomaticCheckinNativeScope::ConfigRead);
        Ok(NativeEnrollmentBootstrapPolicy {
            terminal_enabled,
            server_policy_generation,
        })
    }
}

#[cfg(test)]
#[path = "native_locked_policy_view_tests.rs"]
mod tests;
