//! Coordinate admitted public SSR fills through the existing document cache.

use super::{
    canonical_resolver::CanonicalAdPlacementBinding,
    document_admission::PublicDocumentPlan,
    document_cache::{
        CacheFailure, CacheKeyError, CacheOutcome, CandidateValidation, DocumentCache,
        DocumentCacheKey, DocumentCacheRequest, DocumentCacheResult, DocumentKind,
    },
    route_match::PublicSsrSourceKey,
    snapshot_generation::{
        MAX_INVALIDATED_AD_ATTEMPTS, PostRenderAttempt, RenderedCandidate,
        should_retry_invalidated_ad, validate_post_render_candidate,
    },
    snapshot_identity::RouteKind,
};
use std::sync::{Arc, Mutex};

/// retain the fixed Pacific refresh-window class
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RefreshWindowClass {
    Morning0300,
    Afternoon1500,
}

/// retain the fixed dynamic cache window selected by the clock port
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RefreshWindow {
    pub classification: RefreshWindowClass,
    pub id: String,
}

/// retain one creative and its independently validated placement identity
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdServingCreative<C> {
    pub placement_key: String,
    pub value: C,
}

/// retain the authoritative state read for one canonical placement
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdServingState<C> {
    pub creative: Option<AdServingCreative<C>>,
    pub fingerprint: String,
    pub placement_key: String,
}

/// expose the exact immutable ad state selected for one fill attempt
#[derive(Clone, Copy, Debug)]
pub struct EffectiveAdServingBinding<'a, C> {
    pub canonical: &'a CanonicalAdPlacementBinding,
    pub creative: Option<&'a C>,
    pub fingerprint: &'a str,
}

/// expose the immutable route, clock, ad and window selected for one fill
#[derive(Clone, Copy, Debug)]
pub struct PublicDocumentFillAttempt<'a, C> {
    pub ad_serving_binding: Option<EffectiveAdServingBinding<'a, C>>,
    pub fixed_clock_millis: i64,
    pub plan: &'a PublicDocumentPlan,
    pub refresh_window: Option<&'a RefreshWindow>,
}

/// retain renderer output and the cache fields owned by the runtime
#[derive(Debug, Eq, PartialEq)]
pub struct FilledPublicDocument<D> {
    pub cacheable: bool,
    pub completed_at_millis: i64,
    pub document: D,
    pub rendered_at_millis: i64,
}

/// distinguish authoritative serving outages from identity failures
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdServingReadError {
    Integrity,
    Loader,
}

/// classify the stage that rejected one load-and-render effect
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DocumentFillEffectError {
    Integrity,
    Loader,
    Render,
}

/// distinguish the reviewed-range boundary from an adapter outage
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RefreshWindowReadError {
    OutsideReviewedRange,
    AdapterFailure,
}

/// isolate all clocks and load/render work from cache policy
pub trait PublicDocumentFillEffects<D>: Sync {
    type Creative: Sync;

    /// report whether the authoritative ad-serving effect is installed
    fn ad_serving_available(&self) -> bool;

    /// sample the content clock used by one immutable attempt
    fn clock_millis(&self) -> i64;

    /// sample the serving clock used by one authoritative ad decision
    fn serving_clock_millis(&self) -> i64;

    /// project one content-clock instant into the fixed Pacific window
    fn refresh_window_at(&self, epoch_millis: i64)
    -> Result<RefreshWindow, RefreshWindowReadError>;

    /// resolve authoritative state for one canonical placement
    fn resolve_ad_serving_state(
        &self,
        placement_key: &str,
        now_millis: i64,
    ) -> Result<AdServingState<Self::Creative>, AdServingReadError>;

    /// load, validate and render one already immutable attempt
    fn fill(
        &self,
        attempt: PublicDocumentFillAttempt<'_, Self::Creative>,
    ) -> Result<FilledPublicDocument<D>, DocumentFillEffectError>;
}

/// match the runtime's safe failure-class telemetry values
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DocumentFillErrorClass {
    Capacity,
    Integrity,
    Loader,
    Render,
    Unknown,
}

/// match the runtime's effective-ad validation outcomes
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdValidationOutcome {
    Changed,
    Error,
    NotApplicable,
    Stable,
}

/// retain safe orchestration metadata without creative or fingerprint values
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DocumentFillMetadata {
    pub ad_resolution_count: usize,
    pub ad_retry_count: usize,
    pub ad_validation_outcome: AdValidationOutcome,
    pub cache_failure: Option<CacheFailure>,
    pub cache_outcome: CacheOutcome,
    pub error_class: Option<DocumentFillErrorClass>,
    pub refresh_window: Option<RefreshWindow>,
    pub render_count: usize,
    pub snapshot_load_count: usize,
}

/// separate a serveable cache result from every failure outcome
#[derive(Debug)]
pub enum PublicDocumentFillResult<D> {
    Served {
        document: Arc<FilledPublicDocument<D>>,
        metadata: DocumentFillMetadata,
    },
    Failed {
        metadata: DocumentFillMetadata,
    },
}

type FillValidator<'a, D> =
    dyn Fn(Option<&FilledPublicDocument<D>>) -> Result<CandidateValidation, ()> + Send + Sync + 'a;

#[derive(Clone, Copy, Debug)]
struct MutableMetadata {
    ad_resolution_count: usize,
    ad_retry_count: usize,
    ad_validation_outcome: AdValidationOutcome,
    failure_class: DocumentFillErrorClass,
    render_count: usize,
    snapshot_load_count: usize,
}

impl MutableMetadata {
    /// create request-local counters before the first attempt
    const fn new(route_has_ad: bool) -> Self {
        Self {
            ad_resolution_count: 0,
            ad_retry_count: 0,
            ad_validation_outcome: if route_has_ad {
                AdValidationOutcome::Stable
            } else {
                AdValidationOutcome::NotApplicable
            },
            failure_class: DocumentFillErrorClass::Unknown,
            render_count: 0,
            snapshot_load_count: 0,
        }
    }
}

/// coordinate one admitted public document through bounded fill attempts
pub fn coordinate_public_document_fill<D, E>(
    plan: &PublicDocumentPlan,
    cache_enabled: bool,
    cache: &DocumentCache<FilledPublicDocument<D>>,
    effects: &E,
) -> PublicDocumentFillResult<D>
where
    E: PublicDocumentFillEffects<D>,
{
    let route_has_ad = plan
        .matched
        .route
        .required_sources
        .contains(&PublicSsrSourceKey::Ad);
    let tracker = Mutex::new(MutableMetadata::new(route_has_ad));
    // admitted ad routes require both canonical metadata and a serving port
    if route_has_ad && (plan.ad_placement_binding.is_none() || !effects.ad_serving_available()) {
        update_tracker(&tracker, |state| {
            state.ad_validation_outcome = AdValidationOutcome::Error;
            state.failure_class = DocumentFillErrorClass::Integrity;
        });
        return failure_result(&tracker, None, None);
    }
    let kind = match plan.matched.route.kind {
        RouteKind::Dynamic => DocumentKind::Dynamic,
        RouteKind::Static => DocumentKind::Static,
        // typed admission normally excludes every other route kind
        _ => {
            update_tracker(&tracker, |state| {
                state.failure_class = DocumentFillErrorClass::Loader;
            });
            return failure_result(&tracker, None, None);
        }
    };
    let mut final_cached = None;
    let mut final_refresh_window = None;
    // retry only a post-render effective-ad invalidation
    for attempt_index in 0..MAX_INVALIDATED_AD_ATTEMPTS {
        let fixed_clock_millis = effects.clock_millis();
        let refresh_window = if kind == DocumentKind::Dynamic {
            // fail before ad or cache effects when the fixed window cannot be projected
            match effects.refresh_window_at(fixed_clock_millis) {
                Ok(window) => Some(window),
                Err(_) => {
                    record_refresh_window_error(&tracker);
                    break;
                }
            }
        } else {
            None
        };
        let serving_state = match plan.ad_placement_binding.as_ref() {
            Some(binding) => {
                // a non-ad plan with impossible injected metadata still fails closed
                if !effects.ad_serving_available() {
                    update_tracker(&tracker, |state| {
                        state.ad_validation_outcome = AdValidationOutcome::Error;
                        state.failure_class = DocumentFillErrorClass::Loader;
                    });
                    break;
                }
                match read_ad_serving_state(effects, binding, &tracker) {
                    Ok(state) => Some(state),
                    Err(error_class) => {
                        update_tracker(&tracker, |state| {
                            state.ad_validation_outcome = AdValidationOutcome::Error;
                            state.failure_class = error_class;
                        });
                        break;
                    }
                }
            }
            None => None,
        };
        // expose the selected window only after every pre-key effect succeeds
        final_refresh_window = refresh_window.clone();
        let key = cache_key(plan, kind, refresh_window.as_ref(), serving_state.as_ref());
        let load = || {
            update_tracker(&tracker, |state| state.snapshot_load_count += 1);
            let result = effects.fill(PublicDocumentFillAttempt {
                ad_serving_binding: effective_binding(
                    plan.ad_placement_binding.as_ref(),
                    serving_state.as_ref(),
                ),
                fixed_clock_millis,
                plan,
                refresh_window: refresh_window.as_ref(),
            });
            // retain the stage-safe error class without leaking effect errors
            match result {
                Ok(document) => {
                    update_tracker(&tracker, |state| state.render_count += 1);
                    Ok(document)
                }
                Err(error) => {
                    update_tracker(&tracker, |state| {
                        state.failure_class = fill_error_class(error);
                        // render failures begin renderer work before rejecting it
                        if error == DocumentFillEffectError::Render {
                            state.render_count += 1;
                        }
                    });
                    Err(())
                }
            }
        };
        let validate = |document: Option<&FilledPublicDocument<D>>| {
            let candidate = document.map(|document| RenderedCandidate::new(document.cacheable));
            let selected_fingerprint = serving_state
                .as_ref()
                .map(|state| state.fingerprint.as_str());
            let selected_window = refresh_window.as_ref().map(|window| window.id.as_str());
            let decision = validate_post_render_candidate(
                PostRenderAttempt::new(selected_fingerprint, selected_window),
                candidate.as_ref(),
                || {
                    let Some(binding) = plan.ad_placement_binding.as_ref() else {
                        // a selected fingerprint without canonical metadata is an integrity failure
                        update_tracker(&tracker, |state| {
                            state.ad_validation_outcome = AdValidationOutcome::Error;
                            state.failure_class = DocumentFillErrorClass::Integrity;
                        });
                        return Err(());
                    };
                    match read_ad_serving_state(effects, binding, &tracker) {
                        Ok(state) => Ok(state.fingerprint),
                        Err(error_class) => {
                            update_tracker(&tracker, |state| {
                                state.ad_validation_outcome = AdValidationOutcome::Error;
                                state.failure_class = error_class;
                            });
                            Err(())
                        }
                    }
                },
                || {
                    let now = effects.clock_millis();
                    match effects.refresh_window_at(now) {
                        Ok(window) => Ok(window.id),
                        Err(_) => {
                            record_refresh_window_error(&tracker);
                            Err(())
                        }
                    }
                },
            );
            // retain the changed-state signal that uniquely authorizes a retry
            if decision == CandidateValidation::Invalidated {
                update_tracker(&tracker, |state| {
                    state.ad_validation_outcome = AdValidationOutcome::Changed;
                });
            }
            Ok(decision)
        };
        let validator: Option<&FillValidator<'_, D>> =
            (kind == DocumentKind::Dynamic || serving_state.is_some()).then_some(&validate);
        let cached = match cache.get_or_create(
            DocumentCacheRequest {
                cache_enabled,
                enabled: true,
                key: &key,
            },
            load,
            validator,
        ) {
            Ok(cached) => cached,
            Err(CacheKeyError::InvalidNormalizedKey) => {
                // admitted route and clock adapters must produce normalized keys
                update_tracker(&tracker, |state| {
                    state.failure_class = DocumentFillErrorClass::Integrity;
                });
                return failure_result(&tracker, None, final_refresh_window);
            }
        };
        // shared validation errors do not trigger another serving-state read
        if cached.failure == Some(CacheFailure::Validation) {
            update_tracker(&tracker, |state| {
                // non-ad routes keep their canonical not-applicable outcome
                if state.ad_validation_outcome != AdValidationOutcome::NotApplicable {
                    state.ad_validation_outcome = AdValidationOutcome::Error;
                }
                // retain a more specific local integrity failure when one exists
                if state.failure_class == DocumentFillErrorClass::Unknown {
                    state.failure_class = DocumentFillErrorClass::Loader;
                }
            });
        }
        let retry = should_retry_invalidated_ad(
            attempt_index,
            cached.failure,
            plan.ad_placement_binding.is_some(),
        );
        final_cached = Some(cached);
        // only changed effective ad state advances to another attempt
        if retry {
            update_tracker(&tracker, |state| state.ad_retry_count += 1);
            continue;
        }
        break;
    }
    finish_result(&tracker, final_cached, final_refresh_window)
}

/// build one cache key from the immutable attempt state
fn cache_key<C>(
    plan: &PublicDocumentPlan,
    kind: DocumentKind,
    refresh_window: Option<&RefreshWindow>,
    serving_state: Option<&AdServingState<C>>,
) -> DocumentCacheKey {
    DocumentCacheKey {
        ad_fingerprint: serving_state.map(|state| state.fingerprint.clone()),
        canonical_path: plan.matched.canonical_path.clone(),
        host_profile: plan.host,
        kind,
        normalized_query: plan.matched.query.query_key().0.to_owned(),
        refresh_window_id: refresh_window.map(|window| window.id.clone()),
    }
}

/// bind an already validated serving state to its canonical route metadata
fn effective_binding<'a, C>(
    canonical: Option<&'a CanonicalAdPlacementBinding>,
    state: Option<&'a AdServingState<C>>,
) -> Option<EffectiveAdServingBinding<'a, C>> {
    canonical
        .zip(state)
        .map(|(canonical, state)| EffectiveAdServingBinding {
            canonical,
            creative: state.creative.as_ref().map(|creative| &creative.value),
            fingerprint: &state.fingerprint,
        })
}

/// read and validate one authoritative serving-state identity
fn read_ad_serving_state<D, E>(
    effects: &E,
    binding: &CanonicalAdPlacementBinding,
    tracker: &Mutex<MutableMetadata>,
) -> Result<AdServingState<E::Creative>, DocumentFillErrorClass>
where
    E: PublicDocumentFillEffects<D>,
{
    update_tracker(tracker, |state| state.ad_resolution_count += 1);
    let state = effects
        .resolve_ad_serving_state(&binding.placement_key, effects.serving_clock_millis())
        .map_err(ad_read_error_class)?;
    // reject cross-placement or malformed serving decisions before cache lookup
    if state.placement_key != binding.placement_key
        || !valid_ad_fingerprint(&state.fingerprint)
        || state
            .creative
            .as_ref()
            .is_some_and(|creative| creative.placement_key != binding.placement_key)
    {
        return Err(DocumentFillErrorClass::Integrity);
    }
    Ok(state)
}

/// validate the exact lowercase 64-hex fingerprint grammar
fn valid_ad_fingerprint(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
}

/// map an ad-port error to safe orchestration metadata
const fn ad_read_error_class(error: AdServingReadError) -> DocumentFillErrorClass {
    match error {
        AdServingReadError::Integrity => DocumentFillErrorClass::Integrity,
        AdServingReadError::Loader => DocumentFillErrorClass::Loader,
    }
}

/// map a fill-port error to safe orchestration metadata
const fn fill_error_class(error: DocumentFillEffectError) -> DocumentFillErrorClass {
    match error {
        DocumentFillEffectError::Integrity => DocumentFillErrorClass::Integrity,
        DocumentFillEffectError::Loader => DocumentFillErrorClass::Loader,
        DocumentFillEffectError::Render => DocumentFillErrorClass::Render,
    }
}

/// record a fail-closed clock or zone projection outage
fn record_refresh_window_error(tracker: &Mutex<MutableMetadata>) {
    update_tracker(tracker, |state| {
        // clock errors are not ad-validation errors on routes without ads
        if state.ad_validation_outcome != AdValidationOutcome::NotApplicable {
            state.ad_validation_outcome = AdValidationOutcome::Error;
        }
        state.failure_class = DocumentFillErrorClass::Integrity;
    });
}

/// update request-local metadata without holding the lock across effects
fn update_tracker(tracker: &Mutex<MutableMetadata>, update: impl FnOnce(&mut MutableMetadata)) {
    let mut state = tracker.lock().expect("document fill tracker lock poisoned");
    update(&mut state);
}

/// snapshot safe result metadata after the attempt loop settles
fn metadata(
    tracker: &Mutex<MutableMetadata>,
    cached: Option<&DocumentCacheResult<impl Sized>>,
    refresh_window: Option<RefreshWindow>,
    error_class: Option<DocumentFillErrorClass>,
) -> DocumentFillMetadata {
    let state = *tracker.lock().expect("document fill tracker lock poisoned");
    DocumentFillMetadata {
        ad_resolution_count: state.ad_resolution_count,
        ad_retry_count: state.ad_retry_count,
        ad_validation_outcome: state.ad_validation_outcome,
        cache_failure: cached.and_then(|cached| cached.failure),
        cache_outcome: cached.map_or(CacheOutcome::Failed, |cached| cached.outcome),
        error_class,
        refresh_window,
        render_count: state.render_count,
        snapshot_load_count: state.snapshot_load_count,
    }
}

/// finish with a document only when the cache boundary exposed one
fn finish_result<D>(
    tracker: &Mutex<MutableMetadata>,
    cached: Option<DocumentCacheResult<FilledPublicDocument<D>>>,
    refresh_window: Option<RefreshWindow>,
) -> PublicDocumentFillResult<D> {
    let Some(cached) = cached else {
        return failure_result(tracker, None, refresh_window);
    };
    // failed cache outcomes never expose prior or rejected document bytes
    let Some(document) = cached.document.as_ref().map(Arc::clone) else {
        return failure_result(tracker, Some(&cached), refresh_window);
    };
    PublicDocumentFillResult::Served {
        document,
        metadata: metadata(tracker, Some(&cached), refresh_window, None),
    }
}

/// finish one failure with safe metadata and no document field
fn failure_result<D>(
    tracker: &Mutex<MutableMetadata>,
    cached: Option<&DocumentCacheResult<FilledPublicDocument<D>>>,
    refresh_window: Option<RefreshWindow>,
) -> PublicDocumentFillResult<D> {
    let state = *tracker.lock().expect("document fill tracker lock poisoned");
    let error_class = if cached.and_then(|cached| cached.failure) == Some(CacheFailure::Capacity) {
        DocumentFillErrorClass::Capacity
    } else {
        state.failure_class
    };
    PublicDocumentFillResult::Failed {
        metadata: metadata(tracker, cached, refresh_window, Some(error_class)),
    }
}
