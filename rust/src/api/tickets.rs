//! sensitive-id ticket lookup authorization, effect, and response boundary

extern crate alloc;

use alloc::{boxed::Box, string::String};

use crate::contract::WsfStatus;

pub use crate::contract::generated_tickets::{TICKET_SCHEMA_SHA256, TICKET_SOURCE_SHA256, Ticket};

/// result established by the outer optional bearer middleware
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum OptionalTicketAuthOutcome {
    Anonymous,
    Authenticated {
        subject: String,
    },
    Rejected {
        www_authenticate: Option<&'static str>,
    },
    Revoked,
    Failed,
}

/// exact lookup input after optional authentication
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PublicTicketLookupRequest {
    pub subject: Option<String>,
    pub ticket_id: String,
}

/// fixed public errors owned by optional auth, route, and error handler
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TicketErrorBody {
    InternalError,
    TicketNotFound,
    Unauthorized,
}

impl TicketErrorBody {
    /// return the exact public error field value
    pub const fn value(self) -> &'static str {
        match self {
            Self::InternalError => "internal_error",
            Self::TicketNotFound => "ticket_not_found",
            Self::Unauthorized => "unauthorized",
        }
    }
}

/// sanitized upstream availability details deliberately exposed by the route
#[derive(Clone, Debug, PartialEq)]
pub struct TicketLookupUnavailableBody {
    pub error: &'static str,
    pub message: String,
    pub status: Option<f64>,
}

/// canonical ticket success or one fixed public error
#[derive(Clone, Debug, PartialEq)]
pub enum TicketResponseBody {
    Error(TicketErrorBody),
    Ticket(Ticket),
    Unavailable(TicketLookupUnavailableBody),
}

/// preserve current route and shared error-handler envelope ordering
#[derive(Clone, Debug, PartialEq)]
pub enum TicketApiEnvelope {
    Route {
        wsf_status: WsfStatus,
        body: TicketResponseBody,
    },
    ErrorHandler {
        body: TicketResponseBody,
        wsf_status: WsfStatus,
    },
}

/// private no-store metadata for one sensitive identifier response
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TicketResponseMetadata {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: &'static str,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub www_authenticate: Option<&'static str>,
    pub x_robots_tag: Option<&'static str>,
}

/// one transport-neutral public ticket response
#[derive(Clone, Debug, PartialEq)]
pub struct TicketResponse {
    pub envelope: TicketApiEnvelope,
    pub metadata: TicketResponseMetadata,
}

impl TicketResponse {
    /// preserve express implicit head while retaining semantic headers
    pub const fn emits_body(&self, is_head: bool) -> bool {
        !is_head
    }
}

/// optional-auth decision before any ticket lookup effect
#[derive(Clone, Debug, PartialEq)]
pub enum TicketLookupDecision {
    Lookup(PublicTicketLookupRequest),
    Respond(Box<TicketResponse>),
}

/// preserve optional authentication before the sensitive lookup
pub fn begin_get_ticket(
    ticket_id: &str,
    auth: OptionalTicketAuthOutcome,
    wsf_status: impl FnOnce() -> WsfStatus,
) -> TicketLookupDecision {
    match auth {
        OptionalTicketAuthOutcome::Anonymous => {
            TicketLookupDecision::Lookup(PublicTicketLookupRequest {
                subject: None,
                ticket_id: ticket_id.into(),
            })
        }
        OptionalTicketAuthOutcome::Authenticated { subject } => {
            TicketLookupDecision::Lookup(PublicTicketLookupRequest {
                subject: Some(subject),
                ticket_id: ticket_id.into(),
            })
        }
        OptionalTicketAuthOutcome::Rejected { www_authenticate } => TicketLookupDecision::Respond(
            Box::new(unauthorized_error_response(wsf_status(), www_authenticate)),
        ),
        OptionalTicketAuthOutcome::Revoked => TicketLookupDecision::Respond(Box::new(
            route_error_response(401, TicketErrorBody::Unauthorized, wsf_status()),
        )),
        OptionalTicketAuthOutcome::Failed => {
            TicketLookupDecision::Respond(Box::new(failed_response(wsf_status())))
        }
    }
}

/// completed lookup state or one rejected private effect
#[derive(Clone, Debug, PartialEq)]
pub enum TicketLookupOutcome {
    Completed {
        source_updated_at: f64,
        ticket: Option<Ticket>,
    },
    Unavailable {
        message: String,
        status: Option<f64>,
    },
    Failed,
}

/// map one lookup result through the current controller and api wrapper
pub fn complete_get_ticket(outcome: TicketLookupOutcome, wsf_status: WsfStatus) -> TicketResponse {
    match outcome {
        TicketLookupOutcome::Completed {
            source_updated_at,
            ticket: Some(mut ticket),
        } => {
            // overwrite any embedded freshness with the lookup-layer timestamp
            ticket.source_updated_at = Some(Some(source_updated_at));
            TicketResponse {
                envelope: TicketApiEnvelope::Route {
                    wsf_status,
                    body: TicketResponseBody::Ticket(ticket),
                },
                metadata: metadata(200, None, None),
            }
        }
        TicketLookupOutcome::Completed { ticket: None, .. } => {
            route_error_response(404, TicketErrorBody::TicketNotFound, wsf_status)
        }
        TicketLookupOutcome::Unavailable { message, status } => TicketResponse {
            envelope: TicketApiEnvelope::Route {
                wsf_status,
                body: TicketResponseBody::Unavailable(TicketLookupUnavailableBody {
                    error: "ticket_lookup_unavailable",
                    message,
                    status,
                }),
            },
            metadata: metadata(503, Some("noindex, noarchive"), None),
        },
        TicketLookupOutcome::Failed => failed_response(wsf_status),
    }
}

/// build one route-owned fixed error response
fn route_error_response(
    status: u16,
    error: TicketErrorBody,
    wsf_status: WsfStatus,
) -> TicketResponse {
    TicketResponse {
        envelope: TicketApiEnvelope::Route {
            wsf_status,
            body: TicketResponseBody::Error(error),
        },
        metadata: metadata(status, Some("noindex, noarchive"), None),
    }
}

/// build an optional-auth rejection from the shared error handler
fn unauthorized_error_response(
    wsf_status: WsfStatus,
    www_authenticate: Option<&'static str>,
) -> TicketResponse {
    TicketResponse {
        envelope: TicketApiEnvelope::ErrorHandler {
            body: TicketResponseBody::Error(TicketErrorBody::Unauthorized),
            wsf_status,
        },
        metadata: metadata(401, Some("noindex, noarchive"), www_authenticate),
    }
}

/// hide one rejected auth or lookup effect behind the shared error handler
fn failed_response(wsf_status: WsfStatus) -> TicketResponse {
    TicketResponse {
        envelope: TicketApiEnvelope::ErrorHandler {
            body: TicketResponseBody::Error(TicketErrorBody::InternalError),
            wsf_status,
        },
        metadata: metadata(500, Some("noindex, noarchive"), None),
    }
}

/// bind private no-store metadata and optional shared error headers
const fn metadata(
    status: u16,
    x_robots_tag: Option<&'static str>,
    www_authenticate: Option<&'static str>,
) -> TicketResponseMetadata {
    TicketResponseMetadata {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_type: "application/json; charset=utf-8",
        status,
        surrogate_control: "no-store",
        www_authenticate,
        x_robots_tag,
    }
}
