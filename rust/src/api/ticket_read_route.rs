//! connected optional-auth ticket lookup and final response encoding

use std::sync::Arc;

use crate::{
    contract::WsfStatus,
    http::{
        application_auth::{AuthEffects, AuthFailure, AuthInput, AuthMode, authorize},
        ticket_application_boundary::admit_ticket_lookup,
    },
};

use super::{
    public_schedule_json::ScheduleWireError,
    ticket_delete::{TicketDeleteAuth, handle_delete_ticket_with_status},
    ticket_delete_route_wire::{TicketDeleteWireResponse, encode_ticket_delete_response},
    ticket_lookup_service::{TicketLookupEffects, TicketLookupService, TicketTaskSpawner},
    ticket_read_route_wire::{TicketReadWireResponse, encode_ticket_response},
    tickets::{TicketLookupDecision, complete_get_ticket},
};

/// sample WSF state only at the final response decision
pub trait TicketReadRouteStatusPort {
    /// return the final ordinary API status object
    fn wsf_status(&mut self) -> WsfStatus;
}

/// retain authentication and wire rejection without exposing lookup internals
#[derive(Debug, Eq, PartialEq)]
pub enum TicketReadRouteError<E> {
    Authentication(AuthFailure<E>),
    Wire(ScheduleWireError),
}

/// connect one process-wide lookup service to the optional-auth application boundary
pub struct TicketReadRoute<E: TicketLookupEffects, T: TicketTaskSpawner> {
    lookup: Arc<TicketLookupService<E, T>>,
}

impl<E: TicketLookupEffects, T: TicketTaskSpawner> TicketReadRoute<E, T> {
    /// bind the existing actual lookup owner without duplicating its cache or queue
    pub fn new(lookup: Arc<TicketLookupService<E, T>>) -> Self {
        Self { lookup }
    }

    /// authenticate execute and encode one GET or implicit HEAD lookup
    pub async fn read<'request, A, S>(
        &self,
        ticket_id: &str,
        input: AuthInput<'request>,
        auth: &mut A,
        status: &mut S,
    ) -> Result<TicketReadWireResponse, TicketReadRouteError<A::Error>>
    where
        A: AuthEffects,
        S: TicketReadRouteStatusPort,
    {
        let decision = admit_ticket_lookup(ticket_id, input, || status.wsf_status(), auth)
            .await
            .map_err(TicketReadRouteError::Authentication)?;
        let response = match decision {
            TicketLookupDecision::Respond(response) => *response,
            TicketLookupDecision::Lookup(request) => {
                let outcome = self.lookup.start(request).await;
                complete_get_ticket(outcome, status.wsf_status())
            }
        };
        encode_ticket_response(&response).map_err(TicketReadRouteError::Wire)
    }

    /// Use the same held ticket-cache owner for the authenticated forgetting route.
    pub async fn delete<'request, A, S>(
        &self,
        ticket_id: &str,
        input: AuthInput<'request>,
        auth: &mut A,
        status: &mut S,
    ) -> Result<TicketDeleteWireResponse, TicketReadRouteError<A::Error>>
    where
        A: AuthEffects,
        S: TicketReadRouteStatusPort,
    {
        let decision = authorize(AuthMode::Optional, input, auth)
            .await
            .map_err(TicketReadRouteError::Authentication)?;
        let response = handle_delete_ticket_with_status(
            TicketDeleteAuth::Decision(decision),
            ticket_id,
            || status.wsf_status(),
            self.lookup.as_ref(),
        )
        .await;
        encode_ticket_delete_response(&response).map_err(TicketReadRouteError::Wire)
    }
}

#[cfg(test)]
#[path = "ticket_read_route_tests.rs"]
mod tests;
