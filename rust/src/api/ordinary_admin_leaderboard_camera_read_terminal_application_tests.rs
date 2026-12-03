use std::{
    future::{Future, ready},
    pin::pin,
    sync::Mutex,
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    api::{
        admin_business_ordinary_dispatch::AdminBusinessDispatchBody,
        admin_leaderboard_moderation::{
            AdminLeaderboardDeleteResult, AdminLeaderboardHiddenResult, AdminLeaderboardMetrics,
            AdminLeaderboardQueryValue, AdminLeaderboardResetResult, AdminLeaderboardSubjectQuery,
            AdminLeaderboardSubjectRequest, AdminLeaderboardSubjectState,
        },
        admin_openai_camera::{
            AdminOpenaiCameraStatusInputs, OpenaiCameraConfiguration, OpenaiCameraPipelineState,
        },
        admin_operations_route::{AdminOperationName, AdminOperationRunResult},
    },
    contract::WsfStatus,
    http::{
        admin_typed_confirmation::AdminConfirmationComparison,
        application_auth::{
            AuthDecision, AuthEffects, AuthInput, AuthMode, ValidatedJwt, authorize,
        },
        application_owner::{OwnerIdentity, OwnerIdentityEffects},
        body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
        body_policy::{BodyMeta, ContentCoding, DeclaredLength},
        buffered_response_writer::{BufferedHeaderName, BufferedHeaderValue},
        early_policy::PeerTransport,
        ingress_dispatch::{IngressRequest, dispatch_bound},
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

const STATUS: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: Some(false),
};

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// Reject codec use because every fixture request is bodyless.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected admin leaderboard-camera codec")
    }

    /// Reject codec completion because every fixture request is bodyless.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected admin leaderboard-camera codec completion")
    }
}

struct NoParser;

impl OrdinaryCommonJsonDecoder for NoParser {
    type Decoded = ();

    /// Reject JSON parsing because every selected read is bodyless.
    fn decode(&mut self, _: &[u8]) -> Result<Self::Decoded, OrdinaryJsonDecodeFailure> {
        panic!("unexpected admin leaderboard-camera parser")
    }
}

/// Run actual bodyless parsing and ordinary policy admission without physical effects.
fn parsed(method: &'static str, target: &'static str) -> OrdinaryParsedDispatch<'static, ()> {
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
        panic!("admin leaderboard-camera read did not complete body admission")
    };
    let decoded = body
        .decode(&mut NoParser)
        .unwrap_or_else(|_| panic!("bodyless admin leaderboard-camera decoding failed"));
    decoded
        .admit(
            OrdinaryApiOriginInput {
                origin_header: (method == "OPTIONS").then_some("https://ferry.fyi"),
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.71").unwrap(),
                now_ms: 1_000,
                partition_digest: [7, 1, 7, 1, 7, 1],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("ordinary admission sampled status"),
        )
        .unwrap()
}

/// Poll one deliberately bounded in-memory application graph.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    // permit only bounded yields from existing promise observation
    for _ in 0..128 {
        // stop when the selected inert read completes
        if let Poll::Ready(value) = future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
        {
            return value;
        }
    }
    panic!("admin leaderboard-camera fixture remained pending")
}

struct RequiredAuth;

impl AuthEffects for RequiredAuth {
    type Error = ();

    /// Return one already-validated owner through the existing required-auth boundary.
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        input: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        assert_eq!(mode, AuthMode::Required);
        ready(Ok(ValidatedJwt {
            access_token: input.authorization,
            issued_at_seconds: Some(107.0),
            subject: Some("auth0|terminal-owner".into()),
        }))
    }

    /// Keep the inert owner token outside the revocation window.
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        assert_eq!(subject, "auth0|terminal-owner");
        assert_eq!(issued_at_seconds, 107.0);
        ready(Ok(false))
    }
}

/// Obtain one opaque authorized user through the existing required-auth owner.
fn authorized_user() -> AuthorizedUser<'static> {
    let decision = settle(authorize(
        AuthMode::Required,
        AuthInput {
            authorization: Some("terminal-owner-token"),
            dpop_proof: None,
            query_access_token: None,
            body_access_token: None,
            form_encoded: false,
            method: "GET",
            request_url: "https://ferry.fyi/api/admin/leaderboards/metrics",
        },
        &mut RequiredAuth,
    ))
    .unwrap();
    let AuthDecision::User(user) = decision else {
        panic!("required fixture did not produce an authorized owner")
    };
    user
}

#[derive(Clone, Copy, Debug)]
struct CacheFailure;

#[derive(Default)]
struct Effects {
    trace: Mutex<Vec<&'static str>>,
}

impl OwnerIdentityEffects for Effects {
    type Error = ();

    /// Freeze the owner-cache clock for deterministic reads.
    fn now_ms(&self) -> u64 {
        1_000
    }

    /// Return only the token-bound configured owner identity.
    fn user_info<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        assert_eq!(access_token, "terminal-owner-token");
        self.trace.lock().unwrap().push("owner");
        ready(Ok(OwnerIdentity {
            email: Some("ANSTOSA@gmail.com".into()),
            subject: "auth0|terminal-owner".into(),
        }))
    }

    /// Keep compatibility identity lookup unreachable after authoritative user-info.
    fn user_email<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        ready(Err(()))
    }
}

impl AdminConfirmationComparison for Effects {
    /// Reject confirmation because this terminal executes reads only.
    fn timing_safe_equal(&self, _: &[u8], _: &[u8]) -> bool {
        panic!("unexpected admin read confirmation")
    }
}

impl AdminLeaderboardModerationEffects for Effects {
    type ServiceError = ();

    /// Return inert aggregate metrics after owner authorization.
    fn leaderboard_metrics(
        &self,
    ) -> impl Future<Output = Result<AdminLeaderboardMetrics, Self::ServiceError>> + Send {
        self.trace.lock().unwrap().push("metrics");
        ready(Ok(AdminLeaderboardMetrics {
            opted_out_profiles: 1.0,
            participants: 4.0,
            terminal_checkins: 7.0,
            vessel_checkins: 2.0,
        }))
    }

    /// Return one bounded empty subject state after existing query validation.
    fn leaderboard_subject_state<'effect>(
        &'effect self,
        request: AdminLeaderboardSubjectRequest<'effect>,
    ) -> impl Future<Output = Result<AdminLeaderboardSubjectState, Self::ServiceError>> + Send + 'effect
    {
        assert_eq!(request.subject, "auth0|target");
        assert_eq!(request.limit, Some(5.0));
        assert_eq!(request.offset, Some(2.0));
        self.trace.lock().unwrap().push("subject");
        ready(Ok(AdminLeaderboardSubjectState {
            checkins: Vec::new(),
            checkins_total: 0.0,
            profile: None,
            terminal_presence: Vec::new(),
        }))
    }

    /// Keep check-in deletion unreachable from the read terminal.
    fn delete_leaderboard_checkin<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<AdminLeaderboardDeleteResult, Self::ServiceError>> + Send + 'effect
    {
        ready(Err(()))
    }

    /// Keep profile exclusion unreachable from the read terminal.
    fn set_leaderboard_profile_hidden<'effect>(
        &'effect self,
        _: &'effect str,
        _: bool,
    ) -> impl Future<Output = Result<AdminLeaderboardHiddenResult, Self::ServiceError>> + Send + 'effect
    {
        ready(Err(()))
    }

    /// Keep subject reset unreachable from the read terminal.
    fn reset_leaderboard_profile<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<AdminLeaderboardResetResult, Self::ServiceError>> + Send + 'effect
    {
        ready(Err(()))
    }

    /// Reject operation membership because rebuild is outside this read terminal.
    fn is_admin_operation_name(&self, _: AdminOperationName) -> bool {
        false
    }

    /// Keep operation execution unreachable from the read terminal.
    fn run_admin_operation(
        &self,
        _: AdminOperationName,
    ) -> impl Future<Output = Result<AdminOperationRunResult, Self::ServiceError>> + Send {
        ready(Err(()))
    }
}

impl AdminOpenaiCameraEffects for Effects {
    type CacheError = CacheFailure;

    /// Return only credential-free static camera status inputs.
    fn status_inputs(&self) -> AdminOpenaiCameraStatusInputs {
        self.trace.lock().unwrap().push("camera-inputs");
        AdminOpenaiCameraStatusInputs {
            configuration: OpenaiCameraConfiguration {
                enabled: true,
                configured: true,
                active: true,
                missing_configuration: Vec::new(),
                model: Some("fixture-model".into()),
                detail: "auto".into(),
            },
            prompt: "reviewed classification prompt".into(),
            prompt_version: "2026-11-26.1".into(),
            cameras: Vec::new(),
        }
    }

    /// Return one inert cached state without provider or storage access.
    fn read_cached_state(
        &self,
    ) -> impl Future<Output = Result<OpenaiCameraPipelineState, Self::CacheError>> + Send {
        self.trace.lock().unwrap().push("camera-cache");
        ready(Ok(OpenaiCameraPipelineState { fields: Vec::new() }))
    }
}

#[derive(Default)]
struct Sink {
    fail_status: bool,
    statuses: Vec<u16>,
    headers: Vec<BufferedHeaderName>,
    bodies: Vec<Option<Vec<u8>>>,
}

impl BufferedResponseSink for Sink {
    type Error = &'static str;

    /// Retain final status selection or inject one output-only refusal.
    fn status(&mut self, status: u16) -> Result<(), Self::Error> {
        // fail before recording any physical response operation
        if self.fail_status {
            return Err("sink failure");
        }
        self.statuses.push(status);
        Ok(())
    }

    /// Retain only typed set-header ownership.
    fn set(
        &mut self,
        name: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        self.headers.push(name);
        Ok(())
    }

    /// Retain only typed append-header ownership.
    fn append(
        &mut self,
        name: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        self.headers.push(name);
        Ok(())
    }

    /// Accept the existing Vary append without formatting a header.
    fn vary(&mut self, _: &str) -> Result<(), Self::Error> {
        Ok(())
    }

    /// Accept existing removal ownership without a physical response.
    fn remove(&mut self, _: BufferedHeaderName) -> Result<(), Self::Error> {
        Ok(())
    }

    /// Copy final representation bytes instead of transmitting them.
    fn end(&mut self, body: Option<&[u8]>) -> Result<(), Self::Error> {
        self.bodies.push(body.map(<[u8]>::to_vec));
        Ok(())
    }
}

/// Construct exact decoded pagination for the existing subject read.
fn subject_input() -> AdminBusinessDispatchInput {
    AdminBusinessDispatchInput {
        body: AdminBusinessDispatchBody::None,
        leaderboard_subject_query: AdminLeaderboardSubjectQuery {
            limit: AdminLeaderboardQueryValue::String("5".into()),
            offset: AdminLeaderboardQueryValue::String("2".into()),
        },
    }
}

/// Execute one terminal fixture with shared inert effects and no physical output.
fn execute(
    dispatch: OrdinaryParsedDispatch<'static, ()>,
    leaderboard_input: AdminBusinessDispatchInput,
    effects: &Effects,
    sink: &mut Sink,
) -> Result<Option<OrdinaryParsedDispatch<'static, ()>>, OrdinaryTerminalError<&'static str>> {
    let user = authorized_user();
    let authorizer = OwnerAuthorizer::new();
    let trace = &effects.trace;
    let mut status = || {
        trace.lock().unwrap().push("status");
        STATUS
    };
    settle(execute_ordinary_admin_leaderboard_camera_read_terminal(
        dispatch,
        OrdinaryRuntimeEnvironment::Production,
        leaderboard_input,
        OrdinaryAdminLeaderboardCameraReadTerminalPorts {
            authorizer: &authorizer,
            user: &user,
            leaderboard_effects: effects,
            camera_effects: effects,
            status: &mut status,
        },
        Freshness::default(),
        sink,
    ))
}

/// Metrics GET selects only the leaderboard owner and writes once.
#[test]
fn leaderboard_metrics_executes_exact_owner() {
    let effects = Effects::default();
    let mut sink = Sink::default();
    let remaining = execute(
        parsed("GET", "/api/admin/leaderboards/metrics"),
        AdminBusinessDispatchInput::without_body(),
        &effects,
        &mut sink,
    )
    .unwrap();

    assert!(remaining.is_none());
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "metrics", "status"]
    );
    assert_eq!(sink.statuses, [200]);
    assert!(String::from_utf8_lossy(sink.bodies[0].as_deref().unwrap()).contains("participants"));
}

/// Subject GET retains caller-decoded pagination through the exact leaderboard owner.
#[test]
fn leaderboard_subject_executes_with_exact_query() {
    let effects = Effects::default();
    let mut sink = Sink::default();
    let remaining = execute(
        parsed(
            "GET",
            "/api/admin/leaderboards/subjects/auth0%7Ctarget?limit=5&offset=2",
        ),
        subject_input(),
        &effects,
        &mut sink,
    )
    .unwrap();

    assert!(remaining.is_none());
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "subject", "status"]
    );
    assert_eq!(sink.statuses, [200]);
    assert_eq!(sink.bodies.len(), 1);
}

/// Camera GET selects only the cached credential-free status owner and writes once.
#[test]
fn openai_camera_executes_exact_owner() {
    let effects = Effects::default();
    let mut sink = Sink::default();
    let remaining = execute(
        parsed("GET", "/api/admin/openai-cameras"),
        AdminBusinessDispatchInput::without_body(),
        &effects,
        &mut sink,
    )
    .unwrap();

    assert!(remaining.is_none());
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "camera-cache", "camera-inputs", "status"]
    );
    assert_eq!(sink.statuses, [200]);
    let body = String::from_utf8_lossy(sink.bodies[0].as_deref().unwrap());
    assert!(body.contains("fixture-model"));
    assert!(!body.contains("terminal-owner-token"));
}

/// Unrelated admitted and held-preflight dispatches retain their original owners.
#[test]
fn unrelated_and_preflight_are_preserved() {
    // exercise one existing mutation and one parser-held preflight independently
    for (method, target) in [
        ("PUT", "/api/admin/features/leaderboards"),
        ("OPTIONS", "/api/admin/openai-cameras"),
    ] {
        let effects = Effects::default();
        let mut sink = Sink::default();
        let remaining = execute(
            parsed(method, target),
            AdminBusinessDispatchInput::without_body(),
            &effects,
            &mut sink,
        )
        .unwrap()
        .expect("unselected admin read disappeared");

        // retain either exact admitted mutation ownership or the held preflight variant
        match remaining {
            OrdinaryParsedDispatch::Admitted(request) => {
                assert_eq!(request.ingress().request().target, target);
            }
            OrdinaryParsedDispatch::PreflightHeld { .. } => assert_eq!(method, "OPTIONS"),
            OrdinaryParsedDispatch::Terminal { .. }
            | OrdinaryParsedDispatch::InconsistentSelection(_) => {
                panic!("unselected admin read changed ownership")
            }
        }
        assert!(effects.trace.lock().unwrap().is_empty());
        assert!(sink.statuses.is_empty());
    }
}

/// A held sink refusal returns through the common output error without owner fallback.
#[test]
fn sink_error_is_typed() {
    let effects = Effects::default();
    let mut sink = Sink {
        fail_status: true,
        ..Sink::default()
    };
    let error = match execute(
        parsed("GET", "/api/admin/leaderboards/metrics"),
        AdminBusinessDispatchInput::without_body(),
        &effects,
        &mut sink,
    ) {
        Ok(_) => panic!("sink refusal unexpectedly succeeded"),
        Err(error) => error,
    };

    assert!(matches!(
        error,
        OrdinaryTerminalError::Output("sink failure")
    ));
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "metrics", "status"]
    );
    assert!(sink.statuses.is_empty());
    assert!(sink.bodies.is_empty());
}
