//! Authenticated ticket-cache deletion after the shared optional-auth boundary.

use core::future::Future;

use crate::{
    api::ticket_lookup_service::{TicketLookupEffects, TicketLookupService, TicketTaskSpawner},
    contract::WsfStatus,
    http::application_auth::AuthDecision,
    persistence::user_ticket_cache_sql::{UserTicketCacheSqlError, UserTicketCacheSqlTransport},
};

/// The concrete application adapter delegates this effect to `TicketLookupService::forget`.
pub trait TicketDeleteEffects {
    type Error: Send;

    /// Delete only the canonical lookup ID scoped to the verified subject.
    fn forget_ticket<'effect>(
        &'effect self,
        subject: &'effect str,
        raw_ticket_id: &'effect str,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'effect;
}

impl<E, S> TicketDeleteEffects for TicketLookupService<E, S>
where
    E: TicketLookupEffects,
    S: TicketTaskSpawner,
{
    type Error = UserTicketCacheSqlError<<E::CacheTransport as UserTicketCacheSqlTransport>::Error>;

    /// Delegate through the accepted canonical-ID and subject-scoped cache deletion owner.
    fn forget_ticket<'effect>(
        &'effect self,
        subject: &'effect str,
        raw_ticket_id: &'effect str,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'effect {
        self.forget(subject, raw_ticket_id)
    }
}

/// Fixed public errors emitted by the route or shared API error handler.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TicketDeleteErrorBody {
    InternalError,
    Unauthorized,
}

impl TicketDeleteErrorBody {
    /// Return the exact public error field.
    pub const fn value(self) -> &'static str {
        match self {
            Self::InternalError => "internal_error",
            Self::Unauthorized => "unauthorized",
        }
    }
}

/// Preserve bodyless success, controller responses, and shared-handler responses.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TicketDeleteApiEnvelope {
    NoBody,
    Route {
        wsf_status: WsfStatus,
        body: TicketDeleteErrorBody,
    },
    ErrorHandler {
        body: TicketDeleteErrorBody,
        wsf_status: WsfStatus,
    },
}

/// Exact live-API cache, content, indexing, and authentication metadata.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TicketDeleteResponseMetadata {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: Option<&'static str>,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub www_authenticate: Option<String>,
    pub x_robots_tag: Option<&'static str>,
}

/// One transport-neutral DELETE ticket response.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TicketDeleteResponse {
    pub envelope: TicketDeleteApiEnvelope,
    pub metadata: TicketDeleteResponseMetadata,
}

/// The installed optional verifier produces a decision or an opaque delivered failure.
pub enum TicketDeleteAuth<'request> {
    Decision(AuthDecision<'request>),
    Failed,
}

/// Apply the actual optional-auth result before any subject-scoped deletion effect.
pub async fn handle_delete_ticket<E: TicketDeleteEffects>(
    auth: TicketDeleteAuth<'_>,
    raw_ticket_id: &str,
    wsf_status: WsfStatus,
    effects: &E,
) -> TicketDeleteResponse {
    handle_delete_ticket_with_status(auth, raw_ticket_id, || wsf_status, effects).await
}

/// Sample final status only for a JSON response after the scoped effect settles.
pub async fn handle_delete_ticket_with_status<E: TicketDeleteEffects>(
    auth: TicketDeleteAuth<'_>,
    raw_ticket_id: &str,
    status: impl FnOnce() -> WsfStatus,
    effects: &E,
) -> TicketDeleteResponse {
    let user = match auth {
        TicketDeleteAuth::Decision(AuthDecision::User(user)) if !user.subject().is_empty() => user,
        TicketDeleteAuth::Decision(
            AuthDecision::Anonymous | AuthDecision::Unauthorized | AuthDecision::User(_),
        ) => {
            return route_error_response(TicketDeleteErrorBody::Unauthorized, status());
        }
        TicketDeleteAuth::Failed => {
            return error_response(500, TicketDeleteErrorBody::InternalError, status());
        }
    };
    match effects.forget_ticket(user.subject(), raw_ticket_id).await {
        Ok(()) => no_content_response(),
        Err(_) => error_response(500, TicketDeleteErrorBody::InternalError, status()),
    }
}

/// Build the direct controller or revocation-watermark rejection.
fn route_error_response(
    error: TicketDeleteErrorBody,
    wsf_status: WsfStatus,
) -> TicketDeleteResponse {
    TicketDeleteResponse {
        envelope: TicketDeleteApiEnvelope::Route {
            wsf_status,
            body: error,
        },
        metadata: metadata(
            401,
            Some("application/json; charset=utf-8"),
            Some("noindex, noarchive"),
        ),
    }
}

/// Build the shared API error-handler response without private error detail.
fn error_response(
    status: u16,
    error: TicketDeleteErrorBody,
    wsf_status: WsfStatus,
) -> TicketDeleteResponse {
    TicketDeleteResponse {
        envelope: TicketDeleteApiEnvelope::ErrorHandler {
            body: error,
            wsf_status,
        },
        metadata: metadata(
            status,
            Some("application/json; charset=utf-8"),
            Some("noindex, noarchive"),
        ),
    }
}

/// Build the exact Express 204 response, which bypasses JSON wrapping.
fn no_content_response() -> TicketDeleteResponse {
    TicketDeleteResponse {
        envelope: TicketDeleteApiEnvelope::NoBody,
        metadata: metadata(204, None, None),
    }
}

/// Bind the global live-API cache policy and route-specific response metadata.
fn metadata(
    status: u16,
    content_type: Option<&'static str>,
    x_robots_tag: Option<&'static str>,
) -> TicketDeleteResponseMetadata {
    TicketDeleteResponseMetadata {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_type,
        status,
        surrogate_control: "no-store",
        www_authenticate: None,
        x_robots_tag,
    }
}

#[cfg(test)]
#[path = "ticket_delete_tests.rs"]
mod tests;
