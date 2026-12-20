//! Bind the native manual lifecycle owner to the retained camera-AI mutation application.
//!
//! Identity, confirmation, and crop-preview behavior remain owned by the existing
//! application composition. This adapter substitutes only the real native start/reset owner.

use core::future::Future;
use std::sync::Arc;

use crate::http::{
    admin_typed_confirmation::AdminConfirmationComparison,
    application_owner::{OwnerIdentity, OwnerIdentityEffects},
};

use super::{
    camera_ai_crop_service::CameraAiCropServiceEffects,
    camera_ai_crop_service_application::{
        CameraAiMutationApplication, CameraAiMutationApplicationOwner,
    },
    camera_ai_lifecycle_service::{
        CameraAiLifecycleEffects, CameraAiLifecycleFailure, CameraAiLifecycleService,
    },
    camera_ai_mutation::{CameraAiCropPreview, CameraAiMutationEffects, CameraAiMutationFailure},
};

/// Supply only request-local crop effects and their existing error classification.
pub trait CameraAiLifecycleCropOwner {
    type CropEffects: CameraAiCropServiceEffects + Send;

    /// Create one request-local saved-config, preprocessor, and digest owner.
    fn crop_effects(&self) -> Self::CropEffects;

    /// Preserve the retained public classification for preparation failures.
    fn classify_preparation_failure(
        error: <Self::CropEffects as CameraAiCropServiceEffects>::PreparationError,
    ) -> CameraAiMutationFailure;
}

/// Combine the retained crop owner with the completed native lifecycle service.
struct CameraAiLifecycleApplicationOwner<C, E>
where
    E: CameraAiLifecycleEffects,
{
    crop: C,
    lifecycle: Arc<CameraAiLifecycleService<E>>,
}

impl<C, E> CameraAiMutationApplicationOwner for CameraAiLifecycleApplicationOwner<C, E>
where
    C: CameraAiLifecycleCropOwner,
    E: CameraAiLifecycleEffects,
{
    type CropEffects = C::CropEffects;

    /// Delegate request-local crop ownership unchanged.
    fn crop_effects(&self) -> Self::CropEffects {
        self.crop.crop_effects()
    }

    /// Delegate the existing preparation-error policy unchanged.
    fn classify_preparation_failure(
        error: <Self::CropEffects as CameraAiCropServiceEffects>::PreparationError,
    ) -> CameraAiMutationFailure {
        C::classify_preparation_failure(error)
    }

    /// Await the native durable acknowledgement and preserve its public failure class.
    fn start_diagnostic_run(
        &self,
    ) -> impl Future<Output = Result<String, CameraAiMutationFailure>> + Send {
        let lifecycle = &self.lifecycle;
        async move { lifecycle.start().await.map_err(mutation_failure) }
    }

    /// await one camera-scoped durable acknowledgement and preserve its public failure class.
    fn start_camera_diagnostic_run<'effect>(
        &'effect self,
        camera_id: &'effect str,
    ) -> impl Future<Output = Result<String, CameraAiMutationFailure>> + Send + 'effect {
        let lifecycle = &self.lifecycle;
        async move {
            lifecycle
                .start_camera(camera_id)
                .await
                .map_err(mutation_failure)
        }
    }

    /// Abort and fence native diagnostic history through the lifecycle owner.
    fn reset_diagnostic_history(
        &self,
    ) -> impl Future<Output = Result<String, CameraAiMutationFailure>> + Send {
        let lifecycle = &self.lifecycle;
        async move { lifecycle.reset().await.map_err(mutation_failure) }
    }
}

/// Actual mutation effects with native lifecycle and retained request/identity behavior.
pub struct CameraAiLifecycleServiceApplication<I, C, E>
where
    E: CameraAiLifecycleEffects,
{
    application: CameraAiMutationApplication<I, CameraAiLifecycleApplicationOwner<C, E>>,
    lifecycle: Arc<CameraAiLifecycleService<E>>,
}

impl<I, C, E> CameraAiLifecycleServiceApplication<I, C, E>
where
    E: CameraAiLifecycleEffects,
{
    /// Compose already-owned identity, crop, and native lifecycle services.
    pub fn new(identity: I, crop: C, lifecycle: CameraAiLifecycleService<E>) -> Self {
        let lifecycle = Arc::new(lifecycle);
        Self {
            application: CameraAiMutationApplication::new(
                identity,
                CameraAiLifecycleApplicationOwner {
                    crop,
                    lifecycle: Arc::clone(&lifecycle),
                },
            ),
            lifecycle,
        }
    }

    /// Cancel and settle native lifecycle work before application resource release.
    pub async fn close(&self) -> Result<(), CameraAiLifecycleFailure> {
        self.lifecycle.close().await
    }
}

impl<I, C, E> OwnerIdentityEffects for CameraAiLifecycleServiceApplication<I, C, E>
where
    I: OwnerIdentityEffects,
    E: CameraAiLifecycleEffects,
{
    type Error = I::Error;

    /// Delegate the retained owner cache clock unchanged.
    fn now_ms(&self) -> u64 {
        self.application.now_ms()
    }

    /// Delegate the verified token's owner identity read unchanged.
    fn user_info<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        self.application.user_info(access_token)
    }

    /// Delegate the owner compatibility read unchanged.
    fn user_email<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        self.application.user_email(subject)
    }
}

impl<I, C, E> AdminConfirmationComparison for CameraAiLifecycleServiceApplication<I, C, E>
where
    I: AdminConfirmationComparison,
    E: CameraAiLifecycleEffects,
{
    /// Delegate only the retained timing-safe comparison primitive.
    fn timing_safe_equal(&self, provided: &[u8], expected: &[u8]) -> bool {
        self.application.timing_safe_equal(provided, expected)
    }
}

impl<I, C, E> CameraAiMutationEffects for CameraAiLifecycleServiceApplication<I, C, E>
where
    I: OwnerIdentityEffects + AdminConfirmationComparison,
    C: CameraAiLifecycleCropOwner,
    E: CameraAiLifecycleEffects,
{
    /// Reuse the retained request-local native crop composition unchanged.
    fn crop_preview<'effect>(
        &'effect self,
        camera_id: &'effect str,
    ) -> impl Future<Output = Result<CameraAiCropPreview, CameraAiMutationFailure>> + Send + 'effect
    {
        self.application.crop_preview(camera_id)
    }

    /// Delegate start to the completed native lifecycle service.
    fn start_run(&self) -> impl Future<Output = Result<String, CameraAiMutationFailure>> + Send {
        self.application.start_run()
    }

    /// delegate one saved camera to the completed native lifecycle service.
    fn start_camera_run<'effect>(
        &'effect self,
        camera_id: &'effect str,
    ) -> impl Future<Output = Result<String, CameraAiMutationFailure>> + Send + 'effect {
        self.application.start_camera_run(camera_id)
    }

    /// Delegate reset to the completed native lifecycle service.
    fn reset(&self) -> impl Future<Output = Result<String, CameraAiMutationFailure>> + Send {
        self.application.reset()
    }
}

/// Preserve exact expected failures and hide all unrelated lifecycle errors.
fn mutation_failure(error: CameraAiLifecycleFailure) -> CameraAiMutationFailure {
    match error {
        CameraAiLifecycleFailure::Expected { status, message } => {
            CameraAiMutationFailure::Expected { status, message }
        }
        CameraAiLifecycleFailure::Unexpected => CameraAiMutationFailure::Unexpected,
    }
}

#[cfg(test)]
#[path = "camera_ai_lifecycle_service_application_tests.rs"]
mod tests;
