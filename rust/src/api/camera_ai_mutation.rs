//! Owner-development AI diagnostic mutation controller with the installed middleware order.
//!
//! The retained diagnostic service owns preparation, tracked background work and storage;
//! this route neither constructs a provider nor opens a filesystem or spawns a task.

use std::{convert::Infallible, future::Future};

use crate::{
    contract::{WsfStatus, generated_camera_diagnostics::OpenaiCameraCropPreviewSource},
    http::{
        admin_typed_confirmation::{
            AdminConfirmationAction, AdminConfirmationComparison, AdminConfirmationJsonValue,
            AdminTypedConfirmationBody, AdminTypedConfirmationDecision,
            AdminTypedConfirmationEffects, require_admin_typed_confirmation_with_admission,
        },
        application_auth::AuthorizedUser,
        application_owner::{
            OwnerAuthorizer, OwnerIdentity, OwnerIdentityEffects, OwnerRouteDecision,
            authorize_owner,
        },
        buffered_response::{BufferedPlan, BufferedResponse, plan_buffered},
        camera_diagnostic_rate::{
            CameraDiagnosticRateAdmission, CameraDiagnosticRateLimits, CameraDiagnosticRatePath,
        },
        freshness::{Freshness, ResponseEntity},
        http_entity_digest::legacy_entity_tag_digest,
        rate_limit::{Draft8Headers, IpPartition},
    },
};

use super::{
    camera_diagnostic_reads::DevelopmentCameraDiagnostics,
    public_read_wire::write_wsf_status,
    public_schedule_json::{ScheduleJsonWriter, ScheduleWireError},
};

const CONFIRMATION_TARGET: &str = "camera-ai-history:local";

/// Decoded ordinary POST body and operation identity.
pub enum CameraAiMutationRequest {
    CropPreview(AdminTypedConfirmationBody),
    StartRun,
    StartCamera(String),
    InvalidStartRun,
    Reset(AdminTypedConfirmationBody),
}

/// Source constructor layout; the prepared image retains its validated runtime fields.
/// The TS service spreads the preprocessor projection, including fingerprint, cameraId,
/// and any additional ordered fields not declared in the browser-facing crop DTO.
pub struct CameraAiCropPreview {
    pub camera_id: String,
    pub annotation_digest: String,
    pub saved_config_json: String,
    pub source: OpenaiCameraCropPreviewSource,
    pub prepared: Vec<(String, AdminConfirmationJsonValue)>,
}

/// Only explicitly public service exceptions retain their messages.
pub enum CameraAiMutationFailure {
    Expected { status: u16, message: String },
    Unexpected,
}

/// The service operations own all actual preparation and durable background effects.
pub trait CameraAiMutationEffects: OwnerIdentityEffects + AdminConfirmationComparison {
    /// Prepare a saved camera definition, never a caller-supplied URL or geometry.
    fn crop_preview<'effect>(
        &'effect self,
        camera_id: &'effect str,
    ) -> impl Future<Output = Result<CameraAiCropPreview, CameraAiMutationFailure>> + Send + 'effect;

    /// Await the tracked, durable start acknowledgement before returning its new run ID.
    fn start_run(&self) -> impl Future<Output = Result<String, CameraAiMutationFailure>> + Send;

    /// start one saved camera when the installed runtime supports scoped diagnostics.
    fn start_camera_run<'effect>(
        &'effect self,
        camera_id: &'effect str,
    ) -> impl Future<Output = Result<String, CameraAiMutationFailure>> + Send + 'effect;

    /// Abort and fence the current run, resetting only diagnostic history.
    fn reset(&self) -> impl Future<Output = Result<String, CameraAiMutationFailure>> + Send;
}

/// Rate accounting inputs come from the selected request's trusted ingress.
pub struct CameraAiMutationAdmission<'rate> {
    pub limits: &'rate CameraDiagnosticRateLimits,
    pub partition: IpPartition,
    pub now_ms: u64,
    pub partition_digest: [u8; 6],
}

impl CameraAiMutationAdmission<'_> {
    /// Count the owner AI instance once and preserve its rate headers.
    fn hit(&mut self) -> CameraDiagnosticRateAdmission {
        self.limits.admit(
            CameraDiagnosticRatePath::OwnerAi,
            self.partition,
            self.now_ms,
            self.partition_digest,
        )
    }
}

/// Exact raw reply or buffered ordinary middleware rejection.
pub struct CameraAiMutationResponse {
    pub status: u16,
    pub rate_headers: Vec<Draft8Headers>,
    pub x_robots_tag: Option<&'static str>,
    representation: Vec<u8>,
    buffered: bool,
}

impl CameraAiMutationResponse {
    pub const CACHE_CONTROL: &'static str = "no-store";
    pub const CONTENT_TYPE: &'static str = "application/json; charset=utf-8";

    /// Lend the exact body selected by the route without reserialization.
    pub fn representation(&self) -> &[u8] {
        &self.representation
    }

    /// Only ordinary middleware errors use Express's buffered JSON sender.
    pub fn buffered_plan<'body, 'request>(
        &'body self,
        freshness: Freshness<'request>,
    ) -> Option<BufferedPlan<'body, 'request>> {
        self.buffered.then(|| {
            plan_buffered(
                BufferedResponse {
                    method: "POST",
                    status: self.status,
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

/// Execute precisely one owner-development route, with limiter before body/confirmation.
pub async fn mutate_camera_ai_route<E: CameraAiMutationEffects>(
    _environment: DevelopmentCameraDiagnostics,
    authorizer: &OwnerAuthorizer,
    user: &AuthorizedUser<'_>,
    request: CameraAiMutationRequest,
    mut admission: CameraAiMutationAdmission<'_>,
    mut status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> Result<CameraAiMutationResponse, ScheduleWireError> {
    // reset uses the shared owner-plus-confirmation middleware with the intervening AI limiter
    if let CameraAiMutationRequest::Reset(body) = request {
        let mut headers = Vec::new();
        let decision = require_admin_typed_confirmation_with_admission(
            authorizer,
            user,
            AdminConfirmationAction::ResetCameraAiHistory,
            body,
            &ResetConfirmation { effects },
            || {
                let hit = admission.hit();
                // stop before comparing the confirmation or executing service effects
                if !hit.admitted {
                    return Err(hit);
                }
                headers = hit.headers;
                Ok(())
            },
        )
        .await;
        return match decision {
            Err(hit) => Ok(limit_refusal(hit)),
            Ok(AdminTypedConfirmationDecision::Respond(error)) => {
                buffered_error(error.status, error.body.value(), status(), headers)
            }
            Ok(AdminTypedConfirmationDecision::Continue(_verified)) => {
                match effects.reset().await {
                    Ok(generation) => raw_json(200, headers, |writer| {
                        writer.object(|object| object.string("generation", &generation))
                    }),
                    Err(error) => service_error(error, headers),
                }
            }
        };
    }

    // ordinary owner verification precedes the mounted AI limiter
    if let OwnerRouteDecision::Respond(error) = authorize_owner(authorizer, user, effects).await {
        let message = match error.status {
            403 => "Administrator access required",
            503 => "Administrator identity verification unavailable",
            _ => "internal_error",
        };
        return buffered_error(error.status, message, status(), Vec::new());
    }
    let hit = admission.hit();
    // a refused request never parses a camera selector or starts a diagnostic run
    if !hit.admitted {
        return Ok(limit_refusal(hit));
    }
    match request {
        CameraAiMutationRequest::CropPreview(body) => {
            let Some(camera_id) = saved_camera_id(&body) else {
                return raw_error(400, "Expected a saved camera ID only", hit.headers);
            };
            match effects.crop_preview(camera_id).await {
                Ok(preview) => raw_json(200, hit.headers, |writer| write_preview(writer, &preview)),
                Err(error) => service_error(error, hit.headers),
            }
        }
        CameraAiMutationRequest::StartRun => match effects.start_run().await {
            Ok(run_id) => raw_json(202, hit.headers, |writer| {
                writer.object(|object| object.string("runId", &run_id))
            }),
            Err(error) => service_error(error, hit.headers),
        },
        CameraAiMutationRequest::StartCamera(camera_id) => {
            match effects.start_camera_run(&camera_id).await {
                Ok(run_id) => raw_json(202, hit.headers, |writer| {
                    writer.object(|object| object.string("runId", &run_id))
                }),
                Err(error) => service_error(error, hit.headers),
            }
        }
        CameraAiMutationRequest::InvalidStartRun => raw_error(
            422,
            "Expected an optional saved numeric camera ID only",
            hit.headers,
        ),
        CameraAiMutationRequest::Reset(_) => unreachable!("reset selected above"),
    }
}

/// decode only the compatible empty start body or one bounded numeric camera selector.
pub fn decode_camera_ai_start_body(body: AdminTypedConfirmationBody) -> CameraAiMutationRequest {
    let AdminTypedConfirmationBody::Object(entries) = body else {
        return CameraAiMutationRequest::InvalidStartRun;
    };
    // preserve the historical empty object as the full-inventory diagnostic
    if entries.is_empty() {
        return CameraAiMutationRequest::StartRun;
    }
    let [(key, AdminConfirmationJsonValue::String(camera_id))] = entries.as_slice() else {
        return CameraAiMutationRequest::InvalidStartRun;
    };
    // accept only the shared bounded decimal camera identity contract
    if key != "cameraId" || !valid_camera_id(camera_id) {
        return CameraAiMutationRequest::InvalidStartRun;
    }
    CameraAiMutationRequest::StartCamera(camera_id.clone())
}

/// match the saved camera identifier grammar before any service effect can run.
fn valid_camera_id(camera_id: &str) -> bool {
    !camera_id.is_empty()
        && camera_id.len() <= 16
        && camera_id.bytes().all(|byte| byte.is_ascii_digit())
}

/// Accept only the saved-camera ID object admitted by the TypeScript controller.
fn saved_camera_id(body: &AdminTypedConfirmationBody) -> Option<&str> {
    let AdminTypedConfirmationBody::Object(entries) = body else {
        return None;
    };
    let [(key, AdminConfirmationJsonValue::String(camera_id))] = entries.as_slice() else {
        return None;
    };
    (key == "cameraId").then_some(camera_id.as_str())
}

/// Supply the constant route-owned target while delegating the existing owner checks.
struct ResetConfirmation<'a, E> {
    effects: &'a E,
}

impl<E: CameraAiMutationEffects> OwnerIdentityEffects for ResetConfirmation<'_, E> {
    type Error = E::Error;

    /// Retain the existing cache clock.
    fn now_ms(&self) -> u64 {
        self.effects.now_ms()
    }

    /// Delegate the verified token's owner identity read.
    fn user_info<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        self.effects.user_info(access_token)
    }

    /// Delegate the owner compatibility read.
    fn user_email<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        self.effects.user_email(subject)
    }
}

impl<E: CameraAiMutationEffects> AdminConfirmationComparison for ResetConfirmation<'_, E> {
    /// Delegate the vetted comparison port without retaining the phrase.
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool {
        self.effects.timing_safe_equal(provided, expected)
    }
}

impl<E: CameraAiMutationEffects> AdminTypedConfirmationEffects for ResetConfirmation<'_, E> {
    type TargetError = Infallible;

    /// Bind the exact reset target independently of the request body.
    fn trusted_target(&self) -> Result<Option<String>, Self::TargetError> {
        Ok(Some(CONFIRMATION_TARGET.into()))
    }
}

/// Render one raw JSON payload with the debugger's trailing newline.
fn raw_json(
    status: u16,
    rate_headers: Vec<Draft8Headers>,
    encode: impl FnOnce(&mut ScheduleJsonWriter) -> Result<(), ScheduleWireError>,
) -> Result<CameraAiMutationResponse, ScheduleWireError> {
    let mut writer = ScheduleJsonWriter::new();
    encode(&mut writer)?;
    let mut representation = writer.finish();
    representation.push(b'\n');
    Ok(CameraAiMutationResponse {
        status,
        rate_headers,
        x_robots_tag: None,
        representation,
        buffered: false,
    })
}

/// Emit the fixed installed rate-limit response without invoking domain work.
fn limit_refusal(admission: CameraDiagnosticRateAdmission) -> CameraAiMutationResponse {
    let representation = admission
        .refusal()
        .expect("refused router admission")
        .to_vec();
    CameraAiMutationResponse {
        status: 429,
        rate_headers: admission.headers,
        x_robots_tag: None,
        representation,
        buffered: false,
    }
}

/// Keep raw controller error payloads distinct from ordinary API middleware errors.
fn raw_error(
    status: u16,
    message: &str,
    headers: Vec<Draft8Headers>,
) -> Result<CameraAiMutationResponse, ScheduleWireError> {
    raw_json(status, headers, |writer| {
        writer.object(|object| object.string("error", message))
    })
}

/// Preserve only expected service messages; do not reveal provider/storage causes.
fn service_error(
    error: CameraAiMutationFailure,
    headers: Vec<Draft8Headers>,
) -> Result<CameraAiMutationResponse, ScheduleWireError> {
    match error {
        CameraAiMutationFailure::Expected { status, message } => {
            raw_error(status, &message, headers)
        }
        CameraAiMutationFailure::Unexpected => {
            raw_error(503, "Camera diagnostic operation failed", headers)
        }
    }
}

/// Use the ordinary WSF error envelope only for owner or confirmation middleware.
fn buffered_error(
    status: u16,
    message: &str,
    wsf_status: WsfStatus,
    rate_headers: Vec<Draft8Headers>,
) -> Result<CameraAiMutationResponse, ScheduleWireError> {
    let mut writer = ScheduleJsonWriter::new();
    writer.object(|object| {
        object.field("wsfStatus", |writer| write_wsf_status(writer, wsf_status))?;
        object.field("body", |writer| {
            writer.object(|object| object.string("error", message))
        })
    })?;
    Ok(CameraAiMutationResponse {
        status,
        rate_headers,
        x_robots_tag: Some("noindex, noarchive"),
        representation: writer.finish(),
        buffered: true,
    })
}

/// Write the exact source constructor order, retaining the prepared service object.
fn write_preview(
    writer: &mut ScheduleJsonWriter,
    preview: &CameraAiCropPreview,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.string("cameraId", &preview.camera_id)?;
        object.string("annotationDigest", &preview.annotation_digest)?;
        object.string("savedConfigJson", &preview.saved_config_json)?;
        object.field("source", |writer| {
            writer.object(|object| {
                object.string("imageBase64", &preview.source.image_base64)?;
                object.string("contentType", &preview.source.content_type)
            })
        })?;
        object.field("prepared", |writer| {
            write_ordered_object(writer, &preview.prepared)
        })
    })
}

/// Keep the service's decoded JavaScript object ordering, including runtime extra fields.
fn write_ordered_object(
    writer: &mut ScheduleJsonWriter,
    entries: &[(String, AdminConfirmationJsonValue)],
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        // the validated service projection retains every effective property in wire order
        for (key, value) in entries {
            object.field(key, |writer| write_value(writer, value))?;
        }
        Ok(())
    })
}

/// Serialize ordinary decoded response JSON with the existing exact scalar formatter.
fn write_value(
    writer: &mut ScheduleJsonWriter,
    value: &AdminConfirmationJsonValue,
) -> Result<(), ScheduleWireError> {
    match value {
        AdminConfirmationJsonValue::Null => writer.null(),
        AdminConfirmationJsonValue::Bool(value) => writer.boolean(*value),
        AdminConfirmationJsonValue::Number(value) => writer.number(*value),
        AdminConfirmationJsonValue::String(value) => writer.string(value),
        AdminConfirmationJsonValue::Array(entries) => writer.array(entries, write_value),
        AdminConfirmationJsonValue::Object(entries) => write_ordered_object(writer, entries),
    }
}

#[cfg(test)]
#[path = "camera_ai_mutation_tests.rs"]
mod tests;
