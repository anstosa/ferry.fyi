//! Plan the header effects of the static router's default compression middleware.

extern crate alloc;

use alloc::string::{String, ToString};

#[path = "generated_compressible_mime.rs"]
mod generated_compressible_mime;

const THRESHOLD: f64 = 1_024.0;
const SUPPORTED: [CompressionEncoding; 4] = [
    CompressionEncoding::Brotli,
    CompressionEncoding::Gzip,
    CompressionEncoding::Deflate,
    CompressionEncoding::Identity,
];

/// identify the route position relative to compression
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CompressionRoute {
    IndexRedirect,
    Middleware,
}

/// describe when the body length became available
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CompressionBody {
    Buffered(u64),
    Streaming,
}

/// name an installed response encoding
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CompressionEncoding {
    Brotli,
    Gzip,
    Deflate,
    Identity,
}

impl CompressionEncoding {
    /// return the exact response-header spelling
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Brotli => "br",
            Self::Gzip => "gzip",
            Self::Deflate => "deflate",
            Self::Identity => "identity",
        }
    }

    /// preserve equal-quality middleware preferences
    const fn preferred_index(self) -> Option<u8> {
        match self {
            Self::Brotli => Some(0),
            Self::Gzip => Some(1),
            Self::Deflate | Self::Identity => None,
        }
    }
}

/// capture inputs read before codec construction
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StaticCompressionRequest<'a> {
    pub route: CompressionRoute,
    pub method: &'a str,
    pub content_type: Option<&'a str>,
    pub cache_control: Option<&'a str>,
    pub vary: Option<&'a str>,
    pub content_length: Option<&'a str>,
    pub content_encoding: Option<&'a str>,
    pub accept_encoding: Option<&'a str>,
    pub body: CompressionBody,
}

/// explain the first compression gate reached
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CompressionOutcome {
    Bypassed,
    Incompressible,
    NoTransform,
    BelowThreshold,
    AlreadyEncoded,
    Head,
    NotAcceptable,
    Compressed(CompressionEncoding),
}

/// describe header mutations without constructing a codec
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StaticCompressionPlan {
    pub outcome: CompressionOutcome,
    pub vary: Option<String>,
    pub content_encoding: Option<String>,
    pub content_length: Option<String>,
}

#[derive(Clone, Copy)]
struct AcceptedEncoding<'a> {
    name: &'a str,
    quality: f64,
    order: i32,
}

#[derive(Clone, Copy)]
struct EncodingPriority {
    encoding: CompressionEncoding,
    provided_index: u8,
    order: i32,
    quality: f64,
    specificity: u8,
}

/// produce the installed middleware's header plan
pub fn plan_static_compression(request: StaticCompressionRequest<'_>) -> StaticCompressionPlan {
    plan_static_compression_for(request, &SUPPORTED)
}

/// Keep the original negotiation order while limiting it to physically available codecs.
pub fn plan_static_compression_for(
    request: StaticCompressionRequest<'_>,
    available: &[CompressionEncoding],
) -> StaticCompressionPlan {
    let mut plan = unchanged(request);
    // the exact redirect route is registered before compression
    if request.route == CompressionRoute::IndexRedirect {
        plan.outcome = CompressionOutcome::Bypassed;
        return plan;
    }
    // the default filter runs before vary or any other compression gate
    if !request.content_type.is_some_and(is_compressible) {
        plan.outcome = CompressionOutcome::Incompressible;
        return plan;
    }
    // no-transform prevents even the vary mutation
    if request.cache_control.is_some_and(has_no_transform) {
        plan.outcome = CompressionOutcome::NoTransform;
        return plan;
    }
    plan.vary = Some(append_accept_encoding(request.vary));
    // either the published length or a buffered end chunk can reject the body
    let published_below = request
        .content_length
        .is_some_and(|value| javascript_number(value) < THRESHOLD);
    let inferred_below = request.content_length.is_none_or(str::is_empty)
        && matches!(request.body, CompressionBody::Buffered(length) if length < 1_024);
    if published_below || inferred_below {
        plan.outcome = CompressionOutcome::BelowThreshold;
        return plan;
    }
    let current = request.content_encoding.filter(|value| !value.is_empty());
    // only exact lower-case identity is treated as unencoded
    if current.is_some_and(|value| value != "identity") {
        plan.outcome = CompressionOutcome::AlreadyEncoded;
        return plan;
    }
    // the middleware compares the method with exact upper-case HEAD
    if request.method == "HEAD" {
        plan.outcome = CompressionOutcome::Head;
        return plan;
    }
    let selected = preferred_encoding(request.accept_encoding.unwrap_or_default(), available);
    // identity and a failed negotiation have identical header effects
    let Some(encoding) = selected.filter(|value| *value != CompressionEncoding::Identity) else {
        plan.outcome = CompressionOutcome::NotAcceptable;
        return plan;
    };
    plan.outcome = CompressionOutcome::Compressed(encoding);
    plan.content_encoding = Some(encoding.as_str().to_string());
    plan.content_length = None;
    plan
}

/// copy the original response fields
fn unchanged(request: StaticCompressionRequest<'_>) -> StaticCompressionPlan {
    StaticCompressionPlan {
        outcome: CompressionOutcome::Bypassed,
        vary: request.vary.map(ToString::to_string),
        content_encoding: request.content_encoding.map(ToString::to_string),
        content_length: request.content_length.map(ToString::to_string),
    }
}

/// match database overrides and suffix fallbacks
fn is_compressible(value: &str) -> bool {
    let mime = value
        .trim_start()
        .split(|character: char| character == ';' || character.is_whitespace())
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    // an explicit database result overrides every name-based fallback
    if let Ok(index) = generated_compressible_mime::COMPRESSIBLE_MIME
        .binary_search_by_key(&mime.as_str(), |(name, _)| *name)
    {
        return generated_compressible_mime::COMPRESSIBLE_MIME[index].1;
    }
    mime.starts_with("text/")
        || mime.ends_with("+json")
        || mime.ends_with("+text")
        || mime.ends_with("+xml")
}

/// recognize the installed no-transform expression
fn has_no_transform(value: &str) -> bool {
    value
        .split(',')
        .any(|directive| directive.trim().eq_ignore_ascii_case("no-transform"))
}

/// append Accept-Encoding with installed spelling rules
fn append_accept_encoding(existing: Option<&str>) -> String {
    let value = existing.unwrap_or_default();
    let mut fields = value.split(',').map(|field| field.trim_matches(' '));
    // a wildcard anywhere collapses the installed vary result
    if fields.clone().any(|field| field == "*") {
        return "*".to_string();
    }
    // parse only spaces and commas, as vary 1.1.2 does
    if fields.any(|field| {
        field
            .trim_matches(' ')
            .eq_ignore_ascii_case("accept-encoding")
    }) {
        return value.to_string();
    }
    // an empty prior value receives only the new field
    if value.is_empty() {
        "Accept-Encoding".to_string()
    } else {
        format!("{value}, Accept-Encoding")
    }
}

/// convert valid lengths with JavaScript Number rules
fn javascript_number(value: &str) -> f64 {
    let trimmed = value.trim();
    // number treats an empty string as zero
    if trimmed.is_empty() {
        return 0.0;
    }
    // number recognizes only this infinity spelling
    match trimmed {
        "Infinity" | "+Infinity" => return f64::INFINITY,
        "-Infinity" => return f64::NEG_INFINITY,
        "NaN" => return f64::NAN,
        _ => {}
    }
    // unsigned integer prefixes are accepted by Number but not parseFloat
    if let Some(digits) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        return u64::from_str_radix(digits, 16).map_or(f64::NAN, |number| number as f64);
    }
    // parse a binary integer prefix
    if let Some(digits) = trimmed
        .strip_prefix("0b")
        .or_else(|| trimmed.strip_prefix("0B"))
    {
        return u64::from_str_radix(digits, 2).map_or(f64::NAN, |number| number as f64);
    }
    // parse an octal integer prefix
    if let Some(digits) = trimmed
        .strip_prefix("0o")
        .or_else(|| trimmed.strip_prefix("0O"))
    {
        return u64::from_str_radix(digits, 8).map_or(f64::NAN, |number| number as f64);
    }
    // reject Rust-only aliases before parsing the decimal grammar
    if trimmed.eq_ignore_ascii_case("inf") || trimmed.eq_ignore_ascii_case("infinity") {
        return f64::NAN;
    }
    trimmed.parse().unwrap_or(f64::NAN)
}

/// reproduce negotiator's identity and provider ordering
fn preferred_encoding(
    header: &str,
    available: &[CompressionEncoding],
) -> Option<CompressionEncoding> {
    let mut has_identity = false;
    let mut minimum_quality = 1.0_f64;
    // scan once for the implicit identity rule
    for (order, part) in header.split(',').enumerate() {
        // skip malformed encoding tokens
        let Some(accepted) = parse_encoding(part.trim(), order as i32) else {
            continue;
        };
        has_identity |= specifies(CompressionEncoding::Identity, accepted).is_some();
        // zero and NaN are falsy in the source expression
        let minimum_candidate = if accepted.quality == 0.0 || accepted.quality.is_nan() {
            1.0
        } else {
            accepted.quality
        };
        minimum_quality = minimum_quality.min(minimum_candidate);
    }
    let implicit_identity = (!has_identity).then_some(AcceptedEncoding {
        name: "identity",
        quality: minimum_quality,
        order: header.split(',').count() as i32,
    });
    let mut priorities = SUPPORTED.map(|encoding| priority(encoding, header, implicit_identity));
    let mut quality_count = 0;
    // compact acceptable candidates before sorting
    for index in 0..priorities.len() {
        // retain only positive qualities for codecs present on this transport
        if priorities[index].quality > 0.0 && available.contains(&priorities[index].encoding) {
            priorities.swap(quality_count, index);
            quality_count += 1;
        }
    }
    // four fixed candidates avoid allocation while preserving stable array sort
    for index in 1..quality_count {
        let mut cursor = index;
        // shift one candidate to its stable position
        while cursor > 0 && compare_priority(priorities[cursor], priorities[cursor - 1]) < 0 {
            priorities.swap(cursor, cursor - 1);
            cursor -= 1;
        }
    }
    // return no encoding when every quality was rejected
    if quality_count == 0 {
        None
    } else {
        Some(priorities[0].encoding)
    }
}

/// parse one installed encoding token
fn parse_encoding(value: &str, order: i32) -> Option<AcceptedEncoding<'_>> {
    let (raw_name, parameters) = value
        .split_once(';')
        .map_or((value, None), |(name, tail)| (name.trim_end(), Some(tail)));
    // tokens cannot be empty or contain whitespace
    if raw_name.is_empty() || raw_name.chars().any(char::is_whitespace) {
        return None;
    }
    let mut quality = 1.0;
    // only the first exact lower-case q parameter is used
    if let Some(parameters) = parameters {
        // examine parameters in source order
        for parameter in parameters.split(';') {
            let mut pieces = parameter.trim().split('=');
            let key = pieces.next().unwrap_or_default();
            let value = pieces.next();
            // stop at the first exact quality key
            if key == "q" {
                quality = value.map_or(f64::NAN, parse_float_prefix);
                break;
            }
        }
    }
    Some(AcceptedEncoding {
        name: raw_name,
        quality,
        order,
    })
}

/// parse a JavaScript decimal prefix
fn parse_float_prefix(value: &str) -> f64 {
    let value = value.trim_start();
    let (sign, unsigned) = match value.as_bytes().first() {
        Some(b'+') => (1.0, &value[1..]),
        Some(b'-') => (-1.0, &value[1..]),
        _ => (1.0, value),
    };
    // parseFloat recognizes Infinity with exact case
    if unsigned.starts_with("Infinity") {
        return sign * f64::INFINITY;
    }
    let bytes = unsigned.as_bytes();
    let mut end = 0;
    let mut digits = 0;
    // consume the integer digits
    while end < bytes.len() && bytes[end].is_ascii_digit() {
        end += 1;
        digits += 1;
    }
    // consume an optional decimal portion
    if end < bytes.len() && bytes[end] == b'.' {
        end += 1;
        // count decimal digits
        while end < bytes.len() && bytes[end].is_ascii_digit() {
            end += 1;
            digits += 1;
        }
    }
    // reject a prefix without digits
    if digits == 0 {
        return f64::NAN;
    }
    let exponent_start = end;
    // consume an exponent only when it has at least one digit
    if end < bytes.len() && matches!(bytes[end], b'e' | b'E') {
        let mut cursor = end + 1;
        // consume one exponent sign
        if cursor < bytes.len() && matches!(bytes[cursor], b'+' | b'-') {
            cursor += 1;
        }
        let digit_start = cursor;
        // consume exponent digits
        while cursor < bytes.len() && bytes[cursor].is_ascii_digit() {
            cursor += 1;
        }
        // retain only a complete exponent
        if cursor > digit_start {
            end = cursor;
        } else {
            end = exponent_start;
        }
    }
    let parsed = unsigned[..end].parse::<f64>().unwrap_or(f64::NAN);
    sign * parsed
}

/// resolve one supported encoding's best specification
fn priority(
    encoding: CompressionEncoding,
    header: &str,
    implicit_identity: Option<AcceptedEncoding<'_>>,
) -> EncodingPriority {
    let mut result = EncodingPriority {
        encoding,
        provided_index: SUPPORTED
            .iter()
            .position(|value| *value == encoding)
            .expect("supported encoding") as u8,
        order: -1,
        quality: 0.0,
        specificity: 0,
    };
    // later equivalent declarations replace earlier ones in negotiator
    for (order, part) in header.split(',').enumerate() {
        // replace only with the installed comparison winner
        if let Some(specification) = parse_encoding(part.trim(), order as i32)
            .and_then(|accepted| specifies(encoding, accepted))
            && outranks_specification(specification, result)
        {
            result = specification;
        }
    }
    // append the synthesized identity after explicit tokens
    if let Some(specification) =
        implicit_identity.and_then(|accepted| specifies(encoding, accepted))
        && outranks_specification(specification, result)
    {
        result = specification;
    }
    result
}

/// convert one token to a supported priority
fn specifies(
    encoding: CompressionEncoding,
    accepted: AcceptedEncoding<'_>,
) -> Option<EncodingPriority> {
    // exact names outrank the wildcard
    let specificity = if accepted.name.eq_ignore_ascii_case(encoding.as_str()) {
        1
    } else if accepted.name == "*" {
        0
    } else {
        return None;
    };
    Some(EncodingPriority {
        encoding,
        provided_index: SUPPORTED
            .iter()
            .position(|value| *value == encoding)
            .expect("supported encoding") as u8,
        order: accepted.order,
        quality: accepted.quality,
        specificity,
    })
}

/// reproduce one negotiator token comparison
fn outranks_specification(candidate: EncodingPriority, current: EncodingPriority) -> bool {
    if candidate.specificity != current.specificity {
        return candidate.specificity > current.specificity;
    }
    let difference = current.quality - candidate.quality;
    if difference != 0.0 && !difference.is_nan() {
        return difference < 0.0;
    }
    candidate.order > current.order
}

/// order candidates with installed preferences
fn compare_priority(left: EncodingPriority, right: EncodingPriority) -> i8 {
    // compare unequal quality before preference
    if left.quality != right.quality {
        let difference = right.quality - left.quality;
        // treat a NaN subtraction as equal
        if !difference.is_nan() && difference != 0.0 {
            // order one finite quality difference
            return if difference < 0.0 { -1 } else { 1 };
        }
    }
    match (
        left.encoding.preferred_index(),
        right.encoding.preferred_index(),
    ) {
        (Some(left), Some(right)) => left.cmp(&right) as i8,
        (Some(_), None) => -1,
        (None, Some(_)) => 1,
        (None, None) => right
            .specificity
            .cmp(&left.specificity)
            .then(left.order.cmp(&right.order))
            .then(left.provided_index.cmp(&right.provided_index)) as i8,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// build the ordinary buffered static response
    fn request<'a>(accept_encoding: Option<&'a str>) -> StaticCompressionRequest<'a> {
        StaticCompressionRequest {
            route: CompressionRoute::Middleware,
            method: "GET",
            content_type: Some("text/plain; charset=utf-8"),
            cache_control: None,
            vary: None,
            content_length: Some("1024"),
            content_encoding: None,
            accept_encoding,
            body: CompressionBody::Buffered(1_024),
        }
    }

    /// pin early middleware ordering
    #[test]
    fn early_gates_mutate_only_the_headers_reached() {
        let mut input = request(Some("br"));
        input.content_type = Some("image/jpeg");
        assert_eq!(
            plan_static_compression(input).outcome,
            CompressionOutcome::Incompressible
        );
        input.content_type = Some("text/plain");
        input.cache_control = Some("public, no-transform");
        assert_eq!(plan_static_compression(input).vary, None);
        input.cache_control = None;
        input.content_length = Some("1023");
        let plan = plan_static_compression(input);
        assert_eq!(plan.outcome, CompressionOutcome::BelowThreshold);
        assert_eq!(plan.vary.as_deref(), Some("Accept-Encoding"));
        input.content_length = Some("1024");
        input.body = CompressionBody::Buffered(0);
        assert_eq!(
            plan_static_compression(input).outcome,
            CompressionOutcome::Compressed(CompressionEncoding::Brotli)
        );
    }

    /// pin preferred encoding behavior
    #[test]
    fn negotiation_preserves_installed_precedence() {
        assert_eq!(
            plan_static_compression(request(Some("gzip, br"))).outcome,
            CompressionOutcome::Compressed(CompressionEncoding::Brotli)
        );
        assert_eq!(
            plan_static_compression(request(Some("gzip;q=0, *;q=.5"))).outcome,
            CompressionOutcome::Compressed(CompressionEncoding::Brotli)
        );
        assert_eq!(
            plan_static_compression(request(None)).outcome,
            CompressionOutcome::NotAcceptable
        );
    }

    /// pin exact method and route comparisons
    #[test]
    fn routing_and_method_comparisons_are_exact() {
        let mut input = request(Some("br"));
        input.method = "HEAD";
        assert_eq!(
            plan_static_compression(input).outcome,
            CompressionOutcome::Head
        );
        input.method = "head";
        assert_eq!(
            plan_static_compression(input).outcome,
            CompressionOutcome::Compressed(CompressionEncoding::Brotli)
        );
        input.route = CompressionRoute::IndexRedirect;
        assert_eq!(
            plan_static_compression(input).outcome,
            CompressionOutcome::Bypassed
        );
    }
}
