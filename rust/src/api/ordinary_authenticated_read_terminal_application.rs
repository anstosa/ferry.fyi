//! Compose private account reads behind one authenticated ordinary terminal owner.
//!
//! Required authentication remains upstream and supplies one opaque `AuthorizedUser` shared by
//! every compatible read family. Each existing terminal retains route selection, effect custody,
//! serialization, and response policy; nonselected parser outcomes remain untouched.

use crate::http::{
    application_auth::AuthorizedUser, buffered_response_writer::BufferedResponseSink,
    freshness::Freshness, ordinary_request_body::OrdinaryParsedDispatch,
};

use super::{
    authenticated_leaderboard_route::{
        AuthenticatedLeaderboardEffects, AuthenticatedLeaderboardStatusPort,
    },
    feature_me::FeatureMeEffects,
    ios_migration::IosMigrationEffects,
    ios_migration_route_wire::{IosMigrationRoute, IosMigrationRouteError},
    ordinary_account_read_terminal_application::{
        execute_ordinary_current_user_read_terminal,
        execute_ordinary_leaderboard_account_read_terminal,
    },
    ordinary_account_status_terminal_application::{
        OrdinaryAccountStatusTerminalPorts, execute_ordinary_account_status_terminal,
    },
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_intake_terminal::OrdinaryTerminalError,
    supporter_status_route::SupporterStatusEffects,
    supporter_status_route_wire::SupporterStatusRouteStatusPort,
    user_read::UserReadEffects,
    user_route_wire::UserRouteStatusPort,
};

/// Borrow every compatible authenticated-read owner through one verified identity.
pub struct OrdinaryAuthenticatedReadTerminalPorts<'ports, 'user, U, US, L, LS, F, P, I, SS, S> {
    pub user: &'ports AuthorizedUser<'user>,
    pub current_user_effects: &'ports U,
    pub current_user_status: &'ports mut US,
    pub leaderboard_effects: &'ports mut L,
    pub leaderboard_status: &'ports mut LS,
    pub feature_effects: &'ports F,
    pub supporter_effects: &'ports P,
    pub supporter_status: &'ports mut SS,
    pub ios_route: &'ports IosMigrationRoute,
    pub ios_effects: &'ports I,
    pub account_status: &'ports mut S,
}

/// Widen only the route-error slot that an existing terminal cannot construct.
fn widen_impossible_route_error<E, R>(
    error: OrdinaryTerminalError<E>,
) -> OrdinaryTerminalError<E, R> {
    match error {
        OrdinaryTerminalError::Wire(error) => OrdinaryTerminalError::Wire(error),
        OrdinaryTerminalError::Output(error) => OrdinaryTerminalError::Output(error),
        OrdinaryTerminalError::Route(never) => match never {},
    }
}

/// Execute at most one exact authenticated account read selected from an admitted dispatch.
pub async fn execute_ordinary_authenticated_read_terminal<
    'request,
    T,
    U,
    US,
    L,
    LS,
    F,
    P,
    I,
    SS,
    S,
    O,
>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    ports: OrdinaryAuthenticatedReadTerminalPorts<'_, '_, U, US, L, LS, F, P, I, SS, S>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<
    Option<OrdinaryParsedDispatch<'request, T>>,
    OrdinaryTerminalError<O::Error, IosMigrationRouteError>,
>
where
    U: UserReadEffects,
    US: UserRouteStatusPort,
    L: AuthenticatedLeaderboardEffects,
    LS: AuthenticatedLeaderboardStatusPort,
    F: FeatureMeEffects,
    P: SupporterStatusEffects,
    I: IosMigrationEffects,
    SS: SupporterStatusRouteStatusPort,
    S: FnMut() -> crate::contract::WsfStatus,
    O: BufferedResponseSink,
{
    let OrdinaryAuthenticatedReadTerminalPorts {
        user,
        current_user_effects,
        current_user_status,
        leaderboard_effects,
        leaderboard_status,
        feature_effects,
        supporter_effects,
        supporter_status,
        ios_route,
        ios_effects,
        account_status,
    } = ports;

    // current-user reads retain the first compatible account-read owner
    let Some(dispatch) = execute_ordinary_current_user_read_terminal(
        dispatch,
        environment,
        user,
        current_user_effects,
        current_user_status,
        freshness,
        output,
    )
    .await
    .map_err(widen_impossible_route_error)?
    else {
        return Ok(None);
    };

    // only an untouched dispatch may reach the authenticated leaderboard read owner
    let Some(dispatch) = execute_ordinary_leaderboard_account_read_terminal(
        dispatch,
        environment,
        user,
        leaderboard_effects,
        leaderboard_status,
        freshness,
        output,
    )
    .await
    .map_err(widen_impossible_route_error)?
    else {
        return Ok(None);
    };

    // the remaining account status families receive the same verified identity
    execute_ordinary_account_status_terminal(
        dispatch,
        environment,
        OrdinaryAccountStatusTerminalPorts {
            user,
            feature_effects,
            supporter_effects,
            supporter_status,
            ios_route,
            ios_effects,
            status: account_status,
        },
        freshness,
        output,
    )
    .await
}

#[cfg(test)]
#[path = "ordinary_authenticated_read_terminal_application_tests.rs"]
mod tests;
