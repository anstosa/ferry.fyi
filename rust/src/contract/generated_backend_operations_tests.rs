#[path = "generated_backend_operations.rs"]
pub mod generated_backend_operations;

use std::collections::HashSet;

use generated_backend_operations::*;

// verify generated cardinalities and reviewed manifest identity
#[test]
fn preserves_reviewed_counts_and_manifest_identity() {
    assert_eq!(BACKEND_HTTP_OPERATIONS.len(), 150);
    assert_eq!(BACKEND_HTTP_OPERATION_COUNT, 150);
    assert_eq!(BACKEND_JOB_DEFINITIONS.len(), 29);
    assert_eq!(BACKEND_JOB_DEFINITION_COUNT, 29);
    assert_eq!(BACKEND_JOB_INVOCATIONS.len(), 59);
    assert_eq!(BACKEND_JOB_INVOCATION_COUNT, 59);
    assert_eq!(BACKEND_PUBLIC_API_EFFECT_REFERENCES.len(), 22);
    assert_eq!(BACKEND_PUBLIC_API_EFFECT_REFERENCE_COUNT, 22);
    assert_eq!(BACKEND_ROUTE_GUARDS.len(), 1);
    assert_eq!(BACKEND_ROUTE_GUARD_COUNT, 1);
    assert_eq!(
        BACKEND_OPERATIONS_FORMAT_VERSION,
        "ferry-fyi-backend-operations-v5"
    );
    assert_eq!(
        BACKEND_OPERATIONS_MANIFEST_VERSION,
        format!("p2-{BACKEND_OPERATIONS_SEMANTIC_HASH}")
    );
}

// verify all emitted row identities and http order keys remain unique
#[test]
fn preserves_unique_operation_identities_and_order() {
    let mut http_ids = HashSet::new();
    let mut http_orders = HashSet::new();
    // inspect each typed http row
    for operation in BACKEND_HTTP_OPERATIONS {
        assert!(http_ids.insert(operation.id));
        assert!(http_orders.insert(operation.order.to_bits()));
    }
    let mut job_ids = HashSet::new();
    // inspect each typed job definition
    for definition in BACKEND_JOB_DEFINITIONS {
        assert!(job_ids.insert(definition.id));
    }
    let mut invocation_ids = HashSet::new();
    // inspect each discriminated invocation variant
    for invocation in BACKEND_JOB_INVOCATIONS {
        let id = match invocation {
            BackendJobInvocation::Boot(value) => value.id,
            BackendJobInvocation::Request(value) => value.id,
        };
        assert!(invocation_ids.insert(id));
    }
}

// verify boot-only selectors cannot leak into request invocation variants
#[test]
fn preserves_discriminated_boot_selector_semantics() {
    let mut boot_count = 0;
    let mut request_count = 0;
    let mut startup_source_count = 0;
    // count each structurally distinct invocation branch
    for invocation in BACKEND_JOB_INVOCATIONS {
        match invocation {
            BackendJobInvocation::Boot(value) => {
                boot_count += 1;
                // count only the canonical optional startup tuple
                if value.startup_sources.is_some() {
                    startup_source_count += 1;
                }
            }
            BackendJobInvocation::Request(_) => request_count += 1,
        }
    }
    assert_eq!(boot_count, 29);
    assert_eq!(request_count, 30);
    assert_eq!(startup_source_count, 1);
    assert_eq!(BACKEND_JOB_CONFIGURATION_SELECTORS.len(), 2);
    assert_eq!(BACKEND_JOB_ENTRYPOINT_SELECTORS.len(), 2);
}

// verify imported authorities and closed metadata remain explicit generated data
#[test]
fn preserves_authority_references_and_closed_metadata() {
    assert_eq!(
        BACKEND_PUBLIC_API_OPERATIONS_AUTHORITY,
        "shared/contracts/publicApiOperations.ts:publicApiOperations"
    );
    assert_eq!(
        BACKEND_PUBLIC_SSR_ROUTE_MANIFEST_AUTHORITY,
        "shared/lib/ssrRoutes.ts:PUBLIC_SSR_ROUTE_MANIFEST"
    );
    assert!(BACKEND_BOOT_JOB_SELECTORS_JSON.contains("google-monitoring-all-three-truthy"));
    assert!(BACKEND_RUNTIME_SEMANTICS_JSON.contains("notificationBoundary"));
    assert!(BACKEND_P1_COMPATIBILITY_JSON.contains("totalSemanticRows"));
    assert!(BACKEND_OPERATIONS_DISCOVERY_JSON.contains("sourceDiscovery"));
}
