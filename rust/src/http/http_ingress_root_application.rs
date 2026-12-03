//! Select the actual top-level HTTP owners and write immediate source terminals once.
//!
//! The transport adapter supplies one validated request head and its local validators. This
//! source boundary seals that head and preserves every later typed owner; it never creates a
//! socket, codec, provider, scheduler effect or physical renderer.

use crate::api::ad_report_surface::AdReportJsonParserFailure;

use super::{
    ad_report_ingress::{OwnedAdReportAutomaticOptions, OwnedAdReportPostRoute},
    ad_report_terminal_application::{
        AdReportTerminalError, OwnedAdReportIngressTerminal,
        execute_owned_ad_report_ingress_terminal,
    },
    api_policy::ApiClass,
    buffered_response_writer::BufferedResponseSink,
    coordinated_readiness::ReadinessCoordinator,
    http_security::HttpSecurityPolicy,
    ingress_dispatch::{BoundIngress, IngressMount, IngressRequest, dispatch_bound},
    ingress_https_redirect::plan_early_https_redirect,
    ingress_probe_handoff::IngressProbeHandoff,
    probe_web_ingress::{BoundProbeIngress, BoundWebBody, ProbeWebIngress, select_probe_web},
    router_options::{BoundRouterOptions, RouterOptionsMethods},
};
use std::time::Instant;

pub use super::freshness::HttpIngressResponseContext;

/// Every remaining non-web application group retains the exact sealed ingress.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HttpIngressHandoffOwner {
    InvalidRedirectInput,
    AdReportContinue,
    AdReportParser(AdReportJsonParserFailure),
    RevenueCatWebhook,
    Native,
    Paid,
    Ordinary,
    InconsistentSelection,
}

/// Bind the chosen application, validators and original ingress until its owner consumes it.
pub struct BoundHttpIngressHandoff<'request> {
    owner: HttpIngressHandoffOwner,
    ingress: BoundIngress<'request>,
    context: HttpIngressResponseContext<'request>,
}

impl<'request> BoundHttpIngressHandoff<'request> {
    /// Observe the exact remaining owner without releasing parser custody.
    pub const fn owner(&self) -> HttpIngressHandoffOwner {
        self.owner
    }

    /// Observe the original selected request without changing its policy.
    pub const fn ingress(&self) -> &BoundIngress<'request> {
        &self.ingress
    }

    /// Consume only into the selected application, leaving every mismatched caller untouched.
    #[expect(
        clippy::result_large_err,
        reason = "a mismatched application retains the original sealed ingress and response context inline"
    )]
    pub fn into_selected(
        self,
        owner: HttpIngressHandoffOwner,
    ) -> Result<(BoundIngress<'request>, HttpIngressResponseContext<'request>), Self> {
        // the original ingress remains held for another selected application
        if self.owner != owner {
            return Err(self);
        }
        Ok((self.ingress, self.context))
    }
}

/// Immediate responses and exact pending application handoffs are never interchangeable.
pub enum HttpIngressRootOutcome<'request> {
    Written,
    ProbeAwait(BoundProbeIngress<'request>),
    InconsistentProbe(BoundProbeIngress<'request>),
    Web(BoundWebBody<'request>),
    AdReportPost {
        route: OwnedAdReportPostRoute<'request>,
        context: HttpIngressResponseContext<'request>,
    },
    AdReportAutomaticOptions {
        options: OwnedAdReportAutomaticOptions<'request>,
        context: HttpIngressResponseContext<'request>,
    },
    RevenueCatAutomaticOptions {
        options: BoundRouterOptions<'request>,
        context: HttpIngressResponseContext<'request>,
    },
    Selected(BoundHttpIngressHandoff<'request>),
}

/// Preserve an actual output failure or an existing report response failure.
#[derive(Debug)]
pub enum HttpIngressRootError<O> {
    Output(O),
    AdReport(AdReportTerminalError<O>),
}

/// Seal one validated request, apply existing early precedence and write terminal output.
///
/// Deferred owners must retain the same pending response; security fields are staged here
/// before the body, route, or readiness continuation can produce a terminal response.
pub fn execute_http_ingress_root<'request, O: BufferedResponseSink>(
    request: IngressRequest<'request>,
    context: HttpIngressResponseContext<'request>,
    security: &HttpSecurityPolicy,
    readiness: &ReadinessCoordinator,
    now: Instant,
    output: &mut O,
) -> Result<HttpIngressRootOutcome<'request>, HttpIngressRootError<O::Error>> {
    let ingress = dispatch_bound(request);
    // stage global security before a probe, redirect or downstream owner can answer
    security
        .stage(&ingress, output)
        .map_err(HttpIngressRootError::Output)?;
    // probe and final browser fallback retain their existing typed source owners
    let ingress = match select_probe_web(ingress, context, readiness, now) {
        ProbeWebIngress::Probe(probe) => {
            return match probe.handoff() {
                IngressProbeHandoff::Respond(response) => {
                    response
                        .write(output)
                        .map_err(HttpIngressRootError::Output)?;
                    Ok(HttpIngressRootOutcome::Written)
                }
                IngressProbeHandoff::Await { .. } => Ok(HttpIngressRootOutcome::ProbeAwait(probe)),
                IngressProbeHandoff::NonProbe(_) => {
                    Ok(HttpIngressRootOutcome::InconsistentProbe(probe))
                }
            };
        }
        ProbeWebIngress::Web(body) => return Ok(HttpIngressRootOutcome::Web(body)),
        ProbeWebIngress::Handoff(ingress) => ingress,
    };
    use HttpIngressHandoffOwner as Owner;
    // consume the exact report selection so its POST and OPTIONS capabilities survive without redispatch
    if matches!(
        ingress.selection().mount,
        IngressMount::LegacyAdReport | IngressMount::AdReport
    ) {
        let (owner, ingress) =
            match execute_owned_ad_report_ingress_terminal(ingress, context.freshness, output)
                .map_err(HttpIngressRootError::AdReport)?
            {
                OwnedAdReportIngressTerminal::Responded => {
                    return Ok(HttpIngressRootOutcome::Written);
                }
                OwnedAdReportIngressTerminal::Post(route) => {
                    return Ok(HttpIngressRootOutcome::AdReportPost { route, context });
                }
                OwnedAdReportIngressTerminal::AutomaticOptions(options) => {
                    return Ok(HttpIngressRootOutcome::AdReportAutomaticOptions {
                        options,
                        context,
                    });
                }
                OwnedAdReportIngressTerminal::Continue(ingress) => {
                    (Owner::AdReportContinue, ingress)
                }
                OwnedAdReportIngressTerminal::ForwardParser { ingress, failure } => {
                    (Owner::AdReportParser(failure), ingress)
                }
                OwnedAdReportIngressTerminal::NotSelected(ingress)
                | OwnedAdReportIngressTerminal::InconsistentSelection(ingress) => {
                    (Owner::InconsistentSelection, ingress)
                }
            };
        return Ok(HttpIngressRootOutcome::Selected(BoundHttpIngressHandoff {
            owner,
            ingress,
            context,
        }));
    }
    // exact webhook options never enter header factories, parser or the ordinary api router
    if ingress.selection().mount == IngressMount::RevenueCatWebhook
        && ingress.request().method == "OPTIONS"
    {
        return Ok(HttpIngressRootOutcome::RevenueCatAutomaticOptions {
            options: BoundRouterOptions::selected(ingress, RouterOptionsMethods::Post),
            context,
        });
    }
    let owner = match &ingress.selection().mount {
        IngressMount::HttpsRedirect { .. } => {
            // only the existing selected redirect writer can emit the early response
            if let Some(redirect) = plan_early_https_redirect(&ingress, context.accept) {
                redirect
                    .write(output)
                    .map_err(HttpIngressRootError::Output)?;
                return Ok(HttpIngressRootOutcome::Written);
            }
            Owner::InconsistentSelection
        }
        IngressMount::InvalidRedirectInput => Owner::InvalidRedirectInput,
        IngressMount::LegacyAdReport | IngressMount::AdReport => Owner::InconsistentSelection,
        IngressMount::RevenueCatWebhook => Owner::RevenueCatWebhook,
        IngressMount::NativeAutomatic => Owner::Native,
        IngressMount::OrdinaryApi(ApiClass::PaidProvider) => Owner::Paid,
        IngressMount::OrdinaryApi(_) => Owner::Ordinary,
        IngressMount::Probe(_) | IngressMount::WebStaticFallback => Owner::InconsistentSelection,
    };
    Ok(HttpIngressRootOutcome::Selected(BoundHttpIngressHandoff {
        owner,
        ingress,
        context,
    }))
}

#[cfg(test)]
#[path = "http_ingress_root_application_tests.rs"]
mod tests;
