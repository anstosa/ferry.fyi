//! terminate admitted private account reads through their existing typed owners.
//!
//! required authentication remains outside this boundary and supplies only an opaque
//! `AuthorizedUser`. Existing current-user and leaderboard owners retain subject scoping, effect
//! errors, privacy projection, serialization and response policy; ticket optional-auth is absent.

use crate::http::{
    application_auth::AuthorizedUser, buffered_response_writer::BufferedResponseSink,
    freshness::Freshness, ordinary_request_body::OrdinaryParsedDispatch,
};

use super::{
    authenticated_leaderboard_route::{
        AuthenticatedLeaderboardEffects, AuthenticatedLeaderboardStatusPort,
    },
    ordinary_account_read_application::{OrdinaryAccountRead, execute_ordinary_current_user_read},
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_intake_terminal::OrdinaryTerminalError,
    ordinary_leaderboard_account_read_application::{
        OrdinaryLeaderboardAccountRead, execute_ordinary_leaderboard_account_read,
    },
    user_read::UserReadEffects,
    user_route_wire::UserRouteStatusPort,
};

/// execute and write only an exact admitted current-user read.
pub async fn execute_ordinary_current_user_read_terminal<'request, T, E, S, O>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    user: &AuthorizedUser<'_>,
    effects: &E,
    status: &mut S,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<Option<OrdinaryParsedDispatch<'request, T>>, OrdinaryTerminalError<O::Error>>
where
    E: UserReadEffects,
    S: UserRouteStatusPort,
    O: BufferedResponseSink,
{
    use OrdinaryTerminalError as Error;
    let OrdinaryParsedDispatch::Admitted(request) = dispatch else {
        return Ok(Some(dispatch));
    };
    match execute_ordinary_current_user_read(request, environment, user, effects, status)
        .await
        .map_err(Error::Wire)?
    {
        OrdinaryAccountRead::Response(response) => {
            response.write(freshness, output).map_err(Error::Output)?;
            Ok(None)
        }
        OrdinaryAccountRead::Other(request) => Ok(Some(OrdinaryParsedDispatch::Admitted(request))),
    }
}

/// execute and write only an exact admitted leaderboard status or preference read.
pub async fn execute_ordinary_leaderboard_account_read_terminal<'request, T, E, S, O>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    user: &AuthorizedUser<'_>,
    effects: &mut E,
    status: &mut S,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<Option<OrdinaryParsedDispatch<'request, T>>, OrdinaryTerminalError<O::Error>>
where
    E: AuthenticatedLeaderboardEffects,
    S: AuthenticatedLeaderboardStatusPort,
    O: BufferedResponseSink,
{
    use OrdinaryTerminalError as Error;
    let OrdinaryParsedDispatch::Admitted(request) = dispatch else {
        return Ok(Some(dispatch));
    };
    match execute_ordinary_leaderboard_account_read(request, environment, user, effects, status)
        .await
        .map_err(Error::Wire)?
    {
        OrdinaryLeaderboardAccountRead::Response(response) => {
            response.write(freshness, output).map_err(Error::Output)?;
            Ok(None)
        }
        OrdinaryLeaderboardAccountRead::Other(request) => {
            Ok(Some(OrdinaryParsedDispatch::Admitted(request)))
        }
    }
}

#[cfg(test)]
#[path = "ordinary_account_read_terminal_application_tests.rs"]
mod tests;
