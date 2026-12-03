#![allow(dead_code)]

// use the same canonical routing module as the unified source graph
#[path = "../contract/ssr_routing_source.rs"]
pub mod contract;

mod canonical_resolver;
mod document_admission;
mod document_cache;
mod document_cache_fill;
mod query_policy;
mod route_match;
mod snapshot_generation;
mod snapshot_identity;

use canonical_resolver::{CanonicalAdPlacementBinding, CanonicalAdRouteIdentity};
use document_admission::PublicDocumentPlan;
use document_cache::{CacheFailure, CacheOutcome, DocumentCache, HostProfile};
use document_cache_fill::{
    AdServingCreative, AdServingReadError, AdServingState, AdValidationOutcome,
    DocumentFillEffectError, DocumentFillErrorClass, FilledPublicDocument,
    PublicDocumentFillAttempt, PublicDocumentFillEffects, PublicDocumentFillResult, RefreshWindow,
    RefreshWindowClass, RefreshWindowReadError, coordinate_public_document_fill,
};
use route_match::{ParsedPublicUrl, StaticTerminalResolver, match_public_ssr_route};
use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

type FillResult = Result<FilledPublicDocument<String>, DocumentFillEffectError>;
type ServingResult = Result<AdServingState<String>, AdServingReadError>;

struct Effects {
    ad_available: bool,
    clock: Mutex<VecDeque<i64>>,
    fill_calls: AtomicUsize,
    fill_results: Mutex<VecDeque<FillResult>>,
    observed_attempts: Mutex<Vec<String>>,
    serving_calls: AtomicUsize,
    serving_results: Mutex<VecDeque<ServingResult>>,
    window_calls: AtomicUsize,
    window_error: Option<(usize, RefreshWindowReadError)>,
}

impl Effects {
    /// build one inert effect port from ordered clock, serving and fill results
    fn new(clocks: &[i64], serving: Vec<ServingResult>, fills: Vec<FillResult>) -> Self {
        Self {
            ad_available: true,
            clock: Mutex::new(clocks.iter().copied().collect()),
            fill_calls: AtomicUsize::new(0),
            fill_results: Mutex::new(fills.into()),
            observed_attempts: Mutex::new(Vec::new()),
            serving_calls: AtomicUsize::new(0),
            serving_results: Mutex::new(serving.into()),
            window_calls: AtomicUsize::new(0),
            window_error: None,
        }
    }

    /// disable the optional authoritative ad-serving effect
    fn without_ad_port(mut self) -> Self {
        self.ad_available = false;
        self
    }

    /// fail one selected refresh-window projection call
    fn with_window_error(mut self, call: usize, error: RefreshWindowReadError) -> Self {
        self.window_error = Some((call, error));
        self
    }
}

impl PublicDocumentFillEffects<String> for Effects {
    type Creative = String;

    /// expose whether the inert serving-state port is installed
    fn ad_serving_available(&self) -> bool {
        self.ad_available
    }

    /// pop one deterministic content-clock sample
    fn clock_millis(&self) -> i64 {
        self.clock
            .lock()
            .expect("clock lock")
            .pop_front()
            .expect("clock fixture")
    }

    /// keep serving decisions on a separate deterministic clock
    fn serving_clock_millis(&self) -> i64 {
        500
    }

    /// split fixture time at one deterministic refresh boundary
    fn refresh_window_at(
        &self,
        epoch_millis: i64,
    ) -> Result<RefreshWindow, RefreshWindowReadError> {
        let call = self.window_calls.fetch_add(1, Ordering::SeqCst) + 1;
        // inject only the selected typed projection failure
        if let Some((error_call, error)) = self.window_error
            && error_call == call
        {
            return Err(error);
        }
        // times before the fixture boundary use the morning window
        Ok(if epoch_millis < 100 {
            RefreshWindow {
                classification: RefreshWindowClass::Morning0300,
                id: "window-a".to_owned(),
            }
        } else {
            RefreshWindow {
                classification: RefreshWindowClass::Afternoon1500,
                id: "window-b".to_owned(),
            }
        })
    }

    /// pop one authoritative serving-state result
    fn resolve_ad_serving_state(
        &self,
        _placement_key: &str,
        _now_millis: i64,
    ) -> Result<AdServingState<Self::Creative>, AdServingReadError> {
        self.serving_calls.fetch_add(1, Ordering::SeqCst);
        self.serving_results
            .lock()
            .expect("serving lock")
            .pop_front()
            .expect("serving fixture")
    }

    /// record immutable attempt metadata and pop one opaque fill result
    fn fill(
        &self,
        attempt: PublicDocumentFillAttempt<'_, Self::Creative>,
    ) -> Result<FilledPublicDocument<String>, DocumentFillEffectError> {
        self.fill_calls.fetch_add(1, Ordering::SeqCst);
        let fingerprint = attempt
            .ad_serving_binding
            .as_ref()
            .map_or("-", |binding| binding.fingerprint);
        let placement = attempt
            .ad_serving_binding
            .as_ref()
            .map_or("-", |binding| binding.canonical.placement_key.as_str());
        let window = attempt
            .refresh_window
            .map_or("-", |window| window.id.as_str());
        self.observed_attempts
            .lock()
            .expect("attempt lock")
            .push(format!(
                "{}|{}|{}|{}",
                attempt.fixed_clock_millis, placement, fingerprint, window
            ));
        self.fill_results
            .lock()
            .expect("fill lock")
            .pop_front()
            .expect("fill fixture")
    }
}

/// construct one admitted canonical public route plan
fn plan(pathname: &str, with_ad_binding: bool) -> PublicDocumentPlan {
    let matched = match_public_ssr_route(
        ParsedPublicUrl {
            hostname: "ferry.fyi",
            pathname,
            raw_search: "",
        },
        Some(StaticTerminalResolver),
    )
    .expect("public route match");
    let ad_placement_binding = with_ad_binding.then(|| CanonicalAdPlacementBinding {
        placement_key: "home".to_owned(),
        route_identity: CanonicalAdRouteIdentity {
            arrival_terminal_id: None,
            canonical_path: matched.canonical_path.clone(),
            departure_terminal_id: None,
            route_id: matched.route.id,
        },
    });
    PublicDocumentPlan {
        ad_placement_binding,
        host: HostProfile::FerryFyi,
        matched,
    }
}

/// construct one valid lowercase fingerprint
fn fingerprint(value: char) -> String {
    std::iter::repeat_n(value, 64).collect()
}

/// construct one valid authoritative home state
fn serving(value: char) -> ServingResult {
    Ok(AdServingState {
        creative: Some(AdServingCreative {
            placement_key: "home".to_owned(),
            value: format!("creative-{value}"),
        }),
        fingerprint: fingerprint(value),
        placement_key: "home".to_owned(),
    })
}

/// construct one successful opaque fill
fn filled(value: &str, cacheable: bool) -> FillResult {
    Ok(FilledPublicDocument {
        cacheable,
        completed_at_millis: 20,
        document: value.to_owned(),
        rendered_at_millis: 10,
    })
}

/// expose a successful result's document and metadata
fn served(
    result: PublicDocumentFillResult<String>,
) -> (String, document_cache_fill::DocumentFillMetadata) {
    let PublicDocumentFillResult::Served { document, metadata } = result else {
        panic!("expected served document");
    };
    (document.document.clone(), metadata)
}

/// stable ad state produces one miss followed by a state-qualified hit
#[test]
fn stable_ad_fill_misses_then_hits_with_exact_effect_counts() {
    let cache = DocumentCache::default();
    let effects = Effects::new(
        &[0, 0, 0],
        vec![serving('a'), serving('a'), serving('a')],
        vec![filled("first", true)],
    );
    let plan = plan("/", true);
    let (first, first_metadata) = served(coordinate_public_document_fill(
        &plan, true, &cache, &effects,
    ));
    let (second, second_metadata) = served(coordinate_public_document_fill(
        &plan, true, &cache, &effects,
    ));
    assert_eq!(first, "first");
    assert_eq!(second, "first");
    assert_eq!(first_metadata.cache_outcome, CacheOutcome::Miss);
    assert_eq!(first_metadata.ad_resolution_count, 2);
    assert_eq!(first_metadata.snapshot_load_count, 1);
    assert_eq!(first_metadata.render_count, 1);
    assert_eq!(second_metadata.cache_outcome, CacheOutcome::Hit);
    assert_eq!(second_metadata.ad_resolution_count, 1);
    assert_eq!(second_metadata.snapshot_load_count, 0);
    assert_eq!(second_metadata.render_count, 0);
    assert_eq!(effects.fill_calls.load(Ordering::SeqCst), 1);
}

/// changing ad state retries exactly twice and never exposes rejected bytes
#[test]
fn changed_ad_state_caps_at_three_failed_attempts() {
    let cache = DocumentCache::default();
    let effects = Effects::new(
        &[0, 0, 0, 0, 0, 0],
        vec![
            serving('a'),
            serving('b'),
            serving('a'),
            serving('b'),
            serving('a'),
            serving('b'),
        ],
        vec![
            filled("rejected-a", true),
            filled("rejected-b", true),
            filled("rejected-c", true),
        ],
    );
    let PublicDocumentFillResult::Failed { metadata } =
        coordinate_public_document_fill(&plan("/", true), true, &cache, &effects)
    else {
        panic!("changed candidates must fail");
    };
    assert_eq!(metadata.cache_failure, Some(CacheFailure::Invalidated));
    assert_eq!(metadata.ad_resolution_count, 6);
    assert_eq!(metadata.ad_retry_count, 2);
    assert_eq!(metadata.ad_validation_outcome, AdValidationOutcome::Changed);
    assert_eq!(metadata.snapshot_load_count, 3);
    assert_eq!(metadata.render_count, 3);
    assert_eq!(metadata.error_class, Some(DocumentFillErrorClass::Unknown));
    assert_eq!(cache.sizes().dynamic, 0);
}

/// an initial serving outage never falls back to a previously cached document
#[test]
fn serving_failure_does_not_expose_a_warm_cache_entry() {
    let cache = DocumentCache::default();
    let warm = Effects::new(
        &[0, 0],
        vec![serving('a'), serving('a')],
        vec![filled("cached-private-bytes", true)],
    );
    let plan = plan("/", true);
    let _ = served(coordinate_public_document_fill(&plan, true, &cache, &warm));
    assert_eq!(cache.sizes().dynamic, 1);
    let failed = Effects::new(&[0], vec![Err(AdServingReadError::Loader)], Vec::new());
    let PublicDocumentFillResult::Failed { metadata } =
        coordinate_public_document_fill(&plan, true, &cache, &failed)
    else {
        panic!("serving outage must not return cached bytes");
    };
    assert_eq!(metadata.cache_outcome, CacheOutcome::Failed);
    assert_eq!(metadata.error_class, Some(DocumentFillErrorClass::Loader));
    assert_eq!(failed.fill_calls.load(Ordering::SeqCst), 0);
}

/// final ad validation failure rejects the candidate without retrying
#[test]
fn final_ad_validation_error_fails_without_retry() {
    let cache = DocumentCache::default();
    let effects = Effects::new(
        &[0],
        vec![serving('a'), Err(AdServingReadError::Integrity)],
        vec![filled("rejected", true)],
    );
    let PublicDocumentFillResult::Failed { metadata } =
        coordinate_public_document_fill(&plan("/", true), true, &cache, &effects)
    else {
        panic!("validation error must fail");
    };
    assert_eq!(metadata.cache_failure, Some(CacheFailure::Validation));
    assert_eq!(
        metadata.error_class,
        Some(DocumentFillErrorClass::Integrity)
    );
    assert_eq!(metadata.ad_validation_outcome, AdValidationOutcome::Error);
    assert_eq!(metadata.ad_resolution_count, 2);
    assert_eq!(metadata.ad_retry_count, 0);
    assert_eq!(cache.sizes().dynamic, 0);
}

/// a crossed refresh boundary serves but does not retain the old candidate
#[test]
fn crossed_dynamic_window_returns_without_cache_publication() {
    let cache = DocumentCache::default();
    let effects = Effects::new(
        &[0, 100, 100, 100],
        Vec::new(),
        vec![filled("old-window", true), filled("new-window", true)],
    );
    let plan = plan("/today", false);
    let (old, old_metadata) = served(coordinate_public_document_fill(
        &plan, true, &cache, &effects,
    ));
    assert_eq!(old, "old-window");
    assert_eq!(old_metadata.cache_outcome, CacheOutcome::Miss);
    assert_eq!(cache.sizes().dynamic, 0);
    let (new, new_metadata) = served(coordinate_public_document_fill(
        &plan, true, &cache, &effects,
    ));
    assert_eq!(new, "new-window");
    assert_eq!(new_metadata.cache_outcome, CacheOutcome::Miss);
    assert_eq!(cache.sizes().dynamic, 1);
}

/// cache-disabled fills still validate ad state without retaining output
#[test]
fn cache_disabled_fill_still_runs_final_validation() {
    let cache = DocumentCache::default();
    let effects = Effects::new(
        &[0, 0],
        vec![serving('a'), serving('a')],
        vec![filled("temporary", true)],
    );
    let (_, metadata) = served(coordinate_public_document_fill(
        &plan("/", true),
        false,
        &cache,
        &effects,
    ));
    assert_eq!(metadata.cache_outcome, CacheOutcome::CacheBypassed);
    assert_eq!(metadata.ad_resolution_count, 2);
    assert_eq!(cache.sizes().dynamic, 0);
}

/// static documents skip refresh and ad validation and reuse their cache entry
#[test]
fn static_fill_uses_the_static_cache_partition() {
    let cache = DocumentCache::default();
    let effects = Effects::new(&[0, 0], Vec::new(), vec![filled("about", true)]);
    let plan = plan("/about", false);
    let (_, first) = served(coordinate_public_document_fill(
        &plan, true, &cache, &effects,
    ));
    let (_, second) = served(coordinate_public_document_fill(
        &plan, true, &cache, &effects,
    ));
    assert_eq!(first.cache_outcome, CacheOutcome::Miss);
    assert_eq!(second.cache_outcome, CacheOutcome::Hit);
    assert_eq!(first.refresh_window, None);
    assert_eq!(effects.serving_calls.load(Ordering::SeqCst), 0);
    assert_eq!(effects.fill_calls.load(Ordering::SeqCst), 1);
    assert_eq!(cache.sizes().static_entries, 1);
}

/// malformed serving identities fail as integrity errors before any fill
#[test]
fn invalid_serving_identity_never_reaches_the_fill_port() {
    let invalid = [
        AdServingState {
            creative: None,
            fingerprint: "short".to_owned(),
            placement_key: "home".to_owned(),
        },
        AdServingState {
            creative: None,
            fingerprint: fingerprint('a'),
            placement_key: "other".to_owned(),
        },
        AdServingState {
            creative: Some(AdServingCreative {
                placement_key: "other".to_owned(),
                value: "creative".to_owned(),
            }),
            fingerprint: fingerprint('a'),
            placement_key: "home".to_owned(),
        },
    ];
    // prove every independent identity guard rejects before cache lookup
    for state in invalid {
        let cache = DocumentCache::default();
        let effects = Effects::new(&[0], vec![Ok(state)], Vec::new());
        let PublicDocumentFillResult::Failed { metadata } =
            coordinate_public_document_fill(&plan("/", true), true, &cache, &effects)
        else {
            panic!("invalid state must fail");
        };
        assert_eq!(
            metadata.error_class,
            Some(DocumentFillErrorClass::Integrity)
        );
        assert_eq!(effects.fill_calls.load(Ordering::SeqCst), 0);
    }
}

/// admitted ad routes require canonical binding metadata and the serving port
#[test]
fn missing_ad_dependencies_fail_before_attempts() {
    let cases = [(plan("/", false), false), (plan("/", true), true)];
    // cover the missing canonical binding and missing serving-port gates
    for (plan, disable_port) in cases {
        let effects = Effects::new(&[], Vec::new(), Vec::new());
        let effects = if disable_port {
            effects.without_ad_port()
        } else {
            effects
        };
        let PublicDocumentFillResult::Failed { metadata } =
            coordinate_public_document_fill(&plan, true, &DocumentCache::default(), &effects)
        else {
            panic!("missing ad dependency must fail");
        };
        assert_eq!(
            metadata.error_class,
            Some(DocumentFillErrorClass::Integrity)
        );
        assert_eq!(metadata.ad_resolution_count, 0);
    }
}

/// fill-port stage errors remain safe and never expose a document
#[test]
fn fill_stage_errors_preserve_safe_failure_metadata() {
    let cases = [
        (
            DocumentFillEffectError::Loader,
            DocumentFillErrorClass::Loader,
            0,
        ),
        (
            DocumentFillEffectError::Integrity,
            DocumentFillErrorClass::Integrity,
            0,
        ),
        (
            DocumentFillEffectError::Render,
            DocumentFillErrorClass::Render,
            1,
        ),
    ];
    // preserve each safe stage classification across the cache load boundary
    for (effect_error, error_class, render_count) in cases {
        let effects = Effects::new(&[0], Vec::new(), vec![Err(effect_error)]);
        let PublicDocumentFillResult::Failed { metadata } = coordinate_public_document_fill(
            &plan("/today", false),
            true,
            &DocumentCache::default(),
            &effects,
        ) else {
            panic!("fill error must fail");
        };
        assert_eq!(metadata.cache_failure, Some(CacheFailure::Load));
        assert_eq!(metadata.error_class, Some(error_class));
        assert_eq!(metadata.snapshot_load_count, 1);
        assert_eq!(metadata.render_count, render_count);
    }
}

/// uncacheable output remains visible but never persists
#[test]
fn uncacheable_dynamic_document_is_returned_without_commit() {
    let cache = DocumentCache::default();
    let effects = Effects::new(&[0, 0], Vec::new(), vec![filled("visible", false)]);
    let (document, metadata) = served(coordinate_public_document_fill(
        &plan("/today", false),
        true,
        &cache,
        &effects,
    ));
    assert_eq!(document, "visible");
    assert_eq!(metadata.cache_outcome, CacheOutcome::Miss);
    assert_eq!(cache.sizes().dynamic, 0);
}

/// pre-key refresh failures stop before ad, cache, load or render effects
#[test]
fn pre_attempt_refresh_failures_have_no_candidate_or_cache_lookup() {
    let errors = [
        RefreshWindowReadError::OutsideReviewedRange,
        RefreshWindowReadError::AdapterFailure,
    ];
    // cover the explicit range and adapter failure variants identically
    for error in errors {
        let cache = DocumentCache::default();
        let effects =
            Effects::new(&[0], vec![serving('a')], Vec::new()).with_window_error(1, error);
        let PublicDocumentFillResult::Failed { metadata } =
            coordinate_public_document_fill(&plan("/", true), true, &cache, &effects)
        else {
            panic!("refresh failure must not expose a document");
        };
        assert_eq!(metadata.cache_outcome, CacheOutcome::Failed);
        assert_eq!(metadata.cache_failure, None);
        assert_eq!(
            metadata.error_class,
            Some(DocumentFillErrorClass::Integrity)
        );
        assert_eq!(metadata.ad_validation_outcome, AdValidationOutcome::Error);
        assert_eq!(metadata.ad_resolution_count, 0);
        assert_eq!(metadata.ad_retry_count, 0);
        assert_eq!(metadata.snapshot_load_count, 0);
        assert_eq!(metadata.render_count, 0);
        assert_eq!(effects.serving_calls.load(Ordering::SeqCst), 0);
        assert_eq!(effects.fill_calls.load(Ordering::SeqCst), 0);
        assert_eq!(cache.sizes().dynamic, 0);

        let no_ad_cache = DocumentCache::default();
        let no_ad_effects = Effects::new(&[0], Vec::new(), Vec::new()).with_window_error(1, error);
        let PublicDocumentFillResult::Failed { metadata } = coordinate_public_document_fill(
            &plan("/today", false),
            true,
            &no_ad_cache,
            &no_ad_effects,
        ) else {
            panic!("non-ad refresh failure must not expose a document");
        };
        assert_eq!(metadata.cache_outcome, CacheOutcome::Failed);
        assert_eq!(metadata.cache_failure, None);
        assert_eq!(
            metadata.error_class,
            Some(DocumentFillErrorClass::Integrity)
        );
        assert_eq!(
            metadata.ad_validation_outcome,
            AdValidationOutcome::NotApplicable
        );
        assert_eq!(metadata.ad_resolution_count, 0);
        assert_eq!(metadata.ad_retry_count, 0);
        assert_eq!(metadata.snapshot_load_count, 0);
        assert_eq!(metadata.render_count, 0);
        assert_eq!(no_ad_effects.serving_calls.load(Ordering::SeqCst), 0);
        assert_eq!(no_ad_effects.fill_calls.load(Ordering::SeqCst), 0);
        assert_eq!(no_ad_cache.sizes().dynamic, 0);
    }
}

/// post-render refresh failures reject bytes without ad invalidation retry
#[test]
fn post_render_refresh_failures_are_validation_errors_without_retry() {
    let errors = [
        RefreshWindowReadError::OutsideReviewedRange,
        RefreshWindowReadError::AdapterFailure,
    ];
    // preserve the same fail-closed result for both typed clock failures
    for error in errors {
        let cache = DocumentCache::default();
        let effects = Effects::new(
            &[0, 0],
            vec![serving('a'), serving('a')],
            vec![filled("rejected-clock-candidate", true)],
        )
        .with_window_error(2, error);
        let PublicDocumentFillResult::Failed { metadata } =
            coordinate_public_document_fill(&plan("/", true), true, &cache, &effects)
        else {
            panic!("clock-invalidated candidate must not escape");
        };
        assert_eq!(metadata.cache_failure, Some(CacheFailure::Validation));
        assert_eq!(
            metadata.error_class,
            Some(DocumentFillErrorClass::Integrity)
        );
        assert_eq!(metadata.ad_validation_outcome, AdValidationOutcome::Error);
        assert_eq!(metadata.ad_resolution_count, 2);
        assert_eq!(metadata.ad_retry_count, 0);
        assert_eq!(metadata.snapshot_load_count, 1);
        assert_eq!(metadata.render_count, 1);
        assert_eq!(effects.fill_calls.load(Ordering::SeqCst), 1);
        assert_eq!(cache.sizes().dynamic, 0);

        let no_ad_cache = DocumentCache::default();
        let no_ad_effects = Effects::new(
            &[0, 0],
            Vec::new(),
            vec![filled("rejected-non-ad-clock-candidate", true)],
        )
        .with_window_error(2, error);
        let PublicDocumentFillResult::Failed { metadata } = coordinate_public_document_fill(
            &plan("/today", false),
            true,
            &no_ad_cache,
            &no_ad_effects,
        ) else {
            panic!("non-ad clock-invalidated candidate must not escape");
        };
        assert_eq!(metadata.cache_failure, Some(CacheFailure::Validation));
        assert_eq!(
            metadata.error_class,
            Some(DocumentFillErrorClass::Integrity)
        );
        assert_eq!(
            metadata.ad_validation_outcome,
            AdValidationOutcome::NotApplicable
        );
        assert_eq!(metadata.ad_resolution_count, 0);
        assert_eq!(metadata.ad_retry_count, 0);
        assert_eq!(metadata.snapshot_load_count, 1);
        assert_eq!(metadata.render_count, 1);
        assert_eq!(no_ad_effects.serving_calls.load(Ordering::SeqCst), 0);
        assert_eq!(no_ad_effects.fill_calls.load(Ordering::SeqCst), 1);
        assert_eq!(no_ad_cache.sizes().dynamic, 0);
    }
}
