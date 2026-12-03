//! Execute admitted public ad POSTs and the owner configuration read through existing owners.
//!
//! The ordinary boundary retains body decoding, CORS, and rate admission. Existing ad owners
//! retain optional authentication, origin policy, supporter consent, token validation, owner
//! authorization, business effects, response bytes, and final response metadata.

use js_json_text::Json;

use crate::{
    contract::WsfStatus,
    http::{
        application_auth::AuthorizedUser, application_owner::OwnerAuthorizer,
        buffered_response::BufferedPlan, cache::CacheHeaders, freshness::Freshness,
        ordinary_request_body::BoundOrdinaryApplicationRequest, rate_limit::Draft8Headers,
    },
};

use super::{
    ad_exposure_route::{AdExposureAuth, AdExposureEffects, AdExposureOrigin},
    ad_mutation_route::AdMutationEffects,
    ad_route_wire::AdRouteWireResponse,
    admin_ad_configuration_route_wire::{
        AdminAdConfigurationReadMethod, AdminAdConfigurationWireResponse,
    },
    admin_ad_configuration_routes::AdminAdConfigurationEffects,
    ads_ordinary_dispatch::{
        AdsOrdinaryDispatch, AdsOrdinaryDispatchInput, AdsOrdinaryRoute, dispatch_ads_ordinary,
    },
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    public_schedule_json::ScheduleWireError,
};

/// Existing public ad owners and the final status source for one admitted POST.
pub struct OrdinaryPublicAdsPorts<'ports, 'decision, 'identity, 'origin, E, M, S> {
    pub auth: AdExposureAuth<'decision, 'identity>,
    pub origin: AdExposureOrigin<'origin>,
    pub exposure_effects: &'ports E,
    pub mutation_effects: &'ports M,
    pub status: &'ports mut S,
}

/// A completed public ad POST retaining admitted outer and route-owned response fields.
pub struct OrdinaryPublicAdsResponse<'request> {
    pub allow_origin: Option<&'request str>,
    pub cache: CacheHeaders,
    pub rate: Option<Draft8Headers>,
    pub strict_transport_security: Option<&'static str>,
    pub vary_append: Option<&'static str>,
    response: AdRouteWireResponse,
}

impl OrdinaryPublicAdsResponse<'_> {
    /// Apply the existing POST sender to the exact retained route response.
    pub fn plan<'body, 'headers>(
        &'body self,
        freshness: Freshness<'headers>,
    ) -> OrdinaryPublicAdsResponsePlan<'body, 'headers> {
        let buffered = self.response.plan_post(freshness);
        OrdinaryPublicAdsResponsePlan {
            content_type: (!buffered.strip_content_type)
                .then_some(self.response.content_type)
                .flatten(),
            robots: self.response.x_robots_tag,
            www_authenticate: self.response.www_authenticate.as_deref(),
            buffered,
        }
    }

    /// Lend the exact route representation when the source POST has a body.
    pub fn representation(&self) -> Option<&[u8]> {
        self.response.representation()
    }
}

/// Final public ad route headers beside the shared buffered sender result.
pub struct OrdinaryPublicAdsResponsePlan<'body, 'headers> {
    pub buffered: BufferedPlan<'body, 'headers>,
    pub content_type: Option<&'static str>,
    pub robots: &'static str,
    pub www_authenticate: Option<&'body str>,
}

/// Return unrelated admitted requests to their original application owner unchanged.
pub enum OrdinaryPublicAdsApplication<'request, T> {
    Response(OrdinaryPublicAdsResponse<'request>),
    Other(BoundOrdinaryApplicationRequest<'request, T>),
}

/// Execute one canonical public exposure, measurement, or click after ordinary admission.
pub async fn execute_ordinary_public_ads<'request, J, E, M, S>(
    request: BoundOrdinaryApplicationRequest<'request, J::Node>,
    environment: OrdinaryRuntimeEnvironment,
    json: &J,
    ports: OrdinaryPublicAdsPorts<'_, '_, '_, '_, E, M, S>,
) -> Result<OrdinaryPublicAdsApplication<'request, J::Node>, ScheduleWireError>
where
    J: Json,
    E: AdExposureEffects,
    M: AdMutationEffects,
    S: FnMut() -> WsfStatus,
{
    let Some(route) = select_ads_route(
        &request,
        environment,
        AdsOrdinaryDispatchInput::without_queries(),
    ) else {
        return Ok(OrdinaryPublicAdsApplication::Other(request));
    };
    let root = request.body().copied();
    let response = match route {
        AdsOrdinaryRoute::AdExposure(route) => {
            route
                .execute(
                    ports.auth,
                    ports.origin,
                    json,
                    root,
                    &mut *ports.status,
                    ports.exposure_effects,
                )
                .await?
        }
        AdsOrdinaryRoute::AdMeasure(route) => {
            route
                .execute(
                    ports.auth,
                    ports.origin,
                    json,
                    root,
                    &mut *ports.status,
                    ports.mutation_effects,
                )
                .await?
        }
        AdsOrdinaryRoute::AdClick(route) => {
            route
                .execute(
                    ports.auth,
                    ports.origin,
                    json,
                    root,
                    &mut *ports.status,
                    ports.mutation_effects,
                )
                .await?
        }
        _ => return Ok(OrdinaryPublicAdsApplication::Other(request)),
    };
    Ok(OrdinaryPublicAdsApplication::Response(finish_public_ads(
        request, response,
    )))
}

/// A completed owner configuration read retaining admitted and route-owned response fields.
pub struct OrdinaryAdminAdConfigurationResponse<'request> {
    pub allow_origin: Option<&'request str>,
    pub cache: CacheHeaders,
    pub rate: Option<Draft8Headers>,
    pub strict_transport_security: Option<&'static str>,
    pub vary_append: Option<&'static str>,
    method: AdminAdConfigurationReadMethod,
    response: AdminAdConfigurationWireResponse,
}

impl OrdinaryAdminAdConfigurationResponse<'_> {
    /// Apply the selected GET or implicit HEAD sender to the owner-authorized representation.
    pub fn plan<'body, 'headers>(
        &'body self,
        freshness: Freshness<'headers>,
    ) -> OrdinaryAdminAdConfigurationResponsePlan<'body, 'headers> {
        let buffered = self.response.plan_read(self.method, freshness);
        OrdinaryAdminAdConfigurationResponsePlan {
            content_type: (!buffered.strip_content_type)
                .then_some(self.response.metadata.content_type),
            robots: self.response.metadata.x_robots_tag,
            buffered,
        }
    }

    /// Lend the complete owner representation even when HEAD suppresses transmission.
    pub fn representation(&self) -> &[u8] {
        self.response.representation()
    }
}

/// Final owner configuration fields beside the shared buffered sender result.
pub struct OrdinaryAdminAdConfigurationResponsePlan<'body, 'headers> {
    pub buffered: BufferedPlan<'body, 'headers>,
    pub content_type: Option<&'static str>,
    pub robots: Option<&'static str>,
}

/// Return every nonconfiguration route to its original admitted owner unchanged.
pub enum OrdinaryAdminAdConfigurationApplication<'request, T> {
    Response(OrdinaryAdminAdConfigurationResponse<'request>),
    Other(BoundOrdinaryApplicationRequest<'request, T>),
}

/// Execute only the canonical owner configuration GET or implicit HEAD registration.
pub async fn execute_ordinary_admin_ad_configuration_read<'request, T, E, S>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    effects: &E,
    status: &mut S,
) -> Result<OrdinaryAdminAdConfigurationApplication<'request, T>, ScheduleWireError>
where
    E: AdminAdConfigurationEffects,
    S: FnMut() -> WsfStatus,
{
    let Some(AdsOrdinaryRoute::AdminConfiguration(route)) = select_ads_route(
        &request,
        environment,
        AdsOrdinaryDispatchInput::without_queries(),
    ) else {
        return Ok(OrdinaryAdminAdConfigurationApplication::Other(request));
    };
    let method = route.method();
    let response = route
        .execute(authorizer, user, &mut *status, effects)
        .await?;
    Ok(OrdinaryAdminAdConfigurationApplication::Response(
        finish_admin_configuration(request, method, response),
    ))
}

/// Select one canonical ads route from the already-admitted request head.
fn select_ads_route<'input, T>(
    request: &BoundOrdinaryApplicationRequest<'_, T>,
    environment: OrdinaryRuntimeEnvironment,
    input: AdsOrdinaryDispatchInput<'input>,
) -> Option<AdsOrdinaryRoute<'input>> {
    let resolution = request.resolution(environment);
    // every outer-middleware, parameter, and unrelated registration remains with its owner
    match dispatch_ads_ordinary(&resolution, input) {
        AdsOrdinaryDispatch::Route(route) => Some(route),
        AdsOrdinaryDispatch::Handoff(_) => None,
    }
}

/// Bind one public route response to its already-admitted outer response fields.
fn finish_public_ads<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    response: AdRouteWireResponse,
) -> OrdinaryPublicAdsResponse<'request> {
    let strict_transport_security = request.ingress().selection().strict_transport_security;
    OrdinaryPublicAdsResponse {
        allow_origin: request.cors.origin,
        cache: CacheHeaders {
            cache_control: Some(response.cache_control),
            cdn_cache_control: Some(response.cdn_cache_control),
            surrogate_control: Some(response.surrogate_control),
        },
        rate: request.rate_headers,
        strict_transport_security,
        vary_append: request.cors.vary,
        response,
    }
}

/// Bind one owner read response to its already-admitted outer response fields.
fn finish_admin_configuration<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    method: AdminAdConfigurationReadMethod,
    response: AdminAdConfigurationWireResponse,
) -> OrdinaryAdminAdConfigurationResponse<'request> {
    let strict_transport_security = request.ingress().selection().strict_transport_security;
    OrdinaryAdminAdConfigurationResponse {
        allow_origin: request.cors.origin,
        cache: CacheHeaders {
            cache_control: Some(response.metadata.cache_control),
            cdn_cache_control: Some(response.metadata.cdn_cache_control),
            surrogate_control: Some(response.metadata.surrogate_control),
        },
        rate: request.rate_headers,
        strict_transport_security,
        vary_append: request.cors.vary,
        method,
        response,
    }
}

#[cfg(test)]
#[path = "ordinary_ads_application_tests.rs"]
mod tests;
