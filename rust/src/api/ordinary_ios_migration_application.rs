//! execute admitted iOS migration mutations through existing typed route owners.
//!
//! required authentication, trusted partitioning, nested limits, request projection and all
//! identity-provider policy remain outside this boundary. This application only selects exact
//! registered routes and binds their existing responses to ordinary admission fields.

use crate::http::{
    application_auth::AuthorizedUser, buffered_response::BufferedPlan, cache::CacheHeaders,
    freshness::Freshness, ordinary_request_body::BoundOrdinaryApplicationRequest,
    rate_limit::Draft8Headers,
};

use super::{
    account_ordinary_dispatch::{
        AccountOrdinaryDispatch, AccountOrdinaryRoute, IosMigrationLinkInput,
        dispatch_account_ordinary,
    },
    ios_migration::IosMigrationEffects,
    ios_migration_route_wire::{
        IosMigrationAdmission, IosMigrationLimitMetadata, IosMigrationRequestJson,
        IosMigrationRoute, IosMigrationRouteError, IosMigrationWireResponse,
    },
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
};

/// identify the existing iOS migration mutation owner retained by one response.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OrdinaryIosMigrationKind {
    VerificationEmail,
    IdentityLink,
}

/// existing route, verified identity and trusted nested-limit observation.
pub struct OrdinaryIosMigrationExecution<'route, 'user, 'subject> {
    pub route: &'route IosMigrationRoute,
    pub user: &'user AuthorizedUser<'subject>,
    pub admission: IosMigrationAdmission,
}

/// one completed iOS migration mutation with admitted and route-owned fields.
pub struct OrdinaryIosMigrationResponse<'request> {
    pub allow_origin: Option<&'request str>,
    pub cache: CacheHeaders,
    pub kind: OrdinaryIosMigrationKind,
    pub nested_rate_limit: Option<IosMigrationLimitMetadata>,
    pub rate: Option<Draft8Headers>,
    pub strict_transport_security: Option<&'static str>,
    pub vary_append: Option<&'static str>,
    response: IosMigrationWireResponse,
}

impl OrdinaryIosMigrationResponse<'_> {
    /// apply the existing POST sender without adding conditional-read behavior.
    pub fn plan<'body, 'headers>(
        &'body self,
        freshness: Freshness<'headers>,
    ) -> OrdinaryIosMigrationPlan<'body, 'headers> {
        let buffered = self.response.plan_post(freshness);
        OrdinaryIosMigrationPlan {
            content_type: (!buffered.strip_content_type).then_some(self.response.content_type),
            robots: self.response.x_robots_tag,
            buffered,
        }
    }

    /// lend the exact existing route owner's private representation.
    pub fn representation(&self) -> &[u8] {
        self.response.representation()
    }
}

/// final route fields beside the shared buffered sender result.
pub struct OrdinaryIosMigrationPlan<'body, 'headers> {
    pub buffered: BufferedPlan<'body, 'headers>,
    pub content_type: Option<&'static str>,
    pub robots: Option<&'static str>,
}

/// return every nonmatching admitted route to its original application owner.
pub enum OrdinaryIosMigration<'request, T> {
    Response(OrdinaryIosMigrationResponse<'request>),
    Other(BoundOrdinaryApplicationRequest<'request, T>),
}

/// execute verification email POST through the existing limiter and migration owner.
pub async fn execute_ordinary_ios_migration_verification<'request, T, E>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    execution: OrdinaryIosMigrationExecution<'_, '_, '_>,
    status: impl FnMut() -> crate::contract::WsfStatus,
    effects: &E,
) -> Result<OrdinaryIosMigration<'request, T>, IosMigrationRouteError>
where
    E: IosMigrationEffects,
{
    let resolution = request.resolution(environment);
    // select only the exact existing verification-email route
    let AccountOrdinaryDispatch::Route(AccountOrdinaryRoute::IosMigrationVerification(selected)) =
        dispatch_account_ordinary(&resolution)
    else {
        return Ok(OrdinaryIosMigration::Other(request));
    };
    let response = selected
        .execute(
            execution.route,
            execution.user,
            execution.admission,
            status,
            effects,
        )
        .await?;
    Ok(OrdinaryIosMigration::Response(finish_ios_migration(
        request,
        OrdinaryIosMigrationKind::VerificationEmail,
        response,
    )))
}

/// execute identity-link POST through the existing decoder projection and migration owner.
pub async fn execute_ordinary_ios_migration_link<'request, T, E, J>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    execution: OrdinaryIosMigrationExecution<'_, '_, '_>,
    input: IosMigrationLinkInput<'_, J>,
    status: impl FnMut() -> crate::contract::WsfStatus,
    effects: &E,
) -> Result<OrdinaryIosMigration<'request, T>, IosMigrationRouteError>
where
    E: IosMigrationEffects,
    J: IosMigrationRequestJson,
{
    let resolution = request.resolution(environment);
    // select only the exact existing identity-link route
    let AccountOrdinaryDispatch::Route(AccountOrdinaryRoute::IosMigrationLink(selected)) =
        dispatch_account_ordinary(&resolution)
    else {
        return Ok(OrdinaryIosMigration::Other(request));
    };
    let response = selected
        .execute(
            execution.route,
            execution.user,
            execution.admission,
            input,
            status,
            effects,
        )
        .await?;
    Ok(OrdinaryIosMigration::Response(finish_ios_migration(
        request,
        OrdinaryIosMigrationKind::IdentityLink,
        response,
    )))
}

/// bind route metadata to the already-admitted outer response fields.
fn finish_ios_migration<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    kind: OrdinaryIosMigrationKind,
    response: IosMigrationWireResponse,
) -> OrdinaryIosMigrationResponse<'request> {
    let strict_transport_security = request.ingress().selection().strict_transport_security;
    OrdinaryIosMigrationResponse {
        allow_origin: request.cors.origin,
        cache: CacheHeaders {
            cache_control: Some(response.cache_control),
            cdn_cache_control: Some(response.cdn_cache_control),
            surrogate_control: Some(response.surrogate_control),
        },
        kind,
        nested_rate_limit: response.rate_limit,
        rate: request.rate_headers,
        strict_transport_security,
        vary_append: request.cors.vary,
        response,
    }
}

#[cfg(test)]
#[path = "ordinary_ios_migration_application_tests.rs"]
mod tests;
