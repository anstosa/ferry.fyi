//! Select one canonical leaderboard mutation before constructing its request-local owners.
//!
//! The physical adapter remains responsible for deriving authentication and decoded sidecars
//! from the admitted request supplied to its factory. This source-only boundary proves the
//! registered family and decoder profile before that factory or any mutation effect can run.

use crate::{
    http::{
        buffered_response_writer::BufferedResponseSink,
        freshness::Freshness,
        ordinary_request_body::{BoundOrdinaryApplicationRequest, OrdinaryParsedDispatch},
    },
    persistence::{
        authenticated_enrollment_account::AuthenticatedEnrollmentAccountDatabase,
        native_enrollment_create::NativeEnrollmentCreateReadiness,
        native_enrollment_create_service::{
            NativeEnrollmentCreateServiceDatabase, NativeEnrollmentCreateServiceIssuer,
        },
        native_enrollment_health_ack_service::NativeEnrollmentHealthAckServiceDatabase,
        native_enrollment_revocation::NativeEnrollmentRevocationDatabase,
        native_enrollment_rotate::NativeEnrollmentRotationReadiness,
        native_enrollment_rotate_service::{
            NativeEnrollmentRotationCredentialIssuer, NativeEnrollmentRotationServiceDatabase,
        },
    },
};

use super::{
    authenticated_enrollment_lifecycle_route::{
        EnrollmentLifecycleIssueConfigurationPort, EnrollmentLifecycleNonceHasher,
    },
    authenticated_enrollment_revoke_route::{
        AuthenticatedEnrollmentAdmission, AuthenticatedEnrollmentRevokeStatusPort,
    },
    authenticated_leaderboard_route::{
        AuthenticatedLeaderboardEffects, AuthenticatedLeaderboardStatusPort,
    },
    leaderboard_ordinary_dispatch::{
        LeaderboardOrdinaryDispatchInput, LeaderboardOrdinaryRouteFamily,
        select_leaderboard_mutation_family, select_leaderboard_registered_mutation_family,
    },
    ordinary_account_delete_application::{
        OrdinaryLeaderboardDeleteTerminalPorts,
        execute_ordinary_leaderboard_account_delete_terminal,
    },
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_intake_terminal::OrdinaryTerminalError,
    ordinary_leaderboard_account_mutation_application::{
        OrdinaryLeaderboardAccountMutationTerminalPorts,
        execute_ordinary_leaderboard_account_mutation_terminal,
    },
    ordinary_leaderboard_enrollment_account_application::{
        OrdinaryLeaderboardEnrollmentDisableTerminalPorts,
        OrdinaryLeaderboardEnrollmentRevokeTerminalPorts,
        execute_ordinary_leaderboard_enrollment_disable_terminal,
        execute_ordinary_leaderboard_enrollment_revoke_terminal,
    },
    ordinary_leaderboard_enrollment_lifecycle_application::{
        OrdinaryLeaderboardEnrollmentAcknowledgementTerminalPorts,
        OrdinaryLeaderboardEnrollmentCreateTerminalPorts,
        OrdinaryLeaderboardEnrollmentHealthTerminalPorts,
        OrdinaryLeaderboardEnrollmentRotateTerminalPorts,
        execute_ordinary_leaderboard_enrollment_create_terminal,
        execute_ordinary_leaderboard_enrollment_health_update_terminal,
        execute_ordinary_leaderboard_enrollment_rotate_terminal,
        execute_ordinary_leaderboard_enrollment_rotation_acknowledgement_terminal,
    },
};

/// Retain every unselected linear value without constructing its request-local terminal bundle.
pub enum OrdinaryLeaderboardMutationCompositionOutcome<'request, T, B, F> {
    Completed,
    Other {
        dispatch: OrdinaryParsedDispatch<'request, T>,
        make_bundle: F,
    },
    DecodedHandoff {
        dispatch: OrdinaryParsedDispatch<'request, T>,
        input: LeaderboardOrdinaryDispatchInput<'request>,
        bundle: B,
    },
}

/// Keep request-local intake failures separate from existing terminal wire/output failures.
#[expect(
    clippy::large_enum_variant,
    reason = "an intake failure retains its exact admitted owner inline without another allocation"
)]
pub enum OrdinaryLeaderboardMutationCompositionError<'request, T, I, O> {
    Intake {
        dispatch: OrdinaryParsedDispatch<'request, T>,
        error: I,
    },
    Terminal(OrdinaryTerminalError<O>),
}

impl<T, I: std::fmt::Debug, O: std::fmt::Debug> std::fmt::Debug
    for OrdinaryLeaderboardMutationCompositionError<'_, T, I, O>
{
    /// Display the typed error without exposing the held request.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Intake { error, .. } => formatter.debug_tuple("Intake").field(error).finish(),
            Self::Terminal(error) => formatter.debug_tuple("Terminal").field(error).finish(),
        }
    }
}

// only the eleven explicit typed adapters below may enter selected execution
mod sealed {
    pub trait Bundle {}
}

/// A selected-family proof only the exact root intake can construct.
pub struct LeaderboardMutationSelectionProof(());

/// Execute one statically typed leaderboard terminal after canonical root selection.
pub trait OrdinaryLeaderboardMutationTerminalBundle<'request, T, O>:
    sealed::Bundle + Sized
where
    O: BufferedResponseSink,
{
    const FAMILY: LeaderboardOrdinaryRouteFamily;

    /// Enter the existing leaf whose exact family and decoder profile were already proven.
    fn run_selected(
        self,
        _proof: LeaderboardMutationSelectionProof,
        dispatch: OrdinaryParsedDispatch<'request, T>,
        environment: OrdinaryRuntimeEnvironment,
        input: LeaderboardOrdinaryDispatchInput<'request>,
        freshness: Freshness<'_>,
        output: &mut O,
    ) -> impl Future<Output = Result<(), OrdinaryTerminalError<O::Error>>>;
}

/// Select the exact family without moving decoded input or invoking a sidecar factory.
pub fn select_ordinary_leaderboard_mutation_family<T>(
    dispatch: &OrdinaryParsedDispatch<'_, T>,
    environment: OrdinaryRuntimeEnvironment,
) -> Option<LeaderboardOrdinaryRouteFamily> {
    // held middleware states never create authentication or effect owners
    let OrdinaryParsedDispatch::Admitted(request) = dispatch else {
        return None;
    };
    select_leaderboard_registered_mutation_family(&request.resolution(environment))
}

/// Build and run one request-local bundle only after exact registration and body selection.
pub async fn execute_ordinary_leaderboard_mutation_composition_terminal<'request, T, B, F, I, O>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    make_bundle: F,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<
    OrdinaryLeaderboardMutationCompositionOutcome<'request, T, B, F>,
    OrdinaryLeaderboardMutationCompositionError<'request, T, I, O::Error>,
>
where
    O: BufferedResponseSink,
    B: OrdinaryLeaderboardMutationTerminalBundle<'request, T, O>,
    F: AsyncFnOnce(
        &BoundOrdinaryApplicationRequest<'request, T>,
    ) -> Result<(LeaderboardOrdinaryDispatchInput<'request>, B), I>,
{
    // retain the unopened async factory for every other registered family
    if select_ordinary_leaderboard_mutation_family(&dispatch, environment) != Some(B::FAMILY) {
        return Ok(OrdinaryLeaderboardMutationCompositionOutcome::Other {
            dispatch,
            make_bundle,
        });
    }
    // exact mutation selection can succeed only for an admitted ordinary request
    let OrdinaryParsedDispatch::Admitted(request) = &dispatch else {
        return Ok(OrdinaryLeaderboardMutationCompositionOutcome::Other {
            dispatch,
            make_bundle,
        });
    };
    // only the exact registered family may authenticate or decode its request-local sidecars
    let (input, bundle) = match make_bundle(request).await {
        Ok(built) => built,
        Err(error) => {
            return Err(OrdinaryLeaderboardMutationCompositionError::Intake { dispatch, error });
        }
    };
    // retain all newly built sidecars if their decoder profile does not match registration
    if select_leaderboard_mutation_family(&request.resolution(environment), &input)
        != Some(B::FAMILY)
    {
        return Ok(
            OrdinaryLeaderboardMutationCompositionOutcome::DecodedHandoff {
                dispatch,
                input,
                bundle,
            },
        );
    }
    bundle
        .run_selected(
            LeaderboardMutationSelectionProof(()),
            dispatch,
            environment,
            input,
            freshness,
            output,
        )
        .await
        .map_err(OrdinaryLeaderboardMutationCompositionError::Terminal)?;
    Ok(OrdinaryLeaderboardMutationCompositionOutcome::Completed)
}

/// Typed preferences-update adapter over the existing shared leaderboard mutation terminal.
pub struct OrdinaryLeaderboardPreferencesTerminal<'ports, E, S>(
    pub OrdinaryLeaderboardAccountMutationTerminalPorts<'ports, E, S>,
);

/// Typed vessel-check-in adapter over the existing shared leaderboard mutation terminal.
pub struct OrdinaryLeaderboardVesselCheckinTerminal<'ports, E, S>(
    pub OrdinaryLeaderboardAccountMutationTerminalPorts<'ports, E, S>,
);

/// Typed terminal-check-in adapter over the existing shared leaderboard mutation terminal.
pub struct OrdinaryLeaderboardTerminalCheckinTerminal<'ports, E, S>(
    pub OrdinaryLeaderboardAccountMutationTerminalPorts<'ports, E, S>,
);

/// Typed terminal-presence adapter over the existing shared leaderboard mutation terminal.
pub struct OrdinaryLeaderboardTerminalPresenceTerminal<'ports, E, S>(
    pub OrdinaryLeaderboardAccountMutationTerminalPorts<'ports, E, S>,
);

macro_rules! impl_account_mutation_terminal {
    ($bundle:ident, $family:ident) => {
        impl<E, S> sealed::Bundle for $bundle<'_, E, S> {}

        impl<'request, T, E, S, O> OrdinaryLeaderboardMutationTerminalBundle<'request, T, O>
            for $bundle<'_, E, S>
        where
            E: AuthenticatedLeaderboardEffects,
            S: AuthenticatedLeaderboardStatusPort,
            O: BufferedResponseSink,
        {
            const FAMILY: LeaderboardOrdinaryRouteFamily = LeaderboardOrdinaryRouteFamily::$family;

            /// Call the shared leaf only after this marker's exact family was selected.
            async fn run_selected(
                self,
                _proof: LeaderboardMutationSelectionProof,
                dispatch: OrdinaryParsedDispatch<'request, T>,
                environment: OrdinaryRuntimeEnvironment,
                input: LeaderboardOrdinaryDispatchInput<'request>,
                freshness: Freshness<'_>,
                output: &mut O,
            ) -> Result<(), OrdinaryTerminalError<O::Error>> {
                let handoff = execute_ordinary_leaderboard_account_mutation_terminal(
                    dispatch,
                    environment,
                    input,
                    self.0,
                    freshness,
                    output,
                )
                .await?;
                // the immutable canonical selector and leaf use the same exact family set
                assert!(
                    handoff.is_none(),
                    "preselected leaderboard account mutation diverged from its leaf"
                );
                Ok(())
            }
        }
    };
}

impl_account_mutation_terminal!(OrdinaryLeaderboardPreferencesTerminal, PreferencesUpdate);
impl_account_mutation_terminal!(OrdinaryLeaderboardVesselCheckinTerminal, VesselCheckin);
impl_account_mutation_terminal!(OrdinaryLeaderboardTerminalCheckinTerminal, TerminalCheckin);
impl_account_mutation_terminal!(
    OrdinaryLeaderboardTerminalPresenceTerminal,
    TerminalPresence
);

impl<E, S> sealed::Bundle for OrdinaryLeaderboardDeleteTerminalPorts<'_, '_, E, S> {}

impl<'request, T, E, S, O> OrdinaryLeaderboardMutationTerminalBundle<'request, T, O>
    for OrdinaryLeaderboardDeleteTerminalPorts<'_, '_, E, S>
where
    E: AuthenticatedLeaderboardEffects,
    S: AuthenticatedLeaderboardStatusPort,
    O: BufferedResponseSink,
{
    const FAMILY: LeaderboardOrdinaryRouteFamily = LeaderboardOrdinaryRouteFamily::AccountDelete;

    /// Enter the existing account deletion owner after exact body-insensitive selection.
    async fn run_selected(
        self,
        _proof: LeaderboardMutationSelectionProof,
        dispatch: OrdinaryParsedDispatch<'request, T>,
        environment: OrdinaryRuntimeEnvironment,
        input: LeaderboardOrdinaryDispatchInput<'request>,
        freshness: Freshness<'_>,
        output: &mut O,
    ) -> Result<(), OrdinaryTerminalError<O::Error>> {
        let handoff = execute_ordinary_leaderboard_account_delete_terminal(
            dispatch,
            environment,
            input,
            self,
            freshness,
            output,
        )
        .await?;
        assert!(
            handoff.is_none(),
            "preselected leaderboard deletion diverged from its leaf"
        );
        Ok(())
    }
}

impl<D, S> sealed::Bundle for OrdinaryLeaderboardEnrollmentDisableTerminalPorts<'_, '_, D, S> {}

impl<'request, T, D, S, O> OrdinaryLeaderboardMutationTerminalBundle<'request, T, O>
    for OrdinaryLeaderboardEnrollmentDisableTerminalPorts<'_, '_, D, S>
where
    D: AuthenticatedEnrollmentAccountDatabase,
    S: AuthenticatedEnrollmentRevokeStatusPort,
    O: BufferedResponseSink,
{
    const FAMILY: LeaderboardOrdinaryRouteFamily =
        LeaderboardOrdinaryRouteFamily::EnrollmentDisable;

    /// Enter the existing disable owner with the exact retained nonclone input.
    async fn run_selected(
        self,
        _proof: LeaderboardMutationSelectionProof,
        dispatch: OrdinaryParsedDispatch<'request, T>,
        environment: OrdinaryRuntimeEnvironment,
        input: LeaderboardOrdinaryDispatchInput<'request>,
        freshness: Freshness<'_>,
        output: &mut O,
    ) -> Result<(), OrdinaryTerminalError<O::Error>> {
        let handoff = execute_ordinary_leaderboard_enrollment_disable_terminal(
            dispatch,
            environment,
            input,
            self,
            freshness,
            output,
        )?;
        assert!(
            handoff.is_none(),
            "preselected enrollment disable diverged from its leaf"
        );
        Ok(())
    }
}

impl<A, D, S> sealed::Bundle for OrdinaryLeaderboardEnrollmentRevokeTerminalPorts<'_, '_, A, D, S> {}

impl<'request, T, A, D, S, O> OrdinaryLeaderboardMutationTerminalBundle<'request, T, O>
    for OrdinaryLeaderboardEnrollmentRevokeTerminalPorts<'_, '_, A, D, S>
where
    A: AuthenticatedEnrollmentAdmission,
    D: NativeEnrollmentRevocationDatabase,
    S: AuthenticatedEnrollmentRevokeStatusPort,
    O: BufferedResponseSink,
{
    const FAMILY: LeaderboardOrdinaryRouteFamily = LeaderboardOrdinaryRouteFamily::EnrollmentRevoke;

    /// Enter the existing revocation owner after exact body-insensitive selection.
    async fn run_selected(
        self,
        _proof: LeaderboardMutationSelectionProof,
        dispatch: OrdinaryParsedDispatch<'request, T>,
        environment: OrdinaryRuntimeEnvironment,
        _: LeaderboardOrdinaryDispatchInput<'request>,
        freshness: Freshness<'_>,
        output: &mut O,
    ) -> Result<(), OrdinaryTerminalError<O::Error>> {
        let handoff = execute_ordinary_leaderboard_enrollment_revoke_terminal(
            dispatch,
            environment,
            self,
            freshness,
            output,
        )
        .await?;
        assert!(
            handoff.is_none(),
            "preselected enrollment revocation diverged from its leaf"
        );
        Ok(())
    }
}

impl<A, H, S, C, R, D, I> sealed::Bundle
    for OrdinaryLeaderboardEnrollmentCreateTerminalPorts<'_, A, H, S, C, R, D, I>
{
}

impl<'request, T, A, H, S, C, R, D, I, O> OrdinaryLeaderboardMutationTerminalBundle<'request, T, O>
    for OrdinaryLeaderboardEnrollmentCreateTerminalPorts<'_, A, H, S, C, R, D, I>
where
    A: AuthenticatedEnrollmentAdmission,
    H: EnrollmentLifecycleNonceHasher,
    S: AuthenticatedEnrollmentRevokeStatusPort,
    C: EnrollmentLifecycleIssueConfigurationPort,
    R: NativeEnrollmentCreateReadiness,
    D: NativeEnrollmentCreateServiceDatabase,
    I: NativeEnrollmentCreateServiceIssuer,
    O: BufferedResponseSink,
{
    const FAMILY: LeaderboardOrdinaryRouteFamily = LeaderboardOrdinaryRouteFamily::EnrollmentCreate;

    /// Enter the existing enrollment creation owner after exact selection.
    async fn run_selected(
        self,
        _proof: LeaderboardMutationSelectionProof,
        dispatch: OrdinaryParsedDispatch<'request, T>,
        environment: OrdinaryRuntimeEnvironment,
        input: LeaderboardOrdinaryDispatchInput<'request>,
        freshness: Freshness<'_>,
        output: &mut O,
    ) -> Result<(), OrdinaryTerminalError<O::Error>> {
        let handoff = execute_ordinary_leaderboard_enrollment_create_terminal(
            dispatch,
            environment,
            input,
            self,
            freshness,
            output,
        )
        .await?;
        assert!(
            handoff.is_none(),
            "preselected enrollment creation diverged from its leaf"
        );
        Ok(())
    }
}

impl<A, H, S, D> sealed::Bundle
    for OrdinaryLeaderboardEnrollmentHealthTerminalPorts<'_, A, H, S, D>
{
}

impl<'request, T, A, H, S, D, O> OrdinaryLeaderboardMutationTerminalBundle<'request, T, O>
    for OrdinaryLeaderboardEnrollmentHealthTerminalPorts<'_, A, H, S, D>
where
    A: AuthenticatedEnrollmentAdmission,
    H: EnrollmentLifecycleNonceHasher,
    S: AuthenticatedEnrollmentRevokeStatusPort,
    D: NativeEnrollmentHealthAckServiceDatabase,
    O: BufferedResponseSink,
{
    const FAMILY: LeaderboardOrdinaryRouteFamily =
        LeaderboardOrdinaryRouteFamily::EnrollmentHealthUpdate;

    /// Enter the existing enrollment health owner after exact selection.
    async fn run_selected(
        self,
        _proof: LeaderboardMutationSelectionProof,
        dispatch: OrdinaryParsedDispatch<'request, T>,
        environment: OrdinaryRuntimeEnvironment,
        input: LeaderboardOrdinaryDispatchInput<'request>,
        freshness: Freshness<'_>,
        output: &mut O,
    ) -> Result<(), OrdinaryTerminalError<O::Error>> {
        let handoff = execute_ordinary_leaderboard_enrollment_health_update_terminal(
            dispatch,
            environment,
            input,
            self,
            freshness,
            output,
        )
        .await?;
        assert!(
            handoff.is_none(),
            "preselected enrollment health update diverged from its leaf"
        );
        Ok(())
    }
}

impl<A, H, S, C, R, D, I> sealed::Bundle
    for OrdinaryLeaderboardEnrollmentRotateTerminalPorts<'_, A, H, S, C, R, D, I>
{
}

impl<'request, T, A, H, S, C, R, D, I, O> OrdinaryLeaderboardMutationTerminalBundle<'request, T, O>
    for OrdinaryLeaderboardEnrollmentRotateTerminalPorts<'_, A, H, S, C, R, D, I>
where
    A: AuthenticatedEnrollmentAdmission,
    H: EnrollmentLifecycleNonceHasher,
    S: AuthenticatedEnrollmentRevokeStatusPort,
    C: EnrollmentLifecycleIssueConfigurationPort,
    R: NativeEnrollmentRotationReadiness,
    D: NativeEnrollmentRotationServiceDatabase,
    I: NativeEnrollmentRotationCredentialIssuer,
    O: BufferedResponseSink,
{
    const FAMILY: LeaderboardOrdinaryRouteFamily = LeaderboardOrdinaryRouteFamily::EnrollmentRotate;

    /// Enter the existing enrollment rotation owner after exact selection.
    async fn run_selected(
        self,
        _proof: LeaderboardMutationSelectionProof,
        dispatch: OrdinaryParsedDispatch<'request, T>,
        environment: OrdinaryRuntimeEnvironment,
        input: LeaderboardOrdinaryDispatchInput<'request>,
        freshness: Freshness<'_>,
        output: &mut O,
    ) -> Result<(), OrdinaryTerminalError<O::Error>> {
        let handoff = execute_ordinary_leaderboard_enrollment_rotate_terminal(
            dispatch,
            environment,
            input,
            self,
            freshness,
            output,
        )
        .await?;
        assert!(
            handoff.is_none(),
            "preselected enrollment rotation diverged from its leaf"
        );
        Ok(())
    }
}

impl<A, H, S, D> sealed::Bundle
    for OrdinaryLeaderboardEnrollmentAcknowledgementTerminalPorts<'_, A, H, S, D>
{
}

impl<'request, T, A, H, S, D, O> OrdinaryLeaderboardMutationTerminalBundle<'request, T, O>
    for OrdinaryLeaderboardEnrollmentAcknowledgementTerminalPorts<'_, A, H, S, D>
where
    A: AuthenticatedEnrollmentAdmission,
    H: EnrollmentLifecycleNonceHasher,
    S: AuthenticatedEnrollmentRevokeStatusPort,
    D: NativeEnrollmentHealthAckServiceDatabase,
    O: BufferedResponseSink,
{
    const FAMILY: LeaderboardOrdinaryRouteFamily =
        LeaderboardOrdinaryRouteFamily::EnrollmentRotationAcknowledgement;

    /// Enter the existing enrollment acknowledgement owner after exact selection.
    async fn run_selected(
        self,
        _proof: LeaderboardMutationSelectionProof,
        dispatch: OrdinaryParsedDispatch<'request, T>,
        environment: OrdinaryRuntimeEnvironment,
        input: LeaderboardOrdinaryDispatchInput<'request>,
        freshness: Freshness<'_>,
        output: &mut O,
    ) -> Result<(), OrdinaryTerminalError<O::Error>> {
        let handoff = execute_ordinary_leaderboard_enrollment_rotation_acknowledgement_terminal(
            dispatch,
            environment,
            input,
            self,
            freshness,
            output,
        )
        .await?;
        assert!(
            handoff.is_none(),
            "preselected enrollment acknowledgement diverged from its leaf"
        );
        Ok(())
    }
}

#[cfg(test)]
#[path = "ordinary_leaderboard_mutation_composition_application_tests.rs"]
mod tests;
