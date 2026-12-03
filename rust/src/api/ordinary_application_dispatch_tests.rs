//! Verify selection and binding of existing application owners from canonical ingress.

use super::super::ordinary_api_dispatch::{OrdinaryRuntimeEnvironment, resolve_ordinary_api};
use super::*;
use crate::{
    contract::{
        PUBLIC_API_OPERATIONS,
        generated_backend_operations::{BACKEND_HTTP_OPERATIONS, BackendRuntimeEnvironment},
    },
    http::{
        early_policy::PeerTransport,
        ingress_dispatch::{BoundIngress, IngressRequest, dispatch_bound},
    },
};

/// Construct one normal sealed ingress fixture without a listener.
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

/// Translate a generated registration environment into its ordinary runtime fixture.
fn environment_for(source: BackendRuntimeEnvironment) -> OrdinaryRuntimeEnvironment {
    match source {
        BackendRuntimeEnvironment::All => OrdinaryRuntimeEnvironment::Other,
        BackendRuntimeEnvironment::Development => OrdinaryRuntimeEnvironment::Development,
        BackendRuntimeEnvironment::Production => OrdinaryRuntimeEnvironment::Production,
        BackendRuntimeEnvironment::Test => OrdinaryRuntimeEnvironment::Test,
    }
}

/// Substitute ordinary inert decoded identity names into each canonical template.
fn sample_path(template: &str) -> String {
    let mut sample = String::new();
    let mut remaining = template;
    // preserve every fixed segment and suffix from the actual declaration
    while let Some((prefix, parameter)) = remaining.split_once('{') {
        let (_, suffix) = parameter.split_once('}').expect("canonical parameter");
        sample.push_str(prefix);
        sample.push_str("fixture");
        remaining = suffix;
    }
    sample.push_str(remaining);
    sample
}

// Every public declaration already belongs to one native owner or the retained paid ingress.
#[test]
fn public_inventory_has_no_unowned_application_family() {
    for operation in PUBLIC_API_OPERATIONS {
        let target = sample_path(operation.path);
        let environment = OrdinaryRuntimeEnvironment::Other;
        let ingress = bound(operation.method.as_str(), &target, environment);
        let resolution = resolve_ordinary_api(&ingress, environment);
        match select_ordinary_application(&resolution) {
            OrdinaryApplicationSelection::Route(route) => {
                assert!(std::ptr::eq(route.resolution(), &resolution))
            }
            OrdinaryApplicationSelection::PaidIngress(endpoint) => {
                assert_eq!(endpoint.id(), operation.operation_id);
                assert!(matches!(
                    endpoint.id(),
                    "suggestStartingAddress" | "recommendSailing"
                ));
            }
            _ => panic!("unowned public registration: {}", operation.operation_id),
        }
    }
}

// The exact current registered gaps are explicit; no unrelated registration becomes a fallback.
#[test]
fn concrete_registered_inventory_retains_exact_ownership() {
    let mut unavailable = Vec::new();
    for operation in BACKEND_HTTP_OPERATIONS {
        // skip separate raw/isolated mounts and the ordinary outer wildcard
        if !operation.surface.starts_with("api-") || operation.surface == "api-boundary" {
            continue;
        }
        let target = sample_path(operation.path);
        let environment = environment_for(operation.environment);
        // preserve all registered methods including implicit HEAD
        for method in operation.methods {
            let ingress = bound(method, &target, environment);
            let resolution = resolve_ordinary_api(&ingress, environment);
            match select_ordinary_application(&resolution) {
                OrdinaryApplicationSelection::Route(route) => {
                    assert_eq!(
                        route.resolution().kind(),
                        OrdinaryApiResolutionKind::Endpoint(OrdinaryApiEndpoint::Registered(
                            operation
                        )),
                    );
                }
                OrdinaryApplicationSelection::PaidIngress(endpoint) => {
                    assert_eq!(endpoint.id(), operation.id);
                    assert_eq!(operation.surface, "api-sailing-recommendations");
                }
                OrdinaryApplicationSelection::NativeOwnerUnavailable(endpoint) => {
                    assert_eq!(endpoint.id(), operation.id);
                    unavailable.push((operation.surface, operation.path, *method));
                }
                OrdinaryApplicationSelection::OrdinaryMiddleware(_) => {
                    panic!("lost concrete registration: {}", operation.id)
                }
            }
        }
    }
    assert!(
        unavailable.is_empty(),
        "unowned registered families: {unavailable:?}"
    );
}

// All seven mounted family selectors actually invoke their existing typed dispatch functions.
#[test]
fn canonical_family_binding_reaches_existing_route() {
    let development = DevelopmentCameraDiagnostics::admit(Some("development")).unwrap();
    let cases = [
        (
            "/api/terminals",
            OrdinaryRuntimeEnvironment::Other,
            OrdinaryApplicationFamily::Wsf,
            OrdinaryApplicationInput::Wsf(WsfOrdinaryDispatchInput::default()),
        ),
        (
            "/api/features",
            OrdinaryRuntimeEnvironment::Other,
            OrdinaryApplicationFamily::PublicNonWsf,
            OrdinaryApplicationInput::PublicNonWsf(PublicNonWsfDispatchInput::without_query()),
        ),
        (
            "/api/user",
            OrdinaryRuntimeEnvironment::Other,
            OrdinaryApplicationFamily::Account,
            OrdinaryApplicationInput::Account,
        ),
        (
            "/api/debug/camera-detection/capture-runs",
            OrdinaryRuntimeEnvironment::Development,
            OrdinaryApplicationFamily::CameraDiagnostic,
            OrdinaryApplicationInput::CameraDiagnostic {
                environment: development,
                input: CameraDiagnosticDispatchInput::without_body(),
            },
        ),
        (
            "/api/admin/openai-cameras",
            OrdinaryRuntimeEnvironment::Other,
            OrdinaryApplicationFamily::OwnerAdmin,
            OrdinaryApplicationInput::OwnerAdmin(OwnerAdminDispatchInput::None),
        ),
        (
            "/api/admin/content",
            OrdinaryRuntimeEnvironment::Other,
            OrdinaryApplicationFamily::AdminBusiness,
            OrdinaryApplicationInput::AdminBusiness(AdminBusinessDispatchInput::without_body()),
        ),
        (
            "/api/admin/ads",
            OrdinaryRuntimeEnvironment::Other,
            OrdinaryApplicationFamily::Ads,
            OrdinaryApplicationInput::Ads(AdsOrdinaryDispatchInput::without_queries()),
        ),
    ];
    // bind only the input type selected by each canonical operation
    for (target, environment, family, input) in cases {
        let ingress = bound("GET", target, environment);
        let resolution = resolve_ordinary_api(&ingress, environment);
        let OrdinaryApplicationSelection::Route(selected) =
            select_ordinary_application(&resolution)
        else {
            panic!("missing application family for {target}");
        };
        assert_eq!(selected.family(), family);
        let OrdinaryApplicationBinding::Route(route) = selected.bind(input) else {
            panic!("missing typed route for {target}");
        };
        assert!(matches!(
            (family, route),
            (
                OrdinaryApplicationFamily::Wsf,
                OrdinaryApplicationRoute::Wsf(_)
            ) | (
                OrdinaryApplicationFamily::PublicNonWsf,
                OrdinaryApplicationRoute::PublicNonWsf(_)
            ) | (
                OrdinaryApplicationFamily::Account,
                OrdinaryApplicationRoute::Account(_)
            ) | (
                OrdinaryApplicationFamily::CameraDiagnostic,
                OrdinaryApplicationRoute::CameraDiagnostic(_)
            ) | (
                OrdinaryApplicationFamily::OwnerAdmin,
                OrdinaryApplicationRoute::OwnerAdmin(_)
            ) | (
                OrdinaryApplicationFamily::AdminBusiness,
                OrdinaryApplicationRoute::AdminBusiness(_)
            ) | (
                OrdinaryApplicationFamily::Ads,
                OrdinaryApplicationRoute::Ads(_)
            )
        ));
    }
}

// A wrong decoder family cannot replace the selected owner or create a terminal response.
#[test]
fn mismatched_decoder_remains_nonterminal() {
    let environment = OrdinaryRuntimeEnvironment::Other;
    let ingress = bound("GET", "/api/user", environment);
    let resolution = resolve_ordinary_api(&ingress, environment);
    let OrdinaryApplicationSelection::Route(selected) = select_ordinary_application(&resolution)
    else {
        panic!("missing account selection");
    };
    assert!(matches!(
        selected.bind(OrdinaryApplicationInput::Wsf(
            WsfOrdinaryDispatchInput::default()
        )),
        OrdinaryApplicationBinding::Handoff(OrdinaryApplicationHandoff::InputFamily(
            OrdinaryApplicationFamily::Account
        )),
    ));
}

// OPTIONS remains at its existing outer policy boundary.
#[test]
fn preflight_stays_with_ordinary_middleware() {
    let environment = OrdinaryRuntimeEnvironment::Other;
    let ingress = bound("OPTIONS", "/api/terminals", environment);
    let resolution = resolve_ordinary_api(&ingress, environment);
    assert!(matches!(
        select_ordinary_application(&resolution),
        OrdinaryApplicationSelection::OrdinaryMiddleware(OrdinaryApiResolutionKind::Preflight),
    ));
}

// Bind the remaining ordinary families and keep unimplemented credential owners explicit.
#[test]
fn remaining_ordinary_families_and_credential_handoff() {
    let environment = OrdinaryRuntimeEnvironment::Other;
    let ingress = bound("GET", "/api/leaderboards/preferences", environment);
    let resolution = resolve_ordinary_api(&ingress, environment);
    let OrdinaryApplicationSelection::Route(selected) = select_ordinary_application(&resolution)
    else {
        panic!("missing leaderboard family");
    };
    assert!(matches!(
        selected.bind(OrdinaryApplicationInput::Leaderboard(
            LeaderboardOrdinaryDispatchInput::without_body()
        )),
        OrdinaryApplicationBinding::Route(OrdinaryApplicationRoute::Leaderboard(_))
    ));
    let ingress = bound("POST", "/api/schedule/1/2", environment);
    let resolution = resolve_ordinary_api(&ingress, environment);
    let OrdinaryApplicationSelection::Route(selected) = select_ordinary_application(&resolution)
    else {
        panic!("missing schedule family");
    };
    assert!(matches!(
        selected.bind(OrdinaryApplicationInput::OtaSchedule(
            OtaScheduleOrdinaryDispatchInput::without_ota_body()
        )),
        OrdinaryApplicationBinding::Route(OrdinaryApplicationRoute::OtaSchedule(_))
    ));
    let development = OrdinaryRuntimeEnvironment::Development;
    let ingress = bound("POST", "/api/debug/alert", development);
    let resolution = resolve_ordinary_api(&ingress, development);
    let OrdinaryApplicationSelection::Route(selected) = select_ordinary_application(&resolution)
    else {
        panic!("missing development alert family");
    };
    assert!(matches!(
        selected.bind(OrdinaryApplicationInput::DevelopmentAlert),
        OrdinaryApplicationBinding::Route(OrdinaryApplicationRoute::DevelopmentAlert(_))
    ));
    let ingress = bound(
        "POST",
        "/api/leaderboards/automatic/enrollments",
        environment,
    );
    let resolution = resolve_ordinary_api(&ingress, environment);
    let OrdinaryApplicationSelection::Route(selected) = select_ordinary_application(&resolution)
    else {
        panic!("missing explicit leaderboard credential family");
    };
    assert!(matches!(
        selected.bind(OrdinaryApplicationInput::Leaderboard(
            LeaderboardOrdinaryDispatchInput::without_body()
        )),
        OrdinaryApplicationBinding::Handoff(OrdinaryApplicationHandoff::Leaderboard(
            LeaderboardOrdinaryDispatchHandoff::BodyDecoder(_)
        ))
    ));
}
