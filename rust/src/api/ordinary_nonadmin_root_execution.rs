//! Execute one already-bound non-admin ordinary owner through its existing typed group root.
//!
//! This source-only bridge never opens a request-local factory for another owner. Each selected
//! group retains its own completion, handoff and error types; physical adapter provenance remains
//! outside this boundary.

use crate::http::{
    application_auth::AuthEffects, buffered_response_writer::BufferedResponseSink,
    freshness::Freshness,
};

use super::{
    leaderboard_ordinary_dispatch::LeaderboardOrdinaryDispatchInput,
    ordinary_account_mutation_composition_application::{
        OrdinaryAccountMutationIntakeOutcome, OrdinaryAccountMutationTerminalBundle,
        execute_ordinary_account_mutation_composition_terminal,
    },
    ordinary_ads_development_composition_application::{
        OrdinaryAdsDevelopmentCompositionError, OrdinaryAdsDevelopmentCompositionOutcome,
        OrdinaryAdsDevelopmentFamily, OrdinaryAdsDevelopmentTerminalBundle,
        execute_ordinary_ads_development_composition_terminal,
    },
    ordinary_leaderboard_mutation_composition_application::{
        OrdinaryLeaderboardMutationCompositionError, OrdinaryLeaderboardMutationCompositionOutcome,
        OrdinaryLeaderboardMutationTerminalBundle,
        execute_ordinary_leaderboard_mutation_composition_terminal,
    },
    ordinary_nonadmin_read_root_application::{
        OrdinaryNonAdminReadRootError, OrdinaryNonAdminReadRootOutcome,
        OrdinaryNonAdminReadTerminalBundle, execute_ordinary_nonadmin_read_root_terminal,
    },
    ordinary_nonadmin_root_application::{BoundNonAdminOrdinary, NonAdminOrdinaryOwner},
    ordinary_public_wsf_root_application::{
        OrdinaryPublicWsfRootBundle, OrdinaryPublicWsfRootError, OrdinaryPublicWsfRootFamily,
        OrdinaryPublicWsfRootOutcome, execute_ordinary_public_wsf_root,
    },
    ordinary_ticket_read_terminal_application::{
        OrdinaryTicketReadTerminalError, OrdinaryTicketReadTerminalOutcome,
        OrdinaryTicketReadTerminalPorts, execute_ordinary_ticket_read_terminal,
    },
    ticket_lookup_service::{TicketLookupEffects, TicketTaskSpawner},
    ticket_read_route::TicketReadRouteStatusPort,
};

/// Preserve a mismatched bound owner and its unopened request-local factory.
#[expect(
    clippy::large_enum_variant,
    reason = "a mismatched owner retains its linear parser and unopened factory without allocating"
)]
pub enum BoundNonAdminExecution<'request, T, F, C> {
    Group(C),
    Other {
        selected: BoundNonAdminOrdinary<'request, T>,
        make_bundle: F,
    },
}

/// Map the four public/WSF group families to their exact root intake owners.
const fn public_wsf_owner(family: OrdinaryPublicWsfRootFamily) -> NonAdminOrdinaryOwner {
    // bind each family to its canonical intake owner
    match family {
        OrdinaryPublicWsfRootFamily::Public => NonAdminOrdinaryOwner::PublicRead,
        OrdinaryPublicWsfRootFamily::Camera => NonAdminOrdinaryOwner::WsfCamera,
        OrdinaryPublicWsfRootFamily::Refresh => NonAdminOrdinaryOwner::WsfRefresh,
        OrdinaryPublicWsfRootFamily::OtaSchedule => NonAdminOrdinaryOwner::OtaSchedule,
    }
}

/// Map the public-ad and development-alert group families to their exact root owners.
const fn ads_development_owner(family: OrdinaryAdsDevelopmentFamily) -> NonAdminOrdinaryOwner {
    // keep public ads shared while isolating development alerts
    match family {
        OrdinaryAdsDevelopmentFamily::AdExposure
        | OrdinaryAdsDevelopmentFamily::AdMeasure
        | OrdinaryAdsDevelopmentFamily::AdClick => NonAdminOrdinaryOwner::PublicAds,
        OrdinaryAdsDevelopmentFamily::DevelopmentAlert => NonAdminOrdinaryOwner::DevelopmentAlert,
    }
}

/// Execute one exact public, WSF camera, WSF refresh or OTA group root.
pub async fn execute_bound_public_wsf<'request, T, B, F, I, O>(
    selected: BoundNonAdminOrdinary<'request, T>,
    make_bundle: F,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<
    BoundNonAdminExecution<
        'request,
        T,
        F,
        OrdinaryPublicWsfRootOutcome<'request, T, F, B::Completion>,
    >,
    OrdinaryPublicWsfRootError<'request, T, I, B::Error>,
>
where
    O: BufferedResponseSink,
    B: OrdinaryPublicWsfRootBundle<'request, T, O>,
    F: AsyncFnOnce(
        &crate::http::ordinary_request_body::BoundOrdinaryApplicationRequest<'request, T>,
    ) -> Result<B, I>,
{
    let owner = public_wsf_owner(B::FAMILY);
    let environment = selected.environment();
    // consume only the owner proven by the selected public/wsf family
    let dispatch = match selected.into_selected(owner) {
        Ok(dispatch) => dispatch,
        Err(selected) => {
            return Ok(BoundNonAdminExecution::Other {
                selected,
                make_bundle,
            });
        }
    };
    execute_ordinary_public_wsf_root(dispatch, environment, make_bundle, freshness, output)
        .await
        .map(BoundNonAdminExecution::Group)
}

/// Execute one of the eight exact account mutation bundles.
pub async fn execute_bound_account_mutation<'request, T, B, F, O>(
    selected: BoundNonAdminOrdinary<'request, T>,
    make_bundle: F,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<
    BoundNonAdminExecution<
        'request,
        T,
        F,
        OrdinaryAccountMutationIntakeOutcome<'request, T, B, B::Completion, F>,
    >,
    B::Error,
>
where
    O: BufferedResponseSink,
    B: OrdinaryAccountMutationTerminalBundle<'request, T, O>,
    F: FnOnce(
        &crate::http::ordinary_request_body::BoundOrdinaryApplicationRequest<'request, T>,
    ) -> B,
{
    let owner = NonAdminOrdinaryOwner::AccountMutation;
    let environment = selected.environment();
    // consume only the account-mutation owner before opening its synchronous bundle
    let dispatch = match selected.into_selected(owner) {
        Ok(dispatch) => dispatch,
        Err(selected) => {
            return Ok(BoundNonAdminExecution::Other {
                selected,
                make_bundle,
            });
        }
    };
    execute_ordinary_account_mutation_composition_terminal(
        dispatch,
        environment,
        make_bundle,
        freshness,
        output,
    )
    .await
    .map(BoundNonAdminExecution::Group)
}

/// Execute one of the eleven exact leaderboard mutation bundles.
pub async fn execute_bound_leaderboard_mutation<'request, T, B, F, I, O>(
    selected: BoundNonAdminOrdinary<'request, T>,
    make_bundle: F,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<
    BoundNonAdminExecution<
        'request,
        T,
        F,
        OrdinaryLeaderboardMutationCompositionOutcome<'request, T, B, F>,
    >,
    OrdinaryLeaderboardMutationCompositionError<'request, T, I, O::Error>,
>
where
    O: BufferedResponseSink,
    B: OrdinaryLeaderboardMutationTerminalBundle<'request, T, O>,
    F: AsyncFnOnce(
        &crate::http::ordinary_request_body::BoundOrdinaryApplicationRequest<'request, T>,
    ) -> Result<(LeaderboardOrdinaryDispatchInput<'request>, B), I>,
{
    let owner = NonAdminOrdinaryOwner::LeaderboardMutation;
    let environment = selected.environment();
    // consume only the leaderboard-mutation owner before opening its async bundle
    let dispatch = match selected.into_selected(owner) {
        Ok(dispatch) => dispatch,
        Err(selected) => {
            return Ok(BoundNonAdminExecution::Other {
                selected,
                make_bundle,
            });
        }
    };
    execute_ordinary_leaderboard_mutation_composition_terminal(
        dispatch,
        environment,
        make_bundle,
        freshness,
        output,
    )
    .await
    .map(BoundNonAdminExecution::Group)
}

/// Execute one public ad mutation or the development-alert terminal.
pub async fn execute_bound_ads_development<'request, T, B, F, I, O>(
    selected: BoundNonAdminOrdinary<'request, T>,
    make_bundle: F,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<
    BoundNonAdminExecution<
        'request,
        T,
        F,
        OrdinaryAdsDevelopmentCompositionOutcome<'request, T, B::Completion, F>,
    >,
    OrdinaryAdsDevelopmentCompositionError<'request, T, I, B::Error>,
>
where
    O: BufferedResponseSink,
    B: OrdinaryAdsDevelopmentTerminalBundle<'request, T, O>,
    F: AsyncFnOnce(
        &crate::http::ordinary_request_body::BoundOrdinaryApplicationRequest<'request, T>,
    ) -> Result<B, I>,
{
    let owner = ads_development_owner(B::FAMILY);
    let environment = selected.environment();
    // consume only the owner proven by the selected ad/development family
    let dispatch = match selected.into_selected(owner) {
        Ok(dispatch) => dispatch,
        Err(selected) => {
            return Ok(BoundNonAdminExecution::Other {
                selected,
                make_bundle,
            });
        }
    };
    execute_ordinary_ads_development_composition_terminal(
        dispatch,
        environment,
        make_bundle,
        freshness,
        output,
    )
    .await
    .map(BoundNonAdminExecution::Group)
}

/// Execute the exact optional-auth ticket GET or HEAD owner.
pub async fn execute_bound_ticket_read<'ports, 'request, T, E, Spawner, A, S, F, I, O>(
    selected: BoundNonAdminOrdinary<'request, T>,
    make_ports: F,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<
    BoundNonAdminExecution<'request, T, F, OrdinaryTicketReadTerminalOutcome<'request, T, F>>,
    OrdinaryTicketReadTerminalError<'request, T, I, O::Error, A::Error>,
>
where
    E: TicketLookupEffects,
    Spawner: TicketTaskSpawner,
    A: AuthEffects + 'ports,
    S: TicketReadRouteStatusPort + 'ports,
    O: BufferedResponseSink,
    F: AsyncFnOnce(
        &crate::http::ordinary_request_body::BoundOrdinaryApplicationRequest<'request, T>,
    ) -> Result<
        OrdinaryTicketReadTerminalPorts<'ports, 'request, E, Spawner, A, S>,
        I,
    >,
{
    let owner = NonAdminOrdinaryOwner::TicketRead;
    let environment = selected.environment();
    // consume only the ticket-read owner before opening optional-auth ports
    let dispatch = match selected.into_selected(owner) {
        Ok(dispatch) => dispatch,
        Err(selected) => {
            return Ok(BoundNonAdminExecution::Other {
                selected,
                make_bundle: make_ports,
            });
        }
    };
    execute_ordinary_ticket_read_terminal(dispatch, environment, make_ports, freshness, output)
        .await
        .map(BoundNonAdminExecution::Group)
}

/// Execute one authenticated-read, enrollment-list or development-camera leaf.
pub async fn execute_bound_nonadmin_read<'request, T, B, F, I, O>(
    selected: BoundNonAdminOrdinary<'request, T>,
    make_bundle: F,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<
    BoundNonAdminExecution<'request, T, F, OrdinaryNonAdminReadRootOutcome<'request, T, B, F>>,
    OrdinaryNonAdminReadRootError<'request, T, I, B::Error>,
>
where
    O: BufferedResponseSink,
    B: OrdinaryNonAdminReadTerminalBundle<'request, T, O>,
    F: AsyncFnOnce(
        &crate::http::ordinary_request_body::BoundOrdinaryApplicationRequest<'request, T>,
    ) -> Result<B, I>,
{
    let environment = selected.environment();
    // consume only the exact owner declared by the sealed non-admin read bundle
    let dispatch = match selected.into_selected(B::OWNER) {
        Ok(dispatch) => dispatch,
        Err(selected) => {
            return Ok(BoundNonAdminExecution::Other {
                selected,
                make_bundle,
            });
        }
    };
    execute_ordinary_nonadmin_read_root_terminal(
        dispatch,
        environment,
        make_bundle,
        freshness,
        output,
    )
    .await
    .map(BoundNonAdminExecution::Group)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every public/WSF family binds to the root intake owner that selected it.
    #[test]
    fn public_wsf_families_map_to_distinct_root_owners() {
        assert_eq!(
            public_wsf_owner(OrdinaryPublicWsfRootFamily::Public),
            NonAdminOrdinaryOwner::PublicRead
        );
        assert_eq!(
            public_wsf_owner(OrdinaryPublicWsfRootFamily::Camera),
            NonAdminOrdinaryOwner::WsfCamera
        );
        assert_eq!(
            public_wsf_owner(OrdinaryPublicWsfRootFamily::Refresh),
            NonAdminOrdinaryOwner::WsfRefresh
        );
        assert_eq!(
            public_wsf_owner(OrdinaryPublicWsfRootFamily::OtaSchedule),
            NonAdminOrdinaryOwner::OtaSchedule
        );
    }

    /// Public-ad families share one root owner while debug alerts retain their own.
    #[test]
    fn ads_and_alert_families_map_to_exact_root_owners() {
        // verify every public-ad family shares the same owner
        for family in [
            OrdinaryAdsDevelopmentFamily::AdExposure,
            OrdinaryAdsDevelopmentFamily::AdMeasure,
            OrdinaryAdsDevelopmentFamily::AdClick,
        ] {
            assert_eq!(
                ads_development_owner(family),
                NonAdminOrdinaryOwner::PublicAds
            );
        }
        assert_eq!(
            ads_development_owner(OrdinaryAdsDevelopmentFamily::DevelopmentAlert),
            NonAdminOrdinaryOwner::DevelopmentAlert
        );
    }
}
