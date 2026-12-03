//! Verify a bounded ES256 DPoP proof with its protected embedded P-256 JWK.

use std::{env, fmt, io};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use ring::signature::{ECDSA_P256_SHA256_FIXED, UnparsedPublicKey};
use serde::Deserialize;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

const FIXTURE_ENVIRONMENT: &str = "FERRY_LOCAL_DPOP_FIXTURE_JSON";
const MAX_FIXTURE_BYTES: usize = 128 * 1024;
const MAX_COMPACT_BYTES: usize = 16 * 1024;
const MAX_HEADER_BYTES: usize = 4 * 1024;
const MAX_PAYLOAD_BYTES: usize = 12 * 1024;
const MAX_COORDINATE_TEXT_BYTES: usize = 64;
const MAX_METHOD_BYTES: usize = 32;
const MAX_URL_BYTES: usize = 4 * 1024;
const IAT_OFFSET_SECONDS: f64 = 300.0;
const IAT_LEEWAY_SECONDS: f64 = 30.0;

/// Carry the already selected access-token binding into physical proof verification.
pub(super) struct DpopProofInput<'input> {
    pub(super) access_token: &'input str,
    pub(super) proof: &'input str,
    pub(super) confirmation_thumbprint: &'input str,
    pub(super) method: &'input str,
    pub(super) canonical_request_url: &'input str,
    pub(super) now_milliseconds: i64,
}

/// Collapse proof failures into stable categories without reflecting attacker-controlled values.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum DpopProofError {
    CompactMalformed,
    HeaderMalformed,
    UnsupportedAlgorithm,
    UnsupportedCriticalHeader,
    KeyMalformed,
    SignatureMalformed,
    SignatureInvalid,
    ClaimsMalformed,
    TemporalClaim,
    IssuedAt,
    Method,
    Url,
    TokenHash,
    Thumbprint,
}

impl DpopProofError {
    /// Expose only stable fixture labels.
    fn label(self) -> &'static str {
        // keep labels aligned with the synthetic fixture protocol
        match self {
            Self::CompactMalformed => "compact",
            Self::HeaderMalformed => "header",
            Self::UnsupportedAlgorithm => "algorithm",
            Self::UnsupportedCriticalHeader => "critical",
            Self::KeyMalformed => "key",
            Self::SignatureMalformed => "signature_malformed",
            Self::SignatureInvalid => "signature_invalid",
            Self::ClaimsMalformed => "claims",
            Self::TemporalClaim => "temporal",
            Self::IssuedAt => "iat",
            Self::Method => "method",
            Self::Url => "url",
            Self::TokenHash => "ath",
            Self::Thumbprint => "thumbprint",
        }
    }
}

impl fmt::Display for DpopProofError {
    /// Render a non-sensitive failure category.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.label())
    }
}

struct CompactSegments<'compact> {
    header: &'compact str,
    payload: &'compact str,
    signature: &'compact str,
    signing_input: &'compact str,
}

struct EmbeddedP256Key {
    public_key: [u8; 65],
    thumbprint: String,
}

/// Verify signature, request binding, token binding, and source-compatible clock bounds.
pub(super) fn verify_proof(input: DpopProofInput<'_>) -> Result<(), DpopProofError> {
    let segments = compact_segments(input.proof)?;
    let header = decode_json_object(
        segments.header,
        MAX_HEADER_BYTES,
        DpopProofError::HeaderMalformed,
    )?;
    validate_header(&header)?;
    let embedded_key = embedded_key(&header)?;
    let signature = decode_segment(segments.signature, 64, DpopProofError::SignatureMalformed)?;
    // require the raw fixed-width signature used by ES256 compact JWS
    if signature.len() != 64 {
        return Err(DpopProofError::SignatureMalformed);
    }
    UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, embedded_key.public_key)
        .verify(segments.signing_input.as_bytes(), &signature)
        .map_err(|_| DpopProofError::SignatureInvalid)?;

    let claims = decode_json_object(
        segments.payload,
        MAX_PAYLOAD_BYTES,
        DpopProofError::ClaimsMalformed,
    )?;
    let now = input.now_milliseconds.div_euclid(1_000) as f64;
    validate_jose_temporal_claims(&claims, now)?;
    validate_issued_at(&claims, now)?;
    validate_method(&claims, input.method)?;
    validate_url(&claims, input.canonical_request_url)?;
    validate_jti(&claims)?;
    validate_access_token_hash(&claims, input.access_token)?;
    // bind the token confirmation to the same protected public key
    if input.confirmation_thumbprint != embedded_key.thumbprint {
        return Err(DpopProofError::Thumbprint);
    }
    Ok(())
}

/// Parse exactly three nonempty unpadded compact fields.
fn compact_segments(compact: &str) -> Result<CompactSegments<'_>, DpopProofError> {
    // bound the complete attacker-controlled serialization
    if compact.is_empty() || compact.len() > MAX_COMPACT_BYTES || compact.contains('=') {
        return Err(DpopProofError::CompactMalformed);
    }
    let first = compact.find('.').ok_or(DpopProofError::CompactMalformed)?;
    let second = compact[first + 1..]
        .find('.')
        .map(|offset| first + 1 + offset)
        .ok_or(DpopProofError::CompactMalformed)?;
    // refuse ambiguous extra fields
    if compact[second + 1..].contains('.') {
        return Err(DpopProofError::CompactMalformed);
    }
    let fields = CompactSegments {
        header: &compact[..first],
        payload: &compact[first + 1..second],
        signature: &compact[second + 1..],
        signing_input: &compact[..second],
    };
    // require every compact field
    if fields.header.is_empty() || fields.payload.is_empty() || fields.signature.is_empty() {
        return Err(DpopProofError::CompactMalformed);
    }
    Ok(fields)
}

/// Decode canonical base64url without padding under a decoded-size budget.
fn decode_segment(
    segment: &str,
    maximum: usize,
    error: DpopProofError,
) -> Result<Vec<u8>, DpopProofError> {
    let encoded_maximum = maximum.saturating_mul(4).div_ceil(3);
    // bound allocation and require the compact alphabet
    if segment.is_empty()
        || segment.len() > encoded_maximum
        || !segment
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
    {
        return Err(error);
    }
    let decoded = URL_SAFE_NO_PAD.decode(segment).map_err(|_| error)?;
    // require a bounded canonical representation
    if decoded.is_empty() || decoded.len() > maximum || URL_SAFE_NO_PAD.encode(&decoded) != segment
    {
        return Err(error);
    }
    Ok(decoded)
}

/// Decode one compact field as a top-level JSON object.
fn decode_json_object(
    segment: &str,
    maximum: usize,
    error: DpopProofError,
) -> Result<Map<String, Value>, DpopProofError> {
    let decoded = decode_segment(segment, maximum, error)?;
    let value: Value = serde_json::from_slice(&decoded).map_err(|_| error)?;
    value.as_object().cloned().ok_or(error)
}

/// Require the same protected type and ES256 algorithm selected by the fixture lane.
fn validate_header(header: &Map<String, Value>) -> Result<(), DpopProofError> {
    let algorithm = header
        .get("alg")
        .and_then(Value::as_str)
        .ok_or(DpopProofError::HeaderMalformed)?;
    // pin this physical primitive to the ring P-256 verifier
    if algorithm != "ES256" {
        return Err(DpopProofError::UnsupportedAlgorithm);
    }
    let protected_type = header
        .get("typ")
        .and_then(Value::as_str)
        .ok_or(DpopProofError::HeaderMalformed)?;
    let lowercase_type = protected_type.to_ascii_lowercase();
    let normalized_type = lowercase_type
        .strip_prefix("application/")
        .unwrap_or(&lowercase_type);
    // jose normalizes this media type case-insensitively
    if !normalized_type.eq_ignore_ascii_case("dpop+jwt") {
        return Err(DpopProofError::HeaderMalformed);
    }
    // jose recognizes only an explicitly true b64 extension on this compact JWT path
    if let Some(critical) = header.get("crit") {
        let entries = critical
            .as_array()
            .ok_or(DpopProofError::UnsupportedCriticalHeader)?;
        if entries.len() != 1
            || entries.first().and_then(Value::as_str) != Some("b64")
            || header.get("b64") != Some(&Value::Bool(true))
        {
            return Err(DpopProofError::UnsupportedCriticalHeader);
        }
    }
    Ok(())
}

/// Import a public P-256 JWK and calculate its RFC 7638 thumbprint.
fn embedded_key(header: &Map<String, Value>) -> Result<EmbeddedP256Key, DpopProofError> {
    let jwk = header
        .get("jwk")
        .and_then(Value::as_object)
        .ok_or(DpopProofError::KeyMalformed)?;
    let key_type = jwk
        .get("kty")
        .and_then(Value::as_str)
        .ok_or(DpopProofError::KeyMalformed)?;
    let curve = jwk
        .get("crv")
        .and_then(Value::as_str)
        .ok_or(DpopProofError::KeyMalformed)?;
    let x = jwk
        .get("x")
        .and_then(Value::as_str)
        .ok_or(DpopProofError::KeyMalformed)?;
    let y = jwk
        .get("y")
        .and_then(Value::as_str)
        .ok_or(DpopProofError::KeyMalformed)?;
    // select the public key shape accepted by EmbeddedJWK for ES256
    if key_type != "EC"
        || curve != "P-256"
        || jwk.contains_key("d")
        || x.len() > MAX_COORDINATE_TEXT_BYTES
        || y.len() > MAX_COORDINATE_TEXT_BYTES
    {
        return Err(DpopProofError::KeyMalformed);
    }
    let x_bytes = decode_coordinate(x)?;
    let y_bytes = decode_coordinate(y)?;
    let mut public_key = [0_u8; 65];
    public_key[0] = 0x04;
    public_key[1..33].copy_from_slice(&x_bytes);
    public_key[33..65].copy_from_slice(&y_bytes);
    let canonical = format!(r#"{{"crv":"{curve}","kty":"{key_type}","x":"{x}","y":"{y}"}}"#);
    let thumbprint = URL_SAFE_NO_PAD.encode(Sha256::digest(canonical.as_bytes()));
    Ok(EmbeddedP256Key {
        public_key,
        thumbprint,
    })
}

/// Decode one canonical fixed-width P-256 coordinate.
fn decode_coordinate(value: &str) -> Result<[u8; 32], DpopProofError> {
    let decoded = URL_SAFE_NO_PAD
        .decode(value)
        .map_err(|_| DpopProofError::KeyMalformed)?;
    let coordinate: [u8; 32] = decoded
        .try_into()
        .map_err(|_| DpopProofError::KeyMalformed)?;
    // preserve jose thumbprint spelling while requiring canonical JWK coordinates
    if URL_SAFE_NO_PAD.encode(coordinate) != value {
        return Err(DpopProofError::KeyMalformed);
    }
    Ok(coordinate)
}

/// Apply the generic JWT time checks performed by jose before DPoP claim checks.
fn validate_jose_temporal_claims(
    claims: &Map<String, Value>,
    now: f64,
) -> Result<(), DpopProofError> {
    // jose validates iat type whenever it is present
    if let Some(issued_at) = claims.get("iat") {
        number(issued_at).ok_or(DpopProofError::TemporalClaim)?;
    }
    // jose rejects a future not-before value
    if let Some(not_before) = claims.get("nbf")
        && number(not_before).ok_or(DpopProofError::TemporalClaim)? > now
    {
        return Err(DpopProofError::TemporalClaim);
    }
    // jose treats expiration at the current second as expired
    if let Some(expiration) = claims.get("exp")
        && number(expiration).ok_or(DpopProofError::TemporalClaim)? <= now
    {
        return Err(DpopProofError::TemporalClaim);
    }
    Ok(())
}

/// Enforce the package defaults of 300 seconds behind and 30 seconds ahead.
fn validate_issued_at(claims: &Map<String, Value>, now: f64) -> Result<(), DpopProofError> {
    let issued_at = claims
        .get("iat")
        .filter(|value| javascript_truthy(value))
        .and_then(number)
        .ok_or(DpopProofError::IssuedAt)?;
    // keep the source bounds inclusive
    if issued_at < now - IAT_OFFSET_SECONDS || issued_at > now + IAT_LEEWAY_SECONDS {
        return Err(DpopProofError::IssuedAt);
    }
    Ok(())
}

/// Bind the proof method with the package's case-insensitive comparison.
fn validate_method(claims: &Map<String, Value>, method: &str) -> Result<(), DpopProofError> {
    // bound the HTTP token used by the physical verifier
    if method.is_empty()
        || method.len() > MAX_METHOD_BYTES
        || !method
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte))
    {
        return Err(DpopProofError::Method);
    }
    let proof_method = claims
        .get("htm")
        .filter(|value| javascript_truthy(value))
        .and_then(Value::as_str)
        .ok_or(DpopProofError::Method)?;
    // actual HTTP methods are ascii tokens
    if !proof_method.eq_ignore_ascii_case(method) {
        return Err(DpopProofError::Method);
    }
    Ok(())
}

/// Normalize the proof URL before exact comparison with the request owner's canonical URL.
fn validate_url(
    claims: &Map<String, Value>,
    canonical_request_url: &str,
) -> Result<(), DpopProofError> {
    // bound and verify the trusted owner's canonical representation
    if canonical_request_url.is_empty()
        || canonical_request_url.len() > MAX_URL_BYTES
        || normalize_url(canonical_request_url).as_deref() != Some(canonical_request_url)
    {
        return Err(DpopProofError::Url);
    }
    let proof_url = claims
        .get("htu")
        .filter(|value| javascript_truthy(value))
        .and_then(Value::as_str)
        .ok_or(DpopProofError::Url)?;
    // compare after query and fragment removal plus percent normalization
    if normalize_url(proof_url).as_deref() != Some(canonical_request_url) {
        return Err(DpopProofError::Url);
    }
    Ok(())
}

/// Require the package's deliberately truthy-only jti contract.
fn validate_jti(claims: &Map<String, Value>) -> Result<(), DpopProofError> {
    // match the source rather than imposing a string type absent there
    if !claims.get("jti").is_some_and(javascript_truthy) {
        return Err(DpopProofError::ClaimsMalformed);
    }
    Ok(())
}

/// Bind ath to the exact access-token serialization.
fn validate_access_token_hash(
    claims: &Map<String, Value>,
    access_token: &str,
) -> Result<(), DpopProofError> {
    let claimed_hash = claims
        .get("ath")
        .filter(|value| javascript_truthy(value))
        .and_then(Value::as_str)
        .ok_or(DpopProofError::TokenHash)?;
    let expected_hash = URL_SAFE_NO_PAD.encode(Sha256::digest(access_token.as_bytes()));
    // use exact base64url spelling like jose
    if claimed_hash != expected_hash {
        return Err(DpopProofError::TokenHash);
    }
    Ok(())
}

/// Extract a finite JSON number.
fn number(value: &Value) -> Option<f64> {
    let value = value.as_f64()?;
    value.is_finite().then_some(value)
}

/// Mirror JavaScript truthiness for JSON values used by the package checks.
fn javascript_truthy(value: &Value) -> bool {
    // map each JSON kind to its JavaScript boolean coercion
    match value {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::Number(value) => value.as_f64().is_some_and(|value| value != 0.0),
        Value::String(value) => !value.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

/// Reproduce the bounded HTTP(S) subset of WHATWG normalization used by the package.
fn normalize_url(input: &str) -> Option<String> {
    // constrain proof-controlled URL work
    if input.is_empty() || input.len() > MAX_URL_BYTES || !input.is_ascii() {
        return None;
    }
    let without_fragment = input.split_once('#').map_or(input, |(value, _)| value);
    let without_query = without_fragment
        .split_once('?')
        .map_or(without_fragment, |(value, _)| value);
    let (scheme, remainder) = without_query.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    // accept only request schemes reachable by this server
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let authority_end = remainder.find('/').unwrap_or(remainder.len());
    let authority = &remainder[..authority_end];
    let path = &remainder[authority_end..];
    let authority = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    let (host, port) = split_authority(authority)?;
    let host = host.to_ascii_lowercase();
    let port = port
        .filter(|port| !((scheme == "http" && *port == 80) || (scheme == "https" && *port == 443)));
    let path = normalize_path(if path.is_empty() { "/" } else { path })?;
    let mut normalized = format!("{scheme}://{host}");
    // retain only non-default ports
    if let Some(port) = port {
        normalized.push(':');
        normalized.push_str(&port.to_string());
    }
    normalized.push_str(&path);
    Some(normalized)
}

/// Validate the package's post-WHATWG host and port grammar.
fn split_authority(authority: &str) -> Option<(&str, Option<u16>)> {
    // require one nonempty normalized host
    if authority.is_empty() {
        return None;
    }
    // preserve bracketed ipv6 spelling
    if authority.starts_with('[') {
        let end = authority.find(']')?;
        let host = &authority[..=end];
        let address = &authority[1..end];
        if address.is_empty()
            || !address
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() || byte == b':' || byte == b'.')
        {
            return None;
        }
        let suffix = &authority[end + 1..];
        let port = if suffix.is_empty() {
            None
        } else {
            Some(suffix.strip_prefix(':')?.parse::<u16>().ok()?)
        };
        return Some((host, port));
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) => (host, Some(port.parse::<u16>().ok()?)),
        None => (authority, None),
    };
    // match the source host character class after URL parsing
    if host.is_empty()
        || !host
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'~' | b'-'))
    {
        return None;
    }
    Some((host, port))
}

/// Resolve dot segments and normalize percent escapes in an absolute path.
fn normalize_path(path: &str) -> Option<String> {
    // require an absolute HTTP path
    if !path.starts_with('/') {
        return None;
    }
    let raw_segments = path[1..].split('/').collect::<Vec<_>>();
    let mut segments = Vec::new();
    // apply the URL parser's dot-segment removal
    for (index, segment) in raw_segments.iter().enumerate() {
        let segment = normalize_percent_encodings(segment)?;
        let last = index + 1 == raw_segments.len();
        // resolve encoded and literal dot segments after percent normalization
        match segment.as_str() {
            "." => {
                // retain directory shape at the path end
                if last {
                    segments.push(String::new());
                }
            }
            ".." => {
                segments.pop();
                // retain directory shape at the path end
                if last {
                    segments.push(String::new());
                }
            }
            _ => segments.push(segment),
        }
    }
    let mut normalized = String::from("/");
    normalized.push_str(&segments.join("/"));
    Some(normalized)
}

/// Decode unreserved percent escapes and uppercase every other escape.
fn normalize_percent_encodings(segment: &str) -> Option<String> {
    let bytes = segment.as_bytes();
    let mut normalized = String::with_capacity(segment.len());
    let mut index = 0;
    // scan one ascii byte or escape at a time
    while index < bytes.len() {
        if bytes[index] != b'%' {
            normalized.push(char::from(bytes[index]));
            index += 1;
            continue;
        }
        // require a complete URL escape
        if index + 2 >= bytes.len() {
            return None;
        }
        let high = hex_value(bytes[index + 1])?;
        let low = hex_value(bytes[index + 2])?;
        let decoded = high * 16 + low;
        // decode only the RFC unreserved set
        if decoded.is_ascii_alphanumeric() || matches!(decoded, b'-' | b'.' | b'_' | b'~') {
            normalized.push(char::from(decoded));
        } else {
            normalized.push('%');
            normalized.push(char::from(bytes[index + 1].to_ascii_uppercase()));
            normalized.push(char::from(bytes[index + 2].to_ascii_uppercase()));
        }
        index += 3;
    }
    Some(normalized)
}

/// Convert one hexadecimal byte.
fn hex_value(value: u8) -> Option<u8> {
    // recognize the URL escape alphabet
    match value {
        b'0'..=b'9' => Some(value - b'0'),
        b'a'..=b'f' => Some(value - b'a' + 10),
        b'A'..=b'F' => Some(value - b'A' + 10),
        _ => None,
    }
}

#[derive(Deserialize)]
struct FixtureDocument {
    cases: Vec<FixtureCase>,
}

#[derive(Deserialize)]
struct FixtureCase {
    name: String,
    access_token: String,
    proof: String,
    thumbprint: String,
    method: String,
    url: String,
    now_milliseconds: i64,
    expected: String,
}

/// Verify the signed cases emitted by the disposable Node source oracle.
pub(super) fn verify_fixture() -> io::Result<()> {
    let serialized = env::var(FIXTURE_ENVIRONMENT).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("missing {FIXTURE_ENVIRONMENT}"),
        )
    })?;
    // reject an empty or unbounded environment fixture
    if serialized.is_empty() || serialized.len() > MAX_FIXTURE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "DPoP fixture exceeds its input budget",
        ));
    }
    let document: FixtureDocument = serde_json::from_str(&serialized).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("invalid DPoP fixture: {error}"),
        )
    })?;
    // keep the diagnostic bounded and meaningful
    if document.cases.is_empty() || document.cases.len() > 16 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "DPoP fixture requires between one and sixteen cases",
        ));
    }
    // verify every source-oracle case
    for case in document.cases {
        let result = verify_proof(DpopProofInput {
            access_token: &case.access_token,
            proof: &case.proof,
            confirmation_thumbprint: &case.thumbprint,
            method: &case.method,
            canonical_request_url: &case.url,
            now_milliseconds: case.now_milliseconds,
        });
        // preserve the successful category separately from stable failures
        let actual = match result {
            Ok(()) => "ok",
            Err(error) => error.label(),
        };
        // require the intended category rather than any failure
        if actual != case.expected {
            return Err(io::Error::other(format!(
                "DPoP fixture {} expected {}, got {}",
                case.name, case.expected, actual
            )));
        }
    }
    Ok(())
}
