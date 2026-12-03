//! Compose sealed raw webhook selection, transport framing and the existing durable route.

use crate::{
    api::{
        ordinary_ingress_policy_wire::finalize_revenuecat_before_wrapper,
        ordinary_intake_terminal::OrdinaryTerminalError,
    },
    contract::WsfStatus,
};

use super::{
    api_policy::ApiError,
    body_decode_stream::{BodyDecoder, DecodeFailure},
    body_policy::{BodyMeta, BodyProfile, ContentCoding},
    buffered_response_writer::BufferedResponseSink,
    framed_request_body::{
        BodyErrorOutput, BodyOutputReadiness, DrainedBodyOutput, FramedRequestBody,
        RequestBodyFailure, RequestBodyFrame,
    },
    ingress_body_error::{EarlyBodyError, plan_early_body_error, plan_early_body_refusal},
    ingress_body_handoff::{
        BodyErrorBoundary, BodyParserOwner, IngressBodyPlan, IngressBodyRefusal, prepare_body,
    },
    ingress_dispatch::BoundIngress,
    ingress_webhook_handoff::{
        IngressWebhookDecision, IngressWebhookFailure, IngressWebhookRefusal, handoff_webhook,
    },
    rate_limit::Draft8Headers,
    revenue_cat_webhook::{
        PendingRawWebhook, WebhookDispatchError, WebhookEffects, WebhookEnvironment,
        WebhookHeaders, WebhookRejection,
    },
    revenuecat_response_output::{
        RevenueCatRefusalOutput, RevenueCatResponseHeaders, write_revenuecat_refusal,
    },
    router_options::{BoundRouterOptions, RouterOptionsMethods},
};

/// keep the limiter decision and emitted headers from the same hit
pub enum WebhookRateDecision {
    Allowed(Draft8Headers),
    Denied(Draft8Headers),
}

/// Keep the original request with every pre-dispatch terminal.
pub enum WebhookApplicationPreparation<'a, D> {
    Handoff(BoundIngress<'a>),
    Options(BoundRouterOptions<'a>),
    Rejected(BoundWebhookRefusal<'a>),
    ReaderFailed(WebhookApplicationReadFailure<'a>),
    InconsistentSelection(WebhookApplicationInvariantFailure<'a>),
    Ready(BoundWebhookReader<'a, D>),
}

/// Preserve the actual framing or decoder failure for the original response owner.
pub struct WebhookApplicationReadFailure<'a> {
    ingress: BoundIngress<'a>,
    rate: Draft8Headers,
    failure: RequestBodyFailure,
}

impl WebhookApplicationReadFailure<'_> {
    /// Borrow only the failed request metadata after its reader was consumed.
    pub const fn ingress(&self) -> &BoundIngress<'_> {
        &self.ingress
    }

    /// expose the observed failure without enabling reclassification
    pub const fn failure(&self) -> RequestBodyFailure {
        self.failure
    }

    /// send only normalized decoder failures after a writable drain
    pub fn settle<S: BufferedResponseSink>(
        self,
        readiness: BodyOutputReadiness,
        wsf_status: impl FnOnce() -> WsfStatus,
        sink: &mut S,
    ) -> Result<BodyErrorOutput<Self>, OrdinaryTerminalError<S::Error>> {
        // lost transport custody cannot sample status or emit headers
        if readiness == BodyOutputReadiness::TransportUnowned {
            return Ok(BodyErrorOutput::TransportUnowned);
        }
        let RequestBodyFailure::Decode(failure) = self.failure else {
            return Ok(BodyErrorOutput::Handoff(self));
        };
        let head = self.ingress.request();
        let EarlyBodyError::Api(error) = plan_early_body_error(head.method, head.target, failure)
        else {
            return Ok(BodyErrorOutput::Handoff(self));
        };
        let Some(drained) = readiness.drained() else {
            return Ok(BodyErrorOutput::AwaitDrain(self));
        };
        write_outer_error(drained, &self.ingress, self.rate, error, wsf_status, sink)?;
        Ok(BodyErrorOutput::Written)
    }
}

/// Keep an inconsistent selected route terminal without returning raw dispatch custody.
pub struct WebhookApplicationInvariantFailure<'a> {
    ingress: BoundIngress<'a>,
}

impl WebhookApplicationInvariantFailure<'_> {
    /// Observe the invariant failure's original route metadata.
    pub const fn ingress(&self) -> &BoundIngress<'_> {
        &self.ingress
    }
}

/// Keep one selected refusal bound to its sealed ingress and response owner.
pub struct BoundWebhookRefusal<'a> {
    ingress: BoundIngress<'a>,
    refusal: IngressWebhookRefusal,
    rate: Draft8Headers,
}

impl BoundWebhookRefusal<'_> {
    /// Borrow the original request without exposing a second dispatch capability.
    pub const fn ingress(&self) -> &BoundIngress<'_> {
        &self.ingress
    }

    /// settle bare route refusals or enveloped parser failures using the same rate hit
    pub fn settle<S: BufferedResponseSink>(
        self,
        readiness: BodyOutputReadiness,
        wsf_status: impl FnOnce() -> WsfStatus,
        sink: &mut S,
    ) -> Result<BodyErrorOutput<Self>, OrdinaryTerminalError<S::Error>> {
        // do not keep a writable reply when the physical response is already lost
        if readiness == BodyOutputReadiness::TransportUnowned {
            return Ok(BodyErrorOutput::TransportUnowned);
        }
        // an express raw parser refusal flows past its router to the outer api error sender
        if let IngressWebhookFailure::OrdinaryApi(reason) = self.refusal.failure {
            let Some(drained) = readiness.drained() else {
                return Ok(BodyErrorOutput::AwaitDrain(self));
            };
            let head = self.ingress.request();
            let EarlyBodyError::Api(error) = plan_early_body_refusal(
                head.method,
                head.target,
                IngressBodyRefusal {
                    profile: BodyProfile::RevenueCatRaw,
                    parser_owner: BodyParserOwner::RevenueCatRoute,
                    error_boundary: BodyErrorBoundary::OrdinaryApi,
                    reason,
                },
            ) else {
                return Ok(BodyErrorOutput::Handoff(self));
            };
            write_outer_error(drained, &self.ingress, self.rate, error, wsf_status, sink)?;
            return Ok(BodyErrorOutput::Written);
        }
        // only refusals decided before reading the body qualify as early output
        let early = matches!(
            self.refusal.failure,
            IngressWebhookFailure::Route(
                WebhookRejection::RateLimited | WebhookRejection::InvalidBody
            )
        );
        let writable = match readiness {
            BodyOutputReadiness::Drained => true,
            BodyOutputReadiness::WritableBeforeDrain => early,
            BodyOutputReadiness::DrainRequired | BodyOutputReadiness::TransportUnowned => false,
        };
        // keep every reply that cannot safely write in the same owner
        if !writable {
            return Ok(BodyErrorOutput::AwaitDrain(self));
        }
        let selection = self.ingress.selection();
        let headers = RevenueCatResponseHeaders {
            cache: selection.cache.headers(),
            strict_transport_security: selection.strict_transport_security,
            rate: Some(&self.rate),
        };
        match write_revenuecat_refusal(self.refusal, headers, sink)
            .map_err(OrdinaryTerminalError::Output)?
        {
            RevenueCatRefusalOutput::Written => Ok(BodyErrorOutput::Written),
            RevenueCatRefusalOutput::Pending(_) => Ok(BodyErrorOutput::Handoff(self)),
        }
    }
}

/// write the shared api format while retaining the webhook limiter fields
fn write_outer_error<S: BufferedResponseSink>(
    drained: DrainedBodyOutput,
    ingress: &BoundIngress<'_>,
    rate: Draft8Headers,
    error: ApiError<'static>,
    wsf_status: impl FnOnce() -> WsfStatus,
    sink: &mut S,
) -> Result<(), OrdinaryTerminalError<S::Error>> {
    let response = finalize_revenuecat_before_wrapper(drained, ingress, rate, error, wsf_status)
        .map_err(OrdinaryTerminalError::Wire)?;
    response
        .write(ingress.selection().strict_transport_security, sink)
        .map_err(OrdinaryTerminalError::Output)
}

/// Hold route identity beside the reader that owns the sole admitted budget.
pub struct BoundWebhookReader<'a, D> {
    ingress: BoundIngress<'a>,
    rate: Draft8Headers,
    pending: PendingRawWebhook,
    reader: FramedRequestBody<D>,
}

/// Acknowledge once or retain the exact outer/route failure custody.
pub enum WebhookApplicationCompletion<'a, E> {
    Acknowledged,
    ReaderFailed(WebhookApplicationReadFailure<'a>),
    Rejected(BoundWebhookRefusal<'a>),
    DispatchFailed(WebhookApplicationDispatchFailure<'a, E>),
    InconsistentSelection(WebhookApplicationInvariantFailure<'a>),
}

/// Preserve only a terminal error after verification, persistence or acknowledgement may have run.
pub struct WebhookApplicationDispatchFailure<'a, E> {
    ingress: BoundIngress<'a>,
    rate: Draft8Headers,
    pub error: WebhookDispatchError<E>,
}

impl<E> WebhookApplicationDispatchFailure<'_, E> {
    /// Borrow the original route without recreating an admitted raw-body owner.
    pub const fn ingress(&self) -> &BoundIngress<'_> {
        &self.ingress
    }

    /// retain the original pre-controller quota fields for outer dispatch failures
    pub const fn rate_headers(&self) -> &Draft8Headers {
        &self.rate
    }
}

/// Enter raw framing only after the sealed route's existing limiter has admitted the request.
pub fn prepare_webhook_application<'a, D: BodyDecoder>(
    ingress: BoundIngress<'a>,
    meta: BodyMeta<'_>,
    take_rate_slot: impl FnOnce() -> WebhookRateDecision,
    make_decoder: impl FnOnce(ContentCoding) -> Result<D, DecodeFailure>,
) -> WebhookApplicationPreparation<'a, D> {
    use WebhookApplicationPreparation as Preparation;

    let mut rate = None;
    let decision = handoff_webhook(ingress, meta, || {
        // capture the exact emitted headers without opening unselected rate effects
        match take_rate_slot() {
            WebhookRateDecision::Allowed(headers) => {
                rate = Some(headers);
                true
            }
            WebhookRateDecision::Denied(headers) => {
                rate = Some(headers);
                false
            }
        }
    });
    let selected = match decision {
        IngressWebhookDecision::NotSelected(ingress) => return Preparation::Handoff(ingress),
        IngressWebhookDecision::BodyFreeOptions(ingress) => {
            return Preparation::Options(BoundRouterOptions::selected(
                ingress,
                RouterOptionsMethods::Post,
            ));
        }
        IngressWebhookDecision::Rejected(selected) => {
            let (ingress, refusal) = selected.into_parts();
            let Some(rate) = rate else {
                return Preparation::InconsistentSelection(WebhookApplicationInvariantFailure {
                    ingress,
                });
            };
            return Preparation::Rejected(BoundWebhookRefusal {
                ingress,
                refusal,
                rate,
            });
        }
        IngressWebhookDecision::InconsistentSelection(ingress) => {
            return Preparation::InconsistentSelection(WebhookApplicationInvariantFailure {
                ingress,
            });
        }
        IngressWebhookDecision::Ready(selected) => selected,
    };
    let (ingress, _, raw) = selected.into_parts();
    let Some(rate) = rate else {
        return Preparation::InconsistentSelection(WebhookApplicationInvariantFailure { ingress });
    };
    let IngressBodyPlan::RouteLocal(capability) = prepare_body(ingress.selection()) else {
        return Preparation::InconsistentSelection(WebhookApplicationInvariantFailure { ingress });
    };
    // move the sole raw budget into framing instead of cloning body authority
    let Some((pending, budget)) = raw.into_framing() else {
        return Preparation::InconsistentSelection(WebhookApplicationInvariantFailure { ingress });
    };
    let Ok(budget) = capability.bind_revenuecat_framing(budget) else {
        return Preparation::InconsistentSelection(WebhookApplicationInvariantFailure { ingress });
    };
    let reader = match FramedRequestBody::new(budget, make_decoder) {
        Ok(reader) => reader,
        Err(failure) => {
            return Preparation::ReaderFailed(WebhookApplicationReadFailure {
                ingress,
                rate,
                failure,
            });
        }
    };
    Preparation::Ready(BoundWebhookReader {
        ingress,
        rate,
        pending,
        reader,
    })
}

impl<'a, D: BodyDecoder> BoundWebhookReader<'a, D> {
    /// lend the selected rate hit to the held acknowledgement adapter
    pub const fn rate_headers(&self) -> &Draft8Headers {
        &self.rate
    }

    /// consume the reader after the first rejected frame
    #[expect(
        clippy::result_large_err,
        reason = "the failed reader retains its head and limiter fields without a new allocation"
    )]
    pub fn frame(
        mut self,
        frame: RequestBodyFrame<'_>,
    ) -> Result<Self, WebhookApplicationReadFailure<'a>> {
        // the codec retains the exact first rejection when the reader is stopped
        if self.reader.frame(frame).is_err() {
            return Err(self.interrupted());
        }
        Ok(self)
    }

    /// Stop before signature or persistence when the transport does not complete.
    pub fn interrupted(self) -> WebhookApplicationReadFailure<'a> {
        WebhookApplicationReadFailure {
            ingress: self.ingress,
            rate: self.rate,
            failure: self.reader.interrupted(),
        }
    }

    /// Transfer the exact complete representation to the established raw route controller.
    pub async fn end<E: WebhookEffects>(
        self,
        headers: WebhookHeaders<'_>,
        effects: &mut E,
    ) -> WebhookApplicationCompletion<'a, E::Error> {
        use WebhookApplicationCompletion as Completion;

        let representation = match self.reader.end() {
            Ok(representation) => representation,
            Err(failure) => {
                return Completion::ReaderFailed(WebhookApplicationReadFailure {
                    ingress: self.ingress,
                    rate: self.rate,
                    failure,
                });
            }
        };
        let (accepted, body) = representation.into_validated_parts();
        // only the same complete raw-route proof may reach verification and durable effects
        if accepted.profile != BodyProfile::RevenueCatRaw
            || accepted.parser_owner != BodyParserOwner::RevenueCatRoute
            || accepted.error_boundary != BodyErrorBoundary::OrdinaryApi
            || accepted.bytes != body.bytes().len()
        {
            return Completion::InconsistentSelection(WebhookApplicationInvariantFailure {
                ingress: self.ingress,
            });
        }
        let environment = self.pending.environment();
        let Some(complete) = self.pending.complete(body) else {
            return Completion::InconsistentSelection(WebhookApplicationInvariantFailure {
                ingress: self.ingress,
            });
        };
        match complete.dispatch(headers, effects).await {
            Ok(()) => Completion::Acknowledged,
            Err(WebhookDispatchError::Rejected(rejection)) => {
                Completion::Rejected(BoundWebhookRefusal {
                    ingress: self.ingress,
                    refusal: webhook_refusal(environment, rejection),
                    rate: self.rate,
                })
            }
            Err(error) => Completion::DispatchFailed(WebhookApplicationDispatchFailure {
                ingress: self.ingress,
                rate: self.rate,
                error,
            }),
        }
    }
}

/// Keep early parser failures with the ordinary API adapter, not the route response.
fn webhook_refusal(
    environment: WebhookEnvironment,
    rejection: WebhookRejection,
) -> IngressWebhookRefusal {
    let failure = match rejection {
        WebhookRejection::EarlyParser(reason) => IngressWebhookFailure::OrdinaryApi(reason),
        rejection => IngressWebhookFailure::Route(rejection),
    };
    IngressWebhookRefusal {
        environment,
        failure,
    }
}

#[cfg(test)]
#[path = "webhook_application_tests.rs"]
mod tests;
