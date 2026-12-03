//! Execute exact non-admin read groups after canonical root owner selection.
//!
//! Request-local authentication, decoding and effect ports are constructed only after the
//! admitted request selects one exact owner. Each leaf retains its existing response and error
//! policy; any defensive leaf handoff returns the complete typed bundle beside the dispatch.

use std::future::Future;

use crate::{
    http::{
        application_auth::AuthorizedUser,
        buffered_response_writer::BufferedResponseSink,
        freshness::Freshness,
        ordinary_request_body::{BoundOrdinaryApplicationRequest, OrdinaryParsedDispatch},
    },
    persistence::{
        authenticated_enrollment_account::AuthenticatedEnrollmentAccountDatabase,
        automatic_enrollment_cleanup::EnrollmentCleanupDateMilliseconds,
    },
};

use super::{
    authenticated_enrollment_revoke_route::{
        AuthenticatedEnrollmentAdmission, AuthenticatedEnrollmentRevokeStatusPort,
    },
    authenticated_leaderboard_route::{
        AuthenticatedLeaderboardEffects, AuthenticatedLeaderboardStatusPort,
    },
    camera_diagnostic_dispatch::CameraDiagnosticDispatchInput,
    camera_diagnostic_read_wire::CameraDiagnosticRouteError,
    camera_diagnostic_reads::{
        CameraDiagnosticReadEffects, CameraDiagnosticReadRate, DevelopmentCameraDiagnostics,
    },
    feature_me::FeatureMeEffects,
    ios_migration::IosMigrationEffects,
    ios_migration_route_wire::{IosMigrationRoute, IosMigrationRouteError},
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_authenticated_read_terminal_application::{
        OrdinaryAuthenticatedReadTerminalPorts, execute_ordinary_authenticated_read_terminal,
    },
    ordinary_intake_terminal::OrdinaryTerminalError,
    ordinary_leaderboard_enrollment_account_application::{
        OrdinaryLeaderboardEnrollmentListTerminalPorts,
        execute_ordinary_leaderboard_enrollment_list_terminal,
    },
    ordinary_nonadmin_root_application::{
        NonAdminOrdinaryOwner, NonAdminOrdinarySelection, select_nonadmin_ordinary_owner,
    },
    ordinary_public_camera_diagnostic_read_application::{
        OrdinaryPublicCameraDiagnosticReadPorts, execute_ordinary_public_camera_diagnostic_terminal,
    },
    supporter_status_route::SupporterStatusEffects,
    supporter_status_route_wire::SupporterStatusRouteStatusPort,
    user_read::UserReadEffects,
    user_route_wire::UserRouteStatusPort,
};

/// Preserve every unopened factory or defensive leaf handoff without losing its sidecars.
pub enum OrdinaryNonAdminReadRootOutcome<'request, T, B, F> {
    Completed,
    Other {
        dispatch: OrdinaryParsedDispatch<'request, T>,
        make_bundle: F,
    },
    LeafHandoff {
        dispatch: OrdinaryParsedDispatch<'request, T>,
        bundle: B,
    },
}

/// Keep intake failures with their exact admitted request and leaf failures fully typed.
#[expect(
    clippy::large_enum_variant,
    reason = "an intake failure retains the original admitted parser owner inline without allocating"
)]
pub enum OrdinaryNonAdminReadRootError<'request, T, I, E> {
    Intake {
        dispatch: OrdinaryParsedDispatch<'request, T>,
        error: I,
    },
    Terminal(E),
}

impl<T, I: std::fmt::Debug, E: std::fmt::Debug> std::fmt::Debug
    for OrdinaryNonAdminReadRootError<'_, T, I, E>
{
    /// Display the typed cause without exposing request metadata held for the error owner.
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Intake { error, .. } => formatter.debug_tuple("Intake").field(error).finish(),
            Self::Terminal(error) => formatter.debug_tuple("Terminal").field(error).finish(),
        }
    }
}

// only the explicit existing leaf adapters below may enter selected execution
mod sealed {
    pub trait Bundle {}
}

/// A proof constructible only after this root selects the bundle's canonical owner.
pub struct NonAdminReadSelectionProof(());

/// Execute one statically typed existing read leaf after exact root selection.
pub trait OrdinaryNonAdminReadTerminalBundle<'request, T, O>: sealed::Bundle + Sized
where
    O: BufferedResponseSink,
{
    const OWNER: NonAdminOrdinaryOwner;
    type Error;

    /// Call the existing leaf and retain every sidecar if it defensively hands off.
    fn run_selected(
        self,
        proof: NonAdminReadSelectionProof,
        dispatch: OrdinaryParsedDispatch<'request, T>,
        environment: OrdinaryRuntimeEnvironment,
        freshness: Freshness<'_>,
        output: &mut O,
    ) -> impl Future<Output = Result<OrdinaryNonAdminReadRootOutcome<'request, T, Self, ()>, Self::Error>>;
}

/// Identify one exact root read owner without opening its async request-local factory.
pub fn select_nonadmin_read_owner<T>(
    dispatch: &OrdinaryParsedDispatch<'_, T>,
    environment: OrdinaryRuntimeEnvironment,
) -> Option<NonAdminOrdinaryOwner> {
    // held middleware cannot create authenticated or development-only read owners
    let OrdinaryParsedDispatch::Admitted(request) = dispatch else {
        return None;
    };
    match select_nonadmin_ordinary_owner(&request.resolution(environment)) {
        NonAdminOrdinarySelection::Owner(
            owner @ (NonAdminOrdinaryOwner::AuthenticatedRead
            | NonAdminOrdinaryOwner::EnrollmentList
            | NonAdminOrdinaryOwner::DevelopmentCamera),
        ) => Some(owner),
        _ => None,
    }
}

/// Open and run one async request-local read bundle only after exact owner selection.
pub async fn execute_ordinary_nonadmin_read_root_terminal<'request, T, B, F, I, O>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    make_bundle: F,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<
    OrdinaryNonAdminReadRootOutcome<'request, T, B, F>,
    OrdinaryNonAdminReadRootError<'request, T, I, B::Error>,
>
where
    O: BufferedResponseSink,
    B: OrdinaryNonAdminReadTerminalBundle<'request, T, O>,
    F: AsyncFnOnce(&BoundOrdinaryApplicationRequest<'request, T>) -> Result<B, I>,
{
    // preserve the unopened factory for all other root owners and middleware states
    if select_nonadmin_read_owner(&dispatch, environment) != Some(B::OWNER) {
        return Ok(OrdinaryNonAdminReadRootOutcome::Other {
            dispatch,
            make_bundle,
        });
    }
    // exact owner selection can succeed only for an admitted ordinary request
    let OrdinaryParsedDispatch::Admitted(request) = &dispatch else {
        return Ok(OrdinaryNonAdminReadRootOutcome::Other {
            dispatch,
            make_bundle,
        });
    };
    let bundle = match make_bundle(request).await {
        Ok(bundle) => bundle,
        Err(error) => {
            return Err(OrdinaryNonAdminReadRootError::Intake { dispatch, error });
        }
    };
    match bundle
        .run_selected(
            NonAdminReadSelectionProof(()),
            dispatch,
            environment,
            freshness,
            output,
        )
        .await
        .map_err(OrdinaryNonAdminReadRootError::Terminal)?
    {
        OrdinaryNonAdminReadRootOutcome::Completed => {
            Ok(OrdinaryNonAdminReadRootOutcome::Completed)
        }
        OrdinaryNonAdminReadRootOutcome::LeafHandoff { dispatch, bundle } => {
            Ok(OrdinaryNonAdminReadRootOutcome::LeafHandoff { dispatch, bundle })
        }
        OrdinaryNonAdminReadRootOutcome::Other { .. } => {
            unreachable!("selected leaf cannot return an unopened root factory")
        }
    }
}

/// Own the selected identity while borrowing every existing authenticated-read leaf owner.
pub struct OrdinaryNonAdminAuthenticatedReadTerminal<'ports, 'request, U, US, L, LS, F, P, I, SS, S>
{
    pub user: AuthorizedUser<'request>,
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

impl<U, US, L, LS, F, P, I, SS, S> sealed::Bundle
    for OrdinaryNonAdminAuthenticatedReadTerminal<'_, '_, U, US, L, LS, F, P, I, SS, S>
{
}

impl<'ports, 'request, T, U, US, L, LS, F, P, I, SS, S, O>
    OrdinaryNonAdminReadTerminalBundle<'request, T, O>
    for OrdinaryNonAdminAuthenticatedReadTerminal<'ports, 'request, U, US, L, LS, F, P, I, SS, S>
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
    const OWNER: NonAdminOrdinaryOwner = NonAdminOrdinaryOwner::AuthenticatedRead;
    type Error = OrdinaryTerminalError<O::Error, IosMigrationRouteError>;

    /// Reborrow every authenticated read port so a defensive leaf miss retains the bundle.
    async fn run_selected(
        self,
        _: NonAdminReadSelectionProof,
        dispatch: OrdinaryParsedDispatch<'request, T>,
        environment: OrdinaryRuntimeEnvironment,
        freshness: Freshness<'_>,
        output: &mut O,
    ) -> Result<OrdinaryNonAdminReadRootOutcome<'request, T, Self, ()>, Self::Error> {
        let OrdinaryNonAdminAuthenticatedReadTerminal {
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
        } = self;
        let remaining = execute_ordinary_authenticated_read_terminal(
            dispatch,
            environment,
            OrdinaryAuthenticatedReadTerminalPorts {
                user: &user,
                current_user_effects,
                current_user_status: &mut *current_user_status,
                leaderboard_effects: &mut *leaderboard_effects,
                leaderboard_status: &mut *leaderboard_status,
                feature_effects,
                supporter_effects,
                supporter_status: &mut *supporter_status,
                ios_route,
                ios_effects,
                account_status: &mut *account_status,
            },
            freshness,
            output,
        )
        .await?;
        Ok(match remaining {
            None => OrdinaryNonAdminReadRootOutcome::Completed,
            Some(dispatch) => OrdinaryNonAdminReadRootOutcome::LeafHandoff {
                dispatch,
                bundle: OrdinaryNonAdminAuthenticatedReadTerminal {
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
                },
            },
        })
    }
}

/// Own the selected identity beside the existing enrollment list transaction owners.
pub struct OrdinaryNonAdminEnrollmentListTerminal<'ports, 'request, A, D, S> {
    pub user: AuthorizedUser<'request>,
    pub now: EnrollmentCleanupDateMilliseconds,
    pub admission: &'ports mut A,
    pub database: &'ports mut D,
    pub status: &'ports mut S,
}

impl<A, D, S> sealed::Bundle for OrdinaryNonAdminEnrollmentListTerminal<'_, '_, A, D, S> {}

impl<'ports, 'request, T, A, D, S, O> OrdinaryNonAdminReadTerminalBundle<'request, T, O>
    for OrdinaryNonAdminEnrollmentListTerminal<'ports, 'request, A, D, S>
where
    A: AuthenticatedEnrollmentAdmission,
    D: AuthenticatedEnrollmentAccountDatabase,
    S: AuthenticatedEnrollmentRevokeStatusPort,
    O: BufferedResponseSink,
{
    const OWNER: NonAdminOrdinaryOwner = NonAdminOrdinaryOwner::EnrollmentList;
    type Error = OrdinaryTerminalError<O::Error>;

    /// Reborrow the enrollment transaction owners so a defensive miss retains all sidecars.
    async fn run_selected(
        self,
        _: NonAdminReadSelectionProof,
        dispatch: OrdinaryParsedDispatch<'request, T>,
        environment: OrdinaryRuntimeEnvironment,
        freshness: Freshness<'_>,
        output: &mut O,
    ) -> Result<OrdinaryNonAdminReadRootOutcome<'request, T, Self, ()>, Self::Error> {
        let OrdinaryNonAdminEnrollmentListTerminal {
            user,
            now,
            admission,
            database,
            status,
        } = self;
        let remaining = execute_ordinary_leaderboard_enrollment_list_terminal(
            dispatch,
            environment,
            OrdinaryLeaderboardEnrollmentListTerminalPorts {
                user: &user,
                now,
                admission: &mut *admission,
                database: &mut *database,
                status: &mut *status,
            },
            freshness,
            output,
        )
        .await?;
        Ok(match remaining {
            None => OrdinaryNonAdminReadRootOutcome::Completed,
            Some(dispatch) => OrdinaryNonAdminReadRootOutcome::LeafHandoff {
                dispatch,
                bundle: OrdinaryNonAdminEnrollmentListTerminal {
                    user,
                    now,
                    admission,
                    database,
                    status,
                },
            },
        })
    }
}

/// Keep the development proof and limiter/effect owner together for one body-free public read.
pub struct OrdinaryNonAdminDevelopmentCameraTerminal<'ports, 'rate, E> {
    pub diagnostics: DevelopmentCameraDiagnostics,
    pub ports: OrdinaryPublicCameraDiagnosticReadPorts<'ports, 'rate, E>,
}

impl<E> sealed::Bundle for OrdinaryNonAdminDevelopmentCameraTerminal<'_, '_, E> {}

impl<'request, T, E, O> OrdinaryNonAdminReadTerminalBundle<'request, T, O>
    for OrdinaryNonAdminDevelopmentCameraTerminal<'_, '_, E>
where
    E: CameraDiagnosticReadEffects,
    O: BufferedResponseSink,
{
    const OWNER: NonAdminOrdinaryOwner = NonAdminOrdinaryOwner::DevelopmentCamera;
    type Error = OrdinaryTerminalError<O::Error, CameraDiagnosticRouteError<E::Error>>;

    /// Reborrow the camera effect owner and retain its rate sidecars on a defensive leaf miss.
    async fn run_selected(
        self,
        _: NonAdminReadSelectionProof,
        dispatch: OrdinaryParsedDispatch<'request, T>,
        environment: OrdinaryRuntimeEnvironment,
        freshness: Freshness<'_>,
        output: &mut O,
    ) -> Result<OrdinaryNonAdminReadRootOutcome<'request, T, Self, ()>, Self::Error> {
        let OrdinaryNonAdminDevelopmentCameraTerminal { diagnostics, ports } = self;
        let OrdinaryPublicCameraDiagnosticReadPorts { rate, effects } = ports;
        let CameraDiagnosticReadRate {
            limits,
            partition,
            now_ms,
            partition_digest,
        } = rate;
        let remaining = execute_ordinary_public_camera_diagnostic_terminal(
            dispatch,
            environment,
            diagnostics,
            CameraDiagnosticDispatchInput::without_body(),
            OrdinaryPublicCameraDiagnosticReadPorts {
                rate: CameraDiagnosticReadRate {
                    limits,
                    partition,
                    now_ms,
                    partition_digest,
                },
                effects,
            },
            freshness,
            output,
        )
        .await?;
        Ok(match remaining {
            None => OrdinaryNonAdminReadRootOutcome::Completed,
            Some(dispatch) => OrdinaryNonAdminReadRootOutcome::LeafHandoff {
                dispatch,
                bundle: OrdinaryNonAdminDevelopmentCameraTerminal {
                    diagnostics,
                    ports: OrdinaryPublicCameraDiagnosticReadPorts {
                        rate: CameraDiagnosticReadRate {
                            limits,
                            partition,
                            now_ms,
                            partition_digest,
                        },
                        effects,
                    },
                },
            },
        })
    }
}

#[cfg(test)]
#[path = "ordinary_nonadmin_read_root_application_tests.rs"]
mod tests;
