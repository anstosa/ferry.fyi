//! Compares bounded synthetic limiter state and wire metadata with Node.

pub mod api_policy;
mod js_safe_integer;
pub mod rate_limit;

use api_policy::ApiClass;
use rate_limit::{
    IpPartition, LimitPolicy, MemoryLimiter, NativeLimit, draft8_headers, ordinary_limit,
};

// serialize the configured policy and tracked window state without touching a socket
fn main() {
    let policy = ordinary_limit(ApiClass::AnonymousRead).unwrap();
    let mut client_limit = MemoryLimiter::new(policy, Some("2"));
    // the matrix supplies all clocks and maintenance ticks
    for line in include_str!("rate_limit_cases.tsv").lines() {
        let fields: Vec<_> = line.split('\t').collect();
        match fields.as_slice() {
            ["policy", id, class, override_value] => project_policy(id, class, override_value),
            ["ip", id, address] => {
                println!("{id}\t{}", IpPartition::from_trusted_text(address).unwrap());
            }
            ["hit", id, now, address, digest] => {
                let now = now.parse().unwrap();
                let key = IpPartition::from_trusted_text(address).unwrap();
                let digest = match *digest {
                    "IPV4" => [0x2a, 0x1f, 0x28, 0xf2, 0x03, 0xf6],
                    "IPV6" => [0xc9, 0x06, 0x51, 0x79, 0x66, 0xd4],
                    _ => panic!("no fixed fixture digest"),
                };
                let hit = client_limit.hit(key, now);
                let headers = draft8_headers(policy, hit, now, digest);
                println!(
                    "{id}\t{key}\t{}\t{}\t{}\t{}\t{}",
                    hit.used,
                    hit.reset_at_ms,
                    headers.rate_limit,
                    headers.policy,
                    headers
                        .retry_after
                        .map_or_else(|| "-".to_owned(), |n| n.to_string()),
                );
            }
            ["rotate", id, now] => {
                let _: u64 = now.parse().unwrap();
                client_limit.rotate();
                println!("{id}\trotate");
            }
            _ => panic!("invalid rate limit fixture row"),
        }
    }
}

// represent the ordinary and native selectors from the current route policy
fn limit_for(class: &str) -> Option<LimitPolicy> {
    match class {
        "enrollment-burst" => Some(NativeLimit::EnrollmentBurst.policy()),
        "enrollment-daily" => Some(NativeLimit::EnrollmentDaily.policy()),
        "ip-burst" => Some(NativeLimit::IpBurst.policy()),
        "ip-daily" => Some(NativeLimit::IpDaily.policy()),
        "paid-provider" => ordinary_limit(ApiClass::PaidProvider),
        "ad-measurement" => ordinary_limit(ApiClass::AdMeasurement),
        "anonymous-read" => ordinary_limit(ApiClass::AnonymousRead),
        "sensitive-lookup" => ordinary_limit(ApiClass::SensitiveLookup),
        "upstream-refresh" => ordinary_limit(ApiClass::UpstreamRefresh),
        "ota" => ordinary_limit(ApiClass::Ota),
        "authenticated" => ordinary_limit(ApiClass::Authenticated),
        "automatic-native" => ordinary_limit(ApiClass::AutomaticNative),
        _ => panic!("fixture has unknown limiter class"),
    }
}

// use explicit sentinels for whitespace that the tsv must not normalize
fn fixture_value(value: &str) -> Option<&str> {
    match value {
        "-" => None,
        "EMPTY" => Some(""),
        "BOM" => Some("\u{feff}25\u{00a0}"),
        "NEL" => Some("\u{0085}25"),
        text => Some(text),
    }
}

// return the normalized option facts selected before opening a limiter window
fn project_policy(id: &str, class: &str, value: &str) {
    // ota, authenticated and native traffic do not use the ordinary limiter
    if let Some(policy) = limit_for(class) {
        println!(
            "{id}\t{}\t{}\t{}\t{}\tfalse\tdraft-8",
            policy.identifier,
            policy.environment_variable,
            policy.configured_limit(fixture_value(value)),
            policy.window_ms,
        );
    } else {
        println!("{id}\tunlimited");
    }
}
