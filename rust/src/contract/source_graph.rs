//! single source graph of canonical TypeScript-derived contracts

#[path = "mod.rs"]
mod core_contract;
pub use core_contract::*;

pub mod generated_admin;
pub mod generated_ads;
pub mod generated_alert_subscriptions;
pub mod generated_automatic_utility;
pub mod generated_backend_operation_values;
pub mod generated_backend_operations;
// these are exact canonical polygon coordinates, not approximations of mathematical constants
#[expect(
    clippy::approx_constant,
    reason = "preserve literal TS-derived polygon coordinates"
)]
pub mod generated_camera_detection_config;
pub use generated_camera_detection_config::{
    CAMERA_LINE_DETECTION_CAMERA_IDS, camera_detection_areas_config, camera_line_detection_mask,
};
pub mod generated_camera_diagnostics;
pub mod generated_ios_migration;
pub mod generated_native_checkin_policy;
pub mod generated_notifications;
pub mod generated_observability;
pub mod generated_ota;
pub mod generated_public_api_operations;
pub mod generated_seo;
pub mod generated_shared_composites;
pub mod generated_shared_scalars;
pub mod generated_ssr_routing;
pub mod generated_ssr_shared_types;
pub mod generated_supporter;
pub mod generated_temporal;
pub mod generated_tickets;
pub mod generated_user;

#[cfg(test)]
mod backend_operation_values_tests {
    use super::generated_backend_operation_values::*;
    use super::generated_public_api_operations::PUBLIC_API_OPERATIONS;

    /// The aliased backend public API value uses the sole canonical typed collection.
    #[test]
    fn backend_public_api_alias_is_exact() {
        assert_eq!(BACKEND_PUBLIC_API_OPERATIONS, &PUBLIC_API_OPERATIONS);
        assert_eq!(
            BACKEND_PUBLIC_API_OPERATIONS.len(),
            BACKEND_OPERATIONS_DISCOVERY.public_api_authority.count as usize
        );
    }

    /// Discovery retains exact reviewed case coverage and the full typed SSR route manifest.
    #[test]
    fn backend_discovery_and_ssr_counts_are_exact() {
        assert_eq!(
            BACKEND_OPERATIONS_DISCOVERY
                .node_case_review_receipt
                .operation_count,
            216
        );
        assert_eq!(
            BACKEND_OPERATIONS_DISCOVERY
                .node_case_review_receipt
                .reference_count,
            262
        );
        assert_eq!(
            BACKEND_PUBLIC_SSR_ROUTE_MANIFEST.len(),
            BACKEND_OPERATIONS_DISCOVERY.ssr_authority.count as usize
        );
        assert_eq!(BACKEND_RUNTIME_SEMANTICS.lifecycle.drain_timeout_ms, 25_000);
    }
}
