//! Execute admitted current feature and terminal-location owner-admin mutations.
//!
//! The canonical owner-admin dispatcher retains operation identity, decoded terminal parameters,
//! and typed body ownership. Existing route owners retain authorization, confirmation policy,
//! business mutation, response serialization, and PUT sender behavior.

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
    admin_feature_policy::AdminFeaturePolicyEffects,
    admin_feature_route_wire::AdminFeatureWireResponse,
    admin_terminal_locations::AdminTerminalLocationEffects,
    admin_terminal_locations_route_wire::AdminTerminalLocationsWireResponse,
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_intake_terminal::OrdinaryTerminalError,
    owner_admin_ordinary_dispatch::{
        OwnerAdminCurrentMutationRoute, select_owner_admin_current_mutation,
    },
    public_schedule_json::ScheduleWireError,
};

/// Existing owner and mutation ports borrowed for one admitted request.
pub struct OrdinaryAdminMutationPorts<'ports, F, T, S> {
    pub authorizer: &'ports OwnerAuthorizer,
    pub user: &'ports AuthorizedUser<'ports>,
    pub feature_effects: &'ports F,
    pub terminal_effects: &'ports T,
    pub status: &'ports mut S,
}

/// Identify the exact existing mutation owner selected by the canonical dispatcher.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OrdinaryAdminMutationKind {
    FeatureSettings,
    FeatureKillSwitch,
    TerminalLocation,
}

enum OrdinaryAdminMutationWireResponse {
    Feature(AdminFeatureWireResponse),
    TerminalLocation(AdminTerminalLocationsWireResponse),
}

/// A completed owner-admin mutation retaining admitted and route-owned response fields.
pub struct OrdinaryAdminMutationResponse<'request> {
    pub allow_origin: Option<&'request str>,
    pub cache: CacheHeaders,
    pub kind: OrdinaryAdminMutationKind,
    pub rate: Option<Draft8Headers>,
    pub strict_transport_security: Option<&'static str>,
    pub vary_append: Option<&'static str>,
    response: OrdinaryAdminMutationWireResponse,
}

impl OrdinaryAdminMutationResponse<'_> {
    /// Apply the selected existing PUT response sender.
    pub fn plan<'body, 'headers>(
        &'body self,
        freshness: Freshness<'headers>,
    ) -> OrdinaryAdminMutationResponsePlan<'body, 'headers> {
        match &self.response {
            OrdinaryAdminMutationWireResponse::Feature(response) => {
                let buffered = response.plan("PUT", freshness);
                OrdinaryAdminMutationResponsePlan {
                    content_type: (!buffered.strip_content_type)
                        .then_some(response.metadata.content_type),
                    robots: response.metadata.x_robots_tag,
                    buffered,
                }
            }
            OrdinaryAdminMutationWireResponse::TerminalLocation(response) => {
                let buffered = response.plan_put(freshness);
                OrdinaryAdminMutationResponsePlan {
                    content_type: (!buffered.strip_content_type)
                        .then_some(response.metadata.content_type),
                    robots: response.metadata.x_robots_tag,
                    buffered,
                }
            }
        }
    }

    /// Lend the complete representation prepared by the existing mutation owner.
    pub fn representation(&self) -> &[u8] {
        match &self.response {
            OrdinaryAdminMutationWireResponse::Feature(response) => response.representation(),
            OrdinaryAdminMutationWireResponse::TerminalLocation(response) => {
                response.representation()
            }
        }
    }
}

/// Final route fields beside the shared buffered sender result.
pub struct OrdinaryAdminMutationResponsePlan<'body, 'headers> {
    pub buffered: BufferedPlan<'body, 'headers>,
    pub content_type: Option<&'static str>,
    pub robots: Option<&'static str>,
}

/// Return every unrelated route and its non-clone body to their original owners unchanged.
pub enum OrdinaryAdminMutationApplication<'request, T> {
    Response(OrdinaryAdminMutationResponse<'request>),
    Other {
        request: BoundOrdinaryApplicationRequest<'request, T>,
        body: AdminTypedConfirmationBody,
    },
}

/// One unselected parser dispatch retaining its independently decoded confirmation body.
pub struct OrdinaryAdminMutationHandoff<'request, T> {
    pub dispatch: OrdinaryParsedDispatch<'request, T>,
    pub body: AdminTypedConfirmationBody,
}

/// Execute one canonical feature or terminal-location mutation through its existing route owner.
pub async fn execute_ordinary_admin_mutation<'request, T, F, L, S>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    body: AdminTypedConfirmationBody,
    ports: OrdinaryAdminMutationPorts<'_, F, L, S>,
) -> Result<OrdinaryAdminMutationApplication<'request, T>, ScheduleWireError>
where
    F: AdminFeaturePolicyEffects,
    L: AdminTerminalLocationEffects,
    S: FnMut() -> WsfStatus,
{
    let resolution = request.resolution(environment);
    // transfer the body only to one exact current mutation owner
    let route = match select_owner_admin_current_mutation(&resolution, body) {
        Ok(route) => route,
        Err(body) => {
            return Ok(OrdinaryAdminMutationApplication::Other { request, body });
        }
    };
    // execute the selected owner once before binding outer response fields
    let (kind, response) = execute_admin_mutation_route(route, ports).await?;
    Ok(OrdinaryAdminMutationApplication::Response(
        finish_admin_mutation(request, kind, response),
    ))
}

/// Execute and write one exact admitted feature or terminal-location mutation.
pub async fn execute_ordinary_admin_mutation_terminal<'request, T, F, L, S, O>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    body: AdminTypedConfirmationBody,
    ports: OrdinaryAdminMutationPorts<'_, F, L, S>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<Option<OrdinaryAdminMutationHandoff<'request, T>>, OrdinaryTerminalError<O::Error>>
where
    F: AdminFeaturePolicyEffects,
    L: AdminTerminalLocationEffects,
    S: FnMut() -> WsfStatus,
    O: BufferedResponseSink,
{
    use OrdinaryTerminalError as Error;

    // non-admitted parser outcomes keep both their request and decoded sidecar owners
    let request = match dispatch {
        OrdinaryParsedDispatch::Admitted(request) => request,
        dispatch => return Ok(Some(OrdinaryAdminMutationHandoff { dispatch, body })),
    };
    let resolution = request.resolution(environment);
    // return both owners unchanged whenever exact current-mutation selection fails
    let route = match select_owner_admin_current_mutation(&resolution, body) {
        Ok(route) => route,
        Err(body) => {
            return Ok(Some(OrdinaryAdminMutationHandoff {
                dispatch: OrdinaryParsedDispatch::Admitted(request),
                body,
            }));
        }
    };
    let (kind, response) = execute_admin_mutation_route(route, ports)
        .await
        .map_err(Error::Wire)?;
    finish_admin_mutation(request, kind, response)
        .write(freshness, output)
        .map_err(Error::Output)?;
    Ok(None)
}

/// Execute one already-selected current mutation through its existing effect owner.
async fn execute_admin_mutation_route<F, L, S>(
    route: OwnerAdminCurrentMutationRoute,
    ports: OrdinaryAdminMutationPorts<'_, F, L, S>,
) -> Result<(OrdinaryAdminMutationKind, OrdinaryAdminMutationWireResponse), ScheduleWireError>
where
    F: AdminFeaturePolicyEffects,
    L: AdminTerminalLocationEffects,
    S: FnMut() -> WsfStatus,
{
    // invoke only the typed effect owner selected before body transfer
    match route {
        OwnerAdminCurrentMutationRoute::FeatureUpdate(route) => {
            let response = route
                .execute_update(
                    ports.authorizer,
                    ports.user,
                    &mut *ports.status,
                    ports.feature_effects,
                )
                .await?;
            Ok((
                OrdinaryAdminMutationKind::FeatureSettings,
                OrdinaryAdminMutationWireResponse::Feature(response),
            ))
        }
        OwnerAdminCurrentMutationRoute::FeatureKillSwitch(route) => {
            let response = route
                .execute_kill_switch(
                    ports.authorizer,
                    ports.user,
                    &mut *ports.status,
                    ports.feature_effects,
                )
                .await?;
            Ok((
                OrdinaryAdminMutationKind::FeatureKillSwitch,
                OrdinaryAdminMutationWireResponse::Feature(response),
            ))
        }
        OwnerAdminCurrentMutationRoute::TerminalLocationUpdate(route) => {
            let response = route
                .execute(
                    ports.authorizer,
                    ports.user,
                    &mut *ports.status,
                    ports.terminal_effects,
                )
                .await?;
            Ok((
                OrdinaryAdminMutationKind::TerminalLocation,
                OrdinaryAdminMutationWireResponse::TerminalLocation(response),
            ))
        }
    }
}

/// Bind one selected mutation response to its already-admitted outer fields.
fn finish_admin_mutation<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    kind: OrdinaryAdminMutationKind,
    response: OrdinaryAdminMutationWireResponse,
) -> OrdinaryAdminMutationResponse<'request> {
    // retain route metadata without exposing either response representation
    let (cache_control, cdn_cache_control, surrogate_control) = match &response {
        OrdinaryAdminMutationWireResponse::Feature(response) => (
            response.metadata.cache_control,
            response.metadata.cdn_cache_control,
            response.metadata.surrogate_control,
        ),
        OrdinaryAdminMutationWireResponse::TerminalLocation(response) => (
            response.metadata.cache_control,
            response.metadata.cdn_cache_control,
            response.metadata.surrogate_control,
        ),
    };
    let strict_transport_security = request.ingress().selection().strict_transport_security;
    OrdinaryAdminMutationResponse {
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
#[path = "ordinary_admin_mutation_application_tests.rs"]
mod tests;
