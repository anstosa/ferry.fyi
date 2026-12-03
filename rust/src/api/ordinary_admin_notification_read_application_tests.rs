use std::{
    future::{Future, ready},
    pin::pin,
    sync::Mutex,
    task::{Context, Poll, Waker},
};

use crate::{
    api::admin_notification_policy::{
        AdminNotificationPolicyEffects, AdminNotificationPreview, AdminNotificationPreviewInput,
        NotificationChannelDashboard, NotificationChannels, NotificationDashboard,
        NotificationPolicy, NotificationQueueState, NotificationRequestResult,
    },
    contract::WsfStatus,
    http::{
        admin_typed_confirmation::AdminConfirmationComparison,
        application_auth::{
            AuthDecision, AuthEffects, AuthInput, AuthMode, AuthorizedUser, ValidatedJwt, authorize,
        },
        application_owner::{OwnerAuthorizer, OwnerIdentity, OwnerIdentityEffects},
        body_decode_stream::{BodyDecoder, DecodeFailure, DecodedChunks},
        body_policy::{BodyMeta, ContentCoding, DeclaredLength},
        early_policy::PeerTransport,
        framed_request_body::RequestBodyFrame,
        freshness::Freshness,
        ingress_dispatch::{IngressRequest, dispatch_bound},
        ordinary_ingress_policy::{
            OrdinaryApiOriginInput, OrdinaryApiRateInput, OrdinaryApiRateLimits,
        },
        ordinary_request_body::{
            BoundOrdinaryApplicationRequest, BoundOrdinaryDecoded, OrdinaryBodyPreparation,
            OrdinaryCommonJsonDecoder, OrdinaryJsonDecodeFailure, OrdinaryParsedDispatch,
            prepare_ordinary_request_body,
        },
        rate_limit::IpPartition,
    },
};

use super::*;

const BODY: &[u8] = br#"{"must":"remain outside read application"}"#;
const STATUS: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: Some(false),
};

struct NoCodec;

impl BodyDecoder for NoCodec {
    /// Reject codec use because fixture bodies use identity transfer.
    fn feed(&mut self, _: &[u8], _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected notification codec")
    }

    /// Reject codec completion because fixture bodies use identity transfer.
    fn finish(self, _: &mut DecodedChunks<'_>) -> Result<(), DecodeFailure> {
        panic!("unexpected notification codec completion")
    }
}

struct Parser;

impl OrdinaryCommonJsonDecoder for Parser {
    type Decoded = ();

    /// Observe framed mutation bytes without exposing them to the read application.
    fn decode(&mut self, bytes: &[u8]) -> Result<Self::Decoded, OrdinaryJsonDecodeFailure> {
        assert_eq!(bytes, BODY);
        Ok(())
    }
}

/// Complete outer admission shared by dashboard and rejected mutation requests.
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
                partition: IpPartition::from_trusted_text("192.0.2.64").unwrap(),
                now_ms: 1_000,
                partition_digest: [6, 4, 6, 4, 6, 4],
            },
            &OrdinaryApiRateLimits::default(),
            || panic!("ordinary admission sampled status"),
        )
        .unwrap()
    else {
        panic!("owner-admin notification request did not reach the application")
    };
    request
}

/// Complete actual ordinary ingress and admission for one bodyless read.
fn admitted_read(
    method: &'static str,
    target: &'static str,
) -> BoundOrdinaryApplicationRequest<'static, ()> {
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
        panic!("notification read did not select bodyless admission")
    };
    let decoded = body
        .decode(&mut Parser)
        .unwrap_or_else(|_| panic!("notification read decoding failed"));
    finish_admission(decoded)
}

/// Complete actual body framing and admission for one rejected POST route.
fn admitted_post(target: &'static str) -> BoundOrdinaryApplicationRequest<'static, ()> {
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
        panic!("notification POST body was not admitted")
    };
    reader.frame(RequestBodyFrame::Data(BODY)).unwrap();
    let representation = reader
        .end()
        .unwrap_or_else(|_| panic!("notification POST framing failed"));
    let decoded = representation
        .decode(&mut Parser)
        .unwrap_or_else(|_| panic!("notification POST parsing failed"));
    finish_admission(decoded)
}

/// Poll one source-only future whose in-memory effects settle immediately.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("owner-admin notification fixture remained pending"),
    }
}

struct Proof;

impl AuthEffects for Proof {
    type Error = ();

    /// Return one validated subject through the existing authentication boundary.
    fn validate<'request>(
        &mut self,
        _: AuthMode,
        request: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        ready(Ok(ValidatedJwt {
            access_token: request.authorization,
            issued_at_seconds: Some(100.0),
            subject: Some("auth0|owner".into()),
        }))
    }

    /// Keep the inert validated token outside the revocation window.
    fn revoked(
        &mut self,
        _: &str,
        _: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        ready(Ok(false))
    }
}

/// Obtain an unforgeable verified user without constructing private auth fields.
fn verified_user() -> AuthorizedUser<'static> {
    let decision = settle(authorize(
        AuthMode::Required,
        AuthInput {
            authorization: Some("owner-token"),
            dpop_proof: None,
            query_access_token: None,
            body_access_token: None,
            form_encoded: false,
            method: "GET",
            request_url: "https://ferry.fyi/api/admin/notifications",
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
    fail_dashboard: bool,
    owner: bool,
    trace: Mutex<Vec<String>>,
}

impl Effects {
    /// Build one isolated aggregate-dashboard fixture.
    fn new(owner: bool, fail_dashboard: bool) -> Self {
        Self {
            fail_dashboard,
            owner,
            trace: Mutex::new(Vec::new()),
        }
    }
}

impl OwnerIdentityEffects for Effects {
    type Error = ();

    /// Freeze the owner-cache clock for deterministic reads.
    fn now_ms(&self) -> u64 {
        1_000
    }

    /// Return the selected token-bound identity before aggregate access.
    fn user_info<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        self.trace.lock().unwrap().push("owner".into());
        // select only the fixture identity returned through the existing owner boundary
        let email = if self.owner {
            "ANSTOSA@gmail.com"
        } else {
            "other@example.com"
        };
        ready(Ok(OwnerIdentity {
            email: Some(email.into()),
            subject: "auth0|owner".into(),
        }))
    }

    /// Keep compatibility lookup unreachable after an authoritative identity response.
    fn user_email<'effect>(
        &'effect self,
        _: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        ready(Err(()))
    }
}

impl AdminConfirmationComparison for Effects {
    /// Reject confirmation use because this application executes reads only.
    fn timing_safe_equal(&self, _: &[u8], _: &[u8]) -> bool {
        panic!("notification read reached confirmation")
    }
}

impl AdminNotificationPolicyEffects for Effects {
    type ServiceError = ();

    /// Return bounded aggregate channel state without recipient or message data.
    fn notification_dashboard(
        &self,
    ) -> impl Future<Output = Result<NotificationDashboard, Self::ServiceError>> + Send {
        self.trace.lock().unwrap().push("dashboard".into());
        let dashboard = NotificationDashboard {
            channels: NotificationChannels {
                push: NotificationChannelDashboard {
                    in_flight: 2.0,
                    queue_state: NotificationQueueState::Active,
                    queued: 3.0,
                    request_result: Some(NotificationRequestResult::Accepted),
                },
            },
            in_flight: 2.0,
            policy: NotificationPolicy { paused: false },
            queue_state: NotificationQueueState::Active,
            queued: 3.0,
            request_result: Some(NotificationRequestResult::Accepted),
        };
        // expose only the configured inert success or opaque failure
        if self.fail_dashboard {
            ready(Err(()))
        } else {
            ready(Ok(dashboard))
        }
    }

    /// Reject policy mutation because this application executes reads only.
    fn set_notifications_paused(
        &self,
        _: bool,
    ) -> impl Future<Output = Result<NotificationPolicy, Self::ServiceError>> + Send {
        self.trace.lock().unwrap().push("policy-mutation".into());
        ready(Err(()))
    }

    /// Reject preview work because this application executes reads only.
    fn preview_notification(
        &self,
        _: AdminNotificationPreviewInput,
    ) -> impl Future<Output = Result<AdminNotificationPreview, Self::ServiceError>> + Send {
        self.trace.lock().unwrap().push("preview".into());
        ready(Err(()))
    }
}

/// Execute one admitted dashboard request through the actual dispatcher and route owner.
fn execute(
    method: &'static str,
    effects: &Effects,
) -> OrdinaryAdminNotificationReadResponse<'static> {
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let result = settle(execute_ordinary_admin_notification_read(
        admitted_read(method, "/api/admin/notifications"),
        OrdinaryRuntimeEnvironment::Production,
        OrdinaryAdminNotificationReadPorts {
            authorizer: &authorizer,
            user: &user,
            effects,
            status: || STATUS,
        },
    ))
    .expect("ordinary admin notification read wire");
    let OrdinaryAdminNotificationReadApplication::Response(response) = result else {
        panic!("notification dashboard was not selected")
    };
    response
}

/// Dashboard GET retains aggregate-only data and exact outer response policy.
#[test]
fn dashboard_get_executes_existing_owner() {
    let effects = Effects::new(true, false);
    let response = execute("GET", &effects);
    assert_eq!(response.method, AdminBusinessMethod::Get);
    assert_eq!(response.cache.cache_control, Some("no-store"));
    assert!(response.rate.is_none());
    assert!(response.strict_transport_security.is_some());
    let plan = response.plan(Freshness::default());
    assert_eq!(plan.buffered.status, 200);
    assert!(plan.buffered.body.is_some());
    let representation = String::from_utf8_lossy(response.representation());
    assert!(representation.contains("queueState"));
    assert!(representation.contains("accepted"));
    assert!(!representation.contains("recipient"));
    assert!(!representation.contains("message"));
    assert_eq!(
        effects.trace.lock().unwrap().as_slice(),
        ["owner", "dashboard"]
    );
}

/// Dashboard HEAD retains the aggregate representation while suppressing transmission.
#[test]
fn dashboard_head_preserves_selected_method() {
    let effects = Effects::new(true, false);
    let response = execute("HEAD", &effects);
    assert_eq!(response.method, AdminBusinessMethod::Head);
    assert!(response.plan(Freshness::default()).buffered.body.is_none());
    assert!(!response.representation().is_empty());
}

/// A nonowner is rejected before aggregate dashboard access.
#[test]
fn owner_denial_remains_inside_existing_route() {
    let effects = Effects::new(false, false);
    let response = execute("GET", &effects);
    assert_eq!(response.plan(Freshness::default()).buffered.status, 403);
    assert_eq!(effects.trace.lock().unwrap().as_slice(), ["owner"]);
}

/// Private dashboard failures remain opaque at the existing route boundary.
#[test]
fn dashboard_failure_preserves_privacy() {
    let effects = Effects::new(true, true);
    let response = execute("GET", &effects);
    assert_eq!(response.plan(Freshness::default()).buffered.status, 500);
    let representation = String::from_utf8_lossy(response.representation());
    assert!(representation.contains("internal_error"));
    assert!(!representation.contains("private"));
}

/// Policy POST routes are rejected before confirmation or mutation execution.
#[test]
fn policy_mutation_never_executes() {
    let effects = Effects::new(true, false);
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let result = settle(execute_ordinary_admin_notification_read(
        admitted_post("/api/admin/notifications/pause"),
        OrdinaryRuntimeEnvironment::Production,
        OrdinaryAdminNotificationReadPorts {
            authorizer: &authorizer,
            user: &user,
            effects: &effects,
            status: || STATUS,
        },
    ))
    .expect("notification policy POST handoff");
    assert!(matches!(
        result,
        OrdinaryAdminNotificationReadApplication::Other(_)
    ));
    assert!(effects.trace.lock().unwrap().is_empty());
}

/// Final send POST routes are rejected without requiring send effects.
#[test]
fn notification_send_never_executes() {
    let effects = Effects::new(true, false);
    let authorizer = OwnerAuthorizer::new();
    let user = verified_user();
    let result = settle(execute_ordinary_admin_notification_read(
        admitted_post("/api/admin/notifications/broadcast/send"),
        OrdinaryRuntimeEnvironment::Production,
        OrdinaryAdminNotificationReadPorts {
            authorizer: &authorizer,
            user: &user,
            effects: &effects,
            status: || STATUS,
        },
    ))
    .expect("notification send POST handoff");
    assert!(matches!(
        result,
        OrdinaryAdminNotificationReadApplication::Other(_)
    ));
    assert!(effects.trace.lock().unwrap().is_empty());
}
