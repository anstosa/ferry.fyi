//! Derive opaque receipt identities from an already validated native candidate.

use super::{
    body_policy::native_checkin_policy::AUTOMATIC_CHECKIN_SCHEMA_VERSION,
    native_candidate_semantics::{NativeCandidateBase, NativeCheckinCandidate},
};

/// Match the server's dedicated candidate-key pepper minimum.
pub const AUTOMATIC_RECEIPT_MINIMUM_PEPPER_BYTES: usize = 32;

const JAVASCRIPT_MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;
const MAX_IDENTIFIER_BYTES: usize = 128;
const UINT32_MAX: f64 = 4_294_967_295.0;

/// Reject a candidate-key secret before any cryptographic provider call.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InvalidCandidateKeyPepper;

/// Carry only a dedicated byte-domain candidate-key secret.
#[derive(Clone, Copy)]
pub struct CandidateKeyPepper<'a>(&'a [u8]);

impl<'a> CandidateKeyPepper<'a> {
    /// Admit a string through its exact UTF-8 byte representation.
    pub fn from_utf8(value: &'a str) -> Result<Self, InvalidCandidateKeyPepper> {
        Self::from_bytes(value.as_bytes())
    }

    /// Admit an explicit byte-array pepper without UTF-16 conversion.
    pub fn from_bytes(value: &'a [u8]) -> Result<Self, InvalidCandidateKeyPepper> {
        // reject every secret below the source's byte minimum
        if value.len() < AUTOMATIC_RECEIPT_MINIMUM_PEPPER_BYTES {
            return Err(InvalidCandidateKeyPepper);
        }
        Ok(Self(value))
    }

    /// Borrow the exact provider key bytes without copying them.
    pub const fn as_bytes(self) -> &'a [u8] {
        self.0
    }
}

/// Supply approved SHA-256 and HMAC-SHA-256 implementations at the outer boundary.
pub trait CandidateReceiptIdentityProvider {
    type Error;

    /// Compute HMAC-SHA-256 without retaining the key or message.
    fn hmac_sha256(&mut self, key: &[u8], message: &[u8]) -> Result<[u8; 32], Self::Error>;

    /// Compute SHA-256 without taking custody of the canonical buffer.
    fn sha256(&mut self, message: &[u8]) -> Result<[u8; 32], Self::Error>;
}

/// Identify which fixed pre-persistence boundary refused receipt identity.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CandidateReceiptIdentityError<E> {
    InvalidCandidate,
    CandidateKeyProvider(E),
    PayloadDigestProvider(E),
}

/// Reject a fabricated public candidate view before integer conversion.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InvalidCanonicalCandidate;

/// Store exactly one lower-case hexadecimal SHA-256 result.
#[derive(Clone, Copy, Eq, PartialEq)]
struct LowerHexSha256([u8; 64]);

impl LowerHexSha256 {
    /// Encode provider bytes without accepting provider-owned text.
    fn from_digest(digest: [u8; 32]) -> Self {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut encoded = [0_u8; 64];
        // map each digest byte to exactly two lower-case digits
        for (index, byte) in digest.into_iter().enumerate() {
            encoded[index * 2] = HEX[usize::from(byte >> 4)];
            encoded[index * 2 + 1] = HEX[usize::from(byte & 0x0f)];
        }
        Self(encoded)
    }

    /// Borrow the guaranteed ASCII representation.
    fn as_str(&self) -> &str {
        std::str::from_utf8(&self.0).expect("lower hexadecimal is valid UTF-8")
    }
}

/// Carry the opaque HMAC candidate key without the pepper or candidate identifier.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct AutomaticCandidateKeyV1(LowerHexSha256);

impl AutomaticCandidateKeyV1 {
    /// Borrow the fixed lower-case database key representation.
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

/// Carry the canonical candidate payload digest without raw candidate fields.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct AutomaticCandidatePayloadDigestV1(LowerHexSha256);

impl AutomaticCandidatePayloadDigestV1 {
    /// Borrow the fixed lower-case database digest representation.
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

/// Bind one opaque key and one semantic payload digest for a receipt lookup.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct NativeCandidateReceiptIdentityV1 {
    pub candidate_key: AutomaticCandidateKeyV1,
    pub payload_digest: AutomaticCandidatePayloadDigestV1,
}

/// Match JavaScript `Number.isSafeInteger(value) && value >= 0`.
fn is_safe_unsigned_integer(value: f64) -> bool {
    value.is_finite()
        && value.fract() == 0.0
        && (0.0..=JAVASCRIPT_MAX_SAFE_INTEGER).contains(&value)
}

/// Match the source's signed coordinate integer range.
fn is_integer_in_range(value: f64, minimum: f64, maximum: f64) -> bool {
    value.is_finite() && value.fract() == 0.0 && (minimum..=maximum).contains(&value)
}

/// Recheck the public validated-view fields before numeric conversion.
fn valid_base(base: &NativeCandidateBase<'_>) -> bool {
    base.schema_version == AUTOMATIC_CHECKIN_SCHEMA_VERSION
        && valid_candidate_id(&base.candidate_id)
        && is_safe_unsigned_integer(base.captured_at_ms)
        && is_integer_in_range(base.latitude_e7, -900_000_000.0, 900_000_000.0)
        && is_integer_in_range(base.longitude_e7, -1_800_000_000.0, 1_800_000_000.0)
        && is_safe_unsigned_integer(base.accuracy_millimeters)
        && base.accuracy_millimeters <= UINT32_MAX
}

/// Match the fixed 22-byte base64url candidate identifier pattern.
fn valid_candidate_id(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 22
        && bytes[..21]
            .iter()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
        && matches!(bytes[21], b'A' | b'Q' | b'g' | b'w')
}

/// Match the source's scalar, control-free, UTF-8 byte-bounded identifier.
fn valid_identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_IDENTIFIER_BYTES
        && !value
            .chars()
            .any(|character| character <= '\u{1f}' || character == '\u{7f}')
}

/// Append one big-endian unsigned 32-bit integer.
fn append_u32(output: &mut Vec<u8>, value: u32) {
    output.extend_from_slice(&value.to_be_bytes());
}

/// Append one big-endian signed 32-bit integer.
fn append_i32(output: &mut Vec<u8>, value: i32) {
    output.extend_from_slice(&value.to_be_bytes());
}

/// Append one big-endian safe unsigned 64-bit integer.
fn append_u64(output: &mut Vec<u8>, value: u64) {
    output.extend_from_slice(&value.to_be_bytes());
}

/// Append one length-prefixed exact UTF-8 string.
fn append_string(output: &mut Vec<u8>, value: &str) {
    append_u32(
        output,
        u32::try_from(value.len()).expect("validated candidate strings fit u32"),
    );
    output.extend_from_slice(value.as_bytes());
}

/// Append fields common to both exact candidate variants.
fn append_base(output: &mut Vec<u8>, kind: &str, base: &NativeCandidateBase<'_>) {
    output.push(AUTOMATIC_CHECKIN_SCHEMA_VERSION as u8);
    append_string(output, kind);
    append_string(output, &base.candidate_id);
    append_u64(output, base.captured_at_ms as u64);
    append_i32(output, base.latitude_e7 as i32);
    append_i32(output, base.longitude_e7 as i32);
    append_u32(output, base.accuracy_millimeters as u32);
}

/// Serialize the exact source-defined semantic candidate byte layout.
pub fn canonical_automatic_checkin_candidate_bytes_v1(
    candidate: &NativeCheckinCandidate<'_>,
) -> Result<Vec<u8>, InvalidCanonicalCandidate> {
    let mut output = Vec::with_capacity(192);
    // preserve the source's variant-specific field order
    match candidate {
        NativeCheckinCandidate::Terminal {
            base,
            config_generation,
            terminal_id,
        } => {
            // public Rust fields cannot bypass the original candidate predicates
            if !valid_base(base)
                || !is_safe_unsigned_integer(*config_generation)
                || *config_generation == 0.0
                || !valid_identifier(terminal_id)
            {
                return Err(InvalidCanonicalCandidate);
            }
            append_base(&mut output, "terminal", base);
            append_string(&mut output, terminal_id);
            append_u64(&mut output, *config_generation as u64);
        }
        NativeCheckinCandidate::Vessel {
            base,
            sailing_id,
            vessel_id,
        } => {
            // public Rust fields cannot bypass the original candidate predicates
            if !valid_base(base) || !valid_identifier(vessel_id) || !valid_identifier(sailing_id) {
                return Err(InvalidCanonicalCandidate);
            }
            append_base(&mut output, "vessel", base);
            append_string(&mut output, vessel_id);
            append_string(&mut output, sailing_id);
        }
    }
    Ok(output)
}

/// Derive one receipt identity through caller-supplied approved cryptography.
pub fn derive_native_candidate_receipt_identity_v1<P: CandidateReceiptIdentityProvider>(
    candidate: &NativeCheckinCandidate<'_>,
    pepper: CandidateKeyPepper<'_>,
    provider: &mut P,
) -> Result<NativeCandidateReceiptIdentityV1, CandidateReceiptIdentityError<P::Error>> {
    let canonical = canonical_automatic_checkin_candidate_bytes_v1(candidate)
        .map_err(|_| CandidateReceiptIdentityError::InvalidCandidate)?;
    let candidate_id = match candidate {
        NativeCheckinCandidate::Terminal { base, .. }
        | NativeCheckinCandidate::Vessel { base, .. } => base.candidate_id.as_bytes(),
    };
    let candidate_key = provider
        .hmac_sha256(pepper.as_bytes(), candidate_id)
        .map_err(CandidateReceiptIdentityError::CandidateKeyProvider)?;
    let payload_digest = provider
        .sha256(&canonical)
        .map_err(CandidateReceiptIdentityError::PayloadDigestProvider)?;
    Ok(NativeCandidateReceiptIdentityV1 {
        candidate_key: AutomaticCandidateKeyV1(LowerHexSha256::from_digest(candidate_key)),
        payload_digest: AutomaticCandidatePayloadDigestV1(LowerHexSha256::from_digest(
            payload_digest,
        )),
    })
}

#[cfg(test)]
#[path = "native_candidate_receipt_identity_tests.rs"]
mod tests;
