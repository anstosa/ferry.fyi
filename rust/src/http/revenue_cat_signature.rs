//! RevenueCat verifier policy; cryptography remains in the admitted adapter.

use super::js_safe_integer::{js_safe_integer, trim_js};
use super::revenue_cat_webhook::WebhookHeaders;

const MAX_AGE_SECONDS: u64 = 300;

pub struct WebhookCredentials<'a> {
    pub authorization: &'a str,
    pub hmac_key: &'a str,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VerificationError {
    MissingAuthorization,
    MissingHmacKey,
}

pub trait WebhookMac {
    /// Compare equal-length authorization bytes using a cryptographic primitive.
    fn authorization_matches(&self, provided: &[u8], configured: &[u8]) -> bool;

    /// Verify HMAC-SHA256 in constant time against an exact decoded tag.
    fn hmac_matches(&self, key: &[u8], prefix: &[u8], body: &[u8], tag: &[u8; 32]) -> bool;
}

/// Verify one message using the credentials for the already selected route.
pub fn verify_webhook(
    credentials: WebhookCredentials<'_>,
    headers: WebhookHeaders<'_>,
    body: &[u8],
    now_ms: i64,
    mac: &impl WebhookMac,
) -> Result<bool, VerificationError> {
    let configured = trim_js(credentials.authorization).as_bytes();
    let key = trim_js(credentials.hmac_key).as_bytes();
    // configuration errors precede inspection of the caller's credentials
    if configured.is_empty() {
        return Err(VerificationError::MissingAuthorization);
    }
    if key.is_empty() {
        return Err(VerificationError::MissingHmacKey);
    }
    let provided = headers.authorization.unwrap_or_default().as_bytes();
    // match the node equal-length guard and leave comparison to the adapter
    if provided.len() != configured.len() || !mac.authorization_matches(provided, configured) {
        return Ok(false);
    }
    let Some((timestamp, tag)) = headers.signature.and_then(parse_signature) else {
        return Ok(false);
    };
    // floor milliseconds even before the epoch and allow both cutoff endpoints
    if now_ms.div_euclid(1000).abs_diff(timestamp) > MAX_AGE_SECONDS {
        return Ok(false);
    }
    let mut prefix = [0; 18];
    Ok(mac.hmac_matches(key, signature_prefix(timestamp, &mut prefix), body, &tag))
}

// recognize the last t/v1 entry, ignoring text after a second equals
fn parse_signature(header: &str) -> Option<(i64, [u8; 32])> {
    let mut timestamp = None;
    let mut tag = None;
    // retain exact field names and JS split-with-limit semantics
    for part in header.split(',') {
        let mut fields = trim_js(part).splitn(3, '=');
        let (Some(name), Some(value)) = (fields.next(), fields.next()) else {
            continue;
        };
        match name {
            "t" => timestamp = Some(value),
            "v1" => tag = Some(value),
            _ => {}
        }
    }
    let timestamp = js_safe_integer(timestamp?)?;
    let bytes = tag?.as_bytes();
    // only a complete native SHA-256 tag can match the provider digest
    if bytes.len() != 64 {
        return None;
    }
    let mut tag = [0; 32];
    // decode both hex casings without allocating a normalized string
    for (output, pair) in tag.iter_mut().zip(bytes.chunks_exact(2)) {
        *output = (hex(pair[0])? << 4) | hex(pair[1])?;
    }
    Some((timestamp, tag))
}

// reject non-hex tag bytes without doing any secret comparison
fn hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

// write the canonical safe-integer decimal prefix without a raw-body copy
fn signature_prefix(timestamp: i64, output: &mut [u8; 18]) -> &[u8] {
    let mut cursor = output.len() - 1;
    output[cursor] = b'.';
    let mut digits = timestamp.unsigned_abs();
    // emit zero once and other magnitudes from least to most significant
    loop {
        cursor -= 1;
        output[cursor] = b'0' + (digits % 10) as u8;
        digits /= 10;
        // stop at the most significant digit
        if digits == 0 {
            break;
        }
    }
    // preserve a negative timestamp; JS Number prints negative zero as zero
    if timestamp < 0 {
        cursor -= 1;
        output[cursor] = b'-';
    }
    &output[cursor..]
}
