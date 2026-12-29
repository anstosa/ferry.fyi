//! Verify the canonical registrations using normal, inert representative requests.

use super::*;
use crate::http::{
    early_policy::PeerTransport,
    ingress_dispatch::{IngressRequest, dispatch_bound},
};

/// Construct one normal in-memory ingress head.
fn bound<'a>(
    method: &'a str,
    target: &'a str,
    environment: OrdinaryRuntimeEnvironment,
) -> BoundIngress<'a> {
    dispatch_bound(IngressRequest {
        production: environment == OrdinaryRuntimeEnvironment::Production,
        transport: PeerTransport::Direct { tls: true },
        method,
        target,
        authority: Some("ferry.fyi"),
        hostname: None,
    })
}

/// Substitute ordinary sample identifiers, retaining fixed path suffixes.
fn sample_path(template: &str) -> String {
    let mut sample = String::new();
    let mut remaining = template;
    // replace each generated parameter with an inert identifier
    while let Some((prefix, parameter)) = remaining.split_once('{') {
        let (_, suffix) = parameter.split_once('}').expect("canonical parameter");
        sample.push_str(prefix);
        sample.push_str("fixture");
        remaining = suffix;
    }
    sample.push_str(remaining);
    sample
}

/// Translate the canonical registration environment into a runtime fixture.
fn environment_for(source: BackendRuntimeEnvironment) -> OrdinaryRuntimeEnvironment {
    match source {
        BackendRuntimeEnvironment::All => OrdinaryRuntimeEnvironment::Other,
        BackendRuntimeEnvironment::Development => OrdinaryRuntimeEnvironment::Development,
        BackendRuntimeEnvironment::Production => OrdinaryRuntimeEnvironment::Production,
        BackendRuntimeEnvironment::Test => OrdinaryRuntimeEnvironment::Test,
    }
}

// every public method resolves to its own canonical declaration
#[test]
fn canonical_public_registrations() {
    for operation in PUBLIC_API_OPERATIONS {
        let target = sample_path(operation.path);
        let method = operation.method.as_str();
        let ingress = bound(method, &target, OrdinaryRuntimeEnvironment::Other);
        let expected = OrdinaryApiResolutionKind::Endpoint(OrdinaryApiEndpoint::Public(operation));
        assert_eq!(
            resolve_ordinary_api(&ingress, OrdinaryRuntimeEnvironment::Other).kind(),
            expected
        );
        // preserve implicit HEAD for each get registration
        if method == "GET" {
            let ingress = bound("HEAD", &target, OrdinaryRuntimeEnvironment::Other);
            assert_eq!(
                resolve_ordinary_api(&ingress, OrdinaryRuntimeEnvironment::Other).kind(),
                expected
            );
        }
    }
}

// every concrete registered ordinary method resolves to its source declaration
#[test]
fn canonical_registered_routes() {
    for operation in BACKEND_HTTP_OPERATIONS {
        // the outer wildcard and isolated mounts are not handler declarations in this index
        if !operation.surface.starts_with("api-") || operation.surface == "api-boundary" {
            continue;
        }
        let target = sample_path(operation.path);
        let environment = environment_for(operation.environment);
        // exercise every declared method with its normal representative path
        for method in operation.methods {
            let ingress = bound(method, &target, environment);
            assert_eq!(
                resolve_ordinary_api(&ingress, environment).kind(),
                OrdinaryApiResolutionKind::Endpoint(OrdinaryApiEndpoint::Registered(operation)),
                "{} {target}",
                method,
            );
        }
    }
}

// preserve the campaign identifier before the literal csv suffix
#[test]
fn suffix_parameter_is_borrowed() {
    let ingress = bound(
        "GET",
        "/api/admin/ads/reports/campaigns/campaign-fixture.csv/?page=1",
        OrdinaryRuntimeEnvironment::Other,
    );
    let result = resolve_ordinary_api(&ingress, OrdinaryRuntimeEnvironment::Other);
    let OrdinaryApiResolutionKind::Endpoint(endpoint) = result.kind() else {
        panic!("missing csv endpoint");
    };
    assert_eq!(
        endpoint.template(),
        "/api/admin/ads/reports/campaigns/{id}.csv"
    );
    assert!(std::ptr::eq(result.ingress(), &ingress));
    assert_eq!(
        result.raw_parameters().collect::<Vec<_>>(),
        vec![RawRouteParameter {
            name: "id",
            raw: "campaign-fixture"
        }]
    );
}

// preserve the public development guard and separate owner read registration
#[test]
fn development_read_registration() {
    let environment = OrdinaryRuntimeEnvironment::Development;
    let public = bound(
        "HEAD",
        "/api/debug/camera-detection/camera-benchmark.json",
        environment,
    );
    assert!(matches!(
        resolve_ordinary_api(&public, environment).kind(),
        OrdinaryApiResolutionKind::DevelopmentGuard(_)
    ));
    let owner = bound(
        "HEAD",
        "/api/admin/camera-detection/camera-benchmark.json",
        environment,
    );
    assert!(matches!(
        resolve_ordinary_api(&owner, environment).kind(),
        OrdinaryApiResolutionKind::Endpoint(_)
    ));
}

// keep outer middleware selection independent of an ordinary endpoint
#[test]
fn outer_middleware_and_environment_remain_attached() {
    let environment = OrdinaryRuntimeEnvironment::Other;
    let native = bound("GET", "/api/leaderboards/native/status", environment);
    assert_eq!(
        resolve_ordinary_api(&native, environment).kind(),
        OrdinaryApiResolutionKind::NotOrdinaryApi
    );
    let preflight = bound("OPTIONS", "/api/terminals", environment);
    assert_eq!(
        resolve_ordinary_api(&preflight, environment).kind(),
        OrdinaryApiResolutionKind::Preflight
    );
    let terminals = bound("GET", "/API/terminals/", environment);
    assert_eq!(
        resolve_ordinary_api(&terminals, OrdinaryRuntimeEnvironment::Production).kind(),
        OrdinaryApiResolutionKind::EnvironmentMismatch
    );
    assert!(matches!(
        resolve_ordinary_api(&terminals, environment).kind(),
        OrdinaryApiResolutionKind::Endpoint(_)
    ));
}

// Decode ordinary display identifiers after matching, borrowing unescaped components.
#[test]
fn normal_parameter_decoding_preserves_source_components() {
    let environment = OrdinaryRuntimeEnvironment::Other;
    let ingress = bound(
        "GET",
        "/api/schedule/Seattle%20Terminal/Bainbridge+Island",
        environment,
    );
    let resolution = resolve_ordinary_api(&ingress, environment);
    let decoded = resolution.decode_parameters().unwrap();
    assert_eq!(
        decoded,
        [
            DecodedRouteParameter {
                name: "departingId",
                value: Cow::Owned("Seattle Terminal".into())
            },
            DecodedRouteParameter {
                name: "arrivingId",
                value: Cow::Borrowed("Bainbridge+Island")
            },
        ]
    );
    assert!(matches!(decoded[1].value, Cow::Borrowed(_)));

    let ingress = bound(
        "GET",
        "/api/admin/ads/reports/campaigns/caf%C3%A9.csv",
        environment,
    );
    let resolution = resolve_ordinary_api(&ingress, environment);
    assert_eq!(
        resolution.decode_parameters().unwrap(),
        [DecodedRouteParameter {
            name: "id",
            value: Cow::Owned("café".into())
        },]
    );
}

// A malformed ordinary URI component fails before any handler receives partial parameters.
#[test]
fn incomplete_component_is_a_decode_error() {
    let environment = OrdinaryRuntimeEnvironment::Other;
    let ingress = bound("GET", "/api/schedule/Seattle/Bainbridge%2", environment);
    assert_eq!(
        resolve_ordinary_api(&ingress, environment).decode_parameters(),
        Err(RouteParameterDecodeError::InvalidEscape),
    );
}

/// Every installed top-level child remains represented in the canonical route index.
#[test]
fn canonical_top_level_groups_match_source_mounts() {
    use std::collections::BTreeSet;
    let source = include_str!("../../../server/controllers/api/index.ts");
    let installed: BTreeSet<&str> = source
        .split("apiRouter.use(")
        .skip(1)
        .filter_map(|tail| {
            let literal = tail.trim_start().strip_prefix("\"/")?;
            let path = literal.split_once('"')?.0;
            path.split('/').next()
        })
        .collect();
    let canonical: BTreeSet<&str> = mounted_endpoints()
        .iter()
        .filter_map(|bucket| bucket.mount.split('/').nth(2))
        .collect();
    assert_eq!(canonical, installed);
    // include the private notification device routes
    assert!(installed.contains("notifications"));
    assert_eq!(installed.len(), 17);
}
