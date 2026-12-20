//! Select existing camera mutations before transferring typed input custody.
//!
//! These selectors reuse the camera route structs and request variants from the parent dispatcher.
//! Every mismatch returns the complete body/query input instead of assigning it to the wrong
//! application boundary.

use crate::contract::generated_backend_operations::BackendRuntimeEnvironment;

use super::*;

enum CameraAiMutationSelection {
    CropPreview,
    StartRun,
    Reset,
}

enum CameraDiagnosticMutationSelection {
    SaveAnnotations,
    SaveBenchmarkLabels,
    StartCapture,
    StopCapture(String),
    ImportCapture(String),
    DeleteCapture(String),
}

/// One selected document or capture route whose existing handler now owns its typed input.
pub(in super::super) enum CameraDiagnosticExistingMutationRoute {
    Document(OwnerCameraDocumentMutationRoute),
    Capture(OwnerCameraCaptureMutationRoute),
}

/// Select only crop preview, run start, and reset after exact route and profile checks.
pub(in super::super) fn select_camera_ai_mutation<'request>(
    resolution: &OrdinaryApiResolution<'_, '_>,
    environment: DevelopmentCameraDiagnostics,
    input: CameraDiagnosticDispatchInput<'request>,
) -> Result<OwnerCameraAiMutationRoute, CameraDiagnosticDispatchInput<'request>> {
    let Some(operation) = registered_camera_mutation(resolution, "api-admin-camera-ai") else {
        return Err(input);
    };
    let method = resolution.ingress().request().method;
    // bind one exact generated AI operation and method before moving body custody
    let selection = match (operation.id, method) {
        (AI_CROP_PREVIEW, "POST") => CameraAiMutationSelection::CropPreview,
        (AI_START_RUN, "POST") => CameraAiMutationSelection::StartRun,
        (AI_RESET, "POST") => CameraAiMutationSelection::Reset,
        _ => return Err(input),
    };
    // finish canonical path decoding even though these three routes have no parameters
    match resolution.decode_parameters() {
        Ok(_) => {}
        Err(_) => return Err(input),
    }
    // transfer only the exact decoded profile consumed by the selected existing handler
    let request = match selection {
        CameraAiMutationSelection::CropPreview => {
            CameraAiMutationRequest::CropPreview(admin_confirmation_input(input)?)
        }
        CameraAiMutationSelection::StartRun => start_run_input(input)?,
        CameraAiMutationSelection::Reset => {
            CameraAiMutationRequest::Reset(admin_confirmation_input(input)?)
        }
    };
    Ok(OwnerCameraAiMutationRoute {
        operation,
        environment,
        request,
    })
}

/// preserve bodyless compatibility while decoding only the exact selected-camera object.
fn start_run_input<'request>(
    input: CameraDiagnosticDispatchInput<'request>,
) -> Result<CameraAiMutationRequest, CameraDiagnosticDispatchInput<'request>> {
    match input {
        CameraDiagnosticDispatchInput {
            body: CameraDiagnosticDispatchBody::None,
            ..
        } => Ok(CameraAiMutationRequest::StartRun),
        CameraDiagnosticDispatchInput {
            body: CameraDiagnosticDispatchBody::AdminConfirmation(body),
            ..
        } => Ok(decode_camera_ai_start_body(body)),
        CameraDiagnosticDispatchInput {
            body: CameraDiagnosticDispatchBody::DiagnosticJson(body),
            ..
        } => Ok(decode_camera_ai_start_json(body)),
    }
}

/// Select only existing document and capture mutations after exact route and profile checks.
pub(in super::super) fn select_camera_diagnostic_mutation<'request>(
    resolution: &OrdinaryApiResolution<'_, '_>,
    environment: DevelopmentCameraDiagnostics,
    input: CameraDiagnosticDispatchInput<'request>,
) -> Result<CameraDiagnosticExistingMutationRoute, CameraDiagnosticDispatchInput<'request>> {
    let Some(operation) = registered_camera_mutation(resolution, "api-admin-camera-debug") else {
        return Err(input);
    };
    let method = resolution.ingress().request().method;
    // decode the registered route before any typed body or query value can move
    let parameters = match resolution.decode_parameters() {
        Ok(parameters) => parameters,
        Err(_) => return Err(input),
    };
    // bind the exact mutation identity and required opaque parameters before input custody moves
    let selection = match (operation.id, method) {
        (SAVE_ANNOTATIONS, "POST") => CameraDiagnosticMutationSelection::SaveAnnotations,
        (SAVE_LABELS, "POST") => CameraDiagnosticMutationSelection::SaveBenchmarkLabels,
        (START_CAPTURE, "POST") => CameraDiagnosticMutationSelection::StartCapture,
        (STOP_CAPTURE, "POST") => {
            let Some(session_id) = decoded_camera_parameter(&parameters, "sessionId") else {
                return Err(input);
            };
            CameraDiagnosticMutationSelection::StopCapture(session_id)
        }
        (IMPORT_CAPTURE, "POST") => {
            let Some(session_id) = decoded_camera_parameter(&parameters, "sessionId") else {
                return Err(input);
            };
            CameraDiagnosticMutationSelection::ImportCapture(session_id)
        }
        (DELETE_CAPTURE, "DELETE") => {
            let Some(session_id) = decoded_camera_parameter(&parameters, "sessionId") else {
                return Err(input);
            };
            CameraDiagnosticMutationSelection::DeleteCapture(session_id)
        }
        _ => return Err(input),
    };
    // construct only the existing route owner whose exact body profile was supplied
    match selection {
        CameraDiagnosticMutationSelection::SaveAnnotations => Ok(
            CameraDiagnosticExistingMutationRoute::Document(OwnerCameraDocumentMutationRoute {
                operation,
                environment,
                kind: CameraDocumentMutationKind::Annotations,
                body: diagnostic_json_input(input)?,
            }),
        ),
        CameraDiagnosticMutationSelection::SaveBenchmarkLabels => Ok(
            CameraDiagnosticExistingMutationRoute::Document(OwnerCameraDocumentMutationRoute {
                operation,
                environment,
                kind: CameraDocumentMutationKind::BenchmarkLabels,
                body: diagnostic_json_input(input)?,
            }),
        ),
        CameraDiagnosticMutationSelection::StartCapture => Ok(
            CameraDiagnosticExistingMutationRoute::Capture(OwnerCameraCaptureMutationRoute {
                operation,
                environment,
                request: OwnedCameraCaptureMutation::Start {
                    body: diagnostic_json_input(input)?,
                },
            }),
        ),
        CameraDiagnosticMutationSelection::StopCapture(session_id) => {
            // lifecycle handlers ignore any body only after exact parameter selection
            let _ignored_input = input;
            Ok(CameraDiagnosticExistingMutationRoute::Capture(
                OwnerCameraCaptureMutationRoute {
                    operation,
                    environment,
                    request: OwnedCameraCaptureMutation::Stop { session_id },
                },
            ))
        }
        CameraDiagnosticMutationSelection::ImportCapture(session_id) => {
            // lifecycle handlers ignore any body only after exact parameter selection
            let _ignored_input = input;
            Ok(CameraDiagnosticExistingMutationRoute::Capture(
                OwnerCameraCaptureMutationRoute {
                    operation,
                    environment,
                    request: OwnedCameraCaptureMutation::Import { session_id },
                },
            ))
        }
        CameraDiagnosticMutationSelection::DeleteCapture(session_id) => {
            // lifecycle handlers ignore any body only after exact parameter selection
            let _ignored_input = input;
            Ok(CameraDiagnosticExistingMutationRoute::Capture(
                OwnerCameraCaptureMutationRoute {
                    operation,
                    environment,
                    request: OwnedCameraCaptureMutation::Delete { session_id },
                },
            ))
        }
    }
}

/// Read one exact development-only generated camera registration without consuming typed input.
fn registered_camera_mutation(
    resolution: &OrdinaryApiResolution<'_, '_>,
    surface: &str,
) -> Option<&'static BackendHttpOperation> {
    // accept only canonical generated endpoint registrations
    let operation = match resolution.kind() {
        OrdinaryApiResolutionKind::Endpoint(OrdinaryApiEndpoint::Registered(operation)) => {
            operation
        }
        _ => return None,
    };
    // preserve the exact source surface and development mount contract
    match (operation.surface == surface, operation.environment) {
        (true, BackendRuntimeEnvironment::Development) => Some(operation),
        _ => None,
    }
}

/// Copy one decoded camera route parameter while the complete typed input remains returnable.
fn decoded_camera_parameter(
    parameters: &[super::super::ordinary_api_dispatch::DecodedRouteParameter<'_>],
    name: &'static str,
) -> Option<String> {
    // copy only the already-decoded canonical component
    parameters
        .iter()
        .find(|parameter| parameter.name == name)
        .map(|parameter| parameter.value.to_string())
}

/// Move only an owner confirmation body from an exactly selected AI mutation.
fn admin_confirmation_input<'request>(
    input: CameraDiagnosticDispatchInput<'request>,
) -> Result<AdminTypedConfirmationBody, CameraDiagnosticDispatchInput<'request>> {
    // preserve the entire body/query pair for every wrong decoder profile
    match input {
        CameraDiagnosticDispatchInput {
            body: CameraDiagnosticDispatchBody::AdminConfirmation(body),
            ..
        } => Ok(body),
        input => Err(input),
    }
}

/// Move only diagnostic JSON from an exactly selected document or capture mutation.
fn diagnostic_json_input<'request>(
    input: CameraDiagnosticDispatchInput<'request>,
) -> Result<CameraDiagnosticJsonValue, CameraDiagnosticDispatchInput<'request>> {
    // preserve the entire body/query pair for every wrong decoder profile
    match input {
        CameraDiagnosticDispatchInput {
            body: CameraDiagnosticDispatchBody::DiagnosticJson(body),
            ..
        } => Ok(body),
        input => Err(input),
    }
}
