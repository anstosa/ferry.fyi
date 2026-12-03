//! owner-authorized ad inventory report boundary

extern crate alloc;

use alloc::{boxed::Box, string::String, vec::Vec};
use core::future::Future;

use crate::contract::WsfStatus;
use crate::http::application_auth::AuthorizedUser;
use crate::http::application_owner::{
    OwnerAuthorizer, OwnerIdentityEffects, OwnerRouteDecision, authorize_owner,
};

pub use crate::contract::generated_ads::{
    AD_SCHEMA_SHA256 as ADMIN_AD_INVENTORY_SCHEMA_SHA256,
    AD_SOURCE_SHA256 as ADMIN_AD_INVENTORY_SOURCE_SHA256, AdInventoryDailyMetrics,
    AdInventoryHourMetrics, AdInventoryPlacementBreakdown, AdInventoryPlacementSummary,
    AdInventoryReport, AdInventoryWeekdayMetrics,
};

/// raw Express query value passed unchanged to the inventory service
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AdminAdInventoryQueryValue {
    Missing,
    String(String),
    Strings(Vec<String>),
    Other,
}

/// exact three query fields read by the controller
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminAdInventoryQuery {
    pub end_date: AdminAdInventoryQueryValue,
    pub placement_key: AdminAdInventoryQueryValue,
    pub start_date: AdminAdInventoryQueryValue,
}

/// borrowed service input retaining every raw query shape
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdminAdInventoryRequest<'query> {
    pub end_date: &'query AdminAdInventoryQueryValue,
    pub placement_key: &'query AdminAdInventoryQueryValue,
    pub start_date: &'query AdminAdInventoryQueryValue,
}

/// JavaScript rejection shape caught by the controller
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AdminAdInventoryEffectFailure {
    ErrorMessage(String),
    NonError,
}

/// owner verification plus one read-only inventory report effect
pub trait AdminAdInventoryEffects: OwnerIdentityEffects {
    /// read a report only after owner authorization, preserving raw parameters
    fn get_inventory_report<'effect>(
        &'effect self,
        request: AdminAdInventoryRequest<'effect>,
    ) -> impl Future<Output = Result<AdInventoryReport, AdminAdInventoryEffectFailure>> + Send + 'effect;
}

/// fixed or service-provided public admin errors
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AdminAdInventoryErrorBody {
    AdministratorAccessRequired,
    AdministratorIdentityVerificationUnavailable,
    Service(String),
}

impl AdminAdInventoryErrorBody {
    /// return the exact public error value
    pub fn value(&self) -> &str {
        match self {
            Self::AdministratorAccessRequired => "Administrator access required",
            Self::AdministratorIdentityVerificationUnavailable => {
                "Administrator identity verification unavailable"
            }
            Self::Service(message) => message,
        }
    }
}

/// canonical report or one controller/owner error
#[derive(Clone, Debug, PartialEq)]
pub enum AdminAdInventoryResponseBody {
    Error(AdminAdInventoryErrorBody),
    Report(Box<AdInventoryReport>),
}

/// all route and owner responses use the ordinary WSF envelope
#[derive(Clone, Debug, PartialEq)]
pub struct AdminAdInventoryApiEnvelope {
    pub wsf_status: WsfStatus,
    pub body: AdminAdInventoryResponseBody,
}

/// private owner-admin no-store metadata
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdminAdInventoryResponseMetadata {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: &'static str,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub x_robots_tag: Option<&'static str>,
}

/// one transport-neutral inventory response
#[derive(Clone, Debug, PartialEq)]
pub struct AdminAdInventoryResponse {
    pub envelope: AdminAdInventoryApiEnvelope,
    pub metadata: AdminAdInventoryResponseMetadata,
}

impl AdminAdInventoryResponse {
    /// preserve Express implicit HEAD while retaining semantic headers
    pub const fn emits_body(&self, is_head: bool) -> bool {
        !is_head
    }
}

/// authorize the verified owner before admitting any inventory effect
pub async fn handle_get_admin_ad_inventory<E: AdminAdInventoryEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    query: &AdminAdInventoryQuery,
    wsf_status: WsfStatus,
    effects: &E,
) -> AdminAdInventoryResponse {
    handle_get_admin_ad_inventory_with_status(authorizer, user, query, || wsf_status, effects).await
}

/// authorize and read before sampling ferry status for the final response
pub async fn handle_get_admin_ad_inventory_with_status<E: AdminAdInventoryEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    query: &AdminAdInventoryQuery,
    mut status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> AdminAdInventoryResponse {
    match authorize_owner(authorizer, user, effects).await {
        OwnerRouteDecision::Continue => {}
        OwnerRouteDecision::Respond(error) => {
            let body = match error.status {
                403 => AdminAdInventoryErrorBody::AdministratorAccessRequired,
                503 => AdminAdInventoryErrorBody::AdministratorIdentityVerificationUnavailable,
                // fail closed if the shared owner contract adds an unknown status
                _ => AdminAdInventoryErrorBody::Service("internal_error".into()),
            };
            return error_response(error.status, body, status());
        }
    }
    let report = match effects
        .get_inventory_report(AdminAdInventoryRequest {
            end_date: &query.end_date,
            placement_key: &query.placement_key,
            start_date: &query.start_date,
        })
        .await
    {
        Ok(report) => report,
        Err(AdminAdInventoryEffectFailure::ErrorMessage(message)) => {
            return error_response(400, AdminAdInventoryErrorBody::Service(message), status());
        }
        Err(AdminAdInventoryEffectFailure::NonError) => {
            return error_response(
                400,
                AdminAdInventoryErrorBody::Service("Invalid report range".into()),
                status(),
            );
        }
    };
    AdminAdInventoryResponse {
        envelope: AdminAdInventoryApiEnvelope {
            wsf_status: status(),
            body: AdminAdInventoryResponseBody::Report(Box::new(report)),
        },
        metadata: metadata(200, None),
    }
}

/// build one owner or controller-caught error response
fn error_response(
    status: u16,
    body: AdminAdInventoryErrorBody,
    wsf_status: WsfStatus,
) -> AdminAdInventoryResponse {
    AdminAdInventoryResponse {
        envelope: AdminAdInventoryApiEnvelope {
            wsf_status,
            body: AdminAdInventoryResponseBody::Error(body),
        },
        metadata: metadata(status, Some("noindex, noarchive")),
    }
}

/// bind exact private cache and optional error-indexing metadata
const fn metadata(
    status: u16,
    x_robots_tag: Option<&'static str>,
) -> AdminAdInventoryResponseMetadata {
    AdminAdInventoryResponseMetadata {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_type: "application/json; charset=utf-8",
        status,
        surrogate_control: "no-store",
        x_robots_tag,
    }
}
