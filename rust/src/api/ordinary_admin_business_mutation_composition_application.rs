//! Compose canonical content, notification and moderation writes behind one owner terminal.
//!
//! Coarse surface routing avoids scanning unrelated mutation families. Only the existing
//! exact terminal selectors may consume the decoded sidecar or execute an effect.

use crate::{
    contract::WsfStatus,
    http::{
        application_auth::AuthorizedUser, application_owner::OwnerAuthorizer,
        buffered_response_writer::BufferedResponseSink, freshness::Freshness,
        ordinary_request_body::OrdinaryParsedDispatch,
    },
};

use super::{
    admin_business_ordinary_dispatch::AdminBusinessDispatchInput,
    admin_content_policy::AdminContentPolicyEffects,
    admin_leaderboard_moderation::AdminLeaderboardModerationEffects,
    admin_notification_policy::AdminNotificationPolicyEffects,
    admin_notification_send::AdminNotificationSendEffects,
    ordinary_admin_content_application::{
        OrdinaryAdminContentPorts, execute_ordinary_admin_content_mutation_terminal,
    },
    ordinary_admin_leaderboard_mutation_application::{
        OrdinaryAdminLeaderboardMutationPorts, execute_ordinary_admin_leaderboard_mutation_terminal,
    },
    ordinary_admin_notification_policy_mutation_application::{
        OrdinaryAdminNotificationPolicyMutationPorts,
        execute_ordinary_admin_notification_policy_mutation_terminal,
    },
    ordinary_admin_notification_preview_application::{
        OrdinaryAdminNotificationPreviewPorts, execute_ordinary_admin_notification_preview_terminal,
    },
    ordinary_admin_notification_send_application::{
        OrdinaryAdminNotificationSendPorts, execute_ordinary_admin_notification_send_terminal,
    },
    ordinary_api_dispatch::{
        OrdinaryApiEndpoint, OrdinaryApiResolutionKind, OrdinaryRuntimeEnvironment,
    },
    ordinary_intake_terminal::OrdinaryTerminalError,
};

/// Keep the original parser and decoded input owners on every unselected route.
pub struct OrdinaryAdminBusinessMutationHandoff<'request, T> {
    pub dispatch: OrdinaryParsedDispatch<'request, T>,
    pub input: AdminBusinessDispatchInput,
}

/// Borrow the existing effect owners without allocating or erasing their types.
pub struct OrdinaryAdminBusinessMutationPorts<'ports, 'identity, C, N, D, L, S> {
    pub authorizer: &'ports OwnerAuthorizer,
    pub user: &'ports AuthorizedUser<'identity>,
    pub content: &'ports C,
    pub notification_policy: &'ports N,
    pub notification_send: &'ports D,
    pub leaderboard: &'ports L,
    pub status: &'ports mut S,
}

/// Execute or write at most one selected business mutation.
pub async fn execute_ordinary_admin_business_mutation_composition_terminal<
    'request,
    'ports,
    'identity,
    T,
    C,
    N,
    D,
    L,
    S,
    O,
>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    input: AdminBusinessDispatchInput,
    ports: OrdinaryAdminBusinessMutationPorts<'ports, 'identity, C, N, D, L, S>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<
    Option<OrdinaryAdminBusinessMutationHandoff<'request, T>>,
    OrdinaryTerminalError<O::Error>,
>
where
    'identity: 'ports,
    C: AdminContentPolicyEffects,
    N: AdminNotificationPolicyEffects,
    D: AdminNotificationSendEffects,
    L: AdminLeaderboardModerationEffects,
    S: FnMut() -> WsfStatus,
    O: BufferedResponseSink,
{
    // inspect only registered admitted mutation surfaces before passing custody to a leaf
    let OrdinaryParsedDispatch::Admitted(request) = &dispatch else {
        return Ok(Some(OrdinaryAdminBusinessMutationHandoff {
            dispatch,
            input,
        }));
    };
    let resolution = request.resolution(environment);
    let OrdinaryApiResolutionKind::Endpoint(OrdinaryApiEndpoint::Registered(operation)) =
        resolution.kind()
    else {
        return Ok(Some(OrdinaryAdminBusinessMutationHandoff {
            dispatch,
            input,
        }));
    };
    // reads remain with their independent composition
    if !matches!(
        resolution.ingress().request().method,
        "POST" | "PUT" | "DELETE"
    ) {
        return Ok(Some(OrdinaryAdminBusinessMutationHandoff {
            dispatch,
            input,
        }));
    }
    let OrdinaryAdminBusinessMutationPorts {
        authorizer,
        user,
        content,
        notification_policy,
        notification_send,
        leaderboard,
        status,
    } = ports;
    // select only the relevant source-owned mutation family
    match operation.surface {
        "api-admin-content" => Ok(execute_ordinary_admin_content_mutation_terminal(
            dispatch,
            environment,
            input,
            OrdinaryAdminContentPorts {
                authorizer,
                user,
                effects: content,
                status,
            },
            freshness,
            output,
        )
        .await?
        .map(|handoff| OrdinaryAdminBusinessMutationHandoff {
            dispatch: handoff.dispatch,
            input: handoff.input,
        })),
        "api-admin-leaderboards" => Ok(execute_ordinary_admin_leaderboard_mutation_terminal(
            dispatch,
            environment,
            input,
            OrdinaryAdminLeaderboardMutationPorts {
                authorizer,
                user,
                effects: leaderboard,
                status,
            },
            freshness,
            output,
        )
        .await?
        .map(|handoff| OrdinaryAdminBusinessMutationHandoff {
            dispatch: handoff.dispatch,
            input: handoff.input,
        })),
        "api-admin-notifications" => {
            // each unselected notification stage transfers both owners unchanged
            let Some(handoff) = execute_ordinary_admin_notification_policy_mutation_terminal(
                dispatch,
                environment,
                input,
                OrdinaryAdminNotificationPolicyMutationPorts {
                    authorizer,
                    user,
                    effects: notification_policy,
                    status: &mut *status,
                },
                freshness,
                output,
            )
            .await?
            else {
                return Ok(None);
            };
            // a selected preview or its output error cannot reach final sending
            let Some(handoff) = execute_ordinary_admin_notification_preview_terminal(
                handoff.dispatch,
                environment,
                handoff.input,
                OrdinaryAdminNotificationPreviewPorts {
                    authorizer,
                    user,
                    effects: notification_policy,
                    status: &mut *status,
                },
                freshness,
                output,
            )
            .await?
            else {
                return Ok(None);
            };
            execute_ordinary_admin_notification_send_terminal(
                handoff.dispatch,
                environment,
                handoff.input,
                OrdinaryAdminNotificationSendPorts {
                    authorizer,
                    user,
                    effects: notification_send,
                    status,
                },
                freshness,
                output,
            )
            .await
            .map(|handoff| {
                handoff.map(|handoff| OrdinaryAdminBusinessMutationHandoff {
                    dispatch: handoff.dispatch,
                    input: handoff.input,
                })
            })
        }
        _ => Ok(Some(OrdinaryAdminBusinessMutationHandoff {
            dispatch,
            input,
        })),
    }
}
