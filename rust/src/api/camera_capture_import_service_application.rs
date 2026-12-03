//! Bind the native capture import service to the existing lifecycle controller port.

use super::{
    camera_capture_import_service::{
        CameraCaptureImportEffects as NativeCameraCaptureImportEffects, CameraCaptureImportError,
        import_camera_capture_run,
    },
    camera_capture_lifecycle_service::CameraCaptureImportEffects,
    camera_capture_mutation::CameraCaptureFailure,
};

/// One native import owner backed by retained repository effects.
pub struct CameraCaptureImportApplication<'a, E> {
    pub effects: &'a E,
}

impl<E> CameraCaptureImportEffects for CameraCaptureImportApplication<'_, E>
where
    E: NativeCameraCaptureImportEffects<Error = CameraCaptureFailure> + Sync,
{
    /// Execute the actual native import and preserve the controller's typed failure contract.
    async fn import_capture<'effect>(
        &'effect self,
        session_id: &'effect str,
    ) -> Result<f64, CameraCaptureFailure> {
        import_camera_capture_run(self.effects, session_id)
            .await
            .map(imported_frame_count)
            .map_err(import_failure)
    }
}

/// Convert the bounded record count to the controller's existing JavaScript-number shape.
fn imported_frame_count(count: usize) -> f64 {
    count as f64
}

/// Translate native guards while retaining the physical owner's original failure class.
fn import_failure(error: CameraCaptureImportError<CameraCaptureFailure>) -> CameraCaptureFailure {
    match error {
        CameraCaptureImportError::Effect(error) => error,
        CameraCaptureImportError::TerminalRunRequired => CameraCaptureFailure::Error(
            "Stop the capture run before adding frames to labeling".into(),
        ),
        CameraCaptureImportError::BenchmarkManifestUnavailable => {
            CameraCaptureFailure::Error("Benchmark manifest is unavailable".into())
        }
        CameraCaptureImportError::InvalidBenchmarkFrame => CameraCaptureFailure::Error(
            "Cannot read properties of null (reading 'cameraId')".into(),
        ),
        // the number formatter handles infinities, so only its internal contract can reach this
        CameraCaptureImportError::ScalarProjection => {
            CameraCaptureFailure::Error("Capture import scalar projection failed".into())
        }
    }
}

#[cfg(test)]
#[path = "camera_capture_import_service_application_tests.rs"]
mod tests;
