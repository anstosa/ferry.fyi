//! Terminate admitted owner-admin feature, terminal-location, and operation-status reads.
//!
//! Required authentication remains upstream. Canonical owner dispatch selects one existing
//! read application before owner authorization or any held service effect can start.

use crate::http::{
    application_auth::AuthorizedUser, application_owner::OwnerAuthorizer,
    buffered_response_writer::BufferedResponseSink, freshness::Freshness,
    ordinary_request_body::OrdinaryParsedDispatch,
};

use super::{
    admin_feature_policy::AdminFeaturePolicyEffects,
    admin_operations_route::AdminOperationsEffects,
    admin_operations_route_wire::AdminOperationsRouteStatusPort,
    admin_terminal_locations::AdminTerminalLocationEffects,
    ordinary_admin_operations_read_application::{
        OrdinaryAdminOperationsRead, execute_ordinary_admin_operations_read,
    },
    ordinary_admin_read_application::{
        OrdinaryAdminReadApplication, OrdinaryAdminReadPorts, execute_ordinary_admin_read,
    },
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_intake_terminal::OrdinaryTerminalError,
    owner_admin_ordinary_dispatch::{
        OwnerAdminDispatch, OwnerAdminDispatchInput, OwnerAdminRouteFamily,
        dispatch_owner_admin_ordinary,
    },
};

/// Existing owner authorization and read-only service ports for one selected admin read.
pub struct OrdinaryAdminReadTerminalPorts<'ports, 'user, F, L, E, S, OS> {
    pub authorizer: &'ports OwnerAuthorizer,
    pub user: &'ports AuthorizedUser<'user>,
    pub feature_effects: &'ports F,
    pub terminal_effects: &'ports L,
    pub operations_effects: &'ports E,
    pub status: &'ports mut S,
    pub operations_status: &'ports mut OS,
}

/// Execute and write only the canonical owner-admin read selected after admission.
pub async fn execute_ordinary_admin_read_terminal<'request, T, F, L, E, S, OS, O>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    ports: OrdinaryAdminReadTerminalPorts<'_, '_, F, L, E, S, OS>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<Option<OrdinaryParsedDispatch<'request, T>>, OrdinaryTerminalError<O::Error>>
where
    F: AdminFeaturePolicyEffects,
    L: AdminTerminalLocationEffects,
    E: AdminOperationsEffects,
    S: FnMut() -> crate::contract::WsfStatus,
    OS: AdminOperationsRouteStatusPort,
    O: BufferedResponseSink,
{
    use OrdinaryTerminalError as Error;

    // every non-admitted parser outcome stays with its current middleware owner
    let request = match dispatch {
        OrdinaryParsedDispatch::Admitted(request) => request,
        other => return Ok(Some(other)),
    };
    let resolution = request.resolution(environment);
    // canonical owner dispatch chooses one read family before authorization or service effects
    let family = match dispatch_owner_admin_ordinary(&resolution, OwnerAdminDispatchInput::None) {
        OwnerAdminDispatch::Route(route) => route.family(),
        OwnerAdminDispatch::Handoff(_) => {
            return Ok(Some(OrdinaryParsedDispatch::Admitted(request)));
        }
    };

    // invoke exactly one existing read application and its finalized buffered writer
    let remaining = match family {
        OwnerAdminRouteFamily::FeatureRead | OwnerAdminRouteFamily::TerminalLocationsRead => {
            match execute_ordinary_admin_read(
                request,
                environment,
                OrdinaryAdminReadPorts {
                    authorizer: ports.authorizer,
                    user: ports.user,
                    feature_effects: ports.feature_effects,
                    terminal_effects: ports.terminal_effects,
                    status: ports.status,
                },
            )
            .await
            .map_err(Error::Wire)?
            {
                OrdinaryAdminReadApplication::Response(response) => {
                    response.write(freshness, output).map_err(Error::Output)?;
                    return Ok(None);
                }
                OrdinaryAdminReadApplication::Other(request) => request,
            }
        }
        OwnerAdminRouteFamily::OperationsRead => {
            match execute_ordinary_admin_operations_read(
                request,
                environment,
                ports.authorizer,
                ports.user,
                ports.operations_effects,
                ports.operations_status,
            )
            .await
            .map_err(Error::Wire)?
            {
                OrdinaryAdminOperationsRead::Response(response) => {
                    response.write(freshness, output).map_err(Error::Output)?;
                    return Ok(None);
                }
                OrdinaryAdminOperationsRead::Other(request) => request,
            }
        }
        // mutations and every other owner-admin read retain their existing downstream owner
        OwnerAdminRouteFamily::UserDirectory
        | OwnerAdminRouteFamily::UserSupport
        | OwnerAdminRouteFamily::UserDataDelete
        | OwnerAdminRouteFamily::UserForceSignOut
        | OwnerAdminRouteFamily::LegacyFeatureRead
        | OwnerAdminRouteFamily::LegacyFeatureUpdate
        | OwnerAdminRouteFamily::FeatureUpdate
        | OwnerAdminRouteFamily::FeatureKillSwitch
        | OwnerAdminRouteFamily::OperationRun
        | OwnerAdminRouteFamily::TicketSettingsRead
        | OwnerAdminRouteFamily::TicketSettingsUpdate
        | OwnerAdminRouteFamily::TerminalLocationUpdate
        | OwnerAdminRouteFamily::OpenaiCameras
        | OwnerAdminRouteFamily::TestSafeConfirmation => request,
    };
    Ok(Some(OrdinaryParsedDispatch::Admitted(remaining)))
}

#[cfg(test)]
#[path = "ordinary_admin_read_terminal_application_tests.rs"]
mod tests;
