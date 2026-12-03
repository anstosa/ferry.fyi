//! Join sealed top-level ingress to the existing probe, static and browser owners.
//!
//! Global JSON parsing remains an explicit handoff before the static router. Database,
//! file, timer, task and Node renderer effects stay behind their existing typed ports.

use std::{future::Future, time::Instant};

use crate::ssr::canonical_resolver::CanonicalTerminalStore;

use super::{
    body_decode_stream::{BodyDecoder, DecodeFailure},
    body_policy::{BodyMeta, BodyProfile, ContentCoding},
    browser_document_runtime::{BrowserDocumentRuntime, BrowserDocumentSources},
    browser_navigation::{
        BrowserNavigationDocument, BrowserNavigationError, BrowserNavigationInput,
        BrowserNavigationTasks, BrowserNavigationTimer, plan_browser_navigation,
        run_browser_document, wait_for_browser_document,
    },
    browser_navigation_wait::NavigationResult,
    browser_ssr_response::{
        BrowserSsrFailure, BrowserSsrHeaders, BrowserSsrOutcome, BrowserSsrRequest,
        PreparedSsrMarkers,
    },
    buffered_response_writer::BufferedResponseSink,
    cache::CacheHeaders,
    coordinated_readiness::ReadinessCoordinator,
    framed_request_body::{FramedRequestBody, RequestBodyFailure, RequestBodyFrame},
    freshness::HttpIngressResponseContext,
    ingress_body_error::{EarlyBodyError, plan_early_body_refusal},
    ingress_body_handoff::{
        BodyErrorBoundary, BodyParserOwner, IngressBodyAdmission, IngressBodyPlan, prepare_body,
    },
    ingress_dispatch::{BoundIngress, IngressMount},
    ingress_probe_handoff::{IngressProbeHandoff, dispatch_probe},
    ordinary_request_body::{OrdinaryCommonJsonDecoder, OrdinaryJsonDecodeFailure},
    static_asset_lookup::PublishedAssetStore,
    static_asset_output::{StaticAssetOutputError, StaticAssetSink},
    static_compression_policy::CompressionRoute,
    static_dispatch::{BrowserStaticLimiter, StaticDispatch, StaticRequest, dispatch_static},
    static_policy_documents::{StaticPolicyFailure, StaticPolicyQuota},
    static_policy_output::StaticPolicyWriteOutcome,
    static_policy_router::StaticPolicyEffects,
};

/// The first source-owned branch after immutable top-level selection.
pub enum ProbeWebIngress<'a> {
    Probe(BoundProbeIngress<'a>),
    Web(BoundWebBody<'a>),
    Handoff(BoundIngress<'a>),
}

/// Keep the original sealed selection with the existing probe response owner.
pub struct BoundProbeIngress<'a> {
    ingress: BoundIngress<'a>,
    handoff: IngressProbeHandoff<'a>,
}

impl<'a> BoundProbeIngress<'a> {
    /// Retain the exact selected request and early header policy.
    pub const fn ingress(&self) -> &BoundIngress<'_> {
        &self.ingress
    }

    /// Expose the existing immediate or independently awaited probe handoff.
    pub const fn handoff(&self) -> &IngressProbeHandoff<'_> {
        &self.handoff
    }

    /// Transfer the existing probe response owner without reconstructing it.
    pub fn into_handoff(self) -> IngressProbeHandoff<'a> {
        self.handoff
    }
}

/// A web fallback still awaiting the already-installed global JSON parser.
pub struct BoundWebBody<'a> {
    ingress: BoundIngress<'a>,
    context: HttpIngressResponseContext<'a>,
}

/// Admission of the actual global common JSON parser for a selected web request.
pub enum WebBodyPreparation<'a, D> {
    Static(BoundWebStatic<'a>),
    Read(BoundWebReader<'a, D>),
    Refused {
        ingress: BoundIngress<'a>,
        context: HttpIngressResponseContext<'a>,
        refusal: EarlyBodyError,
    },
    ReaderFailed {
        ingress: BoundIngress<'a>,
        context: HttpIngressResponseContext<'a>,
        failure: RequestBodyFailure,
    },
    InconsistentSelection(BoundWebBody<'a>),
}

/// Retain the web request while its own bounded parser reads the transport frames.
pub struct BoundWebReader<'a, D> {
    ingress: BoundIngress<'a>,
    context: HttpIngressResponseContext<'a>,
    reader: FramedRequestBody<D>,
}

/// The web fallback has no application API wrapper for its parser failures.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WebBodyFailureKind {
    Reader(RequestBodyFailure),
    Parser(EarlyBodyError),
}

/// Preserve the selected ingress for the outer response owner only on failure.
pub struct WebBodyFailure<'a> {
    pub ingress: Box<BoundIngress<'a>>,
    pub context: HttpIngressResponseContext<'a>,
    pub failure: WebBodyFailureKind,
}

impl<'a> BoundWebBody<'a> {
    /// Observe the immutable request head selected for body admission.
    pub const fn ingress(&self) -> &BoundIngress<'a> {
        &self.ingress
    }

    /// Observe the request's parsed response context without replacing it.
    pub const fn context(&self) -> HttpIngressResponseContext<'a> {
        self.context
    }

    /// Select the global parser from the same request before any web effects.
    pub fn body_plan(&self) -> IngressBodyPlan {
        prepare_body(self.ingress.selection())
    }

    /// Enter static ownership only after actual parser fallthrough or successful decoding.
    pub fn prepare<D: BodyDecoder>(
        self,
        meta: BodyMeta<'_>,
        make_decoder: impl FnOnce(ContentCoding) -> Result<D, DecodeFailure>,
    ) -> WebBodyPreparation<'a, D> {
        let IngressBodyPlan::Immediate(capability) = self.body_plan() else {
            return WebBodyPreparation::InconsistentSelection(self);
        };
        // preserve the global common parser and its non-API error boundary
        if capability.profile() != BodyProfile::CommonJson
            || capability.parser_owner() != BodyParserOwner::Global
            || capability.error_boundary() != BodyErrorBoundary::OuterDefault
        {
            return WebBodyPreparation::InconsistentSelection(self);
        }
        match capability.admit(meta) {
            IngressBodyAdmission::Unselected { .. } => WebBodyPreparation::Static(BoundWebStatic {
                ingress: self.ingress,
                context: self.context,
            }),
            IngressBodyAdmission::Read(budget) => {
                match FramedRequestBody::new(budget, make_decoder) {
                    Ok(reader) => WebBodyPreparation::Read(BoundWebReader {
                        ingress: self.ingress,
                        context: self.context,
                        reader,
                    }),
                    Err(failure) => WebBodyPreparation::ReaderFailed {
                        ingress: self.ingress,
                        context: self.context,
                        failure,
                    },
                }
            }
            IngressBodyAdmission::Refused(refusal) => {
                let request = self.ingress.request();
                let refusal = plan_early_body_refusal(request.method, request.target, refusal);
                WebBodyPreparation::Refused {
                    ingress: self.ingress,
                    context: self.context,
                    refusal,
                }
            }
        }
    }
}

impl<'a, D: BodyDecoder> BoundWebReader<'a, D> {
    /// Observe the existing context while body framing is incomplete.
    pub const fn context(&self) -> HttpIngressResponseContext<'a> {
        self.context
    }

    /// Feed this request's transport-delimited frames through the bounded reader.
    pub fn frame(&mut self, frame: RequestBodyFrame<'_>) -> Result<(), RequestBodyFailure> {
        self.reader.frame(frame)
    }

    /// Finish framing and validate global JSON once before releasing static ownership.
    pub fn end<P: OrdinaryCommonJsonDecoder>(
        self,
        parser: &mut P,
    ) -> Result<BoundWebStatic<'a>, WebBodyFailure<'a>> {
        let Self {
            ingress,
            context,
            reader,
        } = self;
        let representation = match reader.end() {
            Ok(representation) => representation,
            Err(failure) => {
                return Err(WebBodyFailure {
                    ingress: Box::new(ingress),
                    context,
                    failure: WebBodyFailureKind::Reader(failure),
                });
            }
        };
        // no static or SSR handler consumes the parsed JSON value
        if let Err(failure) = parser.decode(representation.bytes()) {
            let status = match failure {
                OrdinaryJsonDecodeFailure::InvalidRequest => 400,
                OrdinaryJsonDecodeFailure::InternalError => 500,
            };
            return Err(WebBodyFailure {
                ingress: Box::new(ingress),
                context,
                failure: WebBodyFailureKind::Parser(EarlyBodyError::OuterDefault { status }),
            });
        }
        Ok(BoundWebStatic { ingress, context })
    }

    /// Retain the outer failure boundary without exposing an incomplete representation.
    pub fn interrupted(self) -> WebBodyFailure<'a> {
        WebBodyFailure {
            ingress: Box::new(self.ingress),
            context: self.context,
            failure: WebBodyFailureKind::Reader(self.reader.interrupted()),
        }
    }
}

/// A sealed web fallback admitted past the global body middleware.
pub struct BoundWebStatic<'a> {
    ingress: BoundIngress<'a>,
    context: HttpIngressResponseContext<'a>,
}

impl<'a> BoundWebStatic<'a> {
    /// Observe the root context admitted through the global body gate.
    pub const fn context(&self) -> HttpIngressResponseContext<'a> {
        self.context
    }

    /// Dispatch only through the existing static router and its concrete ports.
    pub async fn dispatch<F, P, B, E>(
        self,
        mut request: StaticRequest<'a>,
        llms_override_path: Option<&str>,
        policy: &mut P,
        assets: Option<&mut F>,
        browser: &mut B,
    ) -> WebStaticDispatch<'a, F::File, F::Error, E>
    where
        F: PublishedAssetStore,
        P: StaticPolicyEffects<E>,
        B: BrowserStaticLimiter,
    {
        // parsed static fields cannot substitute another target for the sealed ingress
        if !static_request_matches(&self.ingress, request) {
            return WebStaticDispatch::Mismatch {
                ingress: self.ingress,
                context: self.context,
            };
        }
        // only the bound context supplies shared negotiation and cache validators
        request.accept = self.context.accept;
        request.asset.conditions.freshness = self.context.freshness;
        let dispatched =
            dispatch_static(request, llms_override_path, policy, assets, browser).await;
        match dispatched {
            StaticDispatch::BrowserNavigation { quota, cache, vary } => {
                WebStaticDispatch::Browser(BoundBrowserNavigation {
                    ingress: self.ingress,
                    context: self.context,
                    quota,
                    cache,
                    vary,
                })
            }
            StaticDispatch::Continue { quota, cache } => WebStaticDispatch::Outer {
                ingress: self.ingress,
                context: self.context,
                quota,
                cache,
            },
            response => WebStaticDispatch::Terminal {
                ingress: self.ingress,
                context: self.context,
                response,
            },
        }
    }
}

/// Preserve static terminal output, browser ownership or true outer fallthrough.
pub enum WebStaticDispatch<'a, F, A, P> {
    Terminal {
        ingress: BoundIngress<'a>,
        context: HttpIngressResponseContext<'a>,
        response: StaticDispatch<F, A, P>,
    },
    Browser(BoundBrowserNavigation<'a>),
    Outer {
        ingress: BoundIngress<'a>,
        context: HttpIngressResponseContext<'a>,
        quota: StaticPolicyQuota,
        cache: CacheHeaders,
    },
    Mismatch {
        ingress: BoundIngress<'a>,
        context: HttpIngressResponseContext<'a>,
    },
}

impl<F, A, P> WebStaticDispatch<'_, F, A, P> {
    /// Finish only errors from configured policy effects and known release locations.
    pub fn write_forwarded_policy_error<S: BufferedResponseSink>(
        &self,
        can_finish: impl FnOnce(&StaticPolicyFailure<P>) -> bool,
        sink: &mut S,
    ) -> Result<bool, S::Error> {
        let Self::Terminal {
            ingress,
            response: StaticDispatch::Policy(policy),
            ..
        } = self
        else {
            return Ok(false);
        };
        policy.write_forward(
            ingress.request().method,
            ingress.selection().strict_transport_security,
            can_finish,
            sink,
        )
    }

    /// Complete a forwarded static sender error without treating it as navigation.
    pub fn write_forwarded_asset_error<S: StaticAssetSink<F>>(
        &self,
        sink: &mut S,
    ) -> Result<bool, StaticAssetOutputError<S::Error>> {
        let Self::Terminal {
            ingress,
            response: StaticDispatch::Asset(asset),
            ..
        } = self
        else {
            return Ok(false);
        };
        let selection = ingress.selection();
        asset.write_forward(
            ingress.request().method,
            selection.cache.headers(),
            selection.strict_transport_security,
            sink,
        )
    }

    /// Preserve the redirect-before-compression exception from static dispatch.
    pub const fn compression_route(&self) -> CompressionRoute {
        match self {
            Self::Terminal { response, .. } => response.compression_route(),
            Self::Browser(_) | Self::Outer { .. } | Self::Mismatch { .. } => {
                CompressionRoute::Middleware
            }
        }
    }

    /// Deliver the selected terminal web response or return untouched pending ownership.
    pub fn write_terminal<S: StaticAssetSink<F>>(
        self,
        sink: &mut S,
    ) -> Result<Option<Self>, StaticAssetOutputError<S::Error>> {
        // browser and outer routes retain their current owners without starting output
        let Self::Terminal {
            ingress,
            context,
            response,
        } = self
        else {
            return Ok(Some(self));
        };
        let hsts = ingress.selection().strict_transport_security;
        let pending = match response {
            StaticDispatch::Index(reply) => {
                reply
                    .write(hsts, sink)
                    .map_err(StaticAssetOutputError::Sink)?;
                return Ok(None);
            }
            StaticDispatch::Policy(reply) => {
                let result = reply
                    .write(hsts, sink)
                    .map_err(StaticAssetOutputError::Sink)?;
                // preserve the original failure and quota custody on a nonterminal result
                if matches!(result, StaticPolicyWriteOutcome::Written) {
                    return Ok(None);
                }
                StaticDispatch::Policy(reply)
            }
            StaticDispatch::Asset(asset) => {
                match asset.write(ingress.selection().cache.headers(), hsts, sink)? {
                    None => return Ok(None),
                    Some(asset) => StaticDispatch::Asset(asset),
                }
            }
            StaticDispatch::BrowserRefusal(reply) => {
                let result = reply
                    .write(hsts, sink)
                    .map_err(StaticAssetOutputError::Sink)?;
                // an unexpected nonterminal disposition must retain its current owner
                if matches!(result, StaticPolicyWriteOutcome::Written) {
                    return Ok(None);
                }
                StaticDispatch::BrowserRefusal(reply)
            }
            StaticDispatch::BrowserOptions { reply, quota } => {
                reply
                    .write(&quota, hsts, sink)
                    .map_err(StaticAssetOutputError::Sink)?;
                return Ok(None);
            }
            pending @ (StaticDispatch::BrowserNavigation { .. }
            | StaticDispatch::Continue { .. }) => pending,
        };
        Ok(Some(Self::Terminal {
            ingress,
            context,
            response: pending,
        }))
    }
}

/// Browser quota and headers stay attached to the sole Node SSR entry.
pub struct BoundBrowserNavigation<'a> {
    ingress: BoundIngress<'a>,
    context: HttpIngressResponseContext<'a>,
    quota: StaticPolicyQuota,
    cache: CacheHeaders,
    vary: &'static str,
}

impl<'a> BoundBrowserNavigation<'a> {
    /// Retain the immutable top-level cache, transport and route selection.
    pub const fn ingress(&self) -> &BoundIngress<'a> {
        &self.ingress
    }

    /// Observe the request context selected before browser work.
    pub const fn context(&self) -> HttpIngressResponseContext<'a> {
        self.context
    }

    /// Return the consumed browser bucket fields selected before SSR.
    pub const fn quota(&self) -> &StaticPolicyQuota {
        &self.quota
    }

    /// Return the no-store browser cache policy selected before SSR.
    pub const fn cache(&self) -> CacheHeaders {
        self.cache
    }

    /// Return the host variance installed before document work.
    pub const fn vary(&self) -> &'static str {
        self.vary
    }

    /// Require the parsed browser URL and effective origin to match sealed ingress.
    pub fn accepts_input(&self, input: BrowserNavigationInput<'_>) -> bool {
        browser_input_matches(&self.ingress, input)
    }

    /// Execute canonical admission, the existing document runtime and response deadline.
    pub async fn execute<'work, P, T, S, C>(
        self,
        tasks: &P,
        timer: &T,
        input: BrowserNavigationInput<'work>,
        terminals: &'work mut C,
        runtime: &'work BrowserDocumentRuntime<'work, S>,
    ) -> BrowserExecution<'a>
    where
        P: BrowserNavigationTasks<'work>,
        T: BrowserNavigationTimer,
        S: BrowserDocumentSources,
        C: CanonicalTerminalStore + Send,
    {
        self.execute_document_work(tasks, timer, input, async move {
            Ok(run_browser_document(input, terminals, runtime).await)
        })
        .await
    }

    /// Schedule document work independently of response custody after checking sealed ingress.
    pub async fn execute_document_work<'work, P, T>(
        self,
        tasks: &P,
        timer: &T,
        input: BrowserNavigationInput<'_>,
        work: impl Future<Output = Result<BrowserNavigationDocument, BrowserNavigationError>>
        + Send
        + 'work,
    ) -> BrowserExecution<'a>
    where
        P: BrowserNavigationTasks<'work>,
        T: BrowserNavigationTimer,
    {
        // reject adapter substitution before canonical reads, tasks or timers start
        if !self.accepts_input(input) {
            return BrowserExecution::Mismatch(self);
        }
        let settled = wait_for_browser_document(tasks, timer, work).await;
        BrowserExecution::Completed(CompletedBrowserNavigation {
            ingress: self.ingress,
            context: self.context,
            quota: self.quota,
            cache: self.cache,
            vary: self.vary,
            settled,
        })
    }
}

/// Complete the actual browser runtime or preserve a mismatched adapter handoff.
pub enum BrowserExecution<'a> {
    Completed(CompletedBrowserNavigation<'a>),
    Mismatch(BoundBrowserNavigation<'a>),
}

/// Keep a settled document alive while its response borrows verified HTML.
pub struct CompletedBrowserNavigation<'a> {
    ingress: BoundIngress<'a>,
    context: HttpIngressResponseContext<'a>,
    quota: StaticPolicyQuota,
    cache: CacheHeaders,
    vary: &'static str,
    settled: NavigationResult<BrowserNavigationDocument>,
}

/// Output completion or the original browser failure for the existing outer response owner.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BrowserWriteOutcome {
    Written,
    Forward {
        failure: BrowserSsrFailure,
        headers: BrowserSsrHeaders,
    },
}

impl<'request> CompletedBrowserNavigation<'request> {
    /// Retain the sealed ingress after browser work settles.
    pub const fn ingress(&self) -> &BoundIngress<'_> {
        &self.ingress
    }

    /// Observe the same root context after the independent waiter settles.
    pub const fn context(&self) -> HttpIngressResponseContext<'request> {
        self.context
    }

    /// transfer the sealed request only for an outer response owner
    pub(super) fn into_ingress(self) -> BoundIngress<'request> {
        self.ingress
    }

    /// Retain the exact browser quota selected before document work.
    pub const fn quota(&self) -> &StaticPolicyQuota {
        &self.quota
    }

    /// Retain the no-store cache fields already selected by static dispatch.
    pub const fn cache(&self) -> CacheHeaders {
        self.cache
    }

    /// Retain the host variance already selected by static dispatch.
    pub const fn vary(&self) -> &'static str {
        self.vary
    }

    /// Plan the existing GET or HEAD response while settled HTML remains owned.
    pub fn response<'a>(&'a self, markers: &'a PreparedSsrMarkers<'a>) -> BrowserSsrOutcome<'a> {
        plan_browser_navigation(
            BrowserSsrRequest {
                method: self.ingress.request().method,
                freshness: self.context.freshness,
                accept: self.context.accept,
            },
            &self.settled,
            markers,
        )
    }

    /// Write the selected browser response with the already sampled quota and sealed method.
    pub fn write<S: BufferedResponseSink>(
        &self,
        markers: &PreparedSsrMarkers<'_>,
        sink: &mut S,
    ) -> Result<BrowserWriteOutcome, S::Error> {
        let response = self.response(markers);
        match response {
            BrowserSsrOutcome::Send(response) => {
                response.write(
                    &self.quota,
                    self.ingress.selection().strict_transport_security,
                    sink,
                )?;
                Ok(BrowserWriteOutcome::Written)
            }
            BrowserSsrOutcome::Forward { failure, headers } => {
                Ok(BrowserWriteOutcome::Forward { failure, headers })
            }
        }
    }
}

/// Select probes before any application or web fallback and never route APIs to Node.
pub fn select_probe_web<'a>(
    ingress: BoundIngress<'a>,
    context: HttpIngressResponseContext<'a>,
    readiness: &ReadinessCoordinator,
    now: Instant,
) -> ProbeWebIngress<'a> {
    // only the sealed early probe branch may invoke the probe coordinator
    if matches!(ingress.selection().mount, IngressMount::Probe(_)) {
        let handoff = dispatch_probe(ingress.request(), context.freshness, readiness, now);
        return ProbeWebIngress::Probe(BoundProbeIngress { ingress, handoff });
    }
    // only the final top-level fallback may enter global body and static ownership
    if ingress.selection().mount == IngressMount::WebStaticFallback {
        return ProbeWebIngress::Web(BoundWebBody { ingress, context });
    }
    ProbeWebIngress::Handoff(ingress)
}

/// Require static method, pathname and original target to match sealed ingress.
fn static_request_matches(ingress: &BoundIngress<'_>, request: StaticRequest<'_>) -> bool {
    let selected = ingress.request();
    let (pathname, search) = split_target(selected.target);
    selected.method == request.asset.method
        && pathname == request.pathname
        && pathname == request.original.pathname
        && search == request.original.search
        && request.original.fragment.is_none()
}

/// Require browser URL and normalized origin to remain attached to sealed ingress.
fn browser_input_matches(ingress: &BoundIngress<'_>, input: BrowserNavigationInput<'_>) -> bool {
    let selected = ingress.request();
    let (pathname, search) = split_target(selected.target);
    let hostname_matches = selected
        .hostname
        .is_some_and(|hostname| hostname.eq_ignore_ascii_case(input.url.hostname));
    let origin_matches = selected.authority.is_some_and(|authority| {
        let Some(remainder) = input
            .effective_origin
            .strip_prefix(selected.transport.effective_protocol())
            .and_then(|origin| origin.strip_prefix("://"))
        else {
            return false;
        };
        remainder.eq_ignore_ascii_case(authority)
    });
    hostname_matches
        && origin_matches
        && pathname == input.url.pathname
        && search.filter(|value| *value != "?").unwrap_or("") == input.url.raw_search
}

/// Split the request target without decoding or normalizing either component.
fn split_target(target: &str) -> (&str, Option<&str>) {
    target
        .split_once('?')
        .map_or((target, None), |(pathname, query)| {
            let query_start = target.len() - query.len() - 1;
            (pathname, Some(&target[query_start..]))
        })
}

#[cfg(test)]
#[path = "probe_web_ingress_tests.rs"]
pub(crate) mod tests;
