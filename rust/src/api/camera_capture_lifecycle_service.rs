//! Native start, stop and delete orchestration for camera capture runs.
//!
//! Every path, file, process and deletion capability remains in held ports. Native
//! code owns only source ordering, canonical identities, recorder intent and terminal
//! guards before projecting the existing capture summary.

use std::future::Future;

use crate::{
    contract::CameraDetectionAreasConfig,
    http::application_owner::{OwnerIdentity, OwnerIdentityEffects},
};

use super::{
    camera_capture_mutation::{
        CameraCaptureFailure, CameraCaptureMutationEffects, CameraCaptureRunRequest,
    },
    camera_capture_summary_service::{CameraCaptureRunFacts, project_capture_summary},
    camera_capture_validation::{CameraCaptureValidationEffects, valid_session_id},
    camera_diagnostic_reads::CameraCaptureRunSummary,
};

/// Expose only the canonical session identity of one repository-selected run.
pub trait CameraCaptureRunHandle {
    /// Return the exact directory-entry identity retained by the repository owner.
    fn session_id(&self) -> &str;
}

/// Select the recorder's mutually exclusive source completion argument.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CameraCaptureRecorderEnding {
    Once,
    StopAtEpochMilliseconds(f64),
}

/// Typed recorder intent before the held process owner constructs physical arguments.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraCaptureRecorderPlan<'request> {
    pub camera_ids: &'request [String],
    pub ending: CameraCaptureRecorderEnding,
    pub image_limit: f64,
    pub interval_seconds: f64,
    pub session_id: &'request str,
}

/// Held repository and recorder effects for the native lifecycle sequence.
pub trait CameraCaptureLifecycleEffects {
    type Error: Send;
    type Run: CameraCaptureRunHandle + Send;
    type Log: Send;
    type Recorder: Send;

    /// Preserve the source's recursive capture-root admission before exclusive creation.
    fn ensure_capture_root(&self) -> impl Future<Output = Result<(), Self::Error>> + Send;

    /// Exclusively create one canonical run and retain its physical capability.
    fn create_capture_run<'effect>(
        &'effect self,
        session_id: &'effect str,
    ) -> impl Future<Output = Result<Self::Run, Self::Error>> + Send + 'effect;

    /// Persist the exact pretty request document plus its final newline.
    fn write_capture_request<'effect>(
        &'effect self,
        run: &'effect Self::Run,
        request: &'effect CameraCaptureRunRequest,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'effect;

    /// Sample the source-equivalent `Date.now()` value after the request write.
    fn now_epoch_milliseconds(&self) -> f64;

    /// Open the retained append-only capture log before starting the recorder.
    fn open_capture_log<'effect>(
        &'effect self,
        run: &'effect Self::Run,
    ) -> impl Future<Output = Result<Self::Log, Self::Error>> + Send + 'effect;

    /// Start exactly one detached recorder from typed intent and retained capabilities.
    fn launch_recorder<'effect>(
        &'effect self,
        run: &'effect Self::Run,
        log: &'effect Self::Log,
        plan: CameraCaptureRecorderPlan<'effect>,
    ) -> impl Future<Output = Result<Self::Recorder, Self::Error>> + Send + 'effect;

    /// Release the recorder handle while leaving the detached process owned externally.
    fn detach_recorder(
        &self,
        recorder: Self::Recorder,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;

    /// Close the parent log capability on every post-open launch outcome.
    fn close_capture_log(
        &self,
        log: Self::Log,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;

    /// Read the source's four concurrent summary observations for this retained run.
    fn read_capture_run_facts<'effect>(
        &'effect self,
        run: &'effect Self::Run,
    ) -> impl Future<Output = Result<CameraCaptureRunFacts, Self::Error>> + Send + 'effect;

    /// Select one exact physical directory after canonical containment checks.
    fn select_existing_capture_run<'effect>(
        &'effect self,
        session_id: &'effect str,
    ) -> impl Future<Output = Result<Option<Self::Run>, Self::Error>> + Send + 'effect;

    /// Write the source's exact graceful-stop marker through the selected capability.
    fn write_stop_request<'effect>(
        &'effect self,
        run: &'effect Self::Run,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'effect;

    /// Return the optional session document's source-equivalent string status.
    fn read_capture_status<'effect>(
        &'effect self,
        run: &'effect Self::Run,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect;

    /// Recursively remove only the selected terminal run capability.
    fn remove_capture_run(
        &self,
        run: Self::Run,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;
}

/// Preserve physical failures separately from exact native lifecycle guards.
#[derive(Debug, PartialEq)]
pub enum CameraCaptureLifecycleError<E> {
    Effect(E),
    InvalidSessionId,
    CaptureRunDoesNotExist,
    StopBeforeDelete,
}

/// Validate, create, launch, close and summarize one capture in source order.
pub async fn start_camera_capture_run<E: CameraCaptureLifecycleEffects>(
    request: CameraCaptureRunRequest,
    effects: &E,
) -> Result<CameraCaptureRunSummary, CameraCaptureLifecycleError<E::Error>> {
    // retain the service's own identity guard even for an already validated request
    if !valid_session_id(&request.session_id) {
        return Err(CameraCaptureLifecycleError::InvalidSessionId);
    }
    effects
        .ensure_capture_root()
        .await
        .map_err(CameraCaptureLifecycleError::Effect)?;
    let run = effects
        .create_capture_run(&request.session_id)
        .await
        .map_err(CameraCaptureLifecycleError::Effect)?;
    // fail closed if a held repository violates its exact identity contract
    if run.session_id() != request.session_id || !valid_session_id(run.session_id()) {
        return Err(CameraCaptureLifecycleError::InvalidSessionId);
    }
    effects
        .write_capture_request(&run, &request)
        .await
        .map_err(CameraCaptureLifecycleError::Effect)?;
    let stop_at_epoch_milliseconds =
        effects.now_epoch_milliseconds() + request.duration_seconds * 1_000.0;
    // one image selects the source's flag while still preserving its clock sample
    let ending = if request.image_limit == 1.0 {
        CameraCaptureRecorderEnding::Once
    } else {
        CameraCaptureRecorderEnding::StopAtEpochMilliseconds(stop_at_epoch_milliseconds)
    };
    let plan = CameraCaptureRecorderPlan {
        camera_ids: &request.camera_ids,
        ending,
        image_limit: request.image_limit,
        interval_seconds: request.interval_seconds,
        session_id: &request.session_id,
    };
    let log = effects
        .open_capture_log(&run)
        .await
        .map_err(CameraCaptureLifecycleError::Effect)?;
    // detach only a successfully launched recorder before the unconditional close
    let launch = match effects.launch_recorder(&run, &log, plan).await {
        Ok(recorder) => effects.detach_recorder(recorder).await,
        Err(error) => Err(error),
    };
    let close = effects.close_capture_log(log).await;
    // JavaScript finally semantics let a close failure replace a launch failure
    close.map_err(CameraCaptureLifecycleError::Effect)?;
    launch.map_err(CameraCaptureLifecycleError::Effect)?;
    let facts = effects
        .read_capture_run_facts(&run)
        .await
        .map_err(CameraCaptureLifecycleError::Effect)?;
    // source summary reads cannot substitute facts from a different run capability
    if facts.session_id != request.session_id {
        return Err(CameraCaptureLifecycleError::CaptureRunDoesNotExist);
    }
    Ok(project_capture_summary(facts))
}

/// Select one contained run and write its graceful-stop marker.
pub async fn stop_camera_capture_run<E: CameraCaptureLifecycleEffects>(
    session_id: &str,
    effects: &E,
) -> Result<(), CameraCaptureLifecycleError<E::Error>> {
    let run = existing_capture_run(session_id, effects).await?;
    effects
        .write_stop_request(&run)
        .await
        .map_err(CameraCaptureLifecycleError::Effect)
}

/// Select one contained run, require a terminal status, then remove it.
pub async fn delete_camera_capture_run<E: CameraCaptureLifecycleEffects>(
    session_id: &str,
    effects: &E,
) -> Result<(), CameraCaptureLifecycleError<E::Error>> {
    let run = existing_capture_run(session_id, effects).await?;
    let status = effects
        .read_capture_status(&run)
        .await
        .map_err(CameraCaptureLifecycleError::Effect)?;
    // match the source's exact terminal-status allowlist before any removal
    if !matches!(status.as_deref(), Some("completed" | "failed" | "stopped")) {
        return Err(CameraCaptureLifecycleError::StopBeforeDelete);
    }
    effects
        .remove_capture_run(run)
        .await
        .map_err(CameraCaptureLifecycleError::Effect)
}

/// Validate an identity before selecting its exact contained physical directory.
async fn existing_capture_run<E: CameraCaptureLifecycleEffects>(
    session_id: &str,
    effects: &E,
) -> Result<E::Run, CameraCaptureLifecycleError<E::Error>> {
    // reject invalid route identities before any repository observation
    if !valid_session_id(session_id) {
        return Err(CameraCaptureLifecycleError::InvalidSessionId);
    }
    let Some(run) = effects
        .select_existing_capture_run(session_id)
        .await
        .map_err(CameraCaptureLifecycleError::Effect)?
    else {
        return Err(CameraCaptureLifecycleError::CaptureRunDoesNotExist);
    };
    // fail closed on a mismatched or noncanonical selected directory identity
    if run.session_id() != session_id || !valid_session_id(run.session_id()) {
        return Err(CameraCaptureLifecycleError::CaptureRunDoesNotExist);
    }
    Ok(run)
}

/// Held import operation composed without duplicating its separate service.
pub trait CameraCaptureImportEffects {
    /// Delegate one already authorized import to its existing terminal-run owner.
    fn import_capture<'effect>(
        &'effect self,
        session_id: &'effect str,
    ) -> impl Future<Output = Result<f64, CameraCaptureFailure>> + Send + 'effect;
}

/// Compose identity, validation, native lifecycle and retained import owners.
pub struct CameraCaptureLifecycleApplication<'a, I, V, L, M> {
    pub identity: &'a I,
    pub validation: &'a V,
    pub lifecycle: &'a L,
    pub imports: &'a M,
}

impl<I: OwnerIdentityEffects, V, L, M> OwnerIdentityEffects
    for CameraCaptureLifecycleApplication<'_, I, V, L, M>
{
    type Error = I::Error;

    /// Delegate the owner-cache clock unchanged.
    fn now_ms(&self) -> u64 {
        self.identity.now_ms()
    }

    /// Delegate the verified token's owner identity lookup.
    fn user_info<'effect>(
        &'effect self,
        token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        self.identity.user_info(token)
    }

    /// Delegate the owner compatibility email lookup.
    fn user_email<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        self.identity.user_email(subject)
    }
}

impl<I, V, L, M> CameraCaptureValidationEffects
    for CameraCaptureLifecycleApplication<'_, I, V, L, M>
where
    V: CameraCaptureValidationEffects<Error = CameraCaptureFailure>,
{
    type Error = CameraCaptureFailure;

    /// Delegate the current saved annotation read to its retained typed owner.
    fn read_saved_config(
        &self,
    ) -> impl Future<Output = Result<CameraDetectionAreasConfig, Self::Error>> + Send {
        self.validation.read_saved_config()
    }
}

impl<I, V, L, M> CameraCaptureMutationEffects for CameraCaptureLifecycleApplication<'_, I, V, L, M>
where
    I: OwnerIdentityEffects + Sync,
    V: CameraCaptureValidationEffects<Error = CameraCaptureFailure> + Sync,
    L: CameraCaptureLifecycleEffects<Error = CameraCaptureFailure> + Sync,
    M: CameraCaptureImportEffects + Sync,
{
    /// Execute the native start sequence behind the existing controller port.
    fn start_capture(
        &self,
        request: CameraCaptureRunRequest,
    ) -> impl Future<Output = Result<CameraCaptureRunSummary, CameraCaptureFailure>> + Send {
        let lifecycle = self.lifecycle;
        async move {
            start_camera_capture_run(request, lifecycle)
                .await
                .map_err(lifecycle_failure)
        }
    }

    /// Execute the native contained stop sequence behind the existing controller port.
    async fn stop_capture<'effect>(
        &'effect self,
        session_id: &'effect str,
    ) -> Result<(), CameraCaptureFailure> {
        stop_camera_capture_run(session_id, self.lifecycle)
            .await
            .map_err(lifecycle_failure)
    }

    /// Leave the separate import implementation with its retained owner.
    fn import_capture<'effect>(
        &'effect self,
        session_id: &'effect str,
    ) -> impl Future<Output = Result<f64, CameraCaptureFailure>> + Send + 'effect {
        self.imports.import_capture(session_id)
    }

    /// Execute the native terminal delete sequence behind the existing controller port.
    async fn delete_capture<'effect>(
        &'effect self,
        session_id: &'effect str,
    ) -> Result<(), CameraCaptureFailure> {
        delete_camera_capture_run(session_id, self.lifecycle)
            .await
            .map_err(lifecycle_failure)
    }
}

/// Convert native guards to their exact source-facing service errors without fallback text.
fn lifecycle_failure(
    error: CameraCaptureLifecycleError<CameraCaptureFailure>,
) -> CameraCaptureFailure {
    match error {
        CameraCaptureLifecycleError::Effect(error) => error,
        CameraCaptureLifecycleError::InvalidSessionId => {
            CameraCaptureFailure::Error("Invalid capture session id".into())
        }
        CameraCaptureLifecycleError::CaptureRunDoesNotExist => {
            CameraCaptureFailure::Error("Capture run does not exist".into())
        }
        CameraCaptureLifecycleError::StopBeforeDelete => {
            CameraCaptureFailure::Error("Stop the capture run before deleting its files".into())
        }
    }
}

#[cfg(test)]
#[path = "camera_capture_lifecycle_service_tests.rs"]
mod tests;
