//! Bind canonical content, notification, and leaderboard-admin registrations to their handlers.
//!
//! This boundary does not replace bearer authentication, the route-class limiter, common JSON
//! decoding, or response emission. It retains their generated registration contract, consumes only
//! a sealed ordinary resolution plus typed decoded input, and returns missing prerequisites as
//! nonterminal handoffs.

#[path = "admin_business_mutation_selectors.rs"]
mod mutation_selectors;
pub(super) use mutation_selectors::{
    select_admin_leaderboard_mutation, select_admin_notification_policy_mutation,
    select_admin_notification_preview, select_admin_notification_send,
};

use crate::{
    contract::{
        WsfStatus,
        generated_backend_operations::{BackendHttpOperation, BackendHttpOperationStatus},
    },
    http::{
        admin_typed_confirmation::AdminTypedConfirmationBody, application_auth::AuthorizedUser,
        application_owner::OwnerAuthorizer,
    },
};

use super::{
    admin_content_policy::AdminContentPolicyEffects,
    admin_content_route_wire::{
        AdminContentWireResponse, create_admin_announcement_route, read_admin_content_route,
        update_admin_announcement_route, update_admin_crawler_policy_route,
        update_admin_leaderboard_discovery_route, update_admin_maintenance_route,
        update_admin_site_settings_route,
    },
    admin_leaderboard_moderation::{
        AdminLeaderboardModerationEffects, AdminLeaderboardQueryValue, AdminLeaderboardSubjectQuery,
    },
    admin_leaderboard_moderation_route_wire::{
        AdminLeaderboardModerationWireResponse, delete_admin_leaderboard_checkin_route,
        hide_admin_leaderboard_subject_route, opt_out_admin_leaderboard_subject_route,
        read_admin_leaderboard_metrics_route, read_admin_leaderboard_subject_route,
        rebuild_admin_leaderboard_route, reset_admin_leaderboard_subject_route,
    },
    admin_notification_policy::AdminNotificationPolicyEffects,
    admin_notification_route_wire::{
        AdminNotificationWireResponse, pause_admin_notifications_route,
        preview_admin_notification_broadcast_route, preview_admin_notification_targeted_route,
        preview_admin_notification_test_route, read_admin_notification_dashboard_route,
        resume_admin_notifications_route, send_admin_notification_broadcast_route,
        send_admin_notification_targeted_route, send_admin_notification_test_route,
    },
    admin_notification_send::AdminNotificationSendEffects,
    ordinary_api_dispatch::{
        DecodedRouteParameter, OrdinaryApiEndpoint, OrdinaryApiResolution,
        OrdinaryApiResolutionKind, RouteParameterDecodeError,
    },
    public_schedule_json::ScheduleWireError,
};

const CONTENT_READ: &str = "http.api-admin-content.get.api-admin-content";
const CONTENT_CREATE_ANNOUNCEMENT: &str =
    "http.api-admin-content.post.api-admin-content-announcements";
const CONTENT_UPDATE_ANNOUNCEMENT: &str =
    "http.api-admin-content.put.api-admin-content-announcements-id";
const CONTENT_UPDATE_MAINTENANCE: &str = "http.api-admin-content.put.api-admin-content-maintenance";
const CONTENT_UPDATE_SETTINGS: &str = "http.api-admin-content.put.api-admin-content-settings";
const CONTENT_UPDATE_CRAWLER: &str = "http.api-admin-content.put.api-admin-content-crawler-policy";
const CONTENT_UPDATE_LEADERBOARD_DISCOVERY: &str =
    "http.api-admin-content.put.api-admin-content-leaderboard-discovery";

const NOTIFICATION_DASHBOARD: &str = "http.api-admin-notifications.get.api-admin-notifications";
const NOTIFICATION_PAUSE: &str = "http.api-admin-notifications.post.api-admin-notifications-pause";
const NOTIFICATION_RESUME: &str =
    "http.api-admin-notifications.post.api-admin-notifications-resume";
const NOTIFICATION_BROADCAST_PREVIEW: &str =
    "http.api-admin-notifications.post.api-admin-notifications-broadcast-preview";
const NOTIFICATION_BROADCAST_SEND: &str =
    "http.api-admin-notifications.post.api-admin-notifications-broadcast-send";
const NOTIFICATION_TARGETED_PREVIEW: &str =
    "http.api-admin-notifications.post.api-admin-notifications-targeted-subject-preview";
const NOTIFICATION_TARGETED_SEND: &str =
    "http.api-admin-notifications.post.api-admin-notifications-targeted-subject-send";
const NOTIFICATION_TEST_PREVIEW: &str =
    "http.api-admin-notifications.post.api-admin-notifications-test-preview";
const NOTIFICATION_TEST_SEND: &str =
    "http.api-admin-notifications.post.api-admin-notifications-test-send";

const LEADERBOARD_METRICS: &str = "http.api-admin-leaderboards.get.api-admin-leaderboards-metrics";
const LEADERBOARD_SUBJECT: &str =
    "http.api-admin-leaderboards.get.api-admin-leaderboards-subjects-subject";
const LEADERBOARD_DELETE_CHECKIN: &str =
    "http.api-admin-leaderboards.delete.api-admin-leaderboards-checkins-id";
const LEADERBOARD_HIDE: &str =
    "http.api-admin-leaderboards.post.api-admin-leaderboards-subjects-subject-hide";
const LEADERBOARD_OPT_OUT: &str =
    "http.api-admin-leaderboards.post.api-admin-leaderboards-subjects-subject-opt-out";
const LEADERBOARD_RESET: &str =
    "http.api-admin-leaderboards.post.api-admin-leaderboards-subjects-subject-reset";
const LEADERBOARD_REBUILD: &str = "http.api-admin-leaderboards.post.api-admin-leaderboards-rebuild";

/// decoded body variants supplied by the existing common JSON boundary.
pub enum AdminBusinessDispatchBody {
    None,
    AdminConfirmation(AdminTypedConfirmationBody),
}

/// typed request values retained after common body and query decoding.
pub struct AdminBusinessDispatchInput {
    pub body: AdminBusinessDispatchBody,
    pub leaderboard_subject_query: AdminLeaderboardSubjectQuery,
}

impl AdminBusinessDispatchInput {
    /// construct source defaults for a route without a body or subject query.
    pub fn without_body() -> Self {
        Self {
            body: AdminBusinessDispatchBody::None,
            leaderboard_subject_query: AdminLeaderboardSubjectQuery {
                limit: AdminLeaderboardQueryValue::Missing,
                offset: AdminLeaderboardQueryValue::Missing,
            },
        }
    }
}

/// body ownership still owed by the common JSON decoder.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminBusinessBodyProfile {
    AdminConfirmation,
}

/// one nonterminal return to an already-installed middleware or decoder owner.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminBusinessDispatchHandoff {
    OrdinaryMiddleware,
    NotAdminBusinessOperation,
    RouteParameters(RouteParameterDecodeError),
    MissingRouteParameter(&'static str),
    BodyDecoder(AdminBusinessBodyProfile),
}

/// exact source route family selected from a canonical registration.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminBusinessRouteFamily {
    Content,
    Notifications,
    LeaderboardModeration,
}

/// exact registered method retained for response transmission and auditing.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminBusinessMethod {
    Delete,
    Get,
    Head,
    Post,
    Put,
}

impl AdminBusinessMethod {
    /// return the canonical method token selected by the ordinary resolver.
    pub const fn as_str(self) -> &'static str {
        // preserve every registered method spelling
        match self {
            Self::Delete => "DELETE",
            Self::Get => "GET",
            Self::Head => "HEAD",
            Self::Post => "POST",
            Self::Put => "PUT",
        }
    }

    /// parse only methods declared by these three source routers.
    fn parse(value: &str) -> Option<Self> {
        // reject invented or middleware-owned methods
        match value {
            "DELETE" => Some(Self::Delete),
            "GET" => Some(Self::Get),
            "HEAD" => Some(Self::Head),
            "POST" => Some(Self::Post),
            "PUT" => Some(Self::Put),
            _ => None,
        }
    }
}

/// a canonical business-admin route ready for its current handler, or a handoff.
pub enum AdminBusinessDispatch {
    Route(AdminBusinessRoute),
    Handoff(AdminBusinessDispatchHandoff),
}

/// every selected business-admin registration grouped by its actual wire owner.
pub enum AdminBusinessRoute {
    Content(AdminContentDispatchRoute),
    NotificationPolicy(AdminNotificationPolicyDispatchRoute),
    NotificationSend(AdminNotificationSendDispatchRoute),
    LeaderboardModeration(AdminLeaderboardModerationDispatchRoute),
}

impl AdminBusinessRoute {
    /// return the source route family without consuming decoded request values.
    pub const fn family(&self) -> AdminBusinessRouteFamily {
        // group only by the three installed source routers
        match self {
            Self::Content(_) => AdminBusinessRouteFamily::Content,
            Self::NotificationPolicy(_) | Self::NotificationSend(_) => {
                AdminBusinessRouteFamily::Notifications
            }
            Self::LeaderboardModeration(_) => AdminBusinessRouteFamily::LeaderboardModeration,
        }
    }

    /// return the exact generated registration retained by the sealed resolver.
    pub const fn operation(&self) -> &'static BackendHttpOperation {
        // retain the original registration identity
        match self {
            Self::Content(route) => route.operation,
            Self::NotificationPolicy(route) => route.operation,
            Self::NotificationSend(route) => route.operation,
            Self::LeaderboardModeration(route) => route.operation,
        }
    }

    /// return the exact request method selected by the sealed resolver.
    pub const fn method(&self) -> AdminBusinessMethod {
        // retain GET and implicit HEAD separately
        match self {
            Self::Content(route) => route.method,
            Self::NotificationPolicy(route) => route.method,
            Self::NotificationSend(route) => route.method,
            Self::LeaderboardModeration(route) => route.method,
        }
    }
}

enum AdminContentDispatchRequest {
    Read,
    CreateAnnouncement(AdminTypedConfirmationBody),
    UpdateAnnouncement {
        id: String,
        body: AdminTypedConfirmationBody,
    },
    UpdateMaintenance(AdminTypedConfirmationBody),
    UpdateSettings(AdminTypedConfirmationBody),
    UpdateCrawlerPolicy(AdminTypedConfirmationBody),
    UpdateLeaderboardDiscovery(AdminTypedConfirmationBody),
}

/// one content registration retaining its decoded route and confirmation input.
pub struct AdminContentDispatchRoute {
    operation: &'static BackendHttpOperation,
    method: AdminBusinessMethod,
    request: AdminContentDispatchRequest,
}

impl AdminContentDispatchRoute {
    /// Return the exact selected write method without exposing route internals.
    pub(super) const fn method(&self) -> AdminBusinessMethod {
        self.method
    }

    /// execute the exact existing content wire function selected by registration identity.
    pub async fn execute<E, S>(
        self,
        authorizer: &OwnerAuthorizer,
        user: &AuthorizedUser<'_>,
        effects: &E,
        status: S,
    ) -> Result<AdminContentWireResponse, ScheduleWireError>
    where
        E: AdminContentPolicyEffects,
        S: FnOnce() -> WsfStatus,
    {
        // call only the source function selected during dispatch
        match self.request {
            AdminContentDispatchRequest::Read => {
                read_admin_content_route(authorizer, user, effects, status).await
            }
            AdminContentDispatchRequest::CreateAnnouncement(body) => {
                create_admin_announcement_route(authorizer, user, body, effects, status).await
            }
            AdminContentDispatchRequest::UpdateAnnouncement { id, body } => {
                update_admin_announcement_route(authorizer, user, &id, body, effects, status).await
            }
            AdminContentDispatchRequest::UpdateMaintenance(body) => {
                update_admin_maintenance_route(authorizer, user, body, effects, status).await
            }
            AdminContentDispatchRequest::UpdateSettings(body) => {
                update_admin_site_settings_route(authorizer, user, body, effects, status).await
            }
            AdminContentDispatchRequest::UpdateCrawlerPolicy(body) => {
                update_admin_crawler_policy_route(authorizer, user, body, effects, status).await
            }
            AdminContentDispatchRequest::UpdateLeaderboardDiscovery(body) => {
                update_admin_leaderboard_discovery_route(authorizer, user, body, effects, status)
                    .await
            }
        }
    }
}

/// Exact content mutation identity retained before typed input custody transfers.
enum AdminContentSelection {
    Read,
    CreateAnnouncement,
    UpdateAnnouncement(String),
    UpdateMaintenance,
    UpdateSettings,
    UpdateCrawlerPolicy,
    UpdateLeaderboardDiscovery,
}

/// Resolve one exact content registration before any typed input custody transfers.
fn select_admin_content_registration(
    resolution: &OrdinaryApiResolution<'_, '_>,
) -> Option<(
    &'static BackendHttpOperation,
    AdminBusinessMethod,
    AdminContentSelection,
)> {
    // require one generated endpoint before inspecting typed sidecar ownership
    let operation = match resolution.kind() {
        OrdinaryApiResolutionKind::Endpoint(OrdinaryApiEndpoint::Registered(operation)) => {
            operation
        }
        _ => return None,
    };
    let method_text = resolution.ingress().request().method;
    // retain the same outer security and registration contract as the general dispatcher
    if operation.surface != "api-admin-content" || !retains_outer_contract(operation, method_text) {
        return None;
    }
    let method = AdminBusinessMethod::parse(method_text)?;
    // identify the exact read or mutation before consuming the non-clone decoded input
    let selection = match (operation.id, method) {
        (CONTENT_READ, AdminBusinessMethod::Get | AdminBusinessMethod::Head) => {
            AdminContentSelection::Read
        }
        (CONTENT_CREATE_ANNOUNCEMENT, AdminBusinessMethod::Post) => {
            AdminContentSelection::CreateAnnouncement
        }
        (CONTENT_UPDATE_ANNOUNCEMENT, AdminBusinessMethod::Put) => {
            // decode the only mutation parameter while the complete input remains returnable
            let parameters = match resolution.decode_parameters() {
                Ok(parameters) => parameters,
                Err(_) => return None,
            };
            let id = match parameter(&parameters, "id") {
                Ok(id) => id,
                Err(_) => return None,
            };
            AdminContentSelection::UpdateAnnouncement(id)
        }
        (CONTENT_UPDATE_MAINTENANCE, AdminBusinessMethod::Put) => {
            AdminContentSelection::UpdateMaintenance
        }
        (CONTENT_UPDATE_SETTINGS, AdminBusinessMethod::Put) => {
            AdminContentSelection::UpdateSettings
        }
        (CONTENT_UPDATE_CRAWLER, AdminBusinessMethod::Put) => {
            AdminContentSelection::UpdateCrawlerPolicy
        }
        (CONTENT_UPDATE_LEADERBOARD_DISCOVERY, AdminBusinessMethod::Put) => {
            AdminContentSelection::UpdateLeaderboardDiscovery
        }
        _ => return None,
    };
    Some((operation, method, selection))
}

/// Bind one preselected content registration while preserving mismatched input intact.
fn bind_admin_content_selection(
    operation: &'static BackendHttpOperation,
    method: AdminBusinessMethod,
    selection: AdminContentSelection,
    input: AdminBusinessDispatchInput,
) -> Result<AdminContentDispatchRoute, AdminBusinessDispatchInput> {
    // a content read accepts only the no-body decoder profile used by its actual caller
    if matches!(&selection, AdminContentSelection::Read) {
        // preserve any mismatched non-clone sidecar for its independent decoder owner
        if !matches!(&input.body, AdminBusinessDispatchBody::None) {
            return Err(input);
        }
        return Ok(AdminContentDispatchRoute {
            operation,
            method,
            request: AdminContentDispatchRequest::Read,
        });
    }
    // refuse a wrong decoder profile without discarding its original input owner
    if !matches!(&input.body, AdminBusinessDispatchBody::AdminConfirmation(_)) {
        return Err(input);
    }
    let AdminBusinessDispatchInput {
        body: AdminBusinessDispatchBody::AdminConfirmation(body),
        ..
    } = input
    else {
        unreachable!("confirmation profile checked before custody transfer")
    };
    // transfer the body once into only the preselected content mutation owner
    let request = match selection {
        AdminContentSelection::Read => {
            unreachable!("content read returned before mutation input transfer")
        }
        AdminContentSelection::CreateAnnouncement => {
            AdminContentDispatchRequest::CreateAnnouncement(body)
        }
        AdminContentSelection::UpdateAnnouncement(id) => {
            AdminContentDispatchRequest::UpdateAnnouncement { id, body }
        }
        AdminContentSelection::UpdateMaintenance => {
            AdminContentDispatchRequest::UpdateMaintenance(body)
        }
        AdminContentSelection::UpdateSettings => AdminContentDispatchRequest::UpdateSettings(body),
        AdminContentSelection::UpdateCrawlerPolicy => {
            AdminContentDispatchRequest::UpdateCrawlerPolicy(body)
        }
        AdminContentSelection::UpdateLeaderboardDiscovery => {
            AdminContentDispatchRequest::UpdateLeaderboardDiscovery(body)
        }
    };
    Ok(AdminContentDispatchRoute {
        operation,
        method,
        request,
    })
}

/// Select any canonical content registration while returning every unconsumed input intact.
pub(super) fn select_admin_content(
    resolution: &OrdinaryApiResolution<'_, '_>,
    input: AdminBusinessDispatchInput,
) -> Result<AdminContentDispatchRoute, AdminBusinessDispatchInput> {
    let Some((operation, method, selection)) = select_admin_content_registration(resolution) else {
        return Err(input);
    };
    bind_admin_content_selection(operation, method, selection, input)
}

/// Select only a canonical content mutation while returning every unconsumed input intact.
pub(super) fn select_admin_content_mutation(
    resolution: &OrdinaryApiResolution<'_, '_>,
    input: AdminBusinessDispatchInput,
) -> Result<AdminContentDispatchRoute, AdminBusinessDispatchInput> {
    let Some((operation, method, selection)) = select_admin_content_registration(resolution) else {
        return Err(input);
    };
    // leave bodyless content reads with their independent terminal owner and original input
    if matches!(&selection, AdminContentSelection::Read) {
        return Err(input);
    }
    bind_admin_content_selection(operation, method, selection, input)
}

enum AdminNotificationPolicyDispatchRequest {
    Dashboard,
    Pause(AdminTypedConfirmationBody),
    Resume(AdminTypedConfirmationBody),
    BroadcastPreview(AdminTypedConfirmationBody),
    TargetedPreview {
        subject: String,
        body: AdminTypedConfirmationBody,
    },
    TestPreview(AdminTypedConfirmationBody),
}

/// one notification policy registration retaining its decoded input.
pub struct AdminNotificationPolicyDispatchRoute {
    operation: &'static BackendHttpOperation,
    method: AdminBusinessMethod,
    request: AdminNotificationPolicyDispatchRequest,
}

impl AdminNotificationPolicyDispatchRoute {
    /// retain the exact selected registration for route response identity
    pub const fn operation(&self) -> &'static BackendHttpOperation {
        self.operation
    }

    /// retain the exact selected method for response finalization
    pub const fn method(&self) -> AdminBusinessMethod {
        self.method
    }

    /// execute the exact existing notification policy wire function.
    pub async fn execute<E, S>(
        self,
        authorizer: &OwnerAuthorizer,
        user: &AuthorizedUser<'_>,
        effects: &E,
        status: S,
    ) -> Result<AdminNotificationWireResponse, ScheduleWireError>
    where
        E: AdminNotificationPolicyEffects,
        S: FnOnce() -> WsfStatus,
    {
        // call only the source function selected during dispatch
        match self.request {
            AdminNotificationPolicyDispatchRequest::Dashboard => {
                read_admin_notification_dashboard_route(authorizer, user, effects, status).await
            }
            AdminNotificationPolicyDispatchRequest::Pause(body) => {
                pause_admin_notifications_route(authorizer, user, body, effects, status).await
            }
            AdminNotificationPolicyDispatchRequest::Resume(body) => {
                resume_admin_notifications_route(authorizer, user, body, effects, status).await
            }
            AdminNotificationPolicyDispatchRequest::BroadcastPreview(body) => {
                preview_admin_notification_broadcast_route(authorizer, user, body, effects, status)
                    .await
            }
            AdminNotificationPolicyDispatchRequest::TargetedPreview { subject, body } => {
                preview_admin_notification_targeted_route(
                    authorizer, user, &subject, body, effects, status,
                )
                .await
            }
            AdminNotificationPolicyDispatchRequest::TestPreview(body) => {
                preview_admin_notification_test_route(authorizer, user, body, effects, status).await
            }
        }
    }
}

enum AdminNotificationSendDispatchRequest {
    Broadcast(AdminTypedConfirmationBody),
    Targeted {
        subject: String,
        body: AdminTypedConfirmationBody,
    },
    Test(AdminTypedConfirmationBody),
}

/// one final notification send registration retaining its decoded input.
pub struct AdminNotificationSendDispatchRoute {
    operation: &'static BackendHttpOperation,
    method: AdminBusinessMethod,
    request: AdminNotificationSendDispatchRequest,
}

impl AdminNotificationSendDispatchRoute {
    /// retain the exact selected registration for route response identity
    pub const fn operation(&self) -> &'static BackendHttpOperation {
        self.operation
    }

    /// retain the exact selected method for response finalization
    pub const fn method(&self) -> AdminBusinessMethod {
        self.method
    }

    /// execute the exact existing final notification service wire function.
    pub async fn execute<E, S>(
        self,
        authorizer: &OwnerAuthorizer,
        user: &AuthorizedUser<'_>,
        effects: &E,
        status: S,
    ) -> Result<AdminNotificationWireResponse, ScheduleWireError>
    where
        E: AdminNotificationSendEffects,
        S: FnOnce() -> WsfStatus,
    {
        // call only the source function selected during dispatch
        match self.request {
            AdminNotificationSendDispatchRequest::Broadcast(body) => {
                send_admin_notification_broadcast_route(authorizer, user, body, effects, status)
                    .await
            }
            AdminNotificationSendDispatchRequest::Targeted { subject, body } => {
                send_admin_notification_targeted_route(
                    authorizer, user, &subject, body, effects, status,
                )
                .await
            }
            AdminNotificationSendDispatchRequest::Test(body) => {
                send_admin_notification_test_route(authorizer, user, body, effects, status).await
            }
        }
    }
}

enum AdminLeaderboardModerationDispatchRequest {
    Metrics,
    Subject {
        subject: String,
        query: AdminLeaderboardSubjectQuery,
    },
    DeleteCheckin {
        id: String,
        body: AdminTypedConfirmationBody,
    },
    Hide {
        subject: String,
        body: AdminTypedConfirmationBody,
    },
    OptOut {
        subject: String,
        body: AdminTypedConfirmationBody,
    },
    Reset {
        subject: String,
        body: AdminTypedConfirmationBody,
    },
    Rebuild(AdminTypedConfirmationBody),
}

/// one leaderboard moderation registration retaining its decoded input.
pub struct AdminLeaderboardModerationDispatchRoute {
    operation: &'static BackendHttpOperation,
    method: AdminBusinessMethod,
    request: AdminLeaderboardModerationDispatchRequest,
}

impl AdminLeaderboardModerationDispatchRoute {
    /// retain the exact selected method for response finalization
    pub const fn method(&self) -> AdminBusinessMethod {
        self.method
    }

    /// execute the exact existing leaderboard moderation wire function.
    pub async fn execute<E, S>(
        self,
        authorizer: &OwnerAuthorizer,
        user: &AuthorizedUser<'_>,
        effects: &E,
        status: S,
    ) -> Result<AdminLeaderboardModerationWireResponse, ScheduleWireError>
    where
        E: AdminLeaderboardModerationEffects,
        S: FnOnce() -> WsfStatus,
    {
        // call only the source function selected during dispatch
        match self.request {
            AdminLeaderboardModerationDispatchRequest::Metrics => {
                read_admin_leaderboard_metrics_route(authorizer, user, effects, status).await
            }
            AdminLeaderboardModerationDispatchRequest::Subject { subject, query } => {
                read_admin_leaderboard_subject_route(
                    authorizer, user, &subject, &query, effects, status,
                )
                .await
            }
            AdminLeaderboardModerationDispatchRequest::DeleteCheckin { id, body } => {
                delete_admin_leaderboard_checkin_route(authorizer, user, &id, body, effects, status)
                    .await
            }
            AdminLeaderboardModerationDispatchRequest::Hide { subject, body } => {
                hide_admin_leaderboard_subject_route(
                    authorizer, user, &subject, body, effects, status,
                )
                .await
            }
            AdminLeaderboardModerationDispatchRequest::OptOut { subject, body } => {
                opt_out_admin_leaderboard_subject_route(
                    authorizer, user, &subject, body, effects, status,
                )
                .await
            }
            AdminLeaderboardModerationDispatchRequest::Reset { subject, body } => {
                reset_admin_leaderboard_subject_route(
                    authorizer, user, &subject, body, effects, status,
                )
                .await
            }
            AdminLeaderboardModerationDispatchRequest::Rebuild(body) => {
                rebuild_admin_leaderboard_route(authorizer, user, body, effects, status).await
            }
        }
    }
}

/// dispatch one sealed canonical business-admin operation without owning middleware errors.
pub fn dispatch_admin_business_ordinary(
    resolution: &OrdinaryApiResolution<'_, '_>,
    input: AdminBusinessDispatchInput,
) -> AdminBusinessDispatch {
    // accept only generated registered identities
    let operation = match resolution.kind() {
        OrdinaryApiResolutionKind::Endpoint(OrdinaryApiEndpoint::Registered(operation)) => {
            operation
        }
        _ => {
            return AdminBusinessDispatch::Handoff(
                AdminBusinessDispatchHandoff::OrdinaryMiddleware,
            );
        }
    };
    // leave unrelated owner-admin routers to their installed dispatch owners
    if !matches!(
        operation.surface,
        "api-admin-content" | "api-admin-notifications" | "api-admin-leaderboards"
    ) {
        return AdminBusinessDispatch::Handoff(
            AdminBusinessDispatchHandoff::NotAdminBusinessOperation,
        );
    }
    let method = resolution.ingress().request().method;
    // preserve the generated auth, rate, status, and method contract before handler selection
    if !retains_outer_contract(operation, method) {
        return AdminBusinessDispatch::Handoff(AdminBusinessDispatchHandoff::OrdinaryMiddleware);
    }
    // preserve decoder ownership
    let parameters = match resolution.decode_parameters() {
        Ok(parameters) => parameters,
        Err(error) => {
            return AdminBusinessDispatch::Handoff(AdminBusinessDispatchHandoff::RouteParameters(
                error,
            ));
        }
    };
    // reject undeclared methods
    let Some(method) = AdminBusinessMethod::parse(method) else {
        return AdminBusinessDispatch::Handoff(AdminBusinessDispatchHandoff::OrdinaryMiddleware);
    };
    dispatch_registered_admin_business(operation, method, &parameters, input)
}

/// bind one exact registration to its existing typed wire function.
fn dispatch_registered_admin_business(
    operation: &'static BackendHttpOperation,
    method: AdminBusinessMethod,
    parameters: &[DecodedRouteParameter<'_>],
    input: AdminBusinessDispatchInput,
) -> AdminBusinessDispatch {
    let AdminBusinessDispatchInput {
        body,
        leaderboard_subject_query,
    } = input;
    // select only exact registered identity and method pairs
    let route = match (operation.id, method) {
        (CONTENT_READ, AdminBusinessMethod::Get | AdminBusinessMethod::Head) => {
            AdminBusinessRoute::Content(AdminContentDispatchRoute {
                operation,
                method,
                request: AdminContentDispatchRequest::Read,
            })
        }
        (CONTENT_CREATE_ANNOUNCEMENT, AdminBusinessMethod::Post) => {
            // preserve typed body ownership
            let body = match confirmation_body(body) {
                Ok(body) => body,
                Err(handoff) => return AdminBusinessDispatch::Handoff(handoff),
            };
            AdminBusinessRoute::Content(AdminContentDispatchRoute {
                operation,
                method,
                request: AdminContentDispatchRequest::CreateAnnouncement(body),
            })
        }
        (CONTENT_UPDATE_ANNOUNCEMENT, AdminBusinessMethod::Put) => {
            // preserve decoded identifier
            let id = match parameter(parameters, "id") {
                Ok(id) => id,
                Err(handoff) => return AdminBusinessDispatch::Handoff(handoff),
            };
            // preserve typed body ownership
            let body = match confirmation_body(body) {
                Ok(body) => body,
                Err(handoff) => return AdminBusinessDispatch::Handoff(handoff),
            };
            AdminBusinessRoute::Content(AdminContentDispatchRoute {
                operation,
                method,
                request: AdminContentDispatchRequest::UpdateAnnouncement { id, body },
            })
        }
        (CONTENT_UPDATE_MAINTENANCE, AdminBusinessMethod::Put) => {
            // preserve typed body ownership
            let body = match confirmation_body(body) {
                Ok(body) => body,
                Err(handoff) => return AdminBusinessDispatch::Handoff(handoff),
            };
            AdminBusinessRoute::Content(AdminContentDispatchRoute {
                operation,
                method,
                request: AdminContentDispatchRequest::UpdateMaintenance(body),
            })
        }
        (CONTENT_UPDATE_SETTINGS, AdminBusinessMethod::Put) => {
            // preserve typed body ownership
            let body = match confirmation_body(body) {
                Ok(body) => body,
                Err(handoff) => return AdminBusinessDispatch::Handoff(handoff),
            };
            AdminBusinessRoute::Content(AdminContentDispatchRoute {
                operation,
                method,
                request: AdminContentDispatchRequest::UpdateSettings(body),
            })
        }
        (CONTENT_UPDATE_CRAWLER, AdminBusinessMethod::Put) => {
            // preserve typed body ownership
            let body = match confirmation_body(body) {
                Ok(body) => body,
                Err(handoff) => return AdminBusinessDispatch::Handoff(handoff),
            };
            AdminBusinessRoute::Content(AdminContentDispatchRoute {
                operation,
                method,
                request: AdminContentDispatchRequest::UpdateCrawlerPolicy(body),
            })
        }
        (CONTENT_UPDATE_LEADERBOARD_DISCOVERY, AdminBusinessMethod::Put) => {
            // preserve typed body ownership
            let body = match confirmation_body(body) {
                Ok(body) => body,
                Err(handoff) => return AdminBusinessDispatch::Handoff(handoff),
            };
            AdminBusinessRoute::Content(AdminContentDispatchRoute {
                operation,
                method,
                request: AdminContentDispatchRequest::UpdateLeaderboardDiscovery(body),
            })
        }
        (NOTIFICATION_DASHBOARD, AdminBusinessMethod::Get | AdminBusinessMethod::Head) => {
            AdminBusinessRoute::NotificationPolicy(AdminNotificationPolicyDispatchRoute {
                operation,
                method,
                request: AdminNotificationPolicyDispatchRequest::Dashboard,
            })
        }
        (NOTIFICATION_PAUSE, AdminBusinessMethod::Post) => {
            // preserve typed body ownership
            let body = match confirmation_body(body) {
                Ok(body) => body,
                Err(handoff) => return AdminBusinessDispatch::Handoff(handoff),
            };
            AdminBusinessRoute::NotificationPolicy(AdminNotificationPolicyDispatchRoute {
                operation,
                method,
                request: AdminNotificationPolicyDispatchRequest::Pause(body),
            })
        }
        (NOTIFICATION_RESUME, AdminBusinessMethod::Post) => {
            // preserve typed body ownership
            let body = match confirmation_body(body) {
                Ok(body) => body,
                Err(handoff) => return AdminBusinessDispatch::Handoff(handoff),
            };
            AdminBusinessRoute::NotificationPolicy(AdminNotificationPolicyDispatchRoute {
                operation,
                method,
                request: AdminNotificationPolicyDispatchRequest::Resume(body),
            })
        }
        (NOTIFICATION_BROADCAST_PREVIEW, AdminBusinessMethod::Post) => {
            // preserve typed body ownership
            let body = match confirmation_body(body) {
                Ok(body) => body,
                Err(handoff) => return AdminBusinessDispatch::Handoff(handoff),
            };
            AdminBusinessRoute::NotificationPolicy(AdminNotificationPolicyDispatchRoute {
                operation,
                method,
                request: AdminNotificationPolicyDispatchRequest::BroadcastPreview(body),
            })
        }
        (NOTIFICATION_TARGETED_PREVIEW, AdminBusinessMethod::Post) => {
            // preserve decoded subject
            let subject = match parameter(parameters, "subject") {
                Ok(subject) => subject,
                Err(handoff) => return AdminBusinessDispatch::Handoff(handoff),
            };
            // preserve typed body ownership
            let body = match confirmation_body(body) {
                Ok(body) => body,
                Err(handoff) => return AdminBusinessDispatch::Handoff(handoff),
            };
            AdminBusinessRoute::NotificationPolicy(AdminNotificationPolicyDispatchRoute {
                operation,
                method,
                request: AdminNotificationPolicyDispatchRequest::TargetedPreview { subject, body },
            })
        }
        (NOTIFICATION_TEST_PREVIEW, AdminBusinessMethod::Post) => {
            // preserve typed body ownership
            let body = match confirmation_body(body) {
                Ok(body) => body,
                Err(handoff) => return AdminBusinessDispatch::Handoff(handoff),
            };
            AdminBusinessRoute::NotificationPolicy(AdminNotificationPolicyDispatchRoute {
                operation,
                method,
                request: AdminNotificationPolicyDispatchRequest::TestPreview(body),
            })
        }
        (NOTIFICATION_BROADCAST_SEND, AdminBusinessMethod::Post) => {
            // preserve typed body ownership
            let body = match confirmation_body(body) {
                Ok(body) => body,
                Err(handoff) => return AdminBusinessDispatch::Handoff(handoff),
            };
            AdminBusinessRoute::NotificationSend(AdminNotificationSendDispatchRoute {
                operation,
                method,
                request: AdminNotificationSendDispatchRequest::Broadcast(body),
            })
        }
        (NOTIFICATION_TARGETED_SEND, AdminBusinessMethod::Post) => {
            // preserve decoded subject
            let subject = match parameter(parameters, "subject") {
                Ok(subject) => subject,
                Err(handoff) => return AdminBusinessDispatch::Handoff(handoff),
            };
            // preserve typed body ownership
            let body = match confirmation_body(body) {
                Ok(body) => body,
                Err(handoff) => return AdminBusinessDispatch::Handoff(handoff),
            };
            AdminBusinessRoute::NotificationSend(AdminNotificationSendDispatchRoute {
                operation,
                method,
                request: AdminNotificationSendDispatchRequest::Targeted { subject, body },
            })
        }
        (NOTIFICATION_TEST_SEND, AdminBusinessMethod::Post) => {
            // preserve typed body ownership
            let body = match confirmation_body(body) {
                Ok(body) => body,
                Err(handoff) => return AdminBusinessDispatch::Handoff(handoff),
            };
            AdminBusinessRoute::NotificationSend(AdminNotificationSendDispatchRoute {
                operation,
                method,
                request: AdminNotificationSendDispatchRequest::Test(body),
            })
        }
        (LEADERBOARD_METRICS, AdminBusinessMethod::Get | AdminBusinessMethod::Head) => {
            AdminBusinessRoute::LeaderboardModeration(AdminLeaderboardModerationDispatchRoute {
                operation,
                method,
                request: AdminLeaderboardModerationDispatchRequest::Metrics,
            })
        }
        (LEADERBOARD_SUBJECT, AdminBusinessMethod::Get | AdminBusinessMethod::Head) => {
            // preserve decoded subject
            let subject = match parameter(parameters, "subject") {
                Ok(subject) => subject,
                Err(handoff) => return AdminBusinessDispatch::Handoff(handoff),
            };
            AdminBusinessRoute::LeaderboardModeration(AdminLeaderboardModerationDispatchRoute {
                operation,
                method,
                request: AdminLeaderboardModerationDispatchRequest::Subject {
                    subject,
                    query: leaderboard_subject_query,
                },
            })
        }
        (LEADERBOARD_DELETE_CHECKIN, AdminBusinessMethod::Delete) => {
            // preserve decoded identifier
            let id = match parameter(parameters, "id") {
                Ok(id) => id,
                Err(handoff) => return AdminBusinessDispatch::Handoff(handoff),
            };
            // preserve typed body ownership
            let body = match confirmation_body(body) {
                Ok(body) => body,
                Err(handoff) => return AdminBusinessDispatch::Handoff(handoff),
            };
            AdminBusinessRoute::LeaderboardModeration(AdminLeaderboardModerationDispatchRoute {
                operation,
                method,
                request: AdminLeaderboardModerationDispatchRequest::DeleteCheckin { id, body },
            })
        }
        (LEADERBOARD_HIDE, AdminBusinessMethod::Post) => {
            // preserve selected mutation
            match leaderboard_subject_mutation_route(
                operation,
                method,
                parameters,
                body,
                LeaderboardSubjectMutation::Hide,
            ) {
                Ok(route) => route,
                Err(handoff) => return AdminBusinessDispatch::Handoff(handoff),
            }
        }
        (LEADERBOARD_OPT_OUT, AdminBusinessMethod::Post) => {
            // preserve selected mutation
            match leaderboard_subject_mutation_route(
                operation,
                method,
                parameters,
                body,
                LeaderboardSubjectMutation::OptOut,
            ) {
                Ok(route) => route,
                Err(handoff) => return AdminBusinessDispatch::Handoff(handoff),
            }
        }
        (LEADERBOARD_RESET, AdminBusinessMethod::Post) => {
            // preserve selected mutation
            match leaderboard_subject_mutation_route(
                operation,
                method,
                parameters,
                body,
                LeaderboardSubjectMutation::Reset,
            ) {
                Ok(route) => route,
                Err(handoff) => return AdminBusinessDispatch::Handoff(handoff),
            }
        }
        (LEADERBOARD_REBUILD, AdminBusinessMethod::Post) => {
            // preserve typed body ownership
            let body = match confirmation_body(body) {
                Ok(body) => body,
                Err(handoff) => return AdminBusinessDispatch::Handoff(handoff),
            };
            AdminBusinessRoute::LeaderboardModeration(AdminLeaderboardModerationDispatchRoute {
                operation,
                method,
                request: AdminLeaderboardModerationDispatchRequest::Rebuild(body),
            })
        }
        _ => {
            return AdminBusinessDispatch::Handoff(
                AdminBusinessDispatchHandoff::NotAdminBusinessOperation,
            );
        }
    };
    AdminBusinessDispatch::Route(route)
}

/// verify the generated outer policy that must remain ahead of this dispatcher.
fn retains_outer_contract(operation: &BackendHttpOperation, method: &str) -> bool {
    operation.auth == "bearer-owner-admin"
        && operation.status == BackendHttpOperationStatus::InventoriedCurrentNodeBehavior
        && operation.methods.contains(&method)
        && operation.policy.contains(&"route-class-rate-limit")
        && operation.policy.contains(&"bearer-auth")
        && operation.policy.contains(&"owner-admin")
        && operation
            .policy
            .contains(&"typed-confirmation-when-declared")
}

/// consume only the body variant emitted by the typed common decoder.
fn confirmation_body(
    body: AdminBusinessDispatchBody,
) -> Result<AdminTypedConfirmationBody, AdminBusinessDispatchHandoff> {
    // missing or mismatched body ownership returns to the decoder
    match body {
        AdminBusinessDispatchBody::AdminConfirmation(body) => Ok(body),
        AdminBusinessDispatchBody::None => Err(AdminBusinessDispatchHandoff::BodyDecoder(
            AdminBusinessBodyProfile::AdminConfirmation,
        )),
    }
}

#[derive(Clone, Copy)]
enum LeaderboardSubjectMutation {
    Hide,
    OptOut,
    Reset,
}

/// construct one subject moderation route after decoding its exact target.
fn leaderboard_subject_mutation_route(
    operation: &'static BackendHttpOperation,
    method: AdminBusinessMethod,
    parameters: &[DecodedRouteParameter<'_>],
    body: AdminBusinessDispatchBody,
    mutation: LeaderboardSubjectMutation,
) -> Result<AdminBusinessRoute, AdminBusinessDispatchHandoff> {
    let subject = parameter(parameters, "subject")?;
    let body = confirmation_body(body)?;
    // retain the selected source mutation rather than deriving it from body fields
    let request = match mutation {
        LeaderboardSubjectMutation::Hide => {
            AdminLeaderboardModerationDispatchRequest::Hide { subject, body }
        }
        LeaderboardSubjectMutation::OptOut => {
            AdminLeaderboardModerationDispatchRequest::OptOut { subject, body }
        }
        LeaderboardSubjectMutation::Reset => {
            AdminLeaderboardModerationDispatchRequest::Reset { subject, body }
        }
    };
    Ok(AdminBusinessRoute::LeaderboardModeration(
        AdminLeaderboardModerationDispatchRoute {
            operation,
            method,
            request,
        },
    ))
}

/// copy one decoded path component rather than its encoded request spelling.
fn parameter(
    parameters: &[DecodedRouteParameter<'_>],
    name: &'static str,
) -> Result<String, AdminBusinessDispatchHandoff> {
    parameters
        .iter()
        .find(|parameter| parameter.name == name)
        .map(|parameter| parameter.value.to_string())
        .ok_or(AdminBusinessDispatchHandoff::MissingRouteParameter(name))
}

#[cfg(test)]
#[path = "admin_business_ordinary_dispatch_tests.rs"]
mod tests;
