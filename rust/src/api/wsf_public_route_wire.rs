//! ordinary public-read envelopes and typed camera wire serialization

use crate::{
    contract::{
        CameraAreaOccupancy, CameraFrameStatusResponse, CameraLineDetectionResponse, WsfStatus,
    },
    http::{
        buffered_response::{BufferedPlan, BufferedResponse, plan_buffered},
        freshness::{Freshness, ResponseEntity},
        http_entity_digest::legacy_entity_tag_digest,
    },
};

use super::{
    camera_line_detection::CameraLineDetectionStatusWireOrder,
    public_read_wire::write_wsf_status,
    public_schedule_json::{ScheduleJsonObject, ScheduleJsonWriter, ScheduleWireError},
    terminals::TerminalErrorBody,
};

/// Distinguish a transmitted GET body from its implicit Express HEAD representation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfPublicReadMethod {
    Get,
    Head,
}

impl WsfPublicReadMethod {
    /// Return the exact method token consumed by the buffered sender.
    const fn token(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Head => "HEAD",
        }
    }
}

/// Sample mutable WSF status only when a route is ready to serialize a response.
pub trait WsfPublicRouteStatusPort {
    /// Read the ordinary API status object at the final response boundary.
    fn wsf_status(&mut self) -> WsfStatus;

    /// Read current core readiness only after an actual detail-cache miss.
    fn core_ready(&mut self) -> bool {
        self.wsf_status().core_ready == Some(true)
    }
}

/// Complete buffered representation plus immutable ordinary API metadata.
pub struct WsfPublicWireResponse {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: &'static str,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub x_robots_tag: Option<&'static str>,
    representation: Vec<u8>,
}

impl WsfPublicWireResponse {
    /// Lend the serialized representation even when HEAD suppresses transmission.
    pub fn representation(&self) -> &[u8] {
        &self.representation
    }

    /// Apply shared strong-ETag, content-length, freshness, and HEAD policy.
    pub fn plan_read<'body, 'request>(
        &'body self,
        method: WsfPublicReadMethod,
        freshness: Freshness<'request>,
    ) -> BufferedPlan<'body, 'request> {
        self.plan(method.token(), freshness)
    }

    /// Apply the same buffered sender without granting POST conditional-read semantics.
    pub fn plan_post<'body, 'request>(
        &'body self,
        freshness: Freshness<'request>,
    ) -> BufferedPlan<'body, 'request> {
        self.plan("POST", freshness)
    }

    /// Finalize one already-buffered ordinary API representation.
    fn plan<'body, 'request>(
        &'body self,
        method: &'static str,
        freshness: Freshness<'request>,
    ) -> BufferedPlan<'body, 'request> {
        plan_buffered(
            BufferedResponse {
                method,
                status: self.status,
                body: Some(&self.representation),
                entity: ResponseEntity {
                    etag: None,
                    last_modified_ms: None,
                },
                freshness,
                transfer_encoding_present: false,
                generate_strong_etag: true,
            },
            legacy_entity_tag_digest,
        )
    }
}

/// Serialize one actual frame envelope in retained tracker key order.
pub(super) fn encode_camera_frame_body(
    frames: &CameraFrameStatusResponse,
    ordered_camera_ids: &[String],
    source_updated_at: Option<f64>,
) -> Result<Vec<u8>, ScheduleWireError> {
    let mut writer = ScheduleJsonWriter::new();
    writer.object(|body| {
        body.field("frames", |writer| {
            writer.object(|object| {
                // exact source object keys are retained separately from the typed map
                for camera_id in ordered_camera_ids {
                    let frame = frames
                        .get(camera_id)
                        .expect("frame key order must reference one retained status");
                    object.field(camera_id, |writer| {
                        writer.object(|frame_object| {
                            frame_object.string("cameraId", &frame.camera_id)?;
                            frame_object.number("checkedAt", frame.checked_at)?;
                            nullable_string(frame_object, "error", frame.error.as_deref())?;
                            nullable_string(
                                frame_object,
                                "frameToken",
                                frame.frame_token.as_deref(),
                            )?;
                            nullable_number(
                                frame_object,
                                "frameUpdatedAt",
                                frame.frame_updated_at,
                            )?;
                            frame_object.string("imageUrl", &frame.image_url)?;
                            frame_object.boolean("isStale", frame.is_stale)
                        })
                    })?;
                }
                Ok(())
            })
        })?;
        nullable_number(body, "sourceUpdatedAt", source_updated_at)
    })?;
    Ok(writer.finish())
}

/// Serialize cached-only detection statuses while omitting QA detections.
pub(super) fn encode_camera_line_detection_body(
    detections: &CameraLineDetectionResponse,
    ordered_camera_ids: &[String],
    status_wire_orders: &std::collections::BTreeMap<String, CameraLineDetectionStatusWireOrder>,
) -> Result<Vec<u8>, ScheduleWireError> {
    let mut writer = ScheduleJsonWriter::new();
    writer.object(|entries| {
        // the actual cache preserves source insertion after numeric-key enumeration
        for camera_id in ordered_camera_ids {
            let detection = detections
                .get(camera_id)
                .expect("detection key order must reference one retained status");
            let status_wire_order = status_wire_orders
                .get(camera_id)
                .expect("detection key order must reference one retained wire order");
            entries.field(camera_id, |writer| {
                writer.object(|object| {
                    object.field("areaStates", |writer| {
                        writer.array(&detection.area_states, write_camera_area_occupancy)
                    })?;
                    object.string("cameraId", &detection.camera_id)?;
                    // retain the two source object-construction orders separately
                    match status_wire_order {
                        CameraLineDetectionStatusWireOrder::CachedSuccess => {
                            object.string("imageUrl", &detection.image_url)?;
                            object.boolean("reviewed", detection.reviewed)?;
                            object.number("checkedAt", detection.checked_at)?;
                            nullable_string(object, "error", detection.error.as_deref())
                        }
                        CameraLineDetectionStatusWireOrder::EmptyOrFailed => {
                            object.number("checkedAt", detection.checked_at)?;
                            nullable_string(object, "error", detection.error.as_deref())?;
                            object.string("imageUrl", &detection.image_url)?;
                            object.boolean("reviewed", detection.reviewed)
                        }
                    }
                })
            })?;
        }
        Ok(())
    })?;
    Ok(writer.finish())
}

/// Serialize one occupancy summary in source property order.
fn write_camera_area_occupancy(
    writer: &mut ScheduleJsonWriter,
    area: &CameraAreaOccupancy,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.string("areaId", &area.area_id)?;
        object.string("label", &area.label)?;
        object.string("state", area.state.as_str())?;
        object.string("type", area.r#type.as_str())
    })
}

/// Serialize one nullable timestamp field.
pub(super) fn source_updated_at_body(
    source_updated_at: Option<f64>,
) -> Result<Vec<u8>, ScheduleWireError> {
    let mut writer = ScheduleJsonWriter::new();
    writer.object(|body| nullable_number(body, "sourceUpdatedAt", source_updated_at))?;
    Ok(writer.finish())
}

/// Serialize one fixed one-field error body.
pub(super) fn error_body(error: &str) -> Vec<u8> {
    let mut writer = ScheduleJsonWriter::new();
    writer
        .object(|body| body.string("error", error))
        .expect("JSON string serialization is infallible");
    writer.finish()
}

/// Serialize one fixed one-field availability body.
pub(super) fn status_body(status: &str) -> Vec<u8> {
    let mut writer = ScheduleJsonWriter::new();
    writer
        .object(|body| body.string("status", status))
        .expect("JSON string serialization is infallible");
    writer.finish()
}

/// Serialize invalid ids in first-occurrence request order.
pub(super) fn invalid_camera_ids_body(error: &str, invalid_camera_ids: &[String]) -> Vec<u8> {
    let mut writer = ScheduleJsonWriter::new();
    writer
        .object(|object| {
            object.string("error", error)?;
            object.field("invalidCameraIds", |writer| {
                writer.array(invalid_camera_ids, |writer, camera_id| {
                    writer.string(camera_id)
                })
            })
        })
        .expect("JSON string serialization is infallible");
    writer.finish()
}

/// Write one nullable string property without conflating null and empty text.
fn nullable_string(
    object: &mut ScheduleJsonObject<'_>,
    key: &'static str,
    value: Option<&str>,
) -> Result<(), ScheduleWireError> {
    match value {
        Some(value) => object.string(key, value),
        None => object.null(key),
    }
}

/// Write one nullable number while retaining JavaScript nonfinite-to-null behavior.
fn nullable_number(
    object: &mut ScheduleJsonObject<'_>,
    key: &'static str,
    value: Option<f64>,
) -> Result<(), ScheduleWireError> {
    match value {
        Some(value) => object.number(key, value),
        None => object.null(key),
    }
}

/// Serialize the installed route wrapper with WSF status before body.
pub(super) fn route_bytes(
    status_code: u16,
    body: Vec<u8>,
    status: WsfStatus,
    x_robots_tag: Option<&'static str>,
) -> WsfPublicWireResponse {
    let representation = envelope_bytes(body, status, false);
    response(status_code, representation, x_robots_tag)
}

/// Serialize the installed error-handler wrapper with body before WSF status.
pub(super) fn internal_error(status: WsfStatus) -> WsfPublicWireResponse {
    let body = error_body(TerminalErrorBody::InternalError.value());
    response(
        500,
        envelope_bytes(body, status, true),
        Some("noindex, noarchive"),
    )
}

/// Compose two already-typed JSON values without reparsing or reordering them.
fn envelope_bytes(body: Vec<u8>, status: WsfStatus, error_handler: bool) -> Vec<u8> {
    let mut status_writer = ScheduleJsonWriter::new();
    write_wsf_status(&mut status_writer, status)
        .expect("WSF status contains only booleans and fixed field names");
    let status = status_writer.finish();
    let mut representation = Vec::with_capacity(body.len() + status.len() + 28);
    // wrapper insertion order differs only for the shared error handler
    if error_handler {
        representation.extend_from_slice(b"{\"body\":");
        representation.extend_from_slice(&body);
        representation.extend_from_slice(b",\"wsfStatus\":");
        representation.extend_from_slice(&status);
    } else {
        representation.extend_from_slice(b"{\"wsfStatus\":");
        representation.extend_from_slice(&status);
        representation.extend_from_slice(b",\"body\":");
        representation.extend_from_slice(&body);
    }
    representation.push(b'}');
    representation
}

/// Bind no-store metadata shared by these live anonymous routes.
fn response(
    status: u16,
    representation: Vec<u8>,
    x_robots_tag: Option<&'static str>,
) -> WsfPublicWireResponse {
    WsfPublicWireResponse {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_type: "application/json; charset=utf-8",
        status,
        surrogate_control: "no-store",
        x_robots_tag,
        representation,
    }
}

#[cfg(test)]
#[path = "wsf_public_route_wire_tests.rs"]
mod tests;
