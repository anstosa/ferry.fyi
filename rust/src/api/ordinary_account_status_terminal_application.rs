//! Terminate admitted private account status reads through their exact existing owner.
//!
//! Required authentication remains upstream and supplies only its opaque `AuthorizedUser`.
//! Canonical dispatch selects one read owner before any held effect can start.

use crate::http::{
    application_auth::AuthorizedUser, buffered_response_writer::BufferedResponseSink,
    freshness::Freshness, ordinary_request_body::OrdinaryParsedDispatch,
};

use super::{
    account_ordinary_dispatch::{
        AccountOrdinaryDispatch, AccountOrdinaryRouteFamily, dispatch_account_ordinary,
    },
    feature_me::FeatureMeEffects,
    ios_migration::IosMigrationEffects,
    ios_migration_route_wire::{IosMigrationRoute, IosMigrationRouteError},
    ordinary_account_status_application::{
        OrdinaryAccountStatusRead, execute_ordinary_feature_me_read,
        execute_ordinary_ios_migration_status_read, execute_ordinary_supporter_status_read,
    },
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_intake_terminal::OrdinaryTerminalError,
    supporter_status_route::SupporterStatusEffects,
    supporter_status_route_wire::SupporterStatusRouteStatusPort,
};

/// Existing authenticated status owners and held effect ports for one selected read.
pub struct OrdinaryAccountStatusTerminalPorts<'ports, 'user, F, P, I, SS, S> {
    pub user: &'ports AuthorizedUser<'user>,
    pub feature_effects: &'ports F,
    pub supporter_effects: &'ports P,
    pub supporter_status: &'ports mut SS,
    pub ios_route: &'ports IosMigrationRoute,
    pub ios_effects: &'ports I,
    pub status: &'ports mut S,
}

/// Execute and write only the canonical account status read selected after admission.
pub async fn execute_ordinary_account_status_terminal<'request, T, F, P, I, SS, S, O>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    ports: OrdinaryAccountStatusTerminalPorts<'_, '_, F, P, I, SS, S>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<
    Option<OrdinaryParsedDispatch<'request, T>>,
    OrdinaryTerminalError<O::Error, IosMigrationRouteError>,
>
where
    F: FeatureMeEffects,
    P: SupporterStatusEffects,
    I: IosMigrationEffects,
    SS: SupporterStatusRouteStatusPort,
    S: FnMut() -> crate::contract::WsfStatus,
    O: BufferedResponseSink,
{
    use OrdinaryTerminalError as Error;

    // every non-admitted parser outcome remains with its current middleware owner
    let request = match dispatch {
        OrdinaryParsedDispatch::Admitted(request) => request,
        other => return Ok(Some(other)),
    };
    let resolution = request.resolution(environment);
    // canonical account dispatch chooses one exact family before any private effect starts
    let family = match dispatch_account_ordinary(&resolution) {
        AccountOrdinaryDispatch::Route(route) => route.family(),
        AccountOrdinaryDispatch::Handoff(_) => {
            return Ok(Some(OrdinaryParsedDispatch::Admitted(request)));
        }
    };

    // invoke only the selected existing status application and its finalized writer
    let remaining = match family {
        AccountOrdinaryRouteFamily::FeatureMe => {
            match execute_ordinary_feature_me_read(
                request,
                environment,
                ports.user,
                || (ports.status)(),
                ports.feature_effects,
            )
            .await
            {
                OrdinaryAccountStatusRead::Response(response) => {
                    response.write(freshness, output).map_err(Error::Output)?;
                    return Ok(None);
                }
                OrdinaryAccountStatusRead::Other(request) => request,
            }
        }
        AccountOrdinaryRouteFamily::SupporterStatus => {
            match execute_ordinary_supporter_status_read(
                request,
                environment,
                ports.user,
                ports.supporter_effects,
                ports.supporter_status,
            )
            .await
            .map_err(Error::Wire)?
            {
                OrdinaryAccountStatusRead::Response(response) => {
                    response.write(freshness, output).map_err(Error::Output)?;
                    return Ok(None);
                }
                OrdinaryAccountStatusRead::Other(request) => request,
            }
        }
        AccountOrdinaryRouteFamily::IosMigrationStatus => {
            let selected = execute_ordinary_ios_migration_status_read(
                request,
                environment,
                ports.ios_route,
                ports.user,
                || (ports.status)(),
                ports.ios_effects,
            )
            .await
            .map_err(Error::Route)?;
            match selected {
                OrdinaryAccountStatusRead::Response(response) => {
                    response.write(freshness, output).map_err(Error::Output)?;
                    return Ok(None);
                }
                OrdinaryAccountStatusRead::Other(request) => request,
            }
        }
        // every mutation and unrelated account read retains its existing downstream owner
        AccountOrdinaryRouteFamily::UserRead
        | AccountOrdinaryRouteFamily::UserUpdate
        | AccountOrdinaryRouteFamily::UserDelete
        | AccountOrdinaryRouteFamily::TicketRead
        | AccountOrdinaryRouteFamily::TicketDelete
        | AccountOrdinaryRouteFamily::SupporterReconcile
        | AccountOrdinaryRouteFamily::SupporterPreferences
        | AccountOrdinaryRouteFamily::SupporterManagement
        | AccountOrdinaryRouteFamily::IosMigrationVerification
        | AccountOrdinaryRouteFamily::IosMigrationLink => request,
    };
    Ok(Some(OrdinaryParsedDispatch::Admitted(remaining)))
}

#[cfg(test)]
#[path = "ordinary_account_status_terminal_application_tests.rs"]
mod tests;
