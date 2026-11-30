//! execute admitted owner-admin ad campaign writes through existing typed route owners.
//!
//! authentication, owner authorization, typed confirmation, schedule policy and persistence
//! remain outside this boundary. Only registered campaign creation and early-disable routes are
//! composed; report-share and every unrelated ads route remain explicit handoffs.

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
    admin_ad_campaign_route_wire::AdminAdCampaignWireResponse,
    admin_ad_campaign_routes::AdminAdCampaignRoutesEffects,
    ads_ordinary_dispatch::{
        AdminAdCampaignMutationDispatchRoute, select_admin_ad_campaign_mutation,
    },
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_intake_terminal::OrdinaryTerminalError,
    public_schedule_json::ScheduleWireError,
};

/// existing owner, campaign effects and status ports borrowed for one mutation.
pub struct OrdinaryAdminAdsCampaignMutationPorts<'ports, E, S> {
    pub authorizer: &'ports OwnerAuthorizer,
    pub user: &'ports AuthorizedUser<'ports>,
    pub effects: &'ports E,
    pub status: &'ports mut S,
}

/// identify the exact registered campaign write owner retained by one response.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OrdinaryAdminAdsCampaignMutationKind {
    Create,
    Disable,
}

/// one completed owner-admin campaign mutation with admitted and route-owned fields.
pub struct OrdinaryAdminAdsCampaignMutationResponse<'request> {
    pub allow_origin: Option<&'request str>,
    pub cache: CacheHeaders,
    pub kind: OrdinaryAdminAdsCampaignMutationKind,
    pub rate: Option<Draft8Headers>,
    pub strict_transport_security: Option<&'static str>,
    pub vary_append: Option<&'static str>,
    response: AdminAdCampaignWireResponse,
}

impl OrdinaryAdminAdsCampaignMutationResponse<'_> {
    /// apply the existing POST response sender.
    pub fn plan<'body, 'headers>(
        &'body self,
        freshness: Freshness<'headers>,
    ) -> OrdinaryAdminAdsCampaignMutationPlan<'body, 'headers> {
        let buffered = self.response.plan_post(freshness);
        OrdinaryAdminAdsCampaignMutationPlan {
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
pub struct OrdinaryAdminAdsCampaignMutationPlan<'body, 'headers> {
    pub buffered: BufferedPlan<'body, 'headers>,
    pub content_type: Option<&'static str>,
    pub robots: Option<&'static str>,
}

/// return every noncampaign or nonwrite route to its original application owner.
pub enum OrdinaryAdminAdsCampaignMutationApplication<'request, T> {
    Response(OrdinaryAdminAdsCampaignMutationResponse<'request>),
    Other {
        request: BoundOrdinaryApplicationRequest<'request, T>,
        body: AdminTypedConfirmationBody,
    },
}

/// one unselected parser dispatch retaining its decoded body
pub struct OrdinaryAdminAdsCampaignMutationHandoff<'request, T> {
    pub dispatch: OrdinaryParsedDispatch<'request, T>,
    pub body: AdminTypedConfirmationBody,
}

/// execute one registered campaign creation or early-disable through its exact route owner.
pub async fn execute_ordinary_admin_ads_campaign_mutation<'request, T, E, S>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    body: AdminTypedConfirmationBody,
    ports: OrdinaryAdminAdsCampaignMutationPorts<'_, E, S>,
) -> Result<OrdinaryAdminAdsCampaignMutationApplication<'request, T>, ScheduleWireError>
where
    E: AdminAdCampaignRoutesEffects,
    S: FnMut() -> WsfStatus,
{
    let resolution = request.resolution(environment);
    // transfer the body only after exact campaign mutation selection and parameter decoding
    let route = match select_admin_ad_campaign_mutation(&resolution, body) {
        Ok(route) => route,
        Err(body) => {
            return Ok(OrdinaryAdminAdsCampaignMutationApplication::Other { request, body });
        }
    };
    // retain only the two campaign write registrations that have existing typed owners
    let (kind, response) = match route {
        AdminAdCampaignMutationDispatchRoute::Create { route, body } => (
            OrdinaryAdminAdsCampaignMutationKind::Create,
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
        AdminAdCampaignMutationDispatchRoute::Disable { route, body } => (
            OrdinaryAdminAdsCampaignMutationKind::Disable,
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
    Ok(OrdinaryAdminAdsCampaignMutationApplication::Response(
        finish_campaign_mutation(request, kind, response),
    ))
}

/// Execute and write one admitted campaign creation or early-disable route.
pub async fn execute_ordinary_admin_ads_campaign_mutation_terminal<'request, T, E, S, O>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    body: AdminTypedConfirmationBody,
    ports: OrdinaryAdminAdsCampaignMutationPorts<'_, E, S>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<
    Option<OrdinaryAdminAdsCampaignMutationHandoff<'request, T>>,
    OrdinaryTerminalError<O::Error>,
>
where
    E: AdminAdCampaignRoutesEffects,
    S: FnMut() -> WsfStatus,
    O: BufferedResponseSink,
{
    use OrdinaryTerminalError as Error;

    // every parser-owned outcome retains its independently decoded body
    let request = match dispatch {
        OrdinaryParsedDispatch::Admitted(request) => request,
        dispatch => {
            return Ok(Some(OrdinaryAdminAdsCampaignMutationHandoff {
                dispatch,
                body,
            }));
        }
    };
    // the existing application retains canonical create or disable selection and policy
    match execute_ordinary_admin_ads_campaign_mutation(request, environment, body, ports)
        .await
        .map_err(Error::Wire)?
    {
        OrdinaryAdminAdsCampaignMutationApplication::Response(response) => {
            response.write(freshness, output).map_err(Error::Output)?;
            Ok(None)
        }
        OrdinaryAdminAdsCampaignMutationApplication::Other { request, body } => {
            Ok(Some(OrdinaryAdminAdsCampaignMutationHandoff {
                dispatch: OrdinaryParsedDispatch::Admitted(request),
                body,
            }))
        }
    }
}

/// bind existing campaign metadata to the already-admitted outer response fields.
fn finish_campaign_mutation<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    kind: OrdinaryAdminAdsCampaignMutationKind,
    response: AdminAdCampaignWireResponse,
) -> OrdinaryAdminAdsCampaignMutationResponse<'request> {
    let strict_transport_security = request.ingress().selection().strict_transport_security;
    OrdinaryAdminAdsCampaignMutationResponse {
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
#[path = "ordinary_admin_ads_campaign_mutation_application_tests.rs"]
mod tests;
