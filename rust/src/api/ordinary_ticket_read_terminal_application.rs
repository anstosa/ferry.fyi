//! terminate the optional-auth ticket read through its existing route and response owners.
//!
//! exact account registration is selected before a request-local adapter derives the bearer
//! input or lends authentication, lookup and status owners. Physical adapter provenance remains
//! an integration responsibility; this source boundary preserves every unopened owner otherwise.

use crate::http::{
    application_auth::{AuthEffects, AuthInput},
    buffered_response_writer::BufferedResponseSink,
    freshness::Freshness,
    ordinary_request_body::{BoundOrdinaryApplicationRequest, OrdinaryParsedDispatch},
};

use super::{
    account_ordinary_dispatch::{
        AccountOrdinaryDispatch, AccountOrdinaryRoute, dispatch_account_ordinary,
    },
    ordinary_account_read_application::{OrdinaryAccountRead, execute_ordinary_ticket_read},
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_intake_terminal::OrdinaryTerminalError,
    ticket_lookup_service::{TicketLookupEffects, TicketTaskSpawner},
    ticket_read_route::{TicketReadRoute, TicketReadRouteError, TicketReadRouteStatusPort},
};

/// keep optional authentication and lookup owners closed until the exact ticket read is selected.
pub struct OrdinaryTicketReadTerminalPorts<'ports, 'request, E, Spawner, A, S>
where
    E: TicketLookupEffects,
    Spawner: TicketTaskSpawner,
{
    pub route: &'ports TicketReadRoute<E, Spawner>,
    pub auth_input: AuthInput<'request>,
    pub auth: &'ports mut A,
    pub status: &'ports mut S,
}

/// preserve an unopened request-local factory for every unselected parser or route owner.
#[expect(
    clippy::large_enum_variant,
    reason = "unselected parser custody stays inline without a second allocation"
)]
pub enum OrdinaryTicketReadTerminalOutcome<'request, T, F> {
    Completed,
    Other {
        dispatch: OrdinaryParsedDispatch<'request, T>,
        make_ports: F,
    },
}

/// retain the admitted request when request-local authentication input construction fails.
#[expect(
    clippy::large_enum_variant,
    reason = "intake failure retains the exact admitted request inline"
)]
pub enum OrdinaryTicketReadTerminalError<'request, T, I, O, A> {
    Intake {
        dispatch: OrdinaryParsedDispatch<'request, T>,
        error: I,
    },
    Terminal(OrdinaryTerminalError<O, TicketReadRouteError<A>>),
}

/// keep the selected completion and typed intake, route and output failures distinct.
pub type OrdinaryTicketReadTerminalResult<'request, T, F, I, O, A> = Result<
    OrdinaryTicketReadTerminalOutcome<'request, T, F>,
    OrdinaryTicketReadTerminalError<'request, T, I, O, A>,
>;

impl<T, I: std::fmt::Debug, O: std::fmt::Debug, A: std::fmt::Debug> std::fmt::Debug
    for OrdinaryTicketReadTerminalError<'_, T, I, O, A>
{
    /// display only typed failure evidence and never the retained private request.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Intake { error, .. } => formatter.debug_tuple("Intake").field(error).finish(),
            Self::Terminal(error) => formatter.debug_tuple("Terminal").field(error).finish(),
        }
    }
}

/// inspect the canonical dispatcher without constructing optional-auth or lookup sidecars.
pub fn selects_ordinary_ticket_read<T>(
    dispatch: &OrdinaryParsedDispatch<'_, T>,
    environment: OrdinaryRuntimeEnvironment,
) -> bool {
    // held middleware and parser states keep their unopened request-local factory
    let OrdinaryParsedDispatch::Admitted(request) = dispatch else {
        return false;
    };
    matches!(
        dispatch_account_ordinary(&request.resolution(environment)),
        AccountOrdinaryDispatch::Route(AccountOrdinaryRoute::TicketRead(_))
    )
}

/// build optional-auth inputs only for the exact ticket read, then write its existing response.
pub async fn execute_ordinary_ticket_read_terminal<'ports, 'request, T, E, Spawner, A, S, F, I, O>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    make_ports: F,
    freshness: Freshness<'_>,
    output: &mut O,
) -> OrdinaryTicketReadTerminalResult<'request, T, F, I, O::Error, A::Error>
where
    E: TicketLookupEffects,
    Spawner: TicketTaskSpawner,
    A: AuthEffects + 'ports,
    S: TicketReadRouteStatusPort + 'ports,
    O: BufferedResponseSink,
    F: AsyncFnOnce(
        &BoundOrdinaryApplicationRequest<'request, T>,
    ) -> Result<
        OrdinaryTicketReadTerminalPorts<'ports, 'request, E, Spawner, A, S>,
        I,
    >,
{
    // another route or held parser retains the factory without opening any private owner
    if !selects_ordinary_ticket_read(&dispatch, environment) {
        return Ok(OrdinaryTicketReadTerminalOutcome::Other {
            dispatch,
            make_ports,
        });
    }
    // canonical ticket selection can succeed only for an admitted ordinary request
    let OrdinaryParsedDispatch::Admitted(request) = &dispatch else {
        return Ok(OrdinaryTicketReadTerminalOutcome::Other {
            dispatch,
            make_ports,
        });
    };
    let ports = match make_ports(request).await {
        Ok(ports) => ports,
        Err(error) => {
            return Err(OrdinaryTicketReadTerminalError::Intake { dispatch, error });
        }
    };
    let OrdinaryTicketReadTerminalPorts {
        route,
        auth_input,
        auth,
        status,
    } = ports;
    match execute_ordinary_ticket_read(
        admitted(dispatch),
        environment,
        route,
        auth_input,
        auth,
        status,
    )
    .await
    .map_err(|error| {
        OrdinaryTicketReadTerminalError::Terminal(OrdinaryTerminalError::Route(error))
    })? {
        OrdinaryAccountRead::Response(response) => {
            response.write(freshness, output).map_err(|error| {
                OrdinaryTicketReadTerminalError::Terminal(OrdinaryTerminalError::Output(error))
            })?;
            Ok(OrdinaryTicketReadTerminalOutcome::Completed)
        }
        OrdinaryAccountRead::Other(_) => {
            unreachable!("preselected immutable ticket registration changed during execution")
        }
    }
}

/// consume only the admitted variant already proven by the canonical selector.
fn admitted<'request, T>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
) -> BoundOrdinaryApplicationRequest<'request, T> {
    // exact ticket preselection excludes every held parser state
    let OrdinaryParsedDispatch::Admitted(request) = dispatch else {
        unreachable!("ticket selection must retain an admitted request")
    };
    request
}

#[cfg(test)]
#[path = "ordinary_ticket_read_terminal_application_tests.rs"]
mod tests;
