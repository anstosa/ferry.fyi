//! cross-owner type and data identity tests for the actual source graphs

use super::contract::{
    CameraDetectionAreasConfig, PUBLIC_API_OPERATIONS,
    generated_backend_operations::BACKEND_PUBLIC_API_EFFECT_REFERENCES,
    generated_camera_detection_config::{
        CAMERA_DETECTION_AREAS_CONFIG, camera_detection_areas_config,
    },
};

// the rule owner uses the canonical type directly, not a second nominal enum
#[test]
fn alert_rules_use_shared_generated_contract() {
    use crate::{
        contract::generated_alert_subscriptions::AlertSubscriptionChannel,
        jobs::alert_subscription_rules,
    };
    let channel: AlertSubscriptionChannel =
        alert_subscription_rules::AlertSubscriptionChannel::Delays;
    assert_eq!(channel, AlertSubscriptionChannel::Delays);
}

// ensure the generated backend manifest refers to the actual public contract without drift
#[test]
fn public_effect_references_match_canonical_operations() {
    assert_eq!(
        BACKEND_PUBLIC_API_EFFECT_REFERENCES.len(),
        PUBLIC_API_OPERATIONS.len()
    );
    // retain the source ordering as well as the exact operation and effect identifiers
    for (reference, operation) in BACKEND_PUBLIC_API_EFFECT_REFERENCES
        .iter()
        .zip(PUBLIC_API_OPERATIONS)
    {
        assert_eq!(reference.operation_id, operation.operation_id);
        assert_eq!(reference.effect_ids, operation.effect_ids);
    }
}

// verify the actual generated catalog uses the same canonical schedule contract type
#[test]
fn camera_catalog_uses_shared_generated_contract() {
    let catalog: &'static CameraDetectionAreasConfig = camera_detection_areas_config();
    assert!(std::ptr::eq(catalog, &*CAMERA_DETECTION_AREAS_CONFIG));
    assert_eq!(catalog.camera_ids.len(), catalog.cameras.len());
    // every declared camera id resolves within the generated canonical catalog
    for camera_id in &catalog.camera_ids {
        assert!(catalog.cameras.contains_key(camera_id));
    }
}
