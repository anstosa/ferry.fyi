//! Route an admitted owner mutation through exactly one existing source-owned composition.
//!
//! The caller supplies the one decoder sidecar and one effect-port bundle selected for the
//! canonical application family. Wrong or held families return the original sidecar unchanged.
//! Each concrete family retains its own authorization, confirmation, rate and output policy.

use crate::{
    contract::WsfStatus,
    http::{
        admin_typed_confirmation::{AdminConfirmationComparison, AdminTypedConfirmationBody},
        application_owner::OwnerIdentityEffects,
        buffered_response_writer::BufferedResponseSink,
        freshness::Freshness,
        ordinary_request_body::OrdinaryParsedDispatch,
    },
};

use super::{
    admin_ad_campaign_routes::AdminAdCampaignRoutesEffects,
    admin_ad_configuration_routes::AdminAdConfigurationEffects,
    admin_business_ordinary_dispatch::AdminBusinessDispatchInput,
    admin_content_policy::AdminContentPolicyEffects,
    admin_feature_policy::AdminFeaturePolicyEffects,
    admin_force_sign_out_route::{
        AdminForceSignOutAuth0Effects, AdminForceSignOutDatabase, AdminForceSignOutStatusPort,
    },
    admin_leaderboard_moderation::AdminLeaderboardModerationEffects,
    admin_notification_policy::AdminNotificationPolicyEffects,
    admin_notification_send::AdminNotificationSendEffects,
    admin_operations_route::AdminOperationsEffects,
    admin_operations_route_wire::AdminOperationsRouteStatusPort,
    admin_terminal_locations::AdminTerminalLocationEffects,
    admin_ticket_settings::AdminTicketSettingsEffects,
    admin_user_data_delete::AdminUserDataDeleteEffects,
    camera_ai_mutation::CameraAiMutationEffects,
    camera_capture_mutation::CameraCaptureMutationEffects,
    camera_detect_current::CameraDetectCurrentEffects,
    camera_diagnostic_dispatch::CameraDiagnosticDispatchInput,
    camera_diagnostic_document_mutation::CameraDiagnosticDocumentMutationEffects,
    camera_diagnostic_document_mutation_wire::CameraDiagnosticDocumentMutationRouteError,
    camera_diagnostic_reads::DevelopmentCameraDiagnostics,
    ordinary_admin_ads_mutation_composition_application::{
        OrdinaryAdminAdsMutationPorts, execute_ordinary_admin_ads_mutation_composition_terminal,
    },
    ordinary_admin_business_mutation_composition_application::{
        OrdinaryAdminBusinessMutationPorts,
        execute_ordinary_admin_business_mutation_composition_terminal,
    },
    ordinary_admin_camera_mutation_composition_application::{
        OrdinaryAdminCameraMutationPorts,
        execute_ordinary_admin_camera_mutation_composition_terminal,
    },
    ordinary_api_dispatch::{
        OrdinaryApiEndpoint, OrdinaryApiResolution, OrdinaryApiResolutionKind,
        OrdinaryRuntimeEnvironment,
    },
    ordinary_application_dispatch::{
        OrdinaryApplicationFamily, OrdinaryApplicationSelection, select_ordinary_application,
    },
    ordinary_intake_terminal::OrdinaryTerminalError,
    ordinary_owner_admin_mutation_composition_application::{
        OrdinaryOwnerAdminMutationPorts, execute_ordinary_owner_admin_mutation_composition_terminal,
    },
    owner_admin_ordinary_dispatch::OwnerAdminDispatchInput,
    public_feature_read::PublicFeatureReadEffects,
};

/// Each source decoder supplies only its own mutation sidecar.
pub enum OrdinaryRootAdminMutationInput<'input> {
    Owner(OwnerAdminDispatchInput),
    Business(AdminBusinessDispatchInput),
    Ads(AdminTypedConfirmationBody),
    Camera(CameraDiagnosticDispatchInput<'input>),
}

/// Exactly one selected concrete port bundle borrows its authorized identity.
pub enum OrdinaryRootAdminMutationPorts<Owner, Business, Ads, Camera> {
    Owner(Owner),
    Business(Business),
    Ads(Ads),
    Camera {
        diagnostics: DevelopmentCameraDiagnostics,
        ports: Camera,
    },
}

/// Keep parser and typed input custody together on every nonselected request.
pub struct OrdinaryRootAdminMutationHandoff<'request, 'input, T> {
    pub dispatch: OrdinaryParsedDispatch<'request, T>,
    pub input: OrdinaryRootAdminMutationInput<'input>,
}

/// Select only a registered owner mutation on an existing application family.
pub fn select_root_admin_mutation_family(
    resolution: &OrdinaryApiResolution<'_, '_>,
) -> Option<OrdinaryApplicationFamily> {
    // do not reinterpret public or middleware endpoints as owner mutations
    let OrdinaryApiResolutionKind::Endpoint(OrdinaryApiEndpoint::Registered(operation)) =
        resolution.kind()
    else {
        return None;
    };
    // preserve the generated owner boundary and leave all reads to their own composition
    if operation.auth != "bearer-owner-admin"
        || !matches!(
            resolution.ingress().request().method,
            "POST" | "PUT" | "DELETE"
        )
    {
        return None;
    }
    let OrdinaryApplicationSelection::Route(selected) = select_ordinary_application(resolution)
    else {
        return None;
    };
    match selected.family() {
        family @ (OrdinaryApplicationFamily::OwnerAdmin
        | OrdinaryApplicationFamily::AdminBusiness
        | OrdinaryApplicationFamily::Ads
        | OrdinaryApplicationFamily::CameraDiagnostic) => Some(family),
        _ => None,
    }
}

/// Preserve wire and output failures when lifting the document-specific error type.
fn lift_error<E, R>(error: OrdinaryTerminalError<E>) -> OrdinaryTerminalError<E, R> {
    match error {
        OrdinaryTerminalError::Wire(error) => OrdinaryTerminalError::Wire(error),
        OrdinaryTerminalError::Output(error) => OrdinaryTerminalError::Output(error),
        OrdinaryTerminalError::Route(never) => match never {},
    }
}

/// Execute exactly one selected existing owner mutation, with no cross-family replay.
#[expect(
    clippy::type_complexity,
    reason = "four concrete mutation port bundles keep one selected static effect owner without type erasure"
)]
pub async fn execute_ordinary_root_admin_mutation_terminal<
    'request,
    'input,
    'ports,
    'identity,
    'rate,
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
    BC,
    BN,
    BD,
    BL,
    AC,
    AR,
    CA,
    CD,
    CC,
    CE,
    S,
    O,
>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    input: OrdinaryRootAdminMutationInput<'input>,
    ports: OrdinaryRootAdminMutationPorts<
        OrdinaryOwnerAdminMutationPorts<'ports, 'identity, F, L, I, P, TS, C, D, B, A, U, E, OS, S>,
        OrdinaryAdminBusinessMutationPorts<'ports, 'identity, BC, BN, BD, BL, S>,
        OrdinaryAdminAdsMutationPorts<'ports, 'identity, AC, AR, S>,
        OrdinaryAdminCameraMutationPorts<'ports, 'identity, 'rate, CA, CD, CC, CE, S>,
    >,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<
    Option<OrdinaryRootAdminMutationHandoff<'request, 'input, T>>,
    OrdinaryTerminalError<O::Error, CameraDiagnosticDocumentMutationRouteError<CD::MutationError>>,
>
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
    BC: AdminContentPolicyEffects,
    BN: AdminNotificationPolicyEffects,
    BD: AdminNotificationSendEffects,
    BL: AdminLeaderboardModerationEffects,
    AC: AdminAdConfigurationEffects,
    AR: AdminAdCampaignRoutesEffects,
    CA: CameraAiMutationEffects,
    CD: CameraDiagnosticDocumentMutationEffects,
    CC: CameraCaptureMutationEffects,
    CE: CameraDetectCurrentEffects,
    S: FnMut() -> WsfStatus,
    O: BufferedResponseSink,
{
    // leave held parser outcomes untouched before examining decoded input
    let OrdinaryParsedDispatch::Admitted(request) = &dispatch else {
        return Ok(Some(OrdinaryRootAdminMutationHandoff { dispatch, input }));
    };
    let family = select_root_admin_mutation_family(&request.resolution(environment));

    // transfer custody only if the generated family, decoder and port owner all agree
    match (family, input, ports) {
        (
            Some(OrdinaryApplicationFamily::OwnerAdmin),
            OrdinaryRootAdminMutationInput::Owner(input),
            OrdinaryRootAdminMutationPorts::Owner(ports),
        ) => execute_ordinary_owner_admin_mutation_composition_terminal(
            dispatch,
            environment,
            input,
            ports,
            freshness,
            output,
        )
        .await
        .map_err(lift_error)
        .map(|handoff| {
            handoff.map(|handoff| OrdinaryRootAdminMutationHandoff {
                dispatch: handoff.dispatch,
                input: OrdinaryRootAdminMutationInput::Owner(handoff.input),
            })
        }),
        (
            Some(OrdinaryApplicationFamily::AdminBusiness),
            OrdinaryRootAdminMutationInput::Business(input),
            OrdinaryRootAdminMutationPorts::Business(ports),
        ) => execute_ordinary_admin_business_mutation_composition_terminal(
            dispatch,
            environment,
            input,
            ports,
            freshness,
            output,
        )
        .await
        .map_err(lift_error)
        .map(|handoff| {
            handoff.map(|handoff| OrdinaryRootAdminMutationHandoff {
                dispatch: handoff.dispatch,
                input: OrdinaryRootAdminMutationInput::Business(handoff.input),
            })
        }),
        (
            Some(OrdinaryApplicationFamily::Ads),
            OrdinaryRootAdminMutationInput::Ads(body),
            OrdinaryRootAdminMutationPorts::Ads(ports),
        ) => execute_ordinary_admin_ads_mutation_composition_terminal(
            dispatch,
            environment,
            body,
            ports,
            freshness,
            output,
        )
        .await
        .map_err(lift_error)
        .map(|handoff| {
            handoff.map(|handoff| OrdinaryRootAdminMutationHandoff {
                dispatch: handoff.dispatch,
                input: OrdinaryRootAdminMutationInput::Ads(handoff.body),
            })
        }),
        (
            Some(OrdinaryApplicationFamily::CameraDiagnostic),
            OrdinaryRootAdminMutationInput::Camera(input),
            OrdinaryRootAdminMutationPorts::Camera { diagnostics, ports },
        ) => execute_ordinary_admin_camera_mutation_composition_terminal(
            dispatch,
            environment,
            diagnostics,
            input,
            ports,
            freshness,
            output,
        )
        .await
        .map(|handoff| {
            handoff.map(|handoff| OrdinaryRootAdminMutationHandoff {
                dispatch: handoff.dispatch,
                input: OrdinaryRootAdminMutationInput::Camera(handoff.input),
            })
        }),
        (_, input, _) => Ok(Some(OrdinaryRootAdminMutationHandoff { dispatch, input })),
    }
}

#[cfg(test)]
#[path = "ordinary_root_admin_mutation_application_tests.rs"]
mod tests;
