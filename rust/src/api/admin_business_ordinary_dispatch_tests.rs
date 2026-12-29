//! Exercise every selected business-admin declaration through the canonical ordinary resolver.

use core::future::Future;
use std::{
    future::ready,
    pin::pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    api::{
        admin_content_policy::{
            AdminAnnouncement, AdminContent, AdminContentMutationFailure, AdminContentObject,
            CrawlerAccess, CrawlerPolicy, LeaderboardDiscovery, MaintenanceBanner, SiteSettings,
        },
        admin_leaderboard_moderation::{
            AdminLeaderboardDeleteResult, AdminLeaderboardHiddenResult, AdminLeaderboardMetrics,
            AdminLeaderboardResetResult, AdminLeaderboardSubjectRequest,
            AdminLeaderboardSubjectState,
        },
        admin_notification_policy::{
            AdminNotificationPreview, AdminNotificationPreviewInput, NotificationChannelDashboard,
            NotificationChannels, NotificationDashboard, NotificationPolicy,
            NotificationQueueState, NotificationRequestResult,
        },
        admin_notification_send::{
            AdminNotificationDelivery, AdminNotificationSendInput, AdminNotificationSendResult,
        },
        admin_operations_route::{AdminOperationName, AdminOperationRunResult},
    },
    contract::{WsfStatus, generated_backend_operations::BACKEND_HTTP_OPERATIONS},
    http::{
        admin_typed_confirmation::{AdminConfirmationComparison, AdminConfirmationJsonValue},
        application_auth::{
            AuthDecision, AuthEffects, AuthInput, AuthMode, ValidatedJwt, authorize,
        },
        application_owner::{OwnerIdentity, OwnerIdentityEffects},
        early_policy::PeerTransport,
        ingress_dispatch::{BoundIngress, IngressRequest, dispatch_bound},
    },
};

const SUBJECT: &str = "auth0|admin-dispatch";
const READY: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: Some(false),
};

/// construct one normal ordinary API ingress head.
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

/// resolve one request through the same canonical index as the application.
fn resolve<'head, 'request>(
    ingress: &'head BoundIngress<'request>,
) -> OrdinaryApiResolution<'head, 'request> {
    super::super::ordinary_api_dispatch::resolve_ordinary_api(
        ingress,
        super::super::ordinary_api_dispatch::OrdinaryRuntimeEnvironment::Development,
    )
}

/// substitute inert opaque identities for every generated path parameter.
fn sample_path(template: &str) -> String {
    let mut sample = String::new();
    let mut remaining = template;
    // replace every canonical parameter without changing surrounding literals
    while let Some((prefix, parameter)) = remaining.split_once('{') {
        let (_, suffix) = parameter.split_once('}').expect("canonical parameter");
        sample.push_str(prefix);
        sample.push_str("fixture");
        remaining = suffix;
    }
    sample.push_str(remaining);
    sample
}

/// select only the three generated source routers owned by this dispatcher.
fn selected_surface(surface: &str) -> bool {
    matches!(
        surface,
        "api-admin-content" | "api-admin-notifications" | "api-admin-leaderboards"
    )
}

/// supply the exact typed body family emitted before each selected handler.
fn input_for(operation_id: &str) -> AdminBusinessDispatchInput {
    // preserve common decoder ownership
    let body = if matches!(
        operation_id,
        CONTENT_READ | NOTIFICATION_DASHBOARD | LEADERBOARD_METRICS | LEADERBOARD_SUBJECT
    ) {
        AdminBusinessDispatchBody::None
    } else {
        AdminBusinessDispatchBody::AdminConfirmation(AdminTypedConfirmationBody::Other)
    };
    AdminBusinessDispatchInput {
        body,
        leaderboard_subject_query: AdminLeaderboardSubjectQuery {
            limit: AdminLeaderboardQueryValue::String("25".into()),
            offset: AdminLeaderboardQueryValue::String("0".into()),
        },
    }
}

/// map each selected registration to its installed source router.
fn expected_family(operation_id: &str) -> AdminBusinessRouteFamily {
    // classify only the exact declared identities under test
    match operation_id {
        CONTENT_READ
        | CONTENT_CREATE_ANNOUNCEMENT
        | CONTENT_UPDATE_ANNOUNCEMENT
        | CONTENT_UPDATE_MAINTENANCE
        | CONTENT_UPDATE_SETTINGS
        | CONTENT_UPDATE_CRAWLER
        | CONTENT_UPDATE_LEADERBOARD_DISCOVERY => AdminBusinessRouteFamily::Content,
        NOTIFICATION_DASHBOARD
        | NOTIFICATION_PAUSE
        | NOTIFICATION_RESUME
        | NOTIFICATION_BROADCAST_PREVIEW
        | NOTIFICATION_BROADCAST_SEND
        | NOTIFICATION_TARGETED_PREVIEW
        | NOTIFICATION_TARGETED_SEND
        | NOTIFICATION_TEST_PREVIEW
        | NOTIFICATION_TEST_SEND => AdminBusinessRouteFamily::Notifications,
        LEADERBOARD_METRICS
        | LEADERBOARD_SUBJECT
        | LEADERBOARD_DELETE_CHECKIN
        | LEADERBOARD_HIDE
        | LEADERBOARD_OPT_OUT
        | LEADERBOARD_RESET
        | LEADERBOARD_REBUILD => AdminBusinessRouteFamily::LeaderboardModeration,
        _ => panic!("unexpected business-admin operation {operation_id}"),
    }
}

/// parse the exact generated method expected from the dispatcher.
fn expected_method(method: &str) -> AdminBusinessMethod {
    // cover every method exposed by these source routers
    match method {
        "DELETE" => AdminBusinessMethod::Delete,
        "GET" => AdminBusinessMethod::Get,
        "HEAD" => AdminBusinessMethod::Head,
        "POST" => AdminBusinessMethod::Post,
        "PUT" => AdminBusinessMethod::Put,
        _ => panic!("unexpected business-admin method {method}"),
    }
}

// every declared method reaches exactly one existing business-admin route owner
#[test]
fn covers_all_twenty_three_generated_declarations() {
    let mut declarations = 0;
    let mut methods = 0;
    // exercise GET and HEAD independently because their transmission differs
    for operation in BACKEND_HTTP_OPERATIONS
        .iter()
        .filter(|operation| selected_surface(operation.surface))
    {
        declarations += 1;
        let target = sample_path(operation.path);
        // exercise every exact generated method registration
        for method in operation.methods {
            methods += 1;
            let ingress = bound(method, &target);
            let resolution = resolve(&ingress);
            let AdminBusinessDispatch::Route(route) =
                dispatch_admin_business_ordinary(&resolution, input_for(operation.id))
            else {
                panic!("{method} {target} did not dispatch");
            };
            assert_eq!(route.operation().id, operation.id);
            assert_eq!(route.family(), expected_family(operation.id));
            assert_eq!(route.method(), expected_method(method));
            assert_eq!(route.method().as_str(), *method);
            assert_eq!(route.operation().auth, "bearer-owner-admin");
            assert!(route.operation().policy.contains(&"route-class-rate-limit"));
            assert_eq!(
                route.operation().status,
                BackendHttpOperationStatus::InventoriedCurrentNodeBehavior
            );
        }
    }
    assert_eq!(declarations, 23);
    assert_eq!(methods, 27);
}

// actual component decoding precedes targeted notification handler selection
#[test]
fn preserves_decoded_targeted_subject() {
    let ingress = bound(
        "POST",
        "/api/admin/notifications/targeted/auth0%7Cfixture%2Fchild/preview",
    );
    let resolution = resolve(&ingress);
    let AdminBusinessDispatch::Route(AdminBusinessRoute::NotificationPolicy(route)) =
        dispatch_admin_business_ordinary(
            &resolution,
            AdminBusinessDispatchInput {
                body: AdminBusinessDispatchBody::AdminConfirmation(
                    AdminTypedConfirmationBody::Other,
                ),
                ..AdminBusinessDispatchInput::without_body()
            },
        )
    else {
        panic!("targeted notification did not dispatch");
    };
    let AdminNotificationPolicyDispatchRequest::TargetedPreview { subject, .. } = route.request
    else {
        panic!("wrong targeted notification owner");
    };
    assert_eq!(subject, "auth0|fixture/child");
}

// decoded leaderboard query values remain attached to the exact subject read
#[test]
fn preserves_leaderboard_subject_query() {
    let ingress = bound("GET", "/api/admin/leaderboards/subjects/auth0%7Cfixture");
    let resolution = resolve(&ingress);
    let AdminBusinessDispatch::Route(AdminBusinessRoute::LeaderboardModeration(route)) =
        dispatch_admin_business_ordinary(
            &resolution,
            AdminBusinessDispatchInput {
                body: AdminBusinessDispatchBody::None,
                leaderboard_subject_query: AdminLeaderboardSubjectQuery {
                    limit: AdminLeaderboardQueryValue::String("17".into()),
                    offset: AdminLeaderboardQueryValue::Strings(vec!["1".into(), "2".into()]),
                },
            },
        )
    else {
        panic!("leaderboard subject did not dispatch");
    };
    let AdminLeaderboardModerationDispatchRequest::Subject { subject, query } = route.request
    else {
        panic!("wrong leaderboard subject owner");
    };
    assert_eq!(subject, "auth0|fixture");
    assert_eq!(query.limit, AdminLeaderboardQueryValue::String("17".into()));
    assert_eq!(
        query.offset,
        AdminLeaderboardQueryValue::Strings(vec!["1".into(), "2".into()])
    );
}

// invalid component encoding remains owned by the ordinary route decoder
#[test]
fn malformed_parameter_is_a_nonterminal_handoff() {
    let ingress = bound("GET", "/api/admin/leaderboards/subjects/auth0%ZZfixture");
    let resolution = resolve(&ingress);
    assert!(matches!(
        dispatch_admin_business_ordinary(&resolution, AdminBusinessDispatchInput::without_body()),
        AdminBusinessDispatch::Handoff(AdminBusinessDispatchHandoff::RouteParameters(
            RouteParameterDecodeError::InvalidEscape
        ))
    ));
}

// missing typed bodies return to the common JSON decoder without a route response
#[test]
fn missing_confirmation_body_is_a_nonterminal_handoff() {
    let ingress = bound("POST", "/api/admin/notifications/broadcast/send");
    let resolution = resolve(&ingress);
    assert!(matches!(
        dispatch_admin_business_ordinary(&resolution, AdminBusinessDispatchInput::without_body()),
        AdminBusinessDispatch::Handoff(AdminBusinessDispatchHandoff::BodyDecoder(
            AdminBusinessBodyProfile::AdminConfirmation
        ))
    ));
}

// other generated owner routers remain available to their separate dispatch owners
#[test]
fn unrelated_owner_route_is_a_nonterminal_handoff() {
    let ingress = bound("GET", "/api/admin/operations");
    let resolution = resolve(&ingress);
    assert!(matches!(
        dispatch_admin_business_ordinary(&resolution, AdminBusinessDispatchInput::without_body()),
        AdminBusinessDispatch::Handoff(AdminBusinessDispatchHandoff::NotAdminBusinessOperation)
    ));
}

/// poll one fixture future that deliberately contains no asynchronous I/O.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    // immediate fixtures must never require an executor
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("unexpected pending admin dispatch fixture"),
    }
}

struct AuthFixture;

impl AuthEffects for AuthFixture {
    type Error = ();

    /// return one validated fixture owner through the shared auth boundary.
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        request: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        assert_eq!(mode, AuthMode::Required);
        ready(Ok(ValidatedJwt {
            subject: Some(SUBJECT.into()),
            issued_at_seconds: Some(1_777_777_777.0),
            access_token: request.authorization,
        }))
    }

    /// keep the fixture token above the revocation watermark.
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        assert_eq!(subject, SUBJECT);
        assert_eq!(issued_at_seconds, 1_777_777_777.0);
        ready(Ok(false))
    }
}

/// obtain one unforgeable user from the shared required-auth boundary.
fn owner_user() -> AuthorizedUser<'static> {
    let decision = settle(authorize(
        AuthMode::Required,
        AuthInput {
            authorization: Some("owner-token"),
            dpop_proof: None,
            query_access_token: None,
            body_access_token: None,
            form_encoded: false,
            method: "GET",
            request_url: "https://fixture.invalid/api/admin/content",
        },
        &mut AuthFixture,
    ))
    .expect("fixture authorization must succeed");
    // preserve only the verified user variant
    match decision {
        AuthDecision::User(user) => user,
        AuthDecision::Anonymous | AuthDecision::Unauthorized => {
            panic!("fixture authorization did not admit a user")
        }
    }
}

struct InertEffects {
    trace: Arc<Mutex<Vec<&'static str>>>,
}

impl OwnerIdentityEffects for InertEffects {
    type Error = ();

    /// return one stable positive-cache clock.
    fn now_ms(&self) -> u64 {
        1_800_000_000_000
    }

    /// resolve the token-bound owner without any network request.
    fn user_info<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        assert_eq!(access_token, "owner-token");
        self.trace.lock().unwrap().push("owner");
        ready(Ok(OwnerIdentity {
            email: Some("ANSTOSA@gmail.com".into()),
            subject: SUBJECT.into(),
        }))
    }

    /// reject the unused compatibility lookup without external I/O.
    fn user_email<'effect>(
        &'effect self,
        _subject: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        ready(Err(()))
    }
}

impl AdminConfirmationComparison for InertEffects {
    /// compare the complete confirmation bytes in the inert fixture.
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool {
        self.trace.lock().unwrap().push("confirmation");
        provided == expected
    }
}

/// build one empty but complete content projection.
fn content() -> AdminContent {
    AdminContent {
        announcements: Vec::new(),
        crawler_policy: CrawlerPolicy {
            ai_crawlers: CrawlerAccess::Disallow,
            disallow_paths: Vec::new(),
        },
        leaderboard_indexing_enabled: false,
        leaderboard_sharing_enabled: false,
        maintenance: MaintenanceBanner {
            enabled: false,
            message: String::new(),
        },
    }
}

impl AdminContentPolicyEffects for InertEffects {
    type ReadError = ();

    /// return one inert complete content projection.
    fn get_admin_content(
        &self,
    ) -> impl Future<Output = Result<AdminContent, Self::ReadError>> + Send {
        self.trace.lock().unwrap().push("content");
        ready(Ok(content()))
    }

    /// refuse the unused announcement creation effect.
    fn create_announcement(
        &self,
        _body: AdminContentObject,
    ) -> impl Future<Output = Result<AdminAnnouncement, AdminContentMutationFailure>> + Send {
        ready(Err(AdminContentMutationFailure::NonError))
    }

    /// refuse the unused announcement update effect.
    fn save_announcement<'effect>(
        &'effect self,
        _id: &'effect str,
        _body: AdminContentObject,
    ) -> impl Future<Output = Result<AdminAnnouncement, AdminContentMutationFailure>> + Send + 'effect
    {
        ready(Err(AdminContentMutationFailure::NonError))
    }

    /// refuse the unused maintenance mutation effect.
    fn set_maintenance(
        &self,
        _body: AdminContentObject,
    ) -> impl Future<Output = Result<MaintenanceBanner, AdminContentMutationFailure>> + Send {
        ready(Err(AdminContentMutationFailure::NonError))
    }

    /// refuse the unused combined settings mutation effect.
    fn save_site_settings(
        &self,
        _body: AdminContentObject,
    ) -> impl Future<Output = Result<SiteSettings, AdminContentMutationFailure>> + Send {
        ready(Err(AdminContentMutationFailure::NonError))
    }

    /// refuse the unused crawler mutation effect.
    fn set_crawler_policy(
        &self,
        _body: AdminContentObject,
    ) -> impl Future<Output = Result<CrawlerPolicy, AdminContentMutationFailure>> + Send {
        ready(Err(AdminContentMutationFailure::NonError))
    }

    /// refuse the unused discovery mutation effect.
    fn set_leaderboard_discovery(
        &self,
        _body: AdminContentObject,
    ) -> impl Future<Output = Result<LeaderboardDiscovery, AdminContentMutationFailure>> + Send
    {
        ready(Err(AdminContentMutationFailure::NonError))
    }
}

/// build one zeroed aggregate notification dashboard.
fn dashboard() -> NotificationDashboard {
    let push = NotificationChannelDashboard {
        in_flight: 0.0,
        queue_state: NotificationQueueState::Active,
        queued: 0.0,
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

impl AdminNotificationPolicyEffects for InertEffects {
    type ServiceError = ();

    /// return one inert aggregate dashboard.
    fn notification_dashboard(
        &self,
    ) -> impl Future<Output = Result<NotificationDashboard, Self::ServiceError>> + Send {
        self.trace.lock().unwrap().push("dashboard");
        ready(Ok(dashboard()))
    }

    /// refuse the unused notification policy mutation.
    fn set_notifications_paused(
        &self,
        _paused: bool,
    ) -> impl Future<Output = Result<NotificationPolicy, Self::ServiceError>> + Send {
        ready(Err(()))
    }

    /// refuse the unused recipient count query.
    fn preview_notification(
        &self,
        _input: AdminNotificationPreviewInput,
    ) -> impl Future<Output = Result<AdminNotificationPreview, Self::ServiceError>> + Send {
        ready(Err(()))
    }
}

impl AdminNotificationSendEffects for InertEffects {
    type SendError = ();

    /// record one inert final-service acceptance without provider delivery.
    fn send_admin_notification(
        &self,
        input: AdminNotificationSendInput,
    ) -> impl Future<Output = Result<AdminNotificationSendResult, Self::SendError>> + Send {
        assert_eq!(input.title, "Notice");
        assert_eq!(input.body, "Body");
        self.trace.lock().unwrap().push("send");
        ready(Ok(AdminNotificationSendResult {
            accepted_count: 0.0,
            delivery: AdminNotificationDelivery::NotConfirmed,
            not_submitted_count: 1.0,
            unknown_count: 0.0,
            recipient_count: 1.0,
        }))
    }
}

impl AdminLeaderboardModerationEffects for InertEffects {
    type ServiceError = ();

    /// return one inert aggregate metrics projection.
    fn leaderboard_metrics(
        &self,
    ) -> impl Future<Output = Result<AdminLeaderboardMetrics, Self::ServiceError>> + Send {
        self.trace.lock().unwrap().push("metrics");
        ready(Ok(AdminLeaderboardMetrics {
            opted_out_profiles: 0.0,
            participants: 0.0,
            terminal_checkins: 0.0,
            vessel_checkins: 0.0,
        }))
    }

    /// refuse the unused subject support read.
    fn leaderboard_subject_state<'effect>(
        &'effect self,
        _request: AdminLeaderboardSubjectRequest<'effect>,
    ) -> impl Future<Output = Result<AdminLeaderboardSubjectState, Self::ServiceError>> + Send + 'effect
    {
        ready(Err(()))
    }

    /// refuse the unused check-in deletion.
    fn delete_leaderboard_checkin<'effect>(
        &'effect self,
        _id: &'effect str,
    ) -> impl Future<Output = Result<AdminLeaderboardDeleteResult, Self::ServiceError>> + Send + 'effect
    {
        ready(Err(()))
    }

    /// refuse the unused subject visibility mutation.
    fn set_leaderboard_profile_hidden<'effect>(
        &'effect self,
        _subject: &'effect str,
        _hidden: bool,
    ) -> impl Future<Output = Result<AdminLeaderboardHiddenResult, Self::ServiceError>> + Send + 'effect
    {
        ready(Err(()))
    }

    /// refuse the unused subject reset mutation.
    fn reset_leaderboard_profile<'effect>(
        &'effect self,
        _subject: &'effect str,
    ) -> impl Future<Output = Result<AdminLeaderboardResetResult, Self::ServiceError>> + Send + 'effect
    {
        ready(Err(()))
    }

    /// keep the unused operation registry closed.
    fn is_admin_operation_name(&self, _operation: AdminOperationName) -> bool {
        false
    }

    /// refuse the unused rebuild request.
    fn run_admin_operation(
        &self,
        _operation: AdminOperationName,
    ) -> impl Future<Output = Result<AdminOperationRunResult, Self::ServiceError>> + Send {
        ready(Err(()))
    }
}

/// build one exact typed confirmation plus valid notification content.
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

/// return one final status while recording its sampling order.
fn status(trace: Arc<Mutex<Vec<&'static str>>>) -> impl FnOnce() -> WsfStatus {
    move || {
        trace.lock().unwrap().push("status");
        READY
    }
}

// representative reads execute through owner auth, actual effects, and final status sampling
#[test]
fn executes_representative_content_notification_and_moderation_reads() {
    let user = owner_user();
    // execute one read from each installed source router
    for (method, target, expected_effect) in [
        ("GET", "/api/admin/content", "content"),
        ("HEAD", "/api/admin/notifications", "dashboard"),
        ("GET", "/api/admin/leaderboards/metrics", "metrics"),
    ] {
        let ingress = bound(method, target);
        let resolution = resolve(&ingress);
        let AdminBusinessDispatch::Route(route) = dispatch_admin_business_ordinary(
            &resolution,
            AdminBusinessDispatchInput::without_body(),
        ) else {
            panic!("representative read did not dispatch");
        };
        let trace = Arc::new(Mutex::new(Vec::new()));
        let effects = InertEffects {
            trace: Arc::clone(&trace),
        };
        // execute through the concrete route type selected above
        let response_status = match route {
            AdminBusinessRoute::Content(route) => {
                settle(route.execute(
                    &OwnerAuthorizer::new(),
                    &user,
                    &effects,
                    status(Arc::clone(&trace)),
                ))
                .unwrap()
                .metadata
                .status
            }
            AdminBusinessRoute::NotificationPolicy(route) => {
                settle(route.execute(
                    &OwnerAuthorizer::new(),
                    &user,
                    &effects,
                    status(Arc::clone(&trace)),
                ))
                .unwrap()
                .metadata
                .status
            }
            AdminBusinessRoute::LeaderboardModeration(route) => {
                settle(route.execute(
                    &OwnerAuthorizer::new(),
                    &user,
                    &effects,
                    status(Arc::clone(&trace)),
                ))
                .unwrap()
                .metadata
                .status
            }
            AdminBusinessRoute::NotificationSend(_) => panic!("read selected send owner"),
        };
        assert_eq!(response_status, 200);
        assert_eq!(
            &*trace.lock().unwrap(),
            &["owner", expected_effect, "status"]
        );
    }
}

// a typed body reaches the existing final notification service without physical delivery
#[test]
fn executes_inert_notification_send_through_actual_wire_owner() {
    let ingress = bound("POST", "/api/admin/notifications/broadcast/send");
    let resolution = resolve(&ingress);
    let AdminBusinessDispatch::Route(AdminBusinessRoute::NotificationSend(route)) =
        dispatch_admin_business_ordinary(
            &resolution,
            AdminBusinessDispatchInput {
                body: AdminBusinessDispatchBody::AdminConfirmation(confirmed(
                    "send-broadcast-notification",
                    "notification:broadcast",
                )),
                ..AdminBusinessDispatchInput::without_body()
            },
        )
    else {
        panic!("broadcast send did not dispatch");
    };
    let trace = Arc::new(Mutex::new(Vec::new()));
    let effects = InertEffects {
        trace: Arc::clone(&trace),
    };
    let response = settle(route.execute(
        &OwnerAuthorizer::new(),
        &owner_user(),
        &effects,
        status(Arc::clone(&trace)),
    ))
    .unwrap();
    assert_eq!(response.metadata.status, 200);
    assert_eq!(
        &*trace.lock().unwrap(),
        &["owner", "confirmation", "send", "status"]
    );
}
