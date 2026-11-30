//! Project the current Rust early path against the candidate Node inventory rows.

#[path = "../src/http/buffered_response.rs"]
mod buffered_response;
#[path = "../src/http/cache.rs"]
mod cache;
#[path = "../src/http/early_policy.rs"]
mod early_policy;
#[path = "../src/http/freshness.rs"]
mod freshness;
#[path = "../src/http/probe_conditional.rs"]
mod probe_conditional;
#[path = "../src/http/probes.rs"]
mod probes;

use early_policy::{Next, PeerTransport, decide};
use freshness::Freshness;
use probe_conditional::plan_probe;
use std::io::BufRead;

// project automatic options and conditional probe responses before redirects
fn main() {
    // test rows are the safe fixture-only URLs captured by the Node inventory checker
    for line in std::io::stdin().lock().lines() {
        let line = line.expect("probe fixture input");
        let [
            environment,
            forwarded,
            path,
            target,
            method,
            ready,
            if_none_match,
            cache_control,
        ] = line
            .split('\t')
            .collect::<Vec<_>>()
            .try_into()
            .expect("probe fixture row");
        assert!(matches!(environment, "production" | "development"));
        assert!(matches!(forwarded, "true" | "false"));
        assert!(matches!(ready, "true" | "false"));
        assert!(matches!(path, "/healthz" | "/readyz"));
        let peer = if forwarded == "true" {
            PeerTransport::TrustedProxy {
                tls: false,
                forwarded_proto: Some("https"),
            }
        } else {
            PeerTransport::Direct { tls: false }
        };
        let early = decide(
            environment == "production",
            peer,
            method,
            target,
            Some("fixture.invalid"),
        );
        let route = match (method, path) {
            ("OPTIONS", _) => probes::ProbeRoute::Options,
            ("GET" | "HEAD", "/healthz") => probes::ProbeRoute::Health,
            ("GET" | "HEAD", "/readyz") => probes::ProbeRoute::Ready,
            _ => panic!("unknown fixture route"),
        };
        assert_eq!(early.next, Next::Probe(route));
        let headers = early.cache.headers();
        assert_eq!(
            (
                headers.cache_control,
                headers.cdn_cache_control,
                headers.surrogate_control
            ),
            (None, None, None)
        );
        // auto options renders the same response independently of readiness
        if method == "OPTIONS" {
            assert_eq!(
                probes::handle_probe("OPTIONS", target, false),
                probes::handle_probe("OPTIONS", target, true)
            );
        }
        let mut readiness_checks = 0;
        let result = plan_probe(
            method,
            target,
            Freshness {
                if_none_match: (if_none_match != "-").then_some(if_none_match),
                cache_control: (cache_control != "-").then_some(cache_control),
                ..Default::default()
            },
            || {
                readiness_checks += 1;
                ready == "true"
            },
        )
        .expect("matched probe");
        let content_length = result
            .content_length
            .map_or_else(|| "-".to_owned(), |n| n.to_string());
        println!(
            "{environment}\t{forwarded}\t{path}\t{target}\t{method}\t{ready}\t{if_none_match}\t{cache_control}\t{}\t{}\t{}\t{}\t{content_length}\t{}\t{}\t{}\t{}\t{}\t-\t{readiness_checks}",
            result.status,
            std::str::from_utf8(result.body).expect("fixed probe word"),
            result.allow.unwrap_or("-"),
            result.content_type.unwrap_or("-"),
            result.cache_control.unwrap_or("-"),
            result.etag.unwrap_or("-"),
            result.retry_after.unwrap_or("-"),
            early.strict_transport_security.unwrap_or("-"),
            result.content_type_options.unwrap_or("-"),
        );
    }
}
