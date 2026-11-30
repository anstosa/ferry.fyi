//! Exact post-render cache decision used by the TypeScript SSR runtime.

use super::document_cache::{CacheFailure, CandidateValidation};

/// Immutable ad and refresh-window state selected for one render attempt.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PostRenderAttempt<'a> {
    selected_ad_fingerprint: Option<&'a str>,
    selected_refresh_window_id: Option<&'a str>,
}

impl<'a> PostRenderAttempt<'a> {
    /// Captures the effective ad fingerprint and fixed refresh window used by a render.
    pub fn new(
        selected_ad_fingerprint: Option<&'a str>,
        selected_refresh_window_id: Option<&'a str>,
    ) -> Self {
        Self {
            selected_ad_fingerprint,
            selected_refresh_window_id,
        }
    }
}

/// Projection of `SsrRuntimeFill` needed by final candidate validation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RenderedCandidate {
    cacheable: bool,
}

impl RenderedCandidate {
    /// Captures whether the rendered snapshot may be retained.
    pub const fn new(cacheable: bool) -> Self {
        Self { cacheable }
    }
}

/// The runtime performs at most three attempts for a changed effective ad.
pub const MAX_INVALIDATED_AD_ATTEMPTS: usize = 3;

/// Replays the runtime's effective-ad check followed by its refresh-window gate.
pub fn validate_post_render_candidate<AdError, WindowError>(
    attempt: PostRenderAttempt<'_>,
    document: Option<&RenderedCandidate>,
    observe_effective_ad_fingerprint: impl FnOnce() -> Result<String, AdError>,
    observe_current_refresh_window_id: impl FnOnce() -> Result<String, WindowError>,
) -> CandidateValidation {
    // only an attempt with a selected serving binding performs the ad observation
    if let Some(selected_fingerprint) = attempt.selected_ad_fingerprint {
        // translate an unavailable authoritative observation into validation failure
        let observed_fingerprint = match observe_effective_ad_fingerprint() {
            Ok(fingerprint) => fingerprint,
            Err(_) => return CandidateValidation::ValidationError,
        };
        // a changed effective creative invalidates the candidate before window sampling
        if observed_fingerprint != selected_fingerprint {
            return CandidateValidation::Invalidated;
        }
    }
    // a clock or zone projection outage rejects the candidate without invalidation
    let current_window_id = match observe_current_refresh_window_id() {
        Ok(window_id) => window_id,
        Err(_) => return CandidateValidation::ValidationError,
    };
    CandidateValidation::ValidatedCandidate {
        may_commit: document.is_some_and(|candidate| candidate.cacheable)
            && attempt.selected_refresh_window_id == Some(current_window_id.as_str()),
    }
}

/// Returns the runtime's zero-based retry decision for an invalidated ad placement.
pub fn should_retry_invalidated_ad(
    attempt_index: usize,
    failure: Option<CacheFailure>,
    has_ad_placement_binding: bool,
) -> bool {
    has_ad_placement_binding
        && failure == Some(CacheFailure::Invalidated)
        && attempt_index < MAX_INVALIDATED_AD_ATTEMPTS - 1
}
