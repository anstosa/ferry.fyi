//! Execute admitted private feature, supporter, and iOS-migration status reads.
//!
//! Required authentication remains outside this application and supplies only an
//! `AuthorizedUser`. Existing account route owners retain effect ordering, token-time use,
//! response serialization, GET or implicit HEAD behavior, and private failure policy.

use crate::{
    contract::HttpMethod,
    http::{
        application_auth::AuthorizedUser, buffered_response::BufferedPlan, cache::CacheHeaders,
        freshness::Freshness, ordinary_request_body::BoundOrdinaryApplicationRequest,
        rate_limit::Draft8Headers,
    },
};

use super::{
    account_ordinary_dispatch::{
        AccountOrdinaryDispatch, AccountOrdinaryRoute, dispatch_account_ordinary,
    },
    feature_me::{FeatureMeEffects, FeatureMeResponse},
    ios_migration::IosMigrationEffects,
    ios_migration_route_wire::{
        IosMigrationReadMethod, IosMigrationRoute, IosMigrationRouteError, IosMigrationWireResponse,
    },
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    public_schedule_json::ScheduleWireError,
    supporter_status_route::SupporterStatusEffects,
    supporter_status_route_wire::{
        SupporterStatusReadMethod, SupporterStatusRouteStatusPort, SupporterStatusWireResponse,
    },
};

/// identify the private account status owner retained by one completed response.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OrdinaryAccountStatusReadKind {
    FeatureMe,
    SupporterStatus,
    IosMigrationStatus,
}

enum OrdinaryAccountStatusResponse {
    FeatureMe {
        method: HttpMethod,
        response: Box<FeatureMeResponse>,
    },
    SupporterStatus {
        method: SupporterStatusReadMethod,
        response: SupporterStatusWireResponse,
    },
    IosMigrationStatus {
        method: IosMigrationReadMethod,
        response: IosMigrationWireResponse,
    },
}

/// a completed private account status read with admitted and route-owned fields.
pub struct OrdinaryAccountStatusReadResponse<'request> {
    pub allow_origin: Option<&'request str>,
    pub cache: CacheHeaders,
    pub kind: OrdinaryAccountStatusReadKind,
    pub rate: Option<Draft8Headers>,
    pub strict_transport_security: Option<&'static str>,
    pub vary_append: Option<&'static str>,
    response: OrdinaryAccountStatusResponse,
}

impl OrdinaryAccountStatusReadResponse<'_> {
    /// apply the selected existing GET or implicit HEAD sender.
    pub fn plan<'body, 'headers>(
        &'body self,
        freshness: Freshness<'headers>,
    ) -> OrdinaryAccountStatusReadResponsePlan<'body, 'headers> {
        match &self.response {
            OrdinaryAccountStatusResponse::FeatureMe { method, response } => {
                let buffered = response.plan_read(*method, freshness);
                OrdinaryAccountStatusReadResponsePlan {
                    content_type: (!buffered.strip_content_type)
                        .then_some(response.metadata.content_type),
                    robots: response.metadata.x_robots_tag,
                    www_authenticate: None,
                    buffered,
                }
            }
            OrdinaryAccountStatusResponse::SupporterStatus { method, response } => {
                let buffered = response.plan_read(*method, freshness);
                OrdinaryAccountStatusReadResponsePlan {
                    content_type: (!buffered.strip_content_type)
                        .then_some(response.metadata.content_type),
                    robots: Some(response.metadata.x_robots_tag),
                    www_authenticate: response.metadata.www_authenticate.as_deref(),
                    buffered,
                }
            }
            OrdinaryAccountStatusResponse::IosMigrationStatus { method, response } => {
                let buffered = response.plan_read(*method, freshness);
                OrdinaryAccountStatusReadResponsePlan {
                    content_type: (!buffered.strip_content_type).then_some(response.content_type),
                    robots: response.x_robots_tag,
                    www_authenticate: None,
                    buffered,
                }
            }
        }
    }

    /// lend the exact existing owner's complete private representation.
    pub fn representation(&self) -> &[u8] {
        match &self.response {
            OrdinaryAccountStatusResponse::FeatureMe { response, .. } => response.body().as_bytes(),
            OrdinaryAccountStatusResponse::SupporterStatus { response, .. } => {
                response.representation()
            }
            OrdinaryAccountStatusResponse::IosMigrationStatus { response, .. } => {
                response.representation()
            }
        }
    }
}

/// final route-owned read fields beside the shared buffered sender result.
pub struct OrdinaryAccountStatusReadResponsePlan<'body, 'headers> {
    pub buffered: BufferedPlan<'body, 'headers>,
    pub content_type: Option<&'static str>,
    pub robots: Option<&'static str>,
    pub www_authenticate: Option<&'body str>,
}

/// return every nonmatching admitted route to its original application owner.
pub enum OrdinaryAccountStatusRead<'request, T> {
    Response(OrdinaryAccountStatusReadResponse<'request>),
    Other(BoundOrdinaryApplicationRequest<'request, T>),
}

/// execute `/api/features/me` with an identity admitted by required auth.
pub async fn execute_ordinary_feature_me_read<'request, T, E>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    user: &AuthorizedUser<'_>,
    status: impl FnOnce() -> crate::contract::WsfStatus,
    effects: &E,
) -> OrdinaryAccountStatusRead<'request, T>
where
    E: FeatureMeEffects,
{
    let Some(AccountOrdinaryRoute::FeatureMe(route)) = select_account_status(&request, environment)
    else {
        return OrdinaryAccountStatusRead::Other(request);
    };
    let method = route.method();
    let response = route.execute(user, status, effects).await;
    OrdinaryAccountStatusRead::Response(finish_account_status_read(
        request,
        OrdinaryAccountStatusReadKind::FeatureMe,
        OrdinaryAccountStatusResponse::FeatureMe {
            method,
            response: Box::new(response),
        },
    ))
}

/// execute `/api/supporter` with the original token-time-aware route owner.
pub async fn execute_ordinary_supporter_status_read<'request, T, E, S>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    user: &AuthorizedUser<'_>,
    effects: &E,
    status: &mut S,
) -> Result<OrdinaryAccountStatusRead<'request, T>, ScheduleWireError>
where
    E: SupporterStatusEffects,
    S: SupporterStatusRouteStatusPort,
{
    let Some(AccountOrdinaryRoute::SupporterStatus(route)) =
        select_account_status(&request, environment)
    else {
        return Ok(OrdinaryAccountStatusRead::Other(request));
    };
    let method = route.method();
    let response = route.execute(user, effects, status).await?;
    Ok(OrdinaryAccountStatusRead::Response(
        finish_account_status_read(
            request,
            OrdinaryAccountStatusReadKind::SupporterStatus,
            OrdinaryAccountStatusResponse::SupporterStatus { method, response },
        ),
    ))
}

/// execute `/api/ios-migration/status` through the existing migration route owner.
pub async fn execute_ordinary_ios_migration_status_read<'request, T, E>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    route: &IosMigrationRoute,
    user: &AuthorizedUser<'_>,
    status: impl FnMut() -> crate::contract::WsfStatus,
    effects: &E,
) -> Result<OrdinaryAccountStatusRead<'request, T>, IosMigrationRouteError>
where
    E: IosMigrationEffects,
{
    let Some(AccountOrdinaryRoute::IosMigrationStatus(selected)) =
        select_account_status(&request, environment)
    else {
        return Ok(OrdinaryAccountStatusRead::Other(request));
    };
    let method = selected.method();
    let response = selected.execute(route, user, status, effects).await?;
    Ok(OrdinaryAccountStatusRead::Response(
        finish_account_status_read(
            request,
            OrdinaryAccountStatusReadKind::IosMigrationStatus,
            OrdinaryAccountStatusResponse::IosMigrationStatus { method, response },
        ),
    ))
}

/// select only canonical account routes without adding authentication policy.
fn select_account_status<T>(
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
fn finish_account_status_read<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    kind: OrdinaryAccountStatusReadKind,
    response: OrdinaryAccountStatusResponse,
) -> OrdinaryAccountStatusReadResponse<'request> {
    let (cache_control, cdn_cache_control, surrogate_control) = match &response {
        OrdinaryAccountStatusResponse::FeatureMe { response, .. } => (
            response.metadata.cache_control,
            response.metadata.cdn_cache_control,
            response.metadata.surrogate_control,
        ),
        OrdinaryAccountStatusResponse::SupporterStatus { response, .. } => (
            response.metadata.cache_control,
            response.metadata.cdn_cache_control,
            response.metadata.surrogate_control,
        ),
        OrdinaryAccountStatusResponse::IosMigrationStatus { response, .. } => (
            response.cache_control,
            response.cdn_cache_control,
            response.surrogate_control,
        ),
    };
    let strict_transport_security = request.ingress().selection().strict_transport_security;
    OrdinaryAccountStatusReadResponse {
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
#[path = "ordinary_account_status_application_tests.rs"]
mod tests;
