//! Terminate the remaining admitted account mutations through their existing typed owners.
//!
//! Exact account registration is resolved before any owned authentication, migration input, or
//! provider port moves. Unselected routes retain both parser and sidecar custody. Supporter
//! management retains its pending value until one explicit delivery call consumes it.

use js_json_text::Json;

use crate::{
    http::{
        application_auth::{AuthEffects, AuthInput, AuthorizedUser},
        buffered_response_writer::BufferedResponseSink,
        freshness::Freshness,
        ordinary_request_body::OrdinaryParsedDispatch,
    },
    persistence::{
        supporter_management_admission::{
            SupporterManagementAdmissionDatabase, SupporterManagementIpHasher,
            SupporterManagementIpSecretSource,
        },
        supporter_management_read_sql::SupporterManagementSubscriptionSqlTransport,
    },
};

use super::{
    account_ordinary_dispatch::{
        AccountOrdinaryDispatch, AccountOrdinaryRouteFamily, IosMigrationLinkInput,
        dispatch_account_ordinary,
    },
    ios_migration::IosMigrationEffects,
    ios_migration_route_wire::{IosMigrationRequestJson, IosMigrationRouteError},
    ordinary_account_mutation_application::{
        OrdinaryAccountMutation, execute_ordinary_ticket_delete,
    },
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_intake_terminal::OrdinaryTerminalError,
    ordinary_ios_migration_application::{
        OrdinaryIosMigration, OrdinaryIosMigrationExecution, execute_ordinary_ios_migration_link,
        execute_ordinary_ios_migration_verification,
    },
    ordinary_supporter_application::{
        OrdinarySupporterManagementCompletion, OrdinarySupporterManagementDelivery,
        OrdinarySupporterManagementPending, OrdinarySupporterManagementStart,
        OrdinarySupporterMutation, deliver_ordinary_supporter_management,
        execute_ordinary_supporter_reconcile, start_ordinary_supporter_management,
    },
    supporter_management::{
        SupporterManagementProviderDelivery, SupporterManagementProviderFailure,
        SupporterManagementProviderPort, SupporterManagementProviderReceipt,
    },
    supporter_management_application::{
        SupporterManagementApplication, SupporterManagementApplicationFailure,
        SupporterManagementApplicationPorts,
    },
    supporter_management_route_wire::{
        SupporterManagementRouteError, SupporterManagementRouteStatusPort,
    },
    supporter_status_route::SupporterStatusEffects,
    supporter_status_route_wire::SupporterStatusRouteStatusPort,
    ticket_lookup_service::{TicketLookupEffects, TicketTaskSpawner},
    ticket_read_route::{TicketReadRoute, TicketReadRouteError, TicketReadRouteStatusPort},
};

/// Keep the existing ticket service and optional-auth owners together until exact selection.
pub struct OrdinaryTicketDeleteTerminalPorts<'ports, 'request, E, Spawner, A, S>
where
    E: TicketLookupEffects,
    Spawner: TicketTaskSpawner,
{
    pub route: &'ports TicketReadRoute<E, Spawner>,
    pub auth_input: AuthInput<'request>,
    pub auth: &'ports mut A,
    pub status: &'ports mut S,
}

/// Return the parser and complete optional-auth sidecar to the next account owner.
pub struct OrdinaryTicketDeleteTerminalHandoff<'ports, 'request, T, E, Spawner, A, S>
where
    E: TicketLookupEffects,
    Spawner: TicketTaskSpawner,
{
    pub dispatch: OrdinaryParsedDispatch<'request, T>,
    pub ports: OrdinaryTicketDeleteTerminalPorts<'ports, 'request, E, Spawner, A, S>,
}

/// Execute and write only the exact canonical ticket DELETE registration.
pub async fn execute_ordinary_ticket_delete_terminal<'ports, 'request, T, E, Spawner, A, S, O>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    ports: OrdinaryTicketDeleteTerminalPorts<'ports, 'request, E, Spawner, A, S>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<
    Option<OrdinaryTicketDeleteTerminalHandoff<'ports, 'request, T, E, Spawner, A, S>>,
    OrdinaryTerminalError<O::Error, TicketReadRouteError<A::Error>>,
>
where
    E: TicketLookupEffects,
    Spawner: TicketTaskSpawner,
    A: AuthEffects,
    S: TicketReadRouteStatusPort,
    O: BufferedResponseSink,
{
    use OrdinaryTerminalError as Error;

    // preserve the complete optional-auth sidecar before any owned field moves
    if selected_account_family(&dispatch, environment)
        != Some(AccountOrdinaryRouteFamily::TicketDelete)
    {
        return Ok(Some(OrdinaryTicketDeleteTerminalHandoff {
            dispatch,
            ports,
        }));
    }
    let OrdinaryTicketDeleteTerminalPorts {
        route,
        auth_input,
        auth,
        status,
    } = ports;
    // the immutable request was preselected through the same canonical dispatcher
    match execute_ordinary_ticket_delete(
        admitted(dispatch),
        environment,
        route,
        auth_input,
        auth,
        status,
    )
    .await
    .map_err(Error::Route)?
    {
        OrdinaryAccountMutation::Response(response) => {
            response.write(freshness, output).map_err(Error::Output)?;
            Ok(None)
        }
        OrdinaryAccountMutation::Other(_) => {
            unreachable!("preselected ticket registration changed during immutable execution")
        }
    }
}

/// Keep the verified supporter identity and status owner together through exact selection.
pub struct OrdinarySupporterReconcileTerminalPorts<'ports, 'identity, E, S> {
    pub user: &'ports AuthorizedUser<'identity>,
    pub effects: &'ports E,
    pub status: &'ports mut S,
}

/// Return every reconcile port with the untouched parser owner.
pub struct OrdinarySupporterReconcileTerminalHandoff<'ports, 'request, 'identity, T, E, S> {
    pub dispatch: OrdinaryParsedDispatch<'request, T>,
    pub ports: OrdinarySupporterReconcileTerminalPorts<'ports, 'identity, E, S>,
}

/// Execute and write only the exact canonical supporter reconciliation registration.
pub async fn execute_ordinary_supporter_reconcile_terminal<
    'ports,
    'request,
    'identity,
    T,
    E,
    S,
    O,
>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    ports: OrdinarySupporterReconcileTerminalPorts<'ports, 'identity, E, S>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<
    Option<OrdinarySupporterReconcileTerminalHandoff<'ports, 'request, 'identity, T, E, S>>,
    OrdinaryTerminalError<O::Error>,
>
where
    E: SupporterStatusEffects,
    S: SupporterStatusRouteStatusPort,
    O: BufferedResponseSink,
{
    use OrdinaryTerminalError as Error;

    // preserve every borrowed owner before the exact reconcile registration is known
    if selected_account_family(&dispatch, environment)
        != Some(AccountOrdinaryRouteFamily::SupporterReconcile)
    {
        return Ok(Some(OrdinarySupporterReconcileTerminalHandoff {
            dispatch,
            ports,
        }));
    }
    let OrdinarySupporterReconcileTerminalPorts {
        user,
        effects,
        status,
    } = ports;
    // the selected application remains the sole token-time and fallback policy owner
    match execute_ordinary_supporter_reconcile(
        admitted(dispatch),
        environment,
        user,
        effects,
        status,
    )
    .await
    .map_err(Error::Wire)?
    {
        OrdinarySupporterMutation::Response(response) => {
            response.write(freshness, output).map_err(Error::Output)?;
            Ok(None)
        }
        OrdinarySupporterMutation::Other(_) => {
            unreachable!("preselected reconcile registration changed during immutable execution")
        }
    }
}

/// Keep every management read, admission, provider, and final-status owner together.
pub struct OrdinarySupporterManagementTerminalPorts<
    'ports,
    'identity,
    Read,
    D,
    Secrets,
    H,
    P,
    Status,
> {
    pub application: &'ports mut SupporterManagementApplication,
    pub user: &'ports AuthorizedUser<'identity>,
    pub caller_ip: Option<&'ports str>,
    pub application_ports: SupporterManagementApplicationPorts<'ports, Read, D, Secrets, H, P>,
    pub status: &'ports mut Status,
}

/// Return every management owner when another account registration was selected.
pub struct OrdinarySupporterManagementTerminalHandoff<
    'ports,
    'request,
    'identity,
    T,
    Read,
    D,
    Secrets,
    H,
    P,
    Status,
> {
    pub dispatch: OrdinaryParsedDispatch<'request, T>,
    pub ports:
        OrdinarySupporterManagementTerminalPorts<'ports, 'identity, Read, D, Secrets, H, P, Status>,
}

/// Preserve one written immediate result, one held provider request, or complete handoff custody.
#[must_use = "management terminal outcomes retain failure evidence, pending custody, or all ports"]
pub enum OrdinarySupporterManagementTerminal<
    'ports,
    'request,
    'identity,
    T,
    Read,
    D,
    Secrets,
    H,
    P,
    Status,
> where
    Read: SupporterManagementSubscriptionSqlTransport,
    D: SupporterManagementAdmissionDatabase,
    H: SupporterManagementIpHasher,
    P: SupporterManagementProviderPort,
{
    Completed {
        failure: Option<SupporterManagementApplicationFailure<Read, D, H, P>>,
    },
    Pending(OrdinarySupporterManagementPending<'request, T>),
    Other(
        OrdinarySupporterManagementTerminalHandoff<
            'ports,
            'request,
            'identity,
            T,
            Read,
            D,
            Secrets,
            H,
            P,
            Status,
        >,
    ),
}

/// Start one exact management registration and write only an immediate completion.
pub async fn start_ordinary_supporter_management_terminal<
    'ports,
    'request,
    'identity,
    T,
    Read,
    D,
    Secrets,
    H,
    P,
    Status,
    O,
>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    ports: OrdinarySupporterManagementTerminalPorts<
        'ports,
        'identity,
        Read,
        D,
        Secrets,
        H,
        P,
        Status,
    >,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<
    OrdinarySupporterManagementTerminal<
        'ports,
        'request,
        'identity,
        T,
        Read,
        D,
        Secrets,
        H,
        P,
        Status,
    >,
    OrdinaryTerminalError<O::Error>,
>
where
    Read: SupporterManagementSubscriptionSqlTransport,
    Read::Error: 'static,
    D: SupporterManagementAdmissionDatabase,
    Secrets: SupporterManagementIpSecretSource,
    H: SupporterManagementIpHasher,
    P: SupporterManagementProviderPort,
    Status: SupporterManagementRouteStatusPort,
    O: BufferedResponseSink,
{
    use OrdinaryTerminalError as Error;

    // retain every mutable provider port until the exact management registration is known
    if selected_account_family(&dispatch, environment)
        != Some(AccountOrdinaryRouteFamily::SupporterManagement)
    {
        return Ok(OrdinarySupporterManagementTerminal::Other(
            OrdinarySupporterManagementTerminalHandoff { dispatch, ports },
        ));
    }
    let OrdinarySupporterManagementTerminalPorts {
        application,
        user,
        caller_ip,
        application_ports,
        status,
    } = ports;
    // only the existing application may create provider custody or an immediate response
    match start_ordinary_supporter_management(
        admitted(dispatch),
        environment,
        application,
        user,
        caller_ip,
        application_ports,
        status,
    )
    .await
    .map_err(Error::Wire)?
    {
        OrdinarySupporterManagementStart::Pending(pending) => {
            Ok(OrdinarySupporterManagementTerminal::Pending(pending))
        }
        OrdinarySupporterManagementStart::Complete(completion) => {
            let failure =
                write_ordinary_supporter_management_completion(completion, freshness, output)?;
            Ok(OrdinarySupporterManagementTerminal::Completed { failure })
        }
        OrdinarySupporterManagementStart::Other(_) => {
            unreachable!("preselected management registration changed during immutable execution")
        }
    }
}

/// Write one already-completed management result and return its typed failure evidence.
pub fn write_ordinary_supporter_management_completion<F, O>(
    completion: OrdinarySupporterManagementCompletion<'_, F>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<Option<F>, OrdinaryTerminalError<O::Error>>
where
    O: BufferedResponseSink,
{
    completion
        .response
        .write(freshness, output)
        .map_err(OrdinaryTerminalError::Output)?;
    Ok(completion.failure)
}

/// Keep one provider delivery and its decoding owners together for linear completion.
pub struct OrdinarySupporterManagementDeliveryTerminalPorts<'ports, J, E, Status>
where
    J: Json,
{
    pub application: &'ports mut SupporterManagementApplication,
    pub receipt: &'ports SupporterManagementProviderReceipt,
    pub delivery: SupporterManagementProviderDelivery<E>,
    pub json: &'ports J,
    pub body: Result<Option<J::Node>, E>,
    pub status: &'ports mut Status,
}

/// Preserve one written completion or every deferred input rejected before consumption.
#[must_use = "management delivery outcomes retain failure evidence or deferred input custody"]
#[expect(
    clippy::large_enum_variant,
    reason = "a rejected delivery preserves the exact pending request inline without another allocation"
)]
pub enum OrdinarySupporterManagementDeliveryTerminal<'request, T, E, N> {
    Completed {
        failure: Option<SupporterManagementProviderFailure<E>>,
    },
    Rejected {
        error: crate::api::supporter_management::SupporterManagementDeliveryError,
        pending: OrdinarySupporterManagementPending<'request, T>,
        delivery: SupporterManagementProviderDelivery<E>,
        body: Result<Option<N>, E>,
    },
}

/// Keep delivery custody and the terminal's distinct output and route failure types.
pub type OrdinarySupporterManagementDeliveryTerminalResult<'request, T, E, N, O> = Result<
    OrdinarySupporterManagementDeliveryTerminal<'request, T, E, N>,
    OrdinaryTerminalError<O, SupporterManagementRouteError>,
>;

/// Consume one held management request exactly once, deliver it, and write its completion.
pub fn deliver_ordinary_supporter_management_terminal<'request, T, J, E, Status, O>(
    pending: OrdinarySupporterManagementPending<'request, T>,
    ports: OrdinarySupporterManagementDeliveryTerminalPorts<'_, J, E, Status>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> OrdinarySupporterManagementDeliveryTerminalResult<'request, T, E, J::Node, O::Error>
where
    J: Json,
    Status: SupporterManagementRouteStatusPort,
    O: BufferedResponseSink,
{
    let OrdinarySupporterManagementDeliveryTerminalPorts {
        application,
        receipt,
        delivery,
        json,
        body,
        status,
    } = ports;
    // preserve a mismatch outcome without writing or moving any returned deferred input
    match deliver_ordinary_supporter_management(
        pending,
        application,
        receipt,
        delivery,
        json,
        body,
        status,
    )
    .map_err(OrdinaryTerminalError::Route)?
    {
        OrdinarySupporterManagementDelivery::Complete(completion) => {
            let failure =
                write_ordinary_supporter_management_completion(completion, freshness, output)
                    .map_err(|error| match error {
                        // preserve the shared wire variant even though completion writing cannot create it
                        OrdinaryTerminalError::Wire(error) => OrdinaryTerminalError::Wire(error),
                        OrdinaryTerminalError::Output(error) => {
                            OrdinaryTerminalError::Output(error)
                        }
                        OrdinaryTerminalError::Route(never) => match never {},
                    })?;
            Ok(OrdinarySupporterManagementDeliveryTerminal::Completed { failure })
        }
        OrdinarySupporterManagementDelivery::Rejected {
            error,
            pending,
            delivery,
            body,
        } => Ok(OrdinarySupporterManagementDeliveryTerminal::Rejected {
            error,
            pending,
            delivery,
            body,
        }),
    }
}

/// Keep verification execution, status closure, nested-rate digest, and effects together.
pub struct OrdinaryIosVerificationTerminalPorts<'ports, 'route, 'user, 'identity, E, F> {
    pub execution: OrdinaryIosMigrationExecution<'route, 'user, 'identity>,
    pub status: F,
    pub effects: &'ports E,
    pub nested_partition_digest: [u8; 6],
}

/// Return the complete verification sidecar with its untouched parser owner.
pub struct OrdinaryIosVerificationTerminalHandoff<
    'ports,
    'request,
    'route,
    'user,
    'identity,
    T,
    E,
    F,
> {
    pub dispatch: OrdinaryParsedDispatch<'request, T>,
    pub ports: OrdinaryIosVerificationTerminalPorts<'ports, 'route, 'user, 'identity, E, F>,
}

/// Execute and write only the exact canonical verification-email registration.
pub async fn execute_ordinary_ios_migration_verification_terminal<
    'ports,
    'request,
    'route,
    'user,
    'identity,
    T,
    E,
    F,
    O,
>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    ports: OrdinaryIosVerificationTerminalPorts<'ports, 'route, 'user, 'identity, E, F>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<
    Option<
        OrdinaryIosVerificationTerminalHandoff<'ports, 'request, 'route, 'user, 'identity, T, E, F>,
    >,
    OrdinaryTerminalError<O::Error, IosMigrationRouteError>,
>
where
    E: IosMigrationEffects,
    F: FnMut() -> crate::contract::WsfStatus,
    O: BufferedResponseSink,
{
    use OrdinaryTerminalError as Error;

    // retain the admission and status closure until canonical verification selection succeeds
    if selected_account_family(&dispatch, environment)
        != Some(AccountOrdinaryRouteFamily::IosMigrationVerification)
    {
        return Ok(Some(OrdinaryIosVerificationTerminalHandoff {
            dispatch,
            ports,
        }));
    }
    let OrdinaryIosVerificationTerminalPorts {
        execution,
        status,
        effects,
        nested_partition_digest,
    } = ports;
    // the existing migration owner alone applies its trusted nested admission
    match execute_ordinary_ios_migration_verification(
        admitted(dispatch),
        environment,
        execution,
        status,
        effects,
    )
    .await
    .map_err(Error::Route)?
    {
        OrdinaryIosMigration::Response(response) => {
            response
                .write(freshness, nested_partition_digest, output)
                .map_err(Error::Output)?;
            Ok(None)
        }
        OrdinaryIosMigration::Other(_) => {
            unreachable!("preselected verification registration changed during immutable execution")
        }
    }
}

/// Keep decoded link input beside migration execution until exact registration selection.
pub struct OrdinaryIosLinkTerminalPorts<'ports, 'route, 'user, 'identity, 'json, E, J, F>
where
    J: IosMigrationRequestJson,
{
    pub execution: OrdinaryIosMigrationExecution<'route, 'user, 'identity>,
    pub input: IosMigrationLinkInput<'json, J>,
    pub status: F,
    pub effects: &'ports E,
    pub nested_partition_digest: [u8; 6],
}

/// Return the complete decoded link sidecar with its untouched parser owner.
pub struct OrdinaryIosLinkTerminalHandoff<
    'ports,
    'request,
    'route,
    'user,
    'identity,
    'json,
    T,
    E,
    J,
    F,
> where
    J: IosMigrationRequestJson,
{
    pub dispatch: OrdinaryParsedDispatch<'request, T>,
    pub ports: OrdinaryIosLinkTerminalPorts<'ports, 'route, 'user, 'identity, 'json, E, J, F>,
}

/// Execute and write only the exact canonical iOS identity-link registration.
pub async fn execute_ordinary_ios_migration_link_terminal<
    'ports,
    'request,
    'route,
    'user,
    'identity,
    'json,
    T,
    E,
    J,
    F,
    O,
>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    ports: OrdinaryIosLinkTerminalPorts<'ports, 'route, 'user, 'identity, 'json, E, J, F>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<
    Option<
        OrdinaryIosLinkTerminalHandoff<
            'ports,
            'request,
            'route,
            'user,
            'identity,
            'json,
            T,
            E,
            J,
            F,
        >,
    >,
    OrdinaryTerminalError<O::Error, IosMigrationRouteError>,
>
where
    E: IosMigrationEffects,
    J: IosMigrationRequestJson,
    F: FnMut() -> crate::contract::WsfStatus,
    O: BufferedResponseSink,
{
    use OrdinaryTerminalError as Error;

    // retain decoded JSON, admission, and closure before canonical link selection succeeds
    if selected_account_family(&dispatch, environment)
        != Some(AccountOrdinaryRouteFamily::IosMigrationLink)
    {
        return Ok(Some(OrdinaryIosLinkTerminalHandoff { dispatch, ports }));
    }
    let OrdinaryIosLinkTerminalPorts {
        execution,
        input,
        status,
        effects,
        nested_partition_digest,
    } = ports;
    // the existing migration owner alone projects and validates the decoded link body
    match execute_ordinary_ios_migration_link(
        admitted(dispatch),
        environment,
        execution,
        input,
        status,
        effects,
    )
    .await
    .map_err(Error::Route)?
    {
        OrdinaryIosMigration::Response(response) => {
            response
                .write(freshness, nested_partition_digest, output)
                .map_err(Error::Output)?;
            Ok(None)
        }
        OrdinaryIosMigration::Other(_) => {
            unreachable!("preselected link registration changed during immutable execution")
        }
    }
}

/// Select one exact registered account family without moving parser or sidecar ownership.
fn selected_account_family<T>(
    dispatch: &OrdinaryParsedDispatch<'_, T>,
    environment: OrdinaryRuntimeEnvironment,
) -> Option<AccountOrdinaryRouteFamily> {
    // only an admitted request can transfer custody to an account application
    let OrdinaryParsedDispatch::Admitted(request) = dispatch else {
        return None;
    };
    let resolution = request.resolution(environment);
    // canonical dispatch owns exact registration and route-parameter validation
    match dispatch_account_ordinary(&resolution) {
        AccountOrdinaryDispatch::Route(route) => Some(route.family()),
        AccountOrdinaryDispatch::Handoff(_) => None,
    }
}

/// Recover the admitted request after a successful exact-family preselection.
fn admitted<'request, T>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
) -> crate::http::ordinary_request_body::BoundOrdinaryApplicationRequest<'request, T> {
    // callers prove admission through `selected_account_family` immediately before this move
    match dispatch {
        OrdinaryParsedDispatch::Admitted(request) => request,
        _ => unreachable!("selected account family did not retain an admitted request"),
    }
}

#[cfg(test)]
#[path = "ordinary_account_extended_mutation_terminal_application_tests.rs"]
mod tests;
