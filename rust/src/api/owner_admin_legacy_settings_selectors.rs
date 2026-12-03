//! Select legacy feature and ticket settings routes before transferring typed input custody.
//!
//! This child module constructs only the four existing route types. Every operation, method,
//! parameter, or input-profile mismatch returns the complete dispatcher input to its caller.

use super::*;

/// One exact legacy settings route whose existing handler now owns its decoded input.
pub(in super::super) enum OwnerAdminLegacySettingsRoute {
    LegacyFeatureRead(AdminLegacyFeatureReadRoute),
    LegacyFeatureUpdate(AdminLegacyFeatureUpdateRoute),
    TicketSettingsRead(AdminTicketSettingsReadRoute),
    TicketSettingsUpdate(AdminTicketSettingsUpdateRoute),
}

enum LegacySettingsSelection {
    LegacyFeatureRead(HttpMethod),
    LegacyFeatureUpdate,
    TicketSettingsRead(AdminTicketSettingsReadMethod),
    TicketSettingsUpdate,
}

/// Select only the four legacy settings registrations while preserving every rejected input.
pub(in super::super) fn select_owner_admin_legacy_settings(
    resolution: &OrdinaryApiResolution<'_, '_>,
    input: OwnerAdminDispatchInput,
) -> Result<OwnerAdminLegacySettingsRoute, OwnerAdminDispatchInput> {
    // require an exact registered settings operation before inspecting typed input
    let operation = match resolution.kind() {
        OrdinaryApiResolutionKind::Endpoint(OrdinaryApiEndpoint::Registered(operation)) => {
            operation
        }
        _ => return Err(input),
    };
    let method = resolution.ingress().request().method;
    // retain the source GET, HEAD, and PUT branches without widening either surface
    let selection = match (operation.surface, operation.id, method) {
        ("api-admin", LEGACY_FEATURE_READ, "GET" | "HEAD") => {
            LegacySettingsSelection::LegacyFeatureRead(http_read_method(method))
        }
        ("api-admin", LEGACY_FEATURE_UPDATE, "PUT") => LegacySettingsSelection::LegacyFeatureUpdate,
        ("api-admin-tickets", TICKET_SETTINGS_READ, "GET" | "HEAD") => {
            LegacySettingsSelection::TicketSettingsRead(ticket_read_method(method))
        }
        ("api-admin-tickets", TICKET_SETTINGS_UPDATE, "PUT") => {
            LegacySettingsSelection::TicketSettingsUpdate
        }
        _ => return Err(input),
    };
    // finish canonical route decoding before moving a non-clone input variant
    match resolution.decode_parameters() {
        Ok(_) => {}
        Err(_) => return Err(input),
    }
    // move only the exact input profile owed by the preselected existing route
    match (selection, input) {
        (LegacySettingsSelection::LegacyFeatureRead(method), OwnerAdminDispatchInput::None) => {
            Ok(OwnerAdminLegacySettingsRoute::LegacyFeatureRead(
                AdminLegacyFeatureReadRoute { operation, method },
            ))
        }
        (
            LegacySettingsSelection::LegacyFeatureUpdate,
            OwnerAdminDispatchInput::LegacyFeature(input),
        ) => Ok(OwnerAdminLegacySettingsRoute::LegacyFeatureUpdate(
            AdminLegacyFeatureUpdateRoute { operation, input },
        )),
        (LegacySettingsSelection::TicketSettingsRead(method), OwnerAdminDispatchInput::None) => {
            Ok(OwnerAdminLegacySettingsRoute::TicketSettingsRead(
                AdminTicketSettingsReadRoute { operation, method },
            ))
        }
        (
            LegacySettingsSelection::TicketSettingsUpdate,
            OwnerAdminDispatchInput::AdminConfirmation(body),
        ) => Ok(OwnerAdminLegacySettingsRoute::TicketSettingsUpdate(
            AdminTicketSettingsUpdateRoute { operation, body },
        )),
        (_, input) => Err(input),
    }
}
