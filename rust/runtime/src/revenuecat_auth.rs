//! Match the exact-byte RevenueCat webhook verifier without opening the HTTP route.

use ferry_application::http::{
    js_safe_integer::{js_safe_integer, trim_js},
    revenue_cat_webhook::WebhookHeaders,
};
use ring::hmac;
use std::io;

const MAX_BODY: usize = 256 * 1024;
const MAX_HEADER: usize = 32 * 1024;
const REPLAY_SECONDS: u64 = 300;

pub(super) struct Verifier {
    signature_key: hmac::Key,
    authorization_key: hmac::Key,
    authorization: hmac::Tag,
    authorization_len: usize,
}

impl Verifier {
    /// Bind the caller's configured credentials without retaining raw authorization bytes.
    pub(super) fn new(authorization: &str, secret: &[u8]) -> Option<Self> {
        // the route cannot verify without both credentials for its own environment
        if authorization.is_empty() || secret.is_empty() || authorization.len() > MAX_HEADER {
            return None;
        }
        let signature_key = hmac::Key::new(hmac::HMAC_SHA256, secret);
        let domain = hmac::sign(&signature_key, b"ferry webhook authorization comparison");
        let authorization_key = hmac::Key::new(hmac::HMAC_SHA256, domain.as_ref());
        let authorization_len = authorization.len();
        let authorization = hmac::sign(&authorization_key, authorization.as_bytes());
        Some(Self {
            signature_key,
            authorization_key,
            authorization,
            authorization_len,
        })
    }

    /// Verify fixed authorization, replay time and raw-body signature before parsing.
    pub(super) fn verify(&self, headers: &WebhookHeaders<'_>, body: &[u8], now_ms: i64) -> bool {
        let Some(authorization) = headers.authorization else {
            return false;
        };
        // inherit the raw parser bound and the source's authorization length guard
        if body.len() > MAX_BODY || authorization.len() != self.authorization_len {
            return false;
        }
        // delegate secret equality to ring's constant-time HMAC verification
        if hmac::verify(
            &self.authorization_key,
            authorization.as_bytes(),
            self.authorization.as_ref(),
        )
        .is_err()
        {
            return false;
        }
        let Some((timestamp, signature)) = headers.signature.and_then(signature_fields) else {
            return false;
        };
        // accept exactly the source's inclusive replay window in both directions
        if now_ms.div_euclid(1_000).abs_diff(timestamp) > REPLAY_SECONDS {
            return false;
        }
        let prefix = format!("{timestamp}.");
        let mut input = Vec::with_capacity(prefix.len() + body.len());
        input.extend_from_slice(prefix.as_bytes());
        input.extend_from_slice(body);
        hmac::verify(&self.signature_key, &input, &signature).is_ok()
    }
}

/// Apply the installed split/trim/last-key-wins behavior to only the required fields.
fn signature_fields(header: &str) -> Option<(i64, [u8; 32])> {
    // the physical listener never accepts a larger individual header
    if header.len() > MAX_HEADER {
        return None;
    }
    let mut timestamp = None;
    let mut signature = None;
    // preserve exact part order and ignore split fields after the second equals sign
    for part in header.split(',') {
        let mut fields = trim_js(part).split('=');
        match (fields.next(), fields.next()) {
            (Some("t"), Some(value)) => timestamp = Some(value),
            (Some("v1"), Some(value)) => signature = Some(value),
            _ => {}
        }
    }
    Some((js_safe_integer(timestamp?)?, hex_tag(signature?)?))
}

/// Decode a case-insensitive SHA-256 tag without exposing it in diagnostics.
fn hex_tag(value: &str) -> Option<[u8; 32]> {
    // reject alternate lengths before entering the constant-time signature check
    if value.len() != 64 {
        return None;
    }
    let mut tag = [0; 32];
    // accept ASCII upper and lower hex exactly as the source accepts either case
    for (pair, byte) in value.as_bytes().chunks_exact(2).zip(tag.iter_mut()) {
        *byte = digit(pair[0])? << 4 | digit(pair[1])?;
    }
    Some(tag)
}

/// Parse one bounded hexadecimal digit from the untrusted header.
fn digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Compare fixed Node-oracle signatures without invoking HTTP auth or storing an event.
pub(super) fn verify_fixture() -> io::Result<()> {
    const BODY: &[u8] = b"{\"event\":{\"id\":\"fixture\"}}\r\n";
    const AUTH: &str = "Bearer disposable-revenuecat-fixture";
    const HEX: &str = "f7d81bf254e81403b8832d16026c2bd9f35cd06be9afeb773402b34a3457eea6";
    let verifier = Verifier::new(AUTH, b"local-revenuecat-hmac-fixture-only")
        .expect("fixed synthetic configuration");
    let signature = format!("v1=ignored,t=1.8e9,v1={}=ignored", HEX.to_ascii_uppercase());
    let valid = WebhookHeaders {
        authorization: Some(AUTH),
        signature: Some(&signature),
    };
    let now = 1_800_000_000_999;
    let unauthorized = WebhookHeaders {
        authorization: Some("bearer disposable-revenuecat-fixture"),
        signature: Some(&signature),
    };
    // seal exact raw bytes and both inclusive boundaries with independent signed vectors
    if !verifier.verify(&valid, BODY, now)
        || !verifier.verify(&valid, BODY, now - 300_000)
        || !verifier.verify(&valid, BODY, now + 300_000)
        || verifier.verify(&valid, BODY, now - 301_000)
        || verifier.verify(&valid, BODY, now + 301_000)
        || verifier.verify(&valid, &BODY[..BODY.len() - 2], now)
        || verifier.verify(&unauthorized, BODY, now)
    {
        return Err(io::Error::other(
            "disposable RevenueCat signature parity failed",
        ));
    }
    Ok(())
}
