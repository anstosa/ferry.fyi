//! execute admitted owner notification sends through the existing typed send owner.
//!
//! required authentication and common JSON decoding remain outside this boundary. The canonical
//! dispatcher retains operation, decoded subject and body identity while the send route retains
//! owner authorization, typed confirmation, final-policy submission, privacy and sender behavior.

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
        AdminBusinessDispatchInput, AdminBusinessMethod, select_admin_notification_send,
    },
    admin_notification_route_wire::AdminNotificationWireResponse,
    admin_notification_send::AdminNotificationSendEffects,
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_intake_terminal::OrdinaryTerminalError,
    public_schedule_json::ScheduleWireError,
};

const BROADCAST_SEND_PATH: &str = "/api/admin/notifications/broadcast/send";
const TARGETED_SEND_PATH: &str = "/api/admin/notifications/targeted/{subject}/send";
const TEST_SEND_PATH: &str = "/api/admin/notifications/test/send";

/// identify the exact final send selected by the canonical registration.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OrdinaryAdminNotificationSendKind {
    Broadcast,
    Targeted,
    Test,
}

/// existing owner, final send and status ports for one admitted request.
pub struct OrdinaryAdminNotificationSendPorts<'ports, 'identity, E, S> {
    pub authorizer: &'ports OwnerAuthorizer,
    pub user: &'ports AuthorizedUser<'identity>,
    pub effects: &'ports E,
    pub status: S,
}

/// a completed private send retaining admitted and route-owned response fields.
pub struct OrdinaryAdminNotificationSendResponse<'request> {
    pub allow_origin: Option<&'request str>,
    pub cache: CacheHeaders,
    pub kind: OrdinaryAdminNotificationSendKind,
    pub method: AdminBusinessMethod,
    pub rate: Option<Draft8Headers>,
    pub strict_transport_security: Option<&'static str>,
    pub vary_append: Option<&'static str>,
    response: AdminNotificationWireResponse,
}

impl OrdinaryAdminNotificationSendResponse<'_> {
    /// apply the exact canonical POST through the existing buffered sender.
    pub fn plan<'body, 'headers>(
        &'body self,
        freshness: Freshness<'headers>,
    ) -> OrdinaryAdminNotificationSendResponsePlan<'body, 'headers> {
        let buffered = self.response.plan(self.method.as_str(), freshness);
        OrdinaryAdminNotificationSendResponsePlan {
            content_type: (!buffered.strip_content_type)
                .then_some(self.response.metadata.content_type),
            robots: self.response.metadata.x_robots_tag,
            buffered,
        }
    }

    /// lend the complete send representation prepared by the existing owner.
    pub fn representation(&self) -> &[u8] {
        self.response.representation()
    }
}

/// final route-owned fields beside the shared buffered sender result.
pub struct OrdinaryAdminNotificationSendResponsePlan<'body, 'headers> {
    pub buffered: BufferedPlan<'body, 'headers>,
    pub content_type: Option<&'static str>,
    pub robots: Option<&'static str>,
}

/// return reads, policy updates, previews and unrelated routes to their owners unchanged.
pub enum OrdinaryAdminNotificationSend<'request, T> {
    Response(OrdinaryAdminNotificationSendResponse<'request>),
    Other {
        request: BoundOrdinaryApplicationRequest<'request, T>,
        input: AdminBusinessDispatchInput,
    },
}

/// one unselected parser outcome retaining its independently decoded notification input.
pub struct OrdinaryAdminNotificationSendHandoff<'request, T> {
    pub dispatch: OrdinaryParsedDispatch<'request, T>,
    pub input: AdminBusinessDispatchInput,
}

/// execute only canonical broadcast, targeted and test sends after ordinary admission.
pub async fn execute_ordinary_admin_notification_send<'request, T, E, S>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    input: AdminBusinessDispatchInput,
    ports: OrdinaryAdminNotificationSendPorts<'_, '_, E, S>,
) -> Result<OrdinaryAdminNotificationSend<'request, T>, ScheduleWireError>
where
    E: AdminNotificationSendEffects,
    S: FnOnce() -> WsfStatus,
{
    let resolution = request.resolution(environment);
    // transfer input only after exact send selection and subject decoding
    let route = match select_admin_notification_send(&resolution, input) {
        Ok(route) => route,
        Err(input) => return Ok(OrdinaryAdminNotificationSend::Other { request, input }),
    };
    let method = route.method();
    // the consuming selector admits only the three exact send registrations
    let kind = match (route.operation().path, method) {
        (BROADCAST_SEND_PATH, AdminBusinessMethod::Post) => {
            OrdinaryAdminNotificationSendKind::Broadcast
        }
        (TARGETED_SEND_PATH, AdminBusinessMethod::Post) => {
            OrdinaryAdminNotificationSendKind::Targeted
        }
        (TEST_SEND_PATH, AdminBusinessMethod::Post) => OrdinaryAdminNotificationSendKind::Test,
        _ => unreachable!("notification send selector returned another registration"),
    };
    let response = route
        .execute(ports.authorizer, ports.user, ports.effects, ports.status)
        .await?;
    Ok(OrdinaryAdminNotificationSend::Response(
        finish_notification_send(request, method, kind, response),
    ))
}

/// execute the selected existing owner and write its finalized response once.
pub async fn execute_ordinary_admin_notification_send_terminal<'request, T, E, S, O>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    input: AdminBusinessDispatchInput,
    ports: OrdinaryAdminNotificationSendPorts<'_, '_, E, S>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<
    Option<OrdinaryAdminNotificationSendHandoff<'request, T>>,
    OrdinaryTerminalError<O::Error>,
>
where
    E: AdminNotificationSendEffects,
    S: FnOnce() -> WsfStatus,
    O: BufferedResponseSink,
{
    // non-admitted parser outcomes retain both request and decoded input custody
    let request = match dispatch {
        OrdinaryParsedDispatch::Admitted(request) => request,
        dispatch => {
            return Ok(Some(OrdinaryAdminNotificationSendHandoff {
                dispatch,
                input,
            }));
        }
    };
    match execute_ordinary_admin_notification_send(request, environment, input, ports)
        .await
        .map_err(OrdinaryTerminalError::Wire)?
    {
        OrdinaryAdminNotificationSend::Response(response) => {
            response
                .write(freshness, output)
                .map_err(OrdinaryTerminalError::Output)?;
            Ok(None)
        }
        OrdinaryAdminNotificationSend::Other { request, input } => {
            Ok(Some(OrdinaryAdminNotificationSendHandoff {
                dispatch: OrdinaryParsedDispatch::Admitted(request),
                input,
            }))
        }
    }
}

/// bind exact send metadata to the already-admitted outer response fields.
fn finish_notification_send<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    method: AdminBusinessMethod,
    kind: OrdinaryAdminNotificationSendKind,
    response: AdminNotificationWireResponse,
) -> OrdinaryAdminNotificationSendResponse<'request> {
    let metadata = response.metadata;
    let strict_transport_security = request.ingress().selection().strict_transport_security;
    OrdinaryAdminNotificationSendResponse {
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
#[path = "ordinary_admin_notification_send_application_tests.rs"]
mod tests;
