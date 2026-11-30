use std::collections::BTreeMap;

use super::*;
use crate::{
    api::ordinary_api_dispatch::resolve_ordinary_api,
    contract::{
        PUBLIC_API_OPERATIONS,
        generated_backend_operations::{BACKEND_HTTP_OPERATIONS, BackendRuntimeEnvironment},
    },
    http::{
        body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
        body_policy::{BodyMeta, ContentCoding, DeclaredLength},
        buffered_response_writer::tests::Sink,
        early_policy::PeerTransport,
        ingress_dispatch::{BoundIngress, IngressRequest, dispatch_bound},
        ordinary_ingress_policy::{
            OrdinaryApiOriginInput, OrdinaryApiRateInput, OrdinaryApiRateLimits,
        },
        ordinary_request_body::{
            OrdinaryBodyPreparation, OrdinaryCommonJsonDecoder, OrdinaryJsonDecodeFailure,
            prepare_ordinary_request_body,
        },
        rate_limit::IpPartition,
    },
};

/// Generate one normal inert path from a canonical registration template.
fn sample_path(template: &str) -> String {
    let mut output = String::new();
    let mut tail = template;
    // keep every literal alongside one inert parameter fixture
    while let Some((prefix, parameter)) = tail.split_once('{') {
        let (_, suffix) = parameter.split_once('}').expect("canonical parameter");
        output.push_str(prefix);
        output.push_str("fixture");
        tail = suffix;
    }
    output.push_str(tail);
    output
}

/// Preserve the registration environment from the generated source.
fn environment(source: BackendRuntimeEnvironment) -> OrdinaryRuntimeEnvironment {
    match source {
        BackendRuntimeEnvironment::All => OrdinaryRuntimeEnvironment::Other,
        BackendRuntimeEnvironment::Development => OrdinaryRuntimeEnvironment::Development,
        BackendRuntimeEnvironment::Production => OrdinaryRuntimeEnvironment::Production,
        BackendRuntimeEnvironment::Test => OrdinaryRuntimeEnvironment::Test,
    }
}

/// Bind one source-only normal ingress head.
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

/// Every current non-admin operation has exactly one terminal group, with paid and admin excluded.
#[test]
fn covers_exact_generated_nonadmin_operation_inventory() {
    use NonAdminOrdinaryOwner as Owner;
    let mut counts = BTreeMap::new();
    let mut paid = 0;
    // each canonical public declaration, including the two separately held paid operations
    for operation in PUBLIC_API_OPERATIONS {
        let target = sample_path(operation.path);
        let env = OrdinaryRuntimeEnvironment::Other;
        let ingress = bound(operation.method.as_str(), &target, env);
        let resolution = resolve_ordinary_api(&ingress, env);
        match select_nonadmin_ordinary_owner(&resolution) {
            NonAdminOrdinarySelection::Owner(owner) => *counts.entry(owner).or_insert(0) += 1,
            NonAdminOrdinarySelection::Paid(endpoint) => {
                assert_eq!(endpoint.id(), operation.operation_id);
                paid += 1;
            }
            _ => panic!("missing public root owner for {}", operation.operation_id),
        }
    }
    // each generated registered non-admin route, exactly once per registration
    for operation in BACKEND_HTTP_OPERATIONS.iter().filter(|operation| {
        matches!(
            operation.surface,
            "api-ota"
                | "api-ads"
                | "api-terminals"
                | "api-schedule"
                | "api-sailing-recommendations"
                | "api-features"
                | "api-tickets"
                | "api-leaderboards"
                | "api-debug-camera"
                | "api-debug"
                | "api-ios-migration"
                | "api-supporter"
        )
    }) {
        let target = sample_path(operation.path);
        let env = environment(operation.environment);
        let mut original = None;
        // every implicit HEAD must retain the same operation's owner
        for method in operation.methods {
            let ingress = bound(method, &target, env);
            let resolution = resolve_ordinary_api(&ingress, env);
            let selection = select_nonadmin_ordinary_owner(&resolution);
            if let Some(expected) = original {
                assert_eq!(selection, expected);
            } else {
                original = Some(selection);
            }
        }
        match original.expect("registered methods") {
            NonAdminOrdinarySelection::Owner(owner) => *counts.entry(owner).or_insert(0) += 1,
            NonAdminOrdinarySelection::Paid(endpoint) => {
                assert_eq!(endpoint.id(), operation.id);
                paid += 1;
            }
            _ => panic!("missing registered root owner for {}", operation.id),
        }
    }
    assert_eq!(
        counts,
        BTreeMap::from([
            (Owner::PublicRead, 13),
            (Owner::WsfCamera, 2),
            (Owner::WsfRefresh, 2),
            (Owner::OtaSchedule, 3),
            (Owner::AuthenticatedRead, 7),
            (Owner::TicketRead, 1),
            (Owner::AccountMutation, 8),
            (Owner::EnrollmentList, 1),
            (Owner::LeaderboardMutation, 11),
            (Owner::PublicAds, 3),
            (Owner::DevelopmentCamera, 6),
            (Owner::DevelopmentAlert, 1)
        ])
    );
    assert_eq!(counts.values().sum::<usize>(), 58);
    assert_eq!(paid, 3);
}

struct NoCodec;
impl BodyDecoder for NoCodec {
    /// Body-free fixtures must not invoke the codec.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("body-free test selected a codec")
    }
    /// Body-free fixtures must not invoke decoder completion.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("body-free test selected a codec")
    }
}
struct Parser;
impl OrdinaryCommonJsonDecoder for Parser {
    type Decoded = ();
    /// Body-free reads retain common parser fallthrough.
    fn decode(&mut self, _: &[u8]) -> Result<(), OrdinaryJsonDecodeFailure> {
        panic!("body-free test invoked JSON parser")
    }
}

/// Admit one actual normal GET through existing common policy with no physical effect.
fn admitted(target: &'static str) -> OrdinaryParsedDispatch<'static, ()> {
    let OrdinaryBodyPreparation::Complete(representation) = prepare_ordinary_request_body(
        bound("GET", target, OrdinaryRuntimeEnvironment::Production),
        BodyMeta {
            has_body: false,
            application_json: false,
            charset: None,
            declared: DeclaredLength::Absent,
            coding: ContentCoding::Identity,
        },
        |_| -> Result<NoCodec, DecodeFailure> { panic!("body-free test selected a codec") },
    ) else {
        panic!("body-free ordinary response must retain common parser fallthrough")
    };
    representation
        .decode(&mut Parser)
        .unwrap_or_else(|_| panic!("fixture parser must succeed"))
        .admit(
            OrdinaryApiOriginInput {
                origin_header: None,
                requested_method: None,
                requested_headers: None,
                trusted_origins: &["https://ferry.fyi"],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.117").unwrap(),
                now_ms: 117,
                partition_digest: [1; 6],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("admitted read should not sample final status"),
        )
        .unwrap()
}

/// Intake binds one terminal group without executing any handler or response writer.
#[test]
fn root_intake_preserves_selected_dispatch_for_exact_owner() {
    let mut sink = Sink::default();
    let NonAdminOrdinaryIntake::Selected(selected) = execute_nonadmin_ordinary_root_intake(
        admitted("/api/user"),
        OrdinaryRuntimeEnvironment::Production,
        || panic!("selected read status belongs to leaf"),
        &mut sink,
    )
    .unwrap() else {
        panic!("ordinary authenticated read not selected")
    };
    assert_eq!(selected.owner(), NonAdminOrdinaryOwner::AuthenticatedRead);
    assert_eq!(
        selected.environment(),
        OrdinaryRuntimeEnvironment::Production
    );
    let Err(selected) = selected.into_selected(NonAdminOrdinaryOwner::PublicRead) else {
        panic!("unselected owner consumed dispatch")
    };
    let Ok(OrdinaryParsedDispatch::Admitted(request)) =
        selected.into_selected(NonAdminOrdinaryOwner::AuthenticatedRead)
    else {
        panic!("selected owner lost original request")
    };
    assert_eq!(request.ingress().request().target, "/api/user");
    assert!(sink.events.is_empty());
}

/// Owner-admin requests remain an exact bound handoff without public handler output.
#[test]
fn root_does_not_consume_admin_owner() {
    let mut sink = Sink::default();
    let NonAdminOrdinaryIntake::Admin(selected) = execute_nonadmin_ordinary_root_intake(
        admitted("/api/admin/features"),
        OrdinaryRuntimeEnvironment::Production,
        || panic!("selected admin status belongs to leaf"),
        &mut sink,
    )
    .unwrap() else {
        panic!("admin request must remain held")
    };
    assert_eq!(
        selected.environment(),
        OrdinaryRuntimeEnvironment::Production
    );
    let OrdinaryParsedDispatch::Admitted(request) = selected.dispatch() else {
        panic!("admin handoff lost admitted request")
    };
    assert_eq!(request.ingress().request().target, "/api/admin/features");
    assert!(sink.events.is_empty());
}
