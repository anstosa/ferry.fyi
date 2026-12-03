//! Compose the ordinary owner-admin mutation families without transferring sidecar ownership early.
//!
//! Each leaf retains its existing authentication-derived identity, confirmation, transaction and
//! output boundary. Legacy and current input profiles remain distinct across nonselected routes.

use crate::{
    contract::WsfStatus,
    http::{
        admin_typed_confirmation::AdminConfirmationComparison,
        application_auth::AuthorizedUser,
        application_owner::{OwnerAuthorizer, OwnerIdentityEffects},
        buffered_response_writer::{
            BufferedResponseHeaders, BufferedResponseSink, write_buffered_response,
        },
        cache::CachePolicy,
        freshness::Freshness,
        ordinary_request_body::OrdinaryParsedDispatch,
    },
};

use super::{
    admin_feature_policy::AdminFeaturePolicyEffects,
    admin_force_sign_out_route::{
        AdminForceSignOutAuth0Effects, AdminForceSignOutDatabase, AdminForceSignOutStatusPort,
    },
    admin_operations_route::AdminOperationsEffects,
    admin_operations_route_wire::AdminOperationsRouteStatusPort,
    admin_terminal_locations::AdminTerminalLocationEffects,
    admin_test_safe_confirmation::AdminTestSafeConfirmationResponse,
    admin_ticket_settings::AdminTicketSettingsEffects,
    admin_user_data_delete::AdminUserDataDeleteEffects,
    ordinary_admin_legacy_settings_application::{
        OrdinaryAdminLegacySettingsInput, OrdinaryAdminLegacySettingsPorts,
        execute_ordinary_admin_legacy_settings_terminal,
    },
    ordinary_admin_mutation_application::{
        OrdinaryAdminMutationPorts, execute_ordinary_admin_mutation_terminal,
    },
    ordinary_admin_operation_run_application::{
        OrdinaryAdminOperationRunPorts, execute_ordinary_admin_operation_run_terminal,
    },
    ordinary_admin_user_mutation_application::{
        OrdinaryAdminUserMutationPorts, execute_ordinary_admin_user_mutation_terminal,
    },
    ordinary_api_dispatch::{
        OrdinaryApiEndpoint, OrdinaryApiResolutionKind, OrdinaryRuntimeEnvironment,
    },
    ordinary_intake_terminal::OrdinaryTerminalError,
    owner_admin_ordinary_dispatch::{
        OwnerAdminDispatchInput, select_owner_admin_test_safe_confirmation,
    },
    public_feature_read::PublicFeatureReadEffects,
};

/// Retain the original decoded profile together with an unselected parser owner.
pub struct OrdinaryOwnerAdminMutationHandoff<'request, T> {
    pub dispatch: OrdinaryParsedDispatch<'request, T>,
    pub input: OwnerAdminDispatchInput,
}

/// Borrow one authorized identity and the exact existing mutation effect/status owners.
pub struct OrdinaryOwnerAdminMutationPorts<
    'ports,
    'identity,
    F,
    L,
    I,
    P,
    TS,
    C,
    D,
    B,
    A,
    U,
    E,
    OS,
    S,
> {
    pub authorizer: &'ports OwnerAuthorizer,
    pub user: &'ports AuthorizedUser<'identity>,
    pub feature_effects: &'ports F,
    pub terminal_effects: &'ports L,
    pub identity: &'ports I,
    pub legacy_feature_reads: &'ports mut P,
    pub ticket_effects: &'ports TS,
    pub confirmation_effects: &'ports C,
    pub deletion_effects: &'ports D,
    pub database: &'ports mut B,
    pub auth0: &'ports mut A,
    pub user_status: &'ports mut U,
    pub operations_effects: &'ports E,
    pub operations_status: &'ports mut OS,
    pub now_ms: i64,
    pub configured_lifetime_seconds: Option<&'ports str>,
    pub status: &'ports mut S,
}

/// Reverse the exact legacy sidecar projection on an unselected settings route.
fn legacy_handoff(input: OrdinaryAdminLegacySettingsInput) -> OwnerAdminDispatchInput {
    match input {
        OrdinaryAdminLegacySettingsInput::None => OwnerAdminDispatchInput::None,
        OrdinaryAdminLegacySettingsInput::LegacyFeature(input) => {
            OwnerAdminDispatchInput::LegacyFeature(input)
        }
        OrdinaryAdminLegacySettingsInput::TicketSettings(body) => {
            OwnerAdminDispatchInput::AdminConfirmation(body)
        }
    }
}

/// Execute at most one owner-admin mutation selected by the registered surface and method.
#[expect(
    clippy::type_complexity,
    reason = "retain the distinct static owner mutation ports without allocation or type erasure"
)]
pub async fn execute_ordinary_owner_admin_mutation_composition_terminal<
    'request,
    'ports,
    'identity,
    T,
    F,
    L,
    I,
    P,
    TS,
    C,
    D,
    B,
    A,
    U,
    E,
    OS,
    S,
    O,
>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    input: OwnerAdminDispatchInput,
    ports: OrdinaryOwnerAdminMutationPorts<
        'ports,
        'identity,
        F,
        L,
        I,
        P,
        TS,
        C,
        D,
        B,
        A,
        U,
        E,
        OS,
        S,
    >,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<Option<OrdinaryOwnerAdminMutationHandoff<'request, T>>, OrdinaryTerminalError<O::Error>>
where
    'identity: 'ports,
    F: AdminFeaturePolicyEffects,
    L: AdminTerminalLocationEffects,
    I: OwnerIdentityEffects,
    P: PublicFeatureReadEffects,
    TS: AdminTicketSettingsEffects,
    C: OwnerIdentityEffects + AdminConfirmationComparison,
    D: AdminUserDataDeleteEffects,
    B: AdminForceSignOutDatabase,
    A: AdminForceSignOutAuth0Effects,
    U: AdminForceSignOutStatusPort,
    E: AdminOperationsEffects,
    OS: AdminOperationsRouteStatusPort,
    S: FnMut() -> WsfStatus,
    O: BufferedResponseSink,
{
    // a non-admitted or unregistered request keeps both independent owners
    let OrdinaryParsedDispatch::Admitted(request) = &dispatch else {
        return Ok(Some(OrdinaryOwnerAdminMutationHandoff { dispatch, input }));
    };
    let resolution = request.resolution(environment);
    let OrdinaryApiResolutionKind::Endpoint(OrdinaryApiEndpoint::Registered(operation)) =
        resolution.kind()
    else {
        return Ok(Some(OrdinaryOwnerAdminMutationHandoff { dispatch, input }));
    };
    let method = resolution.ingress().request().method;
    let OrdinaryOwnerAdminMutationPorts {
        authorizer,
        user,
        feature_effects,
        terminal_effects,
        identity,
        legacy_feature_reads,
        ticket_effects,
        confirmation_effects,
        deletion_effects,
        database,
        auth0,
        user_status,
        operations_effects,
        operations_status,
        now_ms,
        configured_lifetime_seconds,
        status,
    } = ports;

    // select one coarse mutation family and preserve the original input on a leaf miss
    match (operation.surface, method, input) {
        ("api-admin", "PUT", OwnerAdminDispatchInput::LegacyFeature(feature)) => {
            execute_ordinary_admin_legacy_settings_terminal(
                dispatch,
                environment,
                OrdinaryAdminLegacySettingsInput::LegacyFeature(feature),
                OrdinaryAdminLegacySettingsPorts {
                    authorizer,
                    user,
                    identity,
                    feature_effects,
                    feature_reads: legacy_feature_reads,
                    ticket_effects,
                    status,
                },
                freshness,
                output,
            )
            .await
            .map(|handoff| {
                handoff.map(|handoff| OrdinaryOwnerAdminMutationHandoff {
                    dispatch: handoff.dispatch,
                    input: legacy_handoff(handoff.input),
                })
            })
        }
        ("api-admin-tickets", "PUT", OwnerAdminDispatchInput::AdminConfirmation(body)) => {
            execute_ordinary_admin_legacy_settings_terminal(
                dispatch,
                environment,
                OrdinaryAdminLegacySettingsInput::TicketSettings(body),
                OrdinaryAdminLegacySettingsPorts {
                    authorizer,
                    user,
                    identity,
                    feature_effects,
                    feature_reads: legacy_feature_reads,
                    ticket_effects,
                    status,
                },
                freshness,
                output,
            )
            .await
            .map(|handoff| {
                handoff.map(|handoff| OrdinaryOwnerAdminMutationHandoff {
                    dispatch: handoff.dispatch,
                    input: legacy_handoff(handoff.input),
                })
            })
        }
        (
            "api-admin-features" | "api-admin-terminal-locations",
            "PUT",
            OwnerAdminDispatchInput::AdminConfirmation(body),
        ) => execute_ordinary_admin_mutation_terminal(
            dispatch,
            environment,
            body,
            OrdinaryAdminMutationPorts {
                authorizer,
                user,
                feature_effects,
                terminal_effects,
                status,
            },
            freshness,
            output,
        )
        .await
        .map(|handoff| {
            handoff.map(|handoff| OrdinaryOwnerAdminMutationHandoff {
                dispatch: handoff.dispatch,
                input: OwnerAdminDispatchInput::AdminConfirmation(handoff.body),
            })
        }),
        (
            "api-admin-users",
            "POST" | "DELETE",
            OwnerAdminDispatchInput::AdminConfirmation(body),
        ) => execute_ordinary_admin_user_mutation_terminal(
            dispatch,
            environment,
            body,
            OrdinaryAdminUserMutationPorts {
                authorizer,
                user,
                now_ms,
                configured_lifetime_seconds,
                confirmation_effects,
                deletion_effects,
                database,
                auth0,
                status: user_status,
            },
            freshness,
            output,
        )
        .await
        .map(|handoff| {
            handoff.map(|handoff| OrdinaryOwnerAdminMutationHandoff {
                dispatch: handoff.dispatch,
                input: OwnerAdminDispatchInput::AdminConfirmation(handoff.body),
            })
        }),
        ("api-admin-operations", "POST", OwnerAdminDispatchInput::AdminConfirmation(body)) => {
            execute_ordinary_admin_operation_run_terminal(
                dispatch,
                environment,
                body,
                OrdinaryAdminOperationRunPorts {
                    authorizer,
                    user,
                    effects: operations_effects,
                    status: operations_status,
                },
                freshness,
                output,
            )
            .await
            .map(|handoff| {
                handoff.map(|handoff| OrdinaryOwnerAdminMutationHandoff {
                    dispatch: handoff.dispatch,
                    input: OwnerAdminDispatchInput::AdminConfirmation(handoff.body),
                })
            })
        }
        ("api-admin", "POST", OwnerAdminDispatchInput::AdminConfirmation(body)) => {
            // the harmless fixture is selected only by the canonical test-only registration
            let route = match select_owner_admin_test_safe_confirmation(&resolution, body) {
                Ok(route) => route,
                Err(body) => {
                    return Ok(Some(OrdinaryOwnerAdminMutationHandoff {
                        dispatch,
                        input: OwnerAdminDispatchInput::AdminConfirmation(body),
                    }));
                }
            };
            let response = route
                .execute(authorizer, user, status, confirmation_effects)
                .await
                .map_err(OrdinaryTerminalError::Wire)?;
            let plan = response.plan_post(freshness);
            write_buffered_response(
                output,
                BufferedResponseHeaders {
                    cache: CachePolicy::Live.headers(),
                    allow_origin: request.cors.origin,
                    strict_transport_security: request
                        .ingress()
                        .selection()
                        .strict_transport_security,
                    vary_append: request.cors.vary.as_slice(),
                    rate: request.rate_headers.as_ref().as_slice(),
                    nested_rate: &[],
                    retry_after: None,
                    www_authenticate: None,
                    robots: response.x_robots_tag,
                    content_disposition: None,
                    content_type: (!plan.strip_content_type)
                        .then_some(AdminTestSafeConfirmationResponse::CONTENT_TYPE),
                    x_content_type_options: None,
                    additional: &[],
                },
                plan,
            )
            .map_err(OrdinaryTerminalError::Output)?;
            Ok(None)
        }
        (_, _, input) => Ok(Some(OrdinaryOwnerAdminMutationHandoff { dispatch, input })),
    }
}
