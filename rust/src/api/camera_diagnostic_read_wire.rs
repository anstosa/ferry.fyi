//! preserve raw development camera debugger bytes without an API success envelope

use crate::contract::WsfStatus;
use crate::http::{
    application_auth::AuthorizedUser,
    application_owner::OwnerAuthorizer,
    buffered_response::{BufferedPlan, BufferedResponse, plan_buffered},
    freshness::{Freshness, ResponseEntity},
    http_entity_digest::legacy_entity_tag_digest,
};

use super::{
    camera_diagnostic_reads::{
        CameraCaptureRunSummary, CameraDiagnosticRead, CameraDiagnosticReadEffects,
        CameraDiagnosticReadFailure, CameraDiagnosticReadRate, CameraDiagnosticResponse,
        CameraDiagnosticResponseBody, CameraDiagnosticResponseMetadata,
        DevelopmentCameraDiagnostics, PublicCameraDiagnosticRead,
        handle_owner_camera_diagnostic_read, handle_public_camera_diagnostic_read,
    },
    public_read_wire::write_wsf_status,
    public_schedule_json::{ScheduleJsonWriter, ScheduleWireError},
};

/// distinguish raw GET transmission from owner-only implicit HEAD suppression
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CameraDiagnosticWireMethod {
    Get,
    Head,
}

/// retain raw endpoint metadata and the complete unwrapped representation
pub struct CameraDiagnosticWireResponse {
    pub metadata: CameraDiagnosticResponseMetadata,
    representation: Vec<u8>,
    buffered: bool,
}

impl CameraDiagnosticWireResponse {
    /// lend the complete raw representation
    pub fn representation(&self) -> &[u8] {
        &self.representation
    }

    /// Apply the ordinary sender only when an owner middleware error selected it.
    pub fn buffered_plan<'body, 'request>(
        &'body self,
        method: CameraDiagnosticWireMethod,
        freshness: Freshness<'request>,
    ) -> Option<BufferedPlan<'body, 'request>> {
        let method = match method {
            CameraDiagnosticWireMethod::Get => "GET",
            CameraDiagnosticWireMethod::Head => "HEAD",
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

    /// model native HEAD suppression without inventing content length or ETag headers
    pub fn transmitted_body(&self, method: CameraDiagnosticWireMethod) -> Option<&[u8]> {
        match method {
            CameraDiagnosticWireMethod::Get => Some(&self.representation),
            CameraDiagnosticWireMethod::Head => None,
        }
    }
}

/// execute one admitted public development read and preserve its raw bytes
pub async fn read_public_camera_diagnostic_route<E: CameraDiagnosticReadEffects>(
    permit: PublicCameraDiagnosticRead,
    request: CameraDiagnosticRead<'_>,
    rate: CameraDiagnosticReadRate<'_>,
    effects: &E,
) -> Result<CameraDiagnosticWireResponse, CameraDiagnosticRouteError<E::Error>> {
    let response = handle_public_camera_diagnostic_read(permit, request, rate, effects)
        .await
        .map_err(CameraDiagnosticRouteError::Effect)?;
    encode_camera_diagnostic_response(response).map_err(CameraDiagnosticRouteError::Wire)
}

/// authorize and execute one owner development read while retaining raw success bytes
pub async fn read_owner_camera_diagnostic_route<E>(
    environment: DevelopmentCameraDiagnostics,
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    request: CameraDiagnosticRead<'_>,
    rate: CameraDiagnosticReadRate<'_>,
    status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> Result<
    CameraDiagnosticWireResponse,
    CameraDiagnosticRouteError<<E as CameraDiagnosticReadEffects>::Error>,
>
where
    E: CameraDiagnosticReadEffects + crate::http::application_owner::OwnerIdentityEffects,
{
    let response = handle_owner_camera_diagnostic_read(
        environment,
        authorizer,
        user,
        request,
        rate,
        status,
        effects,
    )
    .await
    .map_err(CameraDiagnosticRouteError::Effect)?;
    encode_camera_diagnostic_response(response).map_err(CameraDiagnosticRouteError::Wire)
}

/// distinguish an injected read failure from deterministic serialization failure
#[derive(Debug)]
pub enum CameraDiagnosticRouteError<E> {
    Effect(CameraDiagnosticReadFailure<E>),
    Wire(ScheduleWireError),
}

/// encode exact file bytes, capture JSON plus newline, or an owner error envelope
pub fn encode_camera_diagnostic_response(
    response: CameraDiagnosticResponse,
) -> Result<CameraDiagnosticWireResponse, ScheduleWireError> {
    let buffered = matches!(
        response.body,
        CameraDiagnosticResponseBody::OwnerError { .. }
    );
    let representation = match response.body {
        CameraDiagnosticResponseBody::Exact(bytes) => bytes,
        CameraDiagnosticResponseBody::CaptureRuns(runs) => write_capture_runs(&runs)?,
        CameraDiagnosticResponseBody::OwnerError { error, wsf_status } => {
            write_owner_error(error, wsf_status)?
        }
    };
    Ok(CameraDiagnosticWireResponse {
        metadata: response.metadata,
        representation,
        buffered,
    })
}

/// reproduce sendRawJson's array serialization and trailing newline
fn write_capture_runs(runs: &[CameraCaptureRunSummary]) -> Result<Vec<u8>, ScheduleWireError> {
    let mut writer = ScheduleJsonWriter::new();
    writer.array(runs, |writer, run| {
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
    })?;
    let mut bytes = writer.finish();
    bytes.push(b'\n');
    Ok(bytes)
}

/// reproduce the ordinary API wrapper only for owner authorization errors
fn write_owner_error(error: &str, wsf_status: WsfStatus) -> Result<Vec<u8>, ScheduleWireError> {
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
#[path = "camera_diagnostic_read_wire_tests.rs"]
mod tests;
