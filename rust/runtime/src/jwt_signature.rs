//! Verify one compact RS256 JWS against an already trusted RSA public key.

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
#[cfg(test)]
use ring::signature::UnparsedPublicKey;
use ring::signature::{RSA_PKCS1_2048_8192_SHA256, RsaPublicKeyComponents};
use serde::Deserialize;

const MAX_COMPACT_BYTES: usize = 16 * 1024;
const MAX_HEADER_BYTES: usize = 1024;
const MAX_PAYLOAD_BYTES: usize = 12 * 1024;
const MAX_SIGNATURE_BYTES: usize = 1024;
const MAX_KEY_ID_BYTES: usize = 128;
#[cfg(test)]
const MAX_RSA_PUBLIC_KEY_BYTES: usize = 2048;
const MAX_RSA_MODULUS_BYTES: usize = 1024;
const MAX_RSA_EXPONENT_BYTES: usize = 8;

/// Bind verification to one key whose issuer/JWKS owner has already established trust.
pub(super) struct TrustedRs256Key<'key> {
    key_id: &'key str,
    material: TrustedRsaMaterial<'key>,
}

enum TrustedRsaMaterial<'key> {
    #[cfg(test)]
    Der(&'key [u8]),
    Components {
        modulus: &'key [u8],
        exponent: &'key [u8],
    },
}

impl<'key> TrustedRs256Key<'key> {
    /// Refuse empty and unbounded key identities before parsing an attacker-controlled header.
    #[cfg(test)]
    pub(super) fn new(key_id: &'key str, rsa_public_key_der: &'key [u8]) -> Option<Self> {
        // key bytes are parsed by ring only after the protected header selects this exact key
        (!key_id.is_empty()
            && key_id.len() <= MAX_KEY_ID_BYTES
            && !rsa_public_key_der.is_empty()
            && rsa_public_key_der.len() <= MAX_RSA_PUBLIC_KEY_BYTES)
            .then_some(Self {
                key_id,
                material: TrustedRsaMaterial::Der(rsa_public_key_der),
            })
    }

    /// Bind a selected JWK's bounded unsigned RSA components to its exact key identity.
    pub(super) fn from_components(
        key_id: &'key str,
        modulus: &'key [u8],
        exponent: &'key [u8],
    ) -> Option<Self> {
        // require minimally encoded, bounded components before ring validates RSA semantics
        (!key_id.is_empty()
            && key_id.len() <= MAX_KEY_ID_BYTES
            && !modulus.is_empty()
            && modulus.len() <= MAX_RSA_MODULUS_BYTES
            && modulus.first() != Some(&0)
            && !exponent.is_empty()
            && exponent.len() <= MAX_RSA_EXPONENT_BYTES
            && exponent.first() != Some(&0))
        .then_some(Self {
            key_id,
            material: TrustedRsaMaterial::Components { modulus, exponent },
        })
    }
}

/// Release payload bytes only after exact signing-input verification succeeds.
pub(super) struct VerifiedPayload(Vec<u8>);

impl VerifiedPayload {
    /// Lend the undecoded claim document to the separately owned claim validator.
    pub(super) fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

/// Collapse attacker-controlled parse and cryptographic failures to stable categories.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum JwsVerificationError {
    CompactMalformed,
    HeaderMalformed,
    UnsupportedAlgorithm,
    UnsupportedCriticalHeader,
    UntrustedKey,
    PayloadMalformed,
    SignatureMalformed,
    SignatureInvalid,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProtectedHeader {
    alg: String,
    #[serde(default, deserialize_with = "critical_present")]
    crit: bool,
    kid: String,
    #[serde(default)]
    typ: ProtectedType,
}

#[derive(Default)]
enum ProtectedType {
    #[default]
    Absent,
    Value(String),
}

impl<'de> Deserialize<'de> for ProtectedType {
    /// Distinguish an absent `typ` from a present null or non-string value.
    fn deserialize<D: serde::Deserializer<'de>>(source: D) -> Result<Self, D::Error> {
        String::deserialize(source).map(Self::Value)
    }
}

/// Record critical-header presence regardless of its JSON value, including null.
fn critical_present<'de, D: serde::Deserializer<'de>>(source: D) -> Result<bool, D::Error> {
    serde::de::IgnoredAny::deserialize(source).map(|_| true)
}

/// Extract only the bounded untrusted key hint needed to select a candidate JWK.
pub(super) fn untrusted_rs256_key_id(compact: &str) -> Result<String, JwsVerificationError> {
    let segments = segments(compact)?;
    Ok(protected_header(segments.header)?.kid)
}

/// Verify exact compact serialization bytes without performing issuer or claim validation.
pub(super) fn verify_compact_rs256(
    compact: &str,
    trusted: TrustedRs256Key<'_>,
) -> Result<VerifiedPayload, JwsVerificationError> {
    let segments = segments(compact)?;
    let header = protected_header(segments.header)?;
    // bind the selected trusted key
    if header.kid != trusted.key_id {
        return Err(JwsVerificationError::UntrustedKey);
    }
    let payload = decode_segment(
        segments.payload,
        MAX_PAYLOAD_BYTES,
        JwsVerificationError::PayloadMalformed,
    )?;
    let signature = decode_segment(
        segments.signature,
        MAX_SIGNATURE_BYTES,
        JwsVerificationError::SignatureMalformed,
    )?;
    // the signed bytes retain the caller's original protected-header and payload spelling
    match trusted.material {
        #[cfg(test)]
        TrustedRsaMaterial::Der(key) => UnparsedPublicKey::new(&RSA_PKCS1_2048_8192_SHA256, key)
            .verify(segments.signing_input.as_bytes(), &signature),
        TrustedRsaMaterial::Components { modulus, exponent } => RsaPublicKeyComponents {
            n: modulus,
            e: exponent,
        }
        .verify(
            &RSA_PKCS1_2048_8192_SHA256,
            segments.signing_input.as_bytes(),
            &signature,
        ),
    }
    .map_err(|_| JwsVerificationError::SignatureInvalid)?;
    Ok(VerifiedPayload(payload))
}

/// Decode and validate the protected header before either lookup or verification.
fn protected_header(segment: &str) -> Result<ProtectedHeader, JwsVerificationError> {
    let bytes = decode_segment(
        segment,
        MAX_HEADER_BYTES,
        JwsVerificationError::HeaderMalformed,
    )?;
    let header: ProtectedHeader =
        serde_json::from_slice(&bytes).map_err(|_| JwsVerificationError::HeaderMalformed)?;
    // no critical extension is understood by this deliberately narrow verifier
    if header.crit {
        return Err(JwsVerificationError::UnsupportedCriticalHeader);
    }
    // restrict the signature algorithm
    if header.alg != "RS256" {
        return Err(JwsVerificationError::UnsupportedAlgorithm);
    }
    // an optional type may narrow this token to JWT but can never select another media type
    if matches!(&header.typ, ProtectedType::Value(value) if value != "JWT") {
        return Err(JwsVerificationError::HeaderMalformed);
    }
    // keep attacker-selected lookup identifiers inside the same trust-key budget
    if header.kid.is_empty() || header.kid.len() > MAX_KEY_ID_BYTES {
        return Err(JwsVerificationError::UntrustedKey);
    }
    Ok(header)
}

struct CompactSegments<'compact> {
    header: &'compact str,
    payload: &'compact str,
    signature: &'compact str,
    signing_input: &'compact str,
}

/// Require exactly three nonempty unpadded compact segments within one fixed budget.
fn segments(compact: &str) -> Result<CompactSegments<'_>, JwsVerificationError> {
    // bound the compact input
    if compact.is_empty() || compact.len() > MAX_COMPACT_BYTES || compact.contains('=') {
        return Err(JwsVerificationError::CompactMalformed);
    }
    let first = compact
        .find('.')
        .ok_or(JwsVerificationError::CompactMalformed)?;
    let second = compact[first + 1..]
        .find('.')
        .map(|offset| first + 1 + offset)
        .ok_or(JwsVerificationError::CompactMalformed)?;
    // any later delimiter would create an unsigned or ambiguous segment
    if compact[second + 1..].contains('.') {
        return Err(JwsVerificationError::CompactMalformed);
    }
    let segments = CompactSegments {
        header: &compact[..first],
        payload: &compact[first + 1..second],
        signature: &compact[second + 1..],
        signing_input: &compact[..second],
    };
    // require every compact field
    if segments.header.is_empty() || segments.payload.is_empty() || segments.signature.is_empty() {
        return Err(JwsVerificationError::CompactMalformed);
    }
    Ok(segments)
}

/// Decode canonical base64url without padding while bounding allocation before and after decode.
fn decode_segment(
    segment: &str,
    maximum: usize,
    error: JwsVerificationError,
) -> Result<Vec<u8>, JwsVerificationError> {
    // four encoded characters can produce at most three decoded bytes
    let encoded_maximum = maximum
        .checked_add(2)
        .and_then(|value| value.checked_div(3))
        .and_then(|value| value.checked_mul(4))
        .ok_or(error)?;
    // reject oversized encoded input before allocation
    if segment.len() > encoded_maximum {
        return Err(error);
    }
    let decoded = URL_SAFE_NO_PAD.decode(segment).map_err(|_| error)?;
    (decoded.len() <= maximum).then_some(decoded).ok_or(error)
}

#[cfg(test)]
mod tests {
    use super::*;

    // these literals are a local OpenSSL fixture and are not an application credential
    const TOKEN: &str = concat!(
        "eyJhbGciOiJSUzI1NiIsImtpZCI6ImZpeHR1cmUifQ.",
        "eyJzdWIiOiJmaXh0dXJlLXN1YmplY3QiLCJpYXQiOjE3MDAwMDAwMDB9.",
        "Ypx7qCs6NhZxY5cvhDL4Ca9jrGw6_nGC5AF1UyX6dArYdBCGcJFrCM8Gw6c2v3kU",
        "TMsa832vyqhc-soOK3hx0NNBevM16NYtnMECK1SmQ6SiVK-oNfma5d2lPYt5eTfBh-c",
        "JUl1JWEE9JqHr_-rZW2BnO5pi-wqLf5s1IPoSZizGYDCSFAkGg9TL4sy1wXlwTyJbuY",
        "UHOPP3RHqpa6jn15_Fheg72Y26EIS-t2L9Y-56-aSqqgVA5PoSAJcmmDEQy2BVHoGuUr",
        "zi23LcFyhbf5m6fHGxfR4kfeFqimd7qlQK-J5MKfZKzoAC7m_XHSw4PjBrm0rBWjJsY",
        "NhoLyr0Yg",
    );
    const PUBLIC_KEY: &[u8] = &[
        0x30, 0x82, 0x01, 0x0a, 0x02, 0x82, 0x01, 0x01, 0x00, 0xd4, 0x3a, 0x75, 0x0d, 0xb9, 0x97,
        0xf8, 0xbd, 0x7b, 0x38, 0x18, 0xf3, 0x1a, 0x71, 0xcf, 0x00, 0xfa, 0xdd, 0x35, 0x86, 0x8f,
        0x2a, 0xfd, 0xdf, 0x72, 0x37, 0x01, 0x29, 0x35, 0xa9, 0x5a, 0xcd, 0xcb, 0x4c, 0x27, 0x73,
        0xb1, 0x57, 0x9d, 0x29, 0x00, 0x30, 0xec, 0x1b, 0x22, 0xea, 0xa3, 0xf6, 0xda, 0x27, 0xad,
        0x4f, 0xe5, 0x08, 0x92, 0xaa, 0xc1, 0xb3, 0xed, 0x1b, 0x4c, 0x76, 0x1c, 0xf5, 0x90, 0x06,
        0x91, 0x41, 0xb4, 0x68, 0x9e, 0x32, 0xc8, 0x2a, 0x71, 0x0a, 0x4e, 0xd8, 0xbf, 0xa6, 0xbc,
        0x84, 0x06, 0x20, 0xd0, 0x22, 0x51, 0x36, 0x44, 0x94, 0x3d, 0x7c, 0xd3, 0xd7, 0x8d, 0x0a,
        0x89, 0x72, 0x2f, 0x0c, 0xd1, 0x69, 0x24, 0x6b, 0xbd, 0x72, 0xce, 0xce, 0x8a, 0xa5, 0xb3,
        0x8a, 0x3d, 0x1b, 0xe4, 0xb7, 0xa1, 0x66, 0x58, 0xb2, 0xa8, 0xb6, 0xcd, 0x78, 0x44, 0x6c,
        0xec, 0x45, 0x3e, 0x71, 0x7f, 0x40, 0x26, 0xd4, 0x71, 0xe6, 0x8d, 0x3a, 0xfb, 0x4f, 0x2a,
        0x63, 0x47, 0x51, 0x38, 0xd5, 0xd9, 0xd1, 0x19, 0xfb, 0x77, 0x05, 0xd2, 0x8f, 0xa5, 0xdc,
        0xff, 0x84, 0x31, 0x09, 0x6d, 0x36, 0x20, 0x6a, 0x16, 0xb6, 0xca, 0x27, 0xd0, 0x49, 0x4a,
        0xe5, 0xb6, 0xef, 0x64, 0x08, 0x53, 0x0c, 0x37, 0x1b, 0x70, 0xe4, 0x4e, 0x5a, 0x4f, 0xfe,
        0x0b, 0xc9, 0xd4, 0x82, 0x71, 0xc6, 0x23, 0x07, 0x03, 0xf9, 0x45, 0x69, 0x1b, 0xee, 0x5b,
        0x51, 0xbe, 0x49, 0xb6, 0xf0, 0xf5, 0x42, 0x43, 0x53, 0xb0, 0x8a, 0xd9, 0x74, 0x6e, 0xb2,
        0x52, 0xdf, 0x9c, 0x6f, 0x32, 0x90, 0x89, 0x3a, 0x4c, 0x35, 0x43, 0x67, 0x28, 0xbb, 0x86,
        0xfa, 0x65, 0x12, 0xb2, 0xaf, 0x5e, 0xc9, 0xab, 0xc8, 0x2b, 0xed, 0x62, 0x76, 0x93, 0xe3,
        0x68, 0x60, 0x67, 0x5b, 0x28, 0x2f, 0x69, 0x3e, 0x97, 0x25, 0x02, 0x03, 0x01, 0x00, 0x01,
    ];

    /// Construct only the fixed synthetic trust fixture.
    fn trusted() -> TrustedRs256Key<'static> {
        TrustedRs256Key::new("fixture", PUBLIC_KEY).expect("fixture trust key")
    }

    /// Accept the known OpenSSL RS256 signature and release only its payload bytes.
    #[test]
    fn verifies_exact_compact_signing_input() {
        let payload = verify_compact_rs256(TOKEN, trusted()).expect("valid fixture signature");
        assert_eq!(
            payload.as_bytes(),
            br#"{"sub":"fixture-subject","iat":1700000000}"#
        );
        assert_eq!(untrusted_rs256_key_id(TOKEN).as_deref(), Ok("fixture"));
        // the fixture PKCS#1 value contains one 256-byte modulus and three-byte exponent
        let components =
            TrustedRs256Key::from_components("fixture", &PUBLIC_KEY[9..265], &PUBLIC_KEY[267..270])
                .expect("fixture components");
        assert_eq!(
            verify_compact_rs256(TOKEN, components)
                .expect("valid component signature")
                .as_bytes(),
            br#"{"sub":"fixture-subject","iat":1700000000}"#
        );
    }

    /// Reject cryptographic and compact-serialization changes without exposing payload bytes.
    #[test]
    fn rejects_tampering_and_malformed_segments() {
        let (header, remainder) = TOKEN.split_once('.').expect("fixture header");
        let (_, signature) = remainder.split_once('.').expect("fixture payload");
        let changed_payload = format!(
            "{header}.{}.{signature}",
            URL_SAFE_NO_PAD.encode(br#"{"sub":"alien-subject","iat":1700000000}"#)
        );
        assert_eq!(
            verify_compact_rs256(&changed_payload, trusted()).err(),
            Some(JwsVerificationError::SignatureInvalid)
        );
        let mut changed_signature = TOKEN.to_owned();
        changed_signature.pop();
        changed_signature.push('A');
        assert_eq!(
            verify_compact_rs256(&changed_signature, trusted()).err(),
            Some(JwsVerificationError::SignatureInvalid)
        );
        // reject each ambiguous compact shape
        for malformed in ["", "a.b", "a..b", "a.b.c.d", "a.b.c="] {
            assert_eq!(
                verify_compact_rs256(malformed, trusted()).err(),
                Some(JwsVerificationError::CompactMalformed),
                "{malformed}"
            );
        }
    }

    /// Reject unsupported algorithms, untrusted identities, duplicates, and critical headers.
    #[test]
    fn rejects_untrusted_or_ambiguous_protected_headers() {
        assert!(TrustedRs256Key::new("", PUBLIC_KEY).is_none());
        assert!(TrustedRs256Key::new("fixture", &[0_u8; MAX_RSA_PUBLIC_KEY_BYTES + 1]).is_none());
        assert!(TrustedRs256Key::from_components("fixture", &[0, 1], &[3]).is_none());
        assert!(TrustedRs256Key::from_components("fixture", &[1], &[0, 3]).is_none());
        let cases = [
            (
                r#"{"alg":"none","kid":"fixture"}"#,
                JwsVerificationError::UnsupportedAlgorithm,
            ),
            (
                r#"{"alg":"RS256","kid":"other"}"#,
                JwsVerificationError::UntrustedKey,
            ),
            (
                r#"{"alg":"RS256","alg":"RS256","kid":"fixture"}"#,
                JwsVerificationError::HeaderMalformed,
            ),
            (
                r#"{"alg":"RS256","kid":"fixture","crit":["exp"]}"#,
                JwsVerificationError::UnsupportedCriticalHeader,
            ),
            (
                r#"{"alg":"RS256","kid":"fixture","crit":null}"#,
                JwsVerificationError::UnsupportedCriticalHeader,
            ),
            (
                r#"{"alg":"RS256","kid":"fixture","typ":null}"#,
                JwsVerificationError::HeaderMalformed,
            ),
            (
                r#"{"alg":"RS256","kid":"fixture","b64":false}"#,
                JwsVerificationError::HeaderMalformed,
            ),
        ];
        let (_, tail) = TOKEN.split_once('.').expect("fixture header");
        // reject each protected-header ambiguity before signature work
        for (header, expected) in cases {
            let compact = format!("{}.{}", URL_SAFE_NO_PAD.encode(header), tail);
            assert_eq!(
                verify_compact_rs256(&compact, trusted()).err(),
                Some(expected)
            );
        }
    }
}
