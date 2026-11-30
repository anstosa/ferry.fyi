//! Execute admitted owner-admin ads campaign, inventory, report, and share reads.
//!
//! The ordinary boundary retains outer admission and decoded query ownership. Existing ads
//! dispatch and route owners retain parameter decoding, owner authorization, service privacy,
//! response serialization, attachment metadata, and GET or implicit HEAD behavior.

use crate::{
    contract::WsfStatus,
    http::{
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
    admin_ad_campaign_route_wire::{AdminAdCampaignReadMethod, AdminAdCampaignWireResponse},
    admin_ad_campaign_routes::AdminAdCampaignRoutesEffects,
    admin_ad_inventory_route::AdminAdInventoryEffects,
    admin_ad_inventory_route_wire::{AdminAdInventoryReadMethod, AdminAdInventoryWireResponse},
    ads_ordinary_dispatch::{
        AdsOrdinaryDispatch, AdsOrdinaryDispatchInput, AdsOrdinaryRoute, dispatch_ads_ordinary,
    },
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_intake_terminal::OrdinaryTerminalError,
    public_schedule_json::ScheduleWireError,
};

/// Existing owner and read effects borrowed for one admitted admin ads request.
pub struct OrdinaryAdminAdsReadPorts<'ports, C, I, S> {
    pub authorizer: &'ports OwnerAuthorizer,
    pub user: &'ports AuthorizedUser<'ports>,
    pub campaign_effects: &'ports C,
    pub inventory_effects: &'ports I,
    pub status: &'ports mut S,
}

/// Identify only the five owner-admin read families composed by this application.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OrdinaryAdminAdsReadKind {
    Campaigns,
    Inventory,
    CampaignReportCsv,
    CampaignReport,
    ReportShares,
}

enum OrdinaryAdminAdsReadWireResponse {
    Campaign {
        method: AdminAdCampaignReadMethod,
        response: AdminAdCampaignWireResponse,
    },
    Inventory {
        method: AdminAdInventoryReadMethod,
        response: AdminAdInventoryWireResponse,
    },
}

/// A completed owner-admin ads read retaining admitted and route-owned response fields.
pub struct OrdinaryAdminAdsReadResponse<'request> {
    pub allow_origin: Option<&'request str>,
    pub cache: CacheHeaders,
    pub kind: OrdinaryAdminAdsReadKind,
    pub rate: Option<Draft8Headers>,
    pub strict_transport_security: Option<&'static str>,
    pub vary_append: Option<&'static str>,
    response: OrdinaryAdminAdsReadWireResponse,
}

impl OrdinaryAdminAdsReadResponse<'_> {
    /// Apply the selected existing GET or implicit HEAD response sender.
    pub fn plan<'body, 'headers>(
        &'body self,
        freshness: Freshness<'headers>,
    ) -> OrdinaryAdminAdsReadResponsePlan<'body, 'headers> {
        match &self.response {
            OrdinaryAdminAdsReadWireResponse::Campaign { method, response } => {
                let buffered = response.plan_read(*method, freshness);
                OrdinaryAdminAdsReadResponsePlan {
                    content_disposition: response.metadata.content_disposition.as_deref(),
                    content_type: (!buffered.strip_content_type)
                        .then_some(response.metadata.content_type),
                    route_content_length: response.metadata.content_length,
                    robots: response.metadata.x_robots_tag,
                    buffered,
                }
            }
            OrdinaryAdminAdsReadWireResponse::Inventory { method, response } => {
                let buffered = response.plan_read(*method, freshness);
                OrdinaryAdminAdsReadResponsePlan {
                    content_disposition: None,
                    content_type: (!buffered.strip_content_type)
                        .then_some(response.metadata.content_type),
                    route_content_length: None,
                    robots: response.metadata.x_robots_tag,
                    buffered,
                }
            }
        }
    }

    /// Lend the complete representation even when implicit HEAD suppresses transmission.
    pub fn representation(&self) -> &[u8] {
        match &self.response {
            OrdinaryAdminAdsReadWireResponse::Campaign { response, .. } => {
                response.representation()
            }
            OrdinaryAdminAdsReadWireResponse::Inventory { response, .. } => {
                response.representation()
            }
        }
    }
}

/// Final route-owned read fields beside the shared buffered sender result.
pub struct OrdinaryAdminAdsReadResponsePlan<'body, 'headers> {
    pub buffered: BufferedPlan<'body, 'headers>,
    pub content_disposition: Option<&'body str>,
    pub content_type: Option<&'static str>,
    pub robots: Option<&'static str>,
    pub route_content_length: Option<usize>,
}

/// Return every nonread route to its original admitted owner unchanged.
pub enum OrdinaryAdminAdsReadApplication<'request, T> {
    Response(OrdinaryAdminAdsReadResponse<'request>),
    Other(BoundOrdinaryApplicationRequest<'request, T>),
}

/// Execute one canonical owner-admin ads read through its existing typed route owner.
pub async fn execute_ordinary_admin_ads_read<'request, T, C, I, S>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    input: AdsOrdinaryDispatchInput<'_>,
    ports: OrdinaryAdminAdsReadPorts<'_, C, I, S>,
) -> Result<OrdinaryAdminAdsReadApplication<'request, T>, ScheduleWireError>
where
    C: AdminAdCampaignRoutesEffects,
    I: AdminAdInventoryEffects,
    S: FnMut() -> WsfStatus,
{
    let resolution = request.resolution(environment);
    let AdsOrdinaryDispatch::Route(route) = dispatch_ads_ordinary(&resolution, input) else {
        return Ok(OrdinaryAdminAdsReadApplication::Other(request));
    };
    let response = match route {
        AdsOrdinaryRoute::AdminCampaigns(route) => {
            let method = route.method();
            let response = route
                .execute(
                    ports.authorizer,
                    ports.user,
                    &mut *ports.status,
                    ports.campaign_effects,
                )
                .await?;
            finish_campaign_read(
                request,
                OrdinaryAdminAdsReadKind::Campaigns,
                method,
                response,
            )
        }
        AdsOrdinaryRoute::AdminInventory(route) => {
            let method = route.method();
            let response = route
                .execute(
                    ports.authorizer,
                    ports.user,
                    &mut *ports.status,
                    ports.inventory_effects,
                )
                .await?;
            finish_inventory_read(request, method, response)
        }
        AdsOrdinaryRoute::AdminCampaignReportCsv(route) => {
            let method = route.method();
            let response = route
                .execute(
                    ports.authorizer,
                    ports.user,
                    &mut *ports.status,
                    ports.campaign_effects,
                )
                .await?;
            finish_campaign_read(
                request,
                OrdinaryAdminAdsReadKind::CampaignReportCsv,
                method,
                response,
            )
        }
        AdsOrdinaryRoute::AdminCampaignReport(route) => {
            let method = route.method();
            let response = route
                .execute(
                    ports.authorizer,
                    ports.user,
                    &mut *ports.status,
                    ports.campaign_effects,
                )
                .await?;
            finish_campaign_read(
                request,
                OrdinaryAdminAdsReadKind::CampaignReport,
                method,
                response,
            )
        }
        AdsOrdinaryRoute::AdminReportShares(route) => {
            let method = route.method();
            let response = route
                .execute(
                    ports.authorizer,
                    ports.user,
                    &mut *ports.status,
                    ports.campaign_effects,
                )
                .await?;
            finish_campaign_read(
                request,
                OrdinaryAdminAdsReadKind::ReportShares,
                method,
                response,
            )
        }
        _ => return Ok(OrdinaryAdminAdsReadApplication::Other(request)),
    };
    Ok(OrdinaryAdminAdsReadApplication::Response(response))
}

/// execute one existing owner-admin ads read and write its finalized response.
pub async fn execute_ordinary_admin_ads_read_terminal<'request, T, C, I, S, O>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    input: AdsOrdinaryDispatchInput<'_>,
    ports: OrdinaryAdminAdsReadPorts<'_, C, I, S>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<Option<OrdinaryParsedDispatch<'request, T>>, OrdinaryTerminalError<O::Error>>
where
    C: AdminAdCampaignRoutesEffects,
    I: AdminAdInventoryEffects,
    S: FnMut() -> WsfStatus,
    O: BufferedResponseSink,
{
    // keep every non-admitted parser outcome at its current owner
    let OrdinaryParsedDispatch::Admitted(request) = dispatch else {
        return Ok(Some(dispatch));
    };
    match execute_ordinary_admin_ads_read(request, environment, input, ports)
        .await
        .map_err(OrdinaryTerminalError::Wire)?
    {
        OrdinaryAdminAdsReadApplication::Response(response) => {
            response
                .write(freshness, output)
                .map_err(OrdinaryTerminalError::Output)?;
            Ok(None)
        }
        OrdinaryAdminAdsReadApplication::Other(request) => {
            Ok(Some(OrdinaryParsedDispatch::Admitted(request)))
        }
    }
}

/// Bind one campaign-family response to its already-admitted outer fields.
fn finish_campaign_read<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    kind: OrdinaryAdminAdsReadKind,
    method: AdminAdCampaignReadMethod,
    response: AdminAdCampaignWireResponse,
) -> OrdinaryAdminAdsReadResponse<'request> {
    let strict_transport_security = request.ingress().selection().strict_transport_security;
    OrdinaryAdminAdsReadResponse {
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
        response: OrdinaryAdminAdsReadWireResponse::Campaign { method, response },
    }
}

/// Bind one inventory response to its already-admitted outer fields.
fn finish_inventory_read<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    method: AdminAdInventoryReadMethod,
    response: AdminAdInventoryWireResponse,
) -> OrdinaryAdminAdsReadResponse<'request> {
    let strict_transport_security = request.ingress().selection().strict_transport_security;
    OrdinaryAdminAdsReadResponse {
        allow_origin: request.cors.origin,
        cache: CacheHeaders {
            cache_control: Some(response.metadata.cache_control),
            cdn_cache_control: Some(response.metadata.cdn_cache_control),
            surrogate_control: Some(response.metadata.surrogate_control),
        },
        kind: OrdinaryAdminAdsReadKind::Inventory,
        rate: request.rate_headers,
        strict_transport_security,
        vary_append: request.cors.vary,
        response: OrdinaryAdminAdsReadWireResponse::Inventory { method, response },
    }
}

#[cfg(test)]
#[path = "ordinary_admin_ads_read_application_tests.rs"]
mod tests;
