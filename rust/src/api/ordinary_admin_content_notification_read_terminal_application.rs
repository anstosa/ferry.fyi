//! Terminate admitted owner-admin content and notification dashboard reads.
//!
//! Required authentication remains upstream. Canonical business-admin dispatch selects one
//! bodyless read owner before authorization or any held content/notification effect can start.

use crate::http::{
    application_auth::AuthorizedUser, application_owner::OwnerAuthorizer,
    buffered_response_writer::BufferedResponseSink, freshness::Freshness,
    ordinary_request_body::OrdinaryParsedDispatch,
};

use super::{
    admin_business_ordinary_dispatch::{
        AdminBusinessDispatch, AdminBusinessDispatchBody, AdminBusinessDispatchInput,
        AdminBusinessMethod, AdminBusinessRouteFamily, dispatch_admin_business_ordinary,
    },
    admin_content_policy::AdminContentPolicyEffects,
    admin_notification_policy::AdminNotificationPolicyEffects,
    ordinary_admin_content_application::{
        OrdinaryAdminContentApplication, OrdinaryAdminContentPorts, execute_ordinary_admin_content,
    },
    ordinary_admin_notification_read_application::{
        OrdinaryAdminNotificationReadApplication, OrdinaryAdminNotificationReadPorts,
        execute_ordinary_admin_notification_read,
    },
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_intake_terminal::OrdinaryTerminalError,
};

/// Existing owner authorization and read-only business service ports.
pub struct OrdinaryAdminContentNotificationReadTerminalPorts<'ports, 'user, C, N, S> {
    pub authorizer: &'ports OwnerAuthorizer,
    pub user: &'ports AuthorizedUser<'user>,
    pub content_effects: &'ports C,
    pub notification_effects: &'ports N,
    pub status: &'ports mut S,
}

#[derive(Clone, Copy)]
enum SelectedRead {
    Content,
    Notifications,
}

/// Execute and write only the canonical content or notification dashboard read.
pub async fn execute_ordinary_admin_content_notification_read_terminal<'request, T, C, N, S, O>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    ports: OrdinaryAdminContentNotificationReadTerminalPorts<'_, '_, C, N, S>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<Option<OrdinaryParsedDispatch<'request, T>>, OrdinaryTerminalError<O::Error>>
where
    C: AdminContentPolicyEffects,
    N: AdminNotificationPolicyEffects,
    S: FnMut() -> crate::contract::WsfStatus,
    O: BufferedResponseSink,
{
    use OrdinaryTerminalError as Error;

    // every non-admitted parser outcome stays with its current middleware owner
    let request = match dispatch {
        OrdinaryParsedDispatch::Admitted(request) => request,
        other => return Ok(Some(other)),
    };
    let resolution = request.resolution(environment);
    // bodyless canonical dispatch rejects mutation decoders before any effect can start
    let selected = match dispatch_admin_business_ordinary(
        &resolution,
        AdminBusinessDispatchInput::without_body(),
    ) {
        AdminBusinessDispatch::Route(route)
            if matches!(
                route.method(),
                AdminBusinessMethod::Get | AdminBusinessMethod::Head
            ) =>
        {
            // admit only the two read families owned by this terminal
            match route.family() {
                AdminBusinessRouteFamily::Content => SelectedRead::Content,
                AdminBusinessRouteFamily::Notifications => SelectedRead::Notifications,
                AdminBusinessRouteFamily::LeaderboardModeration => {
                    return Ok(Some(OrdinaryParsedDispatch::Admitted(request)));
                }
            }
        }
        AdminBusinessDispatch::Route(_) | AdminBusinessDispatch::Handoff(_) => {
            return Ok(Some(OrdinaryParsedDispatch::Admitted(request)));
        }
    };

    // invoke exactly one existing read application and its finalized buffered writer
    let remaining = match selected {
        SelectedRead::Content => {
            match execute_ordinary_admin_content(
                request,
                environment,
                AdminBusinessDispatchInput::without_body(),
                OrdinaryAdminContentPorts {
                    authorizer: ports.authorizer,
                    user: ports.user,
                    effects: ports.content_effects,
                    status: || (ports.status)(),
                },
            )
            .await
            .map_err(Error::Wire)?
            {
                OrdinaryAdminContentApplication::Response(response) => {
                    response.write(freshness, output).map_err(Error::Output)?;
                    return Ok(None);
                }
                OrdinaryAdminContentApplication::Other { request, input } => {
                    let AdminBusinessDispatchBody::None = input.body else {
                        unreachable!("content read supplied only its no-body decoder profile")
                    };
                    request
                }
            }
        }
        SelectedRead::Notifications => {
            match execute_ordinary_admin_notification_read(
                request,
                environment,
                OrdinaryAdminNotificationReadPorts {
                    authorizer: ports.authorizer,
                    user: ports.user,
                    effects: ports.notification_effects,
                    status: || (ports.status)(),
                },
            )
            .await
            .map_err(Error::Wire)?
            {
                OrdinaryAdminNotificationReadApplication::Response(response) => {
                    response.write(freshness, output).map_err(Error::Output)?;
                    return Ok(None);
                }
                OrdinaryAdminNotificationReadApplication::Other(request) => request,
            }
        }
    };
    Ok(Some(OrdinaryParsedDispatch::Admitted(remaining)))
}

#[cfg(test)]
#[path = "ordinary_admin_content_notification_read_terminal_application_tests.rs"]
mod tests;
