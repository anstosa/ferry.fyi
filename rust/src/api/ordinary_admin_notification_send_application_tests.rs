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
        admin_notification_send::{
            AdminNotificationDelivery, AdminNotificationSendEffects, AdminNotificationSendInput,
            AdminNotificationSendMode, AdminNotificationSendResult,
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
        panic!("unexpected notification send codec")
    }

    /// reject codec completion because fixture bodies use identity transfer.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected notification send codec completion")
    }
}

struct Parser;

impl OrdinaryCommonJsonDecoder for Parser {
    type Decoded = ();

    /// observe framed bytes while the typed send body remains separately decoded.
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
        panic!("notification send body was not admitted")
    };
    reader.frame(RequestBodyFrame::Data(BODY)).unwrap();
    let representation = reader
        .end()
        .unwrap_or_else(|_| panic!("notification send framing failed"));
    representation
        .decode(&mut Parser)
        .unwrap_or_else(|_| panic!("notification send parsing failed"))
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
        panic!("notification send request did not reach the application")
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
        Poll::Pending => panic!("notification send fixture remained pending"),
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
            subject: Some("auth0|notification-send".into()),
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
            authorization: Some("owner-notification-send-token"),
            dpop_proof: None,
            query_access_token: None,
            body_access_token: None,
            form_encoded: false,
            method: "POST",
            request_url: "https://ferry.fyi/api/admin/notifications/broadcast/send",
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
    sends: Mutex<Vec<AdminNotificationSendInput>>,
    trace: Mutex<Vec<&'static str>>,
}

impl Effects {
    /// construct one isolated final-send fixture.
    fn new(owner: bool) -> Self {
        Self {
            owner,
            sends: Mutex::new(Vec::new()),
            trace: Mutex::new(Vec::new()),
        }
    }
}

impl OwnerIdentityEffects for Effects {
    type Error = ();

    /// freeze the owner-cache clock for deterministic sends.
    fn now_ms(&self) -> u64 {
        1_000
    }

    /// return only the selected token-bound identity before count access.
    fn user_info<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        assert_eq!(access_token, "owner-notification-send-token");
        self.trace.lock().unwrap().push("owner");
        // select the fixture identity without replacing owner policy
        let email = if self.owner {
            "ANSTOSA@gmail.com"
        } else {
            "other@example.com"
        };
        ready(Ok(OwnerIdentity {
            email: Some(email.into()),
            subject: "auth0|notification-send".into(),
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
    /// compare the complete typed confirmation after owner authorization.
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool {
        self.trace.lock().unwrap().push("confirmation");
        provided == expected
    }
}

impl AdminNotificationSendEffects for Effects {
    type SendError = ();

    /// retain the sanitized final-service input without contacting a provider.
    fn send_admin_notification(
        &self,
        input: AdminNotificationSendInput,
    ) -> impl Future<Output = Result<AdminNotificationSendResult, Self::SendError>> + Send {
        self.trace.lock().unwrap().push("send");
        self.sends.lock().unwrap().push(input);
        ready(Ok(AdminNotificationSendResult {
            accepted_count: 6.0,
            delivery: AdminNotificationDelivery::NotConfirmed,
            not_submitted_count: 1.0,
            unknown_count: 0.0,
            recipient_count: 7.0,
        }))
    }
}

/// construct one exact typed confirmation and valid notification body.
fn send_body(action: &str, target: &str) -> AdminTypedConfirmationBody {
    send_body_with_content_and_confirmation(
        action,
        target,
        &format!("CONFIRM {action} {target}"),
        "Service notice",
        "Sailing update",
    )
}

/// construct one exact typed confirmation with caller-selected content.
fn send_body_with_content(
    action: &str,
    target: &str,
    title: &str,
    body: &str,
) -> AdminTypedConfirmationBody {
    send_body_with_content_and_confirmation(
        action,
        target,
        &format!("CONFIRM {action} {target}"),
        title,
        body,
    )
}

/// construct one body with an independently selected confirmation phrase.
fn send_body_with_content_and_confirmation(
    action: &str,
    target: &str,
    confirmation: &str,
    title: &str,
    body: &str,
) -> AdminTypedConfirmationBody {
    AdminTypedConfirmationBody::Object(vec![
        (
            "action".into(),
            AdminConfirmationJsonValue::String(action.into()),
        ),
        (
            "confirmation".into(),
            AdminConfirmationJsonValue::String(confirmation.into()),
        ),
        (
            "target".into(),
            AdminConfirmationJsonValue::String(target.into()),
        ),
        (
            "title".into(),
            AdminConfirmationJsonValue::String(title.into()),
        ),
        (
            "body".into(),
            AdminConfirmationJsonValue::String(body.into()),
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

/// execute one selected send through dispatch and its existing typed owner.
fn execute(
    target: &'static str,
    body: AdminTypedConfirmationBody,
    effects: &Effects,
) -> OrdinaryAdminNotificationSendResponse<'static> {
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let status_trace = &effects.trace;
    let result = settle(execute_ordinary_admin_notification_send(
        admitted_post(target),
        OrdinaryRuntimeEnvironment::Production,
        input(body),
        OrdinaryAdminNotificationSendPorts {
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
    .expect("ordinary notification send");
    let OrdinaryAdminNotificationSend::Response(response) = result else {
        panic!("notification send was not selected")
    };
    response
}

/// broadcast send exposes the aggregate final-service result through exact response policy.
#[test]
fn broadcast_send_executes_count_only_owner() {
    let effects = Effects::new(true);
    let response = execute(
        "/api/admin/notifications/broadcast/send",
        send_body("send-broadcast-notification", "notification:broadcast"),
        &effects,
    );
    let plan = response.plan(Freshness::default());
    assert_eq!(response.kind, OrdinaryAdminNotificationSendKind::Broadcast);
    assert_eq!(response.method, AdminBusinessMethod::Post);
    assert_eq!(response.cache.cache_control, Some("no-store"));
    assert_eq!(plan.buffered.status, 200);
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "confirmation", "send", "status"]
    );
    assert_eq!(
        effects.sends.lock().unwrap().as_slice(),
        [AdminNotificationSendInput {
            body: "Sailing update".into(),
            mode: AdminNotificationSendMode::Broadcast,
            subject: None,
            title: "Service notice".into(),
        }]
    );
    assert_eq!(
        response.representation(),
        br#"{"wsfStatus":{"coreReady":true,"offline":false,"warming":false},"body":{"acceptedCount":6,"delivery":"not-confirmed","notSubmittedCount":1,"recipientCount":7,"unknownCount":0}}"#
    );
}

/// targeted send retains only the decoded route subject and aggregate count.
#[test]
fn targeted_send_preserves_decoded_subject() {
    let effects = Effects::new(true);
    let response = execute(
        "/api/admin/notifications/targeted/auth0%7Cpilot/send",
        send_body(
            "send-targeted-notification",
            "notification:targeted:auth0|pilot",
        ),
        &effects,
    );
    assert_eq!(response.kind, OrdinaryAdminNotificationSendKind::Targeted);
    assert_eq!(
        effects.sends.lock().unwrap().as_slice(),
        [AdminNotificationSendInput {
            body: "Sailing update".into(),
            mode: AdminNotificationSendMode::Targeted,
            subject: Some("auth0|pilot".into()),
            title: "Service notice".into(),
        }]
    );
}

/// test send binds the authenticated subject instead of accepting one from content.
#[test]
fn test_send_uses_authenticated_subject() {
    let effects = Effects::new(true);
    let response = execute(
        "/api/admin/notifications/test/send",
        send_body(
            "send-test-notification",
            "notification:test:auth0|notification-send",
        ),
        &effects,
    );
    assert_eq!(response.kind, OrdinaryAdminNotificationSendKind::Test);
    assert_eq!(
        effects.sends.lock().unwrap().as_slice(),
        [AdminNotificationSendInput {
            body: "Sailing update".into(),
            mode: AdminNotificationSendMode::Test,
            subject: Some("auth0|notification-send".into()),
            title: "Service notice".into(),
        }]
    );
}

/// invalid content remains terminal before the final send port.
#[test]
fn invalid_content_never_reaches_send_effect() {
    let effects = Effects::new(true);
    let response = execute(
        "/api/admin/notifications/broadcast/send",
        send_body_with_content(
            "send-broadcast-notification",
            "notification:broadcast",
            "  ",
            "Body",
        ),
        &effects,
    );
    assert_eq!(response.plan(Freshness::default()).buffered.status, 400);
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "confirmation", "status"]
    );
    assert!(effects.sends.lock().unwrap().is_empty());
}

/// a wrong typed confirmation is terminal before the final send port.
#[test]
fn wrong_confirmation_never_reaches_send_effect() {
    let effects = Effects::new(true);
    let response = execute(
        "/api/admin/notifications/broadcast/send",
        send_body_with_content_and_confirmation(
            "send-broadcast-notification",
            "notification:broadcast",
            "CONFIRM send-broadcast-notification notification:broadcasx",
            "Service notice",
            "Sailing update",
        ),
        &effects,
    );
    assert_eq!(response.plan(Freshness::default()).buffered.status, 400);
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "confirmation", "status"]
    );
    assert!(effects.sends.lock().unwrap().is_empty());
}

/// owner denial stops before content validation and aggregate count access.
#[test]
fn owner_denial_stops_send() {
    let effects = Effects::new(false);
    let response = execute(
        "/api/admin/notifications/broadcast/send",
        send_body("send-broadcast-notification", "notification:broadcast"),
        &effects,
    );
    assert_eq!(response.plan(Freshness::default()).buffered.status, 403);
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "status"]
    );
    assert!(effects.sends.lock().unwrap().is_empty());
}

/// preview routes return unchanged before requiring a send-capable effect type.
#[test]
fn preview_returns_to_original_owner() {
    let effects = Effects::new(true);
    let request = execute_handoff(
        "/api/admin/notifications/broadcast/preview",
        AdminTypedConfirmationBody::Other,
        &effects,
    );
    assert_eq!(
        request.0.ingress().request().target,
        "/api/admin/notifications/broadcast/preview"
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
    let result = settle(execute_ordinary_admin_notification_send(
        admitted_post(target),
        OrdinaryRuntimeEnvironment::Production,
        input(body),
        OrdinaryAdminNotificationSendPorts {
            authorizer: &authorizer,
            user: &user,
            effects,
            status: || panic!("unselected notification route sampled status"),
        },
    ))
    .expect("notification send handoff");
    let OrdinaryAdminNotificationSend::Other { request, input } = result else {
        panic!("send application consumed an unselected notification route")
    };
    (request, input)
}

/// deliver only an existing final send; a preview route retains its owner.
#[test]
fn admitted_send_terminal_keeps_send_handoff() {
    use crate::http::buffered_response_writer::tests::{Event, Sink};
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let effects = Effects::new(true);
    // compare the selected final owner with the retained preview route
    for (target, selected) in [
        ("/api/admin/notifications/broadcast/send", true),
        ("/api/admin/notifications/broadcast/preview", false),
    ] {
        let mut sink = Sink::default();
        let remaining = settle(execute_ordinary_admin_notification_send_terminal(
            OrdinaryParsedDispatch::Admitted(admitted_post(target)),
            OrdinaryRuntimeEnvironment::Production,
            input(if selected {
                send_body("send-broadcast-notification", "notification:broadcast")
            } else {
                AdminTypedConfirmationBody::Other
            }),
            OrdinaryAdminNotificationSendPorts {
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
        // only the existing send can complete a response
        if selected {
            assert_eq!(sink.events.first(), Some(&Event::Status(200)));
            assert!(matches!(sink.events.last(), Some(Event::End(Some(_)))));
        } else {
            assert!(sink.events.is_empty());
        }
    }
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "confirmation", "send", "status"]
    );
}

/// unselected, malformed and parser-terminal sends retain exact input custody.
#[test]
fn send_terminal_preserves_all_unselected_custody() {
    use crate::http::buffered_response_writer::tests::Sink;
    let effects = Effects::new(true);
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let preflight = preflight("/api/admin/notifications/broadcast/send");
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
                "/api/admin/notifications/broadcast/preview",
            )),
        ),
        (
            "malformed",
            OrdinaryParsedDispatch::Admitted(admitted_post(
                "/api/admin/notifications/targeted/%ZZ/send",
            )),
        ),
        ("preflight", preflight),
        ("terminal", terminal),
        ("inconsistent", inconsistent),
    ] {
        let mut sink = Sink::default();
        let handoff = settle(execute_ordinary_admin_notification_send_terminal(
            dispatch,
            OrdinaryRuntimeEnvironment::Production,
            custody_input(marker),
            OrdinaryAdminNotificationSendPorts {
                authorizer: &authorizer,
                user: &user,
                effects: &effects,
                status: || STATUS,
            },
            Freshness::default(),
            &mut sink,
        ))
        .unwrap()
        .expect("unselected send lost custody");
        assert_custody(handoff.input, marker);
        assert!(sink.events.is_empty());
    }
    let mut sink = Sink::default();
    let handoff = settle(execute_ordinary_admin_notification_send_terminal(
        OrdinaryParsedDispatch::Admitted(admitted_post("/api/admin/notifications/broadcast/send")),
        OrdinaryRuntimeEnvironment::Production,
        AdminBusinessDispatchInput::without_body(),
        OrdinaryAdminNotificationSendPorts {
            authorizer: &authorizer,
            user: &user,
            effects: &effects,
            status: || STATUS,
        },
        Freshness::default(),
        &mut sink,
    ))
    .unwrap()
    .expect("wrong send body profile lost custody");
    assert!(matches!(
        handoff.input.body,
        AdminBusinessDispatchBody::None
    ));
    assert!(effects.trace.lock().unwrap().is_empty());
    assert!(effects.sends.lock().unwrap().is_empty());
    assert!(sink.events.is_empty());
}

/// selected send refusals remain terminal and output failure never replays effects.
#[test]
fn send_terminal_refusals_never_fall_through_or_replay() {
    use crate::http::buffered_response_writer::tests::{Event, Sink};
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let denied = Effects::new(false);
    let mut sink = Sink::default();
    let remaining = settle(execute_ordinary_admin_notification_send_terminal(
        OrdinaryParsedDispatch::Admitted(admitted_post("/api/admin/notifications/broadcast/send")),
        OrdinaryRuntimeEnvironment::Production,
        input(send_body(
            "send-broadcast-notification",
            "notification:broadcast",
        )),
        OrdinaryAdminNotificationSendPorts {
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
    assert!(denied.sends.lock().unwrap().is_empty());
    assert_eq!(sink.events.first(), Some(&Event::Status(403)));

    let effects = Effects::new(true);
    let mut output = RejectOutput { status_calls: 0 };
    let result = settle(execute_ordinary_admin_notification_send_terminal(
        OrdinaryParsedDispatch::Admitted(admitted_post("/api/admin/notifications/broadcast/send")),
        OrdinaryRuntimeEnvironment::Production,
        input(send_body(
            "send-broadcast-notification",
            "notification:broadcast",
        )),
        OrdinaryAdminNotificationSendPorts {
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
    assert_eq!(effects.sends.lock().unwrap().len(), 1);
    assert_eq!(output.status_calls, 1);
}
