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
        admin_notification_policy::{
            AdminNotificationPreview, AdminNotificationPreviewInput, NotificationDashboard,
            NotificationPolicy,
        },
    },
    http::{
        admin_typed_confirmation::{
            AdminConfirmationComparison, AdminConfirmationJsonValue, AdminTypedConfirmationBody,
        },
        application_auth::{
            AuthDecision, AuthEffects, AuthInput, AuthMode, ValidatedJwt, authorize,
        },
        application_owner::{OwnerIdentity, OwnerIdentityEffects},
        body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
        body_policy::{BodyMeta, ContentCoding, DeclaredLength},
        buffered_response_writer::{BufferedHeaderName, BufferedHeaderValue, BufferedResponseSink},
        early_policy::PeerTransport,
        framed_request_body::RequestBodyFrame,
        freshness::Freshness,
        ingress_dispatch::{IngressRequest, dispatch_bound},
        ordinary_ingress_policy::{
            OrdinaryApiLimitOverrides, OrdinaryApiOriginInput, OrdinaryApiRateInput,
            OrdinaryApiRateLimits,
        },
        ordinary_request_body::{
            BoundOrdinaryApplicationRequest, BoundOrdinaryDecoded, OrdinaryBodyPreparation,
            OrdinaryCommonJsonDecoder, OrdinaryJsonDecodeFailure, OrdinaryParsedDispatch,
            prepare_ordinary_request_body,
        },
        rate_limit::IpPartition,
    },
};

const BODY: &[u8] = br#"{"decoded":"outside-application"}"#;
const STATUS: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: Some(false),
};

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// reject codec use because fixture bodies use identity transfer.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected notification policy codec")
    }

    /// reject codec completion because fixture bodies use identity transfer.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected notification policy codec completion")
    }
}

struct Parser;

impl OrdinaryCommonJsonDecoder for Parser {
    type Decoded = ();

    /// observe framed bytes while typed confirmation remains separately decoded.
    fn decode(&mut self, bytes: &[u8]) -> Result<Self::Decoded, OrdinaryJsonDecodeFailure> {
        assert_eq!(bytes, BODY);
        Ok(())
    }
}

/// complete actual POST framing, common parsing and ordinary admission.
fn decoded_post(target: &'static str) -> BoundOrdinaryDecoded<'static, ()> {
    let ingress = dispatch_bound(IngressRequest {
        production: true,
        transport: PeerTransport::Direct { tls: true },
        method: "POST",
        target,
        authority: Some("ferry.fyi"),
        hostname: Some("ferry.fyi"),
    });
    let OrdinaryBodyPreparation::Read(mut reader) = prepare_ordinary_request_body(
        ingress,
        BodyMeta {
            has_body: true,
            application_json: true,
            charset: None,
            declared: DeclaredLength::Decimal(BODY.len() as u64),
            coding: ContentCoding::Identity,
        },
        |_| -> Result<NoCodec, DecodeFailure> { panic!("unexpected codec construction") },
    ) else {
        panic!("notification policy body was not admitted")
    };
    reader.frame(RequestBodyFrame::Data(BODY)).unwrap();
    let representation = reader
        .end()
        .unwrap_or_else(|_| panic!("notification policy framing failed"));
    representation
        .decode(&mut Parser)
        .unwrap_or_else(|_| panic!("notification policy parsing failed"))
}

/// complete actual POST framing and ordinary admission.
fn admitted_post(target: &'static str) -> BoundOrdinaryApplicationRequest<'static, ()> {
    finish_admission(decoded_post(target))
}

/// apply real origin and ordinary rate admission to one parsed request.
fn finish_admission(
    decoded: BoundOrdinaryDecoded<'static, ()>,
) -> BoundOrdinaryApplicationRequest<'static, ()> {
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
                partition_digest: [6; 6],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("ordinary admission sampled status"),
        )
        .unwrap()
    else {
        panic!("notification policy request did not reach the application")
    };
    request
}

/// retain one bodyless decoded request before ordinary admission.
fn bodyless_decoded(
    method: &'static str,
    target: &'static str,
) -> BoundOrdinaryDecoded<'static, ()> {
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
        panic!("bodyless notification request did not complete parsing")
    };
    body.decode(&mut Parser)
        .unwrap_or_else(|_| panic!("bodyless notification parsing failed"))
}

/// produce one actual preflight parser outcome without entering an application.
fn preflight(target: &'static str) -> OrdinaryParsedDispatch<'static, ()> {
    bodyless_decoded("OPTIONS", target)
        .admit(
            OrdinaryApiOriginInput {
                origin_header: Some("https://ferry.fyi"),
                requested_method: None,
                requested_headers: None,
                trusted_origins: &[],
            },
            OrdinaryApiRateInput {
                partition: IpPartition::from_trusted_text("192.0.2.66").unwrap(),
                now_ms: 1_000,
                partition_digest: [6; 6],
            },
            &OrdinaryApiRateLimits::default(),
            || STATUS,
        )
        .unwrap()
}

/// produce the accepted second-request ordinary quota terminal.
fn quota_terminal() -> OrdinaryParsedDispatch<'static, ()> {
    let limits = OrdinaryApiRateLimits::new(OrdinaryApiLimitOverrides {
        ad_measurement: Some("1"),
        ..Default::default()
    });
    let origin = OrdinaryApiOriginInput {
        origin_header: Some("https://ferry.fyi"),
        requested_method: None,
        requested_headers: None,
        trusted_origins: &[],
    };
    let rate = || OrdinaryApiRateInput {
        partition: IpPartition::from_trusted_text("192.0.2.10").unwrap(),
        now_ms: 1_000,
        partition_digest: [0; 6],
    };
    let first = decoded_post("/api/ads/exposures")
        .admit(origin, rate(), &limits, || STATUS)
        .unwrap();
    assert!(matches!(first, OrdinaryParsedDispatch::Admitted(_)));
    decoded_post("/api/ads/exposures")
        .admit(origin, rate(), &limits, || STATUS)
        .unwrap()
}

/// poll one source-only future whose in-memory ports settle immediately.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("notification policy fixture remained pending"),
    }
}

struct Proof;

impl AuthEffects for Proof {
    type Error = ();

    /// return one validated subject through the existing authentication boundary.
    fn validate<'request>(
        &mut self,
        _: AuthMode,
        request: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        ready(Ok(ValidatedJwt {
            access_token: request.authorization,
            issued_at_seconds: Some(106.0),
            subject: Some("auth0|notification-policy".into()),
        }))
    }

    /// keep the inert validated token outside the revocation window.
    fn revoked(
        &mut self,
        _: &str,
        _: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        ready(Ok(false))
    }
}

/// obtain an unforgeable verified user without constructing private auth fields.
fn verified_user() -> AuthorizedUser<'static> {
    let decision = settle(authorize(
        AuthMode::Required,
        AuthInput {
            authorization: Some("owner-notification-policy-token"),
            dpop_proof: None,
            query_access_token: None,
            body_access_token: None,
            form_encoded: false,
            method: "POST",
            request_url: "https://ferry.fyi/api/admin/notifications/pause",
        },
        &mut Proof,
    ))
    .unwrap();
    let AuthDecision::User(user) = decision else {
        panic!("owner fixture did not produce a verified user")
    };
    user
}

struct Effects {
    owner: bool,
    trace: Mutex<Vec<String>>,
}

impl Effects {
    /// construct one isolated in-memory policy fixture.
    const fn new(owner: bool) -> Self {
        Self {
            owner,
            trace: Mutex::new(Vec::new()),
        }
    }
}

impl OwnerIdentityEffects for Effects {
    type Error = ();

    /// freeze the owner-cache clock for deterministic policy updates.
    fn now_ms(&self) -> u64 {
        1_000
    }

    /// return only the selected token-bound identity before policy persistence.
    fn user_info<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        assert_eq!(access_token, "owner-notification-policy-token");
        self.trace.lock().unwrap().push("owner".into());
        // select the fixture identity without replacing owner policy
        let email = if self.owner {
            "ANSTOSA@gmail.com"
        } else {
            "other@example.com"
        };
        ready(Ok(OwnerIdentity {
            email: Some(email.into()),
            subject: "auth0|notification-policy".into(),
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

impl AdminConfirmationComparison for Effects {
    /// compare only inert policy phrases through the existing confirmation port.
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool {
        self.trace.lock().unwrap().push("confirm".into());
        provided == expected
    }
}

impl AdminNotificationPolicyEffects for Effects {
    type ServiceError = ();

    /// keep aggregate dashboard reads unreachable from this mutation application.
    fn notification_dashboard(
        &self,
    ) -> impl Future<Output = Result<NotificationDashboard, Self::ServiceError>> + Send {
        self.trace.lock().unwrap().push("dashboard".into());
        ready(Err(()))
    }

    /// retain only the fixed policy state without database access.
    fn set_notifications_paused(
        &self,
        paused: bool,
    ) -> impl Future<Output = Result<NotificationPolicy, Self::ServiceError>> + Send {
        self.trace.lock().unwrap().push(format!("policy:{paused}"));
        ready(Ok(NotificationPolicy { paused }))
    }

    /// keep recipient previews unreachable from this policy-update application.
    fn preview_notification(
        &self,
        _: AdminNotificationPreviewInput,
    ) -> impl Future<Output = Result<AdminNotificationPreview, Self::ServiceError>> + Send {
        self.trace.lock().unwrap().push("preview".into());
        ready(Err(()))
    }
}

/// construct one exact route-owned policy confirmation.
fn confirmation(action: &str) -> AdminTypedConfirmationBody {
    let target = "notification-policy:global";
    AdminTypedConfirmationBody::Object(vec![
        (
            "action".into(),
            AdminConfirmationJsonValue::String(action.into()),
        ),
        (
            "confirmation".into(),
            AdminConfirmationJsonValue::String(format!("CONFIRM {action} {target}")),
        ),
        (
            "target".into(),
            AdminConfirmationJsonValue::String(target.into()),
        ),
    ])
}

/// construct one decoded admin-business input without a subject query.
fn input(body: AdminTypedConfirmationBody) -> AdminBusinessDispatchInput {
    AdminBusinessDispatchInput {
        body: AdminBusinessDispatchBody::AdminConfirmation(body),
        ..AdminBusinessDispatchInput::without_body()
    }
}

/// build one unique non-clone sidecar for custody assertions.
fn custody_input(marker: &str) -> AdminBusinessDispatchInput {
    input(AdminTypedConfirmationBody::Object(vec![(
        "custody".into(),
        AdminConfirmationJsonValue::String(marker.into()),
    )]))
}

/// consume and verify one preserved custody marker.
fn assert_custody(input: AdminBusinessDispatchInput, expected: &str) {
    let AdminBusinessDispatchBody::AdminConfirmation(AdminTypedConfirmationBody::Object(fields)) =
        input.body
    else {
        panic!("notification handoff changed its input profile")
    };
    let [(key, value)] = fields.as_slice() else {
        panic!("notification handoff changed its custody field count")
    };
    assert_eq!(key, "custody");
    assert!(*value == AdminConfirmationJsonValue::String(expected.into()));
}

/// refuse the first physical output operation and reject any replay.
struct RejectOutput {
    status_calls: usize,
}

impl BufferedResponseSink for RejectOutput {
    type Error = &'static str;

    /// fail the first output attempt exactly once.
    fn status(&mut self, _: u16) -> Result<(), Self::Error> {
        self.status_calls += 1;
        Err("sink refusal")
    }

    /// reject a field write after the terminal status refusal.
    fn set(
        &mut self,
        _: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        panic!("field write followed rejected status")
    }

    /// reject a field append after the terminal status refusal.
    fn append(
        &mut self,
        _: BufferedHeaderName,
        _: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error> {
        panic!("field append followed rejected status")
    }

    /// reject a variance write after the terminal status refusal.
    fn vary(&mut self, _: &str) -> Result<(), Self::Error> {
        panic!("variance write followed rejected status")
    }

    /// reject entity removal after the terminal status refusal.
    fn remove(&mut self, _: BufferedHeaderName) -> Result<(), Self::Error> {
        panic!("entity removal followed rejected status")
    }

    /// reject body completion after the terminal status refusal.
    fn end(&mut self, _: Option<&[u8]>) -> Result<(), Self::Error> {
        panic!("body write followed rejected status")
    }
}

/// execute one selected policy update through dispatch and its existing owner.
fn execute(
    target: &'static str,
    body: AdminTypedConfirmationBody,
    effects: &Effects,
) -> OrdinaryAdminNotificationPolicyMutationResponse<'static> {
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let status_trace = &effects.trace;
    let result = settle(execute_ordinary_admin_notification_policy_mutation(
        admitted_post(target),
        OrdinaryRuntimeEnvironment::Production,
        input(body),
        OrdinaryAdminNotificationPolicyMutationPorts {
            authorizer: &authorizer,
            user: &user,
            effects,
            status: || {
                status_trace.lock().unwrap().push("status".into());
                WsfStatus {
                    core_ready: Some(true),
                    offline: false,
                    warming: Some(false),
                }
            },
        },
    ))
    .expect("ordinary notification policy mutation");
    let OrdinaryAdminNotificationPolicyMutation::Response(response) = result else {
        panic!("notification policy mutation was not selected")
    };
    response
}

/// pause preserves typed confirmation, fixed state and exact buffered sender metadata.
#[test]
fn pause_executes_existing_policy_owner() {
    let effects = Effects::new(true);
    let response = execute(
        "/api/admin/notifications/pause",
        confirmation("pause-notifications"),
        &effects,
    );
    let plan = response.plan(Freshness::default());
    assert_eq!(
        response.kind,
        OrdinaryAdminNotificationPolicyMutationKind::Pause
    );
    assert_eq!(response.method, AdminBusinessMethod::Post);
    assert_eq!(response.cache.cache_control, Some("no-store"));
    assert_eq!(plan.buffered.status, 200);
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "confirm", "policy:true", "status"]
    );
    let body = std::str::from_utf8(response.representation()).unwrap();
    assert!(body.contains("\"paused\":true"));
}

/// resume passes only the fixed false state to the existing persistence port.
#[test]
fn resume_executes_existing_policy_owner() {
    let effects = Effects::new(true);
    let response = execute(
        "/api/admin/notifications/resume",
        confirmation("resume-notifications"),
        &effects,
    );
    assert_eq!(
        response.kind,
        OrdinaryAdminNotificationPolicyMutationKind::Resume
    );
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "confirm", "policy:false", "status"]
    );
    assert!(
        std::str::from_utf8(response.representation())
            .unwrap()
            .contains("\"paused\":false")
    );
}

/// invalid typed confirmation stops before the policy persistence port.
#[test]
fn invalid_confirmation_is_terminal() {
    let effects = Effects::new(true);
    let response = execute(
        "/api/admin/notifications/pause",
        AdminTypedConfirmationBody::Other,
        &effects,
    );
    assert_eq!(response.plan(Freshness::default()).buffered.status, 400);
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "status"]
    );
    assert!(
        std::str::from_utf8(response.representation())
            .unwrap()
            .contains("Invalid typed confirmation")
    );
}

/// owner denial remains inside the confirmation owner before comparison or persistence.
#[test]
fn owner_denial_stops_policy_update() {
    let effects = Effects::new(false);
    let response = execute(
        "/api/admin/notifications/pause",
        confirmation("pause-notifications"),
        &effects,
    );
    assert_eq!(response.plan(Freshness::default()).buffered.status, 403);
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "status"]
    );
}

/// preview routes return unchanged before aggregate recipient work.
#[test]
fn notification_preview_returns_to_original_owner() {
    let effects = Effects::new(true);
    let result = execute_handoff(
        "/api/admin/notifications/broadcast/preview",
        AdminTypedConfirmationBody::Object(vec![
            (
                "title".into(),
                AdminConfirmationJsonValue::String("Notice".into()),
            ),
            (
                "body".into(),
                AdminConfirmationJsonValue::String("Body".into()),
            ),
        ]),
        &effects,
    );
    assert_eq!(
        result.0.ingress().request().target,
        "/api/admin/notifications/broadcast/preview"
    );
    assert!(effects.trace.lock().unwrap().is_empty());
}

/// final send routes return unchanged without requiring any send effect port.
#[test]
fn notification_send_returns_to_original_owner() {
    let effects = Effects::new(true);
    let result = execute_handoff(
        "/api/admin/notifications/broadcast/send",
        AdminTypedConfirmationBody::Other,
        &effects,
    );
    assert_eq!(
        result.0.ingress().request().target,
        "/api/admin/notifications/broadcast/send"
    );
    assert!(effects.trace.lock().unwrap().is_empty());
}

/// execute one deliberately unselected route and recover its admitted request.
fn execute_handoff(
    target: &'static str,
    body: AdminTypedConfirmationBody,
    effects: &Effects,
) -> (
    BoundOrdinaryApplicationRequest<'static, ()>,
    AdminBusinessDispatchInput,
) {
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let result = settle(execute_ordinary_admin_notification_policy_mutation(
        admitted_post(target),
        OrdinaryRuntimeEnvironment::Production,
        input(body),
        OrdinaryAdminNotificationPolicyMutationPorts {
            authorizer: &authorizer,
            user: &user,
            effects,
            status: || panic!("unselected notification route sampled status"),
        },
    ))
    .expect("notification policy handoff");
    let OrdinaryAdminNotificationPolicyMutation::Other { request, input } = result else {
        panic!("policy application consumed an unselected notification route")
    };
    (request, input)
}

/// connect the already admitted fixed policy update to the existing private output.
#[test]
fn admitted_policy_terminal_writes_existing_response() {
    use crate::http::buffered_response_writer::tests::{Event, Sink};
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let effects = Effects::new(true);
    let mut sink = Sink::default();
    let remaining = settle(
        execute_ordinary_admin_notification_policy_mutation_terminal(
            OrdinaryParsedDispatch::Admitted(admitted_post("/api/admin/notifications/pause")),
            OrdinaryRuntimeEnvironment::Production,
            input(confirmation("pause-notifications")),
            OrdinaryAdminNotificationPolicyMutationPorts {
                authorizer: &authorizer,
                user: &user,
                effects: &effects,
                status: || {
                    effects.trace.lock().unwrap().push("status".into());
                    WsfStatus {
                        core_ready: Some(true),
                        offline: false,
                        warming: Some(false),
                    }
                },
            },
            Freshness::default(),
            &mut sink,
        ),
    )
    .unwrap();
    assert!(remaining.is_none());
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "confirm", "policy:true", "status"]
    );
    assert_eq!(sink.events.first(), Some(&Event::Status(200)));
    assert!(
        matches!(sink.events.last(), Some(Event::End(Some(body))) if std::str::from_utf8(body).unwrap().contains("\"paused\":true"))
    );
}

/// unselected parser states and wrong profiles preserve the complete input owner.
#[test]
fn policy_terminal_preserves_all_unselected_custody() {
    use crate::http::buffered_response_writer::tests::Sink;
    let effects = Effects::new(true);
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let preflight = preflight("/api/admin/notifications/pause");
    let terminal = quota_terminal();
    let inconsistent = OrdinaryParsedDispatch::InconsistentSelection(bodyless_decoded(
        "GET",
        "/api/admin/notifications",
    ));
    assert!(matches!(
        &preflight,
        OrdinaryParsedDispatch::PreflightHeld { .. }
    ));
    assert!(matches!(&terminal, OrdinaryParsedDispatch::Terminal { .. }));
    // exercise every parser and route-selection handoff with an exact sidecar marker
    for (marker, dispatch) in [
        (
            "unrelated",
            OrdinaryParsedDispatch::Admitted(admitted_post(
                "/api/admin/notifications/broadcast/preview",
            )),
        ),
        ("preflight", preflight),
        ("terminal", terminal),
        ("inconsistent", inconsistent),
    ] {
        let mut sink = Sink::default();
        let handoff = settle(
            execute_ordinary_admin_notification_policy_mutation_terminal(
                dispatch,
                OrdinaryRuntimeEnvironment::Production,
                custody_input(marker),
                OrdinaryAdminNotificationPolicyMutationPorts {
                    authorizer: &authorizer,
                    user: &user,
                    effects: &effects,
                    status: || STATUS,
                },
                Freshness::default(),
                &mut sink,
            ),
        )
        .unwrap()
        .expect("unselected policy mutation lost custody");
        assert_custody(handoff.input, marker);
        assert!(sink.events.is_empty());
    }
    let mut sink = Sink::default();
    let handoff = settle(
        execute_ordinary_admin_notification_policy_mutation_terminal(
            OrdinaryParsedDispatch::Admitted(admitted_post("/api/admin/notifications/pause")),
            OrdinaryRuntimeEnvironment::Production,
            AdminBusinessDispatchInput::without_body(),
            OrdinaryAdminNotificationPolicyMutationPorts {
                authorizer: &authorizer,
                user: &user,
                effects: &effects,
                status: || STATUS,
            },
            Freshness::default(),
            &mut sink,
        ),
    )
    .unwrap()
    .expect("wrong policy body profile lost custody");
    assert!(matches!(
        handoff.input.body,
        AdminBusinessDispatchBody::None
    ));
    assert!(effects.trace.lock().unwrap().is_empty());
    assert!(sink.events.is_empty());
}

/// selected authorization and output refusals remain terminal without replay.
#[test]
fn policy_terminal_refusals_never_fall_through_or_replay() {
    use crate::http::buffered_response_writer::tests::{Event, Sink};
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let denied = Effects::new(false);
    let mut sink = Sink::default();
    let remaining = settle(
        execute_ordinary_admin_notification_policy_mutation_terminal(
            OrdinaryParsedDispatch::Admitted(admitted_post("/api/admin/notifications/pause")),
            OrdinaryRuntimeEnvironment::Production,
            input(confirmation("pause-notifications")),
            OrdinaryAdminNotificationPolicyMutationPorts {
                authorizer: &authorizer,
                user: &user,
                effects: &denied,
                status: || STATUS,
            },
            Freshness::default(),
            &mut sink,
        ),
    )
    .unwrap();
    assert!(remaining.is_none());
    assert_eq!(denied.trace.lock().unwrap().as_slice(), ["owner"]);
    assert_eq!(sink.events.first(), Some(&Event::Status(403)));

    let effects = Effects::new(true);
    let mut output = RejectOutput { status_calls: 0 };
    let result = settle(
        execute_ordinary_admin_notification_policy_mutation_terminal(
            OrdinaryParsedDispatch::Admitted(admitted_post("/api/admin/notifications/pause")),
            OrdinaryRuntimeEnvironment::Production,
            input(confirmation("pause-notifications")),
            OrdinaryAdminNotificationPolicyMutationPorts {
                authorizer: &authorizer,
                user: &user,
                effects: &effects,
                status: || STATUS,
            },
            Freshness::default(),
            &mut output,
        ),
    );
    assert!(matches!(
        result,
        Err(OrdinaryTerminalError::Output("sink refusal"))
    ));
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "confirm", "policy:true"]
    );
    assert_eq!(output.status_calls, 1);
}
