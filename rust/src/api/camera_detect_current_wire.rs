//! Exact raw JSON wire adapter for the owner camera debugger detector route.

use crate::{
    contract::WsfStatus,
    http::{
        buffered_response::{BufferedPlan, BufferedResponse, plan_buffered},
        freshness::{Freshness, ResponseEntity},
        http_entity_digest::legacy_entity_tag_digest,
    },
};

use super::{
    camera_detect_current::{
        CameraDetectCurrentBody, CameraDetectCurrentMetadata, CameraDetectCurrentResponse,
        CameraDetectorMask,
    },
    camera_diagnostic_document_mutation::CameraDiagnosticJsonValue,
    public_read_wire::write_wsf_status,
    public_schedule_json::{ScheduleJsonWriter, ScheduleWireError},
};

/// Complete representation plus its preselected no-store metadata.
pub struct CameraDetectCurrentWireResponse {
    pub metadata: CameraDetectCurrentMetadata,
    representation: Vec<u8>,
    buffered: bool,
}

impl CameraDetectCurrentWireResponse {
    /// Lend every selected representation byte.
    pub fn representation(&self) -> &[u8] {
        &self.representation
    }

    /// Finalize only the ordinary outer owner error through the buffered sender.
    pub fn buffered_plan<'body, 'request>(
        &'body self,
        freshness: Freshness<'request>,
    ) -> Option<BufferedPlan<'body, 'request>> {
        self.buffered.then(|| {
            plan_buffered(
                BufferedResponse {
                    method: "POST",
                    status: self.metadata.status,
                    body: Some(&self.representation),
                    entity: ResponseEntity::default(),
                    freshness,
                    transfer_encoding_present: false,
                    generate_strong_etag: true,
                },
                legacy_entity_tag_digest,
            )
        })
    }
}

/// Serialize detector JSON and fixed raw errors with one terminal newline.
pub fn encode_camera_detect_current(
    response: CameraDetectCurrentResponse,
) -> Result<CameraDetectCurrentWireResponse, ScheduleWireError> {
    let mut writer = ScheduleJsonWriter::new();
    let buffered = match response.body {
        CameraDetectCurrentBody::Detector(value) => {
            write_json(&mut writer, &value)?;
            false
        }
        CameraDetectCurrentBody::Error(error) => {
            writer.object(|object| object.string("error", error))?;
            false
        }
        CameraDetectCurrentBody::OwnerError { error, wsf_status } => {
            write_owner_error(&mut writer, error, wsf_status)?;
            true
        }
    };
    let mut representation = writer.finish();
    // sendRawJson adds one newline; the parent owner middleware uses the ordinary sender
    if !buffered {
        representation.push(b'\n');
    }
    Ok(CameraDetectCurrentWireResponse {
        metadata: response.metadata,
        representation,
        buffered,
    })
}

/// Encode only the two selected mask values in the detector header's exact source order.
pub fn encode_camera_detector_mask(
    mask: CameraDetectorMask<'_>,
) -> Result<Vec<u8>, ScheduleWireError> {
    let empty = CameraDiagnosticJsonValue::Array(vec![]);
    let mut writer = ScheduleJsonWriter::new();
    writer.object(|object| {
        object.field("allowedAreas", |writer| {
            write_json(writer, mask.allowed_areas.unwrap_or(&empty))
        })?;
        object.field("excludedAreas", |writer| {
            write_json(writer, mask.excluded_areas.unwrap_or(&empty))
        })
    })?;
    Ok(writer.finish())
}

/// Reproduce `JSON.stringify` for the already-decoded supported JSON value set.
fn write_json(
    writer: &mut ScheduleJsonWriter,
    value: &CameraDiagnosticJsonValue,
) -> Result<(), ScheduleWireError> {
    match value {
        CameraDiagnosticJsonValue::Null => writer.null(),
        CameraDiagnosticJsonValue::Bool(value) => writer.boolean(*value),
        CameraDiagnosticJsonValue::Number(value) => writer.number(*value),
        CameraDiagnosticJsonValue::String(value) => writer.string(value),
        CameraDiagnosticJsonValue::Array(values) => writer.array(values, write_json),
        CameraDiagnosticJsonValue::Object(entries) => writer.object(|object| {
            // decoded objects retain effective ECMAScript own-key order
            for (key, value) in entries {
                object.field(key, |writer| write_json(writer, value))?;
            }
            Ok(())
        }),
    }
}

/// Encode only the outer owner error in the canonical ordinary API field order.
fn write_owner_error(
    writer: &mut ScheduleJsonWriter,
    error: &str,
    wsf_status: WsfStatus,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.field("wsfStatus", |writer| write_wsf_status(writer, wsf_status))?;
        object.field("body", |writer| {
            writer.object(|object| object.string("error", error))
        })
    })
}

#[cfg(test)]
#[path = "camera_detect_current_wire_tests.rs"]
mod tests;
