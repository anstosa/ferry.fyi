//! Typed public SSR camera-frame projection with explicit property-order custody.

use super::snapshot_scalars::{js_number_text, push_json_string};
use crate::contract::{
    CameraFrameStatusEnvelope, PublicSsrCameraFrameStatus, PublicSsrCameraFrameStatusEnvelope,
    PublicSsrCameraFrameStatusStatus,
};
use std::collections::BTreeMap;

/// Pair the canonical envelope with the insertion order lost by its `BTreeMap`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraFramesProjectionInput<'a> {
    pub envelope: &'a CameraFrameStatusEnvelope,
    pub ordered_frame_ids: &'a [&'a str],
}

/// Keep the generated public DTO attached to its ECMAScript property order.
#[derive(Clone, Debug, PartialEq)]
pub struct ProjectedCameraFrames {
    envelope: PublicSsrCameraFrameStatusEnvelope,
    frame_order: Vec<String>,
}

impl ProjectedCameraFrames {
    /// Borrow the canonical generated public envelope.
    pub const fn envelope(&self) -> &PublicSsrCameraFrameStatusEnvelope {
        &self.envelope
    }

    /// Release the canonical generated public envelope after serialization custody ends.
    pub fn into_envelope(self) -> PublicSsrCameraFrameStatusEnvelope {
        self.envelope
    }

    /// Borrow the exact `Object.keys` order retained for frame serialization.
    pub fn frame_order(&self) -> &[String] {
        &self.frame_order
    }
}

/// Reject invalid public values, ordering-custody drift or formatter failure.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CameraFramesProjectionError {
    DuplicateFrameKey,
    FrameCountMismatch,
    MissingFrame,
    NonFiniteNumber,
    NumberFormatting,
    ProjectionInvariant,
}

/// Project the generated private frame rows without carrying their error text.
pub fn project_camera_frames(
    input: CameraFramesProjectionInput<'_>,
) -> Result<ProjectedCameraFrames, CameraFramesProjectionError> {
    // the public validator requires a finite source timestamp when it is present
    if input
        .envelope
        .source_updated_at
        .is_some_and(|value| !value.is_finite())
    {
        return Err(CameraFramesProjectionError::NonFiniteNumber);
    }
    let mut frames = BTreeMap::new();
    let mut integer_keys = Vec::new();
    let mut string_keys = Vec::new();
    // preserve adapter order for non-index keys while collecting numeric indices
    for id in input.ordered_frame_ids {
        // one object property cannot enumerate twice
        if frames.contains_key(*id) {
            return Err(CameraFramesProjectionError::DuplicateFrameKey);
        }
        // resolve each ordered key through the authoritative generated envelope
        let Some(frame) = input.envelope.frames.get(*id) else {
            return Err(CameraFramesProjectionError::MissingFrame);
        };
        // required and nullable numeric frame fields must satisfy the public validator
        if !frame.checked_at.is_finite()
            || frame
                .frame_updated_at
                .is_some_and(|value| !value.is_finite())
        {
            return Err(CameraFramesProjectionError::NonFiniteNumber);
        }
        let status = match frame.error.as_deref() {
            Some(error) if !error.is_empty() => PublicSsrCameraFrameStatusStatus::Unavailable,
            Some(_) | None => PublicSsrCameraFrameStatusStatus::Available,
        };
        frames.insert(
            (*id).to_owned(),
            PublicSsrCameraFrameStatus {
                camera_id: frame.camera_id.clone(),
                checked_at: frame.checked_at,
                frame_token: frame.frame_token.clone(),
                frame_updated_at: frame.frame_updated_at,
                image_url: frame.image_url.clone(),
                is_stale: frame.is_stale,
                status,
            },
        );
        // ECMAScript enumerates canonical array-index keys before other properties
        if let Some(index) = array_index(id) {
            integer_keys.push((index, (*id).to_owned()));
        } else {
            string_keys.push((*id).to_owned());
        }
    }
    // missing adapter entries would silently discard canonical source rows
    if frames.len() != input.envelope.frames.len() {
        return Err(CameraFramesProjectionError::FrameCountMismatch);
    }
    integer_keys.sort_by_key(|(index, _)| *index);
    let frame_order = integer_keys
        .into_iter()
        .map(|(_, key)| key)
        .chain(string_keys)
        .collect();
    Ok(ProjectedCameraFrames {
        envelope: PublicSsrCameraFrameStatusEnvelope {
            frames,
            source_updated_at: input.envelope.source_updated_at,
        },
        frame_order,
    })
}

/// Serialize one projected envelope in current TypeScript insertion order.
pub fn projected_camera_frames_json(
    projected: &ProjectedCameraFrames,
) -> Result<Vec<u8>, CameraFramesProjectionError> {
    let mut output = Vec::new();
    write_projected_camera_frames(&mut output, projected)?;
    Ok(output)
}

/// Append atomically so serialization failure leaves the containing snapshot unchanged.
pub fn push_projected_camera_frames(
    output: &mut Vec<u8>,
    projected: &ProjectedCameraFrames,
) -> Result<(), CameraFramesProjectionError> {
    let mut encoded = Vec::new();
    write_projected_camera_frames(&mut encoded, projected)?;
    output.extend_from_slice(&encoded);
    Ok(())
}

/// Write one already-isolated projected envelope.
fn write_projected_camera_frames(
    output: &mut Vec<u8>,
    projected: &ProjectedCameraFrames,
) -> Result<(), CameraFramesProjectionError> {
    output.extend_from_slice(br#"{"frames":{"#);
    // retain ECMAScript array-index ordering and adapter insertion order
    for (position, key) in projected.frame_order.iter().enumerate() {
        // delimit frame properties after the first item
        if position > 0 {
            output.push(b',');
        }
        // projection admission guarantees every retained key still has one public row
        let Some(frame) = projected.envelope.frames.get(key) else {
            return Err(CameraFramesProjectionError::ProjectionInvariant);
        };
        push_json_string(output, key);
        output.extend_from_slice(br#":{"cameraId":"#);
        push_json_string(output, &frame.camera_id);
        output.extend_from_slice(br#","checkedAt":"#);
        push_json_number(output, frame.checked_at)?;
        output.extend_from_slice(br#","frameToken":"#);
        push_nullable_string(output, frame.frame_token.as_deref());
        output.extend_from_slice(br#","frameUpdatedAt":"#);
        push_nullable_number(output, frame.frame_updated_at)?;
        output.extend_from_slice(br#","imageUrl":"#);
        push_json_string(output, &frame.image_url);
        output.extend_from_slice(br#","isStale":"#);
        push_bool(output, frame.is_stale);
        output.extend_from_slice(br#","status":"#);
        push_json_string(output, frame.status.as_str());
        output.push(b'}');
    }
    output.extend_from_slice(br#"},"sourceUpdatedAt":"#);
    push_nullable_number(output, projected.envelope.source_updated_at)?;
    output.push(b'}');
    Ok(())
}

/// Parse exactly the ECMAScript array-index property-name range.
fn array_index(key: &str) -> Option<u32> {
    let bytes = key.as_bytes();
    // reject empty, nondecimal and noncanonical leading-zero spellings
    if bytes.is_empty()
        || (bytes.len() > 1 && bytes[0] == b'0')
        || bytes.iter().any(|byte| !byte.is_ascii_digit())
    {
        return None;
    }
    let mut value = 0_u32;
    // accumulate only values representable by the JavaScript uint32 conversion
    for byte in bytes {
        value = value
            .checked_mul(10)?
            .checked_add(u32::from(*byte - b'0'))?;
    }
    // 2^32 - 1 is the sentinel excluded from array-index property names
    (value != u32::MAX).then_some(value)
}

/// Append one boolean literal.
fn push_bool(output: &mut Vec<u8>, value: bool) {
    output.extend_from_slice(if value { b"true" } else { b"false" });
}

/// Append one finite number after public-validator admission.
fn push_json_number(output: &mut Vec<u8>, value: f64) -> Result<(), CameraFramesProjectionError> {
    // nonfinite source values must not roundtrip through JSON null
    if !value.is_finite() {
        return Err(CameraFramesProjectionError::NonFiniteNumber);
    }
    let text = js_number_text::number_to_string(value)
        .map_err(|_| CameraFramesProjectionError::NumberFormatting)?;
    output.extend_from_slice(text.as_str().as_bytes());
    Ok(())
}

/// Append one required nullable number.
fn push_nullable_number(
    output: &mut Vec<u8>,
    value: Option<f64>,
) -> Result<(), CameraFramesProjectionError> {
    // null and numeric zero remain distinct
    match value {
        Some(value) => push_json_number(output, value)?,
        None => output.extend_from_slice(b"null"),
    }
    Ok(())
}

/// Append one required nullable string.
fn push_nullable_string(output: &mut Vec<u8>, value: Option<&str>) {
    // null and the empty string remain distinct
    match value {
        Some(value) => push_json_string(output, value),
        None => output.extend_from_slice(b"null"),
    }
}

#[cfg(test)]
mod internal_tests {
    use super::*;

    /// A defensive serialization failure never exposes partially appended JSON.
    #[test]
    fn append_is_atomic_on_projection_invariant_failure() {
        let projected = ProjectedCameraFrames {
            envelope: PublicSsrCameraFrameStatusEnvelope {
                frames: BTreeMap::new(),
                source_updated_at: None,
            },
            frame_order: vec!["missing".to_owned()],
        };
        let mut output = b"unchanged".to_vec();
        assert_eq!(
            push_projected_camera_frames(&mut output, &projected),
            Err(CameraFramesProjectionError::ProjectionInvariant)
        );
        assert_eq!(output, b"unchanged");
    }
}
