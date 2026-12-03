//! execute admitted owner-admin user mutations through their existing typed route owners.
//!
//! authentication, owner authorization, trusted-target confirmation, data-only deletion,
//! application revocation and bounded provider behavior remain in the existing route handlers.
//! This boundary only selects the two registered user mutation variants and retains ordinary
//! admission fields around their completed responses.

use crate::http::{
    admin_typed_confirmation::{AdminConfirmationComparison, AdminTypedConfirmationBody},
    application_auth::AuthorizedUser,
    application_owner::{OwnerAuthorizer, OwnerIdentityEffects},
    buffered_response::BufferedPlan,
    buffered_response_writer::BufferedResponseSink,
    cache::CacheHeaders,
    freshness::Freshness,
    ordinary_request_body::{BoundOrdinaryApplicationRequest, OrdinaryParsedDispatch},
    rate_limit::Draft8Headers,
};

use super::{
    admin_force_sign_out_route::{
        AdminForceSignOutAuth0Effects, AdminForceSignOutDatabase, AdminForceSignOutStatusPort,
        AdminForceSignOutWireResponse,
    },
    admin_user_data_delete::AdminUserDataDeleteEffects,
    admin_user_data_delete_wire::AdminUserDataDeleteWireResponse,
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_intake_terminal::OrdinaryTerminalError,
    owner_admin_ordinary_dispatch::{
        OwnerAdminUserMutationRoute, select_owner_admin_user_mutation,
    },
    public_schedule_json::ScheduleWireError,
};

/// existing confirmation, mutation, status and provider ports borrowed for one request.
pub struct OrdinaryAdminUserMutationPorts<'ports, C, D, B, A, S> {
    pub authorizer: &'ports OwnerAuthorizer,
    pub user: &'ports AuthorizedUser<'ports>,
    pub now_ms: i64,
    pub configured_lifetime_seconds: Option<&'ports str>,
    pub confirmation_effects: &'ports C,
    pub deletion_effects: &'ports D,
    pub database: &'ports mut B,
    pub auth0: &'ports mut A,
    pub status: &'ports mut S,
}

/// identify which existing typed user mutation owner completed the response.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OrdinaryAdminUserMutationKind {
    DataDelete,
    ForceSignOut,
}

/// one exact completed wire response owned by its existing mutation handler.
enum OrdinaryAdminUserMutationWireResponse {
    DataDelete(AdminUserDataDeleteWireResponse),
    ForceSignOut(AdminForceSignOutWireResponse),
}

/// one completed user mutation retaining admitted and route-owned fields.
pub struct OrdinaryAdminUserMutationResponse<'request> {
    pub allow_origin: Option<&'request str>,
    pub cache: CacheHeaders,
    pub kind: OrdinaryAdminUserMutationKind,
    pub rate: Option<Draft8Headers>,
    pub strict_transport_security: Option<&'static str>,
    pub vary_append: Option<&'static str>,
    response: OrdinaryAdminUserMutationWireResponse,
}

impl OrdinaryAdminUserMutationResponse<'_> {
    /// apply the exact DELETE or POST sender selected by the existing route owner.
    pub fn plan<'body, 'headers>(
        &'body self,
        freshness: Freshness<'headers>,
    ) -> OrdinaryAdminUserMutationPlan<'body, 'headers> {
        let (buffered, content_type, robots) = match &self.response {
            OrdinaryAdminUserMutationWireResponse::DataDelete(response) => {
                let metadata = response.metadata;
                (
                    response.plan_delete(freshness),
                    metadata.content_type,
                    metadata.x_robots_tag,
                )
            }
            OrdinaryAdminUserMutationWireResponse::ForceSignOut(response) => {
                let metadata = response.metadata();
                (
                    response.plan_post(freshness),
                    metadata.content_type,
                    metadata.x_robots_tag,
                )
            }
        };
        OrdinaryAdminUserMutationPlan {
            content_type: (!buffered.strip_content_type).then_some(content_type),
            robots,
            buffered,
        }
    }

    /// lend the exact existing route owner's completed representation.
    pub fn representation(&self) -> &[u8] {
        match &self.response {
            OrdinaryAdminUserMutationWireResponse::DataDelete(response) => {
                response.representation()
            }
            OrdinaryAdminUserMutationWireResponse::ForceSignOut(response) => {
                response.representation()
            }
        }
    }
}

/// final route fields beside the shared buffered sender result.
pub struct OrdinaryAdminUserMutationPlan<'body, 'headers> {
    pub buffered: BufferedPlan<'body, 'headers>,
    pub content_type: Option<&'static str>,
    pub robots: Option<&'static str>,
}

/// return every non-user-mutation owner-admin route to its original application owner.
pub enum OrdinaryAdminUserMutationApplication<'request, T> {
    Response(OrdinaryAdminUserMutationResponse<'request>),
    Other(BoundOrdinaryApplicationRequest<'request, T>),
}

/// One unselected parser dispatch retaining its independently decoded confirmation body.
pub struct OrdinaryAdminUserMutationHandoff<'request, T> {
    pub dispatch: OrdinaryParsedDispatch<'request, T>,
    pub body: AdminTypedConfirmationBody,
}

/// execute one registered user mutation through its exact typed owner.
pub async fn execute_ordinary_admin_user_mutation<'request, T, C, D, B, A, S>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    body: AdminTypedConfirmationBody,
    ports: OrdinaryAdminUserMutationPorts<'_, C, D, B, A, S>,
) -> Result<OrdinaryAdminUserMutationApplication<'request, T>, ScheduleWireError>
where
    C: OwnerIdentityEffects + AdminConfirmationComparison,
    D: AdminUserDataDeleteEffects,
    B: AdminForceSignOutDatabase,
    A: AdminForceSignOutAuth0Effects,
    S: AdminForceSignOutStatusPort,
{
    let resolution = request.resolution(environment);
    let Ok(route) = select_owner_admin_user_mutation(&resolution, body) else {
        return Ok(OrdinaryAdminUserMutationApplication::Other(request));
    };
    let (kind, response) = execute_user_mutation_route(route, ports).await?;
    Ok(OrdinaryAdminUserMutationApplication::Response(
        finish_user_mutation(request, kind, response),
    ))
}

/// Execute and write one selected user mutation without consuming unselected sidecars.
pub async fn execute_ordinary_admin_user_mutation_terminal<'request, T, C, D, B, A, S, O>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    body: AdminTypedConfirmationBody,
    ports: OrdinaryAdminUserMutationPorts<'_, C, D, B, A, S>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<Option<OrdinaryAdminUserMutationHandoff<'request, T>>, OrdinaryTerminalError<O::Error>>
where
    C: OwnerIdentityEffects + AdminConfirmationComparison,
    D: AdminUserDataDeleteEffects,
    B: AdminForceSignOutDatabase,
    A: AdminForceSignOutAuth0Effects,
    S: AdminForceSignOutStatusPort,
    O: BufferedResponseSink,
{
    use OrdinaryTerminalError as Error;

    // non-admitted parser outcomes keep both their request and decoded sidecar owners
    let request = match dispatch {
        OrdinaryParsedDispatch::Admitted(request) => request,
        dispatch => return Ok(Some(OrdinaryAdminUserMutationHandoff { dispatch, body })),
    };
    let resolution = request.resolution(environment);
    let route = match select_owner_admin_user_mutation(&resolution, body) {
        Ok(route) => route,
        Err(body) => {
            return Ok(Some(OrdinaryAdminUserMutationHandoff {
                dispatch: OrdinaryParsedDispatch::Admitted(request),
                body,
            }));
        }
    };
    let (kind, response) = execute_user_mutation_route(route, ports)
        .await
        .map_err(Error::Wire)?;
    finish_user_mutation(request, kind, response)
        .write(freshness, output)
        .map_err(Error::Output)?;
    Ok(None)
}

/// Execute the exact already-selected user mutation through its existing effect owner.
async fn execute_user_mutation_route<C, D, B, A, S>(
    route: OwnerAdminUserMutationRoute,
    ports: OrdinaryAdminUserMutationPorts<'_, C, D, B, A, S>,
) -> Result<
    (
        OrdinaryAdminUserMutationKind,
        OrdinaryAdminUserMutationWireResponse,
    ),
    ScheduleWireError,
>
where
    C: OwnerIdentityEffects + AdminConfirmationComparison,
    D: AdminUserDataDeleteEffects,
    B: AdminForceSignOutDatabase,
    A: AdminForceSignOutAuth0Effects,
    S: AdminForceSignOutStatusPort,
{
    match route {
        OwnerAdminUserMutationRoute::DataDelete(route) => {
            let response = route
                .execute(
                    ports.authorizer,
                    ports.user,
                    || ports.status.wsf_status(),
                    ports.confirmation_effects,
                    ports.deletion_effects,
                )
                .await?;
            Ok((
                OrdinaryAdminUserMutationKind::DataDelete,
                OrdinaryAdminUserMutationWireResponse::DataDelete(response),
            ))
        }
        OwnerAdminUserMutationRoute::ForceSignOut(route) => {
            let response = route
                .execute(
                    ports.authorizer,
                    ports.user,
                    ports.now_ms,
                    ports.configured_lifetime_seconds,
                    ports.confirmation_effects,
                    ports.database,
                    ports.auth0,
                    ports.status,
                )
                .await?;
            Ok((
                OrdinaryAdminUserMutationKind::ForceSignOut,
                OrdinaryAdminUserMutationWireResponse::ForceSignOut(response),
            ))
        }
    }
}

/// bind existing private mutation metadata to the already-admitted outer response fields.
fn finish_user_mutation<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    kind: OrdinaryAdminUserMutationKind,
    response: OrdinaryAdminUserMutationWireResponse,
) -> OrdinaryAdminUserMutationResponse<'request> {
    let (cache_control, cdn_cache_control, surrogate_control) = match &response {
        OrdinaryAdminUserMutationWireResponse::DataDelete(response) => (
            response.metadata.cache_control,
            response.metadata.cdn_cache_control,
            response.metadata.surrogate_control,
        ),
        OrdinaryAdminUserMutationWireResponse::ForceSignOut(response) => {
            let metadata = response.metadata();
            (
                metadata.cache_control,
                metadata.cdn_cache_control,
                metadata.surrogate_control,
            )
        }
    };
    let strict_transport_security = request.ingress().selection().strict_transport_security;
    OrdinaryAdminUserMutationResponse {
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
#[path = "ordinary_admin_user_mutation_application_tests.rs"]
pub(super) mod tests;
