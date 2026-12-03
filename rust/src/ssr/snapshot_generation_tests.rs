#![allow(dead_code)]

mod document_cache;
mod snapshot_generation;

use std::cell::Cell;
use std::sync::atomic::{AtomicUsize, Ordering};

use document_cache::{
    CacheFailure, CacheOutcome, CandidateValidation, DocumentCache, DocumentCacheKey,
    DocumentCacheRequest, DocumentKind, HostProfile,
};
use snapshot_generation::{
    MAX_INVALIDATED_AD_ATTEMPTS, PostRenderAttempt, RenderedCandidate, should_retry_invalidated_ad,
    validate_post_render_candidate,
};

/// Builds the exact dynamic cache identity needed by the post-render gate.
fn dynamic_key(window: &str, fingerprint: Option<&str>) -> DocumentCacheKey {
    DocumentCacheKey {
        ad_fingerprint: fingerprint.map(str::to_owned),
        canonical_path: "/".to_owned(),
        host_profile: HostProfile::FerryFyi,
        kind: DocumentKind::Dynamic,
        normalized_query: String::new(),
        refresh_window_id: Some(window.to_owned()),
    }
}

/// Builds an enabled request with the selected persistence policy.
fn request(key: &DocumentCacheKey, cache_enabled: bool) -> DocumentCacheRequest<'_> {
    DocumentCacheRequest {
        cache_enabled,
        enabled: true,
        key,
    }
}

// validate stable ad output before admitting the matching refresh window
#[test]
fn stable_ad_and_refresh_window_admit_a_cacheable_candidate() {
    let ad_reads = Cell::new(0);
    let window_reads = Cell::new(0);
    let candidate = RenderedCandidate::new(true);
    let decision = validate_post_render_candidate(
        PostRenderAttempt::new(Some("fingerprint-a"), Some("window-a")),
        Some(&candidate),
        // observe the effective ad after rendering
        || {
            ad_reads.set(ad_reads.get() + 1);
            Ok::<_, ()>("fingerprint-a".to_owned())
        },
        // observe the current refresh window after the ad remains stable
        || {
            window_reads.set(window_reads.get() + 1);
            Ok::<_, ()>("window-a".to_owned())
        },
    );
    assert_eq!(
        decision,
        CandidateValidation::ValidatedCandidate { may_commit: true }
    );
    assert_eq!(ad_reads.get(), 1);
    assert_eq!(window_reads.get(), 1);
}

// invalidate changed ad output without sampling a refresh window
#[test]
fn changed_ad_fingerprint_invalidates_before_window_observation() {
    let window_reads = Cell::new(0);
    let candidate = RenderedCandidate::new(true);
    let decision = validate_post_render_candidate(
        PostRenderAttempt::new(Some("fingerprint-a"), Some("window-a")),
        Some(&candidate),
        // observe a changed effective creative
        || Ok::<_, ()>("fingerprint-b".to_owned()),
        // count any incorrect window observation after invalidation
        || {
            window_reads.set(window_reads.get() + 1);
            Ok::<_, ()>("window-a".to_owned())
        },
    );
    assert_eq!(decision, CandidateValidation::Invalidated);
    assert_eq!(window_reads.get(), 0);
}

// hide changed-ad candidate bytes at the document cache boundary
#[test]
fn changed_ad_candidate_is_rejected_by_the_cache() {
    let cache = DocumentCache::default();
    let key = dynamic_key("window-a", Some("fingerprint-a"));
    let candidate = RenderedCandidate::new(true);
    // bind final validation to a changed effective creative
    let validate = |document: Option<&String>| {
        Ok(validate_post_render_candidate(
            PostRenderAttempt::new(Some("fingerprint-a"), Some("window-a")),
            document.map(|_| &candidate),
            // observe the changed effective ad fingerprint
            || Ok::<_, ()>("fingerprint-b".to_owned()),
            // this effect must remain unused after invalidation
            || Ok::<_, ()>("window-a".to_owned()),
        ))
    };
    let result = cache
        .get_or_create(
            request(&key, true),
            // render one candidate that must not escape invalidation
            || Ok("changed candidate".to_owned()),
            Some(&validate),
        )
        .expect("changed-ad result");
    assert_eq!(result.outcome, CacheOutcome::Failed);
    assert_eq!(result.failure, Some(CacheFailure::Invalidated));
    assert!(result.document.is_none());
    assert_eq!(cache.sizes().dynamic, 0);
}

// translate effective-ad observation failure without sampling a refresh window
#[test]
fn ad_observation_failure_becomes_validation_error() {
    let window_reads = Cell::new(0);
    let candidate = RenderedCandidate::new(true);
    let decision = validate_post_render_candidate(
        PostRenderAttempt::new(Some("fingerprint-a"), Some("window-a")),
        Some(&candidate),
        // fail the authoritative effective-ad observation
        || Err::<String, _>("unavailable"),
        // count any incorrect window observation after the error
        || {
            window_reads.set(window_reads.get() + 1);
            Ok::<_, ()>("window-a".to_owned())
        },
    );
    assert_eq!(decision, CandidateValidation::ValidationError);
    assert_eq!(window_reads.get(), 0);
}

// translate refresh-window projection failure after a stable ad observation
#[test]
fn refresh_window_failure_becomes_validation_error() {
    let ad_reads = Cell::new(0);
    let window_reads = Cell::new(0);
    let candidate = RenderedCandidate::new(true);
    let decision = validate_post_render_candidate(
        PostRenderAttempt::new(Some("fingerprint-a"), Some("window-a")),
        Some(&candidate),
        // preserve the stable ad decision before sampling the clock boundary
        || {
            ad_reads.set(ad_reads.get() + 1);
            Ok::<_, ()>("fingerprint-a".to_owned())
        },
        // fail the current refresh-window projection
        || {
            window_reads.set(window_reads.get() + 1);
            Err::<String, _>("outside reviewed range")
        },
    );
    assert_eq!(decision, CandidateValidation::ValidationError);
    assert_eq!(ad_reads.get(), 1);
    assert_eq!(window_reads.get(), 1);
}

// skip the ad effect when this attempt has no relevant serving binding
#[test]
fn no_ad_binding_skips_observation_and_still_checks_the_window() {
    let ad_reads = Cell::new(0);
    let window_reads = Cell::new(0);
    let candidate = RenderedCandidate::new(true);
    let decision = validate_post_render_candidate(
        PostRenderAttempt::new(None, Some("window-a")),
        Some(&candidate),
        // count any incorrect ad observation without a binding
        || {
            ad_reads.set(ad_reads.get() + 1);
            Ok::<_, ()>("unreachable".to_owned())
        },
        // observe the dynamic route's current refresh window
        || {
            window_reads.set(window_reads.get() + 1);
            Ok::<_, ()>("window-a".to_owned())
        },
    );
    assert_eq!(
        decision,
        CandidateValidation::ValidatedCandidate { may_commit: true }
    );
    assert_eq!(ad_reads.get(), 0);
    assert_eq!(window_reads.get(), 1);
}

// return crossed-window and uncacheable output without retaining it
#[test]
fn noncommitting_decisions_preserve_output_without_cache_publication() {
    let cases = [(true, "window-b"), (false, "window-a")];
    // cover the independent refresh-window and candidate-cacheability gates
    for (cacheable, current_window) in cases {
        let cache = DocumentCache::default();
        let key = dynamic_key("window-a", None);
        let candidate = RenderedCandidate::new(cacheable);
        // validate the rendered fill with no relevant ad binding
        let validate = |document: Option<&String>| {
            Ok(validate_post_render_candidate(
                PostRenderAttempt::new(None, Some("window-a")),
                document.map(|_| &candidate),
                // this effect must remain unused without an ad binding
                || Ok::<_, ()>("unreachable".to_owned()),
                // return the case's post-render refresh window
                || Ok::<_, ()>(current_window.to_owned()),
            ))
        };
        let result = cache
            .get_or_create(
                request(&key, true),
                // render one visible candidate document
                || Ok("visible candidate".to_owned()),
                Some(&validate),
            )
            .expect("noncommitting result");
        assert_eq!(result.outcome, CacheOutcome::Miss);
        assert_eq!(
            result.document.as_deref().map(String::as_str),
            Some("visible candidate")
        );
        assert_eq!(cache.sizes().dynamic, 0);
    }
}

// final-validate a stable ad even while persistence is disabled
#[test]
fn cache_disabled_fill_still_observes_the_effective_ad() {
    let cache = DocumentCache::default();
    let key = dynamic_key("window-a", Some("fingerprint-a"));
    let candidate = RenderedCandidate::new(true);
    let ad_reads = AtomicUsize::new(0);
    // bind the cache callback to the attempt's final observations
    let validate = |document: Option<&String>| {
        Ok(validate_post_render_candidate(
            PostRenderAttempt::new(Some("fingerprint-a"), Some("window-a")),
            document.map(|_| &candidate),
            // observe the stable effective creative
            || {
                ad_reads.fetch_add(1, Ordering::SeqCst);
                Ok::<_, ()>("fingerprint-a".to_owned())
            },
            // observe the matching fixed refresh window
            || Ok::<_, ()>("window-a".to_owned()),
        ))
    };
    let result = cache
        .get_or_create(
            request(&key, false),
            // render one temporary candidate document
            || Ok("temporary candidate".to_owned()),
            Some(&validate),
        )
        .expect("cache-disabled result");
    assert_eq!(result.outcome, CacheOutcome::CacheBypassed);
    assert_eq!(
        result.document.as_deref().map(String::as_str),
        Some("temporary candidate")
    );
    assert_eq!(ad_reads.load(Ordering::SeqCst), 1);
    assert_eq!(cache.sizes().dynamic, 0);
}

// cap retries at three total attempts and only for invalidated ad placement work
#[test]
fn retries_only_invalidated_ad_placements_for_three_total_attempts() {
    let mut attempts = 0;
    // model the runtime's zero-based attempt loop until the retry decision stops it
    loop {
        let attempt_index = attempts;
        attempts += 1;
        // stop after the same invalidated-ad decision used by the runtime
        if !should_retry_invalidated_ad(attempt_index, Some(CacheFailure::Invalidated), true) {
            break;
        }
    }
    assert_eq!(attempts, MAX_INVALIDATED_AD_ATTEMPTS);
    let other_failures = [
        None,
        Some(CacheFailure::Capacity),
        Some(CacheFailure::Load),
        Some(CacheFailure::Validation),
    ];
    // reject every cache outcome other than explicit invalidation
    for failure in other_failures {
        assert!(!should_retry_invalidated_ad(0, failure, true));
    }
    assert!(!should_retry_invalidated_ad(
        0,
        Some(CacheFailure::Invalidated),
        false,
    ));
    assert!(!should_retry_invalidated_ad(
        MAX_INVALIDATED_AD_ATTEMPTS,
        Some(CacheFailure::Invalidated),
        true,
    ));
}
