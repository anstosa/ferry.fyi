//! Compose the manual crop-preview service into the retained AI mutation route effects.
//!
//! Each crop call receives a new request-local effect owner, so no lock spans an await.

use core::future::Future;

use crate::http::{
    admin_typed_confirmation::{AdminConfirmationComparison, AdminConfirmationJsonValue},
    application_owner::{OwnerIdentity, OwnerIdentityEffects},
};

use super::{
    camera_ai_crop_service::{
        CameraAiCropServiceEffects, CameraAiCropServiceError, create_camera_ai_crop_preview,
    },
    camera_ai_mutation::{CameraAiCropPreview, CameraAiMutationEffects, CameraAiMutationFailure},
    camera_diagnostic_document_mutation::CameraDiagnosticJsonValue,
};

/// Supply one independent crop owner plus the retained durable run operations.
pub trait CameraAiMutationApplicationOwner {
    type CropEffects: CameraAiCropServiceEffects + Send;

    /// Create one request-local saved-config, preprocessor, and digest owner.
    fn crop_effects(&self) -> Self::CropEffects;

    /// Preserve the existing public preparation-error classification.
    fn classify_preparation_failure(
        error: <Self::CropEffects as CameraAiCropServiceEffects>::PreparationError,
    ) -> CameraAiMutationFailure;

    /// Delegate the tracked durable run start unchanged.
    fn start_diagnostic_run(
        &self,
    ) -> impl Future<Output = Result<String, CameraAiMutationFailure>> + Send;

    /// delegate one saved camera through the tracked durable run owner.
    fn start_camera_diagnostic_run<'effect>(
        &'effect self,
        camera_id: &'effect str,
    ) -> impl Future<Output = Result<String, CameraAiMutationFailure>> + Send + 'effect;

    /// Delegate the fenced diagnostic-history reset unchanged.
    fn reset_diagnostic_history(
        &self,
    ) -> impl Future<Output = Result<String, CameraAiMutationFailure>> + Send;
}

/// Bind existing identity/comparison ports to one retained AI diagnostic owner.
pub struct CameraAiMutationApplication<I, O> {
    identity: I,
    owner: O,
}

impl<I, O> CameraAiMutationApplication<I, O> {
    /// Construct one mutation composition without acquiring any physical resource.
    pub const fn new(identity: I, owner: O) -> Self {
        Self { identity, owner }
    }
}

impl<I: OwnerIdentityEffects, O> OwnerIdentityEffects for CameraAiMutationApplication<I, O> {
    type Error = I::Error;

    /// Delegate the owner cache clock unchanged.
    fn now_ms(&self) -> u64 {
        self.identity.now_ms()
    }

    /// Delegate the verified token's owner identity read unchanged.
    fn user_info<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        self.identity.user_info(access_token)
    }

    /// Delegate the existing owner compatibility read unchanged.
    fn user_email<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        self.identity.user_email(subject)
    }
}

impl<I: AdminConfirmationComparison, O> AdminConfirmationComparison
    for CameraAiMutationApplication<I, O>
{
    /// Delegate only the retained timing-safe comparison primitive.
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool {
        self.identity.timing_safe_equal(provided, expected)
    }
}

impl<I, O> CameraAiMutationEffects for CameraAiMutationApplication<I, O>
where
    I: OwnerIdentityEffects + AdminConfirmationComparison,
    O: CameraAiMutationApplicationOwner,
{
    /// Run the native crop service with one newly owned request-local effect set.
    fn crop_preview<'effect>(
        &'effect self,
        camera_id: &'effect str,
    ) -> impl Future<Output = Result<CameraAiCropPreview, CameraAiMutationFailure>> + Send + 'effect
    {
        let mut effects = self.owner.crop_effects();
        async move {
            let preview = create_camera_ai_crop_preview(camera_id, &mut effects)
                .await
                .map_err(map_crop_failure::<O>)?;
            Ok(CameraAiCropPreview {
                camera_id: preview.camera_id,
                annotation_digest: preview.annotation_digest,
                saved_config_json: preview.saved_config_json,
                source:
                    crate::contract::generated_camera_diagnostics::OpenaiCameraCropPreviewSource {
                        image_base64: preview.source.image_base64,
                        content_type: preview.source.content_type,
                    },
                prepared: preview
                    .prepared
                    .into_iter()
                    .map(|(key, value)| (key, confirmation_json(value)))
                    .collect(),
            })
        }
    }

    /// Delegate the actual tracked run start to its retained owner.
    fn start_run(&self) -> impl Future<Output = Result<String, CameraAiMutationFailure>> + Send {
        self.owner.start_diagnostic_run()
    }

    /// delegate the camera-scoped tracked run start to its retained owner.
    fn start_camera_run<'effect>(
        &'effect self,
        camera_id: &'effect str,
    ) -> impl Future<Output = Result<String, CameraAiMutationFailure>> + Send + 'effect {
        self.owner.start_camera_diagnostic_run(camera_id)
    }

    /// Delegate the actual fenced history reset to its retained owner.
    fn reset(&self) -> impl Future<Output = Result<String, CameraAiMutationFailure>> + Send {
        self.owner.reset_diagnostic_history()
    }
}

/// Translate only source-fixed crop errors while preserving preparation classification ownership.
fn map_crop_failure<O: CameraAiMutationApplicationOwner>(
    error: CameraAiCropServiceError<
        <O::CropEffects as CameraAiCropServiceEffects>::PreparationError,
    >,
) -> CameraAiMutationFailure {
    match error {
        CameraAiCropServiceError::Preparation(error) => O::classify_preparation_failure(error),
        fixed => CameraAiMutationFailure::Expected {
            status: fixed
                .status()
                .expect("non-preparation crop errors have fixed status"),
            message: fixed
                .message()
                .expect("non-preparation crop errors have fixed messages")
                .into(),
        },
    }
}

/// Convert one ordered preprocessor value without dropping nested runtime fields.
fn confirmation_json(value: CameraDiagnosticJsonValue) -> AdminConfirmationJsonValue {
    match value {
        CameraDiagnosticJsonValue::Null => AdminConfirmationJsonValue::Null,
        CameraDiagnosticJsonValue::Bool(value) => AdminConfirmationJsonValue::Bool(value),
        CameraDiagnosticJsonValue::Number(value) => AdminConfirmationJsonValue::Number(value),
        CameraDiagnosticJsonValue::String(value) => AdminConfirmationJsonValue::String(value),
        CameraDiagnosticJsonValue::Array(values) => {
            AdminConfirmationJsonValue::Array(values.into_iter().map(confirmation_json).collect())
        }
        CameraDiagnosticJsonValue::Object(fields) => AdminConfirmationJsonValue::Object(
            fields
                .into_iter()
                .map(|(key, value)| (key, confirmation_json(value)))
                .collect(),
        ),
    }
}

#[cfg(test)]
#[path = "camera_ai_crop_service_application_tests.rs"]
mod tests;
