//! Bind the native status owner to the existing camera-AI read application port.

use core::future::Future;

use crate::{
    api::camera_ai_read_application::{
        CameraAiArtifactReply, CameraAiExpectedFailure, CameraAiReadEffects,
    },
    contract::generated_camera_diagnostics::{OpenaiDiagnosticRun, OpenaiDiagnosticStatus},
    http::application_owner::{OwnerIdentity, OwnerIdentityEffects},
};

use super::camera_ai_status_service::{CameraAiStatusEffects, CameraAiStatusService};

/// existing read effects with native status ownership substituted in place
pub struct CameraAiReadStatusAdapter<S: CameraAiStatusEffects, R> {
    status: CameraAiStatusService<S>,
    retained: R,
}

impl<S: CameraAiStatusEffects, R> CameraAiReadStatusAdapter<S, R> {
    /// bind one native status owner and the retained non-status read owner
    pub const fn new(status: CameraAiStatusService<S>, retained: R) -> Self {
        Self { status, retained }
    }

    /// recover both owners after application shutdown
    pub fn into_parts(self) -> (CameraAiStatusService<S>, R) {
        (self.status, self.retained)
    }
}

impl<S, R> OwnerIdentityEffects for CameraAiReadStatusAdapter<S, R>
where
    S: CameraAiStatusEffects<Error = R::Error>,
    R: CameraAiReadEffects,
{
    type Error = R::Error;

    /// delegate the retained owner clock without status storage access
    fn now_ms(&self) -> u64 {
        self.retained.now_ms()
    }

    /// delegate the retained user-info owner boundary
    fn user_info<'effect>(
        &'effect self,
        access_token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        self.retained.user_info(access_token)
    }

    /// delegate the retained management compatibility boundary
    fn user_email<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        self.retained.user_email(subject)
    }
}

impl<S, R> CameraAiReadEffects for CameraAiReadStatusAdapter<S, R>
where
    S: CameraAiStatusEffects<Error = R::Error> + Sync,
    R: CameraAiReadEffects,
{
    /// preserve the retained read owner's expected-failure classification
    fn expected_failure(error: &Self::Error) -> Option<CameraAiExpectedFailure<'_>> {
        R::expected_failure(error)
    }

    /// execute native status while sharing one lock-free initialization receipt
    fn status<'effect>(
        &'effect self,
        cursor: Option<&'effect str>,
        limit: Option<u8>,
    ) -> impl Future<Output = Result<OpenaiDiagnosticStatus, Self::Error>> + Send + 'effect {
        self.status.status(cursor, limit)
    }

    /// delegate one retained run read unchanged
    fn get_run<'effect>(
        &'effect self,
        run_id: &'effect str,
    ) -> impl Future<Output = Result<OpenaiDiagnosticRun, Self::Error>> + Send + 'effect {
        self.retained.get_run(run_id)
    }

    /// delegate one retained artifact read unchanged
    fn read_artifact<'effect>(
        &'effect self,
        run_id: &'effect str,
        artifact_id: &'effect str,
    ) -> impl Future<Output = Result<CameraAiArtifactReply, Self::Error>> + Send + 'effect {
        self.retained.read_artifact(run_id, artifact_id)
    }
}

#[cfg(test)]
#[path = "camera_ai_status_service_adapter_tests.rs"]
mod tests;
