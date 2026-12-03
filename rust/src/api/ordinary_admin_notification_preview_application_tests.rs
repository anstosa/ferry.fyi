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
            AdminNotificationPreview, AdminNotificationPreviewInput, AdminNotificationPreviewMode,
            NotificationDashboard, NotificationPolicy,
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
        panic!("unexpected notification preview codec")
    }

    /// reject codec completion because fixture bodies use identity transfer.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected notification preview codec completion")
    }
}

struct Parser;

impl OrdinaryCommonJsonDecoder for Parser {
    type Decoded = ();

    /// observe framed bytes while the typed preview body remains separately decoded.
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
        panic!("notification preview body was not admitted")
    };
    reader.frame(RequestBodyFrame::Data(BODY)).unwrap();
    let representation = reader
        .end()
        .unwrap_or_else(|_| panic!("notification preview framing failed"));
    representation
        .decode(&mut Parser)
        .unwrap_or_else(|_| panic!("notification preview parsing failed"))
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
                partition: IpPartition::from_trusted_text("192.0.2.67").unwrap(),
                now_ms: 1_000,
                partition_digest: [6, 7, 6, 7, 6, 7],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("ordinary admission sampled status"),
        )
        .unwrap()
    else {
        panic!("notification preview request did not reach the application")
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
        Poll::Pending => panic!("notification preview fixture remained pending"),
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
            issued_at_seconds: Some(107.0),
            subject: Some("auth0|notification-preview".into()),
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
            authorization: Some("owner-notification-preview-token"),
            dpop_proof: None,
            query_access_token: None,
            body_access_token: None,
            form_encoded: false,
            method: "POST",
            request_url: "https://ferry.fyi/api/admin/notifications/broadcast/preview",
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
    previews: Mutex<Vec<AdminNotificationPreviewInput>>,
    trace: Mutex<Vec<&'static str>>,
}

impl Effects {
    /// construct one isolated count-only preview fixture.
    fn new(owner: bool) -> Self {
        Self {
            owner,
            previews: Mutex::new(Vec::new()),
            trace: Mutex::new(Vec::new()),
        }
    }
}

impl OwnerIdentityEffects for Effects {
    type Error = ();

    /// freeze the owner-cache clock for deterministic previews.
    fn now_ms(&self) -> u64 {
        1_000
    }

    /// return only the selected token-bound identity before count access.
    fn user_info<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        assert_eq!(access_token, "owner-notification-preview-token");
        self.trace.lock().unwrap().push("owner");
        // select the fixture identity without replacing owner policy
        let email = if self.owner {
            "ANSTOSA@gmail.com"
        } else {
            "other@example.com"
        };
        ready(Ok(OwnerIdentity {
            email: Some(email.into()),
            subject: "auth0|notification-preview".into(),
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
    /// reject confirmation because preview routes use only content validation.
    fn timing_safe_equal(&self, _: &[u8], _: &[u8]) -> bool {
        panic!("notification preview reached confirmation comparison")
    }
}

impl AdminNotificationPolicyEffects for Effects {
    type ServiceError = ();

    /// keep aggregate dashboard reads unreachable from this preview application.
    fn notification_dashboard(
        &self,
    ) -> impl Future<Output = Result<NotificationDashboard, Self::ServiceError>> + Send {
        self.trace.lock().unwrap().push("dashboard");
        ready(Err(()))
    }

    /// keep policy persistence unreachable from this preview application.
    fn set_notifications_paused(
        &self,
        _: bool,
    ) -> impl Future<Output = Result<NotificationPolicy, Self::ServiceError>> + Send {
        self.trace.lock().unwrap().push("policy");
        ready(Err(()))
    }

    /// retain only the trusted preview mode and optional subject without sending.
    fn preview_notification(
        &self,
        input: AdminNotificationPreviewInput,
    ) -> impl Future<Output = Result<AdminNotificationPreview, Self::ServiceError>> + Send {
        self.trace.lock().unwrap().push("preview");
        self.previews.lock().unwrap().push(input);
        ready(Ok(AdminNotificationPreview {
            recipient_count: 7.0,
        }))
    }
}

/// construct one valid content-only preview body.
fn preview_body() -> AdminTypedConfirmationBody {
    AdminTypedConfirmationBody::Object(vec![
        (
            "title".into(),
            AdminConfirmationJsonValue::String("Service notice".into()),
        ),
        (
            "body".into(),
            AdminConfirmationJsonValue::String("Sailing update".into()),
        ),
    ])
}

/// construct one decoded admin-business input without a query projection.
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

/// execute one selected preview through dispatch and its existing typed owner.
fn execute(
    target: &'static str,
    body: AdminTypedConfirmationBody,
    effects: &Effects,
) -> OrdinaryAdminNotificationPreviewResponse<'static> {
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let status_trace = &effects.trace;
    let result = settle(execute_ordinary_admin_notification_preview(
        admitted_post(target),
        OrdinaryRuntimeEnvironment::Production,
        input(body),
        OrdinaryAdminNotificationPreviewPorts {
            authorizer: &authorizer,
            user: &user,
            effects,
            status: || {
                status_trace.lock().unwrap().push("status");
                WsfStatus {
                    core_ready: Some(true),
                    offline: false,
                    warming: Some(false),
                }
            },
        },
    ))
    .expect("ordinary notification preview");
    let OrdinaryAdminNotificationPreview::Response(response) = result else {
        panic!("notification preview was not selected")
    };
    response
}

/// broadcast preview exposes only the aggregate count through exact response policy.
#[test]
fn broadcast_preview_executes_count_only_owner() {
    let effects = Effects::new(true);
    let response = execute(
        "/api/admin/notifications/broadcast/preview",
        preview_body(),
        &effects,
    );
    let plan = response.plan(Freshness::default());
    assert_eq!(
        response.kind,
        OrdinaryAdminNotificationPreviewKind::Broadcast
    );
    assert_eq!(response.method, AdminBusinessMethod::Post);
    assert_eq!(response.cache.cache_control, Some("no-store"));
    assert_eq!(plan.buffered.status, 200);
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "preview", "status"]
    );
    assert_eq!(
        effects.previews.lock().unwrap().as_slice(),
        [AdminNotificationPreviewInput {
            mode: AdminNotificationPreviewMode::Broadcast,
            subject: None,
        }]
    );
    let body = std::str::from_utf8(response.representation()).unwrap();
    assert!(body.contains("\"recipientCount\":7"));
    assert!(!body.contains("Service notice"));
    assert!(!body.contains("Sailing update"));
}

/// targeted preview retains only the decoded route subject and aggregate count.
#[test]
fn targeted_preview_preserves_decoded_subject() {
    let effects = Effects::new(true);
    let response = execute(
        "/api/admin/notifications/targeted/auth0%7Cpilot/preview",
        preview_body(),
        &effects,
    );
    assert_eq!(
        response.kind,
        OrdinaryAdminNotificationPreviewKind::Targeted
    );
    assert_eq!(
        effects.previews.lock().unwrap().as_slice(),
        [AdminNotificationPreviewInput {
            mode: AdminNotificationPreviewMode::Targeted,
            subject: Some("auth0|pilot".into()),
        }]
    );
}

/// test preview binds the authenticated subject instead of accepting one from content.
#[test]
fn test_preview_uses_authenticated_subject() {
    let effects = Effects::new(true);
    let response = execute(
        "/api/admin/notifications/test/preview",
        preview_body(),
        &effects,
    );
    assert_eq!(response.kind, OrdinaryAdminNotificationPreviewKind::Test);
    assert_eq!(
        effects.previews.lock().unwrap().as_slice(),
        [AdminNotificationPreviewInput {
            mode: AdminNotificationPreviewMode::Test,
            subject: Some("auth0|notification-preview".into()),
        }]
    );
}

/// invalid content remains terminal before the count-only preview port.
#[test]
fn invalid_content_never_reaches_preview_effect() {
    let effects = Effects::new(true);
    let response = execute(
        "/api/admin/notifications/broadcast/preview",
        AdminTypedConfirmationBody::Object(vec![
            (
                "title".into(),
                AdminConfirmationJsonValue::String("  ".into()),
            ),
            (
                "body".into(),
                AdminConfirmationJsonValue::String("Body".into()),
            ),
        ]),
        &effects,
    );
    assert_eq!(response.plan(Freshness::default()).buffered.status, 400);
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "status"]
    );
    assert!(effects.previews.lock().unwrap().is_empty());
}

/// owner denial stops before content validation and aggregate count access.
#[test]
fn owner_denial_stops_preview() {
    let effects = Effects::new(false);
    let response = execute(
        "/api/admin/notifications/broadcast/preview",
        preview_body(),
        &effects,
    );
    assert_eq!(response.plan(Freshness::default()).buffered.status, 403);
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "status"]
    );
    assert!(effects.previews.lock().unwrap().is_empty());
}

/// final sends return unchanged before requiring a send-capable effect type.
#[test]
fn final_send_returns_to_original_owner() {
    let effects = Effects::new(true);
    let request = execute_handoff(
        "/api/admin/notifications/broadcast/send",
        preview_body(),
        &effects,
    );
    assert_eq!(
        request.0.ingress().request().target,
        "/api/admin/notifications/broadcast/send"
    );
    assert!(effects.trace.lock().unwrap().is_empty());
}

/// policy updates return unchanged before confirmation or persistence.
#[test]
fn policy_update_returns_to_original_owner() {
    let effects = Effects::new(true);
    let request = execute_handoff(
        "/api/admin/notifications/pause",
        AdminTypedConfirmationBody::Other,
        &effects,
    );
    assert_eq!(
        request.0.ingress().request().target,
        "/api/admin/notifications/pause"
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
    let result = settle(execute_ordinary_admin_notification_preview(
        admitted_post(target),
        OrdinaryRuntimeEnvironment::Production,
        input(body),
        OrdinaryAdminNotificationPreviewPorts {
            authorizer: &authorizer,
            user: &user,
            effects,
            status: || panic!("unselected notification route sampled status"),
        },
    ))
    .expect("notification preview handoff");
    let OrdinaryAdminNotificationPreview::Other { request, input } = result else {
        panic!("preview application consumed an unselected notification route")
    };
    (request, input)
}

/// deliver only an existing count-only preview; a send route retains its owner.
#[test]
fn admitted_preview_terminal_keeps_send_handoff() {
    use crate::http::buffered_response_writer::tests::{Event, Sink};
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let effects = Effects::new(true);
    // compare the selected count-only owner with the retained non-preview route
    for (target, selected) in [
        ("/api/admin/notifications/broadcast/preview", true),
        ("/api/admin/notifications/broadcast/send", false),
    ] {
        let mut sink = Sink::default();
        let remaining = settle(execute_ordinary_admin_notification_preview_terminal(
            OrdinaryParsedDispatch::Admitted(admitted_post(target)),
            OrdinaryRuntimeEnvironment::Production,
            input(preview_body()),
            OrdinaryAdminNotificationPreviewPorts {
                authorizer: &authorizer,
                user: &user,
                effects: &effects,
                status: || {
                    effects.trace.lock().unwrap().push("status");
                    WsfStatus {
                        core_ready: Some(true),
                        offline: false,
                        warming: Some(false),
                    }
                },
            },
            Freshness::default(),
            &mut sink,
        ))
        .unwrap();
        assert_eq!(remaining.is_none(), selected);
        // only the existing preview can complete a response
        if selected {
            assert_eq!(sink.events.first(), Some(&Event::Status(200)));
            assert!(matches!(sink.events.last(), Some(Event::End(Some(_)))));
        } else {
            assert!(sink.events.is_empty());
        }
    }
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "preview", "status"]
    );
}

/// unselected, malformed and parser-terminal previews retain exact input custody.
#[test]
fn preview_terminal_preserves_all_unselected_custody() {
    use crate::http::buffered_response_writer::tests::Sink;
    let effects = Effects::new(true);
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let preflight = preflight("/api/admin/notifications/broadcast/preview");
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
    // exercise every parser and parameter-selection handoff
    for (marker, dispatch) in [
        (
            "unrelated",
            OrdinaryParsedDispatch::Admitted(admitted_post(
                "/api/admin/notifications/broadcast/send",
            )),
        ),
        (
            "malformed",
            OrdinaryParsedDispatch::Admitted(admitted_post(
                "/api/admin/notifications/targeted/%ZZ/preview",
            )),
        ),
        ("preflight", preflight),
        ("terminal", terminal),
        ("inconsistent", inconsistent),
    ] {
        let mut sink = Sink::default();
        let handoff = settle(execute_ordinary_admin_notification_preview_terminal(
            dispatch,
            OrdinaryRuntimeEnvironment::Production,
            custody_input(marker),
            OrdinaryAdminNotificationPreviewPorts {
                authorizer: &authorizer,
                user: &user,
                effects: &effects,
                status: || STATUS,
            },
            Freshness::default(),
            &mut sink,
        ))
        .unwrap()
        .expect("unselected preview lost custody");
        assert_custody(handoff.input, marker);
        assert!(sink.events.is_empty());
    }
    let mut sink = Sink::default();
    let handoff = settle(execute_ordinary_admin_notification_preview_terminal(
        OrdinaryParsedDispatch::Admitted(admitted_post(
            "/api/admin/notifications/broadcast/preview",
        )),
        OrdinaryRuntimeEnvironment::Production,
        AdminBusinessDispatchInput::without_body(),
        OrdinaryAdminNotificationPreviewPorts {
            authorizer: &authorizer,
            user: &user,
            effects: &effects,
            status: || STATUS,
        },
        Freshness::default(),
        &mut sink,
    ))
    .unwrap()
    .expect("wrong preview body profile lost custody");
    assert!(matches!(
        handoff.input.body,
        AdminBusinessDispatchBody::None
    ));
    assert!(effects.trace.lock().unwrap().is_empty());
    assert!(effects.previews.lock().unwrap().is_empty());
    assert!(sink.events.is_empty());
}

/// selected preview refusals remain terminal and output failure never replays effects.
#[test]
fn preview_terminal_refusals_never_fall_through_or_replay() {
    use crate::http::buffered_response_writer::tests::{Event, Sink};
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let denied = Effects::new(false);
    let mut sink = Sink::default();
    let remaining = settle(execute_ordinary_admin_notification_preview_terminal(
        OrdinaryParsedDispatch::Admitted(admitted_post(
            "/api/admin/notifications/broadcast/preview",
        )),
        OrdinaryRuntimeEnvironment::Production,
        input(preview_body()),
        OrdinaryAdminNotificationPreviewPorts {
            authorizer: &authorizer,
            user: &user,
            effects: &denied,
            status: || STATUS,
        },
        Freshness::default(),
        &mut sink,
    ))
    .unwrap();
    assert!(remaining.is_none());
    assert_eq!(denied.trace.lock().unwrap().as_slice(), ["owner"]);
    assert!(denied.previews.lock().unwrap().is_empty());
    assert_eq!(sink.events.first(), Some(&Event::Status(403)));

    let effects = Effects::new(true);
    let mut output = RejectOutput { status_calls: 0 };
    let result = settle(execute_ordinary_admin_notification_preview_terminal(
        OrdinaryParsedDispatch::Admitted(admitted_post(
            "/api/admin/notifications/broadcast/preview",
        )),
        OrdinaryRuntimeEnvironment::Production,
        input(preview_body()),
        OrdinaryAdminNotificationPreviewPorts {
            authorizer: &authorizer,
            user: &user,
            effects: &effects,
            status: || STATUS,
        },
        Freshness::default(),
        &mut output,
    ));
    assert!(matches!(
        result,
        Err(OrdinaryTerminalError::Output("sink refusal"))
    ));
    assert_eq!(effects.previews.lock().unwrap().len(), 1);
    assert_eq!(output.status_calls, 1);
}
