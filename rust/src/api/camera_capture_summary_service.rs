//! Native capture-list selection and summary projection.
//!
//! The retained storage owner performs only the source's root admission, directory
//! listing and concurrent facts reads. Native code owns filtering, projection and
//! stable source collation; no recorder or image operations are performed here.

use std::{cmp::Ordering, future::Future};

use crate::http::application_owner::{OwnerIdentity, OwnerIdentityEffects};

use super::camera_capture_validation::valid_session_id;
use super::camera_diagnostic_reads::{
    CameraCaptureRunSummary, CameraDiagnosticDocument, CameraDiagnosticFrame,
    CameraDiagnosticReadEffects,
};

/// Directory facts from the held capture repository, in its enumeration order.
pub struct CameraCaptureDirectoryEntry {
    pub name: String,
    pub is_directory: bool,
}

/// The nullable request fields used by the original summary fallback.
#[derive(Default)]
pub struct CameraCaptureRequestFacts {
    pub camera_ids: Option<Vec<String>>,
    pub image_limit: Option<f64>,
    pub interval_seconds: Option<f64>,
}

/// The nullable current session fields selected by the source summary.
#[derive(Default)]
pub struct CameraCaptureSessionFacts {
    pub camera_ids: Option<Vec<String>>,
    pub started_at: Option<String>,
    pub duplicate_frames: Option<f64>,
    pub failed_frames: Option<f64>,
    pub image_limit: Option<f64>,
    pub imported_frames: Option<f64>,
    pub interval_seconds: Option<f64>,
    pub rounds_completed: Option<f64>,
    pub status: Option<String>,
    pub stored_frames: Option<f64>,
}

/// One complete observation of the existing request/session/frames/log reads.
pub struct CameraCaptureRunFacts {
    pub session_id: String,
    pub request: Option<CameraCaptureRequestFacts>,
    pub session: Option<CameraCaptureSessionFacts>,
    pub stored_bytes: f64,
    pub log_tail: String,
}

/// Held repository effects. No caller paths are accepted.
pub trait CameraCaptureListEffects {
    type Error: Send;

    /// Account for the source's recursive root admission before reading its entries.
    fn ensure_capture_root(&self) -> impl Future<Output = Result<(), Self::Error>> + Send;

    /// Read the capture root's directory entries with their actual type.
    fn list_capture_directory(
        &self,
    ) -> impl Future<Output = Result<Vec<CameraCaptureDirectoryEntry>, Self::Error>> + Send;

    /// Perform the source's concurrent optional request/session, frame-size and log-tail
    /// reads for exactly these canonical run IDs, preserving their order.
    fn read_capture_run_facts<'effect>(
        &'effect self,
        session_ids: &'effect [String],
    ) -> impl Future<Output = Result<Vec<CameraCaptureRunFacts>, Self::Error>> + Send + 'effect;

    /// Preserve the runtime's selected localeCompare policy without adding a collator.
    fn compare_capture_sort_keys(&self, left: &str, right: &str) -> Ordering;
}

/// A physical read failure or a violated batch-port identity contract.
#[derive(Debug, PartialEq)]
pub enum CameraCaptureListError<E> {
    Effect(E),
    UnexpectedFacts,
}

/// Select and summarize every canonical directory, then apply the source's stable sort.
pub async fn list_camera_capture_runs<E: CameraCaptureListEffects>(
    effects: &E,
) -> Result<Vec<CameraCaptureRunSummary>, CameraCaptureListError<E::Error>> {
    effects
        .ensure_capture_root()
        .await
        .map_err(CameraCaptureListError::Effect)?;
    let entries = effects
        .list_capture_directory()
        .await
        .map_err(CameraCaptureListError::Effect)?;
    let session_ids: Vec<_> = entries
        .into_iter()
        .filter(|entry| entry.is_directory && valid_session_id(&entry.name))
        .map(|entry| entry.name)
        .collect();
    // Promise.all on an empty list performs no repository summary reads.
    if session_ids.is_empty() {
        return Ok(Vec::new());
    }
    let facts = effects
        .read_capture_run_facts(&session_ids)
        .await
        .map_err(CameraCaptureListError::Effect)?;
    // Reject an inconsistent physical result instead of dropping or substituting runs.
    if facts.len() != session_ids.len()
        || facts
            .iter()
            .zip(&session_ids)
            .any(|(facts, id)| facts.session_id != *id)
    {
        return Err(CameraCaptureListError::UnexpectedFacts);
    }
    let mut summaries: Vec<_> = facts.into_iter().map(project_capture_summary).collect();
    // Stable sorting retains source directory order for equivalent collation keys.
    summaries
        .sort_by(|left, right| effects.compare_capture_sort_keys(sort_key(right), sort_key(left)));
    Ok(summaries)
}

/// Preserve source nullish fallbacks, including explicit empty arrays and zero counts.
pub fn project_capture_summary(facts: CameraCaptureRunFacts) -> CameraCaptureRunSummary {
    let request = facts.request.unwrap_or_default();
    let session = facts.session.unwrap_or_default();
    CameraCaptureRunSummary {
        camera_ids: session
            .camera_ids
            .or(request.camera_ids)
            .unwrap_or_default(),
        created_at: session.started_at,
        duplicate_frames: session.duplicate_frames.unwrap_or(0.0),
        failed_frames: session.failed_frames.unwrap_or(0.0),
        image_limit: session.image_limit.or(request.image_limit).unwrap_or(0.0),
        imported_frames: session.imported_frames.unwrap_or(0.0),
        interval_seconds: session
            .interval_seconds
            .or(request.interval_seconds)
            .unwrap_or(0.0),
        log_tail: facts.log_tail,
        rounds_completed: session.rounds_completed.unwrap_or(0.0),
        session_id: facts.session_id,
        status: session.status.unwrap_or_else(|| "starting".into()),
        stored_bytes: facts.stored_bytes,
        stored_frames: session.stored_frames.unwrap_or(0.0),
    }
}

/// Select the source's nullish timestamp/session fallback without normalizing text.
fn sort_key(summary: &CameraCaptureRunSummary) -> &str {
    summary.created_at.as_deref().unwrap_or(&summary.session_id)
}

/// The remaining raw document and manifest-frame owners, independent of capture summaries.
pub trait CameraDiagnosticFileEffects {
    type Error: Send;

    /// Return the exact stored document bytes for its typed identity.
    fn read_document(
        &self,
        document: CameraDiagnosticDocument,
    ) -> impl Future<Output = Result<Vec<u8>, Self::Error>> + Send;

    /// Return only a manifest-selected frame.
    fn read_benchmark_frame<'effect>(
        &'effect self,
        filename: &'effect str,
    ) -> impl Future<Output = Result<Option<CameraDiagnosticFrame>, Self::Error>> + Send + 'effect;
}

/// Compose the real capture list owner with existing raw document and identity owners.
pub struct CameraDiagnosticReadApplication<'a, I, D, C> {
    pub identity: &'a I,
    pub documents: &'a D,
    pub captures: &'a C,
}

impl<I: OwnerIdentityEffects, D, C> OwnerIdentityEffects
    for CameraDiagnosticReadApplication<'_, I, D, C>
{
    type Error = I::Error;

    /// Preserve the current owner-cache clock.
    fn now_ms(&self) -> u64 {
        self.identity.now_ms()
    }

    /// Delegate the verified token's identity lookup.
    fn user_info<'effect>(
        &'effect self,
        token: &'effect str,
    ) -> impl Future<Output = Result<OwnerIdentity, Self::Error>> + Send + 'effect {
        self.identity.user_info(token)
    }

    /// Delegate the owner compatibility lookup.
    fn user_email<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, Self::Error>> + Send + 'effect {
        self.identity.user_email(subject)
    }
}

/// Retain the exact owning boundary on a forwarded read failure.
#[derive(Debug)]
pub enum CameraDiagnosticReadApplicationError<D, C> {
    Document(D),
    Capture(CameraCaptureListError<C>),
}

impl<I, D, C> CameraDiagnosticReadEffects for CameraDiagnosticReadApplication<'_, I, D, C>
where
    D: CameraDiagnosticFileEffects + Sync,
    C: CameraCaptureListEffects + Sync,
{
    type Error = CameraDiagnosticReadApplicationError<D::Error, C::Error>;

    /// Forward the exact document bytes from the retained owner.
    fn read_document(
        &self,
        document: CameraDiagnosticDocument,
    ) -> impl Future<Output = Result<Vec<u8>, Self::Error>> + Send {
        let effect = self.documents.read_document(document);
        async move {
            effect
                .await
                .map_err(CameraDiagnosticReadApplicationError::Document)
        }
    }

    /// Execute native filtering, projection and sorting instead of a delegated list handler.
    fn list_capture_runs(
        &self,
    ) -> impl Future<Output = Result<Vec<CameraCaptureRunSummary>, Self::Error>> + Send {
        let captures = self.captures;
        async move {
            list_camera_capture_runs(captures)
                .await
                .map_err(CameraDiagnosticReadApplicationError::Capture)
        }
    }

    /// Forward a selected frame from its retained manifest owner.
    fn read_benchmark_frame<'effect>(
        &'effect self,
        filename: &'effect str,
    ) -> impl Future<Output = Result<Option<CameraDiagnosticFrame>, Self::Error>> + Send + 'effect
    {
        let effect = self.documents.read_benchmark_frame(filename);
        async move {
            effect
                .await
                .map_err(CameraDiagnosticReadApplicationError::Document)
        }
    }
}

#[cfg(test)]
#[path = "camera_capture_summary_service_tests.rs"]
mod tests;
