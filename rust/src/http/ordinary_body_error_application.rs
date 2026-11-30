//! Finalize selected pre-wrapper ordinary body errors without advancing any handler.

use crate::{
    api::{
        ordinary_ingress_policy_wire::finalize_ordinary_before_wrapper,
        ordinary_intake_terminal::OrdinaryTerminalError,
    },
    contract::WsfStatus,
};

use super::{
    api_policy::ApiError,
    buffered_response_writer::BufferedResponseSink,
    framed_request_body::{BodyOutputReadiness, DrainedBodyOutput, RequestBodyFailure},
    ingress_body_error::{EarlyBodyError, plan_early_body_error},
    ingress_dispatch::BoundIngress,
    ordinary_request_body::{BoundOrdinaryReadFailure, OrdinaryBodyPreparation},
};

pub use super::framed_request_body::BodyErrorOutput as OrdinaryBodyErrorOutput;

/// write eligible metadata and reader-construction refusals only after drain
pub fn settle_ordinary_body_preparation<'request, D, S: BufferedResponseSink>(
    preparation: OrdinaryBodyPreparation<'request, D>,
    readiness: BodyOutputReadiness,
    wsf_status: impl FnOnce() -> WsfStatus,
    sink: &mut S,
) -> Result<
    OrdinaryBodyErrorOutput<OrdinaryBodyPreparation<'request, D>>,
    OrdinaryTerminalError<S::Error>,
> {
    // split the normalized document from states that still belong outside this sender
    let (ingress, error) = match &preparation {
        OrdinaryBodyPreparation::Refused {
            ingress,
            refusal: EarlyBodyError::Api(error),
        } => (ingress, Some(*error)),
        OrdinaryBodyPreparation::ReaderFailed { ingress, failure } => {
            (ingress, normalized_read_error(ingress, *failure))
        }
        _ => return Ok(non_response(preparation, readiness)),
    };
    // finish uses a borrowed head and never exposes a writable terminal
    if let (Some(drained), Some(error)) = (readiness.drained(), error) {
        write_error(drained, ingress, error, wsf_status, sink)?;
        return Ok(OrdinaryBodyErrorOutput::Written);
    }
    Ok(held_error(preparation, readiness, error.is_some()))
}

/// write a normalized codec failure without treating bad framing as a response
pub fn settle_ordinary_body_read_failure<'request, S: BufferedResponseSink>(
    failure: BoundOrdinaryReadFailure<'request>,
    readiness: BodyOutputReadiness,
    wsf_status: impl FnOnce() -> WsfStatus,
    sink: &mut S,
) -> Result<
    OrdinaryBodyErrorOutput<BoundOrdinaryReadFailure<'request>>,
    OrdinaryTerminalError<S::Error>,
> {
    let error = normalized_read_error(&failure.ingress, failure.failure);
    // finish only when the transport owns a drained response
    if let (Some(drained), Some(error)) = (readiness.drained(), error) {
        write_error(drained, &failure.ingress, error, wsf_status, sink)?;
        return Ok(OrdinaryBodyErrorOutput::Written);
    }
    Ok(held_error(failure, readiness, error.is_some()))
}

/// distinguish a known answer waiting for drain from a transport handoff
fn held_error<T>(
    pending: T,
    readiness: BodyOutputReadiness,
    has_error: bool,
) -> OrdinaryBodyErrorOutput<T> {
    // only transferable answers should ask transport to drain
    if has_error
        && matches!(
            readiness,
            BodyOutputReadiness::DrainRequired | BodyOutputReadiness::WritableBeforeDrain
        )
    {
        return OrdinaryBodyErrorOutput::AwaitDrain(pending);
    }
    non_response(pending, readiness)
}

/// drop every unresolved body when the transport no longer owns output
fn non_response<T>(pending: T, readiness: BodyOutputReadiness) -> OrdinaryBodyErrorOutput<T> {
    match readiness {
        BodyOutputReadiness::TransportUnowned => OrdinaryBodyErrorOutput::TransportUnowned,
        _ => OrdinaryBodyErrorOutput::Handoff(pending),
    }
}

/// Retain framing decisions with the transport and reuse existing decoder normalization.
fn normalized_read_error(
    ingress: &BoundIngress<'_>,
    failure: RequestBodyFailure,
) -> Option<ApiError<'static>> {
    let RequestBodyFailure::Decode(failure) = failure else {
        return None;
    };
    let request = ingress.request();
    match plan_early_body_error(request.method, request.target, failure) {
        EarlyBodyError::Api(error) => Some(error),
        _ => None,
    }
}

/// write one normalized response with the original request's transport headers
fn write_error<S: BufferedResponseSink>(
    drained: DrainedBodyOutput,
    ingress: &BoundIngress<'_>,
    error: ApiError<'static>,
    wsf_status: impl FnOnce() -> WsfStatus,
    sink: &mut S,
) -> Result<(), OrdinaryTerminalError<S::Error>> {
    let response = finalize_ordinary_before_wrapper(drained, ingress, error, wsf_status)
        .map_err(OrdinaryTerminalError::Wire)?;
    response
        .write(ingress.selection().strict_transport_security, sink)
        .map_err(OrdinaryTerminalError::Output)
}

#[cfg(test)]
#[path = "ordinary_body_error_application_tests.rs"]
mod tests;
