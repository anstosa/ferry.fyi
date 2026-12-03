#![forbid(unsafe_code)]

#[path = "../contract/generated_tickets.rs"]
pub mod generated_tickets;

// provide only the generated api dependencies used by this isolated slice
mod contract {
    pub use crate::generated_tickets;

    /// stable ferry status carried by the ordinary api wrapper
    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub struct WsfStatus {
        pub core_ready: Option<bool>,
        pub offline: bool,
        pub warming: Option<bool>,
    }
}

#[path = "tickets.rs"]
mod tickets;

use contract::WsfStatus;
use tickets::{
    OptionalTicketAuthOutcome, TICKET_SCHEMA_SHA256, TICKET_SOURCE_SHA256, Ticket,
    TicketApiEnvelope, TicketErrorBody, TicketLookupDecision, TicketLookupOutcome,
    TicketResponseBody, begin_get_ticket, complete_get_ticket,
};

// construct one canonical synthetic ticket without a real identifier
fn ticket_fixture() -> Ticket {
    Ticket {
        description: String::new(),
        expiration_date: None,
        id: "fixture-ticket".into(),
        name: "Adult ticket".into(),
        plu: String::new(),
        price: "$10.00".into(),
        status: "Valid".into(),
        uses_remaining: 1.0,
        source_updated_at: Some(None),
    }
}

// compare optional auth, lookup effects, redaction, and route decisions
#[test]
fn matches_public_ticket_wire_decisions() {
    let fixture = include_str!("ticket_cases.tsv");
    // visit each data row after the fixed header
    for line in fixture.lines().skip(1) {
        let fields = line.split('\t').collect::<Vec<_>>();
        assert_eq!(fields.len(), 13);
        let auth = match fields[3] {
            "anonymous" | "subjectless" => OptionalTicketAuthOutcome::Anonymous,
            "authenticated" => OptionalTicketAuthOutcome::Authenticated {
                subject: "auth0|fixture".into(),
            },
            "invalid" => OptionalTicketAuthOutcome::Rejected {
                www_authenticate: Some("Bearer realm=\"fixture\""),
            },
            "revoked" => OptionalTicketAuthOutcome::Revoked,
            "revocation-error" => OptionalTicketAuthOutcome::Failed,
            _ => panic!("unknown ticket auth fixture"),
        };
        let wsf_status = WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        };
        let decision = begin_get_ticket(fields[12], auth, || wsf_status);
        let mut lookup_calls = 0;
        let response = match decision {
            TicketLookupDecision::Respond(response) => *response,
            TicketLookupDecision::Lookup(request) => {
                lookup_calls += 1;
                assert_eq!(request.ticket_id, fields[12], "{}", fields[0]);
                assert_eq!(
                    request.subject.as_deref().unwrap_or("-"),
                    fields[11],
                    "{}",
                    fields[0]
                );
                let outcome = match fields[4] {
                    "error" => TicketLookupOutcome::Failed,
                    "found" => TicketLookupOutcome::Completed {
                        source_updated_at: 1_800_000_000.0,
                        ticket: Some(ticket_fixture()),
                    },
                    "missing" => TicketLookupOutcome::Completed {
                        source_updated_at: 1_800_000_000.0,
                        ticket: None,
                    },
                    "unavailable" => TicketLookupOutcome::Unavailable {
                        message: "Wave2Go unavailable".into(),
                        status: Some(429.0),
                    },
                    "unavailable-no-status" => TicketLookupOutcome::Unavailable {
                        message: "Wave2Go unavailable".into(),
                        status: None,
                    },
                    _ => panic!("lookup effect reached by unused ticket fixture"),
                };
                complete_get_ticket(outcome, wsf_status)
            }
        };
        assert_eq!(lookup_calls.to_string(), fields[10], "{}", fields[0]);
        assert_eq!(
            response.metadata.status.to_string(),
            fields[5],
            "{}",
            fields[0]
        );
        assert_eq!(response.metadata.cache_control, "no-store");
        assert_eq!(response.metadata.cdn_cache_control, "no-store");
        assert_eq!(response.metadata.surrogate_control, "no-store");
        assert_eq!(
            response.metadata.content_type,
            "application/json; charset=utf-8"
        );
        assert_eq!(
            response.metadata.x_robots_tag.unwrap_or("-"),
            fields[6],
            "{}",
            fields[0]
        );
        assert_eq!(
            response.metadata.www_authenticate.unwrap_or("-"),
            fields[7],
            "{}",
            fields[0]
        );
        assert_eq!(
            response.emits_body(fields[1] == "HEAD"),
            fields[1] != "HEAD"
        );
        let body = match (fields[8], response.envelope) {
            (
                "route",
                TicketApiEnvelope::Route {
                    body,
                    wsf_status: actual_status,
                },
            ) => {
                assert_eq!(actual_status, wsf_status);
                body
            }
            (
                "error-handler",
                TicketApiEnvelope::ErrorHandler {
                    body,
                    wsf_status: actual_status,
                },
            ) => {
                assert_eq!(actual_status, wsf_status);
                body
            }
            _ => panic!("ticket fixture envelope did not match rust response"),
        };
        match (fields[9], body) {
            ("internal-error", TicketResponseBody::Error(error)) => {
                assert_eq!(error, TicketErrorBody::InternalError);
            }
            ("not-found", TicketResponseBody::Error(error)) => {
                assert_eq!(error.value(), "ticket_not_found");
            }
            ("ticket", TicketResponseBody::Ticket(ticket)) => {
                assert_eq!(ticket.id, "fixture-ticket");
                assert_eq!(ticket.source_updated_at, Some(Some(1_800_000_000.0)));
            }
            ("unauthorized", TicketResponseBody::Error(error)) => {
                assert_eq!(error, TicketErrorBody::Unauthorized);
            }
            ("unavailable", TicketResponseBody::Unavailable(error)) => {
                assert_eq!(error.error, "ticket_lookup_unavailable");
                assert_eq!(error.message, "Wave2Go unavailable");
                assert_eq!(error.status, Some(429.0));
            }
            ("unavailable-no-status", TicketResponseBody::Unavailable(error)) => {
                assert_eq!(error.error, "ticket_lookup_unavailable");
                assert_eq!(error.message, "Wave2Go unavailable");
                assert_eq!(error.status, None);
            }
            _ => panic!("ticket fixture body did not match rust response"),
        }
    }
    assert_eq!(TICKET_SCHEMA_SHA256.len(), 64);
    assert_eq!(TICKET_SOURCE_SHA256.len(), 64);
}
