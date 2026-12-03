//! HMAC-keyed application revocation reads, independent of SQL client wiring.

use std::future::Future;

use super::js_safe_integer::js_safe_integer;

const DEFAULT_TOKEN_LIFETIME_SECONDS: i64 = 86_400;
const JS_DATE_LIMIT_MS: u64 = 8_640_000_000_000_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RevocationWatermark {
    pub expires_at_ms: i64,
    pub revoked_after_ms: i64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RevocationScope {
    Standalone,
    CallerTransaction { lock: bool },
}

pub trait RevocationIdentityEffects {
    type Error;

    /// Native HMAC-SHA256 over the subject using the configured secret, or none
    /// when server credentials are absent; an operational error must propagate.
    fn subject_digest(&mut self, subject: &str) -> Result<Option<[u8; 32]>, Self::Error>;
}

pub trait RevocationReadEffects: RevocationIdentityEffects {
    /// Delete expired entries in the standalone request context.
    fn cleanup_expired(
        &mut self,
        now_ms: i64,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;

    /// Read by digest, binding to the caller's transaction and FOR UPDATE when named.
    fn read(
        &mut self,
        digest: [u8; 32],
        scope: RevocationScope,
    ) -> impl Future<Output = Result<Option<RevocationWatermark>, Self::Error>> + Send;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RevocationWriteScope {
    Standalone,
    CallerTransaction,
}

#[derive(Debug, Eq, PartialEq)]
pub enum RevocationWriteError<E> {
    Unconfigured,
    InvalidTime,
    Derive(E),
    Write(E),
}

pub trait RevocationWriteEffects: RevocationIdentityEffects {
    /// Upsert the keyed watermark, leaving any caller transaction open.
    fn upsert(
        &mut self,
        digest: [u8; 32],
        watermark: RevocationWatermark,
        scope: RevocationWriteScope,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;
}

/// Record the watermark before reporting a completed revocation.
pub async fn revoke_tokens<E: RevocationWriteEffects>(
    effects: &mut E,
    subject: &str,
    now_ms: i64,
    configured_lifetime_seconds: Option<&str>,
    scope: RevocationWriteScope,
) -> Result<RevocationWatermark, RevocationWriteError<E::Error>> {
    // unlike a passive lookup, an unconfigured sign-out cannot report success
    let digest = effects
        .subject_digest(subject)
        .map_err(RevocationWriteError::Derive)?
        .ok_or(RevocationWriteError::Unconfigured)?;
    let lifetime = configured_lifetime_seconds
        .and_then(js_safe_integer)
        .filter(|value| *value > 0)
        .unwrap_or(DEFAULT_TOKEN_LIFETIME_SECONDS);
    // pathological configured lifetimes can yield an invalid JS Date; fail before
    // binding such a value, rather than relying on a driver or database error
    let expires_at_ms = lifetime
        .checked_mul(1_000)
        .and_then(|milliseconds| now_ms.checked_add(milliseconds))
        .filter(|expires| {
            expires.unsigned_abs() <= JS_DATE_LIMIT_MS && now_ms.unsigned_abs() <= JS_DATE_LIMIT_MS
        })
        .ok_or(RevocationWriteError::InvalidTime)?;
    let watermark = RevocationWatermark {
        expires_at_ms,
        revoked_after_ms: now_ms,
    };
    effects
        .upsert(digest, watermark, scope)
        .await
        .map_err(RevocationWriteError::Write)?;
    Ok(watermark)
}

/// Convert the first eight digest bytes to the existing signed two-key advisory namespace.
pub fn subject_authorization_lock_keys(digest: &[u8; 32]) -> (i32, i32) {
    let [a, b, c, d, e, f, g, h, ..] = *digest;
    (
        i32::from_be_bytes([a, b, c, d]),
        i32::from_be_bytes([e, f, g, h]),
    )
}

/// Apply the current expiry and inclusive issued-at watermark in source order.
pub async fn token_is_revoked<E: RevocationReadEffects>(
    effects: &mut E,
    subject: &str,
    issued_at_seconds: f64,
    now_ms: i64,
    scope: RevocationScope,
) -> Result<bool, E::Error> {
    // preserve the current unconfigured behavior without touching storage
    let Some(digest) = effects.subject_digest(subject)? else {
        return Ok(false);
    };
    // never run unrelated cleanup inside a caller transaction
    if scope == RevocationScope::Standalone {
        effects.cleanup_expired(now_ms).await?;
    }
    let watermark = effects.read(digest, scope).await?;
    Ok(watermark.is_some_and(|row| {
        row.expires_at_ms > now_ms && issued_at_seconds * 1_000.0 <= row.revoked_after_ms as f64
    }))
}
