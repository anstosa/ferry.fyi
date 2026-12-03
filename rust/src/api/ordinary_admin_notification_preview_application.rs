//! execute admitted owner notification previews through the existing typed preview owner.
//!
//! required authentication and common JSON decoding remain outside this boundary. The canonical
//! dispatcher retains operation, decoded subject and body identity while the policy route retains
//! owner authorization, content validation, count-only effects, privacy and sender behavior.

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
        AdminBusinessDispatchInput, AdminBusinessMethod, select_admin_notification_preview,
    },
    admin_notification_policy::AdminNotificationPolicyEffects,
    admin_notification_route_wire::AdminNotificationWireResponse,
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_intake_terminal::OrdinaryTerminalError,
    public_schedule_json::ScheduleWireError,
};

const BROADCAST_PREVIEW_PATH: &str = "/api/admin/notifications/broadcast/preview";
const TARGETED_PREVIEW_PATH: &str = "/api/admin/notifications/targeted/{subject}/preview";
const TEST_PREVIEW_PATH: &str = "/api/admin/notifications/test/preview";

/// identify the exact count-only preview selected by the canonical registration.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OrdinaryAdminNotificationPreviewKind {
    Broadcast,
    Targeted,
    Test,
}

/// existing owner, count-only preview and final-status ports for one admitted request.
pub struct OrdinaryAdminNotificationPreviewPorts<'ports, 'identity, E, S> {
    pub authorizer: &'ports OwnerAuthorizer,
    pub user: &'ports AuthorizedUser<'identity>,
    pub effects: &'ports E,
    pub status: S,
}

/// a completed private preview retaining admitted and route-owned response fields.
pub struct OrdinaryAdminNotificationPreviewResponse<'request> {
    pub allow_origin: Option<&'request str>,
    pub cache: CacheHeaders,
    pub kind: OrdinaryAdminNotificationPreviewKind,
    pub method: AdminBusinessMethod,
    pub rate: Option<Draft8Headers>,
    pub strict_transport_security: Option<&'static str>,
    pub vary_append: Option<&'static str>,
    response: AdminNotificationWireResponse,
}

impl OrdinaryAdminNotificationPreviewResponse<'_> {
    /// apply the exact canonical POST through the existing buffered sender.
    pub fn plan<'body, 'headers>(
        &'body self,
        freshness: Freshness<'headers>,
    ) -> OrdinaryAdminNotificationPreviewResponsePlan<'body, 'headers> {
        let buffered = self.response.plan(self.method.as_str(), freshness);
        OrdinaryAdminNotificationPreviewResponsePlan {
            content_type: (!buffered.strip_content_type)
                .then_some(self.response.metadata.content_type),
            robots: self.response.metadata.x_robots_tag,
            buffered,
        }
    }

    /// lend the complete preview representation prepared by the existing owner.
    pub fn representation(&self) -> &[u8] {
        self.response.representation()
    }
}

/// final route-owned fields beside the shared buffered sender result.
pub struct OrdinaryAdminNotificationPreviewResponsePlan<'body, 'headers> {
    pub buffered: BufferedPlan<'body, 'headers>,
    pub content_type: Option<&'static str>,
    pub robots: Option<&'static str>,
}

/// return reads, policy updates, sends and unrelated routes to their owners unchanged.
pub enum OrdinaryAdminNotificationPreview<'request, T> {
    Response(OrdinaryAdminNotificationPreviewResponse<'request>),
    Other {
        request: BoundOrdinaryApplicationRequest<'request, T>,
        input: AdminBusinessDispatchInput,
    },
}

/// one unselected parser outcome retaining its independently decoded notification input.
pub struct OrdinaryAdminNotificationPreviewHandoff<'request, T> {
    pub dispatch: OrdinaryParsedDispatch<'request, T>,
    pub input: AdminBusinessDispatchInput,
}

/// execute only canonical broadcast, targeted and test previews after ordinary admission.
pub async fn execute_ordinary_admin_notification_preview<'request, T, E, S>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    input: AdminBusinessDispatchInput,
    ports: OrdinaryAdminNotificationPreviewPorts<'_, '_, E, S>,
) -> Result<OrdinaryAdminNotificationPreview<'request, T>, ScheduleWireError>
where
    E: AdminNotificationPolicyEffects,
    S: FnOnce() -> WsfStatus,
{
    let resolution = request.resolution(environment);
    // transfer input only after exact preview selection and subject decoding
    let route = match select_admin_notification_preview(&resolution, input) {
        Ok(route) => route,
        Err(input) => return Ok(OrdinaryAdminNotificationPreview::Other { request, input }),
    };
    let method = route.method();
    // the consuming selector admits only the three exact preview registrations
    let kind = match (route.operation().path, method) {
        (BROADCAST_PREVIEW_PATH, AdminBusinessMethod::Post) => {
            OrdinaryAdminNotificationPreviewKind::Broadcast
        }
        (TARGETED_PREVIEW_PATH, AdminBusinessMethod::Post) => {
            OrdinaryAdminNotificationPreviewKind::Targeted
        }
        (TEST_PREVIEW_PATH, AdminBusinessMethod::Post) => {
            OrdinaryAdminNotificationPreviewKind::Test
        }
        _ => unreachable!("notification preview selector returned another registration"),
    };
    let response = route
        .execute(ports.authorizer, ports.user, ports.effects, ports.status)
        .await?;
    Ok(OrdinaryAdminNotificationPreview::Response(
        finish_notification_preview(request, method, kind, response),
    ))
}

/// execute the selected existing owner and write its finalized response once.
pub async fn execute_ordinary_admin_notification_preview_terminal<'request, T, E, S, O>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    input: AdminBusinessDispatchInput,
    ports: OrdinaryAdminNotificationPreviewPorts<'_, '_, E, S>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<
    Option<OrdinaryAdminNotificationPreviewHandoff<'request, T>>,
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
            return Ok(Some(OrdinaryAdminNotificationPreviewHandoff {
                dispatch,
                input,
            }));
        }
    };
    match execute_ordinary_admin_notification_preview(request, environment, input, ports)
        .await
        .map_err(OrdinaryTerminalError::Wire)?
    {
        OrdinaryAdminNotificationPreview::Response(response) => {
            response
                .write(freshness, output)
                .map_err(OrdinaryTerminalError::Output)?;
            Ok(None)
        }
        OrdinaryAdminNotificationPreview::Other { request, input } => {
            Ok(Some(OrdinaryAdminNotificationPreviewHandoff {
                dispatch: OrdinaryParsedDispatch::Admitted(request),
                input,
            }))
        }
    }
}

/// bind exact preview metadata to the already-admitted outer response fields.
fn finish_notification_preview<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    method: AdminBusinessMethod,
    kind: OrdinaryAdminNotificationPreviewKind,
    response: AdminNotificationWireResponse,
) -> OrdinaryAdminNotificationPreviewResponse<'request> {
    let metadata = response.metadata;
    let strict_transport_security = request.ingress().selection().strict_transport_security;
    OrdinaryAdminNotificationPreviewResponse {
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
#[path = "ordinary_admin_notification_preview_application_tests.rs"]
mod tests;
