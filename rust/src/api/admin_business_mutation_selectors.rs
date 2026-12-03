//! Select notification and leaderboard mutations before transferring typed input custody.
//!
//! This child module reuses the existing route structs and request variants. Every mismatch keeps
//! the complete decoded input with the caller; selected path parameters are decoded before the
//! non-clone confirmation body moves into its existing route owner.

use super::*;

enum NotificationPolicyMutationSelection {
    Pause,
    Resume,
}

enum NotificationPreviewSelection {
    Broadcast,
    Targeted(String),
    Test,
}

enum NotificationSendSelection {
    Broadcast,
    Targeted(String),
    Test,
}

enum LeaderboardMutationSelection {
    DeleteCheckin(String),
    Hide(String),
    OptOut(String),
    Reset(String),
    Rebuild,
}

/// Select only pause and resume while returning every unconsumed input intact.
pub(in super::super) fn select_admin_notification_policy_mutation(
    resolution: &OrdinaryApiResolution<'_, '_>,
    input: AdminBusinessDispatchInput,
) -> Result<AdminNotificationPolicyDispatchRoute, AdminBusinessDispatchInput> {
    let Some((operation, method)) = registered_operation(resolution, "api-admin-notifications")
    else {
        return Err(input);
    };
    // identify the exact policy mutation before moving its confirmation body
    let selection = match (operation.id, method) {
        (NOTIFICATION_PAUSE, AdminBusinessMethod::Post) => {
            NotificationPolicyMutationSelection::Pause
        }
        (NOTIFICATION_RESUME, AdminBusinessMethod::Post) => {
            NotificationPolicyMutationSelection::Resume
        }
        _ => return Err(input),
    };
    let body = confirmation_input(input)?;
    // transfer the body only to the preselected existing route owner
    let request = match selection {
        NotificationPolicyMutationSelection::Pause => {
            AdminNotificationPolicyDispatchRequest::Pause(body)
        }
        NotificationPolicyMutationSelection::Resume => {
            AdminNotificationPolicyDispatchRequest::Resume(body)
        }
    };
    Ok(AdminNotificationPolicyDispatchRoute {
        operation,
        method,
        request,
    })
}

/// Select only broadcast, targeted and test previews while preserving other input.
pub(in super::super) fn select_admin_notification_preview(
    resolution: &OrdinaryApiResolution<'_, '_>,
    input: AdminBusinessDispatchInput,
) -> Result<AdminNotificationPolicyDispatchRoute, AdminBusinessDispatchInput> {
    let Some((operation, method)) = registered_operation(resolution, "api-admin-notifications")
    else {
        return Err(input);
    };
    // decode a targeted subject before transferring the non-clone sidecar
    let selection = match (operation.id, method) {
        (NOTIFICATION_BROADCAST_PREVIEW, AdminBusinessMethod::Post) => {
            NotificationPreviewSelection::Broadcast
        }
        (NOTIFICATION_TARGETED_PREVIEW, AdminBusinessMethod::Post) => {
            let Some(subject) = decoded_parameter(resolution, "subject") else {
                return Err(input);
            };
            NotificationPreviewSelection::Targeted(subject)
        }
        (NOTIFICATION_TEST_PREVIEW, AdminBusinessMethod::Post) => {
            NotificationPreviewSelection::Test
        }
        _ => return Err(input),
    };
    let body = confirmation_input(input)?;
    // retain the exact preview identity selected from the generated operation
    let request = match selection {
        NotificationPreviewSelection::Broadcast => {
            AdminNotificationPolicyDispatchRequest::BroadcastPreview(body)
        }
        NotificationPreviewSelection::Targeted(subject) => {
            AdminNotificationPolicyDispatchRequest::TargetedPreview { subject, body }
        }
        NotificationPreviewSelection::Test => {
            AdminNotificationPolicyDispatchRequest::TestPreview(body)
        }
    };
    Ok(AdminNotificationPolicyDispatchRoute {
        operation,
        method,
        request,
    })
}

/// Select only broadcast, targeted and test sends while preserving other input.
pub(in super::super) fn select_admin_notification_send(
    resolution: &OrdinaryApiResolution<'_, '_>,
    input: AdminBusinessDispatchInput,
) -> Result<AdminNotificationSendDispatchRoute, AdminBusinessDispatchInput> {
    let Some((operation, method)) = registered_operation(resolution, "api-admin-notifications")
    else {
        return Err(input);
    };
    // decode a targeted subject before transferring the non-clone sidecar
    let selection = match (operation.id, method) {
        (NOTIFICATION_BROADCAST_SEND, AdminBusinessMethod::Post) => {
            NotificationSendSelection::Broadcast
        }
        (NOTIFICATION_TARGETED_SEND, AdminBusinessMethod::Post) => {
            let Some(subject) = decoded_parameter(resolution, "subject") else {
                return Err(input);
            };
            NotificationSendSelection::Targeted(subject)
        }
        (NOTIFICATION_TEST_SEND, AdminBusinessMethod::Post) => NotificationSendSelection::Test,
        _ => return Err(input),
    };
    let body = confirmation_input(input)?;
    // retain the exact final-send identity selected from the generated operation
    let request = match selection {
        NotificationSendSelection::Broadcast => {
            AdminNotificationSendDispatchRequest::Broadcast(body)
        }
        NotificationSendSelection::Targeted(subject) => {
            AdminNotificationSendDispatchRequest::Targeted { subject, body }
        }
        NotificationSendSelection::Test => AdminNotificationSendDispatchRequest::Test(body),
    };
    Ok(AdminNotificationSendDispatchRoute {
        operation,
        method,
        request,
    })
}

/// Select only the five leaderboard moderation mutations while preserving reads and other input.
pub(in super::super) fn select_admin_leaderboard_mutation(
    resolution: &OrdinaryApiResolution<'_, '_>,
    input: AdminBusinessDispatchInput,
) -> Result<AdminLeaderboardModerationDispatchRoute, AdminBusinessDispatchInput> {
    let Some((operation, method)) = registered_operation(resolution, "api-admin-leaderboards")
    else {
        return Err(input);
    };
    // decode each selected target before transferring the non-clone sidecar
    let selection = match (operation.id, method) {
        (LEADERBOARD_DELETE_CHECKIN, AdminBusinessMethod::Delete) => {
            let Some(id) = decoded_parameter(resolution, "id") else {
                return Err(input);
            };
            LeaderboardMutationSelection::DeleteCheckin(id)
        }
        (LEADERBOARD_HIDE, AdminBusinessMethod::Post) => {
            let Some(subject) = decoded_parameter(resolution, "subject") else {
                return Err(input);
            };
            LeaderboardMutationSelection::Hide(subject)
        }
        (LEADERBOARD_OPT_OUT, AdminBusinessMethod::Post) => {
            let Some(subject) = decoded_parameter(resolution, "subject") else {
                return Err(input);
            };
            LeaderboardMutationSelection::OptOut(subject)
        }
        (LEADERBOARD_RESET, AdminBusinessMethod::Post) => {
            let Some(subject) = decoded_parameter(resolution, "subject") else {
                return Err(input);
            };
            LeaderboardMutationSelection::Reset(subject)
        }
        (LEADERBOARD_REBUILD, AdminBusinessMethod::Post) => LeaderboardMutationSelection::Rebuild,
        _ => return Err(input),
    };
    let body = confirmation_input(input)?;
    // retain the exact moderation identity selected from the generated operation
    let request = match selection {
        LeaderboardMutationSelection::DeleteCheckin(id) => {
            AdminLeaderboardModerationDispatchRequest::DeleteCheckin { id, body }
        }
        LeaderboardMutationSelection::Hide(subject) => {
            AdminLeaderboardModerationDispatchRequest::Hide { subject, body }
        }
        LeaderboardMutationSelection::OptOut(subject) => {
            AdminLeaderboardModerationDispatchRequest::OptOut { subject, body }
        }
        LeaderboardMutationSelection::Reset(subject) => {
            AdminLeaderboardModerationDispatchRequest::Reset { subject, body }
        }
        LeaderboardMutationSelection::Rebuild => {
            AdminLeaderboardModerationDispatchRequest::Rebuild(body)
        }
    };
    Ok(AdminLeaderboardModerationDispatchRoute {
        operation,
        method,
        request,
    })
}

/// Read one exact generated operation and its declared method without consuming typed input.
fn registered_operation(
    resolution: &OrdinaryApiResolution<'_, '_>,
    surface: &str,
) -> Option<(&'static BackendHttpOperation, AdminBusinessMethod)> {
    // accept only generated registrations
    let operation = match resolution.kind() {
        OrdinaryApiResolutionKind::Endpoint(OrdinaryApiEndpoint::Registered(operation)) => {
            operation
        }
        _ => return None,
    };
    let method = resolution.ingress().request().method;
    // preserve every outer owner-admin policy gate
    if operation.surface != surface || !retains_outer_contract(operation, method) {
        return None;
    }
    AdminBusinessMethod::parse(method).map(|method| (operation, method))
}

/// Decode one selected route parameter while the complete typed input remains returnable.
fn decoded_parameter(
    resolution: &OrdinaryApiResolution<'_, '_>,
    name: &'static str,
) -> Option<String> {
    // reject malformed path encoding before moving body custody
    let parameters = match resolution.decode_parameters() {
        Ok(parameters) => parameters,
        Err(_) => return None,
    };
    parameter(&parameters, name).ok()
}

/// Move only the confirmation variant into an already-selected mutation route.
fn confirmation_input(
    input: AdminBusinessDispatchInput,
) -> Result<AdminTypedConfirmationBody, AdminBusinessDispatchInput> {
    // preserve the entire wrong-profile input for its decoder owner
    match input {
        AdminBusinessDispatchInput {
            body: AdminBusinessDispatchBody::AdminConfirmation(body),
            ..
        } => Ok(body),
        input => Err(input),
    }
}
