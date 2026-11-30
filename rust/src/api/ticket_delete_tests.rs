//! Direct ticket deletion parity tests with inert subject-scoped effects.

use super::*;
use crate::http::application_auth::{AuthEffects, AuthInput, AuthMode, ValidatedJwt, authorize};
use core::{
    future::{Future, ready},
    pin::pin,
    task::{Context, Poll, Waker},
};
use std::sync::Mutex;

const STATUS: WsfStatus = WsfStatus {
    core_ready: Some(true),
    offline: false,
    warming: Some(false),
};
const SUBJECT: &str = "auth0|fixture";
const TICKET_ID: &str = "fixture-ticket";

struct Effects {
    fail: bool,
    state: &'static str,
    trace: Mutex<Vec<String>>,
}

impl AuthEffects for Effects {
    type Error = &'static str;

    /// Return the installed optional verifier's empty claims for rejected bearer input.
    fn validate<'request>(
        &mut self,
        mode: AuthMode,
        request: AuthInput<'request>,
    ) -> impl Future<Output = Result<ValidatedJwt<'request>, Self::Error>> + Send {
        assert_eq!(mode, AuthMode::Optional);
        assert_eq!(request.authorization, Some("Bearer fixture"));
        let subject = match self.state {
            "invalid" | "subjectless" => None,
            "empty-subject" => Some(String::new()),
            _ => Some(SUBJECT.into()),
        };
        let issued_at_seconds = (self.state != "missing-iat").then_some(1_800_000_000.0);
        ready(Ok(ValidatedJwt {
            subject,
            issued_at_seconds,
            access_token: Some("fixture-token"),
        }))
    }

    /// Preserve revoked and failed watermark results after successful validation.
    fn revoked(
        &mut self,
        subject: &str,
        issued_at_seconds: f64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        let expected_subject = match self.state {
            "empty-subject" => "",
            _ => SUBJECT,
        };
        let expected_issued_at = match self.state {
            "missing-iat" => 0.0,
            _ => 1_800_000_000.0,
        };
        assert_eq!(subject, expected_subject);
        assert_eq!(issued_at_seconds, expected_issued_at);
        ready(match self.state {
            "revocation-error" => Err("private watermark error"),
            "revoked" => Ok(true),
            _ => Ok(false),
        })
    }
}

impl TicketDeleteEffects for Effects {
    type Error = &'static str;

    /// Retain the exact verified subject and raw route parameter passed to the service.
    fn forget_ticket<'effect>(
        &'effect self,
        subject: &'effect str,
        raw_ticket_id: &'effect str,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'effect {
        self.trace
            .lock()
            .expect("ticket delete trace")
            .push(format!("forget:{subject}:{raw_ticket_id}"));
        // Preserve the selected opaque persistence outcome after the scoped call.
        ready(if self.fail {
            Err("private database error")
        } else {
            Ok(())
        })
    }
}

/// Poll only intentionally ready fixture effects.
fn settle<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("unexpected pending ticket delete fixture"),
    }
}

/// Run the accepted optional application-auth boundary for one source scenario.
fn auth(state: &'static str, effects: &mut Effects) -> TicketDeleteAuth<'static> {
    let authorization = (state != "anonymous").then_some("Bearer fixture");
    let input = AuthInput {
        authorization,
        dpop_proof: None,
        query_access_token: None,
        body_access_token: None,
        form_encoded: false,
        method: "DELETE",
        request_url: "https://fixture.invalid/api/tickets/fixture-ticket",
    };
    match settle(authorize(AuthMode::Optional, input, effects)) {
        Ok(decision) => TicketDeleteAuth::Decision(decision),
        Err(_) => TicketDeleteAuth::Failed,
    }
}

/// Convert one response into the exact cross-language observation row.
fn observation(name: &str, response: &TicketDeleteResponse, effects: &Effects) -> String {
    let (envelope, body) = match response.envelope {
        TicketDeleteApiEnvelope::NoBody => ("no-body", "-"),
        TicketDeleteApiEnvelope::Route { wsf_status, body } => {
            assert_eq!(wsf_status, STATUS);
            ("route", body.value())
        }
        TicketDeleteApiEnvelope::ErrorHandler { body, wsf_status } => {
            assert_eq!(wsf_status, STATUS);
            ("error-handler", body.value())
        }
    };
    let trace = effects.trace.lock().expect("ticket delete trace").join(",");
    let body_kind = match envelope {
        "no-body" => "empty",
        _ => "json",
    };
    let trace_value = match trace.is_empty() {
        true => "-",
        false => &trace,
    };
    format!(
        "TICKET_DELETE\t{name}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{envelope}\t{body}\t{}\t{}",
        response.metadata.status,
        response.metadata.cache_control,
        response.metadata.cdn_cache_control,
        response.metadata.surrogate_control,
        response.metadata.content_type.unwrap_or("-"),
        response.metadata.x_robots_tag.unwrap_or("-"),
        response.metadata.www_authenticate.as_deref().unwrap_or("-"),
        body_kind,
        trace_value,
    )
}

/// Match every actual auth, controller, effect, and shared-handler branch.
#[test]
fn exact_delete_route_cases() {
    let cases = [
        ("anonymous", false),
        ("subjectless", false),
        ("empty-subject", false),
        ("invalid", false),
        ("revoked", false),
        ("revocation-error", false),
        ("authenticated", false),
        ("effect-error", true),
        ("missing-iat", false),
    ];
    // Each fixture owns an independent trace and effect outcome.
    for (name, fail) in cases {
        let mut effects = Effects {
            fail,
            state: name,
            trace: Mutex::new(Vec::new()),
        };
        let auth = auth(name, &mut effects);
        let response = settle(handle_delete_ticket(auth, TICKET_ID, STATUS, &effects));
        println!("{}", observation(name, &response, &effects));
    }
}

/// No rejected auth path may materialize a deletion effect.
#[test]
fn auth_rejections_have_no_effect() {
    let rejected = [
        "anonymous",
        "subjectless",
        "empty-subject",
        "invalid",
        "revoked",
        "revocation-error",
    ];
    // Exercise all shared optional-auth terminal categories.
    for state in rejected {
        let mut effects = Effects {
            fail: false,
            state,
            trace: Mutex::new(Vec::new()),
        };
        let auth = auth(state, &mut effects);
        settle(handle_delete_ticket(auth, TICKET_ID, STATUS, &effects));
        assert!(
            effects
                .trace
                .lock()
                .expect("ticket delete trace")
                .is_empty()
        );
    }
}
