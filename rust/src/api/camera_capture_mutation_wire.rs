//! exact raw JSON wire boundary for owner camera capture mutations.

use crate::{
    contract::WsfStatus,
    http::{
        buffered_response::{BufferedPlan, BufferedResponse, plan_buffered},
        freshness::{Freshness, ResponseEntity},
        http_entity_digest::legacy_entity_tag_digest,
    },
};

use super::{
    camera_capture_mutation::{
        CameraCaptureAdmission, CameraCaptureMutation, CameraCaptureMutationBody,
        CameraCaptureMutationEffects, CameraCaptureMutationMetadata, CameraCaptureMutationResponse,
        mutate_camera_capture,
    },
    camera_diagnostic_reads::CameraCaptureRunSummary,
    public_read_wire::write_wsf_status,
    public_schedule_json::{ScheduleJsonWriter, ScheduleWireError},
};

/// complete source representation and its preselected response metadata.
pub struct CameraCaptureMutationWireResponse {
    pub metadata: CameraCaptureMutationMetadata,
    representation: Vec<u8>,
    buffered: bool,
}

impl CameraCaptureMutationWireResponse {
    /// lend every raw debugger byte, including its terminal newline when applicable.
    pub fn representation(&self) -> &[u8] {
        &self.representation
    }

    /// finalize only the ordinary owner-error sender with its strong ETag and byte length.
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

/// authorize, execute, and encode one owner capture mutation exactly once.
pub async fn mutate_camera_capture_route<E, S>(
    admission: CameraCaptureAdmission<'_, '_>,
    request: CameraCaptureMutation<'_>,
    effects: &E,
    status: S,
) -> Result<CameraCaptureMutationWireResponse, ScheduleWireError>
where
    E: CameraCaptureMutationEffects,
    S: FnOnce() -> WsfStatus,
{
    encode_camera_capture_mutation(mutate_camera_capture(admission, request, effects, status).await)
}

/// serialize raw debugger results with a newline and wrapped owner errors without one.
pub fn encode_camera_capture_mutation(
    response: CameraCaptureMutationResponse,
) -> Result<CameraCaptureMutationWireResponse, ScheduleWireError> {
    let mut writer = ScheduleJsonWriter::new();
    let raw = match &response.body {
        CameraCaptureMutationBody::CaptureRun(run) => {
            write_capture_run(&mut writer, run)?;
            true
        }
        CameraCaptureMutationBody::Ok => {
            writer.object(|object| object.boolean("ok", true))?;
            true
        }
        CameraCaptureMutationBody::ImportedFrames(imported) => {
            writer.object(|object| {
                object.number("importedFrames", *imported)?;
                object.boolean("ok", true)
            })?;
            true
        }
        CameraCaptureMutationBody::Error(error) => {
            writer.object(|object| object.string("error", error))?;
            true
        }
        CameraCaptureMutationBody::RateLimitError => {
            writer.object(|object| object.string("error", "Rate limit exceeded"))?;
            true
        }
        CameraCaptureMutationBody::OwnerError { error, wsf_status } => {
            write_owner_error(&mut writer, error, *wsf_status)?;
            false
        }
    };
    let mut representation = writer.finish();
    // every sendRawJson route appends one newline, unlike outer owner middleware errors
    if raw {
        representation.push(b'\n');
    }
    Ok(CameraCaptureMutationWireResponse {
        metadata: response.metadata,
        representation,
        buffered: !raw,
    })
}

/// preserve the capture summary constructor order returned by the existing service.
fn write_capture_run(
    writer: &mut ScheduleJsonWriter,
    run: &CameraCaptureRunSummary,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.field("cameraIds", |writer| {
            writer.array(&run.camera_ids, |writer, value| writer.string(value))
        })?;
        object.field("createdAt", |writer| match run.created_at.as_deref() {
            Some(value) => writer.string(value),
            None => writer.null(),
        })?;
        object.number("duplicateFrames", run.duplicate_frames)?;
        object.number("failedFrames", run.failed_frames)?;
        object.number("imageLimit", run.image_limit)?;
        object.number("importedFrames", run.imported_frames)?;
        object.number("intervalSeconds", run.interval_seconds)?;
        object.string("logTail", &run.log_tail)?;
        object.number("roundsCompleted", run.rounds_completed)?;
        object.string("sessionId", &run.session_id)?;
        object.string("status", &run.status)?;
        object.number("storedBytes", run.stored_bytes)?;
        object.number("storedFrames", run.stored_frames)
    })
}

/// serialize only outer middleware errors through the ordinary API envelope.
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
#[path = "camera_capture_mutation_wire_tests.rs"]
mod tests;
