//! Connect exact RevenueCat ingress selection to its limiter-owned raw body reader.

use super::{
    body_policy::{BodyMeta, BodyProfile, BodyRefusal},
    ingress_body_handoff::{
        BodyErrorBoundary, BodyParserOwner, IngressBodyPlan, RouteLocalRequirement, prepare_body,
    },
    ingress_dispatch::{ApiErrorBoundary, BoundIngress, IngressBody, IngressMount},
    revenue_cat_webhook::{
        RawWebhook, WebhookEnvironment, WebhookRejection, begin_webhook, webhook_environment,
    },
};

/// Preserve the provider environment with the admitted raw-byte owner.
pub struct SelectedRawWebhook<'a> {
    ingress: BoundIngress<'a>,
    environment: WebhookEnvironment,
    raw: RawWebhook,
}

impl<'a> SelectedRawWebhook<'a> {
    /// Expose the route-bound provider environment without reading body bytes.
    pub const fn environment(&self) -> WebhookEnvironment {
        self.environment
    }

    /// Transfer the admitted raw reader to existing webhook byte custody.
    pub fn into_raw(self) -> RawWebhook {
        self.raw
    }

    /// Transfer the sole guarded reader and its original request to application framing.
    pub(super) fn into_parts(self) -> (BoundIngress<'a>, WebhookEnvironment, RawWebhook) {
        (self.ingress, self.environment, self.raw)
    }
}

/// Distinguish route-owned refusals from the outer ordinary API error envelope.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IngressWebhookFailure {
    Route(WebhookRejection),
    OrdinaryApi(BodyRefusal),
}

/// Bind one refusal to the same environment selected before the limiter.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct IngressWebhookRefusal {
    pub environment: WebhookEnvironment,
    pub failure: IngressWebhookFailure,
}

/// Outcome before signature, JSON, storage or provider effects.
pub enum IngressWebhookDecision<'a> {
    NotSelected(BoundIngress<'a>),
    BodyFreeOptions(BoundIngress<'a>),
    Ready(SelectedRawWebhook<'a>),
    Rejected(SelectedWebhookRefusal<'a>),
    InconsistentSelection(BoundIngress<'a>),
}

/// Keep an already rate-admitted refusal from exposing a reusable ingress.
pub struct SelectedWebhookRefusal<'a> {
    ingress: BoundIngress<'a>,
    refusal: IngressWebhookRefusal,
}

impl<'a> SelectedWebhookRefusal<'a> {
    /// Observe only the terminal's selected error class.
    pub const fn refusal(&self) -> IngressWebhookRefusal {
        self.refusal
    }

    /// Transfer terminal-only custody to the application response owner.
    pub(super) fn into_parts(self) -> (BoundIngress<'a>, IngressWebhookRefusal) {
        (self.ingress, self.refusal)
    }
}

/// Run only the exact selected POST through limiter then raw admission.
pub fn handoff_webhook<'a>(
    ingress: BoundIngress<'a>,
    body: BodyMeta<'_>,
    take_rate_slot: impl FnOnce() -> bool,
) -> IngressWebhookDecision<'a> {
    let request = ingress.request();
    let selection = ingress.selection();
    // earlier terminals already own the response and cannot invoke the provider limiter
    if selection.mount != IngressMount::RevenueCatWebhook {
        return IngressWebhookDecision::NotSelected(ingress);
    }
    let method = request.method;
    let target = request.target;
    // automatic options terminates in the webhook router without middleware effects
    if selection.body == IngressBody::None {
        let registered = method == "OPTIONS"
            && selection.api_error_boundary == ApiErrorBoundary::None
            && webhook_environment("POST", target).is_some();
        return if registered {
            IngressWebhookDecision::BodyFreeOptions(ingress)
        } else {
            IngressWebhookDecision::InconsistentSelection(ingress)
        };
    }
    // a selected provider post must retain the exact top-level body and error policy
    if selection.body != IngressBody::Verified(BodyProfile::RevenueCatRaw)
        || selection.api_error_boundary != ApiErrorBoundary::None
    {
        return IngressWebhookDecision::InconsistentSelection(ingress);
    }
    let Some(environment) = webhook_environment(method, target) else {
        return IngressWebhookDecision::InconsistentSelection(ingress);
    };
    let IngressBodyPlan::RouteLocal(capability) = prepare_body(selection) else {
        return IngressWebhookDecision::InconsistentSelection(ingress);
    };
    // consume only the capability produced for limiter-before-raw RevenueCat parsing
    if capability.profile() != BodyProfile::RevenueCatRaw
        || capability.parser_owner() != BodyParserOwner::RevenueCatRoute
        || capability.error_boundary() != BodyErrorBoundary::OrdinaryApi
        || capability.requirement() != RouteLocalRequirement::RevenueCatRateLimit
    {
        return IngressWebhookDecision::InconsistentSelection(ingress);
    }
    // the existing webhook reader owns the real limiter-first admission order
    match begin_webhook(environment, take_rate_slot, body) {
        Ok(raw) => IngressWebhookDecision::Ready(SelectedRawWebhook {
            ingress,
            environment,
            raw,
        }),
        Err(WebhookRejection::EarlyParser(reason)) => {
            IngressWebhookDecision::Rejected(SelectedWebhookRefusal {
                ingress,
                refusal: IngressWebhookRefusal {
                    environment,
                    failure: IngressWebhookFailure::OrdinaryApi(reason),
                },
            })
        }
        Err(rejection) => IngressWebhookDecision::Rejected(SelectedWebhookRefusal {
            ingress,
            refusal: IngressWebhookRefusal {
                environment,
                failure: IngressWebhookFailure::Route(rejection),
            },
        }),
    }
}
