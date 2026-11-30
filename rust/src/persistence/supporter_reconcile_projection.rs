//! Runtime-relevant subscription comparison and entitlement projection from the source owner.

use crate::contract::generated_supporter::{
    SUPPORTER_ENTITLEMENT_IDENTIFIER, SupporterAccessState, SupporterLifecycleState,
    SupporterPlanInterval, SupporterStore,
};
use std::cmp::Ordering;

const MAX_JS_DATE_MILLIS: i64 = 8_640_000_000_000_000;

/// All provider subscription values in the source's coherent parsed snapshot.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReconcileSubscription {
    pub active_until_ms: Option<i64>,
    pub billing_issue_at_ms: Option<i64>,
    pub entitlement_identifiers: Vec<String>,
    pub gives_access: bool,
    pub id: String,
    pub lifecycle_state: SupporterLifecycleState,
    pub plan_interval: SupporterPlanInterval,
    pub product_identifier: String,
    pub provider_updated_at_ms: Option<i64>,
    pub refunded_at_ms: Option<i64>,
    pub revoked_at_ms: Option<i64>,
    pub starts_at_ms: Option<i64>,
    pub store: SupporterStore,
    pub will_renew: bool,
}

/// Only the fields persisted in the source getProjectionComparison object.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ComparableSubscription {
    pub billing_issue_at_ms: Option<i64>,
    pub current_period_ends_at_ms: Option<i64>,
    pub lifecycle_state: SupporterLifecycleState,
    pub plan_interval: SupporterPlanInterval,
    pub product_identifier: String,
    pub provider_subscription_id: String,
    pub refunded_at_ms: Option<i64>,
    pub revoked_at_ms: Option<i64>,
    pub starts_at_ms: Option<i64>,
    pub store: SupporterStore,
    pub will_renew: bool,
}

/// Preserve the complete stored subscription values while excluding provider update time from comparison.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReconcileStoredSubscription {
    pub comparable: ComparableSubscription,
    pub provider_updated_at_ms: Option<i64>,
}

impl ReconcileSubscription {
    /// Map the actual provider snapshot into persisted source fields before comparison.
    pub fn stored(&self) -> ReconcileStoredSubscription {
        ReconcileStoredSubscription {
            comparable: ComparableSubscription {
                billing_issue_at_ms: self.billing_issue_at_ms,
                current_period_ends_at_ms: self.active_until_ms,
                lifecycle_state: self.lifecycle_state,
                plan_interval: self.plan_interval,
                product_identifier: self.product_identifier.clone(),
                provider_subscription_id: self.id.clone(),
                refunded_at_ms: self.refunded_at_ms,
                revoked_at_ms: self.revoked_at_ms,
                starts_at_ms: self.starts_at_ms,
                store: self.store,
                will_renew: self.will_renew,
            },
            provider_updated_at_ms: self.provider_updated_at_ms,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReconcileEntitlementProjection {
    pub access_state: SupporterAccessState,
    pub active_until_ms: Option<i64>,
    pub lifecycle_state: SupporterLifecycleState,
    pub primary_store: Option<SupporterStore>,
    pub source_count: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReconcileProjectionError {
    InvalidDate,
}

/// Date.toISOString only succeeds within ECMAScript TimeClip bounds.
fn valid_dates(row: &ComparableSubscription) -> bool {
    [
        row.billing_issue_at_ms,
        row.current_period_ends_at_ms,
        row.refunded_at_ms,
        row.revoked_at_ms,
        row.starts_at_ms,
    ]
    .into_iter()
    .flatten()
    .all(|value| (-MAX_JS_DATE_MILLIS..=MAX_JS_DATE_MILLIS).contains(&value))
}

/// Compare only the actual source projection fields using stable runtime locale ordering.
pub fn projection_changed(
    existing: &[ReconcileStoredSubscription],
    next: &[ReconcileStoredSubscription],
    mut locale_compare: impl FnMut(&str, &str) -> Ordering,
) -> Result<bool, ReconcileProjectionError> {
    // source computes both JSON strings even if lengths differ; invalid dates cannot be ignored
    if existing.iter().any(|row| !valid_dates(&row.comparable)) {
        return Err(ReconcileProjectionError::InvalidDate);
    }
    let mut old = existing
        .iter()
        .map(|row| &row.comparable)
        .collect::<Vec<_>>();
    // the source stable sort retains order among locale-equivalent provider IDs
    old.sort_by(|left, right| {
        locale_compare(
            &left.provider_subscription_id,
            &right.provider_subscription_id,
        )
    });
    // source maps and sorts the next array only after the existing projection is complete
    if next.iter().any(|row| !valid_dates(&row.comparable)) {
        return Err(ReconcileProjectionError::InvalidDate);
    }
    let mut new = next.iter().map(|row| &row.comparable).collect::<Vec<_>>();
    new.sort_by(|left, right| {
        locale_compare(
            &left.provider_subscription_id,
            &right.provider_subscription_id,
        )
    });
    Ok(old != new)
}

/// Preserve the source's strongest lifecycle state, not provider row order.
fn lifecycle<'a>(
    subscriptions: impl IntoIterator<Item = &'a ReconcileSubscription>,
) -> SupporterLifecycleState {
    use SupporterLifecycleState::*;
    let priorities = [
        Grace,
        BillingIssue,
        Active,
        CancelledActive,
        Revoked,
        Refunded,
        Expired,
        UnknownInactive,
    ];
    let mut best = priorities.len();
    // select the strongest present literal; none is the source default
    for row in subscriptions {
        // only source priority values participate
        if let Some(index) = priorities
            .iter()
            .position(|state| *state == row.lifecycle_state)
        {
            best = best.min(index);
        }
    }
    priorities.get(best).copied().unwrap_or(None)
}

/// Compute the actual entitlement after replacement at the independently sampled source Date.
pub fn entitlement_projection(
    subscriptions: &[ReconcileSubscription],
    now_ms: i64,
) -> Result<ReconcileEntitlementProjection, ReconcileProjectionError> {
    // only a valid runtime Date can produce the source persistence projection
    if !(-MAX_JS_DATE_MILLIS..=MAX_JS_DATE_MILLIS).contains(&now_ms) {
        return Err(ReconcileProjectionError::InvalidDate);
    }
    let active = subscriptions
        .iter()
        .filter(|row| {
            row.entitlement_identifiers
                .iter()
                .any(|id| id == SUPPORTER_ENTITLEMENT_IDENTIFIER)
                && row.gives_access
                && row.active_until_ms.is_none_or(|until| until > now_ms)
        })
        .collect::<Vec<_>>();
    let active_until_ms = active.iter().filter_map(|row| row.active_until_ms).max();
    // retain finite expiry only when a matching source has one
    if active_until_ms
        .is_some_and(|value| !(-MAX_JS_DATE_MILLIS..=MAX_JS_DATE_MILLIS).contains(&value))
    {
        return Err(ReconcileProjectionError::InvalidDate);
    }
    Ok(ReconcileEntitlementProjection {
        access_state: if active.is_empty() {
            SupporterAccessState::Inactive
        } else {
            SupporterAccessState::Active
        },
        active_until_ms,
        lifecycle_state: if active.is_empty() {
            lifecycle(subscriptions)
        } else {
            lifecycle(active.iter().copied())
        },
        primary_store: active.first().map(|row| row.store),
        source_count: active.len(),
    })
}

#[cfg(test)]
#[path = "supporter_reconcile_projection_tests.rs"]
mod tests;
