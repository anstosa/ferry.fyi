//! Close the ordinary middleware's terminal preflight only after the global body parser.

use super::{
    api_policy::{CorsPreflight, CorsResponse, OriginGuardOutcome},
    buffered_response_writer::{
        BufferedHeaderName as Name, BufferedHeaderValue as Value, BufferedResponseSink,
    },
    framed_request_body::DrainedBodyOutput,
    ingress_dispatch::BoundIngress,
    ordinary_ingress_policy::OrdinaryIngressAdmission,
    ordinary_request_body::OrdinaryParsedDispatch,
};
use crate::{
    api::{
        ordinary_ingress_policy_wire::{
            OrdinaryIngressPolicyWire, finalize_ordinary_ingress_policy,
        },
        ordinary_intake_terminal::OrdinaryTerminalError,
    },
    contract::WsfStatus,
};

/// write only the installed cors or explicit origin-guard terminal
pub(super) fn settle_ordinary_preflight<'request, T, S: BufferedResponseSink>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    _drained: DrainedBodyOutput,
    status: impl FnOnce() -> WsfStatus,
    sink: &mut S,
) -> Result<Option<OrdinaryParsedDispatch<'request, T>>, OrdinaryTerminalError<S::Error>> {
    use OrdinaryTerminalError as Error;
    // paid delegated options still retain their original parser owner and rate boundary
    let OrdinaryParsedDispatch::PreflightHeld {
        request,
        cors,
        outcome,
    } = dispatch
    else {
        return Ok(Some(dispatch));
    };
    let ingress = request.ingress();
    // cors can end before either guard and guards can end before downstream routing
    match outcome {
        OriginGuardOutcome::CorsPreflightEnded => {
            let preflight = cors.terminal_preflight.expect("enabled cors preflight");
            write_cors_preflight(ingress, cors, preflight, sink).map_err(Error::Output)?;
        }
        OriginGuardOutcome::SensitivePreflightDenied(error)
        | OriginGuardOutcome::PaidOriginDenied(error) => {
            let wire = finalize_ordinary_ingress_policy(
                ingress,
                OrdinaryIngressAdmission::OriginDenied { cors, error },
                status,
            )
            .map_err(Error::Wire)?;
            // the explicit deny always finalizes as a wrapped api error
            let OrdinaryIngressPolicyWire::Terminal(response) = wire else {
                unreachable!("origin denial is terminal");
            };
            response
                .write(ingress.selection().strict_transport_security, sink)
                .map_err(Error::Output)?;
        }
        OriginGuardOutcome::Continue => {
            return Ok(Some(OrdinaryParsedDispatch::PreflightHeld {
                request,
                cors,
                outcome,
            }));
        }
    }
    Ok(None)
}

/// write the cors package's direct end rather than the buffered sender's length rules
pub(super) fn write_cors_preflight<S: BufferedResponseSink>(
    ingress: &BoundIngress<'_>,
    cors: CorsResponse<'_>,
    preflight: CorsPreflight<'_>,
    sink: &mut S,
) -> Result<(), S::Error> {
    let selection = ingress.selection();
    let cache = selection.cache.headers();
    sink.status(preflight.status)?;
    // preserve early cache and transport fields and apply the selected cors origin
    for (name, value) in [
        (Name::CacheControl, cache.cache_control),
        (Name::CdnCacheControl, cache.cdn_cache_control),
        (Name::SurrogateControl, cache.surrogate_control),
        (
            Name::StrictTransportSecurity,
            selection.strict_transport_security,
        ),
        (Name::AccessControlAllowOrigin, cors.origin),
    ] {
        // absent fields leave existing transport metadata unchanged
        if let Some(value) = value {
            sink.set(name, Value::Text(value))?;
        }
    }
    sink.set(
        Name::AccessControlAllowMethods,
        Value::Text(preflight.methods),
    )?;
    // reflect only nonempty requested headers without parsing or reordering them
    if let Some(headers) = preflight.allow_headers {
        sink.set(Name::AccessControlAllowHeaders, Value::Text(headers))?;
    }
    // vary is present even when the requested header list was empty or absent
    if let Some(vary) = cors.vary {
        sink.vary(vary)?;
    }
    sink.set(Name::ContentLength, Value::Length(preflight.content_length))?;
    sink.end(None)
}
