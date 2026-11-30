//! Compose the development-only owner camera mutations under one admitted request boundary.
//!
//! The existing route owners remain responsible for authorization, confirmation, route-local
//! budgets, service effects and exact output. An unselected sidecar is never consumed.

use crate::{
    contract::WsfStatus,
    http::{
        application_auth::AuthorizedUser, application_owner::OwnerAuthorizer,
        buffered_response_writer::BufferedResponseSink,
        camera_diagnostic_rate::CameraDiagnosticRateLimits, freshness::Freshness,
        ordinary_request_body::OrdinaryParsedDispatch,
    },
};

use super::{
    camera_ai_mutation::{CameraAiMutationAdmission, CameraAiMutationEffects},
    camera_capture_mutation::{CameraCaptureMutationEffects, CameraCaptureRateInput},
    camera_detect_current::{CameraDetectCurrentEffects, CameraDetectCurrentRateInput},
    camera_diagnostic_dispatch::CameraDiagnosticDispatchInput,
    camera_diagnostic_document_mutation::{
        CameraDiagnosticDocumentMutationEffects, CameraDiagnosticRateInput,
    },
    camera_diagnostic_document_mutation_wire::CameraDiagnosticDocumentMutationRouteError,
    camera_diagnostic_reads::DevelopmentCameraDiagnostics,
    ordinary_api_dispatch::{
        OrdinaryApiEndpoint, OrdinaryApiResolutionKind, OrdinaryRuntimeEnvironment,
    },
    ordinary_camera_ai_mutation_application::{
        OrdinaryCameraAiMutationPorts, execute_ordinary_camera_ai_mutation_terminal,
    },
    ordinary_camera_detect_current_application::{
        OrdinaryCameraDetectCurrentPorts, execute_ordinary_camera_detect_current_terminal,
    },
    ordinary_camera_diagnostic_mutation_application::{
        OrdinaryCameraDiagnosticMutationPorts, execute_ordinary_camera_diagnostic_mutation_terminal,
    },
    ordinary_intake_terminal::OrdinaryTerminalError,
};

/// Retain both parser and camera decoder ownership when no mutation was selected.
pub struct OrdinaryAdminCameraMutationHandoff<'request, 'input, T> {
    pub dispatch: OrdinaryParsedDispatch<'request, T>,
    pub input: CameraDiagnosticDispatchInput<'input>,
}

/// Keep each existing owner-debug limiter and service port independently borrowed.
pub struct OrdinaryAdminCameraMutationPorts<'ports, 'identity, 'rate, A, D, C, E, S> {
    pub authorizer: &'ports OwnerAuthorizer,
    pub user: &'ports AuthorizedUser<'identity>,
    pub limits: &'ports CameraDiagnosticRateLimits,
    pub ai_admission: CameraAiMutationAdmission<'rate>,
    pub document_rate: CameraDiagnosticRateInput,
    pub capture_rate: CameraCaptureRateInput,
    pub detect_rate: CameraDetectCurrentRateInput,
    pub ai_effects: &'ports A,
    pub document_effects: &'ports D,
    pub capture_effects: &'ports C,
    pub detect_effects: &'ports E,
    pub status: &'ports mut S,
}

/// Retain the document route's additional error type across the other terminal owners.
fn lift_terminal_error<E, R>(error: OrdinaryTerminalError<E>) -> OrdinaryTerminalError<E, R> {
    match error {
        OrdinaryTerminalError::Wire(error) => OrdinaryTerminalError::Wire(error),
        OrdinaryTerminalError::Output(error) => OrdinaryTerminalError::Output(error),
        OrdinaryTerminalError::Route(never) => match never {},
    }
}

/// Execute at most one exact owner camera mutation.
pub async fn execute_ordinary_admin_camera_mutation_composition_terminal<
    'request,
    'input,
    T,
    A,
    D,
    C,
    E,
    S,
    O,
>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    diagnostics: DevelopmentCameraDiagnostics,
    input: CameraDiagnosticDispatchInput<'input>,
    ports: OrdinaryAdminCameraMutationPorts<'_, '_, '_, A, D, C, E, S>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<
    Option<OrdinaryAdminCameraMutationHandoff<'request, 'input, T>>,
    OrdinaryTerminalError<O::Error, CameraDiagnosticDocumentMutationRouteError<D::MutationError>>,
>
where
    A: CameraAiMutationEffects,
    D: CameraDiagnosticDocumentMutationEffects,
    C: CameraCaptureMutationEffects,
    E: CameraDetectCurrentEffects,
    S: FnMut() -> WsfStatus,
    O: BufferedResponseSink,
{
    // only an admitted registered mutation proceeds to the development owner
    let OrdinaryParsedDispatch::Admitted(request) = &dispatch else {
        return Ok(Some(OrdinaryAdminCameraMutationHandoff { dispatch, input }));
    };
    let resolution = request.resolution(environment);
    let OrdinaryApiResolutionKind::Endpoint(OrdinaryApiEndpoint::Registered(operation)) =
        resolution.kind()
    else {
        return Ok(Some(OrdinaryAdminCameraMutationHandoff { dispatch, input }));
    };
    // leave camera reads and every other method with their original owner
    if !matches!(resolution.ingress().request().method, "POST" | "DELETE") {
        return Ok(Some(OrdinaryAdminCameraMutationHandoff { dispatch, input }));
    }
    let OrdinaryAdminCameraMutationPorts {
        authorizer,
        user,
        limits,
        ai_admission,
        document_rate,
        capture_rate,
        detect_rate,
        ai_effects,
        document_effects,
        capture_effects,
        detect_effects,
        status,
    } = ports;
    // select the relevant subtree before invoking the exact mutation selector
    match operation.surface {
        "api-admin-camera-ai" => execute_ordinary_camera_ai_mutation_terminal(
            dispatch,
            environment,
            diagnostics,
            input,
            OrdinaryCameraAiMutationPorts {
                authorizer,
                user,
                admission: ai_admission,
                status,
                effects: ai_effects,
            },
            freshness,
            output,
        )
        .await
        .map_err(lift_terminal_error)
        .map(|handoff| {
            handoff.map(|handoff| OrdinaryAdminCameraMutationHandoff {
                dispatch: handoff.dispatch,
                input: handoff.input,
            })
        }),
        "api-admin-camera-debug" => {
            // a selected document or capture operation cannot fall through to detection
            let Some(handoff) = execute_ordinary_camera_diagnostic_mutation_terminal(
                dispatch,
                environment,
                diagnostics,
                input,
                OrdinaryCameraDiagnosticMutationPorts {
                    authorizer,
                    user,
                    limits,
                    document_rate,
                    capture_rate,
                    document_effects,
                    capture_effects,
                    status: &mut *status,
                },
                freshness,
                output,
            )
            .await?
            else {
                return Ok(None);
            };
            execute_ordinary_camera_detect_current_terminal(
                handoff.dispatch,
                environment,
                diagnostics,
                handoff.input,
                OrdinaryCameraDetectCurrentPorts {
                    authorizer,
                    user,
                    limits,
                    rate: detect_rate,
                    effects: detect_effects,
                    status,
                },
                freshness,
                output,
            )
            .await
            .map_err(lift_terminal_error)
            .map(|handoff| {
                handoff.map(|handoff| OrdinaryAdminCameraMutationHandoff {
                    dispatch: handoff.dispatch,
                    input: handoff.input,
                })
            })
        }
        _ => Ok(Some(OrdinaryAdminCameraMutationHandoff { dispatch, input })),
    }
}
