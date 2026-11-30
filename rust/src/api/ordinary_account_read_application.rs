//! Execute admitted current-user and ticket reads through existing account owners.
//!
//! Required authentication remains outside the current-user branch and supplies only an
//! `AuthorizedUser`. Optional ticket authentication remains entirely inside `TicketReadRoute`.
//! Existing owners retain settings scope, lookup custody, response bytes and freshness policy.

use crate::http::{
    application_auth::{AuthEffects, AuthInput, AuthorizedUser},
    buffered_response::BufferedPlan,
    cache::CacheHeaders,
    freshness::Freshness,
    ordinary_request_body::BoundOrdinaryApplicationRequest,
    rate_limit::Draft8Headers,
};

use super::{
    account_ordinary_dispatch::{
        AccountOrdinaryDispatch, AccountOrdinaryRoute, dispatch_account_ordinary,
    },
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    public_schedule_json::ScheduleWireError,
    ticket_lookup_service::{TicketLookupEffects, TicketLookupService, TicketTaskSpawner},
    ticket_read_route::{TicketReadRoute, TicketReadRouteError, TicketReadRouteStatusPort},
    ticket_read_route_wire::{TicketReadMethod, TicketReadWireResponse, encode_ticket_response},
    tickets::{
        OptionalTicketAuthOutcome, TicketLookupDecision, begin_get_ticket, complete_get_ticket,
    },
    user_read::UserReadEffects,
    user_route_wire::{UserReadMethod, UserRouteStatusPort, UserWireResponse},
};

/// A completed private read retaining every admitted and route-owned response field.
pub struct OrdinaryAccountReadResponse<'request> {
    pub allow_origin: Option<&'request str>,
    pub cache: CacheHeaders,
    pub rate: Option<Draft8Headers>,
    pub strict_transport_security: Option<&'static str>,
    pub vary_append: Option<&'static str>,
    response: OrdinaryAccountResponse,
}

enum OrdinaryAccountResponse {
    CurrentUser {
        method: UserReadMethod,
        response: UserWireResponse,
    },
    Ticket {
        method: TicketReadMethod,
        response: TicketReadWireResponse,
    },
}

impl OrdinaryAccountReadResponse<'_> {
    /// Apply the selected existing sender to the exact retained private representation.
    pub fn plan<'body, 'headers>(
        &'body self,
        freshness: Freshness<'headers>,
    ) -> OrdinaryAccountReadResponsePlan<'body, 'headers> {
        match &self.response {
            OrdinaryAccountResponse::CurrentUser { method, response } => {
                let buffered = response.plan_read(*method, freshness);
                OrdinaryAccountReadResponsePlan {
                    content_type: (!buffered.strip_content_type)
                        .then_some(response.metadata.content_type),
                    robots: response.metadata.x_robots_tag,
                    www_authenticate: None,
                    buffered,
                }
            }
            OrdinaryAccountResponse::Ticket { method, response } => {
                let metadata = response.metadata();
                let buffered = response.plan_read(*method, freshness);
                OrdinaryAccountReadResponsePlan {
                    content_type: (!buffered.strip_content_type).then_some(metadata.content_type),
                    robots: metadata.x_robots_tag,
                    www_authenticate: metadata.www_authenticate,
                    buffered,
                }
            }
        }
    }

    /// Lend only the existing route owner's serialized private representation.
    pub fn representation(&self) -> &[u8] {
        match &self.response {
            OrdinaryAccountResponse::CurrentUser { response, .. } => response.representation(),
            OrdinaryAccountResponse::Ticket { response, .. } => response.representation(),
        }
    }
}

/// Final route fields beside the shared buffered sender result.
pub struct OrdinaryAccountReadResponsePlan<'body, 'headers> {
    pub buffered: BufferedPlan<'body, 'headers>,
    pub content_type: Option<&'static str>,
    pub robots: Option<&'static str>,
    pub www_authenticate: Option<&'static str>,
}

/// Return unrelated admitted requests to their original application owner unchanged.
pub enum OrdinaryAccountRead<'request, T> {
    Response(OrdinaryAccountReadResponse<'request>),
    Other(BoundOrdinaryApplicationRequest<'request, T>),
}

/// Execute `/api/user` only after required authentication supplied a verified identity.
pub async fn execute_ordinary_current_user_read<'request, T, E, S>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    user: &AuthorizedUser<'_>,
    effects: &E,
    status: &mut S,
) -> Result<OrdinaryAccountRead<'request, T>, ScheduleWireError>
where
    E: UserReadEffects,
    S: UserRouteStatusPort,
{
    let Some(AccountOrdinaryRoute::UserRead(route)) = select_account_read(&request, environment)
    else {
        return Ok(OrdinaryAccountRead::Other(request));
    };
    let method = route.method();
    let response = route.execute(user, effects, status).await?;
    Ok(OrdinaryAccountRead::Response(finish_account_read(
        request,
        OrdinaryAccountResponse::CurrentUser { method, response },
    )))
}

/// Execute `/api/tickets/{ticketId}` through its unchanged optional-auth route owner.
pub async fn execute_ordinary_ticket_read<'request, T, E, Spawner, A, S>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    route: &TicketReadRoute<E, Spawner>,
    auth_input: AuthInput<'request>,
    auth: &mut A,
    status: &mut S,
) -> Result<OrdinaryAccountRead<'request, T>, TicketReadRouteError<A::Error>>
where
    E: TicketLookupEffects,
    Spawner: TicketTaskSpawner,
    A: AuthEffects,
    S: TicketReadRouteStatusPort,
{
    let Some(AccountOrdinaryRoute::TicketRead(selected)) =
        select_account_read(&request, environment)
    else {
        return Ok(OrdinaryAccountRead::Other(request));
    };
    let method = selected.method();
    let response = selected.execute(route, auth_input, auth, status).await?;
    Ok(OrdinaryAccountRead::Response(finish_account_read(
        request,
        OrdinaryAccountResponse::Ticket { method, response },
    )))
}

/// Execute the selected ticket read after the runtime has settled optional authentication.
pub async fn execute_authorized_ordinary_ticket_read<'request, T, E, Spawner>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    auth: OptionalTicketAuthOutcome,
    status: impl Fn() -> crate::contract::WsfStatus,
    lookup: &std::sync::Arc<TicketLookupService<E, Spawner>>,
) -> Result<OrdinaryAccountRead<'request, T>, ScheduleWireError>
where
    E: TicketLookupEffects,
    Spawner: TicketTaskSpawner,
{
    let Some(AccountOrdinaryRoute::TicketRead(selected)) =
        select_account_read(&request, environment)
    else {
        return Ok(OrdinaryAccountRead::Other(request));
    };
    let method = selected.method();
    let response = match begin_get_ticket(selected.ticket_id(), auth, &status) {
        TicketLookupDecision::Respond(response) => *response,
        TicketLookupDecision::Lookup(input) => {
            let outcome = lookup.start(input).await;
            complete_get_ticket(outcome, status())
        }
    };
    let response = encode_ticket_response(&response)?;
    Ok(OrdinaryAccountRead::Response(finish_account_read(
        request,
        OrdinaryAccountResponse::Ticket { method, response },
    )))
}

/// Select only canonical account routes without performing authentication locally.
fn select_account_read<T>(
    request: &BoundOrdinaryApplicationRequest<'_, T>,
    environment: OrdinaryRuntimeEnvironment,
) -> Option<AccountOrdinaryRoute> {
    let resolution = request.resolution(environment);
    match dispatch_account_ordinary(&resolution) {
        AccountOrdinaryDispatch::Route(route) => Some(route),
        AccountOrdinaryDispatch::Handoff(_) => None,
    }
}

/// Bind exact private route metadata to the already-admitted outer response fields.
fn finish_account_read<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    response: OrdinaryAccountResponse,
) -> OrdinaryAccountReadResponse<'request> {
    let (cache_control, cdn_cache_control, surrogate_control) = match &response {
        OrdinaryAccountResponse::CurrentUser { response, .. } => (
            response.metadata.cache_control,
            response.metadata.cdn_cache_control,
            response.metadata.surrogate_control,
        ),
        OrdinaryAccountResponse::Ticket { response, .. } => {
            let metadata = response.metadata();
            (
                metadata.cache_control,
                metadata.cdn_cache_control,
                metadata.surrogate_control,
            )
        }
    };
    let strict_transport_security = request.ingress().selection().strict_transport_security;
    OrdinaryAccountReadResponse {
        allow_origin: request.cors.origin,
        cache: CacheHeaders {
            cache_control: Some(cache_control),
            cdn_cache_control: Some(cdn_cache_control),
            surrogate_control: Some(surrogate_control),
        },
        rate: request.rate_headers,
        strict_transport_security,
        vary_append: request.cors.vary,
        response,
    }
}

#[cfg(test)]
#[path = "ordinary_account_read_application_tests.rs"]
mod tests;
