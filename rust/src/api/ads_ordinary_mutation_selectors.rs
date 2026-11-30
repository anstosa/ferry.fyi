//! select the remaining owner-admin ads writes without taking unrelated body custody.
//!
//! this child of the ads ordinary dispatcher can construct its private typed routes while
//! exposing only sealed selected mutations to sibling applications. Every nonmatching outer
//! context, method, registration or path decoder result returns the original non-clone body.

use crate::http::admin_typed_confirmation::AdminTypedConfirmationBody;

use super::{
    ADMIN_CREATE_REPORT_SHARE, ADMIN_GLOBAL, ADMIN_PLACEMENT, ADMIN_REVOKE_REPORT_SHARE,
    AdminAdCreateReportShareDispatchRoute, AdminAdGlobalDispatchRoute,
    AdminAdPlacementDispatchRoute, AdminAdRevokeReportShareDispatchRoute, OrdinaryApiEndpoint,
    OrdinaryApiResolution, OrdinaryApiResolutionKind, has_expected_outer_context, parameter,
};

/// one preselected configuration mutation retaining its typed body.
pub(in super::super) enum AdminAdConfigurationMutationDispatchRoute {
    Global {
        route: AdminAdGlobalDispatchRoute,
        body: AdminTypedConfirmationBody,
    },
    Placement {
        route: AdminAdPlacementDispatchRoute,
        body: AdminTypedConfirmationBody,
    },
}

/// select a global or placement configuration replacement before transferring body custody.
pub(in super::super) fn select_admin_ad_configuration_mutation(
    resolution: &OrdinaryApiResolution<'_, '_>,
    body: AdminTypedConfirmationBody,
) -> Result<AdminAdConfigurationMutationDispatchRoute, AdminTypedConfirmationBody> {
    // require one exact generated endpoint before inspecting route identity
    let operation = match resolution.kind() {
        OrdinaryApiResolutionKind::Endpoint(OrdinaryApiEndpoint::Registered(operation)) => {
            operation
        }
        _ => return Err(body),
    };
    // preserve the authenticated common-json outer owner before moving the body
    if operation.surface != "api-admin-ads"
        || !has_expected_outer_context(resolution, operation.id)
        || resolution.ingress().request().method != "PUT"
    {
        return Err(body);
    }
    // complete the canonical route parameter check before moving either body
    match operation.id {
        ADMIN_GLOBAL => {
            // the static registration has an empty decoded parameter set
            if resolution.decode_parameters().is_err() {
                return Err(body);
            }
            Ok(AdminAdConfigurationMutationDispatchRoute::Global {
                route: AdminAdGlobalDispatchRoute { operation },
                body,
            })
        }
        ADMIN_PLACEMENT => {
            let parameters = match resolution.decode_parameters() {
                Ok(parameters) => parameters,
                Err(_) => return Err(body),
            };
            let placement_key = match parameter(&parameters, "key") {
                Ok(placement_key) => placement_key,
                Err(_) => return Err(body),
            };
            Ok(AdminAdConfigurationMutationDispatchRoute::Placement {
                route: AdminAdPlacementDispatchRoute {
                    operation,
                    placement_key,
                },
                body,
            })
        }
        _ => Err(body),
    }
}

/// one preselected report-share mutation retaining its typed body.
pub(in super::super) enum AdminAdReportShareMutationDispatchRoute {
    Create {
        route: AdminAdCreateReportShareDispatchRoute,
        body: AdminTypedConfirmationBody,
    },
    Revoke {
        route: AdminAdRevokeReportShareDispatchRoute,
        body: AdminTypedConfirmationBody,
    },
}

/// select report-share creation or revocation before transferring body custody.
pub(in super::super) fn select_admin_ad_report_share_mutation(
    resolution: &OrdinaryApiResolution<'_, '_>,
    body: AdminTypedConfirmationBody,
) -> Result<AdminAdReportShareMutationDispatchRoute, AdminTypedConfirmationBody> {
    // require one exact generated endpoint before inspecting route identity
    let operation = match resolution.kind() {
        OrdinaryApiResolutionKind::Endpoint(OrdinaryApiEndpoint::Registered(operation)) => {
            operation
        }
        _ => return Err(body),
    };
    // preserve the authenticated common-json outer owner before moving the body
    if operation.surface != "api-admin-ads"
        || !has_expected_outer_context(resolution, operation.id)
        || resolution.ingress().request().method != "POST"
    {
        return Err(body);
    }
    let parameters = match resolution.decode_parameters() {
        Ok(parameters) => parameters,
        Err(_) => return Err(body),
    };
    // decode the selected identifier while the body remains returnable
    let identifier = match parameter(&parameters, "id") {
        Ok(identifier) => identifier,
        Err(_) => return Err(body),
    };
    match operation.id {
        ADMIN_CREATE_REPORT_SHARE => Ok(AdminAdReportShareMutationDispatchRoute::Create {
            route: AdminAdCreateReportShareDispatchRoute {
                operation,
                campaign_id: identifier,
            },
            body,
        }),
        ADMIN_REVOKE_REPORT_SHARE => Ok(AdminAdReportShareMutationDispatchRoute::Revoke {
            route: AdminAdRevokeReportShareDispatchRoute {
                operation,
                share_id: identifier,
            },
            body,
        }),
        _ => Err(body),
    }
}
