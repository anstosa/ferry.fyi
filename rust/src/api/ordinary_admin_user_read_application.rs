//! Execute admitted owner-admin directory and support reads through existing route owners.
//!
//! The canonical dispatcher retains exact query shapes and GET or implicit HEAD selection.
//! Existing route owners retain owner authorization, bounded identity or SQL access, privacy
//! projection, response serialization, and sender behavior; mutation routes are never executed.

use crate::{
    contract::{HttpMethod, WsfStatus},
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
    persistence::admin_user_support_sql::{
        AdminUserSupportSqlTaskOwner, AdminUserSupportSqlTransport,
    },
};

use super::{
    admin_user_read_wire::AdminUserReadWireResponse,
    admin_user_support::{AdminUserSupportIdentityEffects, AdminUserSupportPublicFailure},
    admin_users_list::AdminUsersListEffects,
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_intake_terminal::OrdinaryTerminalError,
    owner_admin_ordinary_dispatch::{
        OwnerAdminDispatch, OwnerAdminDispatchInput, OwnerAdminRoute, dispatch_owner_admin_ordinary,
    },
    public_schedule_json::ScheduleWireError,
};

/// Existing directory, support, SQL-task, and final-status ports for one admitted read.
pub struct OrdinaryAdminUserReadPorts<'ports, D, I, O, S> {
    pub authorizer: &'ports OwnerAuthorizer,
    pub user: &'ports AuthorizedUser<'ports>,
    pub directory_effects: &'ports D,
    pub support_identity_effects: &'ports I,
    pub support_sql_owner: &'ports mut O,
    pub status: &'ports mut S,
}

/// Identify the exact privacy-minimized read owner selected by the dispatcher.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OrdinaryAdminUserReadKind {
    Directory,
    Support,
}

/// A completed private user read retaining admitted and route-owned response fields.
pub struct OrdinaryAdminUserReadResponse<'request> {
    pub allow_origin: Option<&'request str>,
    pub cache: CacheHeaders,
    pub kind: OrdinaryAdminUserReadKind,
    pub rate: Option<Draft8Headers>,
    pub strict_transport_security: Option<&'static str>,
    pub vary_append: Option<&'static str>,
    method: HttpMethod,
    response: AdminUserReadWireResponse,
}

impl OrdinaryAdminUserReadResponse<'_> {
    /// Apply the exact selected GET or implicit HEAD through the existing sender.
    pub fn plan<'body, 'headers>(
        &'body self,
        freshness: Freshness<'headers>,
    ) -> OrdinaryAdminUserReadResponsePlan<'body, 'headers> {
        let buffered = self.response.plan_read(self.method, freshness);
        OrdinaryAdminUserReadResponsePlan {
            content_type: (!buffered.strip_content_type).then_some(self.response.content_type),
            robots: self.response.x_robots_tag,
            buffered,
        }
    }

    /// Lend the complete privacy-minimized representation even when HEAD suppresses transmission.
    pub fn representation(&self) -> &[u8] {
        self.response.representation()
    }
}

/// Final route-owned fields beside the shared buffered sender result.
pub struct OrdinaryAdminUserReadResponsePlan<'body, 'headers> {
    pub buffered: BufferedPlan<'body, 'headers>,
    pub content_type: Option<&'static str>,
    pub robots: Option<&'static str>,
}

/// Return every nonread owner-admin route to its original admitted owner unchanged.
pub enum OrdinaryAdminUserReadApplication<'request, T> {
    Response(OrdinaryAdminUserReadResponse<'request>),
    Other(BoundOrdinaryApplicationRequest<'request, T>),
}

/// Execute one canonical user directory or support read through its existing typed owner.
pub async fn execute_ordinary_admin_user_read<'request, T, D, I, O, S>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    input: OwnerAdminDispatchInput,
    ports: OrdinaryAdminUserReadPorts<'_, D, I, O, S>,
) -> Result<OrdinaryAdminUserReadApplication<'request, T>, ScheduleWireError>
where
    D: AdminUsersListEffects,
    I: AdminUserSupportIdentityEffects,
    O: AdminUserSupportSqlTaskOwner,
    <O::Transport as AdminUserSupportSqlTransport>::Error: AdminUserSupportPublicFailure,
    S: FnMut() -> WsfStatus,
{
    let resolution = request.resolution(environment);
    let OwnerAdminDispatch::Route(route) = dispatch_owner_admin_ordinary(&resolution, input) else {
        return Ok(OrdinaryAdminUserReadApplication::Other(request));
    };
    let response = match route {
        OwnerAdminRoute::UserDirectory(route) => {
            let method = route.method();
            let response = route
                .execute(
                    ports.authorizer,
                    ports.user,
                    &mut *ports.status,
                    ports.directory_effects,
                )
                .await?;
            finish_user_read(
                request,
                OrdinaryAdminUserReadKind::Directory,
                method,
                response,
            )
        }
        OwnerAdminRoute::UserSupport(route) => {
            let method = route.method();
            let response = route
                .execute(
                    ports.authorizer,
                    ports.user,
                    &mut *ports.status,
                    ports.support_identity_effects,
                    ports.support_sql_owner,
                )
                .await?;
            finish_user_read(
                request,
                OrdinaryAdminUserReadKind::Support,
                method,
                response,
            )
        }
        _ => return Ok(OrdinaryAdminUserReadApplication::Other(request)),
    };
    Ok(OrdinaryAdminUserReadApplication::Response(response))
}

/// execute the selected existing directory or support reader and write its finalized output.
pub async fn execute_ordinary_admin_user_read_terminal<'request, T, D, I, Q, S, O>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    input: OwnerAdminDispatchInput,
    ports: OrdinaryAdminUserReadPorts<'_, D, I, Q, S>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<Option<OrdinaryParsedDispatch<'request, T>>, OrdinaryTerminalError<O::Error>>
where
    D: AdminUsersListEffects,
    I: AdminUserSupportIdentityEffects,
    Q: AdminUserSupportSqlTaskOwner,
    <Q::Transport as AdminUserSupportSqlTransport>::Error: AdminUserSupportPublicFailure,
    S: FnMut() -> WsfStatus,
    O: BufferedResponseSink,
{
    // keep every non-admitted parser outcome at its current owner
    let OrdinaryParsedDispatch::Admitted(request) = dispatch else {
        return Ok(Some(dispatch));
    };
    match execute_ordinary_admin_user_read(request, environment, input, ports)
        .await
        .map_err(OrdinaryTerminalError::Wire)?
    {
        OrdinaryAdminUserReadApplication::Response(response) => {
            response
                .write(freshness, output)
                .map_err(OrdinaryTerminalError::Output)?;
            Ok(None)
        }
        OrdinaryAdminUserReadApplication::Other(request) => {
            Ok(Some(OrdinaryParsedDispatch::Admitted(request)))
        }
    }
}

/// Bind exact private metadata to the already-admitted outer response fields.
fn finish_user_read<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    kind: OrdinaryAdminUserReadKind,
    method: HttpMethod,
    response: AdminUserReadWireResponse,
) -> OrdinaryAdminUserReadResponse<'request> {
    let strict_transport_security = request.ingress().selection().strict_transport_security;
    OrdinaryAdminUserReadResponse {
        allow_origin: request.cors.origin,
        cache: CacheHeaders {
            cache_control: Some(response.cache_control),
            cdn_cache_control: Some(response.cdn_cache_control),
            surrogate_control: Some(response.surrogate_control),
        },
        kind,
        rate: request.rate_headers,
        strict_transport_security,
        vary_append: request.cors.vary,
        method,
        response,
    }
}

#[cfg(test)]
#[path = "ordinary_admin_user_read_application_tests.rs"]
mod tests;
