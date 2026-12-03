//! Cache, probe, and HTTPS decisions before domain dispatch.

use super::{cache, probes};
use std::net::Ipv6Addr;

/// The ingress adapter, not an HTTP request header, classifies the peer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PeerTransport<'a> {
    Direct {
        tls: bool,
    },
    TrustedProxy {
        tls: bool,
        forwarded_proto: Option<&'a str>,
    },
}

impl<'a> PeerTransport<'a> {
    /// Use the transport's projected protocol only for the trusted hop.
    pub fn effective_protocol(self) -> &'a str {
        let default_protocol = |tls| if tls { "https" } else { "http" };
        match self {
            Self::Direct { tls } => default_protocol(tls),
            Self::TrustedProxy {
                tls,
                forwarded_proto,
            } => forwarded_proto
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| default_protocol(tls)),
        }
    }
}

#[derive(Debug, Eq, PartialEq)]
pub enum Next {
    Probe(probes::ProbeRoute),
    NativeTransportPolicy,
    RedirectHttps { status: u16, location: String },
    InvalidRedirectInput,
    Continue,
}

#[derive(Debug, Eq, PartialEq)]
pub struct EarlyPolicy {
    pub cache: cache::CachePolicy,
    pub strict_transport_security: Option<&'static str>,
    pub next: Next,
}

/// Select the original early application order from transport-validated input.
pub fn decide(
    production: bool,
    transport: PeerTransport<'_>,
    method: &str,
    target: &str,
    authority: Option<&str>,
) -> EarlyPolicy {
    const NATIVE: &str = "/api/leaderboards/native";
    let path = target.split_once('?').map_or(target, |(path, _query)| path);
    let secure = transport.effective_protocol() == "https";
    let next = if let Some(probe) = probes::recognize_probe(method, path) {
        Next::Probe(probe)
    } else if production
        && (path == NATIVE
            || path
                .strip_prefix(NATIVE)
                .is_some_and(|suffix| suffix.starts_with('/')))
    {
        // native handlers own their distinct rejection policy, not global redirects
        Next::NativeTransportPolicy
    } else if production && !secure {
        match authority.and_then(|host| https_location(host, target)) {
            Some(location) => Next::RedirectHttps {
                status: 301,
                location,
            },
            None => Next::InvalidRedirectInput,
        }
    } else {
        Next::Continue
    };
    EarlyPolicy {
        cache: cache::classify(path),
        strict_transport_security: (production && secure).then_some("max-age=15552000"),
        next,
    }
}

// build the location only from a validated authority and encoded origin target
fn https_location(authority: &str, target: &str) -> Option<String> {
    // refuse text that could reframe the origin or its response header
    if !valid_authority(authority) || !valid_target(target) {
        return None;
    }
    let mut location = String::with_capacity("https://".len() + authority.len() + target.len());
    location.push_str("https://");
    location.push_str(authority);
    location.push_str(target);
    Some(location)
}

// validate the redirect authority without resolving dns or normalizing spelling
fn valid_authority(authority: &str) -> bool {
    // bracketed ipv6 is the only form that can contain address colons
    if let Some(ipv6) = authority.strip_prefix('[') {
        return ipv6.split_once(']').is_some_and(|(address, suffix)| {
            address.parse::<Ipv6Addr>().is_ok()
                && (suffix.is_empty() || suffix.strip_prefix(':').is_some_and(valid_port))
        });
    }
    let (host, port) = authority
        .split_once(':')
        .map_or((authority, None), |(host, port)| (host, Some(port)));
    !host.is_empty()
        && host.bytes().any(|byte| byte.is_ascii_alphanumeric())
        && host
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_'))
        && port.is_none_or(valid_port)
}

// preserve accepted port spelling while validating the numeric boundary
fn valid_port(port: &str) -> bool {
    !port.is_empty()
        && port.bytes().all(|byte| byte.is_ascii_digit())
        && port.parse::<u16>().is_ok()
}

// require encoded origin-form bytes before interpolation in a response header
fn valid_target(target: &str) -> bool {
    // reject missing path and non-encoded uri characters
    if !target.starts_with('/') {
        return false;
    }
    let mut bytes = target.bytes();
    // validate a percent escape as a unit without decoding the target
    while let Some(byte) = bytes.next() {
        if byte == b'%' {
            if !bytes.next().is_some_and(|digit| digit.is_ascii_hexdigit())
                || !bytes.next().is_some_and(|digit| digit.is_ascii_hexdigit())
            {
                return false;
            }
        } else if !(byte.is_ascii_alphanumeric() || b"-._~:/?[]@!$&'()*+,;=".contains(&byte)) {
            return false;
        }
    }
    true
}
