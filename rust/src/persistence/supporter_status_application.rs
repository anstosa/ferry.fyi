//! Source-owned private supporter status read after the held customer transaction.

use crate::contract::generated_supporter::{SupporterCheckoutAvailability, SupporterStatus};
use crate::persistence::supporter_runtime_read::{
    RuntimeCustomer, SupporterRuntimeRead, SupporterRuntimeReadError, load_runtime_projection,
    switch_enabled,
};
use crate::ssr::snapshot_scalars::ecmascript_iso;
use std::future::Future;

/// Read the latest entitlement across all provider scopes, exactly as the status source does.
pub const LAST_ENTITLEMENT_SQL: &str = r#"SELECT "accessState", "activeUntil", "customerId", "entitlementIdentifier", "environment", "lastProviderEventAt", "lastReconciledAt", "lastVerifiedAt", "lifecycleState", "primaryStore", "providerProjectKey", "reconcileGeneration", "sourceCount", "createdAt", "updatedAt" FROM "SupporterEntitlements" AS "SupporterEntitlement" WHERE "SupporterEntitlement"."customerId" = $1 ORDER BY "SupporterEntitlement"."lastVerifiedAt" DESC;"#;
/// Read the exact account's current badge preferences without allocating a profile.
pub const STATUS_PROFILE_SQL: &str = r#"SELECT "automaticCheckinsEnabled", "displayName", "notificationsEnabled", "optedOut", "supporterBadgePreferenceSet", "supporterBadgeVisible", "subject", "useFullName", "verboseNotificationsEnabled", "createdAt", "updatedAt" FROM "LeaderboardProfiles" AS "LeaderboardProfile" WHERE "LeaderboardProfile"."subject" = $1;"#;

#[derive(Debug, PartialEq)]
pub enum CustomerAdmissionError<E> {
    Unauthorized,
    Failed(E),
}

pub struct LatestEntitlement {
    pub reconciled_at_millis: i64,
    pub verified_at_millis: i64,
}

pub struct BadgeProfile {
    pub preference_set: bool,
    pub visible: bool,
}

/// Retain raw checkout switches and the complete source order around the held customer transaction.
pub trait SupporterStatusRead: SupporterRuntimeRead {
    /// Allocate or read the immutable customer only after the subject-lock and revocation transaction commits.
    fn admitted_customer<'a>(
        &'a mut self,
        subject: &'a str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<RuntimeCustomer, CustomerAdmissionError<Self::Error>>> + Send + 'a;

    /// Read latest provider verification even when runtime authority excludes all scopes.
    fn last_entitlement<'a>(
        &'a mut self,
        sql: &'static str,
        customer_id: &'a str,
    ) -> impl Future<Output = Result<Option<LatestEntitlement>, Self::Error>> + Send + 'a;

    /// Read only the authenticated subject's profile.
    fn badge_profile<'a>(
        &'a mut self,
        sql: &'static str,
        subject: &'a str,
    ) -> impl Future<Output = Result<Option<BadgeProfile>, Self::Error>> + Send + 'a;

    /// Sample one source environment variable; no implicit checkout fallback.
    fn checkout_switch(&mut self, name: &'static str) -> Option<String>;
}

#[derive(Debug, PartialEq)]
pub enum SupporterStatusReadError<E> {
    Admission(CustomerAdmissionError<E>),
    Projection(SupporterRuntimeReadError<E>),
    LastEntitlement(E),
    Profile(E),
    InvalidDate,
}

/// Convert an optional timestamp with the same Date time-clip boundary.
fn date<E>(value: Option<i64>) -> Result<Option<String>, SupporterStatusReadError<E>> {
    value
        .map(|value| ecmascript_iso(value).ok_or(SupporterStatusReadError::InvalidDate))
        .transpose()
}

/// Match the repository's environment switch semantics.
fn checked<T: SupporterStatusRead>(transport: &mut T, name: &'static str) -> bool {
    transport
        .checkout_switch(name)
        .is_some_and(|value| switch_enabled(&value))
}

/// Read the private purchase surface with the source transaction and SQL sequencing.
pub async fn supporter_status<T: SupporterStatusRead>(
    transport: &mut T,
    subject: &str,
    issued_at_seconds: f64,
) -> Result<SupporterStatus, SupporterStatusReadError<T::Error>> {
    let customer = transport
        .admitted_customer(subject, issued_at_seconds)
        .await
        .map_err(SupporterStatusReadError::Admission)?;
    let (generation, projection) = load_runtime_projection(transport, subject, &customer)
        .await
        .map_err(SupporterStatusReadError::Projection)?;
    let last = transport
        .last_entitlement(LAST_ENTITLEMENT_SQL, &customer.id)
        .await
        .map_err(SupporterStatusReadError::LastEntitlement)?;
    let profile = transport
        .badge_profile(STATUS_PROFILE_SQL, subject)
        .await
        .map_err(SupporterStatusReadError::Profile)?;
    let visible = profile
        .filter(|profile| profile.preference_set)
        .map_or(projection.active, |profile| profile.visible);
    let active_until = date(projection.active_until_millis)?;
    let checkout_availability = SupporterCheckoutAvailability {
        android: checked(transport, "SUPPORTER_ANDROID_CHECKOUT_ENABLED"),
        ios: checked(transport, "SUPPORTER_IOS_CHECKOUT_ENABLED"),
        web: checked(transport, "SUPPORTER_WEB_CHECKOUT_ENABLED"),
    };
    Ok(SupporterStatus {
        active: projection.active,
        active_until,
        ads_enabled: customer.ads_enabled,
        app_user_id: customer.id,
        checkout_availability,
        degraded_code: None,
        last_reconciled_at: date(last.as_ref().map(|row| row.reconciled_at_millis))?,
        last_verified_at: date(last.as_ref().map(|row| row.verified_at_millis))?,
        lifecycle_state: projection.lifecycle_state,
        resolved: true,
        revision: format!("v1:{}:{generation}", customer.generation),
        sources: projection.sources,
        supporter_badge_visible: visible,
    })
}

#[cfg(test)]
#[path = "supporter_status_application_tests.rs"]
mod tests;
