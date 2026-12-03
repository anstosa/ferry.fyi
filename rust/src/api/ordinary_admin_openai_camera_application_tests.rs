use std::{
    future::{Future, ready},
    pin::pin,
    sync::Mutex,
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    api::admin_openai_camera::{
        AdminOpenaiCameraDefinition, AdminOpenaiCameraStatusInputs, OpenaiCameraCachedJsonValue,
        OpenaiCameraConfiguration, OpenaiCameraPipelineState, OpenaiPhysicalLane,
    },
    contract::WsfStatus,
    http::{
        application_auth::{
            AuthDecision, AuthEffects, AuthInput, AuthMode, ValidatedJwt, authorize,
        },
        application_owner::{OwnerIdentity, OwnerIdentityEffects},
        body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
        body_policy::{BodyMeta, ContentCoding, DeclaredLength},
        buffered_response::ContentLengthPlan,
        early_policy::PeerTransport,
        ingress_dispatch::{IngressRequest, dispatch_bound},
        ordinary_ingress_policy::{
            OrdinaryApiOriginInput, OrdinaryApiRateInput, OrdinaryApiRateLimits,
        },
        ordinary_request_body::{
            OrdinaryBodyPreparation, OrdinaryCommonJsonDecoder, OrdinaryJsonDecodeFailure,
            OrdinaryParsedDispatch, prepare_ordinary_request_body,
        },
        rate_limit::IpPartition,
    },
};

const STATUS: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: Some(false),
};

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// reject codec use because every fixture request is bodyless.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected OpenAI camera codec")
    }

    /// reject codec completion because every fixture request is bodyless.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected OpenAI camera codec completion")
    }
}

struct NoParser;

impl OrdinaryCommonJsonDecoder for NoParser {
    type Decoded = ();

    /// reject JSON parsing because the camera status route consumes no body.
    fn decode(&mut self, _: &[u8]) -> Result<Self::Decoded, OrdinaryJsonDecodeFailure> {
        panic!("unexpected OpenAI camera parser")
    }
}

/// complete actual ordinary admission for one bodyless owner-admin request.
fn admitted<'request>(
    method: &'request str,
    target: &'request str,
) -> BoundOrdinaryApplicationRequest<'request, ()> {
    let ingress = dispatch_bound(IngressRequest {
        production: true,
        transport: PeerTransport::Direct { tls: true },
        method,
        target,
        authority: Some("ferry.fyi"),
        hostname: Some("ferry.fyi"),
    });
    let OrdinaryBodyPreparation::Complete(body) = prepare_ordinary_request_body(
        ingress,
        BodyMeta {
            has_body: false,
            application_json: false,
            charset: None,
            declared: DeclaredLength::Absent,
            coding: ContentCoding::Identity,
        },
        |_| -> Result<NoCodec, DecodeFailure> { panic!("unexpected codec construction") },
    ) else {
        panic!("OpenAI camera read did not select bodyless admission")
    };
    let decoded = body
        .decode(&mut NoParser)
        .unwrap_or_else(|_| panic!("bodyless OpenAI camera decoding failed"));
    let OrdinaryParsedDispatch::Admitted(request) = decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: None,
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.66").unwrap(),
                now_ms: 1_000,
                partition_digest: [6, 6, 6, 6, 6, 6],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("ordinary admission sampled status"),
        )
        .unwrap()
    else {
        panic!("OpenAI camera read did not reach the application")
    };
    request
}

/// poll one source-only future whose in-memory effects settle immediately.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("OpenAI camera fixture remained pending"),
    }
}

struct Proof;

impl AuthEffects for Proof {
    type Error = ();

    /// return one validated subject through the existing authentication boundary.
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        request: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        assert_eq!(mode, AuthMode::Required);
        ready(Ok(ValidatedJwt {
            access_token: request.authorization,
            issued_at_seconds: Some(106.0),
            subject: Some("auth0|openai-camera-owner".into()),
        }))
    }

    /// keep the inert validated token outside the revocation window.
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        assert_eq!(subject, "auth0|openai-camera-owner");
        assert_eq!(issued_at_seconds, 106.0);
        ready(Ok(false))
    }
}

/// obtain an unforgeable verified user without constructing private auth fields.
fn verified_user() -> AuthorizedUser<'static> {
    let decision = settle(authorize(
        AuthMode::Required,
        AuthInput {
            authorization: Some("openai-camera-owner-token"),
            dpop_proof: None,
            query_access_token: None,
            body_access_token: None,
            form_encoded: false,
            method: "GET",
            request_url: "https://ferry.fyi/api/admin/openai-cameras",
        },
        &mut Proof,
    ))
    .unwrap();
    let AuthDecision::User(user) = decision else {
        panic!("owner fixture did not produce a verified user")
    };
    user
}

#[derive(Clone, Copy, Debug)]
struct CacheFailure;

struct Effects {
    cache_available: bool,
    configured: bool,
    owner: bool,
    trace: Mutex<Vec<&'static str>>,
}

impl Effects {
    /// construct one isolated owner and cached-status fixture.
    const fn new(owner: bool, cache_available: bool, configured: bool) -> Self {
        Self {
            cache_available,
            configured,
            owner,
            trace: Mutex::new(Vec::new()),
        }
    }
}

impl OwnerIdentityEffects for Effects {
    type Error = ();

    /// freeze the owner-cache clock for deterministic reads.
    fn now_ms(&self) -> u64 {
        1_000
    }

    /// return only the selected token-bound identity before cached status access.
    fn user_info<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        assert_eq!(access_token, "openai-camera-owner-token");
        self.trace.lock().unwrap().push("owner");
        // select the owner or denial fixture without changing authorization policy
        let email = if self.owner {
            "ANSTOSA@gmail.com"
        } else {
            "other@example.com"
        };
        ready(Ok(OwnerIdentity {
            email: Some(email.into()),
            subject: "auth0|openai-camera-owner".into(),
        }))
    }

    /// keep compatibility lookup unreachable after authoritative user-info.
    fn user_email<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        ready(Err(()))
    }
}

impl AdminOpenaiCameraEffects for Effects {
    type CacheError = CacheFailure;

    /// return only already-validated credential-free status inputs.
    fn status_inputs(&self) -> AdminOpenaiCameraStatusInputs {
        self.trace.lock().unwrap().push("inputs");
        let configuration = if self.configured {
            OpenaiCameraConfiguration {
                enabled: true,
                configured: true,
                active: true,
                missing_configuration: Vec::new(),
                model: Some("fixture-model".into()),
                detail: "auto".into(),
            }
        } else {
            OpenaiCameraConfiguration {
                enabled: true,
                configured: false,
                active: false,
                missing_configuration: vec!["OPENAI_CAMERA_MODEL".into()],
                model: None,
                detail: "low".into(),
            }
        };
        AdminOpenaiCameraStatusInputs {
            configuration,
            prompt: "reviewed classification prompt".into(),
            prompt_version: "2026-11-26.1".into(),
            cameras: vec![AdminOpenaiCameraDefinition {
                camera_id: "9166".into(),
                terminal_id: "14".into(),
                order: 2.0,
                marker_id: "9166".into(),
                physical_lanes: vec![OpenaiPhysicalLane {
                    lane_id: "lane-1".into(),
                    section_ids: vec!["section-a".into(), "section-b".into()],
                }],
            }],
        }
    }

    /// return one inert cached document or the existing unavailable-storage branch.
    fn read_cached_state(
        &self,
    ) -> impl Future<Output = Result<OpenaiCameraPipelineState, Self::CacheError>> + Send {
        self.trace.lock().unwrap().push("cache");
        let state = OpenaiCameraPipelineState {
            fields: vec![
                ("version".into(), OpenaiCameraCachedJsonValue::Number(1.0)),
                (
                    "cameras".into(),
                    OpenaiCameraCachedJsonValue::Object(Vec::new()),
                ),
            ],
        };
        // preserve the existing cache-unavailable projection without external storage
        if self.cache_available {
            ready(Ok(state))
        } else {
            ready(Err(CacheFailure))
        }
    }
}

/// execute one selected status read through dispatcher and exact typed route owner.
fn execute(method: &'static str, effects: &Effects) -> OrdinaryAdminOpenaiCameraResponse<'static> {
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let trace = &effects.trace;
    let mut status = || {
        trace.lock().unwrap().push("status");
        STATUS
    };
    let result = settle(execute_ordinary_admin_openai_camera(
        admitted(method, "/api/admin/openai-cameras"),
        OrdinaryRuntimeEnvironment::Production,
        OrdinaryAdminOpenaiCameraPorts {
            authorizer: &authorizer,
            user: &user,
            effects,
            status: &mut status,
        },
    ))
    .expect("ordinary admin OpenAI camera wire");
    let OrdinaryAdminOpenaiCamera::Response(response) = result else {
        panic!("owner OpenAI camera read was not selected")
    };
    response
}

/// owner GET retains cached status, credential-free projection and private headers.
#[test]
fn owner_get_preserves_cached_status_and_privacy() {
    let effects = Effects::new(true, true, true);
    let response = execute("GET", &effects);
    let plan = response.plan(Freshness::default());
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "cache", "inputs", "status"]
    );
    assert_eq!(response.cache.cache_control, Some("no-store"));
    assert_eq!(response.cache.cdn_cache_control, Some("no-store"));
    assert_eq!(response.cache.surrogate_control, Some("no-store"));
    assert_eq!(response.allow_origin, None);
    assert_eq!(response.vary_append, None);
    assert_eq!(response.rate, None);
    assert_eq!(response.strict_transport_security, Some("max-age=15552000"));
    assert_eq!(plan.buffered.status, 200);
    assert_eq!(plan.content_type, Some("application/json; charset=utf-8"));
    assert_eq!(plan.robots, None);
    let body = std::str::from_utf8(response.representation()).unwrap();
    assert!(body.contains("\"active\":true"));
    assert!(body.contains("\"model\":\"fixture-model\""));
    assert!(body.contains("\"storageAvailable\":true"));
    assert!(body.contains("\"cameraId\":\"9166\""));
    assert!(!body.contains("openai-camera-owner-token"));
    assert!(!body.contains("ANSTOSA"));
}

/// implicit HEAD preserves validators and representation while suppressing body transmission.
#[test]
fn owner_head_preserves_implicit_suppression() {
    let effects = Effects::new(true, true, true);
    let response = execute("HEAD", &effects);
    let plan = response.plan(Freshness::default());
    let ContentLengthPlan::Set(length) = plan.buffered.content_length else {
        panic!("OpenAI camera HEAD omitted representation length")
    };
    assert_eq!(length, response.representation().len());
    assert!(plan.buffered.body.is_none());
    assert!(plan.buffered.etag.is_some());
    assert!(!response.representation().is_empty());
}

/// unavailable cached storage remains a successful null-state projection.
#[test]
fn cache_unavailable_preserves_success_projection() {
    let effects = Effects::new(true, false, true);
    let response = execute("GET", &effects);
    let body = std::str::from_utf8(response.representation()).unwrap();
    assert!(body.contains("\"storageAvailable\":false"));
    assert!(body.contains("\"state\":null"));
    assert!(body.contains("\"configured\":true"));
    assert_eq!(response.plan(Freshness::default()).buffered.status, 200);
}

/// existing validation output remains credential-free and does not manufacture defaults.
#[test]
fn validated_missing_configuration_is_preserved() {
    let effects = Effects::new(true, true, false);
    let response = execute("GET", &effects);
    let body = std::str::from_utf8(response.representation()).unwrap();
    assert!(body.contains("\"enabled\":true"));
    assert!(body.contains("\"configured\":false"));
    assert!(body.contains("\"active\":false"));
    assert!(body.contains("\"missingConfiguration\":[\"OPENAI_CAMERA_MODEL\"]"));
    assert!(body.contains("\"model\":null"));
    assert!(body.contains("\"detail\":\"low\""));
}

/// nonowners are rejected before cached state or status inputs are observed.
#[test]
fn owner_denial_stops_before_private_status_access() {
    let effects = Effects::new(false, true, true);
    let response = execute("GET", &effects);
    let plan = response.plan(Freshness::default());
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "status"]
    );
    assert_eq!(plan.buffered.status, 403);
    assert_eq!(plan.robots, Some("noindex, noarchive"));
    let body = std::str::from_utf8(response.representation()).unwrap();
    assert!(body.contains("Administrator access required"));
    assert!(!body.contains("reviewed classification prompt"));
    assert!(!body.contains("fixture-model"));
}

/// updates and unrelated owner routes return unchanged without status or cache effects.
#[test]
fn unregistered_update_and_unrelated_routes_return_unchanged() {
    let cases = [
        ("POST", "/api/admin/openai-cameras"),
        ("GET", "/api/admin/operations"),
    ];
    // prove absent update ownership and unrelated route ownership independently
    for (method, target) in cases {
        let effects = Effects::new(true, true, true);
        let authorizer = OwnerAuthorizer::new();
        let user = verified_user();
        let mut status = || panic!("handoff sampled status");
        let result = settle(execute_ordinary_admin_openai_camera(
            admitted(method, target),
            OrdinaryRuntimeEnvironment::Production,
            OrdinaryAdminOpenaiCameraPorts {
                authorizer: &authorizer,
                user: &user,
                effects: &effects,
                status: &mut status,
            },
        ))
        .expect("OpenAI camera handoff");
        let OrdinaryAdminOpenaiCamera::Other(request) = result else {
            panic!("OpenAI camera application consumed an unowned route")
        };
        assert_eq!(request.ingress().request().target, target);
        assert!(effects.trace.lock().unwrap().is_empty());
    }
}
