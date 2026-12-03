//! Direct Rust checks for generated supporter wire types.

#![forbid(unsafe_code)]

#[path = "generated_supporter.rs"]
pub mod supporter;

use supporter::{
    SUPPORTER_ENTITLEMENT_IDENTIFIER, SUPPORTER_OFFERING_IDENTIFIER, SupporterCheckoutAvailability,
    SupporterLifecycleState, SupporterPlanInterval, SupporterPurchaseResult,
    SupporterPurchaseResultOutcome, SupporterSource, SupporterStatus, SupporterStore,
};

/// Keep inherited summary properties next to checkout and reconciliation fields.
#[test]
fn status_retains_summary_and_source_shape() {
    let status = SupporterStatus {
        active: true,
        active_until: None,
        ads_enabled: false,
        lifecycle_state: SupporterLifecycleState::CancelledActive,
        resolved: true,
        revision: "v1:9223372036854775807:1".into(),
        app_user_id: "inert-fixture".into(),
        checkout_availability: SupporterCheckoutAvailability {
            android: true,
            ios: true,
            web: false,
        },
        degraded_code: None,
        last_reconciled_at: None,
        last_verified_at: None,
        supporter_badge_visible: false,
        sources: vec![SupporterSource {
            active_until: None,
            lifecycle_state: SupporterLifecycleState::CancelledActive,
            plan_interval: SupporterPlanInterval::Month,
            product_identifier: "example".into(),
            store: SupporterStore::RcBilling,
            will_renew: false,
        }],
    };
    let purchase = SupporterPurchaseResult {
        outcome: SupporterPurchaseResultOutcome::VerificationPending,
        status,
    };
    assert_eq!(purchase.outcome.as_str(), "verification_pending");
    assert_eq!(purchase.status.revision, "v1:9223372036854775807:1");
    assert!(purchase.status.active_until.is_none());
    assert_eq!(purchase.status.sources[0].store.as_str(), "rc_billing");
}

/// Preserve literal identifier spelling and reject noncanonical wire states.
#[test]
fn identifiers_and_wire_literals_preserve_exact_spelling() {
    assert_eq!(SUPPORTER_ENTITLEMENT_IDENTIFIER, "ferry_fyi_supporter");
    assert_eq!(SUPPORTER_OFFERING_IDENTIFIER, "default");
    assert_eq!(
        SupporterLifecycleState::parse("cancelled-active"),
        Some(SupporterLifecycleState::CancelledActive)
    );
    assert_eq!(SupporterLifecycleState::parse("cancelled_active"), None);
    assert_eq!(SupporterStore::parse("RC_BILLING"), None);
}
