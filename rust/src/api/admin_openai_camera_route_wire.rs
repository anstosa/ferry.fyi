//! serialize owner-only cached OpenAI camera status through the ordinary API sender

use crate::{
    contract::WsfStatus,
    http::{
        application_auth::AuthorizedUser,
        application_owner::OwnerAuthorizer,
        buffered_response::{BufferedPlan, BufferedResponse, plan_buffered},
        freshness::{Freshness, ResponseEntity},
        http_entity_digest::legacy_entity_tag_digest,
    },
};

use super::{
    admin_openai_camera::{
        AdminOpenaiCameraApiEnvelope, AdminOpenaiCameraDefinition, AdminOpenaiCameraEffects,
        AdminOpenaiCameraResponse, AdminOpenaiCameraResponseBody,
        AdminOpenaiCameraResponseMetadata, AdminOpenaiCameraStatus, OpenaiCameraCachedJsonValue,
        OpenaiCameraPipelineState, OpenaiPhysicalLane, handle_get_admin_openai_cameras,
    },
    public_read_wire::write_wsf_status,
    public_schedule_json::{ScheduleJsonWriter, ScheduleWireError},
};

/// distinguish GET representation transmission from implicit Express HEAD suppression
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminOpenaiCameraReadMethod {
    Get,
    Head,
}

impl AdminOpenaiCameraReadMethod {
    /// return the exact shared-sender method token
    const fn token(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Head => "HEAD",
        }
    }
}

/// retain private metadata and one complete serialized representation
pub struct AdminOpenaiCameraWireResponse {
    pub metadata: AdminOpenaiCameraResponseMetadata,
    representation: Vec<u8>,
}

impl AdminOpenaiCameraWireResponse {
    /// lend source bytes even when HEAD suppresses transmission
    pub fn representation(&self) -> &[u8] {
        &self.representation
    }

    /// apply strong validators, length, freshness, and implicit HEAD behavior
    pub fn plan<'body, 'request>(
        &'body self,
        method: AdminOpenaiCameraReadMethod,
        freshness: Freshness<'request>,
    ) -> BufferedPlan<'body, 'request> {
        plan_buffered(
            BufferedResponse {
                method: method.token(),
                status: self.metadata.status,
                body: Some(&self.representation),
                entity: ResponseEntity::default(),
                freshness,
                transfer_encoding_present: false,
                generate_strong_etag: true,
            },
            legacy_entity_tag_digest,
        )
    }
}

/// authorize, read the cached source, and finalize one GET or HEAD representation
pub async fn read_admin_openai_camera_route<E: AdminOpenaiCameraEffects>(
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> Result<AdminOpenaiCameraWireResponse, ScheduleWireError> {
    encode_admin_openai_camera_response(
        handle_get_admin_openai_cameras(authorizer, user, status, effects).await,
    )
}

/// preserve route versus shared-error envelope insertion order
pub fn encode_admin_openai_camera_response(
    response: AdminOpenaiCameraResponse,
) -> Result<AdminOpenaiCameraWireResponse, ScheduleWireError> {
    let mut writer = ScheduleJsonWriter::new();
    writer.object(|object| match &response.envelope {
        AdminOpenaiCameraApiEnvelope::Route { body, wsf_status } => {
            object.field("wsfStatus", |writer| write_wsf_status(writer, *wsf_status))?;
            object.field("body", |writer| write_response_body(writer, body))
        }
        AdminOpenaiCameraApiEnvelope::ErrorHandler { body, wsf_status } => {
            object.field("body", |writer| write_response_body(writer, body))?;
            object.field("wsfStatus", |writer| write_wsf_status(writer, *wsf_status))
        }
    })?;
    Ok(AdminOpenaiCameraWireResponse {
        metadata: response.metadata,
        representation: writer.finish(),
    })
}

/// serialize one status or fixed public owner error
fn write_response_body(
    writer: &mut ScheduleJsonWriter,
    body: &AdminOpenaiCameraResponseBody,
) -> Result<(), ScheduleWireError> {
    match body {
        AdminOpenaiCameraResponseBody::Error(error) => {
            writer.object(|object| object.string("error", error.value()))
        }
        AdminOpenaiCameraResponseBody::Status(status) => write_status(writer, status),
    }
}

/// preserve the runtime status constructor order around the raw cached state
fn write_status(
    writer: &mut ScheduleJsonWriter,
    status: &AdminOpenaiCameraStatus,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.boolean("enabled", status.enabled)?;
        object.boolean("configured", status.configured)?;
        object.boolean("active", status.active)?;
        object.field("missingConfiguration", |writer| {
            writer.array(&status.missing_configuration, |writer, value| {
                writer.string(value)
            })
        })?;
        object.field("model", |writer| {
            write_nullable_string(writer, status.model.as_deref())
        })?;
        object.string("detail", &status.detail)?;
        object.string("prompt", &status.prompt)?;
        object.string("promptVersion", &status.prompt_version)?;
        object.boolean("storageAvailable", status.storage_available)?;
        object.field("state", |writer| match &status.state {
            Some(state) => write_cached_state(writer, state),
            None => writer.null(),
        })?;
        object.field("cameras", |writer| {
            writer.array(&status.cameras, write_camera_definition)
        })
    })
}

/// emit the cache document in the property order retained by its real decoder
fn write_cached_state(
    writer: &mut ScheduleJsonWriter,
    state: &OpenaiCameraPipelineState,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        // preserve source order rather than sorting JSONB object keys
        for (key, value) in &state.fields {
            object.field(key, |writer| write_cached_value(writer, value))?;
        }
        Ok(())
    })
}

/// recursively serialize one already-ordered persisted JSON value
fn write_cached_value(
    writer: &mut ScheduleJsonWriter,
    value: &OpenaiCameraCachedJsonValue,
) -> Result<(), ScheduleWireError> {
    match value {
        OpenaiCameraCachedJsonValue::Null => writer.null(),
        OpenaiCameraCachedJsonValue::Boolean(value) => writer.boolean(*value),
        OpenaiCameraCachedJsonValue::Number(value) => writer.number(*value),
        OpenaiCameraCachedJsonValue::String(value) => writer.string(value),
        OpenaiCameraCachedJsonValue::Array(values) => writer.array(values, write_cached_value),
        OpenaiCameraCachedJsonValue::Object(fields) => writer.object(|object| {
            // preserve every nested source-object property position
            for (key, value) in fields {
                object.field(key, |writer| write_cached_value(writer, value))?;
            }
            Ok(())
        }),
    }
}

/// preserve the reviewed runtime camera projection order
fn write_camera_definition(
    writer: &mut ScheduleJsonWriter,
    camera: &AdminOpenaiCameraDefinition,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.string("cameraId", &camera.camera_id)?;
        object.string("terminalId", &camera.terminal_id)?;
        object.number("order", camera.order)?;
        object.string("markerId", &camera.marker_id)?;
        object.field("physicalLanes", |writer| {
            writer.array(&camera.physical_lanes, write_physical_lane)
        })
    })
}

/// preserve the physical-lane source constructor order
fn write_physical_lane(
    writer: &mut ScheduleJsonWriter,
    lane: &OpenaiPhysicalLane,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.string("laneId", &lane.lane_id)?;
        object.field("sectionIds", |writer| {
            writer.array(&lane.section_ids, |writer, value| writer.string(value))
        })
    })
}

/// write one present string or explicit null
fn write_nullable_string(
    writer: &mut ScheduleJsonWriter,
    value: Option<&str>,
) -> Result<(), ScheduleWireError> {
    match value {
        Some(value) => writer.string(value),
        None => writer.null(),
    }
}

#[cfg(test)]
#[path = "admin_openai_camera_route_wire_tests.rs"]
mod tests;
