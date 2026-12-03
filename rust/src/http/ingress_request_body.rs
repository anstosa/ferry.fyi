//! Compose selected ingress, native admission and framed JSON body custody.

use super::{
    body_decode_stream::{BodyDecoder, DecodeFailure},
    body_policy::{BodyRefusal, ContentCoding, NativeWireFailure},
    framed_request_body::{FramedRequestBody, RequestBodyFailure},
    ingress_body_error::{EarlyBodyError, plan_early_body_refusal},
    ingress_body_handoff::{
        BodyErrorBoundary, IngressBodyAdmission, IngressBodyPlan, prepare_body,
    },
    ingress_dispatch::{BoundIngress, IngressMount},
    native_ingress_gate::{
        NativeBodyFreePermit, NativeEndpoint, NativeGateRefusal, NativeIngressDecision,
        NativeIngressHead, NativeIngressPolicy, gate_native_ingress,
    },
};

/// Outcome of routing a request head before any representation bytes are consumed.
pub enum RequestBodyPreparation<D> {
    NoParser,
    UnselectedMedia,
    Read(FramedRequestBody<D>),
    ParserRefused(EarlyBodyError),
    ReaderFailed(RequestBodyFailure),
    NativeRefused(NativeGateRefusal),
    NativeGuardBodyRefused(NativeWireFailure),
    NativeBodyFree(NativeBodyFreePermit),
    WebhookOwned,
    InconsistentSelection,
}

/// Enter only the selected decoder after any owning router has admitted it.
pub fn prepare_request_body<D: BodyDecoder>(
    ingress: &BoundIngress<'_>,
    head: NativeIngressHead<'_>,
    native_policy: NativeIngressPolicy<'_>,
    make_decoder: impl FnOnce(ContentCoding) -> Result<D, DecodeFailure>,
) -> RequestBodyPreparation<D> {
    let selection = ingress.selection();
    let admission = match selection.mount {
        // the separately owned raw path requires a limiter slot before reading bytes
        IngressMount::RevenueCatWebhook => return RequestBodyPreparation::WebhookOwned,
        IngressMount::NativeAutomatic => {
            match gate_native_ingress(ingress, head, native_policy) {
                NativeIngressDecision::NotNative => {
                    return RequestBodyPreparation::InconsistentSelection;
                }
                NativeIngressDecision::Refused(refusal) => {
                    return RequestBodyPreparation::NativeRefused(refusal);
                }
                NativeIngressDecision::Endpoint(NativeEndpoint::BodyFree(permit)) => {
                    return RequestBodyPreparation::NativeBodyFree(permit);
                }
                NativeIngressDecision::Endpoint(NativeEndpoint::Candidate(permit)) => {
                    // route selection alone cannot mint a native reader
                    let IngressBodyPlan::RouteLocal(capability) = prepare_body(selection) else {
                        return RequestBodyPreparation::InconsistentSelection;
                    };
                    let Ok(admission) = permit.activate_parser(capability) else {
                        return RequestBodyPreparation::InconsistentSelection;
                    };
                    admission
                }
            }
        }
        _ => match prepare_body(selection) {
            IngressBodyPlan::NoParser => return RequestBodyPreparation::NoParser,
            IngressBodyPlan::Immediate(capability) => capability.admit(head.body),
            IngressBodyPlan::RouteLocal(_) | IngressBodyPlan::InconsistentSelection => {
                return RequestBodyPreparation::InconsistentSelection;
            }
        },
    };
    match admission {
        IngressBodyAdmission::Unselected { .. } => RequestBodyPreparation::UnselectedMedia,
        IngressBodyAdmission::Refused(refusal) => {
            let request = ingress.request();
            let planned = plan_early_body_refusal(request.method, request.target, refusal);
            // keep the explicit native guards distinct from parser-owned refusals
            if let (BodyErrorBoundary::NativeRoute, EarlyBodyError::Native(wire)) =
                (refusal.error_boundary, planned)
                && matches!(
                    refusal.reason,
                    BodyRefusal::NativeEncoding
                        | BodyRefusal::NativeMediaType
                        | BodyRefusal::NativeDeclaredMalformed
                        | BodyRefusal::NativeDeclaredTooLarge
                )
            {
                return RequestBodyPreparation::NativeGuardBodyRefused(wire);
            }
            RequestBodyPreparation::ParserRefused(planned)
        }
        IngressBodyAdmission::Read(budget) => match FramedRequestBody::new(budget, make_decoder) {
            Ok(reader) => RequestBodyPreparation::Read(reader),
            Err(failure) => RequestBodyPreparation::ReaderFailed(failure),
        },
    }
}

#[cfg(test)]
#[path = "ingress_request_body_tests.rs"]
mod tests;
