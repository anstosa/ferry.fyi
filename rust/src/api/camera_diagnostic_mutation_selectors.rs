//! Select consuming camera diagnostic mutations before transferring decoded input custody.
//!
//! This child module can construct the existing private route owner. Every nonmatch returns the
//! complete decoded sidecar so another camera application or the common decoder can retain it.

use super::*;

/// Select only the exact development owner-debug detect-current registration.
pub(in super::super) fn select_owner_camera_detect_current<'request>(
    resolution: &OrdinaryApiResolution<'_, '_>,
    environment: DevelopmentCameraDiagnostics,
    input: CameraDiagnosticDispatchInput<'request>,
) -> Result<OwnerCameraDetectCurrentRoute, CameraDiagnosticDispatchInput<'request>> {
    // require one canonical registered endpoint before moving decoded input
    let operation = match resolution.kind() {
        OrdinaryApiResolutionKind::Endpoint(OrdinaryApiEndpoint::Registered(operation)) => {
            operation
        }
        _ => return Err(input),
    };
    // retain the exact development owner-debug registration and its installed post method
    if operation.environment
        != crate::contract::generated_backend_operations::BackendRuntimeEnvironment::Development
        || operation.surface != "api-admin-camera-debug"
        || operation.id != DETECT_CURRENT
        || resolution.ingress().request().method != "POST"
    {
        return Err(input);
    }
    // complete canonical parameter decoding before moving typed body custody
    match resolution.decode_parameters() {
        Ok(_) => {}
        Err(_) => return Err(input),
    }
    // transfer only the diagnostic-json profile selected by the common decoder
    let body = match input {
        CameraDiagnosticDispatchInput {
            body: CameraDiagnosticDispatchBody::DiagnosticJson(body),
            ..
        } => body,
        input => return Err(input),
    };
    Ok(OwnerCameraDetectCurrentRoute {
        operation,
        environment,
        body,
    })
}
