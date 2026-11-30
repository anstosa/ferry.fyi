//! execute sealed ad-report selections and deliver only finalized wire responses.
//!
//! ingress selection, JSON parsing, report effects, and wire serialization remain with their
//! existing owners. This terminal consumes a response exactly once and returns every automatic,
//! parser, effect, or route fallthrough to its original runtime owner without replay.

use crate::api::{
    ad_report_application::{
        AdReportApplicationEffects, AdReportRateLimitOwner, AdReportTaskOwner,
    },
    ad_report_route_wire::AdReportWireDispatch,
    ad_report_service::{AdReportServiceEffects, AdReportServiceError},
    ad_report_surface::{
        AdReportJsonParserFailure, AdReportPrivateHeaders, AdReportRateLimitResult,
    },
    public_schedule_json::ScheduleWireError,
};

use super::{
    ad_report_ingress::{
        AdReportAutomaticOptions, AdReportIngressJsonParser, AdReportIngressResolution,
        AdReportPostIngressError, AdReportPostIngressRoute, BoundAdReportPost,
        OwnedAdReportAutomaticOptions, OwnedAdReportIngressResolution, OwnedAdReportPostRoute,
        resolve_ad_report_ingress, resolve_owned_ad_report_ingress,
    },
    buffered_response_writer::BufferedResponseSink,
    framed_request_body::DrainedBodyOutput,
    freshness::Freshness,
    ingress_dispatch::BoundIngress,
    web_body_error_application::select_report_default_error,
};

/// preserve every nonresponse wire outcome with its original parser or effect custody.
pub enum AdReportWireTerminal<E> {
    Responded,
    Continue,
    ForwardEffect {
        error: E,
        private: AdReportPrivateHeaders,
        rate_limit: AdReportRateLimitResult,
    },
    ForwardParser(AdReportJsonParserFailure),
}

/// preserve every top-level report selection that is not a body-free response.
pub enum AdReportIngressTerminal<'head, 'request> {
    Responded,
    Continue,
    ForwardParser(AdReportJsonParserFailure),
    NotSelected,
    InconsistentSelection,
    AutomaticOptions(AdReportAutomaticOptions<'head, 'request>),
    Post(AdReportPostIngressRoute<'head, 'request>),
}

/// keep serialization, POST-boundary, and physical output failures distinct.
#[derive(Debug)]
pub enum AdReportTerminalError<O> {
    Wire(ScheduleWireError),
    Post(AdReportPostIngressError),
    Output(O),
}

/// write one finalized dispatch or return its nonterminal custody unchanged.
fn write_ad_report_wire_terminal<E, O>(
    ingress: &BoundIngress<'_>,
    dispatch: AdReportWireDispatch<E>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<AdReportWireTerminal<E>, AdReportTerminalError<O::Error>>
where
    O: BufferedResponseSink,
{
    // consume only a finalized response and retain every other owner boundary
    match dispatch {
        AdReportWireDispatch::Respond(response) => {
            response
                .write(
                    ingress.request().method,
                    freshness,
                    ingress.selection().cache.headers(),
                    ingress.selection().strict_transport_security,
                    output,
                )
                .map_err(AdReportTerminalError::Output)?;
            Ok(AdReportWireTerminal::Responded)
        }
        AdReportWireDispatch::Continue => Ok(AdReportWireTerminal::Continue),
        AdReportWireDispatch::ForwardEffect {
            error,
            private,
            rate_limit,
        } => Ok(AdReportWireTerminal::ForwardEffect {
            error,
            private,
            rate_limit,
        }),
        AdReportWireDispatch::ForwardParser(failure) => {
            Ok(AdReportWireTerminal::ForwardParser(failure))
        }
    }
}

/// select and write only legacy or modern body-free report responses.
pub fn execute_ad_report_ingress_terminal<'head, 'request, O>(
    ingress: &'head BoundIngress<'request>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<AdReportIngressTerminal<'head, 'request>, AdReportTerminalError<O::Error>>
where
    O: BufferedResponseSink,
{
    let dispatch = match resolve_ad_report_ingress(ingress) {
        AdReportIngressResolution::NotSelected => {
            return Ok(AdReportIngressTerminal::NotSelected);
        }
        AdReportIngressResolution::InconsistentSelection => {
            return Ok(AdReportIngressTerminal::InconsistentSelection);
        }
        AdReportIngressResolution::AutomaticOptions(options) => {
            return Ok(AdReportIngressTerminal::AutomaticOptions(options));
        }
        AdReportIngressResolution::Post(route) => {
            return Ok(AdReportIngressTerminal::Post(route));
        }
        AdReportIngressResolution::Legacy(route) => {
            route.execute().map_err(AdReportTerminalError::Wire)?
        }
        AdReportIngressResolution::Static(route) => {
            route.execute().map_err(AdReportTerminalError::Wire)?
        }
    };
    // body-free routes cannot originate an effect error but may still retain parser custody
    match write_ad_report_wire_terminal(ingress, dispatch, freshness, output)? {
        AdReportWireTerminal::Responded => Ok(AdReportIngressTerminal::Responded),
        AdReportWireTerminal::Continue => Ok(AdReportIngressTerminal::Continue),
        AdReportWireTerminal::ForwardParser(failure) => {
            Ok(AdReportIngressTerminal::ForwardParser(failure))
        }
        AdReportWireTerminal::ForwardEffect { error, .. } => match error {},
    }
}

/// Root-owned ad-report result retains the exact POST/OPTIONS capability and every handoff.
pub enum OwnedAdReportIngressTerminal<'request> {
    Responded,
    Continue(BoundIngress<'request>),
    ForwardParser {
        ingress: BoundIngress<'request>,
        failure: AdReportJsonParserFailure,
    },
    NotSelected(BoundIngress<'request>),
    InconsistentSelection(BoundIngress<'request>),
    AutomaticOptions(OwnedAdReportAutomaticOptions<'request>),
    Post(OwnedAdReportPostRoute<'request>),
}

/// Terminate an owned body-free selection or retain its exact existing route capability.
pub fn execute_owned_ad_report_ingress_terminal<'request, O: BufferedResponseSink>(
    ingress: BoundIngress<'request>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<OwnedAdReportIngressTerminal<'request>, AdReportTerminalError<O::Error>> {
    use OwnedAdReportIngressTerminal as Terminal;
    let (ingress, dispatch) = match resolve_owned_ad_report_ingress(ingress) {
        OwnedAdReportIngressResolution::NotSelected(ingress) => {
            return Ok(Terminal::NotSelected(ingress));
        }
        OwnedAdReportIngressResolution::InconsistentSelection(ingress) => {
            return Ok(Terminal::InconsistentSelection(ingress));
        }
        OwnedAdReportIngressResolution::AutomaticOptions(options) => {
            return Ok(Terminal::AutomaticOptions(options));
        }
        OwnedAdReportIngressResolution::Post(route) => return Ok(Terminal::Post(route)),
        OwnedAdReportIngressResolution::Static(route) => route.execute(),
    };
    let dispatch = dispatch.map_err(AdReportTerminalError::Wire)?;
    // consume only the selected existing finalized wire response
    match write_ad_report_wire_terminal(&ingress, dispatch, freshness, output)? {
        AdReportWireTerminal::Responded => Ok(Terminal::Responded),
        AdReportWireTerminal::Continue => Ok(Terminal::Continue(ingress)),
        AdReportWireTerminal::ForwardParser(failure) => {
            Ok(Terminal::ForwardParser { ingress, failure })
        }
        AdReportWireTerminal::ForwardEffect { error, .. } => match error {},
    }
}

/// execute and write one drained report post without replaying parser or report effects
pub async fn execute_ad_report_post_terminal<'head, 'request, O, L, P, S>(
    request: BoundAdReportPost<'head, 'request>,
    drained: DrainedBodyOutput,
    parser: &mut P,
    effects: &mut AdReportApplicationEffects<O, L>,
    output: &mut S,
) -> Result<
    AdReportWireTerminal<AdReportServiceError<<O::Source as AdReportServiceEffects>::Error>>,
    AdReportTerminalError<S::Error>,
>
where
    O: AdReportTaskOwner,
    L: AdReportRateLimitOwner,
    P: AdReportIngressJsonParser,
    S: BufferedResponseSink,
{
    let ingress = request.ingress();
    let dispatch = request
        .execute(parser, effects)
        .await
        .map_err(AdReportTerminalError::Post)?;
    let error = match &dispatch {
        AdReportWireDispatch::ForwardParser(failure) => Some((failure.status(), None)),
        AdReportWireDispatch::ForwardEffect {
            error,
            private,
            rate_limit,
        } => {
            // use only the known source status rather than guessing from a driver error
            error
                .status()
                .map(|status| (status, Some((*private, rate_limit))))
        }
        _ => None,
    };
    // production outer errors use the same fixed document as express finalhandler
    if let Some((status, handler)) = error
        && let Some(response) = select_report_default_error(ingress, status)
    {
        response
            .write(drained, handler, output)
            .map_err(AdReportTerminalError::Output)?;
        return Ok(AdReportWireTerminal::Responded);
    }
    // POST never uses conditional freshness
    write_ad_report_wire_terminal(ingress, dispatch, Freshness::default(), output)
}

#[cfg(test)]
#[path = "ad_report_terminal_application_tests.rs"]
mod tests;
