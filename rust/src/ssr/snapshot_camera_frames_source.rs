//! Assemble one projected camera-frame payload into its public SSR source envelope.

use super::{
    snapshot_camera_frames_projection::{
        CameraFramesProjectionError, CameraFramesProjectionInput, ProjectedCameraFrames,
        project_camera_frames, push_projected_camera_frames,
    },
    snapshot_scalars::{MAX_JAVASCRIPT_DATE_MILLIS, ecmascript_iso, push_json_string},
};

/// The two source outcomes emitted by the current camera loader branch.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CameraFramesSourceOutcome {
    Empty,
    Value,
}

impl CameraFramesSourceOutcome {
    /// Return the exact public source discriminator.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Empty => "empty",
            Self::Value => "value",
        }
    }
}

/// Keep the public frame payload attached to its higher source metadata.
#[derive(Clone, Debug, PartialEq)]
pub struct ProjectedCameraFramesSource {
    observed_at: String,
    outcome: CameraFramesSourceOutcome,
    source_updated_at: Option<String>,
    value: ProjectedCameraFrames,
}

impl ProjectedCameraFramesSource {
    /// Borrow the fixed request observation timestamp.
    pub fn observed_at(&self) -> &str {
        &self.observed_at
    }

    /// Return the selected source outcome.
    pub const fn outcome(&self) -> CameraFramesSourceOutcome {
        self.outcome
    }

    /// Borrow the Luxon-compatible source timestamp when it is representable.
    pub fn source_updated_at(&self) -> Option<&str> {
        self.source_updated_at.as_deref()
    }

    /// Borrow the generated public camera-frame payload.
    pub const fn value(&self) -> &ProjectedCameraFrames {
        &self.value
    }

    /// Release the generated public camera-frame payload.
    pub fn into_value(self) -> ProjectedCameraFrames {
        self.value
    }
}

/// Fail closed before an invalid source envelope reaches snapshot assembly.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CameraFramesSourceError {
    InvalidObservedAt,
    InvalidProjection(CameraFramesProjectionError),
}

impl From<CameraFramesProjectionError> for CameraFramesSourceError {
    /// Preserve the precise projection or serialization rejection.
    fn from(value: CameraFramesProjectionError) -> Self {
        Self::InvalidProjection(value)
    }
}

/// Project one canonical frame envelope and select its exact source outcome.
pub fn project_camera_frames_source(
    frames: CameraFramesProjectionInput<'_>,
    observed_at_millis: i64,
) -> Result<ProjectedCameraFramesSource, CameraFramesSourceError> {
    let observed_at =
        ecmascript_iso(observed_at_millis).ok_or(CameraFramesSourceError::InvalidObservedAt)?;
    let value = project_camera_frames(frames)?;
    // only the exact canonical empty payload receives the empty discriminator
    let outcome =
        if value.envelope().frames.is_empty() && value.envelope().source_updated_at.is_none() {
            CameraFramesSourceOutcome::Empty
        } else {
            CameraFramesSourceOutcome::Value
        };
    let source_updated_at = value.envelope().source_updated_at.and_then(seconds_to_iso);
    Ok(ProjectedCameraFramesSource {
        observed_at,
        outcome,
        source_updated_at,
        value,
    })
}

/// Serialize one complete projected source using the loader's property order.
pub fn camera_frames_source_json(
    source: &ProjectedCameraFramesSource,
) -> Result<Vec<u8>, CameraFramesSourceError> {
    let mut output = Vec::new();
    write_camera_frames_source(&mut output, source)?;
    Ok(output)
}

/// Append atomically so a defensive payload error cannot corrupt its parent object.
pub fn push_camera_frames_source(
    output: &mut Vec<u8>,
    source: &ProjectedCameraFramesSource,
) -> Result<(), CameraFramesSourceError> {
    let encoded = camera_frames_source_json(source)?;
    output.extend_from_slice(&encoded);
    Ok(())
}

/// Write one admitted source envelope into an isolated allocation.
fn write_camera_frames_source(
    output: &mut Vec<u8>,
    source: &ProjectedCameraFramesSource,
) -> Result<(), CameraFramesSourceError> {
    output.extend_from_slice(br#"{"outcome":"#);
    push_json_string(output, source.outcome.as_str());
    output.extend_from_slice(br#","observedAt":"#);
    push_json_string(output, &source.observed_at);
    output.extend_from_slice(br#","sourceUpdatedAt":"#);
    // an invalid or absent source timestamp is represented by null
    match source.source_updated_at.as_deref() {
        Some(value) => push_json_string(output, value),
        None => output.extend_from_slice(b"null"),
    }
    output.extend_from_slice(br#","value":"#);
    push_projected_camera_frames(output, &source.value)?;
    output.push(b'}');
    Ok(())
}

/// Match Luxon `fromSeconds(value).toUTC().toISO()` in the UTC server runtime.
fn seconds_to_iso(seconds: f64) -> Option<String> {
    let milliseconds = seconds * 1_000.0;
    let limit = MAX_JAVASCRIPT_DATE_MILLIS as f64;
    // Luxon returns null for nonfinite or TimeClip-out-of-range inputs
    if !milliseconds.is_finite() || milliseconds.abs() > limit {
        return None;
    }
    // JavaScript TimeClip truncates fractional milliseconds toward zero
    ecmascript_iso(milliseconds as i64)
}
