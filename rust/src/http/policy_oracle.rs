//! Output a bounded projection for comparison with current Node middleware.

mod api_policy;
mod buffered_response;
mod buffered_response_oracle;
mod cache;
mod early_policy;
// keep the shared response context reachable in this standalone crate
pub mod freshness;
mod http_date;
mod http_date_oracle;
mod probes;
mod static_asset;
mod static_range;
mod static_range_oracle;

use api_policy::{
    ApiClass, ApiError, ApiOriginRequest, ChallengeHint, ErrorEnvelope, ErrorHints,
    OriginGuardOutcome, RequestOrigin, ResponseStage, api_error, api_not_found,
    apply_api_origin_policy, classify_api_path, classify_api_request,
};
use early_policy::{Next, PeerTransport, decide};

// compare only parsed transport fields, not a second HTTP parser
fn main() {
    // run only the declared synthetic matrix
    for line in include_str!("policy_cases.tsv").lines() {
        let fields: Vec<&str> = line.split('\t').collect();
        let [id, mode, peer, proto, method, target, host] = fields.as_slice() else {
            panic!("invalid policy case");
        };
        let transport = peer_transport(peer, proto);
        let result = decide(*mode == "prod", transport, method, target, Some(host));
        let headers = result.cache.headers();
        let (decision, detail) = match result.next {
            Next::Probe(route) => {
                let response = probes::handle_probe(method, target, false).unwrap();
                let kind = match route {
                    probes::ProbeRoute::Health => "health",
                    probes::ProbeRoute::Ready => "ready",
                    probes::ProbeRoute::Options => "probe-options",
                };
                (kind, response.status.to_string())
            }
            Next::NativeTransportPolicy => ("native", "-".to_owned()),
            Next::Continue => ("continue", "-".to_owned()),
            Next::RedirectHttps { status, location } => {
                ("redirect", format!("{status} {location}"))
            }
            Next::InvalidRedirectInput => ("invalid", "-".to_owned()),
        };
        println!(
            "{id}\t{}\t{}\t{}\t{}\t{decision}\t{detail}",
            headers.cache_control.unwrap_or("-"),
            headers.cdn_cache_control.unwrap_or("-"),
            headers.surrogate_control.unwrap_or("-"),
            result.strict_transport_security.unwrap_or("-")
        );
    }
    oracle_api_policy();
    oracle_origin_policy();
    static_range_oracle::run();
    buffered_response_oracle::run();
    http_date_oracle::run();
}

// compare CORS options and the later origin guards without executing a browser
fn oracle_origin_policy() {
    // these are the exact WHATWG origins from the Node fixture configuration
    let trusted_origins = [
        "https://trusted.test",
        "https://other.test",
        "https://ports.test:4430",
        "https://mixed.test",
    ];
    // no environment, databases, or provider requests are needed for decisions
    for line in include_str!("origin_policy_cases.tsv").lines() {
        let fields: Vec<_> = line.split('\t').collect();
        let [
            id,
            method,
            raw_url,
            path,
            protocol,
            host,
            origin,
            requested_method,
            requested_headers,
        ] = fields.as_slice()
        else {
            panic!("invalid origin case");
        };
        let original_url = fixture_header(raw_url).unwrap_or("");
        let input = RequestOrigin {
            origin_header: fixture_header(origin),
            trusted_protocol: protocol,
            host_header: fixture_header(host),
            trusted_origins: &trusted_origins,
        };
        let (wire, outcome) = apply_api_origin_policy(ApiOriginRequest {
            method,
            original_url,
            path,
            requested_method: fixture_header(requested_method),
            requested_headers: fixture_header(requested_headers),
            origin: input,
        });
        let (wire_status, allow_methods, allow_headers, content_length) =
            match wire.terminal_preflight {
                Some(preflight) => (
                    preflight.status.to_string(),
                    preflight.methods,
                    preflight.allow_headers.unwrap_or("-"),
                    preflight.content_length.to_string(),
                ),
                None => ("-".to_owned(), "-", "-", "-".to_owned()),
            };
        println!(
            "{id}\t{wire_status}\t{}\t{}\t{allow_methods}\t{allow_headers}\t{content_length}\t{}",
            wire.origin.unwrap_or("-"),
            wire.vary.unwrap_or("-"),
            project_origin_outcome(outcome),
        );
    }
}

// distinguish absence from an explicitly present empty header
fn fixture_header(value: &str) -> Option<&str> {
    match value {
        "-" => None,
        "EMPTY" => Some(""),
        _ => Some(value),
    }
}

// serialize the boundary decision and its fixed metadata for comparison
fn project_origin_outcome(outcome: OriginGuardOutcome) -> String {
    let (guard, denial) = match outcome {
        OriginGuardOutcome::CorsPreflightEnded => return "cors-ended".to_owned(),
        OriginGuardOutcome::SensitivePreflightDenied(error) => ("sensitive", error),
        OriginGuardOutcome::PaidOriginDenied(error) => ("paid", error),
        OriginGuardOutcome::Continue => return "continue".to_owned(),
    };
    let [(_, cache), (_, robots), (_, mime)] = ApiError::HEADERS;
    let shape = match denial.envelope {
        ErrorEnvelope::WithWsfStatus => "wrapped",
        ErrorEnvelope::Bare => "bare",
    };
    format!(
        "{guard}:{}:{}:{shape}:{cache}:{robots}:{mime}",
        denial.status,
        denial.code.wire()
    )
}

// exercise the ordinary API terminal boundary independently of socket handling
fn oracle_api_policy() {
    // project each input from the same synthetic matrix as the node closure
    for line in include_str!("api_policy_cases.tsv").lines() {
        let cols: Vec<_> = line.split('\t').collect();
        let [
            id,
            mode,
            method,
            original_url,
            path,
            status,
            status_code,
            upper,
            lower,
        ] = cols.as_slice()
        else {
            panic!("invalid API policy case");
        };
        let route = match *mode {
            "direct" => classify_api_path(method, original_url),
            _ => classify_api_request(
                method,
                if *original_url == "-" {
                    ""
                } else {
                    original_url
                },
                path,
            ),
        };
        // class-only cases do not invoke any response boundary
        if matches!(*mode, "class" | "direct") {
            println!("{id}\t{}", class_name(route));
            continue;
        }
        let stage = match *mode {
            "early-error" | "early-notfound" => ResponseStage::BeforeApiWrapper,
            "late-error" | "late-notfound" => ResponseStage::AfterApiWrapper,
            _ => panic!("invalid API stage"),
        };
        let result = match *mode {
            "early-error" | "late-error" => api_error(
                route,
                stage,
                ErrorHints {
                    status: status.parse().ok(),
                    status_code: status_code.parse().ok(),
                    canonical_challenge: challenge(upper),
                    lowercase_challenge: challenge(lower),
                },
            ),
            _ => api_not_found(route, stage),
        };
        let (shape, status_reads) = match result.envelope {
            ErrorEnvelope::Bare => ("bare", 0),
            ErrorEnvelope::WithWsfStatus => ("wrapped", 1),
        };
        let [(_, cache), (_, robots), (_, mime)] = ApiError::HEADERS;
        println!(
            "{id}\t{}\t{}\t{shape}\t{status_reads}\t{cache}\t{robots}\t{mime}\t{}",
            result.status,
            result.code.wire(),
            result.www_authenticate.unwrap_or("-")
        );
    }
}

// restrict challenge inputs to typed upstream header values
fn challenge(value: &str) -> ChallengeHint<'_> {
    match value {
        "-" | "NULL" => ChallengeHint::Nullish,
        "NONSTRING" => ChallengeHint::NonString,
        "EMPTY" => ChallengeHint::Text(""),
        text => ChallengeHint::Text(text),
    }
}

// project class identifiers without adding a production string lookup
fn class_name(class: ApiClass) -> &'static str {
    match class {
        ApiClass::AdMeasurement => "ad-measurement",
        ApiClass::AnonymousRead => "anonymous-read",
        ApiClass::AutomaticNative => "automatic-native",
        ApiClass::Authenticated => "authenticated",
        ApiClass::Ota => "ota",
        ApiClass::PaidProvider => "paid-provider",
        ApiClass::SensitiveLookup => "sensitive-lookup",
        ApiClass::UpstreamRefresh => "upstream-refresh",
    }
}

// construct only the enumerated valid peer contexts
fn peer_transport<'a>(peer: &str, proto: &'a str) -> PeerTransport<'a> {
    match peer {
        "plain" | "tls" => PeerTransport::Direct { tls: peer == "tls" },
        "proxy" | "proxy_tls" => PeerTransport::TrustedProxy {
            tls: peer == "proxy_tls",
            forwarded_proto: (proto != "-").then_some(proto),
        },
        _ => panic!("invalid peer fixture"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // reject redirect inputs that have not been prepared by the ingress adapter
    #[test]
    fn refuses_invalid_redirect_authority_or_target() {
        let plain = PeerTransport::Direct { tls: false };
        // keep unparsed invalid states out of downstream location rendering
        for (host, target) in [
            (None, "/"),
            (Some("host.test/path"), "/"),
            (Some("[::1]:99999"), "/"),
            (Some("host.test"), "/trailing%"),
            (Some("host.test"), "*"),
            (Some("host.test"), "/fragment#unexpected"),
        ] {
            assert_eq!(
                decide(true, plain, "GET", target, host).next,
                Next::InvalidRedirectInput
            );
        }
    }

    // distinguish direct path normalization and the installed response wrapper
    #[test]
    fn distinguishes_route_classification_from_wrapper_order() {
        use ApiClass::{Authenticated, Ota, SensitiveLookup};
        assert_eq!(classify_api_path("POST", "/api/Api/ota"), Authenticated);
        assert_eq!(
            classify_api_request("POST", "/api/Api/ota?fixture", "/"),
            Ota
        );
        assert_eq!(classify_api_path("GET", "/api/ticKets"), SensitiveLookup);
        assert_eq!(
            api_not_found(Ota, ResponseStage::BeforeApiWrapper).envelope,
            ErrorEnvelope::Bare
        );
        assert_eq!(
            api_not_found(Ota, ResponseStage::AfterApiWrapper).envelope,
            ErrorEnvelope::WithWsfStatus
        );
    }
}
