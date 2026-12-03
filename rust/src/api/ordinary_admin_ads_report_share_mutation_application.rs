//! execute admitted owner-admin report-share writes through existing typed route owners.
//!
//! authentication, owner authorization, typed confirmation and persistence remain outside this
//! boundary. Only registered share creation and revocation are composed; every unrelated ads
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
    admin_ad_campaign_route_wire::AdminAdCampaignWireResponse,
    admin_ad_campaign_routes::AdminAdCampaignRoutesEffects,
    ads_ordinary_dispatch::{
        AdminAdReportShareMutationDispatchRoute, select_admin_ad_report_share_mutation,
    },
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_intake_terminal::OrdinaryTerminalError,
    public_schedule_json::ScheduleWireError,
};

/// existing owner, campaign effects and status ports borrowed for one share mutation.
pub struct OrdinaryAdminAdsReportShareMutationPorts<'ports, E, S> {
    pub authorizer: &'ports OwnerAuthorizer,
    pub user: &'ports AuthorizedUser<'ports>,
    pub effects: &'ports E,
    pub status: &'ports mut S,
}

/// identify the exact registered report-share write retained by one response.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OrdinaryAdminAdsReportShareMutationKind {
    Create,
    Revoke,
}

/// one completed owner-admin report-share mutation with admitted and route-owned fields.
pub struct OrdinaryAdminAdsReportShareMutationResponse<'request> {
    pub allow_origin: Option<&'request str>,
    pub cache: CacheHeaders,
    pub kind: OrdinaryAdminAdsReportShareMutationKind,
    pub rate: Option<Draft8Headers>,
    pub strict_transport_security: Option<&'static str>,
    pub vary_append: Option<&'static str>,
    response: AdminAdCampaignWireResponse,
}

impl OrdinaryAdminAdsReportShareMutationResponse<'_> {
    /// apply the existing POST response sender.
    pub fn plan<'body, 'headers>(
        &'body self,
        freshness: Freshness<'headers>,
    ) -> OrdinaryAdminAdsReportShareMutationPlan<'body, 'headers> {
        let buffered = self.response.plan_post(freshness);
        OrdinaryAdminAdsReportShareMutationPlan {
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
pub struct OrdinaryAdminAdsReportShareMutationPlan<'body, 'headers> {
    pub buffered: BufferedPlan<'body, 'headers>,
    pub content_type: Option<&'static str>,
    pub robots: Option<&'static str>,
}

/// return every non-report-share route to its original application owner.
pub enum OrdinaryAdminAdsReportShareMutationApplication<'request, T> {
    Response(OrdinaryAdminAdsReportShareMutationResponse<'request>),
    Other {
        request: BoundOrdinaryApplicationRequest<'request, T>,
        body: AdminTypedConfirmationBody,
    },
}

/// one unselected parser dispatch retaining its decoded body.
pub struct OrdinaryAdminAdsReportShareMutationHandoff<'request, T> {
    pub dispatch: OrdinaryParsedDispatch<'request, T>,
    pub body: AdminTypedConfirmationBody,
}

/// execute one registered report-share creation or revocation through its exact route owner.
pub async fn execute_ordinary_admin_ads_report_share_mutation<'request, T, E, S>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    body: AdminTypedConfirmationBody,
    ports: OrdinaryAdminAdsReportShareMutationPorts<'_, E, S>,
) -> Result<OrdinaryAdminAdsReportShareMutationApplication<'request, T>, ScheduleWireError>
where
    E: AdminAdCampaignRoutesEffects,
    S: FnMut() -> WsfStatus,
{
    let resolution = request.resolution(environment);
    // transfer the body only after exact report-share selection and parameter decoding
    let route = match select_admin_ad_report_share_mutation(&resolution, body) {
        Ok(route) => route,
        Err(body) => {
            return Ok(OrdinaryAdminAdsReportShareMutationApplication::Other { request, body });
        }
    };
    // retain only the two report-share write registrations that have existing typed owners
    let (kind, response) = match route {
        AdminAdReportShareMutationDispatchRoute::Create { route, body } => (
            OrdinaryAdminAdsReportShareMutationKind::Create,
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
        AdminAdReportShareMutationDispatchRoute::Revoke { route, body } => (
            OrdinaryAdminAdsReportShareMutationKind::Revoke,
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
    Ok(OrdinaryAdminAdsReportShareMutationApplication::Response(
        finish_report_share_mutation(request, kind, response),
    ))
}

/// execute and write one admitted report-share creation or revocation.
pub async fn execute_ordinary_admin_ads_report_share_mutation_terminal<'request, T, E, S, O>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    body: AdminTypedConfirmationBody,
    ports: OrdinaryAdminAdsReportShareMutationPorts<'_, E, S>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<
    Option<OrdinaryAdminAdsReportShareMutationHandoff<'request, T>>,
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
            return Ok(Some(OrdinaryAdminAdsReportShareMutationHandoff {
                dispatch,
                body,
            }));
        }
    };
    // the existing application retains canonical create or revoke selection and policy
    match execute_ordinary_admin_ads_report_share_mutation(request, environment, body, ports)
        .await
        .map_err(Error::Wire)?
    {
        OrdinaryAdminAdsReportShareMutationApplication::Response(response) => {
            response.write(freshness, output).map_err(Error::Output)?;
            Ok(None)
        }
        OrdinaryAdminAdsReportShareMutationApplication::Other { request, body } => {
            Ok(Some(OrdinaryAdminAdsReportShareMutationHandoff {
                dispatch: OrdinaryParsedDispatch::Admitted(request),
                body,
            }))
        }
    }
}

/// bind existing report-share metadata to the already-admitted outer response fields.
fn finish_report_share_mutation<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    kind: OrdinaryAdminAdsReportShareMutationKind,
    response: AdminAdCampaignWireResponse,
) -> OrdinaryAdminAdsReportShareMutationResponse<'request> {
    let strict_transport_security = request.ingress().selection().strict_transport_security;
    OrdinaryAdminAdsReportShareMutationResponse {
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
#[path = "ordinary_admin_ads_report_share_mutation_application_tests.rs"]
pub(in crate::api) mod tests;
