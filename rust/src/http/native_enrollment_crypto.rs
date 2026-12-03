//! Approved-provider HMAC adapter for native enrollment credential identities.

extern crate alloc;

use alloc::string::String;

use super::native_authentication_service::NativeCredentialDigest;
use crate::persistence::native_enrollment_admission::{
    NativeEnrollmentLimiterDigest, NativeEnrollmentLimiterDigestPort,
};

const ENROLLMENT_LIMITER_DOMAIN: &[u8] = b"leaderboard-automatic-limiter-v1:";

/// Keep all configuration and provider failures fixed and secret-free.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeEnrollmentCryptoFailure {
    ConfigurationUnavailable,
    Unavailable,
}

/// Borrow only a dedicated pepper accepted by the current JavaScript boundary.
pub struct NativeEnrollmentPepper<'a>(&'a str);

impl<'a> NativeEnrollmentPepper<'a> {
    /// Require at least 32 JavaScript UTF-16 code units without trimming.
    pub fn parse(value: Option<&'a str>) -> Result<Self, NativeEnrollmentCryptoFailure> {
        let Some(value) = value else {
            return Err(NativeEnrollmentCryptoFailure::ConfigurationUnavailable);
        };
        // JavaScript string length counts UTF-16 code units rather than UTF-8 bytes
        if value.encode_utf16().take(32).count() != 32 {
            return Err(NativeEnrollmentCryptoFailure::ConfigurationUnavailable);
        }
        Ok(Self(value))
    }

    /// Borrow the exact UTF-8 key bytes used by Node `createHmac`.
    const fn key_bytes(&self) -> &[u8] {
        self.0.as_bytes()
    }
}

/// Supply a reviewed HMAC-SHA256 implementation without embedding cryptography here.
pub trait NativeEnrollmentHmacSha256 {
    type Error;

    /// Compute one HMAC over ordered message segments using the exact key bytes.
    fn hmac_sha256(
        &mut self,
        key: &[u8],
        message_segments: &[&[u8]],
    ) -> Result<[u8; 32], Self::Error>;
}

/// Bind one validated dedicated pepper to an injected approved HMAC provider.
pub struct NativeEnrollmentCryptoAdapter<'a, H> {
    pepper: NativeEnrollmentPepper<'a>,
    hmac: H,
}

impl<'a, H: NativeEnrollmentHmacSha256> NativeEnrollmentCryptoAdapter<'a, H> {
    /// Construct only when the dedicated resolved pepper passes the source policy.
    pub fn new(
        resolved_pepper: Option<&'a str>,
        hmac: H,
    ) -> Result<Self, NativeEnrollmentCryptoFailure> {
        Ok(Self {
            pepper: NativeEnrollmentPepper::parse(resolved_pepper)?,
            hmac,
        })
    }

    /// Derive the current token identity over the exact UTF-8 bearer bytes.
    pub fn token_digest(
        &mut self,
        token: &str,
    ) -> Result<NativeCredentialDigest, NativeEnrollmentCryptoFailure> {
        let message = [token.as_bytes()];
        let digest = self
            .hmac
            .hmac_sha256(self.pepper.key_bytes(), &message)
            .map_err(|_| NativeEnrollmentCryptoFailure::Unavailable)?;
        Ok(NativeCredentialDigest::from_hmac(digest))
    }

    /// Derive the rotation-stable limiter identity over its exact domain and enrollment id.
    pub fn enrollment_limiter_digest(
        &mut self,
        enrollment_id: &str,
    ) -> Result<NativeEnrollmentLimiterDigest, NativeEnrollmentCryptoFailure> {
        let message = [ENROLLMENT_LIMITER_DOMAIN, enrollment_id.as_bytes()];
        let digest = self
            .hmac
            .hmac_sha256(self.pepper.key_bytes(), &message)
            .map_err(|_| NativeEnrollmentCryptoFailure::Unavailable)?;
        let encoded = lower_hex(digest);
        Ok(NativeEnrollmentLimiterDigest::parse(encoded)
            .expect("HMAC-SHA256 always encodes to 64 lowercase hexadecimal digits"))
    }
}

impl<H: NativeEnrollmentHmacSha256> NativeEnrollmentLimiterDigestPort
    for NativeEnrollmentCryptoAdapter<'_, H>
{
    type Error = NativeEnrollmentCryptoFailure;

    /// Derive the exact source limiter identity only after admission requests it.
    fn derive_enrollment_limiter_digest(
        &mut self,
        enrollment_id: &str,
    ) -> Result<NativeEnrollmentLimiterDigest, Self::Error> {
        self.enrollment_limiter_digest(enrollment_id)
    }
}

/// Encode approved HMAC output into the existing lowercase persistence form.
fn lower_hex(bytes: [u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut encoded = String::with_capacity(64);
    // emit exactly two lowercase hexadecimal characters for every digest byte
    for byte in bytes {
        encoded.push(char::from(HEX[(byte >> 4) as usize]));
        encoded.push(char::from(HEX[(byte & 15) as usize]));
    }
    encoded
}

#[cfg(test)]
#[path = "native_enrollment_crypto_tests.rs"]
mod tests;
