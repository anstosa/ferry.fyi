use super::*;
use crate::{
    api::{
        admin_notification_policy::{
            AdminNotificationPolicyErrorBody, AdminNotificationPolicyResponseMetadata,
            AdminNotificationPreviewInput, NotificationChannels, NotificationQueueState,
            NotificationRequestResult,
        },
        admin_notification_send::{
            AdminNotificationDelivery, AdminNotificationSendErrorBody,
            AdminNotificationSendResponseMetadata,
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
        buffered_response::ContentLengthPlan,
    },
};
use core::future::Future;
use std::{
    future::ready,
    pin::pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

const SUBJECT: &str = "auth0|owner";
const STATUS: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: Some(false),
};

/// build one exact bounded dashboard response.
fn dashboard() -> NotificationDashboard {
    let push = NotificationChannelDashboard {
        in_flight: 2.0,
        queue_state: NotificationQueueState::Active,
        queued: 3.0,
        request_result: Some(NotificationRequestResult::Accepted),
    };
    NotificationDashboard {
        channels: NotificationChannels { push: push.clone() },
        in_flight: push.in_flight,
        policy: NotificationPolicy { paused: false },
        queue_state: push.queue_state,
        queued: push.queued,
        request_result: push.request_result,
    }
}

/// bind exact private metadata to one policy envelope.
fn policy_response(
    status: u16,
    envelope: AdminNotificationPolicyApiEnvelope,
) -> AdminNotificationPolicyHttpResponse {
    AdminNotificationPolicyHttpResponse {
        envelope,
        metadata: AdminNotificationPolicyResponseMetadata {
            cache_control: "no-store",
            cdn_cache_control: "no-store",
            content_type: "application/json; charset=utf-8",
            status,
            surrogate_control: "no-store",
            x_robots_tag: (status >= 400).then_some("noindex, noarchive"),
        },
    }
}

/// bind exact private metadata to one send envelope.
fn send_response(
    status: u16,
    envelope: AdminNotificationSendApiEnvelope,
) -> AdminNotificationSendHttpResponse {
    AdminNotificationSendHttpResponse {
        envelope,
        metadata: AdminNotificationSendResponseMetadata {
            cache_control: "no-store",
            cdn_cache_control: "no-store",
            content_type: "application/json; charset=utf-8",
            status,
            surrogate_control: "no-store",
            x_robots_tag: (status >= 400).then_some("noindex, noarchive"),
        },
    }
}

/// select one source-shaped wire fixture.
fn fixture(name: &str) -> AdminNotificationWireResponse {
    match name {
        "dashboard" | "head" => encode_policy_response(policy_response(
            200,
            AdminNotificationPolicyApiEnvelope::Route {
                body: AdminNotificationPolicyResponseBody::Dashboard(dashboard()),
                wsf_status: STATUS,
            },
        )),
        "pause" | "resume" => encode_policy_response(policy_response(
            200,
            AdminNotificationPolicyApiEnvelope::Route {
                body: AdminNotificationPolicyResponseBody::Policy(
                    super::super::admin_notification_policy::NotificationPolicyResponse {
                        policy: NotificationPolicy {
                            paused: name == "pause",
                        },
                    },
                ),
                wsf_status: STATUS,
            },
        )),
        "broadcast-preview" | "targeted-preview" | "test-preview" => {
            encode_policy_response(policy_response(
                200,
                AdminNotificationPolicyApiEnvelope::Route {
                    body: AdminNotificationPolicyResponseBody::Preview(AdminNotificationPreview {
                        // only the broadcast fixture represents more than one recipient.
                        recipient_count: if name == "broadcast-preview" {
                            4.0
                        } else {
                            1.0
                        },
                    }),
                    wsf_status: STATUS,
                },
            ))
        }
        "broadcast-send" | "targeted-send" | "test-send" => encode_send_response(send_response(
            200,
            AdminNotificationSendApiEnvelope::Route {
                body: AdminNotificationSendResponseBody::Result(AdminNotificationSendResult {
                    accepted_count: 1.0,
                    delivery: AdminNotificationDelivery::NotConfirmed,
                    not_submitted_count: 1.0,
                    unknown_count: 1.0,
                    recipient_count: 3.0,
                }),
                wsf_status: STATUS,
            },
        )),
        "invalid" => encode_policy_response(policy_response(
            400,
            AdminNotificationPolicyApiEnvelope::Route {
                body: AdminNotificationPolicyResponseBody::Error(
                    AdminNotificationPolicyErrorBody::InvalidNotificationContent,
                ),
                wsf_status: STATUS,
            },
        )),
        "failure" => encode_send_response(send_response(
            500,
            AdminNotificationSendApiEnvelope::ErrorHandler {
                body: AdminNotificationSendResponseBody::Error(
                    AdminNotificationSendErrorBody::InternalError,
                ),
                wsf_status: STATUS,
            },
        )),
        _ => panic!("unknown notification fixture"),
    }
    .unwrap()
}

/// hex-encode exact response bytes without an external dependency.
fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut encoded = String::with_capacity(bytes.len() * 2);
    // preserve every response byte in transmission order.
    for byte in bytes {
        encoded.push(char::from(DIGITS[usize::from(byte >> 4)]));
        encoded.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    encoded
}

/// project one buffered response into the differential protocol.
fn row(name: &str, method: &str, response: &AdminNotificationWireResponse) -> String {
    let plan = response.plan(method, Freshness::default());
    let content_length = match plan.content_length {
        ContentLengthPlan::Set(length) => length.to_string(),
        ContentLengthPlan::Preserve | ContentLengthPlan::Remove => "-".into(),
    };
    [
        name.into(),
        plan.status.to_string(),
        response.metadata.cache_control.into(),
        response.metadata.cdn_cache_control.into(),
        response.metadata.surrogate_control.into(),
        response.metadata.content_type.into(),
        response.metadata.x_robots_tag.unwrap_or("-").into(),
        content_length,
        plan.etag.as_deref().unwrap_or("-").into(),
        plan.body.map_or_else(String::new, hex),
    ]
    .join("\t")
}

#[test]
fn actual_controller_rows_preserve_bytes_order_and_metadata() {
    println!("admin notification route oracle begin");
    // emit each controller state in stable source order.
    for (name, method) in [
        ("dashboard", "GET"),
        ("head", "HEAD"),
        ("pause", "POST"),
        ("resume", "POST"),
        ("broadcast-preview", "POST"),
        ("targeted-preview", "POST"),
        ("test-preview", "POST"),
        ("broadcast-send", "POST"),
        ("targeted-send", "POST"),
        ("test-send", "POST"),
        ("invalid", "POST"),
        ("failure", "POST"),
    ] {
        let response = fixture(name);
        println!("{}", row(name, method, &response));
    }
    println!("admin notification route oracle end");
}

/// poll only fixture futures that deliberately complete immediately.
fn settle<T>(future: impl Future<Output = T>) -> T {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("notification route fixture remained pending"),
    }
}

struct AuthFixture;

impl AuthEffects for AuthFixture {
    type Error = ();

    /// return one verified owner identity.
    fn validate<'request>(
        &mut self,
        _mode: AuthMode,
        request: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        ready(Ok(ValidatedJwt {
            subject: Some(SUBJECT.into()),
            issued_at_seconds: Some(100.0),
            access_token: request.authorization,
        }))
    }

    /// keep the fixture token above the revocation watermark.
    fn revoked(
        &mut self,
        _subject: &str,
        _issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        ready(Ok(false))
    }
}

/// authorize through the real application identity constructor.
fn owner_user() -> AuthorizedUser<'static> {
    let input = AuthInput {
        authorization: Some("owner-token"),
        dpop_proof: None,
        query_access_token: None,
        body_access_token: None,
        form_encoded: false,
        method: "POST",
        request_url: "https://fixture.invalid/api/admin/notifications/pause",
    };
    match settle(authorize(AuthMode::Required, input, &mut AuthFixture)).unwrap() {
        AuthDecision::User(user) => user,
        AuthDecision::Anonymous | AuthDecision::Unauthorized => {
            panic!("fixture was not authorized")
        }
    }
}

struct Effects {
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl OwnerIdentityEffects for Effects {
    type Error = ();

    /// use one stable positive-cache clock.
    fn now_ms(&self) -> u64 {
        1_800_000_000_000
    }

    /// return the owner identity before any policy or send effect.
    fn user_info<'effect>(
        &'effect self,
        _access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        self.trace.lock().unwrap().push("owner");
        ready(Ok(OwnerIdentity {
            email: Some("ANSTOSA@gmail.com".into()),
            subject: SUBJECT.into(),
        }))
    }

    /// reject the unused compatibility lookup.
    fn user_email<'effect>(
        &'effect self,
        _subject: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        ready(Err(()))
    }
}

impl AdminConfirmationComparison for Effects {
    /// compare the accepted phrase without an early byte return.
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool {
        self.trace.lock().unwrap().push("confirmation");
        provided == expected
    }
}

impl AdminNotificationPolicyEffects for Effects {
    type ServiceError = ();

    /// return one inert dashboard.
    fn notification_dashboard(
        &self,
    ) -> impl Future<Output = Result<NotificationDashboard, Self::ServiceError>> + Send {
        ready(Ok(dashboard()))
    }

    /// record one inert fixed policy mutation.
    fn set_notifications_paused(
        &self,
        paused: bool,
    ) -> impl Future<Output = Result<NotificationPolicy, Self::ServiceError>> + Send {
        self.trace.lock().unwrap().push("policy");
        ready(Ok(NotificationPolicy { paused }))
    }

    /// return one inert count-only preview.
    fn preview_notification(
        &self,
        _input: AdminNotificationPreviewInput,
    ) -> impl Future<Output = Result<AdminNotificationPreview, Self::ServiceError>> + Send {
        ready(Ok(AdminNotificationPreview {
            recipient_count: 1.0,
        }))
    }
}

impl AdminNotificationSendEffects for Effects {
    type SendError = ();

    /// record one inert final-service submission.
    fn send_admin_notification(
        &self,
        _input: super::super::admin_notification_send::AdminNotificationSendInput,
    ) -> impl Future<Output = Result<AdminNotificationSendResult, Self::SendError>> + Send {
        self.trace.lock().unwrap().push("send");
        ready(Ok(AdminNotificationSendResult {
            accepted_count: 1.0,
            delivery: AdminNotificationDelivery::NotConfirmed,
            not_submitted_count: 1.0,
            unknown_count: 0.0,
            recipient_count: 2.0,
        }))
    }
}

/// build one exact accepted confirmation plus valid notification content.
fn confirmed(action: &str, target: &str) -> AdminTypedConfirmationBody {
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
        (
            "title".into(),
            AdminConfirmationJsonValue::String("Notice".into()),
        ),
        (
            "body".into(),
            AdminConfirmationJsonValue::String("Body".into()),
        ),
    ])
}

#[test]
fn policy_and_send_routes_sample_status_after_retained_effects() {
    let trace = Arc::new(Mutex::new(Vec::new()));
    let effects = Effects {
        trace: Arc::clone(&trace),
    };
    let pause = settle(pause_admin_notifications_route(
        &OwnerAuthorizer::new(),
        &owner_user(),
        confirmed("pause-notifications", "notification-policy:global"),
        &effects,
        || {
            trace.lock().unwrap().push("status");
            STATUS
        },
    ))
    .unwrap();
    assert_eq!(pause.metadata.status, 200);
    assert_eq!(
        *trace.lock().unwrap(),
        ["owner", "confirmation", "policy", "status"]
    );

    trace.lock().unwrap().clear();
    let send = settle(send_admin_notification_broadcast_route(
        &OwnerAuthorizer::new(),
        &owner_user(),
        confirmed("send-broadcast-notification", "notification:broadcast"),
        &effects,
        || {
            trace.lock().unwrap().push("status");
            STATUS
        },
    ))
    .unwrap();
    assert_eq!(send.metadata.status, 200);
    assert_eq!(
        *trace.lock().unwrap(),
        ["owner", "confirmation", "send", "status"]
    );
}

#[test]
fn head_suppresses_only_transmission_bytes() {
    let response = fixture("dashboard");
    let get = response.plan("GET", Freshness::default());
    let head = response.plan("HEAD", Freshness::default());
    assert_eq!(head.body, None);
    assert_eq!(head.content_length, get.content_length);
    assert_eq!(head.etag, get.etag);
}
