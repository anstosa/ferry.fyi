//! Compare webhook handoff decisions with an inert current-Express fixture.

#![allow(dead_code)]
#![forbid(unsafe_code)]

#[path = "../contract/native_checkin_source.rs"]
pub mod contract;

mod api_policy;
mod body_policy;
mod cache;
mod early_policy;
mod ingress_body_handoff;
mod ingress_dispatch;
mod ingress_webhook_handoff;
mod native_ingress_gate;
mod probes;
mod revenue_cat_webhook;

use body_policy::{BodyMeta, BodyRefusal, ContentCoding, DeclaredLength};
use early_policy::PeerTransport;
use ingress_dispatch::{IngressRequest, dispatch_bound};
use ingress_webhook_handoff::{IngressWebhookDecision, IngressWebhookFailure, handoff_webhook};
use revenue_cat_webhook::{WebhookEnvironment, WebhookRejection};
use std::io::{self, BufRead};

/// Execute only the shared bounded webhook selection matrix.
fn main() {
    // preserve declared ordering for deterministic Node and Rust comparison
    for line in io::stdin().lock().lines() {
        let line = line.expect("fixture input");
        println!("{}", observe(&line));
    }
}

/// Project selection, limiter and raw-admission effects without provider work.
fn observe(line: &str) -> String {
    let fields: Vec<_> = line.split('\t').collect();
    let [id, method, target, limiter, body_mode] = fields.as_slice() else {
        panic!("bad webhook fixture");
    };
    let request = IngressRequest {
        production: false,
        transport: PeerTransport::Direct { tls: false },
        method,
        target,
        authority: Some("ferry.fyi"),
        hostname: Some("ferry.fyi"),
    };
    let ingress = dispatch_bound(request);
    let mut trace = Vec::new();
    let decision = handoff_webhook(ingress, fixture_body(body_mode), || {
        trace.push("limiter");
        *limiter == "allow"
    });
    let (outcome, environment, boundary) = match decision {
        IngressWebhookDecision::NotSelected(_) => ("not-selected", "-", "-"),
        IngressWebhookDecision::BodyFreeOptions(_) => ("body-free", "-", "-"),
        IngressWebhookDecision::InconsistentSelection(_) => ("inconsistent", "-", "-"),
        IngressWebhookDecision::Ready(selected) => {
            trace.push("raw");
            let environment = environment_name(selected.environment());
            let mut raw = selected.into_raw();
            raw.append(b"{}").expect("fixture raw bytes");
            ("ready", environment, "-")
        }
        IngressWebhookDecision::Rejected(refusal) => {
            let refusal = refusal.refusal();
            let environment = environment_name(refusal.environment);
            // every non-limiter refusal occurs after raw middleware selection
            if !matches!(
                refusal.failure,
                IngressWebhookFailure::Route(WebhookRejection::RateLimited)
            ) {
                trace.push("raw");
            }
            match refusal.failure {
                IngressWebhookFailure::Route(WebhookRejection::RateLimited) => {
                    ("route:rate-limited", environment, "route")
                }
                IngressWebhookFailure::Route(WebhookRejection::InvalidBody) => {
                    ("route:invalid-body", environment, "route")
                }
                IngressWebhookFailure::OrdinaryApi(BodyRefusal::PayloadTooLarge) => (
                    "ordinary-api:payload-too-large",
                    environment,
                    "ordinary-api",
                ),
                _ => panic!("unexpected fixture refusal"),
            }
        }
    };
    format!(
        "{id}\t{outcome}\t{environment}\t{boundary}\t{}",
        if trace.is_empty() {
            "-".to_owned()
        } else {
            trace.join(",")
        }
    )
}

/// Build one body metadata case without allocating representation bytes.
fn fixture_body(mode: &str) -> BodyMeta<'static> {
    BodyMeta {
        has_body: true,
        application_json: mode != "unselected",
        charset: None,
        declared: match mode {
            "valid" => DeclaredLength::Decimal(2),
            "oversized" | "parser-error" | "unselected" => DeclaredLength::IntegerTooLarge,
            _ => panic!("bad body mode"),
        },
        coding: ContentCoding::Identity,
    }
}

/// Name one route-bound provider environment.
fn environment_name(environment: WebhookEnvironment) -> &'static str {
    // keep production and sandbox distinct in fixture output
    match environment {
        WebhookEnvironment::Production => "production",
        WebhookEnvironment::Sandbox => "sandbox",
    }
}

#[cfg(test)]
#[path = "ingress_webhook_handoff_tests.rs"]
mod tests;
