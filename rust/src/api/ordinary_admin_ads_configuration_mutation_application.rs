//! execute admitted owner-admin ad configuration writes through existing typed route owners.
//!
//! authentication, owner authorization, typed confirmation and persistence remain outside this
//! boundary. Only registered global and placement replacements are composed; every unrelated ads
//! route and parser-owned outcome remains an explicit handoff with its original typed body.

use crate::{
    contract::WsfStatus,
    http::{
        admin_typed_confirmation::AdminTypedConfirmationBody,
        application_auth::AuthorizedUser,
        application_owner::OwnerAuthorizer,
        buffered_response::BufferedPlan,
        buffered_response_writer::BufferedResponseSink,
        cache::CacheHeaders,
        freshness::Freshness,
        ordinary_request_body::{BoundOrdinaryApplicationRequest, OrdinaryParsedDispatch},
        rate_limit::Draft8Headers,
    },
};

use super::{
    admin_ad_configuration_route_wire::AdminAdConfigurationWireResponse,
    admin_ad_configuration_routes::AdminAdConfigurationEffects,
    ads_ordinary_dispatch::{
        AdminAdConfigurationMutationDispatchRoute, select_admin_ad_configuration_mutation,
    },
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_intake_terminal::OrdinaryTerminalError,
    public_schedule_json::ScheduleWireError,
};

/// existing owner, configuration effects and status ports borrowed for one mutation.
pub struct OrdinaryAdminAdsConfigurationMutationPorts<'ports, E, S> {
    pub authorizer: &'ports OwnerAuthorizer,
    pub user: &'ports AuthorizedUser<'ports>,
    pub effects: &'ports E,
    pub status: &'ports mut S,
}

/// identify the exact registered configuration write retained by one response.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OrdinaryAdminAdsConfigurationMutationKind {
    Global,
    Placement,
}

/// one completed owner-admin configuration mutation with admitted and route-owned fields.
pub struct OrdinaryAdminAdsConfigurationMutationResponse<'request> {
    pub allow_origin: Option<&'request str>,
    pub cache: CacheHeaders,
    pub kind: OrdinaryAdminAdsConfigurationMutationKind,
    pub rate: Option<Draft8Headers>,
    pub strict_transport_security: Option<&'static str>,
    pub vary_append: Option<&'static str>,
    response: AdminAdConfigurationWireResponse,
}

impl OrdinaryAdminAdsConfigurationMutationResponse<'_> {
    /// apply the existing PUT response sender.
    pub fn plan<'body, 'headers>(
        &'body self,
        freshness: Freshness<'headers>,
    ) -> OrdinaryAdminAdsConfigurationMutationPlan<'body, 'headers> {
        let buffered = self.response.plan_put(freshness);
        OrdinaryAdminAdsConfigurationMutationPlan {
            content_type: (!buffered.strip_content_type)
                .then_some(self.response.metadata.content_type),
            robots: self.response.metadata.x_robots_tag,
            buffered,
        }
    }

    /// lend the exact existing route owner's private representation.
    pub fn representation(&self) -> &[u8] {
        self.response.representation()
    }
}

/// final route fields beside the shared buffered sender result.
pub struct OrdinaryAdminAdsConfigurationMutationPlan<'body, 'headers> {
    pub buffered: BufferedPlan<'body, 'headers>,
    pub content_type: Option<&'static str>,
    pub robots: Option<&'static str>,
}

/// return every nonconfiguration route to its original application owner.
pub enum OrdinaryAdminAdsConfigurationMutationApplication<'request, T> {
    Response(OrdinaryAdminAdsConfigurationMutationResponse<'request>),
    Other {
        request: BoundOrdinaryApplicationRequest<'request, T>,
        body: AdminTypedConfirmationBody,
    },
}

/// one unselected parser dispatch retaining its decoded body.
pub struct OrdinaryAdminAdsConfigurationMutationHandoff<'request, T> {
    pub dispatch: OrdinaryParsedDispatch<'request, T>,
    pub body: AdminTypedConfirmationBody,
}

/// execute one registered global or placement replacement through its exact route owner.
pub async fn execute_ordinary_admin_ads_configuration_mutation<'request, T, E, S>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    body: AdminTypedConfirmationBody,
    ports: OrdinaryAdminAdsConfigurationMutationPorts<'_, E, S>,
) -> Result<OrdinaryAdminAdsConfigurationMutationApplication<'request, T>, ScheduleWireError>
where
    E: AdminAdConfigurationEffects,
    S: FnMut() -> WsfStatus,
{
    let resolution = request.resolution(environment);
    // transfer the body only after exact configuration mutation selection and parameter decoding
    let route = match select_admin_ad_configuration_mutation(&resolution, body) {
        Ok(route) => route,
        Err(body) => {
            return Ok(OrdinaryAdminAdsConfigurationMutationApplication::Other { request, body });
        }
    };
    // retain only the two configuration write registrations that have existing typed owners
    let (kind, response) = match route {
        AdminAdConfigurationMutationDispatchRoute::Global { route, body } => (
            OrdinaryAdminAdsConfigurationMutationKind::Global,
            route
                .execute(
                    ports.authorizer,
                    ports.user,
                    body,
                    &mut *ports.status,
                    ports.effects,
                )
                .await?,
        ),
        AdminAdConfigurationMutationDispatchRoute::Placement { route, body } => (
            OrdinaryAdminAdsConfigurationMutationKind::Placement,
            route
                .execute(
                    ports.authorizer,
                    ports.user,
                    body,
                    &mut *ports.status,
                    ports.effects,
                )
                .await?,
        ),
    };
    Ok(OrdinaryAdminAdsConfigurationMutationApplication::Response(
        finish_configuration_mutation(request, kind, response),
    ))
}

/// execute and write one admitted global or placement replacement.
pub async fn execute_ordinary_admin_ads_configuration_mutation_terminal<'request, T, E, S, O>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    body: AdminTypedConfirmationBody,
    ports: OrdinaryAdminAdsConfigurationMutationPorts<'_, E, S>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<
    Option<OrdinaryAdminAdsConfigurationMutationHandoff<'request, T>>,
    OrdinaryTerminalError<O::Error>,
>
where
    E: AdminAdConfigurationEffects,
    S: FnMut() -> WsfStatus,
    O: BufferedResponseSink,
{
    use OrdinaryTerminalError as Error;

    // every parser-owned outcome retains its independently decoded body
    let request = match dispatch {
        OrdinaryParsedDispatch::Admitted(request) => request,
        dispatch => {
            return Ok(Some(OrdinaryAdminAdsConfigurationMutationHandoff {
                dispatch,
                body,
            }));
        }
    };
    // the existing application retains canonical global or placement selection and policy
    match execute_ordinary_admin_ads_configuration_mutation(request, environment, body, ports)
        .await
        .map_err(Error::Wire)?
    {
        OrdinaryAdminAdsConfigurationMutationApplication::Response(response) => {
            response.write(freshness, output).map_err(Error::Output)?;
            Ok(None)
        }
        OrdinaryAdminAdsConfigurationMutationApplication::Other { request, body } => {
            Ok(Some(OrdinaryAdminAdsConfigurationMutationHandoff {
                dispatch: OrdinaryParsedDispatch::Admitted(request),
                body,
            }))
        }
    }
}

/// bind existing configuration metadata to the already-admitted outer response fields.
fn finish_configuration_mutation<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    kind: OrdinaryAdminAdsConfigurationMutationKind,
    response: AdminAdConfigurationWireResponse,
) -> OrdinaryAdminAdsConfigurationMutationResponse<'request> {
    let strict_transport_security = request.ingress().selection().strict_transport_security;
    OrdinaryAdminAdsConfigurationMutationResponse {
        allow_origin: request.cors.origin,
        cache: CacheHeaders {
            cache_control: Some(response.metadata.cache_control),
            cdn_cache_control: Some(response.metadata.cdn_cache_control),
            surrogate_control: Some(response.metadata.surrogate_control),
        },
        kind,
        rate: request.rate_headers,
        strict_transport_security,
        vary_append: request.cors.vary,
        response,
    }
}

#[cfg(test)]
#[path = "ordinary_admin_ads_configuration_mutation_application_tests.rs"]
pub(in crate::api) mod tests;
