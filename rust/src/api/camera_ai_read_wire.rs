//! exact raw wire encoding for owner-only camera AI diagnostic reads

use crate::{
    contract::generated_camera_diagnostics::{
        OpenaiCameraPixelBounds, OpenaiCameraPreparedDisplay, OpenaiCameraPreparedSection,
        OpenaiCameraSourcePoint, OpenaiDiagnosticArtifact, OpenaiDiagnosticAttempt,
        OpenaiDiagnosticImage, OpenaiDiagnosticRun, OpenaiDiagnosticRunSummary,
        OpenaiDiagnosticStatus,
    },
    http::{
        application_auth::AuthorizedUser,
        application_owner::OwnerAuthorizer,
        buffered_response::{BufferedPlan, BufferedResponse, plan_buffered},
        freshness::{Freshness, ResponseEntity},
        http_entity_digest::legacy_entity_tag_digest,
    },
};

use super::{
    camera_ai_read_application::{
        CameraAiReadBody, CameraAiReadEffects, CameraAiReadMetadata, CameraAiReadRequest,
        CameraAiReadResponse, handle_owner_camera_ai_read,
    },
    camera_diagnostic_reads::{CameraDiagnosticReadRate, DevelopmentCameraDiagnostics},
    public_read_wire::write_wsf_status,
    public_schedule_json::{ScheduleJsonWriter, ScheduleWireError},
};

/// distinguish GET bytes from the HTTP server's implicit HEAD suppression
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CameraAiReadMethod {
    Get,
    Head,
    /// Journal a completed blind frame review.
    Post,
}

/// retain headers and the complete source representation before transmission
pub struct CameraAiWireResponse {
    pub metadata: CameraAiReadMetadata,
    representation: Vec<u8>,
    buffered: bool,
}

impl CameraAiWireResponse {
    /// lend the complete source representation
    pub fn representation(&self) -> &[u8] {
        &self.representation
    }

    /// Finalize only the owner middleware's wrapped response through the ordinary sender.
    pub fn buffered_plan<'body, 'request>(
        &'body self,
        method: CameraAiReadMethod,
        freshness: Freshness<'request>,
    ) -> Option<BufferedPlan<'body, 'request>> {
        let method = match method {
            CameraAiReadMethod::Get => "GET",
            CameraAiReadMethod::Head => "HEAD",
            CameraAiReadMethod::Post => "POST",
        };
        self.buffered.then(|| {
            plan_buffered(
                BufferedResponse {
                    method,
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

    /// model native HEAD suppression without inventing an entity validator
    pub fn transmitted_body(&self, method: CameraAiReadMethod) -> Option<&[u8]> {
        match method {
            CameraAiReadMethod::Get | CameraAiReadMethod::Post => Some(&self.representation),
            CameraAiReadMethod::Head => None,
        }
    }
}

/// authorize, execute, and encode one development-only owner read
pub async fn read_owner_camera_ai_route<E: CameraAiReadEffects>(
    environment: DevelopmentCameraDiagnostics,
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    request: CameraAiReadRequest<'_>,
    status: impl FnMut() -> crate::contract::WsfStatus,
    effects: &E,
    rate: CameraDiagnosticReadRate<'_>,
) -> Result<CameraAiWireResponse, ScheduleWireError> {
    encode_camera_ai_read_response(
        handle_owner_camera_ai_read(
            environment,
            authorizer,
            user,
            request,
            status,
            effects,
            rate,
        )
        .await,
    )
}

/// preserve raw route JSON, evidence bytes, and wrapped parent-owner errors
pub fn encode_camera_ai_read_response(
    response: CameraAiReadResponse,
) -> Result<CameraAiWireResponse, ScheduleWireError> {
    let buffered = matches!(response.body, CameraAiReadBody::OwnerError { .. });
    let representation = match response.body {
        CameraAiReadBody::Status(status) => write_status(&status)?,
        CameraAiReadBody::Run(run) => write_run(&run)?,
        CameraAiReadBody::Artifact(bytes) | CameraAiReadBody::TrialReview(bytes) => bytes,
        CameraAiReadBody::Error(error) => write_raw_error(&error)?,
        CameraAiReadBody::OwnerError { error, wsf_status } => write_owner_error(error, wsf_status)?,
    };
    Ok(CameraAiWireResponse {
        metadata: response.metadata,
        representation,
        buffered,
    })
}

/// reproduce the service's conditional object-spread order and trailing newline
fn write_status(status: &OpenaiDiagnosticStatus) -> Result<Vec<u8>, ScheduleWireError> {
    let mut writer = ScheduleJsonWriter::new();
    writer.object(|object| {
        object.boolean("configured", status.configured)?;
        object.boolean("automaticEnabled", status.automatic_enabled)?;
        nullable_string(object, "model", status.model.as_deref())?;
        object.string("detail", &status.detail)?;
        object.field("missingConfiguration", |writer| {
            writer.array(&status.missing_configuration, |writer, value| {
                writer.string(value)
            })
        })?;
        // storageAvailable precedes fallback fields only on the unavailable branch
        if !status.storage_available {
            object.boolean("storageAvailable", false)?;
        }
        object.number("storageBytes", status.storage_bytes)?;
        object.number("storageLimitBytes", status.storage_limit_bytes)?;
        nullable_string(object, "activeRunId", status.active_run_id.as_deref())?;
        nullable_string(object, "generation", status.generation.as_deref())?;
        object.field("runs", |writer| {
            writer.array(&status.runs, write_run_summary)
        })?;
        nullable_string(object, "nextCursor", status.next_cursor.as_deref())?;
        // the successful snapshot adds availability after its spread fields
        if status.storage_available {
            object.boolean("storageAvailable", true)?;
        }
        nullable_string(object, "error", status.error.as_deref())
    })?;
    let mut bytes = writer.finish();
    bytes.push(b'\n');
    Ok(bytes)
}

/// encode one committed run detail in its public projection order
fn write_run(run: &OpenaiDiagnosticRun) -> Result<Vec<u8>, ScheduleWireError> {
    let mut writer = ScheduleJsonWriter::new();
    writer.object(|object| {
        write_run_fields(object, run)?;
        object.field("images", |writer| writer.array(&run.images, write_image))?;
        object.field("attempts", |writer| {
            writer.array(&run.attempts, write_attempt)
        })?;
        nullable_string(object, "stateJson", run.state_json.as_deref())
    })?;
    let mut bytes = writer.finish();
    bytes.push(b'\n');
    Ok(bytes)
}

/// encode the summary fields shared by run detail and list rows
fn write_run_fields(
    object: &mut super::public_schedule_json::ScheduleJsonObject<'_>,
    run: &OpenaiDiagnosticRun,
) -> Result<(), ScheduleWireError> {
    object.string("runId", &run.run_id)?;
    object.string("generation", &run.generation)?;
    object.number("startedAt", run.started_at)?;
    nullable_number(object, "completedAt", run.completed_at)?;
    object.string("status", run.status.as_str())?;
    object.number("imageCount", run.image_count)?;
    object.number("attemptCount", run.attempt_count)?;
    nullable_string(object, "error", run.error.as_deref())
}

/// encode one newest-first status summary
fn write_run_summary(
    writer: &mut ScheduleJsonWriter,
    run: &OpenaiDiagnosticRunSummary,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.string("runId", &run.run_id)?;
        object.string("generation", &run.generation)?;
        object.number("startedAt", run.started_at)?;
        nullable_number(object, "completedAt", run.completed_at)?;
        object.string("status", run.status.as_str())?;
        object.number("imageCount", run.image_count)?;
        object.number("attemptCount", run.attempt_count)?;
        nullable_string(object, "error", run.error.as_deref())
    })
}

/// encode one camera image while omitting source-absent optional fields
fn write_image(
    writer: &mut ScheduleJsonWriter,
    image: &OpenaiDiagnosticImage,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.string("cameraId", &image.camera_id)?;
        object.string("disposition", image.disposition.as_str())?;
        nullable_string(object, "error", image.error.as_deref())?;
        optional_artifact(object, "source", image.source.as_ref())?;
        optional_artifact(object, "prepared", image.prepared.as_ref())?;
        optional_number(object, "width", image.width)?;
        optional_number(object, "height", image.height)?;
        optional_number(object, "sourceWidth", image.source_width)?;
        optional_number(object, "sourceHeight", image.source_height)?;
        optional_number(object, "rotationDegrees", image.rotation_degrees)?;
        // retain lane membership only when the source object defined it
        if let Some(lane_ids) = &image.lane_ids {
            object.field("laneIds", |writer| {
                writer.array(lane_ids, |writer, value| writer.string(value))
            })?;
        }
        // retain packed section geometry only when the source object defined it
        if let Some(sections) = &image.sections {
            object.field("sections", |writer| {
                writer.array(sections, write_prepared_section)
            })?;
        }
        // expose exact source polygons only on a verified archive run
        if let Some(polygons) = &image.source_lane_polygons {
            object.field("sourceLanePolygons", |writer| {
                writer.array(polygons, |writer, polygon| {
                    writer.object(|object| {
                        object.string("laneId", &polygon.lane_id)?;
                        object.field("points", |writer| {
                            write_source_points(writer, &polygon.points)
                        })
                    })
                })
            })?;
        }
        // an absent overlay differs from a verified image with no exclusions
        if let Some(polygons) = &image.source_excluded_polygons {
            object.field("sourceExcludedPolygons", |writer| {
                writer.array(polygons, |writer, points| {
                    write_source_points(writer, points)
                })
            })?;
        }
        // the clean preview is present only after the processor verifies exact replay
        if let Some(display) = &image.prepared_display {
            object.field("preparedDisplay", |writer| {
                write_prepared_display(writer, display)
            })?;
        }
        Ok(())
    })
}

/// Encode one closed-outline vertex sequence in authored source pixels.
fn write_source_points(
    writer: &mut ScheduleJsonWriter,
    points: &[OpenaiCameraSourcePoint],
) -> Result<(), ScheduleWireError> {
    writer.array(points, |writer, point| {
        writer.array(point, |writer, value| writer.number(*value))
    })
}

/// Encode the verified replay, keeping its clean raster separate from exact request evidence.
fn write_prepared_display(
    writer: &mut ScheduleJsonWriter,
    display: &OpenaiCameraPreparedDisplay,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.string("sourceSha256", &display.source_sha256)?;
        object.string("preparedSha256", &display.prepared_sha256)?;
        object.string("imageBase64", &display.image_base64)?;
        object.number("width", display.width)?;
        object.number("height", display.height)?;
        object.field("laneContours", |writer| {
            writer.array(&display.lane_contours, |writer, lane| {
                writer.object(|object| {
                    object.string("laneId", &lane.lane_id)?;
                    object.field("contours", |writer| {
                        writer.array(&lane.contours, |writer, points| {
                            write_source_points(writer, points)
                        })
                    })
                })
            })
        })
    })
}

/// encode one provider attempt while retaining explicit null only for error
fn write_attempt(
    writer: &mut ScheduleJsonWriter,
    attempt: &OpenaiDiagnosticAttempt,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.string("attemptId", &attempt.attempt_id)?;
        object.string("kind", attempt.kind.as_str())?;
        object.field("cameraIds", |writer| {
            writer.array(&attempt.camera_ids, |writer, value| writer.string(value))
        })?;
        object.string("status", attempt.status.as_str())?;
        // error is created before recovery-only phase and later artifact fields
        nullable_string(object, "error", attempt.error.as_deref())?;
        optional_artifact(object, "request", attempt.request.as_ref())?;
        optional_artifact(object, "response", attempt.response.as_ref())?;
        optional_number(object, "httpStatus", attempt.http_status)?;
        // retain inert provider JSON only when the source object defined it
        if let Some(results_json) = &attempt.results_json {
            object.string("resultsJson", results_json)?;
        }
        Ok(())
    })
}

/// encode one artifact descriptor without its private filesystem path
fn write_artifact(
    writer: &mut ScheduleJsonWriter,
    artifact: &OpenaiDiagnosticArtifact,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.string("artifactId", &artifact.artifact_id)?;
        object.string("kind", artifact.kind.as_str())?;
        object.string("contentType", &artifact.content_type)?;
        object.number("size", artifact.size)?;
        object.string("sha256", &artifact.sha256)
    })
}

/// encode one packed panel with both half-open pixel bounds
fn write_prepared_section(
    writer: &mut ScheduleJsonWriter,
    section: &OpenaiCameraPreparedSection,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.field("sourceBounds", |writer| {
            write_pixel_bounds(writer, &section.source_bounds)
        })?;
        object.field("packedBounds", |writer| {
            write_pixel_bounds(writer, &section.packed_bounds)
        })?;
        object.number("rotationDegrees", section.rotation_degrees)?;
        object.field("laneIds", |writer| {
            writer.array(&section.lane_ids, |writer, value| writer.string(value))
        })
    })
}

/// encode exactly four pixel edges in canonical array order
fn write_pixel_bounds(
    writer: &mut ScheduleJsonWriter,
    bounds: &OpenaiCameraPixelBounds,
) -> Result<(), ScheduleWireError> {
    writer.array(bounds, |writer, value| writer.number(*value))
}

/// write one optional artifact only when the source object defined it
fn optional_artifact(
    object: &mut super::public_schedule_json::ScheduleJsonObject<'_>,
    key: &'static str,
    artifact: Option<&OpenaiDiagnosticArtifact>,
) -> Result<(), ScheduleWireError> {
    // absent optional members are omitted rather than serialized as null
    if let Some(artifact) = artifact {
        object.field(key, |writer| write_artifact(writer, artifact))?;
    }
    Ok(())
}

/// write one optional number only when the source object defined it
fn optional_number(
    object: &mut super::public_schedule_json::ScheduleJsonObject<'_>,
    key: &'static str,
    value: Option<f64>,
) -> Result<(), ScheduleWireError> {
    // absent optional members are omitted rather than serialized as null
    if let Some(value) = value {
        object.number(key, value)?;
    }
    Ok(())
}

/// write one required nullable number
fn nullable_number(
    object: &mut super::public_schedule_json::ScheduleJsonObject<'_>,
    key: &'static str,
    value: Option<f64>,
) -> Result<(), ScheduleWireError> {
    match value {
        Some(value) => object.number(key, value),
        None => object.null(key),
    }
}

/// write one required nullable string
fn nullable_string(
    object: &mut super::public_schedule_json::ScheduleJsonObject<'_>,
    key: &'static str,
    value: Option<&str>,
) -> Result<(), ScheduleWireError> {
    match value {
        Some(value) => object.string(key, value),
        None => object.null(key),
    }
}

/// encode route-local errors through direct response.end plus a newline
fn write_raw_error(error: &str) -> Result<Vec<u8>, ScheduleWireError> {
    let mut writer = ScheduleJsonWriter::new();
    writer.object(|object| object.string("error", error))?;
    let mut bytes = writer.finish();
    bytes.push(b'\n');
    Ok(bytes)
}

/// encode parent owner middleware errors through the ordinary API wrapper
fn write_owner_error(
    error: &str,
    wsf_status: crate::contract::WsfStatus,
) -> Result<Vec<u8>, ScheduleWireError> {
    let mut writer = ScheduleJsonWriter::new();
    writer.object(|object| {
        object.field("wsfStatus", |writer| write_wsf_status(writer, wsf_status))?;
        object.field("body", |writer| {
            writer.object(|object| object.string("error", error))
        })
    })?;
    Ok(writer.finish())
}

#[cfg(test)]
#[path = "camera_ai_read_wire_tests.rs"]
mod tests;
