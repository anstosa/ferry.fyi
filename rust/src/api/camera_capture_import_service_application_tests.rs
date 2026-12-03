use super::*;

/// Preserve both physical failure classes without wrapping or fallback substitution.
#[test]
fn physical_failures_retain_their_typed_class() {
    // physical failure class pass
    for failure in [
        CameraCaptureFailure::Error("physical failure".into()),
        CameraCaptureFailure::NonError,
    ] {
        assert_eq!(
            import_failure(CameraCaptureImportError::Effect(failure.clone())),
            failure
        );
    }
}

/// Translate every source-authored native guard to its exact current Error text.
#[test]
fn native_guards_use_exact_source_errors() {
    assert_eq!(
        import_failure(CameraCaptureImportError::TerminalRunRequired),
        CameraCaptureFailure::Error("Stop the capture run before adding frames to labeling".into())
    );
    assert_eq!(
        import_failure(CameraCaptureImportError::BenchmarkManifestUnavailable),
        CameraCaptureFailure::Error("Benchmark manifest is unavailable".into())
    );
    assert_eq!(
        import_failure(CameraCaptureImportError::InvalidBenchmarkFrame),
        CameraCaptureFailure::Error("Cannot read properties of null (reading 'cameraId')".into())
    );
}

/// Keep an internal formatter-contract failure in the Error class, never NonError fallback.
#[test]
fn formatter_contract_failure_is_explicit() {
    assert_eq!(
        import_failure(CameraCaptureImportError::ScalarProjection),
        CameraCaptureFailure::Error("Capture import scalar projection failed".into())
    );
}

/// Preserve the existing controller's numeric success representation.
#[test]
fn imported_count_uses_controller_number_shape() {
    assert_eq!(imported_frame_count(0), 0.0);
    assert_eq!(imported_frame_count(17), 17.0);
}
