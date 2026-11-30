//! Execute admitted current-user settings updates and ticket-cache deletions.
//!
//! Required user authentication and optional ticket authentication remain with their existing
//! owners. This application accepts only decoded settings input or the existing auth input and
//! binds the selected route response to fields retained by ordinary admission.

use crate::http::{
    application_auth::{AuthEffects, AuthInput, AuthorizedUser},
    buffered_response::BufferedPlan,
    buffered_response_writer::BufferedResponseSink,
    cache::CacheHeaders,
    freshness::Freshness,
    ordinary_request_body::{BoundOrdinaryApplicationRequest, OrdinaryParsedDispatch},
    rate_limit::Draft8Headers,
};

use super::{
    account_ordinary_dispatch::{
        AccountOrdinaryDispatch, AccountOrdinaryRoute, dispatch_account_ordinary,
    },
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_intake_terminal::OrdinaryTerminalError,
    public_schedule_json::ScheduleWireError,
    ticket_delete_route_wire::TicketDeleteWireResponse,
    ticket_lookup_service::{TicketLookupEffects, TicketTaskSpawner},
    ticket_read_route::{TicketReadRoute, TicketReadRouteError, TicketReadRouteStatusPort},
    user_route_wire::{UserRouteStatusPort, UserWireResponse},
    user_update::{UserUpdateEffects, UserUpdateJson},
};

/// existing opaque user, decoded settings, held effects and final status for one update.
pub struct OrdinaryUserSettingsUpdateTerminalPorts<'ports, E, S> {
    pub user: &'ports AuthorizedUser<'ports>,
    pub input: &'ports UserUpdateJson,
    pub effects: &'ports E,
    pub status: &'ports mut S,
}

/// identify the existing account mutation owner retained by one response.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OrdinaryAccountMutationKind {
    UserSettingsUpdate,
    TicketDelete,
}

enum OrdinaryAccountMutationWireResponse {
    UserSettings(UserWireResponse),
    TicketDelete(TicketDeleteWireResponse),
}

/// a completed account mutation with admitted and route-owned response fields.
pub struct OrdinaryAccountMutationResponse<'request> {
    pub allow_origin: Option<&'request str>,
    pub cache: CacheHeaders,
    pub kind: OrdinaryAccountMutationKind,
    pub rate: Option<Draft8Headers>,
    pub strict_transport_security: Option<&'static str>,
    pub vary_append: Option<&'static str>,
    response: OrdinaryAccountMutationWireResponse,
}

impl OrdinaryAccountMutationResponse<'_> {
    /// apply the selected existing POST or DELETE buffered sender.
    pub fn plan<'body, 'headers>(
        &'body self,
        freshness: Freshness<'headers>,
    ) -> OrdinaryAccountMutationPlan<'body, 'headers> {
        match &self.response {
            OrdinaryAccountMutationWireResponse::UserSettings(response) => {
                let buffered = response.plan_post(freshness);
                OrdinaryAccountMutationPlan {
                    content_type: (!buffered.strip_content_type)
                        .then_some(response.metadata.content_type),
                    robots: response.metadata.x_robots_tag,
                    www_authenticate: None,
                    buffered,
                }
            }
            OrdinaryAccountMutationWireResponse::TicketDelete(response) => {
                let buffered = response.plan_delete(freshness);
                OrdinaryAccountMutationPlan {
                    content_type: (!buffered.strip_content_type)
                        .then_some(response.metadata.content_type)
                        .flatten(),
                    robots: response.metadata.x_robots_tag,
                    www_authenticate: response.metadata.www_authenticate.as_deref(),
                    buffered,
                }
            }
        }
    }

    /// lend the existing owner's exact optional representation.
    pub fn representation(&self) -> Option<&[u8]> {
        match &self.response {
            OrdinaryAccountMutationWireResponse::UserSettings(response) => {
                Some(response.representation())
            }
            OrdinaryAccountMutationWireResponse::TicketDelete(response) => {
                response.representation()
            }
        }
    }
}

/// final route fields beside the shared buffered sender result.
pub struct OrdinaryAccountMutationPlan<'body, 'headers> {
    pub buffered: BufferedPlan<'body, 'headers>,
    pub content_type: Option<&'static str>,
    pub robots: Option<&'static str>,
    pub www_authenticate: Option<&'body str>,
}

/// return every nonmatching admitted route to its original application owner.
pub enum OrdinaryAccountMutation<'request, T> {
    Response(OrdinaryAccountMutationResponse<'request>),
    Other(BoundOrdinaryApplicationRequest<'request, T>),
}

/// execute `/api/user` POST with a user admitted by required authentication.
pub async fn execute_ordinary_user_settings_update<'request, T, E, S>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    user: &AuthorizedUser<'_>,
    input: &UserUpdateJson,
    effects: &E,
    status: &mut S,
) -> Result<OrdinaryAccountMutation<'request, T>, ScheduleWireError>
where
    E: UserUpdateEffects,
    S: UserRouteStatusPort,
{
    let Some(AccountOrdinaryRoute::UserUpdate(route)) =
        select_account_mutation(&request, environment)
    else {
        return Ok(OrdinaryAccountMutation::Other(request));
    };
    let response = route.execute(user, input, effects, status).await?;
    Ok(OrdinaryAccountMutation::Response(finish_account_mutation(
        request,
        OrdinaryAccountMutationKind::UserSettingsUpdate,
        OrdinaryAccountMutationWireResponse::UserSettings(response),
    )))
}

/// execute and write only an exact admitted current-user settings update.
pub async fn execute_ordinary_user_settings_update_terminal<'request, T, E, S, O>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    ports: OrdinaryUserSettingsUpdateTerminalPorts<'_, E, S>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<Option<OrdinaryParsedDispatch<'request, T>>, OrdinaryTerminalError<O::Error>>
where
    E: UserUpdateEffects,
    S: UserRouteStatusPort,
    O: BufferedResponseSink,
{
    use OrdinaryTerminalError as Error;
    let OrdinaryParsedDispatch::Admitted(request) = dispatch else {
        return Ok(Some(dispatch));
    };
    match execute_ordinary_user_settings_update(
        request,
        environment,
        ports.user,
        ports.input,
        ports.effects,
        ports.status,
    )
    .await
    .map_err(Error::Wire)?
    {
        OrdinaryAccountMutation::Response(response) => {
            response.write(freshness, output).map_err(Error::Output)?;
            Ok(None)
        }
        OrdinaryAccountMutation::Other(request) => {
            Ok(Some(OrdinaryParsedDispatch::Admitted(request)))
        }
    }
}

/// execute `/api/tickets/{ticketId}` DELETE through the held lookup-service owner.
pub async fn execute_ordinary_ticket_delete<'request, T, E, Spawner, A, S>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    route: &TicketReadRoute<E, Spawner>,
    auth_input: AuthInput<'request>,
    auth: &mut A,
    status: &mut S,
) -> Result<OrdinaryAccountMutation<'request, T>, TicketReadRouteError<A::Error>>
where
    E: TicketLookupEffects,
    Spawner: TicketTaskSpawner,
    A: AuthEffects,
    S: TicketReadRouteStatusPort,
{
    let Some(AccountOrdinaryRoute::TicketDelete(selected)) =
        select_account_mutation(&request, environment)
    else {
        return Ok(OrdinaryAccountMutation::Other(request));
    };
    let response = selected.execute(route, auth_input, auth, status).await?;
    Ok(OrdinaryAccountMutation::Response(finish_account_mutation(
        request,
        OrdinaryAccountMutationKind::TicketDelete,
        OrdinaryAccountMutationWireResponse::TicketDelete(response),
    )))
}

/// select only canonical account routes without adding authentication policy.
pub async fn execute_authorized_ordinary_ticket_delete<'request, T, E>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    auth: super::ticket_delete::TicketDeleteAuth<'_>,
    status: impl FnOnce() -> crate::contract::WsfStatus,
    effects: &E,
) -> Result<OrdinaryAccountMutation<'request, T>, ScheduleWireError>
where
    E: super::ticket_delete::TicketDeleteEffects,
{
    // bind the route's exact decoded ticket rather than reinterpreting the raw path
    let Some(AccountOrdinaryRoute::TicketDelete(selected)) =
        select_account_mutation(&request, environment)
    else {
        return Ok(OrdinaryAccountMutation::Other(request));
    };
    let response = super::ticket_delete::handle_delete_ticket_with_status(
        auth,
        selected.ticket_id(),
        status,
        effects,
    )
    .await;
    let response = super::ticket_delete_route_wire::encode_ticket_delete_response(&response)?;
    Ok(OrdinaryAccountMutation::Response(finish_account_mutation(
        request,
        OrdinaryAccountMutationKind::TicketDelete,
        OrdinaryAccountMutationWireResponse::TicketDelete(response),
    )))
}

/// select only canonical account routes without adding authentication policy.
fn select_account_mutation<T>(
    request: &BoundOrdinaryApplicationRequest<'_, T>,
    environment: OrdinaryRuntimeEnvironment,
) -> Option<AccountOrdinaryRoute> {
    let resolution = request.resolution(environment);
    match dispatch_account_ordinary(&resolution) {
        AccountOrdinaryDispatch::Route(route) => Some(route),
        AccountOrdinaryDispatch::Handoff(_) => None,
    }
}

/// bind route metadata to the already-admitted outer response fields.
fn finish_account_mutation<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    kind: OrdinaryAccountMutationKind,
    response: OrdinaryAccountMutationWireResponse,
) -> OrdinaryAccountMutationResponse<'request> {
    let (cache_control, cdn_cache_control, surrogate_control) = match &response {
        OrdinaryAccountMutationWireResponse::UserSettings(response) => (
            response.metadata.cache_control,
            response.metadata.cdn_cache_control,
            response.metadata.surrogate_control,
        ),
        OrdinaryAccountMutationWireResponse::TicketDelete(response) => (
            response.metadata.cache_control,
            response.metadata.cdn_cache_control,
            response.metadata.surrogate_control,
        ),
    };
    let strict_transport_security = request.ingress().selection().strict_transport_security;
    OrdinaryAccountMutationResponse {
        allow_origin: request.cors.origin,
        cache: CacheHeaders {
            cache_control: Some(cache_control),
            cdn_cache_control: Some(cdn_cache_control),
            surrogate_control: Some(surrogate_control),
        },
        kind,
        rate: request.rate_headers,
        strict_transport_security,
        vary_append: request.cors.vary,
        response,
    }
}

#[cfg(test)]
#[path = "ordinary_account_mutation_application_tests.rs"]
mod tests;
