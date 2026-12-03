//! authenticated supporter status and reconciliation controller boundary

extern crate alloc;

use alloc::{boxed::Box, string::String};
use core::future::Future;

use crate::contract::WsfStatus;
use crate::http::application_auth::AuthorizedUser;

// reuse the single canonical generated response instead of compiling a second type identity
pub use crate::contract::generated_supporter;

pub use generated_supporter::{
    SUPPORTER_SCHEMA_SHA256, SUPPORTER_SOURCE_SHA256, SupporterCheckoutAvailability,
    SupporterLifecycleState, SupporterPlanInterval, SupporterReconcileResult,
    SupporterReconcileResultVerification, SupporterSource, SupporterStatus, SupporterStore,
};

/// exact status-service result after a verified identity reaches the handler
#[derive(Clone, Debug, PartialEq)]
pub enum SupporterStatusEffectOutcome {
    Status(SupporterStatus),
    Unauthorized,
    Failed,
}

/// inert supporter reads and provider reconciliation owned by the runtime
pub trait SupporterStatusEffects {
    /// read the full private supporter projection for one verified token
    fn get_status<'effect>(
        &'effect self,
        subject: &'effect str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = SupporterStatusEffectOutcome> + Send + 'effect;

    /// reconcile provider state for one verified token
    fn reconcile<'effect>(
        &'effect self,
        subject: &'effect str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = SupporterStatusEffectOutcome> + Send + 'effect;
}

/// fixed public errors emitted by common auth or supporter handlers
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SupporterStatusErrorBody {
    InternalError,
    Unauthorized,
    VerificationUnavailable,
}

impl SupporterStatusErrorBody {
    /// return the exact public error value
    pub const fn value(self) -> &'static str {
        match self {
            Self::InternalError => "internal_error",
            Self::Unauthorized => "unauthorized",
            Self::VerificationUnavailable => "verification_unavailable",
        }
    }
}

/// canonical private status, reconcile result, or fixed error
#[derive(Clone, Debug, PartialEq)]
pub enum SupporterStatusResponseBody {
    Error(SupporterStatusErrorBody),
    Reconcile(Box<SupporterReconcileResult>),
    Status(Box<SupporterStatus>),
}

/// preserve route and shared error-handler envelope ordering
#[derive(Clone, Debug, PartialEq)]
pub enum SupporterStatusApiEnvelope {
    Route {
        wsf_status: WsfStatus,
        body: SupporterStatusResponseBody,
    },
    ErrorHandler {
        body: SupporterStatusResponseBody,
        wsf_status: WsfStatus,
    },
}

/// private no-store response metadata
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SupporterStatusResponseMetadata {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: &'static str,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub www_authenticate: Option<String>,
    pub x_robots_tag: &'static str,
}

/// one transport-neutral supporter status response
#[derive(Clone, Debug, PartialEq)]
pub struct SupporterStatusResponse {
    pub envelope: SupporterStatusApiEnvelope,
    pub metadata: SupporterStatusResponseMetadata,
}

impl SupporterStatusResponse {
    /// preserve Express implicit HEAD while retaining semantic headers
    pub const fn emits_body(&self, is_head: bool) -> bool {
        !is_head
    }
}

/// common required-auth failures that occur before the supporter router
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SupporterStatusPreRouterFailure {
    Rejected { www_authenticate: Option<String> },
    Unauthorized,
    Failed,
}

/// map a common auth failure without admitting it into either route handler
pub fn supporter_status_pre_router_failure(
    failure: SupporterStatusPreRouterFailure,
    wsf_status: WsfStatus,
) -> SupporterStatusResponse {
    match failure {
        SupporterStatusPreRouterFailure::Rejected { www_authenticate } => error_response(
            401,
            SupporterStatusErrorBody::Unauthorized,
            wsf_status,
            www_authenticate,
        ),
        SupporterStatusPreRouterFailure::Unauthorized => {
            route_error_response(401, SupporterStatusErrorBody::Unauthorized, wsf_status)
        }
        SupporterStatusPreRouterFailure::Failed => error_response(
            500,
            SupporterStatusErrorBody::InternalError,
            wsf_status,
            None,
        ),
    }
}

/// read one private supporter projection with verified subject and token time
pub async fn handle_get_supporter<E: SupporterStatusEffects>(
    user: &AuthorizedUser<'_>,
    wsf_status: WsfStatus,
    effects: &E,
) -> SupporterStatusResponse {
    handle_get_supporter_with_status(user, effects, || wsf_status).await
}

/// Read one private supporter projection and sample status only after its effect settles.
pub async fn handle_get_supporter_with_status<E, S>(
    user: &AuthorizedUser<'_>,
    effects: &E,
    status: S,
) -> SupporterStatusResponse
where
    E: SupporterStatusEffects,
    S: FnOnce() -> WsfStatus,
{
    match effects
        .get_status(user.subject(), user.issued_at_seconds())
        .await
    {
        SupporterStatusEffectOutcome::Status(supporter) => status_response(supporter, status()),
        SupporterStatusEffectOutcome::Unauthorized => {
            route_error_response(401, SupporterStatusErrorBody::Unauthorized, status())
        }
        SupporterStatusEffectOutcome::Failed => {
            error_response(500, SupporterStatusErrorBody::InternalError, status(), None)
        }
    }
}

/// reconcile provider state and fall back to the current fail-closed snapshot
pub async fn handle_post_supporter_reconcile<E: SupporterStatusEffects>(
    user: &AuthorizedUser<'_>,
    wsf_status: WsfStatus,
    effects: &E,
) -> SupporterStatusResponse {
    handle_post_supporter_reconcile_with_status(user, effects, || wsf_status).await
}

/// Reconcile one account and sample status after reconciliation and any fallback read settle.
pub async fn handle_post_supporter_reconcile_with_status<E, S>(
    user: &AuthorizedUser<'_>,
    effects: &E,
    status: S,
) -> SupporterStatusResponse
where
    E: SupporterStatusEffects,
    S: FnOnce() -> WsfStatus,
{
    match effects
        .reconcile(user.subject(), user.issued_at_seconds())
        .await
    {
        SupporterStatusEffectOutcome::Status(supporter) => reconcile_response(
            supporter,
            SupporterReconcileResultVerification::Complete,
            status(),
        ),
        SupporterStatusEffectOutcome::Unauthorized => {
            route_error_response(401, SupporterStatusErrorBody::Unauthorized, status())
        }
        SupporterStatusEffectOutcome::Failed => {
            // any reconciliation failure reads the current token-bound snapshot
            match effects
                .get_status(user.subject(), user.issued_at_seconds())
                .await
            {
                SupporterStatusEffectOutcome::Status(supporter) => reconcile_response(
                    supporter,
                    SupporterReconcileResultVerification::Pending,
                    status(),
                ),
                SupporterStatusEffectOutcome::Unauthorized
                | SupporterStatusEffectOutcome::Failed => route_error_response(
                    503,
                    SupporterStatusErrorBody::VerificationUnavailable,
                    status(),
                ),
            }
        }
    }
}

/// build one successful status response
fn status_response(status: SupporterStatus, wsf_status: WsfStatus) -> SupporterStatusResponse {
    SupporterStatusResponse {
        envelope: SupporterStatusApiEnvelope::Route {
            wsf_status,
            body: SupporterStatusResponseBody::Status(Box::new(status)),
        },
        metadata: metadata(200, "noindex, noarchive, nofollow", None),
    }
}

/// build one complete or pending reconcile response
fn reconcile_response(
    status: SupporterStatus,
    verification: SupporterReconcileResultVerification,
    wsf_status: WsfStatus,
) -> SupporterStatusResponse {
    let status_code = match verification {
        SupporterReconcileResultVerification::Complete => 200,
        SupporterReconcileResultVerification::Pending => 202,
    };
    SupporterStatusResponse {
        envelope: SupporterStatusApiEnvelope::Route {
            wsf_status,
            body: SupporterStatusResponseBody::Reconcile(Box::new(SupporterReconcileResult {
                status,
                verification,
            })),
        },
        metadata: metadata(status_code, "noindex, noarchive, nofollow", None),
    }
}

/// build one controller-owned direct error response
fn route_error_response(
    status: u16,
    error: SupporterStatusErrorBody,
    wsf_status: WsfStatus,
) -> SupporterStatusResponse {
    SupporterStatusResponse {
        envelope: SupporterStatusApiEnvelope::Route {
            wsf_status,
            body: SupporterStatusResponseBody::Error(error),
        },
        metadata: metadata(status, "noindex, noarchive", None),
    }
}

/// hide common auth and forwarded handler failures behind the shared boundary
fn error_response(
    status: u16,
    error: SupporterStatusErrorBody,
    wsf_status: WsfStatus,
    www_authenticate: Option<String>,
) -> SupporterStatusResponse {
    SupporterStatusResponse {
        envelope: SupporterStatusApiEnvelope::ErrorHandler {
            body: SupporterStatusResponseBody::Error(error),
            wsf_status,
        },
        metadata: metadata(status, "noindex, noarchive", www_authenticate),
    }
}

/// bind exact private cache and indexing headers
fn metadata(
    status: u16,
    x_robots_tag: &'static str,
    www_authenticate: Option<String>,
) -> SupporterStatusResponseMetadata {
    SupporterStatusResponseMetadata {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_type: "application/json; charset=utf-8",
        status,
        surrogate_control: "no-store",
        www_authenticate,
        x_robots_tag,
    }
}
