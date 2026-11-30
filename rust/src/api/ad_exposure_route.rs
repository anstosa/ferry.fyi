//! optional-auth ad exposure controller and trusted-origin boundary

extern crate alloc;

use alloc::{string::String, vec::Vec};
use core::future::Future;
use core::net::{Ipv4Addr, Ipv6Addr};
use core::str::FromStr;

use crate::contract::WsfStatus;
use crate::http::application_auth::AuthDecision;

pub use crate::contract::generated_ads::{
    AD_SCHEMA_SHA256, AD_SOURCE_SHA256, AdCampaignCreative, AdExposure,
};

/// optional-auth result delivered to this controller boundary
pub enum AdExposureAuth<'decision, 'request> {
    Decision(&'decision AuthDecision<'request>),
    ValidationRejected { www_authenticate: Option<String> },
    ValidationFailed,
}

/// exact JSON request projection consumed by the current controller
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdExposureInput<'request> {
    Object {
        placement_key: AdExposurePlacementKey<'request>,
    },
    Other,
}

/// placementKey field after the JSON object guard
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdExposurePlacementKey<'request> {
    String(&'request str),
    MissingOrOther,
}

/// normalized application origin policy inputs
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdExposureOrigin<'request> {
    pub configured_origins: &'request [&'request str],
    pub origin: Option<&'request str>,
    pub production: bool,
    pub request_origin: &'request str,
}

/// supporter projection needed only for one verified subject
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdExposureSupporter {
    pub active: bool,
    pub ads_enabled: bool,
}

/// fixed public route and shared-handler errors
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdExposureErrorBody {
    InternalError,
    InvalidRequest,
    OriginNotAllowed,
    Unauthorized,
}

impl AdExposureErrorBody {
    /// return the exact public error value
    pub const fn value(self) -> &'static str {
        match self {
            Self::InternalError => "internal_error",
            Self::InvalidRequest => "invalid_request",
            Self::OriginNotAllowed => "origin_not_allowed",
            Self::Unauthorized => "unauthorized",
        }
    }
}

/// canonical exposure or one fixed public error
#[derive(Clone, Debug, PartialEq)]
pub enum AdExposureResponseBody {
    Error(AdExposureErrorBody),
    Exposure(AdExposure),
}

/// preserve current controller and shared-error envelope ordering
#[derive(Clone, Debug, PartialEq)]
pub enum AdExposureApiEnvelope {
    Route {
        wsf_status: WsfStatus,
        body: AdExposureResponseBody,
    },
    ErrorHandler {
        body: AdExposureResponseBody,
        wsf_status: WsfStatus,
    },
}

/// private response metadata established by global and ads middleware
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdExposureResponseMetadata {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: &'static str,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub www_authenticate: Option<String>,
    pub x_robots_tag: &'static str,
}

/// one transport-neutral ad exposure response
#[derive(Clone, Debug, PartialEq)]
pub struct AdExposureResponse {
    pub envelope: AdExposureApiEnvelope,
    pub metadata: AdExposureResponseMetadata,
}

/// inert supporter and exposure operations owned by the runtime adapter
pub trait AdExposureEffects {
    /// project only the verified subject's supporter ad preference
    fn supporter<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<AdExposureSupporter, ()>> + Send + 'effect;

    /// issue one exposure for the controller-validated string
    fn issue<'effect>(
        &'effect self,
        placement_key: &'effect str,
    ) -> impl Future<Output = Result<AdExposure, ()>> + Send + 'effect;
}

/// apply optional auth, origin, validation, supporter, and issue ordering
pub async fn handle_post_ad_exposure<E: AdExposureEffects>(
    auth: AdExposureAuth<'_, '_>,
    origin: AdExposureOrigin<'_>,
    input: AdExposureInput<'_>,
    wsf_status: WsfStatus,
    effects: &E,
) -> AdExposureResponse {
    handle_post_ad_exposure_with_status(auth, origin, input, || wsf_status, effects).await
}

/// sample WSF status at the final controller or shared-error send
pub async fn handle_post_ad_exposure_with_status<E: AdExposureEffects>(
    auth: AdExposureAuth<'_, '_>,
    origin: AdExposureOrigin<'_>,
    input: AdExposureInput<'_>,
    mut status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> AdExposureResponse {
    let identity = match auth {
        AdExposureAuth::Decision(AuthDecision::Anonymous) => None,
        AdExposureAuth::Decision(AuthDecision::User(user)) => Some(user),
        AdExposureAuth::Decision(AuthDecision::Unauthorized) => {
            return route_error_response(401, AdExposureErrorBody::Unauthorized, status());
        }
        AdExposureAuth::ValidationRejected { www_authenticate } => {
            return error_response(
                401,
                AdExposureErrorBody::Unauthorized,
                status(),
                www_authenticate,
            );
        }
        AdExposureAuth::ValidationFailed => {
            return error_response(500, AdExposureErrorBody::InternalError, status(), None);
        }
    };
    // reject a supplied origin before request or domain effects
    if !is_trusted_mutation_origin(origin) {
        return route_error_response(403, AdExposureErrorBody::OriginNotAllowed, status());
    }
    let AdExposureInput::Object {
        placement_key: AdExposurePlacementKey::String(placement_key),
    } = input
    else {
        return route_error_response(400, AdExposureErrorBody::InvalidRequest, status());
    };
    // authenticated traffic alone reaches the private supporter projection
    if let Some(user) = identity {
        let supporter = match effects.supporter(user.subject()).await {
            Ok(supporter) => supporter,
            Err(()) => {
                return error_response(500, AdExposureErrorBody::InternalError, status(), None);
            }
        };
        // active supporters suppress ads unless they explicitly enable them
        if supporter.active && !supporter.ads_enabled {
            return exposure_response(empty_exposure(), status());
        }
    }
    match effects.issue(placement_key).await {
        Ok(exposure) => exposure_response(exposure, status()),
        Err(()) => error_response(500, AdExposureErrorBody::InternalError, status(), None),
    }
}

/// mirror the current raw-origin, configured-origin, and local-development gate
pub fn is_trusted_mutation_origin(input: AdExposureOrigin<'_>) -> bool {
    let Some(origin) = input.origin else {
        return true;
    };
    // the opaque browser origin is never trusted
    if origin == "null" {
        return false;
    }
    // accept the request origin or one URL-normalized configured origin
    if origin == input.request_origin || input.configured_origins.contains(&origin) {
        return true;
    }
    !input.production && is_development_loopback_origin(origin)
}

/// recognize the URL hostname set accepted by the development-only source gate
fn is_development_loopback_origin(origin: &str) -> bool {
    let trimmed = origin.trim_matches(['\t', '\n', '\r', ' ']);
    let Some((scheme, remainder)) = trimmed.split_once(':') else {
        return false;
    };
    // only source-supported web schemes can enter the loopback exception
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return false;
    }
    // WHATWG special-scheme URLs treat slash and backslash prefixes alike
    let authority = remainder
        .trim_start_matches(['/', '\\'])
        .split(['/', '\\', '?', '#'])
        .next()
        .unwrap_or_default();
    let host_and_port = authority
        .rsplit_once('@')
        .map_or(authority, |(_, value)| value);
    let Some(hostname) = valid_hostname(host_and_port) else {
        return false;
    };
    is_loopback_hostname(hostname)
}

/// split one authority hostname while rejecting invalid port syntax
fn valid_hostname(host_and_port: &str) -> Option<&str> {
    // preserve brackets because the current URL implementation returns them
    if host_and_port.starts_with('[') {
        let close = host_and_port.find(']')?;
        let hostname = &host_and_port[..=close];
        let suffix = &host_and_port[close + 1..];
        // a bracketed host may have only an optional valid port
        if suffix.is_empty() || valid_port_suffix(suffix) {
            return Some(hostname);
        }
        return None;
    }
    let Some((hostname, port)) = host_and_port.rsplit_once(':') else {
        return (!host_and_port.is_empty()).then_some(host_and_port);
    };
    // unbracketed additional colons are not a valid URL hostname
    if hostname.contains(':') || hostname.is_empty() || !valid_port(port) {
        return None;
    }
    Some(hostname)
}

/// validate an optional colon-prefixed URL port
fn valid_port_suffix(suffix: &str) -> bool {
    suffix.strip_prefix(':').is_some_and(valid_port)
}

/// retain the URL parser's empty or bounded decimal port forms
fn valid_port(port: &str) -> bool {
    port.is_empty()
        || (port.bytes().all(|byte| byte.is_ascii_digit()) && port.parse::<u16>().is_ok())
}

/// compare the URL parser's canonical localhost, IPv4, and IPv6 forms
fn is_loopback_hostname(hostname: &str) -> bool {
    // bracketed URL hosts use IPv6 text before the current source compares them
    if let Some(value) = hostname
        .strip_prefix('[')
        .and_then(|value| value.strip_suffix(']'))
    {
        return Ipv6Addr::from_str(value).is_ok_and(|address| address == Ipv6Addr::LOCALHOST);
    }
    let Some(decoded) = percent_decode_hostname(hostname) else {
        return false;
    };
    // compare the URL-decoded DNS name before numeric host normalization
    if decoded.eq_ignore_ascii_case(b"localhost") {
        return true;
    }
    parse_whatwg_ipv4(&decoded).is_some_and(|address| address == Ipv4Addr::LOCALHOST)
}

/// decode URL host percent escapes without accepting malformed byte sequences
fn percent_decode_hostname(hostname: &str) -> Option<Vec<u8>> {
    let source = hostname.as_bytes();
    let mut decoded = Vec::with_capacity(source.len());
    let mut index = 0;
    // visit each source byte once while consuming complete percent triplets
    while index < source.len() {
        // decode one complete escape or preserve the literal byte
        if source[index] == b'%' {
            let high = *source.get(index + 1)?;
            let low = *source.get(index + 2)?;
            decoded.push(hex_value(high)?.checked_mul(16)? + hex_value(low)?);
            index += 3;
        } else {
            decoded.push(source[index]);
            index += 1;
        }
    }
    Some(decoded)
}

/// parse one ASCII hexadecimal digit
const fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// reproduce WHATWG IPv4 decimal, octal, hexadecimal, and short forms
fn parse_whatwg_ipv4(hostname: &[u8]) -> Option<Ipv4Addr> {
    let mut parts = hostname.split(|byte| *byte == b'.').collect::<Vec<_>>();
    // a single trailing dot is ignored by URL host parsing
    if parts.last().is_some_and(|part| part.is_empty()) {
        parts.pop();
    }
    // reject shapes the URL host parser cannot normalize to IPv4
    if parts.is_empty() || parts.len() > 4 || parts.iter().any(|part| part.is_empty()) {
        return None;
    }
    let mut numbers = Vec::with_capacity(parts.len());
    // preserve each part's JavaScript URL numeric base rules
    for part in parts {
        numbers.push(parse_whatwg_ipv4_number(part)?);
    }
    // every non-final component is one byte
    if numbers[..numbers.len() - 1]
        .iter()
        .any(|number| *number > 255)
    {
        return None;
    }
    let last_limit = 1_u64.checked_shl(8 * (5 - numbers.len()) as u32)?;
    // the final part occupies every byte left after the leading components
    if *numbers.last()? >= last_limit {
        return None;
    }
    let mut value = *numbers.last()?;
    // place every leading byte in network order around the variable-width tail
    for (index, number) in numbers[..numbers.len() - 1].iter().enumerate() {
        value += number << (8 * (3 - index));
    }
    u32::try_from(value).ok().map(Ipv4Addr::from)
}

/// parse one WHATWG IPv4 number part with its legacy radix prefixes
fn parse_whatwg_ipv4_number(part: &[u8]) -> Option<u64> {
    let (radix, digits) = if part.len() >= 2 && part[0] == b'0' {
        // hexadecimal wins before the legacy leading-zero octal form
        if matches!(part[1], b'x' | b'X') {
            (16, &part[2..])
        } else {
            (8, &part[1..])
        }
    } else {
        (10, part)
    };
    // URL parsing treats an exhausted prefix as numeric zero
    if digits.is_empty() {
        return Some(0);
    }
    let digits = core::str::from_utf8(digits).ok()?;
    u64::from_str_radix(digits, radix).ok()
}

/// construct the exact supporter-suppression exposure
fn empty_exposure() -> AdExposure {
    AdExposure {
        creative: None,
        expires_at: None,
        token: None,
    }
}

/// build one successful or suppressed route response
fn exposure_response(exposure: AdExposure, wsf_status: WsfStatus) -> AdExposureResponse {
    AdExposureResponse {
        envelope: AdExposureApiEnvelope::Route {
            wsf_status,
            body: AdExposureResponseBody::Exposure(exposure),
        },
        metadata: metadata(200, "noindex, noarchive, nofollow", None),
    }
}

/// build one controller-owned route error
fn route_error_response(
    status: u16,
    error: AdExposureErrorBody,
    wsf_status: WsfStatus,
) -> AdExposureResponse {
    AdExposureResponse {
        envelope: AdExposureApiEnvelope::Route {
            wsf_status,
            body: AdExposureResponseBody::Error(error),
        },
        metadata: metadata(status, "noindex, noarchive", None),
    }
}

/// hide auth or effect failures behind the shared API error handler
fn error_response(
    status: u16,
    error: AdExposureErrorBody,
    wsf_status: WsfStatus,
    www_authenticate: Option<String>,
) -> AdExposureResponse {
    AdExposureResponse {
        envelope: AdExposureApiEnvelope::ErrorHandler {
            body: AdExposureResponseBody::Error(error),
            wsf_status,
        },
        metadata: metadata(status, "noindex, noarchive", www_authenticate),
    }
}

/// bind exact no-store and indexing headers
fn metadata(
    status: u16,
    x_robots_tag: &'static str,
    www_authenticate: Option<String>,
) -> AdExposureResponseMetadata {
    AdExposureResponseMetadata {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_type: "application/json; charset=utf-8",
        status,
        surrogate_control: "no-store",
        www_authenticate,
        x_robots_tag,
    }
}
