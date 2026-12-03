//! Bind application token watermark checks to one typed PostgreSQL pool.

use super::postgres::{Lease, Pool, ReadinessDatabase};
use ferry_application::{
    http::application_revocation::{
        RevocationIdentityEffects, RevocationReadEffects, RevocationScope, RevocationWatermark,
        token_is_revoked,
    },
    persistence::admin_session_revocation_sql::{
        CLEANUP_EXPIRED, READ_BY_SUBJECT_HASH, subject_hash_key,
    },
};
use ring::hmac;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::time::{Instant, timeout_at};

const DEADLINE: Duration = Duration::from_secs(2);

pub(super) struct RevocationStore {
    pool: Pool,
    subject_key: Option<hmac::Key>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum WatermarkError {
    Unavailable,
    Projection,
    Scope,
    Verification,
}

impl RevocationStore {
    /// Allocate only standalone custody and keep the secret out of the query layer.
    pub(super) fn new(database: &ReadinessDatabase, secret: Option<&[u8]>) -> Self {
        Self {
            pool: database.pool(2),
            subject_key: secret
                .filter(|secret| !secret.is_empty())
                .map(|secret| hmac::Key::new(hmac::HMAC_SHA256, secret)),
        }
    }

    /// Retire every idle session after the authorization chain settles.
    pub(super) async fn close(&self) {
        self.pool.close().await;
    }

    /// Spend the same deadline across checkout and the SQL request.
    async fn checkout(&self, deadline: Instant) -> Result<Lease, WatermarkError> {
        timeout_at(deadline, self.pool.checkout())
            .await
            .ok()
            .flatten()
            .ok_or(WatermarkError::Unavailable)
    }
}

impl RevocationIdentityEffects for RevocationStore {
    type Error = WatermarkError;

    /// Send only a keyed SHA-256 digest across the PostgreSQL boundary.
    fn subject_digest(&mut self, subject: &str) -> Result<Option<[u8; 32]>, WatermarkError> {
        self.subject_key
            .as_ref()
            .map(|key| {
                hmac::sign(key, subject.as_bytes())
                    .as_ref()
                    .try_into()
                    .map_err(|_| WatermarkError::Projection)
            })
            .transpose()
    }
}

impl RevocationReadEffects for RevocationStore {
    /// Apply the existing lazy expiry cleanup before reading a standalone watermark.
    async fn cleanup_expired(&mut self, now_ms: i64) -> Result<(), WatermarkError> {
        let deadline = Instant::now() + DEADLINE;
        let now = timestamp(now_ms)?;
        let lease = self.checkout(deadline).await?;
        lease
            .bounded(deadline, lease.client().execute(CLEANUP_EXPIRED, &[&now]))
            .await
            .map_err(|_| WatermarkError::Unavailable)?;
        self.pool.release(lease);
        Ok(())
    }

    /// Read one complete watermark or fail without downgrading to anonymous.
    async fn read(
        &mut self,
        digest: [u8; 32],
        scope: RevocationScope,
    ) -> Result<Option<RevocationWatermark>, WatermarkError> {
        // caller transactions need the caller's dedicated session rather than this pool
        if scope != RevocationScope::Standalone {
            return Err(WatermarkError::Scope);
        }
        let key = subject_hash_key(&digest);
        let key = std::str::from_utf8(&key).map_err(|_| WatermarkError::Projection)?;
        let deadline = Instant::now() + DEADLINE;
        let lease = self.checkout(deadline).await?;
        let row = lease
            .bounded(
                deadline,
                lease.client().query_opt(READ_BY_SUBJECT_HASH, &[&key]),
            )
            .await
            .map_err(|_| WatermarkError::Unavailable)?;
        self.pool.release(lease);
        row.map(|row| {
            Ok(RevocationWatermark {
                expires_at_ms: epoch_millis(
                    row.try_get(0).map_err(|_| WatermarkError::Projection)?,
                )?,
                revoked_after_ms: epoch_millis(
                    row.try_get(1).map_err(|_| WatermarkError::Projection)?,
                )?,
            })
        })
        .transpose()
    }
}

/// Convert a JavaScript timestamp to a typed PostgreSQL bind.
fn timestamp(millis: i64) -> Result<SystemTime, WatermarkError> {
    let duration = Duration::from_millis(millis.unsigned_abs());
    // carry signed milliseconds across the Unix epoch without wrapping
    if millis < 0 {
        UNIX_EPOCH.checked_sub(duration)
    } else {
        UNIX_EPOCH.checked_add(duration)
    }
    .ok_or(WatermarkError::Projection)
}

/// Read only signed date milliseconds as exposed by the installed Node driver.
fn epoch_millis(value: SystemTime) -> Result<i64, WatermarkError> {
    let millis = match value.duration_since(UNIX_EPOCH) {
        Ok(offset) => i128::try_from(offset.as_millis()).map_err(|_| WatermarkError::Projection)?,
        Err(error) => {
            -i128::try_from(error.duration().as_millis()).map_err(|_| WatermarkError::Projection)?
        }
    };
    i64::try_from(millis).map_err(|_| WatermarkError::Projection)
}

/// Exercise only synthetic identities and the exact standalone application owner.
pub(super) async fn verify_disposable(database: &ReadinessDatabase) -> Result<(), WatermarkError> {
    let now = 1_800_000_000_123_i64;
    let subject = "auth0|fixture-operator";
    let mut store = RevocationStore::new(database, Some(b"disposable-revocation-fixture-only"));
    let result = verify_claims(&mut store, subject, now).await;
    store.close().await;
    result
}

/// Require the inclusive cutoff, expiry cleanup and subject-specific lookup.
async fn verify_claims(
    store: &mut RevocationStore,
    subject: &str,
    now: i64,
) -> Result<(), WatermarkError> {
    let cases = [
        (subject, 0.0, true),
        (subject, 1_799_999_999.999, true),
        (subject, 1_800_000_000.0, true),
        (subject, 1_800_000_000.001, false),
        ("auth0|unrelated-fixture", 0.0, false),
        ("auth0|expired-fixture", 0.0, false),
    ];
    // reject a wrong decision without storing the raw subject in diagnostics
    for (subject, issued_at, expected) in cases {
        if token_is_revoked(store, subject, issued_at, now, RevocationScope::Standalone).await?
            != expected
        {
            return Err(WatermarkError::Verification);
        }
    }
    Ok(())
}
