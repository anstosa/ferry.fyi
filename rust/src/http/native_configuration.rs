//! Strict structural and digest validation for native automatic-check-in configuration.

use std::borrow::Cow;

use super::body_policy::native_checkin_policy::{
    AUTOMATIC_CHECKIN_CANDIDATE_RETENTION_MS, AUTOMATIC_CHECKIN_SCHEMA_VERSION,
};

const JAVASCRIPT_MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;
const MAX_IDENTIFIER_BYTES: usize = 128;
const UINT32_MAX: f64 = 4_294_967_295.0;

const TOP_LEVEL_KEYS: [&str; 10] = [
    "configGeneration",
    "contentHash",
    "detectors",
    "generatedAtMs",
    "parameters",
    "regions",
    "schemaVersion",
    "serverPolicyGeneration",
    "serverTimeMs",
    "urls",
];
const DETECTOR_KEYS: [&str; 2] = ["terminalEnabled", "vesselEnabled"];
const PARAMETER_KEYS: [&str; 5] = [
    "candidateRetentionMs",
    "fleetContextMaxAgeMs",
    "futureToleranceMs",
    "maxLocationAccuracyMillimeters",
    "maxPendingCandidates",
];
const URL_KEYS: [&str; 4] = ["candidates", "config", "enrollment", "status"];
const REGION_KEYS: [&str; 5] = [
    "configGeneration",
    "latitudeE7",
    "longitudeE7",
    "radiusMillimeters",
    "terminalId",
];

/// Preserve ordinary Rust text or raw JavaScript UTF-16 code units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NativeConfigurationString<'a> {
    Utf8(&'a str),
    Utf16(&'a [u16]),
}

impl<'a> NativeConfigurationString<'a> {
    /// Decode only strings composed entirely of Unicode scalar values.
    fn decode(self) -> Option<Cow<'a, str>> {
        match self {
            Self::Utf8(value) => Some(Cow::Borrowed(value)),
            Self::Utf16(value) => String::from_utf16(value).ok().map(Cow::Owned),
        }
    }
}

/// Represent only decoded JavaScript value categories required by this contract.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NativeConfigurationValue<'a> {
    Null,
    Boolean(bool),
    Number(f64),
    String(NativeConfigurationString<'a>),
    Array(&'a [NativeConfigurationValue<'a>]),
    Object(&'a [NativeConfigurationField<'a>]),
    Other,
}

/// Carry one own enumerable field from a decoded object.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NativeConfigurationField<'a> {
    pub key: &'a str,
    pub value: NativeConfigurationValue<'a>,
}

/// Carry the exact normalized WHATWG URL fields used by source validation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ParsedNativeConfigurationUrl {
    pub protocol: String,
    pub origin: String,
    pub pathname: String,
    pub search: String,
    pub hash: String,
    pub username: String,
    pub password: String,
}

/// Require the runtime owner to supply URL parsing and SHA-256, never fallback behavior.
pub trait NativeConfigurationPorts {
    type DigestError;

    /// Parse with the runtime's exact WHATWG URL implementation.
    fn parse_url(&self, input: &str) -> Option<ParsedNativeConfigurationUrl>;

    /// Hash only canonical region bytes with a cryptographic SHA-256 adapter.
    fn sha256(&self, input: &[u8]) -> Result<[u8; 32], Self::DigestError>;
}

/// Preserve the exact detector flags after structural validation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AutomaticNativeDetectors {
    pub terminal_enabled: bool,
    pub vessel_enabled: bool,
}

/// Preserve the exact bounded native configuration parameters.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AutomaticNativeParameters {
    pub candidate_retention_ms: u64,
    pub fleet_context_max_age_ms: u32,
    pub future_tolerance_ms: u32,
    pub max_location_accuracy_millimeters: u32,
    pub max_pending_candidates: u32,
}

/// Preserve one generation-bound terminal region without transport details.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AutomaticTerminalRegion<'a> {
    pub config_generation: u64,
    pub latitude_e7: i32,
    pub longitude_e7: i32,
    pub radius_millimeters: u32,
    pub terminal_id: Cow<'a, str>,
}

/// Preserve the four validated trusted native endpoint strings.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AutomaticNativeEndpointUrls<'a> {
    pub candidates: Cow<'a, str>,
    pub config: Cow<'a, str>,
    pub enrollment: Cow<'a, str>,
    pub status: Cow<'a, str>,
}

/// Activation-ready native configuration after structural and content validation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AutomaticNativeConfiguration<'a> {
    pub config_generation: u64,
    pub content_hash: Cow<'a, str>,
    pub detectors: AutomaticNativeDetectors,
    pub generated_at_ms: u64,
    pub parameters: AutomaticNativeParameters,
    pub regions: Vec<AutomaticTerminalRegion<'a>>,
    pub schema_version: u32,
    pub server_policy_generation: u64,
    pub server_time_ms: u64,
    pub urls: AutomaticNativeEndpointUrls<'a>,
}

/// Require an exact own-key set and return its values in canonical key order.
fn exact_object<'a, const N: usize>(
    value: &'a NativeConfigurationValue<'a>,
    keys: [&str; N],
) -> Option<[Option<&'a NativeConfigurationValue<'a>>; N]> {
    let NativeConfigurationValue::Object(fields) = value else {
        return None;
    };
    // an exact object cannot omit, duplicate or add an own enumerable key
    if fields.len() != N {
        return None;
    }
    let mut collected = [None; N];
    // bind each own field to its canonical slot exactly once
    for field in *fields {
        let index = keys.iter().position(|key| *key == field.key)?;
        // a typed decoded view must not manufacture duplicate own keys
        if collected[index].replace(&field.value).is_some() {
            return None;
        }
    }
    // the fixed field count plus unique known keys proves every slot is present
    if collected.iter().any(Option::is_none) {
        return None;
    }
    Some(collected)
}

/// Read one uncoerced binary64 value.
fn number(value: &NativeConfigurationValue<'_>) -> Option<f64> {
    match value {
        NativeConfigurationValue::Number(value) => Some(*value),
        _ => None,
    }
}

/// Read one uncoerced boolean value.
fn boolean(value: &NativeConfigurationValue<'_>) -> Option<bool> {
    match value {
        NativeConfigurationValue::Boolean(value) => Some(*value),
        _ => None,
    }
}

/// Decode one string without accepting unpaired UTF-16 surrogates.
fn string<'a>(value: &'a NativeConfigurationValue<'a>) -> Option<Cow<'a, str>> {
    match value {
        NativeConfigurationValue::String(value) => value.decode(),
        _ => None,
    }
}

/// Match `Number.isSafeInteger(value) && value >= 0` exactly.
fn safe_unsigned(value: f64) -> Option<u64> {
    // JavaScript admits negative zero as an unsigned integer
    if !value.is_finite()
        || value.fract() != 0.0
        || !(0.0..=JAVASCRIPT_MAX_SAFE_INTEGER).contains(&value)
    {
        return None;
    }
    Some(value as u64)
}

/// Match the source's uint32 predicate.
fn uint32(value: f64) -> Option<u32> {
    let safe = safe_unsigned(value)?;
    (value <= UINT32_MAX).then_some(safe as u32)
}

/// Match the source's positive uint32 predicate.
fn positive_uint32(value: f64) -> Option<u32> {
    let parsed = uint32(value)?;
    (parsed > 0).then_some(parsed)
}

/// Match an integer inside one inclusive signed range.
fn ranged_integer(value: f64, minimum: f64, maximum: f64) -> Option<i32> {
    // all reviewed coordinate limits fit exactly in signed 32 bits
    if !value.is_finite() || value.fract() != 0.0 || !(minimum..=maximum).contains(&value) {
        return None;
    }
    Some(value as i32)
}

/// Decode a nonempty control-free terminal ID within its UTF-8 byte limit.
fn identifier<'a>(value: &'a NativeConfigurationValue<'a>) -> Option<Cow<'a, str>> {
    let decoded = string(value)?;
    // Rust strings already exclude unpaired surrogates after UTF-16 decoding
    if decoded.is_empty()
        || decoded
            .chars()
            .any(|character| character <= '\u{1f}' || character == '\u{7f}')
        || decoded.len() > MAX_IDENTIFIER_BYTES
    {
        return None;
    }
    Some(decoded)
}

/// Decode one exact lowercase SHA-256 hexadecimal string.
fn content_hash<'a>(value: &'a NativeConfigurationValue<'a>) -> Option<(Cow<'a, str>, [u8; 32])> {
    let text = string(value)?;
    let bytes = text.as_bytes();
    // the source regular expression permits exactly 64 lowercase hex bytes
    if bytes.len() != 64
        || !bytes
            .iter()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
    {
        return None;
    }
    let mut decoded = [0_u8; 32];
    // combine each exact hexadecimal pair into the compared digest byte
    for (index, pair) in bytes.chunks_exact(2).enumerate() {
        decoded[index] = (hex_nibble(pair[0])? << 4) | hex_nibble(pair[1])?;
    }
    Some((text, decoded))
}

/// Decode one already-validated ASCII hexadecimal nibble.
const fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

/// Parse and validate one exact endpoint through the explicit WHATWG URL port.
fn endpoint<'a, P: NativeConfigurationPorts>(
    value: &'a NativeConfigurationValue<'a>,
    path: &str,
    ports: &P,
) -> Option<(Cow<'a, str>, ParsedNativeConfigurationUrl)> {
    let text = string(value)?;
    let parsed = checked_https_endpoint(&text, path, ports)?;
    Some((text, parsed))
}

/// Validate the same exact URL components for raw and loaded configuration.
fn checked_https_endpoint<P: NativeConfigurationPorts>(
    text: &str,
    path: &str,
    ports: &P,
) -> Option<ParsedNativeConfigurationUrl> {
    let parsed = ports.parse_url(text)?;
    // preserve the source's exact URL component checks after parsing
    if parsed.protocol != "https:"
        || parsed.pathname != path
        || !parsed.search.is_empty()
        || !parsed.hash.is_empty()
        || !parsed.username.is_empty()
        || !parsed.password.is_empty()
    {
        return None;
    }
    Some(parsed)
}

/// Parse the explicit trusted HTTPS origin through the same URL port.
fn trusted_origin<P: NativeConfigurationPorts>(expected_origin: &str, ports: &P) -> Option<String> {
    let parsed = ports.parse_url(expected_origin)?;
    // expected origins must have only the URL parser's canonical root path
    if parsed.protocol != "https:"
        || parsed.pathname != "/"
        || !parsed.search.is_empty()
        || !parsed.hash.is_empty()
        || !parsed.username.is_empty()
        || !parsed.password.is_empty()
    {
        return None;
    }
    Some(parsed.origin)
}

/// Validate every immutable publication URL against the same trusted root origin.
pub fn validate_native_publication_urls<P: NativeConfigurationPorts>(
    urls: &AutomaticNativeEndpointUrls<'_>,
    expected_origin: &str,
    ports: &P,
) -> Option<()> {
    let expected = trusted_origin(expected_origin, ports)?;
    // each path and origin must match without credentials, fragment, or query
    for (url, path) in [
        (&urls.candidates, "/api/leaderboards/native/candidates"),
        (&urls.config, "/api/leaderboards/native/config"),
        (&urls.enrollment, "/api/leaderboards/native/enrollment"),
        (&urls.status, "/api/leaderboards/native/status"),
    ] {
        // reject the entire publication if any destination belongs to another origin
        if checked_https_endpoint(url, path, ports)?.origin != expected {
            return None;
        }
    }
    Some(())
}

/// Parse exact detector fields without defaulting missing flags.
fn detectors(value: &NativeConfigurationValue<'_>) -> Option<AutomaticNativeDetectors> {
    let [Some(terminal), Some(vessel)] = exact_object(value, DETECTOR_KEYS)? else {
        return None;
    };
    Some(AutomaticNativeDetectors {
        terminal_enabled: boolean(terminal)?,
        vessel_enabled: boolean(vessel)?,
    })
}

/// Parse exact native parameter limits and bind the generated retention constant.
fn parameters(value: &NativeConfigurationValue<'_>) -> Option<AutomaticNativeParameters> {
    let [
        Some(candidate_retention),
        Some(fleet_context),
        Some(future_tolerance),
        Some(maximum_accuracy),
        Some(maximum_pending),
    ] = exact_object(value, PARAMETER_KEYS)?
    else {
        return None;
    };
    let candidate_retention_ms = safe_unsigned(number(candidate_retention)?)?;
    // configuration must use the generated immutable retention policy
    if candidate_retention_ms != AUTOMATIC_CHECKIN_CANDIDATE_RETENTION_MS {
        return None;
    }
    Some(AutomaticNativeParameters {
        candidate_retention_ms,
        fleet_context_max_age_ms: positive_uint32(number(fleet_context)?)?,
        future_tolerance_ms: uint32(number(future_tolerance)?)?,
        max_location_accuracy_millimeters: positive_uint32(number(maximum_accuracy)?)?,
        max_pending_candidates: positive_uint32(number(maximum_pending)?)?,
    })
}

/// Parse one exact generation-bound terminal region.
fn region<'a>(
    value: &'a NativeConfigurationValue<'a>,
    config_generation: u64,
) -> Option<AutomaticTerminalRegion<'a>> {
    let [
        Some(generation),
        Some(latitude),
        Some(longitude),
        Some(radius),
        Some(terminal_id),
    ] = exact_object(value, REGION_KEYS)?
    else {
        return None;
    };
    let region_generation = safe_unsigned(number(generation)?)?;
    // every region is immutable within exactly one positive configuration generation
    if region_generation == 0 || region_generation != config_generation {
        return None;
    }
    Some(AutomaticTerminalRegion {
        config_generation: region_generation,
        latitude_e7: ranged_integer(number(latitude)?, -900_000_000.0, 900_000_000.0)?,
        longitude_e7: ranged_integer(number(longitude)?, -1_800_000_000.0, 1_800_000_000.0)?,
        radius_millimeters: positive_uint32(number(radius)?)?,
        terminal_id: identifier(terminal_id)?,
    })
}

/// Append one JSON string with JSON.stringify-compatible scalar escaping.
fn push_json_string(output: &mut Vec<u8>, value: &str) {
    output.push(b'"');
    let mut start = 0;
    // identifiers exclude controls, so only quote and reverse-solidus require escaping
    for (index, byte) in value.bytes().enumerate() {
        // copy and escape each JSON-significant byte at its exact UTF-8 offset
        if matches!(byte, b'"' | b'\\') {
            output.extend_from_slice(&value.as_bytes()[start..index]);
            output.push(b'\\');
            output.push(byte);
            start = index + 1;
        }
    }
    output.extend_from_slice(&value.as_bytes()[start..]);
    output.push(b'"');
}

/// Serialize validated generation-independent region content in canonical order.
pub(crate) fn canonical_automatic_terminal_region_bytes_v1(
    regions: &[AutomaticTerminalRegion<'_>],
) -> Vec<u8> {
    let mut output = Vec::with_capacity(regions.len() * 112 + 2);
    output.push(b'[');
    // validated configuration regions are already in strict UTF-8 order
    for (index, region) in regions.iter().enumerate() {
        // delimit every canonical object after the first region
        if index > 0 {
            output.push(b',');
        }
        output.extend_from_slice(br#"{"latitudeE7":"#);
        output.extend_from_slice(region.latitude_e7.to_string().as_bytes());
        output.extend_from_slice(b",\"longitudeE7\":");
        output.extend_from_slice(region.longitude_e7.to_string().as_bytes());
        output.extend_from_slice(b",\"radiusMillimeters\":");
        output.extend_from_slice(region.radius_millimeters.to_string().as_bytes());
        output.extend_from_slice(b",\"terminalId\":");
        push_json_string(&mut output, &region.terminal_id);
        output.push(b'}');
    }
    output.push(b']');
    output
}

/// Parse activation-ready native configuration with explicit URL and digest custody.
pub fn parse_automatic_native_config_v1<'a, P: NativeConfigurationPorts>(
    value: &'a NativeConfigurationValue<'a>,
    expected_origin: &str,
    ports: &P,
) -> Option<AutomaticNativeConfiguration<'a>> {
    let [
        Some(config_generation),
        Some(content_hash_value),
        Some(detector_value),
        Some(generated_at),
        Some(parameter_value),
        Some(region_value),
        Some(schema_version),
        Some(server_policy_generation),
        Some(server_time),
        Some(url_value),
    ] = exact_object(value, TOP_LEVEL_KEYS)?
    else {
        return None;
    };
    let schema = number(schema_version)?;
    let generation = safe_unsigned(number(config_generation)?)?;
    // schema and configuration generation are bound before nested source reads
    if schema != f64::from(AUTOMATIC_CHECKIN_SCHEMA_VERSION) || generation == 0 {
        return None;
    }
    let (content_hash, expected_digest) = content_hash(content_hash_value)?;
    let generated_at_ms = safe_unsigned(number(generated_at)?)?;
    let server_time_ms = safe_unsigned(number(server_time)?)?;
    let server_policy_generation = safe_unsigned(number(server_policy_generation)?)?;
    let detectors = detectors(detector_value)?;
    let parameters = parameters(parameter_value)?;

    let [
        Some(candidates),
        Some(config),
        Some(enrollment),
        Some(status),
    ] = exact_object(url_value, URL_KEYS)?
    else {
        return None;
    };
    let (candidate_text, candidate_url) =
        endpoint(candidates, "/api/leaderboards/native/candidates", ports)?;
    let (config_text, config_url) = endpoint(config, "/api/leaderboards/native/config", ports)?;
    let (enrollment_text, enrollment_url) =
        endpoint(enrollment, "/api/leaderboards/native/enrollment", ports)?;
    let (status_text, status_url) = endpoint(status, "/api/leaderboards/native/status", ports)?;

    let NativeConfigurationValue::Array(region_values) = region_value else {
        return None;
    };
    // native activation requires at least one complete terminal region
    if region_values.is_empty() {
        return None;
    }
    let trusted_origin = trusted_origin(expected_origin, ports)?;
    // every endpoint must share the one explicitly trusted canonical origin
    if [
        &candidate_url.origin,
        &config_url.origin,
        &enrollment_url.origin,
        &status_url.origin,
    ]
    .iter()
    .any(|origin| origin.as_str() != trusted_origin)
    {
        return None;
    }

    let mut regions = Vec::with_capacity(region_values.len());
    // preserve source array order while enforcing strict canonical UTF-8 ordering
    for region_value in *region_values {
        let parsed = region(region_value, generation)?;
        // strict byte ordering also rejects every duplicate terminal identifier
        if regions
            .last()
            .is_some_and(|previous: &AutomaticTerminalRegion<'_>| {
                previous.terminal_id.as_bytes() >= parsed.terminal_id.as_bytes()
            })
        {
            return None;
        }
        regions.push(parsed);
    }

    let canonical = canonical_automatic_terminal_region_bytes_v1(&regions);
    // digest failures and substitutions both fail closed without retaining configuration
    if ports.sha256(&canonical).ok()? != expected_digest {
        return None;
    }
    Some(AutomaticNativeConfiguration {
        config_generation: generation,
        content_hash,
        detectors,
        generated_at_ms,
        parameters,
        regions,
        schema_version: AUTOMATIC_CHECKIN_SCHEMA_VERSION,
        server_policy_generation,
        server_time_ms,
        urls: AutomaticNativeEndpointUrls {
            candidates: candidate_text,
            config: config_text,
            enrollment: enrollment_text,
            status: status_text,
        },
    })
}

#[cfg(test)]
#[path = "native_configuration_tests.rs"]
mod tests;
