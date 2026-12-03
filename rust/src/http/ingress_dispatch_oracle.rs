//! Compare pure Rust ingress selection with the inert current-Node fixture.

#![allow(dead_code)]
#![forbid(unsafe_code)]

#[path = "../contract/native_checkin_source.rs"]
pub mod contract;

mod api_policy;
mod body_policy;
mod cache;
mod early_policy;
mod ingress_dispatch;
mod probes;

use body_policy::BodyProfile;
use early_policy::PeerTransport;
use ingress_dispatch::{
    ApiErrorBoundary, IngressBody, IngressMount, IngressRequest, TransportPath, dispatch,
};
use std::io::{self, BufRead};

/// Project every declared fixture row without constructing an HTTP runtime.
fn main() {
    // consume only the bounded matrix emitted by the Node fixture
    for line in io::stdin().lock().lines() {
        let line = line.expect("fixture input");
        let values: Vec<_> = line.split('\t').collect();
        let [id, mode, secure, method, target, hostname, _failure] = values.as_slice() else {
            panic!("bad ingress fixture");
        };
        let result = dispatch(IngressRequest {
            production: *mode == "prod",
            transport: PeerTransport::Direct {
                tls: *secure == "secure",
            },
            method,
            target,
            authority: Some("ferry.fyi"),
            hostname: (*hostname != "-").then_some(*hostname),
        });
        let mount = mount_name(&result.mount);
        println!(
            "{id}\t{}\t{mount}\t{}\t{}",
            transport_name(result.transport_path),
            body_name(result.body),
            boundary_name(result.api_error_boundary),
        );
    }
}

/// Name the selected transport branch for parity output.
fn transport_name(path: TransportPath) -> &'static str {
    // keep output labels separate from production types
    match path {
        TransportPath::ProbeFirst => "probe-first",
        TransportPath::NativeSpecific => "native-specific",
        TransportPath::GlobalHttps => "global-https",
        TransportPath::NotApplied => "not-applied",
    }
}

/// Name the selected terminal mount without rechecking verified API policy.
fn mount_name(mount: &IngressMount) -> &'static str {
    // expose only route identity, never redirect or handler effects
    match mount {
        IngressMount::Probe(probes::ProbeRoute::Health) => "probe-health",
        IngressMount::Probe(probes::ProbeRoute::Ready) => "probe-ready",
        IngressMount::Probe(probes::ProbeRoute::Options) => "probe-options",
        IngressMount::HttpsRedirect { .. } => "https-redirect",
        IngressMount::InvalidRedirectInput => "invalid-redirect",
        IngressMount::LegacyAdReport => "legacy-ad-report",
        IngressMount::AdReport => "ad-report",
        IngressMount::RevenueCatWebhook => "revenuecat-webhook",
        IngressMount::NativeAutomatic => "native-automatic",
        IngressMount::OrdinaryApi(_) => "ordinary-api",
        IngressMount::WebStaticFallback => "web-static-fallback",
    }
}

/// Name the selected verified or nested body boundary and byte limit.
fn body_name(body: IngressBody) -> &'static str {
    // bind each output to its typed profile and fixed limit
    match body {
        IngressBody::None => "-",
        IngressBody::Verified(BodyProfile::AdReportJson) => "ad-report-json:4096",
        IngressBody::Verified(BodyProfile::AdsJson) => "ads-json:2048",
        IngressBody::Verified(BodyProfile::CommonJson) => "common-json:102400",
        IngressBody::Verified(BodyProfile::NativeCandidate) => "native-json:4096",
        IngressBody::Verified(BodyProfile::RevenueCatRaw) => "revenuecat-raw:262144",
        IngressBody::AdReportJson => "ad-report-json:4096",
    }
}

/// Name whether the ordinary API error middleware owns failures.
fn boundary_name(boundary: ApiErrorBoundary) -> &'static str {
    // preserve absence as a distinct tested outcome
    match boundary {
        ApiErrorBoundary::None => "-",
        ApiErrorBoundary::Ordinary => "ordinary-api",
    }
}

#[cfg(test)]
#[path = "ingress_dispatch_tests.rs"]
mod tests;
