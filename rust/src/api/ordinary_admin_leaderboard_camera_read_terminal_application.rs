//! Terminate admitted owner leaderboard and OpenAI camera status reads.
//!
//! Required authentication remains upstream. Canonical business-admin and owner-admin dispatch
//! select one existing read application before owner authorization or any held read effect starts.

use crate::http::{
    application_auth::AuthorizedUser,
    application_owner::OwnerAuthorizer,
    buffered_response_writer::BufferedResponseSink,
    freshness::Freshness,
    ordinary_request_body::{BoundOrdinaryApplicationRequest, OrdinaryParsedDispatch},
};

use super::{
    admin_business_ordinary_dispatch::{
        AdminBusinessDispatch, AdminBusinessDispatchHandoff, AdminBusinessDispatchInput,
        AdminBusinessMethod, AdminBusinessRouteFamily, dispatch_admin_business_ordinary,
    },
    admin_leaderboard_moderation::AdminLeaderboardModerationEffects,
    admin_openai_camera::AdminOpenaiCameraEffects,
    ordinary_admin_leaderboard_read_application::{
        OrdinaryAdminLeaderboardRead, OrdinaryAdminLeaderboardReadPorts,
        execute_ordinary_admin_leaderboard_read,
    },
    ordinary_admin_openai_camera_application::{
        OrdinaryAdminOpenaiCamera, OrdinaryAdminOpenaiCameraPorts,
        execute_ordinary_admin_openai_camera,
    },
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_intake_terminal::OrdinaryTerminalError,
    owner_admin_ordinary_dispatch::{
        OwnerAdminDispatch, OwnerAdminDispatchInput, OwnerAdminRouteFamily,
        dispatch_owner_admin_ordinary,
    },
};

/// Existing opaque owner authorization and inert read ports for one selected admin read.
pub struct OrdinaryAdminLeaderboardCameraReadTerminalPorts<'ports, 'user, L, C, S> {
    pub authorizer: &'ports OwnerAuthorizer,
    pub user: &'ports AuthorizedUser<'user>,
    pub leaderboard_effects: &'ports L,
    pub camera_effects: &'ports C,
    pub status: &'ports mut S,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SelectedRead {
    Leaderboard,
    OpenaiCameras,
}

/// Execute and write only the canonical owner-admin read selected after admission.
pub async fn execute_ordinary_admin_leaderboard_camera_read_terminal<'request, T, L, C, S, O>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    leaderboard_input: AdminBusinessDispatchInput,
    ports: OrdinaryAdminLeaderboardCameraReadTerminalPorts<'_, '_, L, C, S>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<Option<OrdinaryParsedDispatch<'request, T>>, OrdinaryTerminalError<O::Error>>
where
    L: AdminLeaderboardModerationEffects,
    C: AdminOpenaiCameraEffects,
    S: FnMut() -> crate::contract::WsfStatus,
    O: BufferedResponseSink,
{
    use OrdinaryTerminalError as Error;

    // every non-admitted parser outcome stays with its current middleware owner
    let request = match dispatch {
        OrdinaryParsedDispatch::Admitted(request) => request,
        other => return Ok(Some(other)),
    };
    // select one exact read family without consuming its decoded leaderboard query input
    let Some(selected) = select_read(&request, environment) else {
        return Ok(Some(OrdinaryParsedDispatch::Admitted(request)));
    };

    // invoke exactly one existing read application and its finalized buffered writer
    let remaining = match selected {
        SelectedRead::Leaderboard => {
            match execute_ordinary_admin_leaderboard_read(
                request,
                environment,
                leaderboard_input,
                OrdinaryAdminLeaderboardReadPorts {
                    authorizer: ports.authorizer,
                    user: ports.user,
                    effects: ports.leaderboard_effects,
                    status: ports.status,
                },
            )
            .await
            .map_err(Error::Wire)?
            {
                OrdinaryAdminLeaderboardRead::Response(response) => {
                    response.write(freshness, output).map_err(Error::Output)?;
                    return Ok(None);
                }
                OrdinaryAdminLeaderboardRead::Other(request) => request,
            }
        }
        SelectedRead::OpenaiCameras => {
            match execute_ordinary_admin_openai_camera(
                request,
                environment,
                OrdinaryAdminOpenaiCameraPorts {
                    authorizer: ports.authorizer,
                    user: ports.user,
                    effects: ports.camera_effects,
                    status: ports.status,
                },
            )
            .await
            .map_err(Error::Wire)?
            {
                OrdinaryAdminOpenaiCamera::Response(response) => {
                    response.write(freshness, output).map_err(Error::Output)?;
                    return Ok(None);
                }
                OrdinaryAdminOpenaiCamera::Other(request) => request,
            }
        }
    };
    Ok(Some(OrdinaryParsedDispatch::Admitted(remaining)))
}

/// Resolve a leaderboard read or camera status read without starting owner effects.
fn select_read<T>(
    request: &BoundOrdinaryApplicationRequest<'_, T>,
    environment: OrdinaryRuntimeEnvironment,
) -> Option<SelectedRead> {
    let resolution = request.resolution(environment);
    // the no-body defaults preserve read family selection while retaining caller-decoded queries
    match dispatch_admin_business_ordinary(&resolution, AdminBusinessDispatchInput::without_body())
    {
        AdminBusinessDispatch::Route(route)
            if route.family() == AdminBusinessRouteFamily::LeaderboardModeration
                && matches!(
                    route.method(),
                    AdminBusinessMethod::Get | AdminBusinessMethod::Head
                ) =>
        {
            return Some(SelectedRead::Leaderboard);
        }
        AdminBusinessDispatch::Route(_) => return None,
        AdminBusinessDispatch::Handoff(AdminBusinessDispatchHandoff::NotAdminBusinessOperation) => {
        }
        AdminBusinessDispatch::Handoff(_) => return None,
    }
    match dispatch_owner_admin_ordinary(&resolution, OwnerAdminDispatchInput::None) {
        OwnerAdminDispatch::Route(route)
            if route.family() == OwnerAdminRouteFamily::OpenaiCameras =>
        {
            Some(SelectedRead::OpenaiCameras)
        }
        OwnerAdminDispatch::Route(_) | OwnerAdminDispatch::Handoff(_) => None,
    }
}

#[cfg(test)]
#[path = "ordinary_admin_leaderboard_camera_read_terminal_application_tests.rs"]
mod tests;
