//! managed account operations for privacy-minimal automatic enrollment rows

extern crate alloc;

use alloc::{string::String, vec::Vec};

use super::{
    automatic_enrollment_cleanup::{
        EnrollmentCleanupCandidateOrder, EnrollmentCleanupDateMilliseconds,
    },
    native_enrollment_revocation::{
        LockedNativePolicyGeneration, NativeEnrollmentHealth, NativeEnrollmentRevocationChanges,
        NativePolicyGeneration,
    },
    native_subject_policy_transaction::{
        ManagedNativePolicyError, NativeManagedPolicyDatabase, run_managed_native_policy,
    },
};
use crate::contract::generated_native_checkin_policy::{
    AUTOMATIC_CHECKIN_CAPABILITY_VERSION, AUTOMATIC_CHECKIN_SCHEMA_VERSION,
};

/// lock all subject enrollments in the source model's canonical order
pub const AUTHENTICATED_ENROLLMENT_ACCOUNT_LOCK_SQL: &str = r#"SELECT "capabilityVersion", "currentTokenDigest", "detectorEnabled", "enrollmentId", "expiryObservedAt", "health", "healthUpdatedAt", "installationNonceHash", "platform", "predecessorAcknowledgedAt", "predecessorTokenDigest", "predecessorValidUntil", "revokedAt", "scopes", "subject", "tokenExpiresAt", "tokenIssuedAt", "tokenRotatedAt", "createdAt", "updatedAt" FROM "LeaderboardAutomaticEnrollments" AS "LeaderboardAutomaticEnrollment" WHERE "LeaderboardAutomaticEnrollment"."subject" = $1 ORDER BY "LeaderboardAutomaticEnrollment"."enrollmentId" ASC FOR UPDATE;"#;
/// lock the optional existing profile without creating an account
pub const AUTHENTICATED_ENROLLMENT_PROFILE_LOCK_SQL: &str = r#"SELECT "automaticCheckinsEnabled", "displayName", "notificationsEnabled", "optedOut", "supporterBadgePreferenceSet", "supporterBadgeVisible", "subject", "useFullName", "verboseNotificationsEnabled", "createdAt", "updatedAt" FROM "LeaderboardProfiles" AS "LeaderboardProfile" WHERE "LeaderboardProfile"."subject" = $1 FOR UPDATE;"#;
/// disable only the held subject profile preference
pub const AUTHENTICATED_ENROLLMENT_DISABLE_PROFILE_SQL: &str = r#"UPDATE "LeaderboardProfiles" SET "automaticCheckinsEnabled" = FALSE, "updatedAt" = $2 WHERE "subject" = $1 AND "automaticCheckinsEnabled" = TRUE RETURNING "subject";"#;

/// exact persisted detector health vocabulary exposed by device management
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AuthenticatedEnrollmentHealth {
    Degraded,
    Disabled,
    Healthy,
    Pending,
}

impl AuthenticatedEnrollmentHealth {
    /// return the exact shared-contract literal
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Degraded => "degraded",
            Self::Disabled => "disabled",
            Self::Healthy => "healthy",
            Self::Pending => "pending",
        }
    }
}

/// exact persisted native platform vocabulary exposed by device management
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AuthenticatedEnrollmentPlatform {
    Android,
    Ios,
}

impl AuthenticatedEnrollmentPlatform {
    /// return the exact shared-contract literal
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Android => "android",
            Self::Ios => "ios",
        }
    }
}

/// privacy-minimal fields retained after decoding one locked Sequelize row
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LockedAuthenticatedEnrollment {
    pub detector_enabled: bool,
    pub enrollment_id: String,
    pub expiry_observed_at: Option<EnrollmentCleanupDateMilliseconds>,
    pub health: AuthenticatedEnrollmentHealth,
    pub platform: AuthenticatedEnrollmentPlatform,
    pub revoked_at: Option<EnrollmentCleanupDateMilliseconds>,
    pub subject: String,
    pub token_expires_at: EnrollmentCleanupDateMilliseconds,
}

/// optional profile fact used only by account-wide disable
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AuthenticatedEnrollmentProfile {
    pub automatic_checkins_enabled: bool,
}

/// exact first-observation expiry changes inside the held transaction
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AuthenticatedEnrollmentExpiryChanges {
    pub detector_enabled: bool,
    pub expiry_observed_at: EnrollmentCleanupDateMilliseconds,
    pub health: NativeEnrollmentHealth,
    pub health_updated_at: EnrollmentCleanupDateMilliseconds,
}

/// phase names for the source policy-lock and mutation order
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AuthenticatedEnrollmentAccountPhase {
    LockParentFlag,
    LockAutomaticFlag,
    ReadParentAllowlist,
    ReadAutomaticAllowlist,
    LockProfile,
    LockEnrollments,
    ObserveExpiry,
    DisableProfile,
    RevokeEnrollment,
    AdvanceGeneration,
}

/// callback failures retained for retry classification without public detail
#[derive(Debug)]
pub enum AuthenticatedEnrollmentAccountCallbackError<E> {
    Driver {
        phase: AuthenticatedEnrollmentAccountPhase,
        source: E,
    },
    IncoherentEnrollmentOrder,
    InvalidPolicyGeneration,
    PolicyGenerationExhausted,
}

/// committed operation error including managed transaction terminal evidence
pub type AuthenticatedEnrollmentAccountError<E> =
    ManagedNativePolicyError<E, AuthenticatedEnrollmentAccountCallbackError<E>>;

/// source-compatible held policy and account mutation effects
pub trait AuthenticatedEnrollmentAccountDatabase: NativeManagedPolicyDatabase {
    /// ensure and lock the parent feature row first
    fn lock_parent_flag(&mut self) -> Result<(), Self::Error>;

    /// ensure and lock the automatic row while retaining its raw generation validity
    fn lock_automatic_flag(&mut self) -> Result<LockedNativePolicyGeneration, Self::Error>;

    /// read the parent allowlist entry under both feature locks
    fn read_parent_allowlist(&mut self, subject: &str) -> Result<bool, Self::Error>;

    /// read the automatic allowlist entry after the parent lookup
    fn read_automatic_allowlist(&mut self, subject: &str) -> Result<bool, Self::Error>;

    /// lock the optional existing profile without creating one
    fn lock_profile(
        &mut self,
        subject: &str,
    ) -> Result<Option<AuthenticatedEnrollmentProfile>, Self::Error>;

    /// lock every subject row in ascending enrollment identity order
    fn lock_enrollments(
        &mut self,
        subject: &str,
        order: EnrollmentCleanupCandidateOrder,
    ) -> Result<Vec<LockedAuthenticatedEnrollment>, Self::Error>;

    /// persist one first expiry observation on the already locked row
    fn observe_expiry(
        &mut self,
        enrollment_id: &str,
        changes: AuthenticatedEnrollmentExpiryChanges,
    ) -> Result<(), Self::Error>;

    /// disable the already locked profile preference
    fn disable_profile(&mut self, subject: &str) -> Result<(), Self::Error>;

    /// revoke one already locked active enrollment
    fn revoke_enrollment(
        &mut self,
        enrollment_id: &str,
        changes: NativeEnrollmentRevocationChanges,
    ) -> Result<(), Self::Error>;

    /// advance the already locked automatic feature generation
    fn advance_generation(&mut self, generation: NativePolicyGeneration)
    -> Result<(), Self::Error>;
}

/// one privacy-minimal managed-device projection in source property order
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AuthenticatedEnrollmentDevice {
    pub active: bool,
    pub capability_version: u32,
    pub detector_enabled: bool,
    pub enrollment_id: String,
    pub expires_at_ms: i64,
    pub health: AuthenticatedEnrollmentHealth,
    pub platform: AuthenticatedEnrollmentPlatform,
    pub revoked_at_ms: Option<i64>,
}

/// committed list projection after all expiry observations settle
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AuthenticatedEnrollmentDevices {
    pub enrollments: Vec<AuthenticatedEnrollmentDevice>,
    pub schema_version: u32,
    pub server_policy_generation: u64,
}

/// committed account-wide disable result
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AuthenticatedEnrollmentDisableResult {
    pub disabled: bool,
    pub schema_version: u32,
    pub server_policy_generation: u64,
}

/// one complete subject policy view retained by the managed callback
struct LockedAuthenticatedEnrollmentAccount {
    enrollments: Vec<LockedAuthenticatedEnrollment>,
    generation: LockedNativePolicyGeneration,
    profile: Option<AuthenticatedEnrollmentProfile>,
}

/// list subject-owned devices while observing newly expired rows in source order
pub fn list_authenticated_enrollments<D: AuthenticatedEnrollmentAccountDatabase>(
    database: &mut D,
    subject: &str,
    now: EnrollmentCleanupDateMilliseconds,
) -> Result<AuthenticatedEnrollmentDevices, AuthenticatedEnrollmentAccountError<D::Error>> {
    run_managed_native_policy(
        database,
        |database| list_attempt(database, subject, now),
        callback_driver_error,
    )
}

/// disable the profile preference and every active subject enrollment atomically
pub fn disable_authenticated_enrollments<D: AuthenticatedEnrollmentAccountDatabase>(
    database: &mut D,
    subject: &str,
    now: EnrollmentCleanupDateMilliseconds,
) -> Result<AuthenticatedEnrollmentDisableResult, AuthenticatedEnrollmentAccountError<D::Error>> {
    run_managed_native_policy(
        database,
        |database| disable_attempt(database, subject, now),
        callback_driver_error,
    )
}

/// execute one list callback inside the managed policy transaction
fn list_attempt<D: AuthenticatedEnrollmentAccountDatabase>(
    database: &mut D,
    subject: &str,
    now: EnrollmentCleanupDateMilliseconds,
) -> Result<AuthenticatedEnrollmentDevices, AuthenticatedEnrollmentAccountCallbackError<D::Error>> {
    let LockedAuthenticatedEnrollmentAccount {
        mut enrollments,
        mut generation,
        ..
    } = lock_account_policy(database, subject)?;
    // observe each newly expired unrevoked identity in locked enrollment order
    for enrollment in &mut enrollments {
        // source skips expiry observation for already revoked or still active rows
        if enrollment.revoked_at.is_some() || enrollment.token_expires_at > now {
            continue;
        }
        // repeat observations leave row fields and generation unchanged
        if enrollment.expiry_observed_at.is_some() {
            continue;
        }
        let changes = AuthenticatedEnrollmentExpiryChanges {
            detector_enabled: false,
            expiry_observed_at: now,
            health: NativeEnrollmentHealth::Disabled,
            health_updated_at: now,
        };
        database
            .observe_expiry(&enrollment.enrollment_id, changes)
            .map_err(|source| driver(AuthenticatedEnrollmentAccountPhase::ObserveExpiry, source))?;
        let next = next_generation(generation)?;
        database.advance_generation(next).map_err(|source| {
            driver(
                AuthenticatedEnrollmentAccountPhase::AdvanceGeneration,
                source,
            )
        })?;
        generation = LockedNativePolicyGeneration::Safe(next);
        enrollment.detector_enabled = false;
        enrollment.expiry_observed_at = Some(now);
        enrollment.health = AuthenticatedEnrollmentHealth::Disabled;
    }
    let server_policy_generation = safe_generation(generation)?.get();
    Ok(AuthenticatedEnrollmentDevices {
        enrollments: enrollments
            .into_iter()
            .map(|enrollment| device(enrollment, now))
            .collect(),
        schema_version: AUTOMATIC_CHECKIN_SCHEMA_VERSION,
        server_policy_generation,
    })
}

/// execute one account-wide disable callback inside the managed transaction
fn disable_attempt<D: AuthenticatedEnrollmentAccountDatabase>(
    database: &mut D,
    subject: &str,
    now: EnrollmentCleanupDateMilliseconds,
) -> Result<
    AuthenticatedEnrollmentDisableResult,
    AuthenticatedEnrollmentAccountCallbackError<D::Error>,
> {
    let LockedAuthenticatedEnrollmentAccount {
        enrollments,
        mut generation,
        profile,
    } = lock_account_policy(database, subject)?;
    let mut changed = false;
    // disable only an existing enabled preference
    if profile.is_some_and(|profile| profile.automatic_checkins_enabled) {
        database.disable_profile(subject).map_err(|source| {
            driver(AuthenticatedEnrollmentAccountPhase::DisableProfile, source)
        })?;
        changed = true;
    }
    // revoke each still-active enrollment in the locked order
    for enrollment in enrollments {
        // preserve already revoked rows without a write
        if enrollment.revoked_at.is_some() {
            continue;
        }
        database
            .revoke_enrollment(
                &enrollment.enrollment_id,
                NativeEnrollmentRevocationChanges {
                    detector_enabled: false,
                    health: NativeEnrollmentHealth::Disabled,
                    health_updated_at: now,
                    revoked_at: now,
                },
            )
            .map_err(|source| {
                driver(
                    AuthenticatedEnrollmentAccountPhase::RevokeEnrollment,
                    source,
                )
            })?;
        changed = true;
    }
    // one aggregate generation advance follows all changed account state
    if changed {
        let next = next_generation(generation)?;
        database.advance_generation(next).map_err(|source| {
            driver(
                AuthenticatedEnrollmentAccountPhase::AdvanceGeneration,
                source,
            )
        })?;
        generation = LockedNativePolicyGeneration::Safe(next);
    }
    Ok(AuthenticatedEnrollmentDisableResult {
        disabled: true,
        schema_version: AUTOMATIC_CHECKIN_SCHEMA_VERSION,
        server_policy_generation: safe_generation(generation)?.get(),
    })
}

/// acquire the exact feature, allowlist, profile, and enrollment lock order
fn lock_account_policy<D: AuthenticatedEnrollmentAccountDatabase>(
    database: &mut D,
    subject: &str,
) -> Result<
    LockedAuthenticatedEnrollmentAccount,
    AuthenticatedEnrollmentAccountCallbackError<D::Error>,
> {
    database
        .lock_parent_flag()
        .map_err(|source| driver(AuthenticatedEnrollmentAccountPhase::LockParentFlag, source))?;
    let generation = database.lock_automatic_flag().map_err(|source| {
        driver(
            AuthenticatedEnrollmentAccountPhase::LockAutomaticFlag,
            source,
        )
    })?;
    // a falsy source subject skips every subject-scoped lock
    if subject.is_empty() {
        return Ok(LockedAuthenticatedEnrollmentAccount {
            enrollments: Vec::new(),
            generation,
            profile: None,
        });
    }
    database.read_parent_allowlist(subject).map_err(|source| {
        driver(
            AuthenticatedEnrollmentAccountPhase::ReadParentAllowlist,
            source,
        )
    })?;
    database
        .read_automatic_allowlist(subject)
        .map_err(|source| {
            driver(
                AuthenticatedEnrollmentAccountPhase::ReadAutomaticAllowlist,
                source,
            )
        })?;
    let profile = database
        .lock_profile(subject)
        .map_err(|source| driver(AuthenticatedEnrollmentAccountPhase::LockProfile, source))?;
    let enrollments = database
        .lock_enrollments(
            subject,
            EnrollmentCleanupCandidateOrder::EnrollmentIdAscending,
        )
        .map_err(|source| driver(AuthenticatedEnrollmentAccountPhase::LockEnrollments, source))?;
    // fail closed if a driver violates subject ownership or canonical identity order
    if enrollments.iter().any(|row| row.subject != subject)
        || enrollments
            .windows(2)
            .any(|rows| rows[0].enrollment_id >= rows[1].enrollment_id)
    {
        return Err(AuthenticatedEnrollmentAccountCallbackError::IncoherentEnrollmentOrder);
    }
    Ok(LockedAuthenticatedEnrollmentAccount {
        enrollments,
        generation,
        profile,
    })
}

/// project one locked row through the source privacy-minimal serializer
fn device(
    enrollment: LockedAuthenticatedEnrollment,
    now: EnrollmentCleanupDateMilliseconds,
) -> AuthenticatedEnrollmentDevice {
    AuthenticatedEnrollmentDevice {
        active: enrollment.revoked_at.is_none() && enrollment.token_expires_at > now,
        capability_version: AUTOMATIC_CHECKIN_CAPABILITY_VERSION,
        detector_enabled: enrollment.detector_enabled,
        enrollment_id: enrollment.enrollment_id,
        expires_at_ms: enrollment.token_expires_at.get(),
        health: enrollment.health,
        platform: enrollment.platform,
        revoked_at_ms: enrollment
            .revoked_at
            .map(EnrollmentCleanupDateMilliseconds::get),
    }
}

/// convert one callback driver failure without exposing it publicly
const fn driver<E>(
    phase: AuthenticatedEnrollmentAccountPhase,
    source: E,
) -> AuthenticatedEnrollmentAccountCallbackError<E> {
    AuthenticatedEnrollmentAccountCallbackError::Driver { phase, source }
}

/// extract only actual driver errors for managed retry classification
fn callback_driver_error<E>(error: &AuthenticatedEnrollmentAccountCallbackError<E>) -> Option<&E> {
    match error {
        AuthenticatedEnrollmentAccountCallbackError::Driver { source, .. } => Some(source),
        AuthenticatedEnrollmentAccountCallbackError::IncoherentEnrollmentOrder
        | AuthenticatedEnrollmentAccountCallbackError::InvalidPolicyGeneration
        | AuthenticatedEnrollmentAccountCallbackError::PolicyGenerationExhausted => None,
    }
}

/// normalize the held bigint-backed generation at its source observation point
fn safe_generation<E>(
    generation: LockedNativePolicyGeneration,
) -> Result<NativePolicyGeneration, AuthenticatedEnrollmentAccountCallbackError<E>> {
    match generation {
        LockedNativePolicyGeneration::Safe(generation) => Ok(generation),
        LockedNativePolicyGeneration::Invalid => {
            Err(AuthenticatedEnrollmentAccountCallbackError::InvalidPolicyGeneration)
        }
    }
}

/// calculate one safe monotonic policy generation
fn next_generation<E>(
    generation: LockedNativePolicyGeneration,
) -> Result<NativePolicyGeneration, AuthenticatedEnrollmentAccountCallbackError<E>> {
    let next = safe_generation(generation)?
        .get()
        .checked_add(1)
        .and_then(NativePolicyGeneration::new)
        .ok_or(AuthenticatedEnrollmentAccountCallbackError::PolicyGenerationExhausted)?;
    Ok(next)
}
