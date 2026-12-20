//! Exercise every generated development-camera method through the canonical resolver.

use std::{
    future::{Future, ready},
    pin::pin,
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    contract::generated_backend_operations::BACKEND_HTTP_OPERATIONS,
    http::{
        early_policy::PeerTransport,
        ingress_dispatch::{BoundIngress, IngressRequest, dispatch_bound},
        rate_limit::IpPartition,
    },
};

/// Construct one normal development ingress head.
fn bound<'request>(method: &'request str, target: &'request str) -> BoundIngress<'request> {
    dispatch_bound(IngressRequest {
        production: false,
        transport: PeerTransport::Direct { tls: true },
        method,
        target,
        authority: Some("ferry.fyi"),
        hostname: None,
    })
}

/// Substitute inert opaque identities for every generated path parameter.
fn sample_path(template: &str) -> String {
    let mut sample = String::new();
    let mut remaining = template;
    // replace each canonical parameter without changing its surrounding literals
    while let Some((prefix, parameter)) = remaining.split_once('{') {
        let (_, suffix) = parameter.split_once('}').expect("canonical parameter");
        sample.push_str(prefix);
        sample.push_str("fixture");
        remaining = suffix;
    }
    sample.push_str(remaining);
    sample
}

/// Supply the exact decoded body family selected before each registered handler.
fn input_for(operation_id: &str) -> CameraDiagnosticDispatchInput<'static> {
    let body = match operation_id {
        AI_CROP_PREVIEW | AI_RESET => {
            CameraDiagnosticDispatchBody::AdminConfirmation(AdminTypedConfirmationBody::Other)
        }
        SAVE_ANNOTATIONS | SAVE_LABELS | START_CAPTURE | DETECT_CURRENT => {
            CameraDiagnosticDispatchBody::DiagnosticJson(CameraDiagnosticJsonValue::Null)
        }
        _ => CameraDiagnosticDispatchBody::None,
    };
    CameraDiagnosticDispatchInput { body, query: &[] }
}

/// Map each operation identity to the owner that already implements it.
fn expected_family(operation_id: &str) -> CameraDiagnosticRouteFamily {
    match operation_id {
        PUBLIC_ANNOTATIONS | PUBLIC_OVERRIDES | PUBLIC_BENCHMARK | PUBLIC_LABELS
        | PUBLIC_CAPTURES | PUBLIC_FRAME => CameraDiagnosticRouteFamily::PublicRead,
        OWNER_ANNOTATIONS | OWNER_OVERRIDES | OWNER_BENCHMARK | OWNER_LABELS | OWNER_CAPTURES
        | OWNER_FRAME => CameraDiagnosticRouteFamily::OwnerRead,
        AI_STATUS | AI_RUN | AI_ARTIFACT => CameraDiagnosticRouteFamily::AiRead,
        AI_CROP_PREVIEW | AI_START_RUN | AI_RESET => CameraDiagnosticRouteFamily::AiMutation,
        AI_TRIAL_REVIEWS | AI_SAVE_TRIAL_REVIEW => CameraDiagnosticRouteFamily::TrialReview,
        SAVE_ANNOTATIONS | SAVE_LABELS => CameraDiagnosticRouteFamily::DocumentMutation,
        START_CAPTURE | STOP_CAPTURE | IMPORT_CAPTURE | DELETE_CAPTURE => {
            CameraDiagnosticRouteFamily::CaptureMutation
        }
        DETECT_CURRENT => CameraDiagnosticRouteFamily::DetectCurrent,
        _ => panic!("unexpected camera operation {operation_id}"),
    }
}

/// Resolve one operation using the same ordinary route index used by the application.
fn resolve<'head, 'request>(
    ingress: &'head BoundIngress<'request>,
) -> OrdinaryApiResolution<'head, 'request> {
    super::super::ordinary_api_dispatch::resolve_ordinary_api(
        ingress,
        super::super::ordinary_api_dispatch::OrdinaryRuntimeEnvironment::Development,
    )
}

// every declared method reaches exactly one existing camera handler family
#[test]
fn covers_every_generated_camera_method() {
    let environment = DevelopmentCameraDiagnostics::admit(Some("development")).unwrap();
    let mut methods = 0;
    // exercise GET and HEAD independently because their transmitted response variants differ
    for operation in BACKEND_HTTP_OPERATIONS.iter().filter(|operation| {
        matches!(
            operation.surface,
            "api-debug-camera" | "api-admin-camera-ai" | "api-admin-camera-debug"
        )
    }) {
        let target = sample_path(operation.path);
        // cover every concrete method in the generated declaration
        for method in operation.methods {
            methods += 1;
            let ingress = bound(method, &target);
            let resolution = resolve(&ingress);
            let CameraDiagnosticDispatch::Route(route) =
                dispatch_camera_diagnostic(&resolution, environment, input_for(operation.id))
            else {
                panic!("{} {target} did not dispatch", method);
            };
            assert_eq!(route.operation().id, operation.id);
            assert_eq!(route.family(), expected_family(operation.id));
            match (&route, *method) {
                (CameraDiagnosticRoute::OwnerRead(route), "HEAD") => {
                    assert_eq!(route.method(), CameraDiagnosticWireMethod::Head);
                }
                (CameraDiagnosticRoute::AiRead(route), "HEAD") => {
                    assert_eq!(route.method(), CameraAiReadMethod::Head);
                }
                // trial reads suppress the body only for HEAD
                (CameraDiagnosticRoute::TrialReview(route), "HEAD") => {
                    assert_eq!(route.method(), CameraAiReadMethod::Head);
                }
                // the trial POST never enters the paid mutation family
                (CameraDiagnosticRoute::TrialReview(route), "POST") => {
                    assert_eq!(route.method(), CameraAiReadMethod::Post);
                }
                _ => {}
            }
        }
    }
    assert_eq!(methods, 37);
}

// actual component decoding precedes typed AI handler selection
#[test]
fn decodes_ai_identifiers_with_the_ordinary_route_decoder() {
    let environment = DevelopmentCameraDiagnostics::admit(Some("development")).unwrap();
    let ingress = bound(
        "GET",
        "/api/admin/camera-detection/ai/runs/run%20fixture/artifacts/artifact%2Ffixture",
    );
    let resolution = resolve(&ingress);
    let CameraDiagnosticDispatch::Route(CameraDiagnosticRoute::AiRead(route)) =
        dispatch_camera_diagnostic(
            &resolution,
            environment,
            CameraDiagnosticDispatchInput::without_body(),
        )
    else {
        panic!("missing AI artifact dispatch");
    };
    match route.request {
        OwnedCameraAiRead::Artifact {
            run_id,
            artifact_id,
        } => {
            assert_eq!(run_id, "run fixture");
            assert_eq!(artifact_id, "artifact/fixture");
        }
        _ => panic!("wrong AI read variant"),
    }
}

// invalid encoded components remain owned by the ordinary error boundary
#[test]
fn malformed_parameter_is_a_nonterminal_handoff() {
    let environment = DevelopmentCameraDiagnostics::admit(Some("development")).unwrap();
    let ingress = bound(
        "POST",
        "/api/admin/camera-detection/capture-runs/session%ZZ/stop",
    );
    let resolution = resolve(&ingress);
    assert!(matches!(
        dispatch_camera_diagnostic(
            &resolution,
            environment,
            CameraDiagnosticDispatchInput::without_body(),
        ),
        CameraDiagnosticDispatch::Handoff(CameraDiagnosticDispatchHandoff::RouteParameters(
            RouteParameterDecodeError::InvalidEscape
        ))
    ));
}

// the mounted public GET-only guard stays ahead of the dispatcher
#[test]
fn public_head_returns_to_the_outer_guard() {
    let environment = DevelopmentCameraDiagnostics::admit(Some("development")).unwrap();
    let ingress = bound("HEAD", "/api/debug/camera-detection/camera-benchmark.json");
    let resolution = resolve(&ingress);
    assert!(matches!(
        dispatch_camera_diagnostic(
            &resolution,
            environment,
            CameraDiagnosticDispatchInput::without_body(),
        ),
        CameraDiagnosticDispatch::Handoff(CameraDiagnosticDispatchHandoff::OrdinaryMiddleware)
    ));
}

// missing decoded bodies do not manufacture a route-local response
#[test]
fn missing_body_returns_to_the_common_decoder() {
    let environment = DevelopmentCameraDiagnostics::admit(Some("development")).unwrap();
    let ingress = bound("POST", "/api/admin/camera-detection/save-annotations");
    let resolution = resolve(&ingress);
    assert!(matches!(
        dispatch_camera_diagnostic(
            &resolution,
            environment,
            CameraDiagnosticDispatchInput::without_body(),
        ),
        CameraDiagnosticDispatch::Handoff(CameraDiagnosticDispatchHandoff::BodyDecoder(
            CameraDiagnosticBodyProfile::DiagnosticJson
        ))
    ));
}

struct ReadEffects;

impl CameraDiagnosticReadEffects for ReadEffects {
    type Error = ();

    /// Return inert raw repository bytes.
    fn read_document(
        &self,
        _document: CameraDiagnosticDocument,
    ) -> impl Future<Output = Result<Vec<u8>, Self::Error>> + Send {
        ready(Ok(b"{\"schemaVersion\":2}\n".to_vec()))
    }

    /// Keep the unused capture listing empty.
    fn list_capture_runs(
        &self,
    ) -> impl Future<
        Output = Result<
            Vec<super::super::camera_diagnostic_reads::CameraCaptureRunSummary>,
            Self::Error,
        >,
    > + Send {
        ready(Ok(Vec::new()))
    }

    /// Keep the unused frame lookup absent.
    fn read_benchmark_frame<'effect>(
        &'effect self,
        _filename: &'effect str,
    ) -> impl Future<
        Output = Result<
            Option<super::super::camera_diagnostic_reads::CameraDiagnosticFrame>,
            Self::Error,
        >,
    > + Send
    + 'effect {
        ready(Ok(None))
    }
}

/// Poll one fixture future that contains no asynchronous I/O.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("unexpected pending fixture effect"),
    }
}

// a selected public route executes the real raw handler and shared limiter
#[test]
fn public_dispatch_executes_existing_handler() {
    let environment = DevelopmentCameraDiagnostics::admit(Some("development")).unwrap();
    let ingress = bound(
        "GET",
        "/api/debug/camera-detection/camera-detection-areas.json",
    );
    let resolution = resolve(&ingress);
    let CameraDiagnosticDispatch::Route(CameraDiagnosticRoute::PublicRead(route)) =
        dispatch_camera_diagnostic(
            &resolution,
            environment,
            CameraDiagnosticDispatchInput::without_body(),
        )
    else {
        panic!("missing public read dispatch");
    };
    let limits = CameraDiagnosticRateLimits::default();
    let response = settle(route.execute(
        CameraDiagnosticReadRate {
            limits: &limits,
            partition: IpPartition::from_trusted_text("127.0.0.1").unwrap(),
            now_ms: 1_000,
            partition_digest: [1; 6],
        },
        &ReadEffects,
    ))
    .unwrap();
    assert_eq!(response.metadata.status, 200);
    assert_eq!(response.representation(), b"{\"schemaVersion\":2}\n");
}
