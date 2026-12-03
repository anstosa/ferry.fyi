//! Select one canonical account mutation and execute its existing terminal owner.
//!
//! The typed bundle contains the exact decoder/authentication/effect sidecars for a single
//! request. Static dispatch keeps the selected completion and route error types intact; a
//! nonselected parser outcome returns the entire bundle without consuming a status or effect.

use std::future::Future;

use js_json_text::Json;

use crate::{
    contract::WsfStatus,
    http::{
        application_auth::AuthEffects,
        buffered_response_writer::BufferedResponseSink,
        freshness::Freshness,
        ordinary_request_body::{BoundOrdinaryApplicationRequest, OrdinaryParsedDispatch},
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
        AccountOrdinaryDispatch, AccountOrdinaryRouteFamily, dispatch_account_ordinary,
    },
    ios_migration::IosMigrationEffects,
    ios_migration_route_wire::{IosMigrationRequestJson, IosMigrationRouteError},
    ordinary_account_delete_application::{
        OrdinaryUserDeleteTerminalPorts, execute_ordinary_user_account_delete_terminal,
    },
    ordinary_account_extended_mutation_terminal_application::{
        OrdinaryIosLinkTerminalPorts, OrdinaryIosVerificationTerminalPorts,
        OrdinarySupporterManagementTerminal, OrdinarySupporterManagementTerminalPorts,
        OrdinarySupporterReconcileTerminalPorts, OrdinaryTicketDeleteTerminalPorts,
        execute_ordinary_ios_migration_link_terminal,
        execute_ordinary_ios_migration_verification_terminal,
        execute_ordinary_supporter_reconcile_terminal, execute_ordinary_ticket_delete_terminal,
        start_ordinary_supporter_management_terminal,
    },
    ordinary_account_mutation_application::{
        OrdinaryUserSettingsUpdateTerminalPorts, execute_ordinary_user_settings_update_terminal,
    },
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_intake_terminal::OrdinaryTerminalError,
    ordinary_supporter_application::{
        OrdinarySupporterManagementPending, OrdinarySupporterPreferencesTerminalPorts,
        execute_ordinary_supporter_preferences_terminal,
    },
    supporter_management::SupporterManagementProviderPort,
    supporter_management_application::SupporterManagementApplicationFailure,
    supporter_management_route_wire::SupporterManagementRouteStatusPort,
    supporter_preferences::SupporterPreferencesEffects,
    supporter_status_route::SupporterStatusEffects,
    supporter_status_route_wire::SupporterStatusRouteStatusPort,
    ticket_lookup_service::{TicketLookupEffects, TicketTaskSpawner},
    ticket_read_route::{TicketReadRouteError, TicketReadRouteStatusPort},
    user_delete::{UserDeleteEffects, UserDeleteInput},
    user_route_wire::UserRouteStatusPort,
    user_update::UserUpdateEffects,
};

/// Retain the exact decoded deletion input beside its existing terminal ports.
pub struct OrdinaryUserDeleteMutationBundle<'ports, 'identity, 'input, E, S> {
    pub input: UserDeleteInput<'input>,
    pub ports: OrdinaryUserDeleteTerminalPorts<'ports, 'identity, E, S>,
}

/// Distinguish a written management completion from its still-held provider request.
#[expect(
    clippy::large_enum_variant,
    reason = "the rare pending provider request retains its exact admitted owner inline without a second allocation"
)]
pub enum OrdinaryAccountManagementCompletion<'request, T, F> {
    Written { failure: Option<F> },
    Pending(OrdinarySupporterManagementPending<'request, T>),
}

/// Retain the original parser and port bundle whenever no terminal was selected.
#[expect(
    clippy::large_enum_variant,
    reason = "a nonselected request retains linear decoder and port custody without heap allocation"
)]
pub enum OrdinaryAccountMutationCompositionOutcome<'request, T, B, C> {
    Completed(C),
    Other {
        dispatch: OrdinaryParsedDispatch<'request, T>,
        bundle: B,
    },
}

/// An unselected request retains its factory without building authentication or input sidecars.
pub enum OrdinaryAccountMutationIntakeOutcome<'request, T, B, C, F> {
    Selected(OrdinaryAccountMutationCompositionOutcome<'request, T, B, C>),
    Other {
        dispatch: OrdinaryParsedDispatch<'request, T>,
        make_bundle: F,
    },
}

// only the existing concrete account port bundles may implement the root terminal contract
mod sealed {
    pub trait Bundle {}
}

/// A proof constructed only by the canonical root selection before a bundle is consumed.
pub struct AccountMutationSelectionProof(());

/// Static selected terminal ownership with route-specific completion and error types.
pub trait OrdinaryAccountMutationTerminalBundle<'request, T, O>: sealed::Bundle + Sized
where
    O: BufferedResponseSink,
{
    const FAMILY: AccountOrdinaryRouteFamily;
    type Completion;
    type Error;

    /// Execute only after the root established this bundle's exact registered family.
    fn run_selected(
        self,
        proof: AccountMutationSelectionProof,
        dispatch: OrdinaryParsedDispatch<'request, T>,
        environment: OrdinaryRuntimeEnvironment,
        freshness: Freshness<'_>,
        output: &mut O,
    ) -> impl Future<
        Output = Result<
            OrdinaryAccountMutationCompositionOutcome<'request, T, Self, Self::Completion>,
            Self::Error,
        >,
    >;
}

/// Classify an admitted account mutation using the existing canonical dispatcher.
pub fn select_account_mutation_family<T>(
    dispatch: &OrdinaryParsedDispatch<'_, T>,
    environment: OrdinaryRuntimeEnvironment,
) -> Option<AccountOrdinaryRouteFamily> {
    // do not reinterpret held parser or middleware states as selected handlers
    let OrdinaryParsedDispatch::Admitted(request) = dispatch else {
        return None;
    };
    let resolution = request.resolution(environment);
    let AccountOrdinaryDispatch::Route(route) = dispatch_account_ordinary(&resolution) else {
        return None;
    };
    match route.family() {
        family @ (AccountOrdinaryRouteFamily::UserUpdate
        | AccountOrdinaryRouteFamily::UserDelete
        | AccountOrdinaryRouteFamily::TicketDelete
        | AccountOrdinaryRouteFamily::SupporterPreferences
        | AccountOrdinaryRouteFamily::SupporterReconcile
        | AccountOrdinaryRouteFamily::SupporterManagement
        | AccountOrdinaryRouteFamily::IosMigrationVerification
        | AccountOrdinaryRouteFamily::IosMigrationLink) => Some(family),
        _ => None,
    }
}

/// Select the exact account family before invoking the request-local adapter factory.
///
/// The trusted runtime adapter receives the actual admitted request; it must derive its
/// decoded and authenticated inputs from that request. The source graph cannot independently
/// certify a future physical adapter's headers or decoder implementation.
pub async fn execute_ordinary_account_mutation_composition_terminal<'request, T, B, O, F>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    make_bundle: F,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<OrdinaryAccountMutationIntakeOutcome<'request, T, B, B::Completion, F>, B::Error>
where
    O: BufferedResponseSink,
    B: OrdinaryAccountMutationTerminalBundle<'request, T, O>,
    F: FnOnce(&BoundOrdinaryApplicationRequest<'request, T>) -> B,
{
    // retain the unopened factory for every nonselected request
    if select_account_mutation_family(&dispatch, environment) != Some(B::FAMILY) {
        return Ok(OrdinaryAccountMutationIntakeOutcome::Other {
            dispatch,
            make_bundle,
        });
    }
    // the exact selector can only succeed for an admitted request
    let OrdinaryParsedDispatch::Admitted(request) = &dispatch else {
        return Ok(OrdinaryAccountMutationIntakeOutcome::Other {
            dispatch,
            make_bundle,
        });
    };
    let bundle = make_bundle(request);
    let selected = bundle
        .run_selected(
            AccountMutationSelectionProof(()),
            dispatch,
            environment,
            freshness,
            output,
        )
        .await?;
    Ok(OrdinaryAccountMutationIntakeOutcome::Selected(selected))
}

impl<E, S> sealed::Bundle for OrdinaryUserSettingsUpdateTerminalPorts<'_, E, S> {}

impl<'request, T, E, S, O> OrdinaryAccountMutationTerminalBundle<'request, T, O>
    for OrdinaryUserSettingsUpdateTerminalPorts<'_, E, S>
where
    E: UserUpdateEffects,
    S: UserRouteStatusPort,
    O: BufferedResponseSink,
{
    const FAMILY: AccountOrdinaryRouteFamily = AccountOrdinaryRouteFamily::UserUpdate;
    type Completion = ();
    type Error = OrdinaryTerminalError<O::Error>;

    /// Reborrow the selected settings ports so nonselection retains the original bundle.
    async fn run_selected(
        self,
        _: AccountMutationSelectionProof,
        dispatch: OrdinaryParsedDispatch<'request, T>,
        environment: OrdinaryRuntimeEnvironment,
        freshness: Freshness<'_>,
        output: &mut O,
    ) -> Result<OrdinaryAccountMutationCompositionOutcome<'request, T, Self, ()>, Self::Error> {
        let result = execute_ordinary_user_settings_update_terminal(
            dispatch,
            environment,
            OrdinaryUserSettingsUpdateTerminalPorts {
                user: self.user,
                input: self.input,
                effects: self.effects,
                status: &mut *self.status,
            },
            freshness,
            output,
        )
        .await?;
        match result {
            None => Ok(OrdinaryAccountMutationCompositionOutcome::Completed(())),
            Some(dispatch) => Ok(OrdinaryAccountMutationCompositionOutcome::Other {
                dispatch,
                bundle: self,
            }),
        }
    }
}

impl<E, S> sealed::Bundle for OrdinaryUserDeleteMutationBundle<'_, '_, '_, E, S> {}

impl<'request, T, E, S, O> OrdinaryAccountMutationTerminalBundle<'request, T, O>
    for OrdinaryUserDeleteMutationBundle<'_, '_, '_, E, S>
where
    E: UserDeleteEffects,
    S: UserRouteStatusPort,
    O: BufferedResponseSink,
{
    const FAMILY: AccountOrdinaryRouteFamily = AccountOrdinaryRouteFamily::UserDelete;
    type Completion = ();
    type Error = OrdinaryTerminalError<O::Error>;

    /// Reborrow the exact deletion ports and preserve the input for any nonselection.
    async fn run_selected(
        self,
        _: AccountMutationSelectionProof,
        dispatch: OrdinaryParsedDispatch<'request, T>,
        environment: OrdinaryRuntimeEnvironment,
        freshness: Freshness<'_>,
        output: &mut O,
    ) -> Result<OrdinaryAccountMutationCompositionOutcome<'request, T, Self, ()>, Self::Error> {
        let result = execute_ordinary_user_account_delete_terminal(
            dispatch,
            environment,
            self.input,
            OrdinaryUserDeleteTerminalPorts {
                user: self.ports.user,
                effects: self.ports.effects,
                status: &mut *self.ports.status,
            },
            freshness,
            output,
        )
        .await?;
        match result {
            None => Ok(OrdinaryAccountMutationCompositionOutcome::Completed(())),
            Some(dispatch) => Ok(OrdinaryAccountMutationCompositionOutcome::Other {
                dispatch,
                bundle: self,
            }),
        }
    }
}

impl<E, Spawner, A, S> sealed::Bundle
    for OrdinaryTicketDeleteTerminalPorts<'_, '_, E, Spawner, A, S>
where
    E: TicketLookupEffects,
    Spawner: TicketTaskSpawner,
{
}

impl<'ports, 'request, T, E, Spawner, A, S, O> OrdinaryAccountMutationTerminalBundle<'request, T, O>
    for OrdinaryTicketDeleteTerminalPorts<'ports, 'request, E, Spawner, A, S>
where
    E: TicketLookupEffects,
    Spawner: TicketTaskSpawner,
    A: AuthEffects,
    S: TicketReadRouteStatusPort,
    O: BufferedResponseSink,
{
    const FAMILY: AccountOrdinaryRouteFamily = AccountOrdinaryRouteFamily::TicketDelete;
    type Completion = ();
    type Error = OrdinaryTerminalError<O::Error, TicketReadRouteError<A::Error>>;

    /// Preserve the existing optional-auth handoff and the ticket-specific typed route failure.
    async fn run_selected(
        self,
        _: AccountMutationSelectionProof,
        dispatch: OrdinaryParsedDispatch<'request, T>,
        environment: OrdinaryRuntimeEnvironment,
        freshness: Freshness<'_>,
        output: &mut O,
    ) -> Result<OrdinaryAccountMutationCompositionOutcome<'request, T, Self, ()>, Self::Error> {
        match execute_ordinary_ticket_delete_terminal(
            dispatch,
            environment,
            self,
            freshness,
            output,
        )
        .await?
        {
            None => Ok(OrdinaryAccountMutationCompositionOutcome::Completed(())),
            Some(handoff) => Ok(OrdinaryAccountMutationCompositionOutcome::Other {
                dispatch: handoff.dispatch,
                bundle: handoff.ports,
            }),
        }
    }
}

impl<E, J: Json, F> sealed::Bundle for OrdinarySupporterPreferencesTerminalPorts<'_, E, J, F> {}

impl<'request, T, E, J, F, O> OrdinaryAccountMutationTerminalBundle<'request, T, O>
    for OrdinarySupporterPreferencesTerminalPorts<'_, E, J, F>
where
    E: SupporterPreferencesEffects,
    J: Json,
    F: FnOnce() -> WsfStatus,
    O: BufferedResponseSink,
{
    const FAMILY: AccountOrdinaryRouteFamily = AccountOrdinaryRouteFamily::SupporterPreferences;
    type Completion = ();
    type Error = OrdinaryTerminalError<O::Error>;

    /// Retain the one-shot status source until the exact preferences owner calls it.
    async fn run_selected(
        self,
        _: AccountMutationSelectionProof,
        dispatch: OrdinaryParsedDispatch<'request, T>,
        environment: OrdinaryRuntimeEnvironment,
        freshness: Freshness<'_>,
        output: &mut O,
    ) -> Result<OrdinaryAccountMutationCompositionOutcome<'request, T, Self, ()>, Self::Error> {
        let OrdinarySupporterPreferencesTerminalPorts {
            user,
            json,
            root,
            status,
            effects,
        } = self;
        let mut status = Some(status);
        let result = execute_ordinary_supporter_preferences_terminal(
            dispatch,
            environment,
            OrdinarySupporterPreferencesTerminalPorts {
                user,
                json,
                root,
                status: || {
                    status
                        .take()
                        .expect("selected preferences samples status once")()
                },
                effects,
            },
            freshness,
            output,
        )
        .await?;
        match result {
            None => Ok(OrdinaryAccountMutationCompositionOutcome::Completed(())),
            Some(dispatch) => {
                // a leaf miss has not sampled the held one-shot status source
                let status = status.expect("unselected preferences retains status");
                Ok(OrdinaryAccountMutationCompositionOutcome::Other {
                    dispatch,
                    bundle: OrdinarySupporterPreferencesTerminalPorts {
                        user,
                        json,
                        root,
                        status,
                        effects,
                    },
                })
            }
        }
    }
}

impl<E, S> sealed::Bundle for OrdinarySupporterReconcileTerminalPorts<'_, '_, E, S> {}

impl<'request, T, E, S, O> OrdinaryAccountMutationTerminalBundle<'request, T, O>
    for OrdinarySupporterReconcileTerminalPorts<'_, '_, E, S>
where
    E: SupporterStatusEffects,
    S: SupporterStatusRouteStatusPort,
    O: BufferedResponseSink,
{
    const FAMILY: AccountOrdinaryRouteFamily = AccountOrdinaryRouteFamily::SupporterReconcile;
    type Completion = ();
    type Error = OrdinaryTerminalError<O::Error>;

    /// Preserve the selected reconciliation owner's status and original handoff.
    async fn run_selected(
        self,
        _: AccountMutationSelectionProof,
        dispatch: OrdinaryParsedDispatch<'request, T>,
        environment: OrdinaryRuntimeEnvironment,
        freshness: Freshness<'_>,
        output: &mut O,
    ) -> Result<OrdinaryAccountMutationCompositionOutcome<'request, T, Self, ()>, Self::Error> {
        match execute_ordinary_supporter_reconcile_terminal(
            dispatch,
            environment,
            self,
            freshness,
            output,
        )
        .await?
        {
            None => Ok(OrdinaryAccountMutationCompositionOutcome::Completed(())),
            Some(handoff) => Ok(OrdinaryAccountMutationCompositionOutcome::Other {
                dispatch: handoff.dispatch,
                bundle: handoff.ports,
            }),
        }
    }
}

impl<Read, D, Secrets, H, P, Status> sealed::Bundle
    for OrdinarySupporterManagementTerminalPorts<'_, '_, Read, D, Secrets, H, P, Status>
{
}

impl<'ports, 'request, 'identity, T, Read, D, Secrets, H, P, Status, O>
    OrdinaryAccountMutationTerminalBundle<'request, T, O>
    for OrdinarySupporterManagementTerminalPorts<'ports, 'identity, Read, D, Secrets, H, P, Status>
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
    const FAMILY: AccountOrdinaryRouteFamily = AccountOrdinaryRouteFamily::SupporterManagement;
    type Completion = OrdinaryAccountManagementCompletion<
        'request,
        T,
        SupporterManagementApplicationFailure<Read, D, H, P>,
    >;
    type Error = OrdinaryTerminalError<O::Error>;

    /// Keep the selected provider request pending until the existing delivery owner settles it.
    async fn run_selected(
        self,
        _: AccountMutationSelectionProof,
        dispatch: OrdinaryParsedDispatch<'request, T>,
        environment: OrdinaryRuntimeEnvironment,
        freshness: Freshness<'_>,
        output: &mut O,
    ) -> Result<
        OrdinaryAccountMutationCompositionOutcome<'request, T, Self, Self::Completion>,
        Self::Error,
    > {
        match start_ordinary_supporter_management_terminal(
            dispatch,
            environment,
            self,
            freshness,
            output,
        )
        .await?
        {
            OrdinarySupporterManagementTerminal::Completed { failure } => {
                Ok(OrdinaryAccountMutationCompositionOutcome::Completed(
                    OrdinaryAccountManagementCompletion::Written { failure },
                ))
            }
            OrdinarySupporterManagementTerminal::Pending(pending) => {
                Ok(OrdinaryAccountMutationCompositionOutcome::Completed(
                    OrdinaryAccountManagementCompletion::Pending(pending),
                ))
            }
            OrdinarySupporterManagementTerminal::Other(handoff) => {
                Ok(OrdinaryAccountMutationCompositionOutcome::Other {
                    dispatch: handoff.dispatch,
                    bundle: handoff.ports,
                })
            }
        }
    }
}

impl<E, F> sealed::Bundle for OrdinaryIosVerificationTerminalPorts<'_, '_, '_, '_, E, F> {}

impl<'request, T, E, F, O> OrdinaryAccountMutationTerminalBundle<'request, T, O>
    for OrdinaryIosVerificationTerminalPorts<'_, '_, '_, '_, E, F>
where
    E: IosMigrationEffects,
    F: FnMut() -> WsfStatus,
    O: BufferedResponseSink,
{
    const FAMILY: AccountOrdinaryRouteFamily = AccountOrdinaryRouteFamily::IosMigrationVerification;
    type Completion = ();
    type Error = OrdinaryTerminalError<O::Error, IosMigrationRouteError>;

    /// Keep the existing nested limiter and verification handoff together.
    async fn run_selected(
        self,
        _: AccountMutationSelectionProof,
        dispatch: OrdinaryParsedDispatch<'request, T>,
        environment: OrdinaryRuntimeEnvironment,
        freshness: Freshness<'_>,
        output: &mut O,
    ) -> Result<OrdinaryAccountMutationCompositionOutcome<'request, T, Self, ()>, Self::Error> {
        match execute_ordinary_ios_migration_verification_terminal(
            dispatch,
            environment,
            self,
            freshness,
            output,
        )
        .await?
        {
            None => Ok(OrdinaryAccountMutationCompositionOutcome::Completed(())),
            Some(handoff) => Ok(OrdinaryAccountMutationCompositionOutcome::Other {
                dispatch: handoff.dispatch,
                bundle: handoff.ports,
            }),
        }
    }
}

impl<E, J: IosMigrationRequestJson, F> sealed::Bundle
    for OrdinaryIosLinkTerminalPorts<'_, '_, '_, '_, '_, E, J, F>
{
}

impl<'request, T, E, J, F, O> OrdinaryAccountMutationTerminalBundle<'request, T, O>
    for OrdinaryIosLinkTerminalPorts<'_, '_, '_, '_, '_, E, J, F>
where
    E: IosMigrationEffects,
    J: IosMigrationRequestJson,
    F: FnMut() -> WsfStatus,
    O: BufferedResponseSink,
{
    const FAMILY: AccountOrdinaryRouteFamily = AccountOrdinaryRouteFamily::IosMigrationLink;
    type Completion = ();
    type Error = OrdinaryTerminalError<O::Error, IosMigrationRouteError>;

    /// Preserve the exact link JSON and trusted nested admission on handoff.
    async fn run_selected(
        self,
        _: AccountMutationSelectionProof,
        dispatch: OrdinaryParsedDispatch<'request, T>,
        environment: OrdinaryRuntimeEnvironment,
        freshness: Freshness<'_>,
        output: &mut O,
    ) -> Result<OrdinaryAccountMutationCompositionOutcome<'request, T, Self, ()>, Self::Error> {
        match execute_ordinary_ios_migration_link_terminal(
            dispatch,
            environment,
            self,
            freshness,
            output,
        )
        .await?
        {
            None => Ok(OrdinaryAccountMutationCompositionOutcome::Completed(())),
            Some(handoff) => Ok(OrdinaryAccountMutationCompositionOutcome::Other {
                dispatch: handoff.dispatch,
                bundle: handoff.ports,
            }),
        }
    }
}
