//! Check real staged middleware composition without wiring the root runtime.

pub mod application_auth;
#[allow(dead_code, unused_imports)]
#[path = "../contract/mod.rs"]
mod core_contract;
#[path = "../contract/generated_tickets.rs"]
pub mod generated_tickets;
mod contract {
    pub use crate::core_contract::*;
    pub use crate::generated_tickets;
}
mod ticket_application_boundary;
#[allow(dead_code)]
#[path = "../api/tickets.rs"]
mod tickets;

use application_auth::{AuthEffects, AuthFailure, AuthInput, AuthMode, ValidatedJwt};
use contract::WsfStatus;
use std::future::{Future, ready};
use std::pin::pin;
use std::task::{Context, Poll, Waker};
use ticket_application_boundary::admit_ticket_lookup;
use tickets::{TicketApiEnvelope, TicketErrorBody, TicketLookupDecision, TicketResponseBody};

const STATUS: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: None,
};

struct Effects {
    outcome: &'static str,
    calls: Vec<&'static str>,
}

impl AuthEffects for Effects {
    type Error = &'static str;

    // simulate optional validation without manufacturing a real credential
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        request: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        assert_eq!(mode, AuthMode::Optional);
        assert_eq!(request.authorization, Some("Bearer fixture"));
        self.calls.push("validate");
        ready(Ok(ValidatedJwt {
            subject: Some("auth0|fixture".into()),
            issued_at_seconds: Some(21.0),
            access_token: Some("validated-access-token-not-a-ticket-input"),
        }))
    }

    // prove revoked or unavailable watermark results have no ticket port input
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        assert_eq!(subject, "auth0|fixture");
        assert_eq!(issued_at_seconds, 21.0);
        self.calls.push("watermark");
        ready(match self.outcome {
            "revoked" => Ok(true),
            "unavailable" => Err("watermark-unavailable"),
            "allowed" => Ok(false),
            _ => panic!("unexpected fixture"),
        })
    }
}

// pass a synthetic id and canonical status through the actual staged port boundary
fn run_case(
    header: Option<&str>,
    effects: &mut Effects,
) -> Result<TicketLookupDecision, AuthFailure<&'static str>> {
    let input = AuthInput {
        authorization: header,
        dpop_proof: None,
        query_access_token: Some("irrelevant-to-optional-without-header"),
        body_access_token: None,
        form_encoded: false,
        method: "GET",
        request_url: "https://fixture.invalid/api/tickets/fixture-id",
    };
    match pin!(admit_ticket_lookup("fixture-id", input, || STATUS, effects))
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(result) => result,
        Poll::Pending => panic!("unexpected pending fixture"),
    }
}

// unverified query-only traffic is anonymous and only an authenticated subject is scoped
#[test]
fn forwards_only_the_resolved_subject_to_the_ticket_port() {
    assert_eq!(tickets::TICKET_SCHEMA_SHA256.len(), 64);
    assert_eq!(tickets::TICKET_SOURCE_SHA256.len(), 64);
    let mut effects = Effects {
        outcome: "allowed",
        calls: vec![],
    };
    let TicketLookupDecision::Lookup(anonymous) = run_case(None, &mut effects).unwrap() else {
        panic!("anonymous request must reach lookup");
    };
    assert_eq!(anonymous.subject, None);
    assert_eq!(anonymous.ticket_id, "fixture-id");
    assert!(effects.calls.is_empty());
    let TicketLookupDecision::Lookup(authenticated) =
        run_case(Some("Bearer fixture"), &mut effects).unwrap()
    else {
        panic!("authorized request must reach lookup");
    };
    assert_eq!(authenticated.subject.as_deref(), Some("auth0|fixture"));
    assert_eq!(authenticated.ticket_id, "fixture-id");
    assert_eq!(effects.calls, ["validate", "watermark"]);
}

// authentication failures must never become a partially authorized ticket request
#[test]
fn revoked_and_failed_identity_leave_the_ticket_port_unentered() {
    let mut effects = Effects {
        outcome: "revoked",
        calls: vec![],
    };
    let TicketLookupDecision::Respond(response) =
        run_case(Some("Bearer fixture"), &mut effects).unwrap()
    else {
        panic!("revoked identity exposed the ticket port");
    };
    assert_eq!(response.metadata.status, 401);
    assert_eq!(response.metadata.www_authenticate, None);
    assert_eq!(
        response.envelope,
        TicketApiEnvelope::Route {
            wsf_status: STATUS,
            body: TicketResponseBody::Error(TicketErrorBody::Unauthorized),
        }
    );
    effects.outcome = "unavailable";
    assert_eq!(
        run_case(Some("Bearer fixture"), &mut effects),
        Err(AuthFailure::Revocation("watermark-unavailable"))
    );
}
