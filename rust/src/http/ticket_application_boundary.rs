//! Compose the shared optional application authentication with the ticket port.

use crate::contract::WsfStatus;
use crate::tickets::{OptionalTicketAuthOutcome, TicketLookupDecision, begin_get_ticket};

use super::application_auth::{
    AuthDecision, AuthEffects, AuthFailure, AuthInput, AuthMode, authorize,
};

/// Resolve auth before an opaque ticket ID can enter its provider/cache port.
pub async fn admit_ticket_lookup<'request, E: AuthEffects>(
    ticket_id: &str,
    input: AuthInput<'request>,
    status: impl FnOnce() -> WsfStatus,
    effects: &mut E,
) -> Result<TicketLookupDecision, AuthFailure<E::Error>> {
    let auth = match authorize(AuthMode::Optional, input, effects).await? {
        AuthDecision::Anonymous => OptionalTicketAuthOutcome::Anonymous,
        // a local optional-auth 401 can only be a rejected watermark
        AuthDecision::Unauthorized => OptionalTicketAuthOutcome::Revoked,
        // never move the validated access token or iat into the ticket service
        AuthDecision::User(user) => OptionalTicketAuthOutcome::Authenticated {
            subject: user.into_subject(),
        },
    };
    Ok(begin_get_ticket(ticket_id, auth, status))
}
