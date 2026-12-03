//! Compose the validated renderer port with bounded public document caching.

use std::borrow::Cow;

use crate::ssr::{
    admission::{AdmissionError, IsolatedRenderer},
    document_cache::{CacheSizes, DocumentCache, DocumentCacheOptions},
    document_cache_fill::{
        AdServingReadError, AdServingState, DocumentFillEffectError, EffectiveAdServingBinding,
        FilledPublicDocument, PublicDocumentFillAttempt, PublicDocumentFillEffects,
        PublicDocumentFillResult, RefreshWindow, RefreshWindowReadError,
        coordinate_public_document_fill,
    },
    document_render::{
        DocumentLoad, DocumentRenderError, ExpectedPublicAd, LoadedPublicSnapshot, SnapshotLoad,
        SnapshotLoadFailure, render_selected_document,
    },
    refresh_window::{PacificRefreshWindowError, resolve_pacific_refresh_window},
    render_request::{PreparedRenderTemplate, RenderEnvironment, RenderOrigin},
    snapshot_json::AdCampaignCreative,
    supervisor::{RenderReply, SupervisorError},
};

use super::{
    browser_ssr_admission::PreparedBrowserRender,
    browser_ssr_response::{BrowserDocumentRace, BrowserRuntimeReply, PreparedSsrHtml},
};

/// Retain the immutable HTML and its strong tag as a single cache artifact.
pub type BrowserFilledDocument = FilledPublicDocument<PreparedSsrHtml<'static>>;

/// Share prepared output only within one immutable effective origin and release.
pub struct BrowserDocumentCache<'a> {
    origin: RenderOrigin<'a>,
    template: Cow<'a, PreparedRenderTemplate>,
    documents: DocumentCache<BrowserFilledDocument>,
}

impl<'a> BrowserDocumentCache<'a> {
    /// Keep origins and releases separate without an unbounded per-host cache map.
    pub fn new(
        origin: RenderOrigin<'a>,
        template: &'a PreparedRenderTemplate,
        options: DocumentCacheOptions,
    ) -> Self {
        Self {
            origin,
            template: Cow::Borrowed(template),
            documents: DocumentCache::new(options),
        }
    }

    /// bind application work to the cache's immutable effective origin
    pub const fn origin(&self) -> RenderOrigin<'a> {
        self.origin
    }

    /// Observe cache occupancy without exposing retained response bytes.
    pub fn sizes(&self) -> CacheSizes {
        self.documents.sizes()
    }
}

impl BrowserDocumentCache<'static> {
    /// Retain the immutable prepare-once template inside an independently owned scope.
    pub fn with_owned_template(
        origin: RenderOrigin<'static>,
        template: PreparedRenderTemplate,
        options: DocumentCacheOptions,
    ) -> Self {
        Self {
            origin,
            template: Cow::Owned(template),
            documents: DocumentCache::new(options),
        }
    }
}

/// The remaining date/loader/renderer effects of one admitted browser document.
pub trait BrowserDocumentSources: Sync {
    /// Read the fixed content clock or the completion sample.
    fn clock_millis(&self) -> i64;

    /// Read the independent authoritative serving clock.
    fn serving_clock_millis(&self) -> i64;

    /// Report whether the trusted ad resolver is installed.
    fn ad_serving_available(&self) -> bool;

    /// Read the effective ad state without exposing it to renderer selection.
    fn resolve_ad_serving_state(
        &self,
        placement_key: &str,
        now_millis: i64,
    ) -> Result<AdServingState<AdCampaignCreative>, AdServingReadError>;

    /// Use the canonical URL, attempt clock and immutable ad selection for snapshot loading.
    fn load_snapshot(
        &self,
        request: SnapshotLoad<'_>,
        ad: Option<EffectiveAdServingBinding<'_, AdCampaignCreative>>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure>;

    /// Assign a fresh transport identifier only when a fill will actually run.
    fn next_correlation_id(&self) -> String;

    /// Invoke the configured isolated renderer with the already validated request.
    fn render(&self, correlation_id: &str, input: &[u8]) -> Result<RenderReply, SupervisorError>;
}

/// Cold load, cache reuse, and early unsafe state share one typed response handoff.
#[derive(Debug)]
pub enum BrowserDocumentLoadResult {
    Public(PublicDocumentFillResult<PreparedSsrHtml<'static>>),
    NotFound(PreparedSsrHtml<'static>),
    Failed(DocumentFillEffectError),
}

impl BrowserDocumentLoadResult {
    /// Borrow retained bytes after cache acceptance without duplicating or rehashing them.
    pub fn completed(&self) -> BrowserDocumentRace<'_> {
        BrowserDocumentRace::Ready(self.reply())
    }

    /// Select the completed runtime disposition without processing HTTP.
    pub fn reply(&self) -> BrowserRuntimeReply<'_> {
        match self {
            Self::Public(PublicDocumentFillResult::Served { document, .. }) => {
                BrowserRuntimeReply::Snapshot(&document.document)
            }
            Self::NotFound(html) => BrowserRuntimeReply::NotFoundSnapshot(html),
            Self::Public(PublicDocumentFillResult::Failed { .. }) | Self::Failed(_) => {
                BrowserRuntimeReply::Unavailable
            }
        }
    }
}

/// Bind one effective origin to a release template, existing cache, and trusted ports.
pub struct BrowserDocumentRuntime<'a, S> {
    pub origin: RenderOrigin<'a>,
    pub cache: &'a BrowserDocumentCache<'a>,
    pub cache_enabled: bool,
    pub sources: &'a S,
}

impl<S: BrowserDocumentSources> BrowserDocumentRuntime<'_, S> {
    /// Require the exact transport origin, cache origin and input hostname to agree.
    pub fn accepts_origin(&self, effective_origin: &str, hostname: &str) -> bool {
        self.origin == self.cache.origin
            && self.origin.matches_transport(effective_origin, hostname)
    }

    /// Treat neutral 404 loads as independent work, never ordinary cache candidates.
    pub fn load(&self, selected: DocumentLoad<'_>) -> BrowserDocumentLoadResult {
        let host = match selected {
            DocumentLoad::NotFound(plan) => plan.host,
            DocumentLoad::Public(plan) => plan.host,
        };
        // rendered HTML contains exact origin URLs, not just their host profile
        if self.cache.origin != self.origin || self.origin.host_profile() != host {
            return BrowserDocumentLoadResult::Failed(DocumentFillEffectError::Integrity);
        }
        match selected {
            DocumentLoad::Public(plan) => {
                BrowserDocumentLoadResult::Public(coordinate_public_document_fill(
                    plan,
                    self.cache_enabled,
                    &self.cache.documents,
                    self,
                ))
            }
            DocumentLoad::NotFound(_) => {
                match self.render_document(selected, self.sources.clock_millis(), None) {
                    Ok((html, _)) => BrowserDocumentLoadResult::NotFound(html),
                    Err(error) => BrowserDocumentLoadResult::Failed(error),
                }
            }
        }
    }

    /// Perform the one snapshot and renderer exchange selected by the cache owner.
    fn render_document(
        &self,
        selected: DocumentLoad<'_>,
        fixed_ms: i64,
        ad: Option<EffectiveAdServingBinding<'_, AdCampaignCreative>>,
    ) -> Result<(PreparedSsrHtml<'static>, bool), DocumentFillEffectError> {
        let rendered_at_ms =
            u64::try_from(fixed_ms).map_err(|_| DocumentFillEffectError::Integrity)?;
        let mut renderer = RendererPort(self.sources);
        let render = render_selected_document(
            selected,
            RenderEnvironment {
                origin: self.origin,
                rendered_at_ms,
                template: self.cache.template.as_ref(),
            },
            ad.as_ref().map(|binding| ExpectedPublicAd {
                placement_key: &binding.canonical.placement_key,
                creative: binding.creative,
            }),
            &self.sources.next_correlation_id(),
            |request| self.sources.load_snapshot(request, ad),
            &mut renderer,
        )
        .map_err(safe_error_class)?;
        let prepared = PreparedBrowserRender::from_render(render.reply())
            .map_err(|_| DocumentFillEffectError::Render)?;
        let html = match prepared {
            PreparedBrowserRender::Public(html) | PreparedBrowserRender::NotFound(html) => html,
            PreparedBrowserRender::Unavailable => return Err(DocumentFillEffectError::Render),
        };
        Ok((html.into_owned(), render.is_cacheable()))
    }
}

impl<S: BrowserDocumentSources> PublicDocumentFillEffects<PreparedSsrHtml<'static>>
    for BrowserDocumentRuntime<'_, S>
{
    type Creative = AdCampaignCreative;

    /// Delegate to the admitted serving policy port.
    fn ad_serving_available(&self) -> bool {
        self.sources.ad_serving_available()
    }

    /// Preserve original fixed and completion clock sampling.
    fn clock_millis(&self) -> i64 {
        self.sources.clock_millis()
    }

    /// Preserve the independently owned serving clock.
    fn serving_clock_millis(&self) -> i64 {
        self.sources.serving_clock_millis()
    }

    /// Use the reviewed Pacific projection for both key selection and completion checks.
    fn refresh_window_at(
        &self,
        epoch_millis: i64,
    ) -> Result<RefreshWindow, RefreshWindowReadError> {
        resolve_pacific_refresh_window(epoch_millis)
            .map(|window| window.cache_window)
            .map_err(|error| match error {
                PacificRefreshWindowError::OutsideReviewedRange => {
                    RefreshWindowReadError::OutsideReviewedRange
                }
                PacificRefreshWindowError::UnresolvableBoundary => {
                    RefreshWindowReadError::AdapterFailure
                }
            })
    }

    /// Reuse the one authoritative pre/post-ad resolver.
    fn resolve_ad_serving_state(
        &self,
        placement_key: &str,
        now_millis: i64,
    ) -> Result<AdServingState<Self::Creative>, AdServingReadError> {
        self.sources
            .resolve_ad_serving_state(placement_key, now_millis)
    }

    /// Preserve exact snapshot-derived retention and own the body only after validation.
    fn fill(
        &self,
        attempt: PublicDocumentFillAttempt<'_, Self::Creative>,
    ) -> Result<BrowserFilledDocument, DocumentFillEffectError> {
        let (document, cacheable) = self.render_document(
            DocumentLoad::Public(attempt.plan),
            attempt.fixed_clock_millis,
            attempt.ad_serving_binding,
        )?;
        Ok(FilledPublicDocument {
            cacheable,
            completed_at_millis: self.sources.clock_millis(),
            document,
            rendered_at_millis: attempt.fixed_clock_millis,
        })
    }
}

struct RendererPort<'a, S>(&'a S);

impl<S: BrowserDocumentSources> IsolatedRenderer for RendererPort<'_, S> {
    /// Keep renderer transport outside cache and application admission policy.
    fn render_isolated(
        &mut self,
        correlation_id: &str,
        input: &[u8],
    ) -> Result<RenderReply, SupervisorError> {
        self.0.render(correlation_id, input)
    }
}

/// Keep only the same source stage class as the Node cache/runtime boundary.
fn safe_error_class(error: DocumentRenderError) -> DocumentFillEffectError {
    match error {
        DocumentRenderError::SnapshotLoad(SnapshotLoadFailure::Unavailable)
        | DocumentRenderError::Admission(AdmissionError::Load) => DocumentFillEffectError::Loader,
        DocumentRenderError::Admission(AdmissionError::Renderer(_)) => {
            DocumentFillEffectError::Render
        }
        DocumentRenderError::SnapshotLoad(SnapshotLoadFailure::Integrity)
        | DocumentRenderError::Admission(
            AdmissionError::Identity(_) | AdmissionError::SnapshotJson(_),
        )
        | DocumentRenderError::Envelope(_) => DocumentFillEffectError::Integrity,
    }
}
