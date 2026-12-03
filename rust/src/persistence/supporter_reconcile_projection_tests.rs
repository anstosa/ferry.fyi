use super::*;
use SupporterLifecycleState::{Active, BillingIssue, CancelledActive, Expired, Grace, Revoked};
use SupporterStore::*;

/// Construct one parsed canonical subscription fixture.
fn subscription(
    id: &str,
    state: SupporterLifecycleState,
    store: SupporterStore,
    until: Option<i64>,
) -> ReconcileSubscription {
    ReconcileSubscription {
        active_until_ms: until,
        billing_issue_at_ms: None,
        entitlement_identifiers: vec![SUPPORTER_ENTITLEMENT_IDENTIFIER.into()],
        gives_access: true,
        id: id.into(),
        lifecycle_state: state,
        plan_interval: SupporterPlanInterval::Month,
        product_identifier: "product".into(),
        provider_updated_at_ms: Some(42),
        refunded_at_ms: None,
        revoked_at_ms: None,
        starts_at_ms: Some(0),
        store,
        will_renew: true,
    }
}

/// Reproduce the tested locale authority for the closed fixture strings.
fn compare(left: &str, right: &str) -> Ordering {
    let rank = |value: &str| match value {
        "a" => 0,
        "Z" => 1,
        "é" | "e\u{0301}" => 2,
        _ => 3,
    };
    rank(left).cmp(&rank(right))
}

#[test]
fn source_projection_ignores_provider_timestamps_but_keeps_comparable_fields() {
    let first = subscription("Z", Active, AppStore, Some(100));
    let second = subscription("a", Grace, PlayStore, None);
    let old = [first.stored(), second.stored()];
    let mut changed = first.clone();
    changed.provider_updated_at_ms = Some(43);
    changed.gives_access = false;
    changed.entitlement_identifiers.clear();
    let next = [second.stored(), changed.stored()];
    assert!(!projection_changed(&old, &next, compare).unwrap());
    changed.product_identifier = "another".into();
    assert!(projection_changed(&old, &[second.stored(), changed.stored()], compare).unwrap());
}

#[test]
fn equivalent_locale_ids_are_stably_ordered_not_deduplicated() {
    let first = subscription("é", Active, AppStore, None).stored();
    let second = subscription("e\u{0301}", Active, AppStore, None).stored();
    assert!(
        projection_changed(&[first.clone(), second.clone()], &[second, first], compare).unwrap()
    );
}

#[test]
fn date_failure_occurs_before_replacement_even_if_comparison_size_differs() {
    let mut invalid = subscription("a", Active, AppStore, Some(MAX_JS_DATE_MILLIS + 1));
    assert_eq!(
        projection_changed(&[], &[invalid.stored()], compare),
        Err(ReconcileProjectionError::InvalidDate)
    );
    invalid.active_until_ms = Some(0);
    assert_eq!(
        entitlement_projection(&[invalid], MAX_JS_DATE_MILLIS + 1),
        Err(ReconcileProjectionError::InvalidDate)
    );
}

#[test]
fn active_filter_strict_expiry_source_order_and_strongest_lifecycle() {
    let mut missing = subscription("missing", Grace, AppStore, Some(900));
    missing.entitlement_identifiers.clear();
    let mut denied = subscription("denied", Grace, AppStore, None);
    denied.gives_access = false;
    let expiry = subscription("expiry", Grace, AppStore, Some(100));
    let first = subscription("first", CancelledActive, PlayStore, None);
    let second = subscription("second", BillingIssue, AppStore, Some(300));
    let third = subscription("third", Active, RcBilling, Some(200));
    let result =
        entitlement_projection(&[missing, denied, expiry, first, second, third], 100).unwrap();
    assert_eq!(
        result,
        ReconcileEntitlementProjection {
            access_state: SupporterAccessState::Active,
            active_until_ms: Some(300),
            lifecycle_state: BillingIssue,
            primary_store: Some(PlayStore),
            source_count: 3,
        }
    );
}

#[test]
fn inactive_lifecycle_uses_all_sources_none_and_nonexpiring_behaviors() {
    let result = entitlement_projection(
        &[
            subscription("x", Expired, Unknown, Some(0)),
            subscription("y", Revoked, PlayStore, Some(0)),
        ],
        0,
    )
    .unwrap();
    assert_eq!(
        result,
        ReconcileEntitlementProjection {
            access_state: SupporterAccessState::Inactive,
            active_until_ms: None,
            lifecycle_state: Revoked,
            primary_store: None,
            source_count: 0
        }
    );
    let empty = entitlement_projection(&[], 0).unwrap();
    assert_eq!(empty.lifecycle_state, SupporterLifecycleState::None);
    let indefinite =
        entitlement_projection(&[subscription("a", Active, AppStore, None)], 0).unwrap();
    assert_eq!(indefinite.active_until_ms, None);
    assert_eq!(indefinite.source_count, 1);
    assert_eq!(indefinite.access_state, SupporterAccessState::Active);
}
