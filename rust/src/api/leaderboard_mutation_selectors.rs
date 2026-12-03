//! Select exact authenticated leaderboard mutation owners before transferring decoded input.
//!
//! The registered operation, method and opaque route parameters are resolved while the full
//! decoder sidecar remains returnable. Body-insensitive account/revoke routes retain their
//! existing ignored-body behavior only once selected.

use super::*;

enum Selection {
    Preferences,
    VesselCheckin,
    TerminalCheckin,
    TerminalPresence,
    AccountDelete,
    EnrollmentDisable,
    EnrollmentRevoke(String),
    EnrollmentCreate,
    EnrollmentHealth(String),
    EnrollmentRotate(String),
    EnrollmentAcknowledge(String),
}

impl Selection {
    /// Identify the exact selected existing mutation owner.
    const fn family(&self) -> LeaderboardOrdinaryRouteFamily {
        match self {
            Self::Preferences => LeaderboardOrdinaryRouteFamily::PreferencesUpdate,
            Self::VesselCheckin => LeaderboardOrdinaryRouteFamily::VesselCheckin,
            Self::TerminalCheckin => LeaderboardOrdinaryRouteFamily::TerminalCheckin,
            Self::TerminalPresence => LeaderboardOrdinaryRouteFamily::TerminalPresence,
            Self::AccountDelete => LeaderboardOrdinaryRouteFamily::AccountDelete,
            Self::EnrollmentDisable => LeaderboardOrdinaryRouteFamily::EnrollmentDisable,
            Self::EnrollmentRevoke(_) => LeaderboardOrdinaryRouteFamily::EnrollmentRevoke,
            Self::EnrollmentCreate => LeaderboardOrdinaryRouteFamily::EnrollmentCreate,
            Self::EnrollmentHealth(_) => LeaderboardOrdinaryRouteFamily::EnrollmentHealthUpdate,
            Self::EnrollmentRotate(_) => LeaderboardOrdinaryRouteFamily::EnrollmentRotate,
            Self::EnrollmentAcknowledge(_) => {
                LeaderboardOrdinaryRouteFamily::EnrollmentRotationAcknowledgement
            }
        }
    }

    /// Check only the decoder profile, leaving every field to its existing route owner.
    const fn accepts(&self, body: &LeaderboardOrdinaryDispatchBody<'_>) -> bool {
        match self {
            Self::Preferences => matches!(body, LeaderboardOrdinaryDispatchBody::Preferences(_)),
            Self::VesselCheckin => {
                matches!(body, LeaderboardOrdinaryDispatchBody::VesselCheckin(_))
            }
            Self::TerminalCheckin | Self::TerminalPresence => {
                matches!(body, LeaderboardOrdinaryDispatchBody::TerminalLocation(_))
            }
            Self::EnrollmentDisable => {
                matches!(body, LeaderboardOrdinaryDispatchBody::DisableEnrollments(_))
            }
            Self::EnrollmentCreate
            | Self::EnrollmentHealth(_)
            | Self::EnrollmentRotate(_)
            | Self::EnrollmentAcknowledge(_) => matches!(
                body,
                LeaderboardOrdinaryDispatchBody::EnrollmentLifecycle(_)
            ),
            Self::AccountDelete | Self::EnrollmentRevoke(_) => true,
        }
    }
}

/// Resolve the exact registered mutation and all required parameters before body transfer.
fn registered_mutation(
    resolution: &OrdinaryApiResolution<'_, '_>,
) -> Option<(&'static BackendHttpOperation, Selection)> {
    // reject ordinary middleware and unrelated registered surfaces
    let OrdinaryApiResolutionKind::Endpoint(OrdinaryApiEndpoint::Registered(operation)) =
        resolution.kind()
    else {
        return None;
    };
    // retain the source's exact authenticated leaderboard registration
    if operation.surface != "api-leaderboards" {
        return None;
    }
    let method = resolution.ingress().request().method;
    let parameters = resolution.decode_parameters().ok()?;
    let selection = match (operation.id, method) {
        (UPDATE_PREFERENCES, "PUT") => Selection::Preferences,
        (CREATE_VESSEL_CHECKIN, "POST") => Selection::VesselCheckin,
        (CREATE_TERMINAL_CHECKIN, "POST") => Selection::TerminalCheckin,
        (RECORD_TERMINAL_PRESENCE, "POST") => Selection::TerminalPresence,
        (DELETE_ACCOUNT, "DELETE") => Selection::AccountDelete,
        (DISABLE_ENROLLMENTS, "POST") => Selection::EnrollmentDisable,
        (REVOKE_ENROLLMENT, "DELETE") => {
            Selection::EnrollmentRevoke(parameter(&parameters, "enrollmentId").ok()?)
        }
        (CREATE_ENROLLMENT, "POST") => Selection::EnrollmentCreate,
        (UPDATE_ENROLLMENT_HEALTH, "PUT") => {
            Selection::EnrollmentHealth(parameter(&parameters, "enrollmentId").ok()?)
        }
        (ROTATE_ENROLLMENT, "POST") => {
            Selection::EnrollmentRotate(parameter(&parameters, "enrollmentId").ok()?)
        }
        (ACKNOWLEDGE_ENROLLMENT_ROTATION, "POST") => {
            Selection::EnrollmentAcknowledge(parameter(&parameters, "enrollmentId").ok()?)
        }
        _ => return None,
    };
    Some((operation, selection))
}

/// Inspect the mutation family and exact decoder profile without consuming the input.
pub(in super::super) fn select_leaderboard_mutation_family(
    resolution: &OrdinaryApiResolution<'_, '_>,
    input: &LeaderboardOrdinaryDispatchInput<'_>,
) -> Option<LeaderboardOrdinaryRouteFamily> {
    let (_, selection) = registered_mutation(resolution)?;
    selection.accepts(&input.body).then_some(selection.family())
}

/// Select a registered mutation before opening its request-local decoder and effect factory.
pub(in super::super) fn select_leaderboard_registered_mutation_family(
    resolution: &OrdinaryApiResolution<'_, '_>,
) -> Option<LeaderboardOrdinaryRouteFamily> {
    registered_mutation(resolution).map(|(_, selection)| selection.family())
}

/// Transfer the exact typed body only into one of the explicitly allowed mutation owners.
pub(in super::super) fn select_leaderboard_mutation<'request>(
    resolution: &OrdinaryApiResolution<'_, '_>,
    input: LeaderboardOrdinaryDispatchInput<'request>,
    allowed: &[LeaderboardOrdinaryRouteFamily],
) -> Result<LeaderboardOrdinaryRoute<'request>, LeaderboardOrdinaryDispatchInput<'request>> {
    // keep all decoded input returnable until registration and family are known
    let Some((operation, selection)) = registered_mutation(resolution) else {
        return Err(input);
    };
    if !allowed.contains(&selection.family()) {
        return Err(input);
    }
    // retain the original typed body for every profile mismatch
    match (selection, input.body) {
        (Selection::Preferences, LeaderboardOrdinaryDispatchBody::Preferences(update)) => {
            Ok(LeaderboardOrdinaryRoute::PreferencesUpdate(
                LeaderboardPreferencesUpdateRoute { operation, update },
            ))
        }
        (Selection::VesselCheckin, LeaderboardOrdinaryDispatchBody::VesselCheckin(checkin)) => {
            Ok(LeaderboardOrdinaryRoute::VesselCheckin(
                LeaderboardVesselCheckinRoute { operation, checkin },
            ))
        }
        (
            Selection::TerminalCheckin,
            LeaderboardOrdinaryDispatchBody::TerminalLocation(location),
        ) => Ok(LeaderboardOrdinaryRoute::TerminalCheckin(
            LeaderboardTerminalCheckinRoute {
                operation,
                location,
            },
        )),
        (
            Selection::TerminalPresence,
            LeaderboardOrdinaryDispatchBody::TerminalLocation(location),
        ) => Ok(LeaderboardOrdinaryRoute::TerminalPresence(
            LeaderboardTerminalPresenceRoute {
                operation,
                location,
            },
        )),
        (Selection::AccountDelete, _) => Ok(LeaderboardOrdinaryRoute::AccountDelete(
            LeaderboardAccountDeleteRoute { operation },
        )),
        (
            Selection::EnrollmentDisable,
            LeaderboardOrdinaryDispatchBody::DisableEnrollments(body),
        ) => Ok(LeaderboardOrdinaryRoute::EnrollmentDisable(
            LeaderboardEnrollmentDisableRoute { operation, body },
        )),
        (Selection::EnrollmentRevoke(enrollment_id), _) => Ok(
            LeaderboardOrdinaryRoute::EnrollmentRevoke(LeaderboardEnrollmentRevokeRoute {
                operation,
                enrollment_id,
            }),
        ),
        (
            Selection::EnrollmentCreate,
            LeaderboardOrdinaryDispatchBody::EnrollmentLifecycle(body),
        ) => Ok(LeaderboardOrdinaryRoute::EnrollmentCreate(
            LeaderboardEnrollmentCreateRoute { operation, body },
        )),
        (
            Selection::EnrollmentHealth(enrollment_id),
            LeaderboardOrdinaryDispatchBody::EnrollmentLifecycle(body),
        ) => Ok(LeaderboardOrdinaryRoute::EnrollmentHealthUpdate(
            LeaderboardEnrollmentHealthRoute {
                operation,
                enrollment_id,
                body,
            },
        )),
        (
            Selection::EnrollmentRotate(enrollment_id),
            LeaderboardOrdinaryDispatchBody::EnrollmentLifecycle(body),
        ) => Ok(LeaderboardOrdinaryRoute::EnrollmentRotate(
            LeaderboardEnrollmentRotateRoute {
                operation,
                enrollment_id,
                body,
            },
        )),
        (
            Selection::EnrollmentAcknowledge(enrollment_id),
            LeaderboardOrdinaryDispatchBody::EnrollmentLifecycle(body),
        ) => Ok(LeaderboardOrdinaryRoute::EnrollmentRotationAcknowledgement(
            LeaderboardEnrollmentAcknowledgementRoute {
                operation,
                enrollment_id,
                body,
            },
        )),
        (_, body) => Err(LeaderboardOrdinaryDispatchInput { body }),
    }
}
