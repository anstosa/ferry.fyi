//! join the reviewed snapshot owners to the admitted browser document runtime

use super::{
    browser_document_runtime::{
        BrowserDocumentCache, BrowserDocumentRuntime, BrowserDocumentSources,
    },
    browser_navigation::{
        BrowserNavigationInput, BrowserNavigationTasks, BrowserNavigationTimer,
        run_browser_document,
    },
    browser_ssr_response::{BrowserSsrFailure, BrowserSsrHeaders, PreparedSsrMarkers},
    buffered_response_writer::BufferedResponseSink,
    freshness::HttpIngressResponseContext,
    ingress_dispatch::BoundIngress,
    probe_web_ingress::{
        BoundBrowserNavigation, BoundWebStatic, BrowserExecution, BrowserWriteOutcome,
        WebStaticDispatch,
    },
    static_asset_lookup::PublishedAssetStore,
    static_dispatch::{BrowserStaticLimiter, StaticRequest},
    static_policy_router::StaticPolicyEffects,
};
use crate::{
    persistence::ad_public_serving::PublicAdServingState,
    ssr::{
        canonical_resolver::CanonicalTerminalStore,
        document_cache_fill::{
            AdServingCreative, AdServingReadError, AdServingState, EffectiveAdServingBinding,
        },
        document_render::{LoadedPublicSnapshot, SnapshotLoad, SnapshotLoadFailure},
        snapshot_fixed_routes::FixedEditorial,
        snapshot_json::AdCampaignCreative,
        snapshot_pending_public_dispatch::{
            PendingPublicSnapshotDispatchError, PendingPublicSnapshotLoaders,
            load_pending_public_snapshot,
        },
        supervisor::{RenderReply, SupervisorError, restart::SharedProvisionalRenderer},
    },
};

/// retain application observations without granting access to the renderer transport
pub trait BrowserApplicationDocumentPorts: Sync {
    /// observe the content computation clock independently of ad serving
    fn content_clock_millis(&self) -> i64;

    /// observe the authoritative serving clock for the exact effective placement
    fn serving_clock_millis(&self) -> i64;

    /// report whether an actual trusted serving owner is installed
    fn ad_serving_available(&self) -> bool;

    /// resolve the content-safe state produced by the existing public ad serving owner
    fn resolve_public_ad(
        &self,
        placement_key: &str,
        now_millis: i64,
    ) -> Result<PublicAdServingState, AdServingReadError>;

    /// allocate the next source renderer request identity only when requested
    fn next_correlation_id(&self) -> String;
}

/// borrow the renderer independently of clocks and ad serving
pub trait BrowserApplicationRenderer: Sync {
    /// submit one already validated renderer request to the held transport
    fn render_document(
        &self,
        correlation_id: &str,
        input: &[u8],
    ) -> Result<RenderReply, SupervisorError>;
}

impl BrowserApplicationRenderer for SharedProvisionalRenderer {
    /// use the shared lane without queuing behind another request
    fn render_document(
        &self,
        correlation_id: &str,
        input: &[u8],
    ) -> Result<RenderReply, SupervisorError> {
        self.render(correlation_id, input)
    }
}

/// bind all reviewed snapshot service owners and the release editorial identity once
pub struct BrowserApplicationDocumentSources<'a, L, P, R> {
    loaders: &'a L,
    ports: &'a P,
    renderer: &'a R,
    editorial: FixedEditorial<'a>,
}

impl<'a, L, P, R> BrowserApplicationDocumentSources<'a, L, P, R> {
    /// construct the actual browser runtime source adapter without opening any transport
    pub const fn new(
        loaders: &'a L,
        ports: &'a P,
        renderer: &'a R,
        editorial: FixedEditorial<'a>,
    ) -> Self {
        Self {
            loaders,
            ports,
            renderer,
            editorial,
        }
    }
}

impl<L, P, R> BrowserDocumentSources for BrowserApplicationDocumentSources<'_, L, P, R>
where
    L: PendingPublicSnapshotLoaders + Sync,
    P: BrowserApplicationDocumentPorts,
    R: BrowserApplicationRenderer,
{
    /// forward the independently owned content clock
    fn clock_millis(&self) -> i64 {
        self.ports.content_clock_millis()
    }

    /// forward the independently owned serving clock
    fn serving_clock_millis(&self) -> i64 {
        self.ports.serving_clock_millis()
    }

    /// retain the configured ad owner availability without synthesizing fallback state
    fn ad_serving_available(&self) -> bool {
        self.ports.ad_serving_available()
    }

    /// adapt the exact generated creative and placement identities into cache custody
    fn resolve_ad_serving_state(
        &self,
        placement_key: &str,
        now_millis: i64,
    ) -> Result<AdServingState<AdCampaignCreative>, AdServingReadError> {
        let state = self.ports.resolve_public_ad(placement_key, now_millis)?;
        let creative = state.creative.map(|value| AdServingCreative {
            placement_key: value.placement_key.clone(),
            value,
        });
        Ok(AdServingState {
            creative,
            fingerprint: state.fingerprint,
            placement_key: state.placement_key,
        })
    }

    /// dispatch the admitted snapshot to its actual reviewed owner with the retained ad binding
    fn load_snapshot(
        &self,
        request: SnapshotLoad<'_>,
        ad: Option<EffectiveAdServingBinding<'_, AdCampaignCreative>>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
        load_pending_public_snapshot(request, ad, self.editorial, self.loaders).map_err(|error| {
            match error {
                PendingPublicSnapshotDispatchError::Owner { failure, .. } => failure,
                PendingPublicSnapshotDispatchError::AdBinding
                | PendingPublicSnapshotDispatchError::MalformedAdmission
                | PendingPublicSnapshotDispatchError::Unsupported(_) => {
                    SnapshotLoadFailure::Integrity
                }
            }
        })
    }

    /// preserve the runtime's correlation allocation point
    fn next_correlation_id(&self) -> String {
        self.ports.next_correlation_id()
    }

    /// forward the validated request to the already configured held renderer
    fn render(&self, correlation_id: &str, input: &[u8]) -> Result<RenderReply, SupervisorError> {
        self.renderer.render_document(correlation_id, input)
    }
}

/// Own one application's pure document dependencies alongside its release-bound cache.
pub struct BrowserApplicationDocuments<'app, L, P, R> {
    sources: BrowserApplicationDocumentSources<'app, L, P, R>,
    cache: &'app BrowserDocumentCache<'app>,
    cache_enabled: bool,
}

/// Keep response-only inputs separate from the retained document task.
pub struct BrowserApplicationResponse<'output, S> {
    pub markers: &'output PreparedSsrMarkers<'output>,
    pub sink: &'output mut S,
}

/// Preserve untouched or outer-bound custody without exposing a replayable completed response.
pub enum BrowserApplicationOutcome<'request, E> {
    Mismatch(BoundBrowserNavigation<'request>),
    Written,
    Forward {
        ingress: BoundIngress<'request>,
        context: HttpIngressResponseContext<'request>,
        failure: BrowserSsrFailure,
        headers: BrowserSsrHeaders,
    },
    SinkRefused(E),
}

/// Borrow the existing static router sources without granting browser document authority.
pub struct WebDocumentStaticPorts<'ports, F, P, B> {
    pub llms_override_path: Option<&'ports str>,
    pub policy: &'ports mut P,
    pub assets: Option<&'ports mut F>,
    pub browser: &'ports mut B,
}

/// Borrow the driver independently of the work it may retain after a response.
pub struct WebDocumentNavigation<'driver, 'work, T, D, C> {
    pub tasks: &'driver T,
    pub timer: &'driver D,
    pub input: BrowserNavigationInput<'work>,
    pub terminals: &'work mut C,
}

/// Keep non-browser delivery and its compression choice untouched.
pub enum WebDocumentExecution<'request, F, A, P, E> {
    Static {
        dispatch: WebStaticDispatch<'request, F, A, P>,
        context: HttpIngressResponseContext<'request>,
    },
    Browser {
        outcome: BrowserApplicationOutcome<'request, E>,
        context: HttpIngressResponseContext<'request>,
    },
}

impl<'app, L, P, R> BrowserApplicationDocuments<'app, L, P, R>
where
    L: PendingPublicSnapshotLoaders + Sync,
    P: BrowserApplicationDocumentPorts,
    R: BrowserApplicationRenderer,
{
    /// Attach the actual snapshot owners, held renderer port, and immutable release cache.
    pub const fn new(
        cache: &'app BrowserDocumentCache<'app>,
        cache_enabled: bool,
        loaders: &'app L,
        ports: &'app P,
        renderer: &'app R,
        editorial: FixedEditorial<'app>,
    ) -> Self {
        Self {
            sources: BrowserApplicationDocumentSources::new(loaders, ports, renderer, editorial),
            cache,
            cache_enabled,
        }
    }

    /// Join one parsed web handoff to the isolated static and browser document owners.
    pub async fn execute_web_static<'work, 'request, F, Policy, B, E, T, D, C, S>(
        &'work self,
        web: BoundWebStatic<'request>,
        request: StaticRequest<'request>,
        static_ports: WebDocumentStaticPorts<'_, F, Policy, B>,
        navigation: WebDocumentNavigation<'_, 'work, T, D, C>,
        response: BrowserApplicationResponse<'_, S>,
    ) -> WebDocumentExecution<'request, F::File, F::Error, E, S::Error>
    where
        F: PublishedAssetStore,
        Policy: StaticPolicyEffects<E>,
        B: BrowserStaticLimiter,
        T: BrowserNavigationTasks<'work>,
        D: BrowserNavigationTimer,
        C: CanonicalTerminalStore + Send,
        S: BufferedResponseSink,
    {
        let context = web.context();
        let dispatch = web
            .dispatch(
                request,
                static_ports.llms_override_path,
                static_ports.policy,
                static_ports.assets,
                static_ports.browser,
            )
            .await;
        // non-browser owners retain the exact uncommitted static result
        let WebStaticDispatch::Browser(browser) = dispatch else {
            return WebDocumentExecution::Static { dispatch, context };
        };
        let outcome = self
            .execute(
                browser,
                navigation.tasks,
                navigation.timer,
                navigation.input,
                navigation.terminals,
                response,
            )
            .await;
        WebDocumentExecution::Browser { outcome, context }
    }

    /// Execute one sealed browser navigation and write only its settled response.
    pub async fn execute<'work, 'request, T, D, C, S>(
        &'work self,
        navigation: BoundBrowserNavigation<'request>,
        tasks: &T,
        timer: &D,
        input: BrowserNavigationInput<'work>,
        terminals: &'work mut C,
        response: BrowserApplicationResponse<'_, S>,
    ) -> BrowserApplicationOutcome<'request, S::Error>
    where
        T: BrowserNavigationTasks<'work>,
        D: BrowserNavigationTimer,
        C: CanonicalTerminalStore + Send,
        S: BufferedResponseSink,
    {
        // construct the runtime inside the retained work so a timed out waiter cannot drop it
        let work = async move {
            let runtime = BrowserDocumentRuntime {
                origin: self.cache.origin(),
                cache: self.cache,
                cache_enabled: self.cache_enabled,
                sources: &self.sources,
            };
            Ok(run_browser_document(input, terminals, &runtime).await)
        };
        match navigation
            .execute_document_work(tasks, timer, input, work)
            .await
        {
            BrowserExecution::Mismatch(navigation) => {
                BrowserApplicationOutcome::Mismatch(navigation)
            }
            BrowserExecution::Completed(navigation) => {
                // response custody stays outside the task and is consumed exactly once
                match navigation.write(response.markers, response.sink) {
                    Ok(BrowserWriteOutcome::Written) => BrowserApplicationOutcome::Written,
                    Ok(BrowserWriteOutcome::Forward { failure, headers }) => {
                        BrowserApplicationOutcome::Forward {
                            context: navigation.context(),
                            ingress: navigation.into_ingress(),
                            failure,
                            headers,
                        }
                    }
                    Err(error) => BrowserApplicationOutcome::SinkRefused(error),
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "browser_application_document_sources_tests.rs"]
mod tests;
