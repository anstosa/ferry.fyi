//! Verify the root family selection against every generated owner mutation registration.

use super::super::ordinary_api_dispatch::resolve_ordinary_api;
use super::*;
use crate::{
    contract::generated_backend_operations::{BACKEND_HTTP_OPERATIONS, BackendRuntimeEnvironment},
    http::{
        early_policy::PeerTransport,
        ingress_dispatch::{BoundIngress, IngressRequest, dispatch_bound},
    },
};

/// Construct sealed source-only ingress with the requested canonical environment.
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
        hostname: Some("ferry.fyi"),
    })
}

/// Substitute only canonical generated path parameters with inert fixture values.
fn concrete_path(template: &str) -> String {
    let mut path = String::with_capacity(template.len());
    // preserve every literal segment and replace each generated parameter once
    for segment in template.split('/') {
        // the first segment is empty for all absolute generated paths
        if !path.is_empty() || !segment.is_empty() {
            path.push('/');
            if segment.starts_with('{') && segment.ends_with('}') {
                path.push_str("fixture");
            } else {
                path.push_str(segment);
            }
        }
    }
    path
}

/// Retain all currently declared owner mutation registrations and no extra family.
#[test]
fn root_admin_mutation_family_covers_exact_generated_inventory() {
    let mut counts = [0; 4];
    // select each generated owner mutation in its exact source environment
    for operation in BACKEND_HTTP_OPERATIONS {
        if operation.auth != "bearer-owner-admin" {
            continue;
        }
        let environment = match operation.environment {
            BackendRuntimeEnvironment::Development => OrdinaryRuntimeEnvironment::Development,
            BackendRuntimeEnvironment::Test => OrdinaryRuntimeEnvironment::Test,
            BackendRuntimeEnvironment::All | BackendRuntimeEnvironment::Production => {
                OrdinaryRuntimeEnvironment::Production
            }
        };
        // reads and implicit HEAD do not enter this mutation composition
        for &method in operation
            .methods
            .iter()
            .filter(|method| matches!(**method, "POST" | "PUT" | "DELETE"))
        {
            let path = concrete_path(operation.path);
            let ingress = bound(method, &path, environment);
            let resolution = resolve_ordinary_api(&ingress, environment);
            let OrdinaryApiResolutionKind::Endpoint(OrdinaryApiEndpoint::Registered(selected)) =
                resolution.kind()
            else {
                panic!("missing owner mutation registration {}", operation.id);
            };
            assert_eq!(selected.id, operation.id);
            let index = match select_root_admin_mutation_family(&resolution) {
                Some(OrdinaryApplicationFamily::OwnerAdmin) => 0,
                Some(OrdinaryApplicationFamily::AdminBusiness) => 1,
                Some(OrdinaryApplicationFamily::Ads) => 2,
                Some(OrdinaryApplicationFamily::CameraDiagnostic) => 3,
                _ => panic!("missing source-owned mutation family {}", operation.id),
            };
            counts[index] += 1;
        }
    }
    assert_eq!(counts, [11, 19, 6, 10]);
}

/// Public, read, wrong-environment and preflight routes remain outside owner mutation selection.
#[test]
fn root_admin_mutation_family_rejects_unowned_routes() {
    // exercise actual ordinary resolution rather than passing an invented operation
    for (method, path, environment) in [
        (
            "GET",
            "/api/admin/content",
            OrdinaryRuntimeEnvironment::Production,
        ),
        (
            "POST",
            "/api/ads/exposures",
            OrdinaryRuntimeEnvironment::Production,
        ),
        (
            "GET",
            "/api/admin/ads/campaigns",
            OrdinaryRuntimeEnvironment::Production,
        ),
        (
            "POST",
            "/api/admin/__test/confirmed-safe-action",
            OrdinaryRuntimeEnvironment::Production,
        ),
        (
            "POST",
            "/api/admin/camera-detection/detect-current-image",
            OrdinaryRuntimeEnvironment::Production,
        ),
        (
            "OPTIONS",
            "/api/admin/content/announcements",
            OrdinaryRuntimeEnvironment::Production,
        ),
        (
            "POST",
            "/api/admin/unknown",
            OrdinaryRuntimeEnvironment::Production,
        ),
    ] {
        let ingress = bound(method, path, environment);
        let resolution = resolve_ordinary_api(&ingress, environment);
        assert_eq!(
            select_root_admin_mutation_family(&resolution),
            None,
            "{method} {path}"
        );
    }
}

use std::sync::{Arc, Mutex};

use crate::{
    api::{
        ordinary_admin_ads_configuration_mutation_application::tests as ads_config,
        ordinary_admin_ads_report_share_mutation_application::tests as ads_share,
        ordinary_admin_read_composition_application::tests as read,
        ordinary_admin_user_mutation_application::tests as user,
        ordinary_camera_ai_mutation_application::tests as ai,
        ordinary_camera_detect_current_application::tests as detect,
        ordinary_camera_diagnostic_mutation_application::tests as diagnostic,
        owner_admin_ordinary_dispatch::OwnerAdminLegacyFeatureInput,
    },
    http::{
        admin_typed_confirmation::AdminConfirmationJsonValue, application_owner::OwnerAuthorizer,
    },
};

type Status = fn() -> WsfStatus;
type RootPorts<'p, 'i, 'r> = OrdinaryRootAdminMutationPorts<
    OrdinaryOwnerAdminMutationPorts<
        'p,
        'i,
        read::Effects,
        read::Effects,
        read::Effects,
        read::PublicReads,
        read::Effects,
        read::Effects,
        user::Effects,
        user::HeldDatabase,
        user::HeldAuth0,
        user::Status,
        read::Effects,
        read::OperationsStatus,
        Status,
    >,
    OrdinaryAdminBusinessMutationPorts<
        'p,
        'i,
        read::Effects,
        read::Effects,
        read::Effects,
        read::Effects,
        Status,
    >,
    OrdinaryAdminAdsMutationPorts<'p, 'i, ads_config::Effects, ads_share::Effects, Status>,
    OrdinaryAdminCameraMutationPorts<
        'p,
        'i,
        'r,
        ai::Effects,
        diagnostic::Effects,
        diagnostic::Effects,
        detect::Effects,
        Status,
    >,
>;

/// Retain a distinguishable opaque confirmation marker through the root handoff.
fn marker_body() -> AdminTypedConfirmationBody {
    AdminTypedConfirmationBody::Object(vec![(
        "marker".into(),
        AdminConfirmationJsonValue::String("retained".into()),
    )])
}

type OwnerResult = Result<
    Option<OrdinaryRootAdminMutationHandoff<'static, 'static, ()>>,
    OrdinaryTerminalError<
        (),
        CameraDiagnosticDocumentMutationRouteError<
            <diagnostic::Effects as CameraDiagnosticDocumentMutationEffects>::MutationError,
        >,
    >,
>;

/// Borrow distinct inert owner effect ports and execute the actual root terminal.
fn owner_root(
    method: &'static str,
    target: &'static str,
    environment: OrdinaryRuntimeEnvironment,
    input: OrdinaryRootAdminMutationInput<'static>,
    sink: &mut read::Sink,
) -> (OwnerResult, [Vec<&'static str>; 5], usize) {
    let authorizer = OwnerAuthorizer::new();
    let identity = read::authorized_user();
    let [feature, terminal, ticket, confirmation, operations] =
        std::array::from_fn(|_| read::Effects::new(read::IdentityResult::Other));
    let trace = Arc::new(Mutex::new(Vec::new()));
    let deletion = user::Effects::new(false, trace.clone());
    let mut database = user::HeldDatabase::new(trace.clone());
    let mut auth0 = user::HeldAuth0::new(trace.clone());
    let mut user_status = user::Status::new(trace);
    let mut feature_reads = read::PublicReads;
    let mut operation_status = read::OperationsStatus;
    let mut status: Status = read::status;
    let ports: RootPorts<'_, '_, '_> =
        OrdinaryRootAdminMutationPorts::Owner(OrdinaryOwnerAdminMutationPorts {
            authorizer: &authorizer,
            user: &identity,
            feature_effects: &feature,
            terminal_effects: &terminal,
            identity: &feature,
            legacy_feature_reads: &mut feature_reads,
            ticket_effects: &ticket,
            confirmation_effects: &confirmation,
            deletion_effects: &deletion,
            database: &mut database,
            auth0: &mut auth0,
            user_status: &mut user_status,
            operations_effects: &operations,
            operations_status: &mut operation_status,
            now_ms: 1000,
            configured_lifetime_seconds: None,
            status: &mut status,
        });
    let result = read::settle(execute_ordinary_root_admin_mutation_terminal(
        read::parsed_in_environment(method, target, environment),
        environment,
        input,
        ports,
        Freshness::default(),
        sink,
    ));
    (
        result,
        [feature, terminal, ticket, confirmation, operations].map(|effects| effects.trace()),
        user_status.calls(),
    )
}

/// The actual root dispatch enters only the canonical owner mutation effect boundary.
#[test]
fn root_owner_mutation_execution_selects_exact_owner_family() {
    // each denied fixture identifies its selected owner without invoking a mutation service
    for (method, target, environment, input, selected) in [
        (
            "PUT",
            "/api/admin/features/leaderboards",
            OrdinaryRuntimeEnvironment::Production,
            OwnerAdminDispatchInput::AdminConfirmation(marker_body()),
            0,
        ),
        (
            "PUT",
            "/api/admin/features",
            OrdinaryRuntimeEnvironment::Production,
            OwnerAdminDispatchInput::LegacyFeature(OwnerAdminLegacyFeatureInput::Enabled(true)),
            0,
        ),
        (
            "PUT",
            "/api/admin/terminal-locations/1",
            OrdinaryRuntimeEnvironment::Production,
            OwnerAdminDispatchInput::AdminConfirmation(marker_body()),
            1,
        ),
        (
            "PUT",
            "/api/admin/tickets/settings",
            OrdinaryRuntimeEnvironment::Production,
            OwnerAdminDispatchInput::AdminConfirmation(marker_body()),
            2,
        ),
        (
            "DELETE",
            "/api/admin/users/fixture",
            OrdinaryRuntimeEnvironment::Production,
            OwnerAdminDispatchInput::AdminConfirmation(marker_body()),
            3,
        ),
        (
            "POST",
            "/api/admin/operations/rebuild-leaderboards/run",
            OrdinaryRuntimeEnvironment::Production,
            OwnerAdminDispatchInput::AdminConfirmation(marker_body()),
            4,
        ),
        (
            "POST",
            "/api/admin/__test/confirmed-safe-action",
            OrdinaryRuntimeEnvironment::Test,
            OwnerAdminDispatchInput::AdminConfirmation(marker_body()),
            3,
        ),
    ] {
        let mut sink = read::Sink::default();
        let (result, traces, user_status_calls) = owner_root(
            method,
            target,
            environment,
            OrdinaryRootAdminMutationInput::Owner(input),
            &mut sink,
        );
        assert!(result.is_ok_and(|value| value.is_none()), "{target}");
        assert_eq!(sink.statuses, [403], "{target}");
        assert_eq!(sink.bodies.len(), 1);
        assert_eq!(
            user_status_calls,
            usize::from(target == "/api/admin/users/fixture")
        );
        // no other effect owner may authorize or run
        for (index, trace) in traces.iter().enumerate() {
            assert_eq!(
                trace.as_slice(),
                if index == selected {
                    &["owner"][..]
                } else {
                    &[]
                },
                "{target}"
            );
        }
    }
}

/// The actual root returns the sidecar if the selected family and port bundle disagree.
#[test]
fn root_admin_mutation_execution_retains_wrong_tag_and_test_only_input() {
    // keep production fixture requests, mismatched decoded profiles and unrelated ports unselected
    for (method, target, input) in [
        (
            "POST",
            "/api/admin/__test/confirmed-safe-action",
            OrdinaryRootAdminMutationInput::Owner(OwnerAdminDispatchInput::AdminConfirmation(
                marker_body(),
            )),
        ),
        (
            "PUT",
            "/api/admin/features",
            OrdinaryRootAdminMutationInput::Owner(OwnerAdminDispatchInput::AdminConfirmation(
                marker_body(),
            )),
        ),
        (
            "POST",
            "/api/admin/notifications/pause",
            OrdinaryRootAdminMutationInput::Owner(OwnerAdminDispatchInput::AdminConfirmation(
                marker_body(),
            )),
        ),
    ] {
        let mut sink = read::Sink::default();
        let (result, trace, user_status_calls) = owner_root(
            method,
            target,
            OrdinaryRuntimeEnvironment::Production,
            input,
            &mut sink,
        );
        let Ok(Some(handoff)) = result else {
            panic!("unselected root lost custody");
        };
        let OrdinaryRootAdminMutationInput::Owner(OwnerAdminDispatchInput::AdminConfirmation(body)) =
            handoff.input
        else {
            panic!("root changed decoded sidecar identity");
        };
        assert!(body == marker_body());
        assert!(trace.iter().all(Vec::is_empty));
        assert_eq!(user_status_calls, 0);
        assert!(sink.statuses.is_empty());
        assert!(sink.bodies.is_empty());
    }
}

/// A selected owner output failure cannot reenter a later mutation boundary.
#[test]
fn root_owner_mutation_execution_output_error_is_terminal() {
    let mut sink = read::Sink {
        fail_status: true,
        ..read::Sink::default()
    };
    let (result, trace, user_status_calls) = owner_root(
        "POST",
        "/api/admin/operations/rebuild-leaderboards/run",
        OrdinaryRuntimeEnvironment::Production,
        OrdinaryRootAdminMutationInput::Owner(OwnerAdminDispatchInput::AdminConfirmation(
            marker_body(),
        )),
        &mut sink,
    );
    assert!(matches!(result, Err(OrdinaryTerminalError::Output(()))));
    assert_eq!(trace, [vec![], vec![], vec![], vec![], vec!["owner"]]);
    assert_eq!(user_status_calls, 0);
    assert!(sink.bodies.is_empty());
}

/// The root uses the selected business port bundle, not an owner-admin fallback.
#[test]
fn root_admin_mutation_execution_selects_business_bundle() {
    let authorizer = OwnerAuthorizer::new();
    let identity = read::authorized_user();
    let [content, policy, send, leaderboard] =
        std::array::from_fn(|_| read::Effects::new(read::IdentityResult::Other));
    let mut status: Status = read::status;
    let ports: RootPorts<'_, '_, '_> =
        OrdinaryRootAdminMutationPorts::Business(OrdinaryAdminBusinessMutationPorts {
            authorizer: &authorizer,
            user: &identity,
            content: &content,
            notification_policy: &policy,
            notification_send: &send,
            leaderboard: &leaderboard,
            status: &mut status,
        });
    let mut input = AdminBusinessDispatchInput::without_body();
    input.body = super::super::admin_business_ordinary_dispatch::AdminBusinessDispatchBody::AdminConfirmation(marker_body());
    let mut sink = read::Sink::default();
    let result = read::settle(execute_ordinary_root_admin_mutation_terminal(
        read::parsed("POST", "/api/admin/notifications/pause"),
        OrdinaryRuntimeEnvironment::Production,
        OrdinaryRootAdminMutationInput::Business(input),
        ports,
        Freshness::default(),
        &mut sink,
    ));
    assert!(result.is_ok_and(|value| value.is_none()));
    assert_eq!(sink.statuses, [403]);
    assert_eq!(sink.bodies.len(), 1);
    assert_eq!(policy.trace(), ["owner"]);
    assert!(content.trace().is_empty());
    assert!(send.trace().is_empty());
    assert!(leaderboard.trace().is_empty());
}

/// The root sends an admitted ads mutation to its exact existing configuration effect.
#[test]
fn root_admin_mutation_execution_selects_ads_bundle() {
    let authorizer = OwnerAuthorizer::new();
    let identity = ads_config::verified_user();
    let configuration = ads_config::Effects::new(true);
    let campaign = ads_share::Effects::new(true);
    let mut status: Status = read::status;
    let ports: RootPorts<'_, '_, '_> =
        OrdinaryRootAdminMutationPorts::Ads(OrdinaryAdminAdsMutationPorts {
            authorizer: &authorizer,
            user: &identity,
            configuration: &configuration,
            campaign: &campaign,
            status: &mut status,
        });
    let mut sink = ads_config::Sink::default();
    let result = ads_config::settle(execute_ordinary_root_admin_mutation_terminal(
        ads_config::parsed("PUT", "/api/admin/ads/global"),
        OrdinaryRuntimeEnvironment::Production,
        OrdinaryRootAdminMutationInput::Ads(ads_config::confirmed_body("ads:global", "adsEnabled")),
        ports,
        Freshness::default(),
        &mut sink,
    ));
    assert!(result.is_ok_and(|value| value.is_none()));
    assert_eq!(sink.statuses(), [400]);
    assert_eq!(sink.body_count(), 1);
    assert_eq!(
        configuration.trace().last().map(String::as_str),
        Some("global:adsEnabled,action,target")
    );
    assert!(campaign.trace().is_empty());
}

/// The root retains the development capability and exact raw detector response branch.
#[test]
fn root_admin_mutation_execution_selects_camera_bundle() {
    use crate::{
        api::{
            camera_ai_mutation::CameraAiMutationAdmission,
            camera_capture_mutation::CameraCaptureRateInput,
            camera_detect_current::CameraDetectCurrentRateInput,
            camera_diagnostic_dispatch::CameraDiagnosticDispatchBody,
            camera_diagnostic_document_mutation::CameraDiagnosticRateInput,
        },
        http::camera_diagnostic_rate::CameraDiagnosticRateLimits,
    };
    let authorizer = OwnerAuthorizer::new();
    let identity = detect::verified_user();
    let ai_effects = ai::Effects::new(true);
    let document_effects = diagnostic::Effects::new(true);
    let capture_effects = diagnostic::Effects::new(true);
    let detect_effects = detect::Effects::new(true);
    let limits = CameraDiagnosticRateLimits::default();
    let partition = detect::partition();
    let partition_digest = [7, 5, 7, 5, 7, 5];
    let mut status: Status = read::status;
    let ports: RootPorts<'_, '_, '_> = OrdinaryRootAdminMutationPorts::Camera {
        diagnostics: DevelopmentCameraDiagnostics::admit(Some("development")).unwrap(),
        ports: OrdinaryAdminCameraMutationPorts {
            authorizer: &authorizer,
            user: &identity,
            limits: &limits,
            ai_admission: CameraAiMutationAdmission {
                limits: &limits,
                now_ms: 1000,
                partition,
                partition_digest,
            },
            document_rate: CameraDiagnosticRateInput {
                now_ms: 1000,
                partition,
                partition_digest,
            },
            capture_rate: CameraCaptureRateInput {
                now_ms: 1000,
                partition,
                partition_digest,
            },
            detect_rate: CameraDetectCurrentRateInput {
                now_ms: 1000,
                partition,
                partition_digest,
            },
            ai_effects: &ai_effects,
            document_effects: &document_effects,
            capture_effects: &capture_effects,
            detect_effects: &detect_effects,
            status: &mut status,
        },
    };
    let mut sink = read::Sink::default();
    let result = read::settle(execute_ordinary_root_admin_mutation_terminal(
        OrdinaryParsedDispatch::Admitted(detect::admitted(
            "/api/admin/camera-detection/detect-current-image",
        )),
        OrdinaryRuntimeEnvironment::Development,
        OrdinaryRootAdminMutationInput::Camera(detect::input(
            CameraDiagnosticDispatchBody::DiagnosticJson(detect::selected_body()),
        )),
        ports,
        Freshness::default(),
        &mut sink,
    ));
    assert!(result.is_ok_and(|value| value.is_none()));
    assert_eq!(sink.statuses, [200]);
    assert_eq!(sink.bodies, [Some(b"{\"ok\":true}\n".to_vec())]);
    assert_eq!(
        detect_effects.trace(),
        ["owner", "frame:frame-fixture", "detect:4"]
    );
}
