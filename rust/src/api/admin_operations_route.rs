//! owner-only operation status reads and confirmed allowlisted run requests

extern crate alloc;

use alloc::{string::String, vec::Vec};
use core::{convert::Infallible, future::Future};

use crate::contract::WsfStatus;
use crate::http::admin_typed_confirmation::{
    AdminConfirmationAction, AdminConfirmationComparison, AdminTypedConfirmationBody,
    AdminTypedConfirmationDecision, AdminTypedConfirmationEffects, AdminTypedConfirmationErrorBody,
    require_admin_typed_confirmation,
};
use crate::http::application_auth::AuthorizedUser;
use crate::http::application_owner::{
    OwnerAuthorizer, OwnerIdentity, OwnerIdentityEffects, OwnerRouteDecision, authorize_owner,
};

/// every current operation registry key, including scheduler-only entries
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum AdminOperationName {
    CapacityObservationRetention,
    GoogleRoutesUsageExport,
    CameraLineDetectionRefresh,
    OpenaiCameraLineDetectionRefresh,
    ClearWsfMemoryCache,
    DemandEventsRefresh,
    FareCatalogRefresh,
    LeaderboardRebuild,
    ScheduleRefresh,
    SupporterEntitlementReconcile,
    SupporterProviderActionWindowCleanup,
    TideForecastRefresh,
    WeatherForecastRefresh,
    WsfDailyRefresh,
    WsfLongRefresh,
    WsfRefresh,
    WsfShortNotifyingRefresh,
    WsfShortRefresh,
    WsfNotifyingRefresh,
}

impl AdminOperationName {
    /// preserve the source registry's insertion order for adapter validation
    pub const ALL: [Self; 19] = [
        Self::CapacityObservationRetention,
        Self::GoogleRoutesUsageExport,
        Self::CameraLineDetectionRefresh,
        Self::OpenaiCameraLineDetectionRefresh,
        Self::ClearWsfMemoryCache,
        Self::DemandEventsRefresh,
        Self::LeaderboardRebuild,
        Self::FareCatalogRefresh,
        Self::ScheduleRefresh,
        Self::SupporterEntitlementReconcile,
        Self::SupporterProviderActionWindowCleanup,
        Self::TideForecastRefresh,
        Self::WeatherForecastRefresh,
        Self::WsfDailyRefresh,
        Self::WsfLongRefresh,
        Self::WsfRefresh,
        Self::WsfShortNotifyingRefresh,
        Self::WsfShortRefresh,
        Self::WsfNotifyingRefresh,
    ];

    /// return the exact TypeScript operation literal
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CapacityObservationRetention => "capacity-observation-retention",
            Self::GoogleRoutesUsageExport => "google-routes-usage-export",
            Self::CameraLineDetectionRefresh => "camera-line-detection-refresh",
            Self::OpenaiCameraLineDetectionRefresh => "openai-camera-line-detection-refresh",
            Self::ClearWsfMemoryCache => "clear-wsf-memory-cache",
            Self::DemandEventsRefresh => "demand-events-refresh",
            Self::FareCatalogRefresh => "fare-catalog-refresh",
            Self::LeaderboardRebuild => "leaderboard-rebuild",
            Self::ScheduleRefresh => "schedule-refresh",
            Self::SupporterEntitlementReconcile => "supporter-entitlement-reconcile",
            Self::SupporterProviderActionWindowCleanup => {
                "supporter-provider-action-window-cleanup"
            }
            Self::TideForecastRefresh => "tide-forecast-refresh",
            Self::WeatherForecastRefresh => "weather-forecast-refresh",
            Self::WsfDailyRefresh => "wsf-daily-refresh",
            Self::WsfLongRefresh => "wsf-long-refresh",
            Self::WsfRefresh => "wsf-refresh",
            Self::WsfShortNotifyingRefresh => "wsf-short-notifying-refresh",
            Self::WsfShortRefresh => "wsf-short-refresh",
            Self::WsfNotifyingRefresh => "wsf-notifying-refresh",
        }
    }

    /// parse one exact current registry key without widening command input
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "capacity-observation-retention" => Some(Self::CapacityObservationRetention),
            "google-routes-usage-export" => Some(Self::GoogleRoutesUsageExport),
            "camera-line-detection-refresh" => Some(Self::CameraLineDetectionRefresh),
            "openai-camera-line-detection-refresh" => Some(Self::OpenaiCameraLineDetectionRefresh),
            "clear-wsf-memory-cache" => Some(Self::ClearWsfMemoryCache),
            "demand-events-refresh" => Some(Self::DemandEventsRefresh),
            "fare-catalog-refresh" => Some(Self::FareCatalogRefresh),
            "leaderboard-rebuild" => Some(Self::LeaderboardRebuild),
            "schedule-refresh" => Some(Self::ScheduleRefresh),
            "supporter-entitlement-reconcile" => Some(Self::SupporterEntitlementReconcile),
            "supporter-provider-action-window-cleanup" => {
                Some(Self::SupporterProviderActionWindowCleanup)
            }
            "tide-forecast-refresh" => Some(Self::TideForecastRefresh),
            "weather-forecast-refresh" => Some(Self::WeatherForecastRefresh),
            "wsf-daily-refresh" => Some(Self::WsfDailyRefresh),
            "wsf-long-refresh" => Some(Self::WsfLongRefresh),
            "wsf-refresh" => Some(Self::WsfRefresh),
            "wsf-short-notifying-refresh" => Some(Self::WsfShortNotifyingRefresh),
            "wsf-short-refresh" => Some(Self::WsfShortRefresh),
            "wsf-notifying-refresh" => Some(Self::WsfNotifyingRefresh),
            _ => None,
        }
    }

    /// match the current registry's administrator allowlist
    pub const fn admin_allowed(self) -> bool {
        !matches!(
            self,
            Self::WsfShortNotifyingRefresh | Self::WsfNotifyingRefresh
        )
    }

    /// match the two current destructive registry entries
    pub const fn destructive(self) -> bool {
        matches!(
            self,
            Self::CapacityObservationRetention | Self::ClearWsfMemoryCache
        )
    }
}

/// exact operation lease status vocabulary
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminOperationStatus {
    Idle,
    Running,
    Succeeded,
    Failed,
}

impl AdminOperationStatus {
    /// return the exact TypeScript wire literal
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Running => "running",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
        }
    }
}

/// one current operation registry state
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminOperationState {
    pub can_run: bool,
    pub description: String,
    pub ended_at: Option<String>,
    pub error: Option<String>,
    pub lease_expires_at: Option<String>,
    pub last_run_at: Option<String>,
    pub operation: AdminOperationName,
    pub result: Option<String>,
    pub started_at: Option<String>,
    pub status: AdminOperationStatus,
    pub trigger: String,
}

/// exact owner operation list response
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminOperationsList {
    pub operations: Vec<AdminOperationState>,
}

/// exact started or lease-conflict operation response
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminOperationRunResult {
    pub operation: AdminOperationState,
    pub started: bool,
}

/// owner identity plus inert typed registry and run ports
pub trait AdminOperationsEffects: OwnerIdentityEffects + AdminConfirmationComparison {
    type ServiceError: Send;

    /// read the current registry projection without starting any operation
    fn operation_states(
        &self,
    ) -> impl Future<Output = Result<Vec<AdminOperationState>, Self::ServiceError>> + Send;

    /// request one already allowlisted operation through the runtime-owned lease service
    fn run_operation(
        &self,
        operation: AdminOperationName,
    ) -> impl Future<Output = Result<AdminOperationRunResult, Self::ServiceError>> + Send;
}

/// fixed owner, confirmation, route, and shared-handler errors
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminOperationsErrorBody {
    AdministratorAccessRequired,
    AdministratorIdentityVerificationUnavailable,
    InternalError,
    InvalidTypedConfirmation,
    UnknownAdminOperation,
}

impl AdminOperationsErrorBody {
    /// return the exact public error field
    pub const fn value(self) -> &'static str {
        match self {
            Self::AdministratorAccessRequired => "Administrator access required",
            Self::AdministratorIdentityVerificationUnavailable => {
                "Administrator identity verification unavailable"
            }
            Self::InternalError => "internal_error",
            Self::InvalidTypedConfirmation => "Invalid typed confirmation",
            Self::UnknownAdminOperation => "Unknown admin operation",
        }
    }
}

/// exact list, run result, or public error body
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AdminOperationsResponseBody {
    Error(AdminOperationsErrorBody),
    List(AdminOperationsList),
    Run(AdminOperationRunResult),
}

/// preserve ordinary route versus shared error-handler response ordering
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AdminOperationsApiEnvelope {
    Route {
        body: AdminOperationsResponseBody,
        wsf_status: WsfStatus,
    },
    ErrorHandler {
        body: AdminOperationsResponseBody,
        wsf_status: WsfStatus,
    },
}

/// private owner response metadata
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdminOperationsResponseMetadata {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: &'static str,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub x_robots_tag: Option<&'static str>,
}

/// one transport-neutral owner operation response
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminOperationsResponse {
    pub envelope: AdminOperationsApiEnvelope,
    pub metadata: AdminOperationsResponseMetadata,
}

/// authorize the owner before reading any operation registry state
pub async fn handle_get_admin_operations<E: AdminOperationsEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    wsf_status: impl FnOnce() -> WsfStatus,
    effects: &E,
) -> AdminOperationsResponse {
    // stop before the registry port for every non-owner outcome
    match authorize_owner(authorizer, user, effects).await {
        OwnerRouteDecision::Continue => {}
        OwnerRouteDecision::Respond(error) => {
            return owner_error_response(error.status, wsf_status());
        }
    }
    // private registry failures flow through the shared API error handler
    match effects.operation_states().await {
        Ok(operations) => route_response(
            200,
            AdminOperationsResponseBody::List(AdminOperationsList { operations }),
            wsf_status(),
            None,
        ),
        Err(_) => failure_response(wsf_status()),
    }
}

/// authorize, resolve one allowlisted route target, confirm it, and request the run
pub async fn handle_post_admin_operation_run<E: AdminOperationsEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    operation: &str,
    body: AdminTypedConfirmationBody,
    wsf_status: impl FnOnce() -> WsfStatus,
    effects: &E,
) -> AdminOperationsResponse {
    let confirmation_effects = OperationConfirmationEffects { effects, operation };
    // select only the fixed action while the guard defers registry resolution until after owner auth
    let action = route_action(operation);
    let verified = match require_admin_typed_confirmation(
        authorizer,
        user,
        action,
        body,
        &confirmation_effects,
    )
    .await
    {
        AdminTypedConfirmationDecision::Continue(verified) => verified,
        AdminTypedConfirmationDecision::Respond(error) => {
            // unknown names become public only after the shared guard completed owner auth
            if error.body == AdminTypedConfirmationErrorBody::InvalidTypedConfirmation
                && operation_metadata(operation).is_none()
            {
                return route_error_response(
                    404,
                    AdminOperationsErrorBody::UnknownAdminOperation,
                    wsf_status(),
                );
            }
            return confirmation_error_response(error.status, error.body, wsf_status());
        }
    };
    let Some(metadata) = operation_metadata(operation) else {
        return failure_response(wsf_status());
    };
    // fail closed if any trusted confirmation metadata crossed its route scope
    if verified.confirmation.action() != metadata.action
        || verified.confirmation.target() != metadata.target
    {
        return failure_response(wsf_status());
    }
    // the service accepts only the typed name, so neither phrase nor client metadata can cross
    drop(verified);
    // preserve the source's 200 started and 409 active-lease distinction
    match effects.run_operation(metadata.operation).await {
        Ok(result) => {
            let status = if result.started { 200 } else { 409 };
            route_response(
                status,
                AdminOperationsResponseBody::Run(result),
                wsf_status(),
                (!matches!(status, 200)).then_some("noindex, noarchive"),
            )
        }
        Err(_) => failure_response(wsf_status()),
    }
}

/// trusted route-owned operation metadata used only after owner authorization
struct OperationMetadata {
    action: AdminConfirmationAction,
    operation: AdminOperationName,
    target: String,
}

/// resolve the exact administrator allowlist and derive its trusted target
fn operation_metadata(value: &str) -> Option<OperationMetadata> {
    let operation = AdminOperationName::parse(value)?;
    // scheduler-only notification paths are not administrator commands
    if !operation.admin_allowed() {
        return None;
    }
    let action = if operation.destructive() {
        AdminConfirmationAction::ClearCache
    } else {
        AdminConfirmationAction::RunOperation
    };
    let mut target = String::with_capacity("operation:".len() + value.len());
    target.push_str("operation:");
    target.push_str(value);
    Some(OperationMetadata {
        action,
        operation,
        target,
    })
}

/// choose the only possible generated action without exposing allowlist membership
fn route_action(value: &str) -> AdminConfirmationAction {
    // only the two exact destructive literals can select clear-cache
    if matches!(
        value,
        "capacity-observation-retention" | "clear-wsf-memory-cache"
    ) {
        AdminConfirmationAction::ClearCache
    } else {
        AdminConfirmationAction::RunOperation
    }
}

/// delegate owner identity while resolving the operation only inside the guard
struct OperationConfirmationEffects<'effects, 'route, E> {
    effects: &'effects E,
    operation: &'route str,
}

impl<E: AdminOperationsEffects> OwnerIdentityEffects for OperationConfirmationEffects<'_, '_, E> {
    type Error = E::Error;

    /// delegate the owner-cache clock unchanged
    fn now_ms(&self) -> u64 {
        self.effects.now_ms()
    }

    /// delegate token-bound owner lookup unchanged
    fn user_info<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        self.effects.user_info(access_token)
    }

    /// delegate the owner compatibility lookup unchanged
    fn user_email<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        self.effects.user_email(subject)
    }
}

impl<E: AdminOperationsEffects> AdminConfirmationComparison
    for OperationConfirmationEffects<'_, '_, E>
{
    /// delegate only the trusted timing-safe comparison primitive
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool {
        self.effects.timing_safe_equal(provided, expected)
    }
}

impl<E: AdminOperationsEffects> AdminTypedConfirmationEffects
    for OperationConfirmationEffects<'_, '_, E>
{
    type TargetError = Infallible;

    /// resolve the exact allowlist only after the shared guard authorizes the owner
    fn trusted_target(&self) -> Result<Option<String>, Self::TargetError> {
        Ok(operation_metadata(self.operation).map(|metadata| metadata.target))
    }
}

/// translate the parent owner response without exposing identity details
fn owner_error_response(status: u16, wsf_status: WsfStatus) -> AdminOperationsResponse {
    let body = match status {
        403 => AdminOperationsErrorBody::AdministratorAccessRequired,
        503 => AdminOperationsErrorBody::AdministratorIdentityVerificationUnavailable,
        _ => return failure_response(wsf_status),
    };
    route_error_response(status, body, wsf_status)
}

/// translate shared confirmation errors without weakening their status
fn confirmation_error_response(
    status: u16,
    body: AdminTypedConfirmationErrorBody,
    wsf_status: WsfStatus,
) -> AdminOperationsResponse {
    let body = match body {
        AdminTypedConfirmationErrorBody::AdministratorAccessRequired => {
            AdminOperationsErrorBody::AdministratorAccessRequired
        }
        AdminTypedConfirmationErrorBody::AdministratorIdentityVerificationUnavailable => {
            AdminOperationsErrorBody::AdministratorIdentityVerificationUnavailable
        }
        AdminTypedConfirmationErrorBody::InvalidTypedConfirmation => {
            AdminOperationsErrorBody::InvalidTypedConfirmation
        }
        AdminTypedConfirmationErrorBody::InternalError => return failure_response(wsf_status),
    };
    route_error_response(status, body, wsf_status)
}

/// build one expected controller or owner rejection
fn route_error_response(
    status: u16,
    body: AdminOperationsErrorBody,
    wsf_status: WsfStatus,
) -> AdminOperationsResponse {
    route_response(
        status,
        AdminOperationsResponseBody::Error(body),
        wsf_status,
        Some("noindex, noarchive"),
    )
}

/// hide registry and lease failures behind the shared API handler
fn failure_response(wsf_status: WsfStatus) -> AdminOperationsResponse {
    AdminOperationsResponse {
        envelope: AdminOperationsApiEnvelope::ErrorHandler {
            body: AdminOperationsResponseBody::Error(AdminOperationsErrorBody::InternalError),
            wsf_status,
        },
        metadata: metadata(500, Some("noindex, noarchive")),
    }
}

/// build one ordinary owner operation response
fn route_response(
    status: u16,
    body: AdminOperationsResponseBody,
    wsf_status: WsfStatus,
    x_robots_tag: Option<&'static str>,
) -> AdminOperationsResponse {
    AdminOperationsResponse {
        envelope: AdminOperationsApiEnvelope::Route { body, wsf_status },
        metadata: metadata(status, x_robots_tag),
    }
}

/// preserve owner-admin no-store metadata on every outcome
const fn metadata(
    status: u16,
    x_robots_tag: Option<&'static str>,
) -> AdminOperationsResponseMetadata {
    AdminOperationsResponseMetadata {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_type: "application/json; charset=utf-8",
        status,
        surrogate_control: "no-store",
        x_robots_tag,
    }
}
