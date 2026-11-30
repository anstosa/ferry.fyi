//! Connect selected ingress probes to shared readiness and conditional sending.

use super::{
    coordinated_readiness::{
        ReadinessCoordinator, ReadinessEffect, ReadinessRequest, ReadinessWait,
    },
    freshness::Freshness,
    ingress_dispatch::{IngressMount, IngressRequest, IngressSelection, dispatch},
    probe_conditional::{ConditionalProbe, plan_selected_probe},
    probes::ProbeRoute,
};
use std::time::Instant;

/// Keep early headers with the exact response override selected by the route.
pub struct IngressProbeResponse {
    pub ingress: IngressSelection,
    pub response: ConditionalProbe,
}

/// A pending readiness request has no authority over its read or its timer.
pub struct PendingIngressProbe<'a> {
    ingress: IngressSelection,
    method: &'a str,
    freshness: Freshness<'a>,
    wait: ReadinessWait,
}

impl PendingIngressProbe<'_> {
    /// Preserve validators until after the actual readiness outcome is settled.
    pub async fn response(self) -> IngressProbeResponse {
        IngressProbeResponse {
            ingress: self.ingress,
            response: plan_selected_probe(
                ProbeRoute::Ready,
                self.method,
                self.freshness,
                self.wait.await,
            ),
        }
    }
}

/// Only the readiness owner receives an independent query and deadline ticket.
pub enum IngressProbeHandoff<'a> {
    NonProbe(IngressSelection),
    Respond(IngressProbeResponse),
    Await {
        initiate: Option<ReadinessEffect>,
        pending: PendingIngressProbe<'a>,
    },
}

/// Preserve the top-level selection and execute only its probe branch.
pub fn dispatch_probe<'a>(
    request: IngressRequest<'a>,
    freshness: Freshness<'a>,
    readiness: &ReadinessCoordinator,
    now: Instant,
) -> IngressProbeHandoff<'a> {
    let ingress = dispatch(request);
    let IngressMount::Probe(route) = &ingress.mount else {
        return IngressProbeHandoff::NonProbe(ingress);
    };
    let route = *route;
    let result = match route {
        ProbeRoute::Health | ProbeRoute::Options => ReadinessRequest::Resolved(false),
        ProbeRoute::Ready => readiness.request(now),
    };
    let (initiate, wait) = match result {
        ReadinessRequest::Resolved(ready) => {
            return IngressProbeHandoff::Respond(IngressProbeResponse {
                ingress,
                response: plan_selected_probe(route, request.method, freshness, ready),
            });
        }
        ReadinessRequest::Initiate { effect, wait } => (Some(effect), wait),
        ReadinessRequest::Join(wait) => (None, wait),
    };
    IngressProbeHandoff::Await {
        initiate,
        pending: PendingIngressProbe {
            ingress,
            method: request.method,
            freshness,
            wait,
        },
    }
}
