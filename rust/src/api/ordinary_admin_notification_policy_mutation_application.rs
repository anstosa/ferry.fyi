//! execute admitted owner notification policy updates through the existing typed owner.
//!
//! required authentication and common JSON decoding remain outside this boundary. The canonical
//! dispatcher retains operation and typed-confirmation identity while the policy route retains
//! owner authorization, confirmation policy, persistence, response bytes and sender behavior.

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
    admin_business_ordinary_dispatch::{
        AdminBusinessDispatchInput, AdminBusinessMethod, select_admin_notification_policy_mutation,
    },
    admin_notification_policy::AdminNotificationPolicyEffects,
    admin_notification_route_wire::AdminNotificationWireResponse,
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_intake_terminal::OrdinaryTerminalError,
    public_schedule_json::ScheduleWireError,
};

const PAUSE_PATH: &str = "/api/admin/notifications/pause";
const RESUME_PATH: &str = "/api/admin/notifications/resume";

/// identify the exact fixed policy state selected by the canonical registration.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OrdinaryAdminNotificationPolicyMutationKind {
    Pause,
    Resume,
}

/// existing owner, policy persistence and final-status ports for one admitted update.
pub struct OrdinaryAdminNotificationPolicyMutationPorts<'ports, 'identity, E, S> {
    pub authorizer: &'ports OwnerAuthorizer,
    pub user: &'ports AuthorizedUser<'identity>,
    pub effects: &'ports E,
    pub status: S,
}

/// a completed private policy update retaining admitted and route-owned response fields.
pub struct OrdinaryAdminNotificationPolicyMutationResponse<'request> {
    pub allow_origin: Option<&'request str>,
    pub cache: CacheHeaders,
    pub kind: OrdinaryAdminNotificationPolicyMutationKind,
    pub method: AdminBusinessMethod,
    pub rate: Option<Draft8Headers>,
    pub strict_transport_security: Option<&'static str>,
    pub vary_append: Option<&'static str>,
    response: AdminNotificationWireResponse,
}

impl OrdinaryAdminNotificationPolicyMutationResponse<'_> {
    /// apply the exact canonical POST through the existing buffered sender.
    pub fn plan<'body, 'headers>(
        &'body self,
        freshness: Freshness<'headers>,
    ) -> OrdinaryAdminNotificationPolicyMutationResponsePlan<'body, 'headers> {
        let buffered = self.response.plan(self.method.as_str(), freshness);
        OrdinaryAdminNotificationPolicyMutationResponsePlan {
            content_type: (!buffered.strip_content_type)
                .then_some(self.response.metadata.content_type),
            robots: self.response.metadata.x_robots_tag,
            buffered,
        }
    }

    /// lend the complete policy response prepared by the existing route owner.
    pub fn representation(&self) -> &[u8] {
        self.response.representation()
    }
}

/// final route-owned fields beside the shared buffered sender result.
pub struct OrdinaryAdminNotificationPolicyMutationResponsePlan<'body, 'headers> {
    pub buffered: BufferedPlan<'body, 'headers>,
    pub content_type: Option<&'static str>,
    pub robots: Option<&'static str>,
}

/// return reads, previews, sends and unrelated admin routes to their owners unchanged.
pub enum OrdinaryAdminNotificationPolicyMutation<'request, T> {
    Response(OrdinaryAdminNotificationPolicyMutationResponse<'request>),
    Other {
        request: BoundOrdinaryApplicationRequest<'request, T>,
        input: AdminBusinessDispatchInput,
    },
}

/// one unselected parser outcome retaining its independently decoded notification input.
pub struct OrdinaryAdminNotificationPolicyMutationHandoff<'request, T> {
    pub dispatch: OrdinaryParsedDispatch<'request, T>,
    pub input: AdminBusinessDispatchInput,
}

/// execute only canonical pause and resume policy updates after ordinary admission.
pub async fn execute_ordinary_admin_notification_policy_mutation<'request, T, E, S>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    input: AdminBusinessDispatchInput,
    ports: OrdinaryAdminNotificationPolicyMutationPorts<'_, '_, E, S>,
) -> Result<OrdinaryAdminNotificationPolicyMutation<'request, T>, ScheduleWireError>
where
    E: AdminNotificationPolicyEffects,
    S: FnOnce() -> WsfStatus,
{
    let resolution = request.resolution(environment);
    // transfer input only after exact policy-mutation selection
    let route = match select_admin_notification_policy_mutation(&resolution, input) {
        Ok(route) => route,
        Err(input) => {
            return Ok(OrdinaryAdminNotificationPolicyMutation::Other { request, input });
        }
    };
    let method = route.method();
    // the consuming selector admits only the two exact policy mutations
    let kind = match (route.operation().path, method) {
        (PAUSE_PATH, AdminBusinessMethod::Post) => {
            OrdinaryAdminNotificationPolicyMutationKind::Pause
        }
        (RESUME_PATH, AdminBusinessMethod::Post) => {
            OrdinaryAdminNotificationPolicyMutationKind::Resume
        }
        _ => unreachable!("notification policy selector returned another registration"),
    };
    let response = route
        .execute(ports.authorizer, ports.user, ports.effects, ports.status)
        .await?;
    Ok(OrdinaryAdminNotificationPolicyMutation::Response(
        finish_notification_policy_mutation(request, method, kind, response),
    ))
}

/// execute the selected existing owner and write its finalized response once.
pub async fn execute_ordinary_admin_notification_policy_mutation_terminal<'request, T, E, S, O>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    input: AdminBusinessDispatchInput,
    ports: OrdinaryAdminNotificationPolicyMutationPorts<'_, '_, E, S>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<
    Option<OrdinaryAdminNotificationPolicyMutationHandoff<'request, T>>,
    OrdinaryTerminalError<O::Error>,
>
where
    E: AdminNotificationPolicyEffects,
    S: FnOnce() -> WsfStatus,
    O: BufferedResponseSink,
{
    // non-admitted parser outcomes retain both request and decoded input custody
    let request = match dispatch {
        OrdinaryParsedDispatch::Admitted(request) => request,
        dispatch => {
            return Ok(Some(OrdinaryAdminNotificationPolicyMutationHandoff {
                dispatch,
                input,
            }));
        }
    };
    match execute_ordinary_admin_notification_policy_mutation(request, environment, input, ports)
        .await
        .map_err(OrdinaryTerminalError::Wire)?
    {
        OrdinaryAdminNotificationPolicyMutation::Response(response) => {
            response
                .write(freshness, output)
                .map_err(OrdinaryTerminalError::Output)?;
            Ok(None)
        }
        OrdinaryAdminNotificationPolicyMutation::Other { request, input } => {
            Ok(Some(OrdinaryAdminNotificationPolicyMutationHandoff {
                dispatch: OrdinaryParsedDispatch::Admitted(request),
                input,
            }))
        }
    }
}

/// bind exact policy metadata to the already-admitted outer response fields.
fn finish_notification_policy_mutation<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    method: AdminBusinessMethod,
    kind: OrdinaryAdminNotificationPolicyMutationKind,
    response: AdminNotificationWireResponse,
) -> OrdinaryAdminNotificationPolicyMutationResponse<'request> {
    let metadata = response.metadata;
    let strict_transport_security = request.ingress().selection().strict_transport_security;
    OrdinaryAdminNotificationPolicyMutationResponse {
        allow_origin: request.cors.origin,
        cache: CacheHeaders {
            cache_control: Some(metadata.cache_control),
            cdn_cache_control: Some(metadata.cdn_cache_control),
            surrogate_control: Some(metadata.surrogate_control),
        },
        kind,
        method,
        rate: request.rate_headers,
        strict_transport_security,
        vary_append: request.cors.vary,
        response,
    }
}

#[cfg(test)]
#[path = "ordinary_admin_notification_policy_mutation_application_tests.rs"]
mod tests;
