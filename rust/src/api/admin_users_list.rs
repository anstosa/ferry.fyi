//! owner-authorized admin user directory boundary

extern crate alloc;

use alloc::{boxed::Box, string::String, vec::Vec};
use core::future::Future;

use crate::contract::WsfStatus;
use crate::http::application_auth::AuthorizedUser;
use crate::http::application_owner::{
    OwnerAuthorizer, OwnerIdentityEffects, OwnerRouteDecision, authorize_owner,
};

#[path = "../../spikes/js_string_number.rs"]
mod js_string_number;

pub use crate::contract::generated_admin::{
    ADMIN_SCHEMA_SHA256, ADMIN_SOURCE_SHA256, AdminUserList, AdminUserListItem,
};

/// raw Express query value projection used by this route
#[derive(Clone, Debug, PartialEq)]
pub enum AdminUsersQueryValue {
    Missing,
    String(String),
    Strings(Vec<String>),
    Other,
}

/// bounded page and search query inputs
#[derive(Clone, Debug, PartialEq)]
pub struct AdminUsersListQuery {
    pub page: AdminUsersQueryValue,
    pub query: AdminUsersQueryValue,
}

/// exact owner-directory service request
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AdminUsersListRequest<'query> {
    pub page: f64,
    pub query: Option<&'query str>,
}

/// owner identity effects plus the privacy-minimized user directory read
pub trait AdminUsersListEffects: OwnerIdentityEffects {
    type ListError: Send;

    /// list one bounded Auth0 directory page after owner authorization
    fn list_ferry_users<'effect>(
        &'effect self,
        request: AdminUsersListRequest<'effect>,
    ) -> impl Future<Output = Result<AdminUserList, Self::ListError>> + Send + 'effect;
}

/// fixed public admin directory errors
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminUsersListErrorBody {
    AdministratorAccessRequired,
    AdministratorIdentityVerificationUnavailable,
    InvalidPage,
    SearchQueryTooLong,
    InternalError,
}

impl AdminUsersListErrorBody {
    /// return the exact public error value
    pub const fn value(self) -> &'static str {
        match self {
            Self::AdministratorAccessRequired => "Administrator access required",
            Self::AdministratorIdentityVerificationUnavailable => {
                "Administrator identity verification unavailable"
            }
            Self::InvalidPage => "Page must be a non-negative integer",
            Self::SearchQueryTooLong => "Search query is too long",
            Self::InternalError => "internal_error",
        }
    }
}

/// canonical owner directory body or fixed public error
#[derive(Clone, Debug, PartialEq)]
pub enum AdminUsersListResponseBody {
    Directory(Box<AdminUserList>),
    Error(AdminUsersListErrorBody),
}

/// preserve ordinary route and shared-error envelope ordering
#[derive(Clone, Debug, PartialEq)]
pub enum AdminUsersListApiEnvelope {
    Route {
        wsf_status: WsfStatus,
        body: AdminUsersListResponseBody,
    },
    ErrorHandler {
        body: AdminUsersListResponseBody,
        wsf_status: WsfStatus,
    },
}

/// private no-store admin response metadata
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdminUsersListResponseMetadata {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: &'static str,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub x_robots_tag: Option<&'static str>,
}

/// one transport-neutral owner directory response
#[derive(Clone, Debug, PartialEq)]
pub struct AdminUsersListResponse {
    pub envelope: AdminUsersListApiEnvelope,
    pub metadata: AdminUsersListResponseMetadata,
}

/// authorize the verified user before validating or reading the directory
pub async fn handle_get_admin_users<E: AdminUsersListEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    query: &AdminUsersListQuery,
    wsf_status: WsfStatus,
    effects: &E,
) -> AdminUsersListResponse {
    handle_get_admin_users_with_status(authorizer, user, query, || wsf_status, effects).await
}

/// Sample the ordinary WSF envelope only after owner authorization and the selected read.
pub async fn handle_get_admin_users_with_status<E: AdminUsersListEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    query: &AdminUsersListQuery,
    mut status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> AdminUsersListResponse {
    match authorize_owner(authorizer, user, effects).await {
        OwnerRouteDecision::Continue => {}
        OwnerRouteDecision::Respond(error) => {
            let body = match error.status {
                403 => AdminUsersListErrorBody::AdministratorAccessRequired,
                503 => AdminUsersListErrorBody::AdministratorIdentityVerificationUnavailable,
                _ => AdminUsersListErrorBody::InternalError,
            };
            return route_error_response(error.status, body, status());
        }
    }
    let requested_page = javascript_number(&query.page);
    // enforce the source's Number.isInteger and nonnegative guards
    if !requested_page.is_finite() || requested_page.fract() != 0.0 || requested_page < 0.0 {
        return route_error_response(400, AdminUsersListErrorBody::InvalidPage, status());
    }
    let search_query = match &query.query {
        AdminUsersQueryValue::String(value) => Some(value.as_str()),
        AdminUsersQueryValue::Missing
        | AdminUsersQueryValue::Strings(_)
        | AdminUsersQueryValue::Other => None,
    };
    // measure the trimmed query in JavaScript UTF-16 code units
    if search_query.is_some_and(|value| {
        !value.is_empty() && javascript_trim(value).encode_utf16().count() > 100
    }) {
        return route_error_response(400, AdminUsersListErrorBody::SearchQueryTooLong, status());
    }
    let directory = match effects
        .list_ferry_users(AdminUsersListRequest {
            page: requested_page,
            query: search_query,
        })
        .await
    {
        Ok(directory) => directory,
        Err(_) => return failure_response(status()),
    };
    AdminUsersListResponse {
        envelope: AdminUsersListApiEnvelope::Route {
            wsf_status: status(),
            body: AdminUsersListResponseBody::Directory(Box::new(directory)),
        },
        metadata: metadata(200, None),
    }
}

/// reproduce JavaScript Number over the admitted Express query shapes
fn javascript_number(value: &AdminUsersQueryValue) -> f64 {
    match value {
        AdminUsersQueryValue::Missing => 0.0,
        AdminUsersQueryValue::String(value) => javascript_number_string(value),
        AdminUsersQueryValue::Strings(values) => javascript_number_string(&values.join(",")),
        AdminUsersQueryValue::Other => f64::NAN,
    }
}

/// parse one JavaScript numeric string through the shared differential helper
fn javascript_number_string(value: &str) -> f64 {
    js_string_number::coerce(value, value.len()).unwrap_or(f64::NAN)
}

/// trim through the shared exact ECMAScript space classifier
fn javascript_trim(value: &str) -> &str {
    value.trim_matches(js_string_number::is_space)
}

/// build one controller or owner middleware error response
fn route_error_response(
    status: u16,
    body: AdminUsersListErrorBody,
    wsf_status: WsfStatus,
) -> AdminUsersListResponse {
    AdminUsersListResponse {
        envelope: AdminUsersListApiEnvelope::Route {
            wsf_status,
            body: AdminUsersListResponseBody::Error(body),
        },
        metadata: metadata(status, Some("noindex, noarchive")),
    }
}

/// hide private directory provider failures behind the shared handler
fn failure_response(wsf_status: WsfStatus) -> AdminUsersListResponse {
    AdminUsersListResponse {
        envelope: AdminUsersListApiEnvelope::ErrorHandler {
            body: AdminUsersListResponseBody::Error(AdminUsersListErrorBody::InternalError),
            wsf_status,
        },
        metadata: metadata(500, Some("noindex, noarchive")),
    }
}

/// bind owner-admin no-store response metadata
const fn metadata(
    status: u16,
    x_robots_tag: Option<&'static str>,
) -> AdminUsersListResponseMetadata {
    AdminUsersListResponseMetadata {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_type: "application/json; charset=utf-8",
        status,
        surrogate_control: "no-store",
        x_robots_tag,
    }
}
