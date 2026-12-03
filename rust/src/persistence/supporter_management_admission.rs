//! hold one atomic Supporter management admission without selecting a database or crypto runtime

use core::future::Future;
use std::{fmt, string::String};

/// preserve the source action identity
pub const SUPPORTER_MANAGEMENT_ACTION: &str = "revenuecat_management_url_v1";

/// preserve the source account limit
pub const SUPPORTER_MANAGEMENT_ACCOUNT_LIMIT: i32 = 4;

/// preserve the source ip limit
pub const SUPPORTER_MANAGEMENT_IP_LIMIT: i32 = 20;

/// preserve the source fixed window
pub const SUPPORTER_MANAGEMENT_WINDOW_MS: i64 = 60_000;

/// preserve the source hmac input namespace
pub const SUPPORTER_MANAGEMENT_IP_PURPOSE: &str = "supporter-management-ip-v1:";

/// preserve JavaScript Date TimeClip bounds
pub const SUPPORTER_MANAGEMENT_TIME_CLIP_MS: i64 = 8_640_000_000_000_000;

/// increment one principal only while its fixed-window count remains below the supplied limit
pub const UPSERT_SUPPORTER_MANAGEMENT_WINDOW_SQL: &str = concat!(
    "INSERT INTO \"ProviderActionWindows\" (",
    "\"action\", \"principalKind\", \"principalKey\", \"fixedWindowStart\", ",
    "\"count\", \"createdAt\", \"updatedAt\") ",
    "VALUES ($1, $2, $3, $4, 1, NOW(), NOW()) ",
    "ON CONFLICT (\"action\", \"principalKind\", \"principalKey\", ",
    "\"fixedWindowStart\") DO UPDATE SET ",
    "\"count\" = \"ProviderActionWindows\".\"count\" + 1, ",
    "\"updatedAt\" = NOW() ",
    "WHERE \"ProviderActionWindows\".\"count\" < $5 ",
    "RETURNING \"count\"",
);

/// identify one fixed-window principal
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SupporterManagementPrincipalKind {
    Account,
    Ip,
}

impl SupporterManagementPrincipalKind {
    /// return the exact persisted value
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Account => "account",
            Self::Ip => "ip",
        }
    }
}

/// bind one exact parameterized upsert
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SupporterManagementWindowParams<'a> {
    pub action: &'static str,
    pub principal_kind: SupporterManagementPrincipalKind,
    pub principal_key: &'a str,
    pub window_start_millis: i64,
    pub limit: i32,
}

/// retain the complete returned-row evidence
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SupporterManagementWindowResult {
    pub affected_rows: u64,
    pub returned_count: Option<i32>,
}

/// supply one held database transaction
///
/// after `begin` succeeds, the port owns one non-reusable transaction until `commit`, `rollback`,
/// or a corresponding failed-terminal discard completes. Dropping the admission future while a
/// database future is pending must quarantine or retire that transaction and connection; it must
/// never return unknown state to a pool or replay any statement automatically.
pub trait SupporterManagementAdmissionDatabase {
    type Error;

    /// begin one transaction
    fn begin(&mut self) -> impl Future<Output = Result<(), Self::Error>> + '_;

    /// discard failed begin state
    fn discard_failed_begin(&mut self) -> impl Future<Output = Result<(), Self::Error>> + '_;

    /// execute one exact upsert
    fn upsert_window<'a>(
        &'a mut self,
        sql: &'static str,
        params: SupporterManagementWindowParams<'a>,
    ) -> impl Future<Output = Result<SupporterManagementWindowResult, Self::Error>> + 'a;

    /// commit one admitted pair
    fn commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + '_;

    /// discard failed commit state
    fn discard_failed_commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + '_;

    /// roll back one pre-commit terminal
    fn rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + '_;

    /// discard failed rollback state
    fn discard_failed_rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + '_;
}

/// derive one hmac without exposing secret selection
pub trait SupporterManagementIpHasher {
    type Error;

    /// return lowercase sha256 hex
    fn hmac_sha256_hex(
        &mut self,
        secret: &SupporterManagementHmacSecret,
        message: &str,
    ) -> Result<String, Self::Error>;
}

/// supply the two source configuration values
pub trait SupporterManagementIpSecretSource {
    /// return the primary raw value without trimming
    fn supporter_action_hmac_secret(&mut self) -> Option<String>;

    /// return the fallback raw value without trimming
    fn auth0_server_secret(&mut self) -> Option<String>;
}

/// hold one selected secret without diagnostic exposure
pub struct SupporterManagementHmacSecret(String);

impl SupporterManagementHmacSecret {
    /// expose the secret only to the selected hasher
    pub fn expose_to_hasher(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for SupporterManagementHmacSecret {
    /// redact the entire selected value
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("SupporterManagementHmacSecret([redacted])")
    }
}

/// name one database phase
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SupporterManagementAdmissionPhase {
    AccountUpsert,
    IpUpsert,
}

/// reject locally impossible database evidence
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SupporterManagementAdmissionPolicyError {
    InvalidAccountPrincipal,
    InvalidClock,
    InvalidIpDigest,
    MissingIpSecret,
    InvalidUpsertResult {
        principal_kind: SupporterManagementPrincipalKind,
        affected_rows: u64,
        returned_count: Option<i32>,
        limit: i32,
    },
}

/// retain the original reason for rollback
#[derive(Debug, Eq, PartialEq)]
pub enum SupporterManagementRollbackCause<D, H> {
    Database {
        phase: SupporterManagementAdmissionPhase,
        source: D,
    },
    Hash(H),
    Policy(SupporterManagementAdmissionPolicyError),
    RateLimited(SupporterManagementPrincipalKind),
}

/// preserve certain denial and uncertain transaction outcomes separately
#[derive(Debug, Eq, PartialEq)]
pub enum SupporterManagementAdmissionError<D, H> {
    Begin {
        source: D,
        discard_failure: Option<D>,
    },
    Database {
        phase: SupporterManagementAdmissionPhase,
        source: D,
    },
    Hash(H),
    Policy(SupporterManagementAdmissionPolicyError),
    RateLimited {
        principal_kind: SupporterManagementPrincipalKind,
        retry_after_seconds: u8,
    },
    RollbackUnknown {
        cause: SupporterManagementRollbackCause<D, H>,
        source: D,
        discard_failure: Option<D>,
    },
    CommitUnknown {
        source: D,
        discard_failure: Option<D>,
    },
}

/// prove both increments committed
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SupporterManagementAdmission {
    window_start_millis: i64,
}

impl SupporterManagementAdmission {
    /// return the committed fixed window
    pub const fn window_start_millis(self) -> i64 {
        self.window_start_millis
    }
}

/// admit one account and ip pair atomically
pub async fn admit_supporter_management<D, S, H>(
    database: &mut D,
    secrets: &mut S,
    hasher: &mut H,
    customer_id: &str,
    ip: &str,
    now_millis: i64,
) -> Result<SupporterManagementAdmission, SupporterManagementAdmissionError<D::Error, H::Error>>
where
    D: SupporterManagementAdmissionDatabase,
    S: SupporterManagementIpSecretSource,
    H: SupporterManagementIpHasher,
{
    let window_start_millis =
        fixed_window_start(now_millis).map_err(SupporterManagementAdmissionError::Policy)?;
    let retry_after_seconds = retry_after_seconds(now_millis, window_start_millis);
    // enforce the existing uuid-backed model bound before opening a transaction
    if customer_id.is_empty() || customer_id.len() > 80 {
        return Err(SupporterManagementAdmissionError::Policy(
            SupporterManagementAdmissionPolicyError::InvalidAccountPrincipal,
        ));
    }
    // isolate failed begin state
    if let Err(source) = database.begin().await {
        let discard_failure = database.discard_failed_begin().await.err();
        return Err(SupporterManagementAdmissionError::Begin {
            source,
            discard_failure,
        });
    }
    let account = SupporterManagementWindowParams {
        action: SUPPORTER_MANAGEMENT_ACTION,
        principal_kind: SupporterManagementPrincipalKind::Account,
        principal_key: customer_id,
        window_start_millis,
        limit: SUPPORTER_MANAGEMENT_ACCOUNT_LIMIT,
    };
    let account_result = match database
        .upsert_window(UPSERT_SUPPORTER_MANAGEMENT_WINDOW_SQL, account)
        .await
    {
        Ok(result) => result,
        Err(source) => {
            return Err(rollback_failure(
                database,
                SupporterManagementRollbackCause::Database {
                    phase: SupporterManagementAdmissionPhase::AccountUpsert,
                    source,
                },
                retry_after_seconds,
            )
            .await);
        }
    };
    let account_allowed = match classify_upsert(
        SupporterManagementPrincipalKind::Account,
        SUPPORTER_MANAGEMENT_ACCOUNT_LIMIT,
        account_result,
    ) {
        Ok(allowed) => allowed,
        Err(source) => {
            return Err(rollback_failure(
                database,
                SupporterManagementRollbackCause::Policy(source),
                retry_after_seconds,
            )
            .await);
        }
    };
    // deny before hashing the ip
    if !account_allowed {
        return Err(rollback_failure(
            database,
            SupporterManagementRollbackCause::RateLimited(
                SupporterManagementPrincipalKind::Account,
            ),
            retry_after_seconds,
        )
        .await);
    }
    // preserve nullish fallback without trimming or empty-string fallback
    let selected_secret = match secrets.supporter_action_hmac_secret() {
        Some(value) => Some(value),
        None => secrets.auth0_server_secret(),
    };
    let Some(selected_secret) = selected_secret.filter(|value| !value.is_empty()) else {
        return Err(rollback_failure(
            database,
            SupporterManagementRollbackCause::Policy(
                SupporterManagementAdmissionPolicyError::MissingIpSecret,
            ),
            retry_after_seconds,
        )
        .await);
    };
    let secret = SupporterManagementHmacSecret(selected_secret);
    let mut message = String::with_capacity(SUPPORTER_MANAGEMENT_IP_PURPOSE.len() + ip.len());
    message.push_str(SUPPORTER_MANAGEMENT_IP_PURPOSE);
    message.push_str(ip);
    let digest = match hasher.hmac_sha256_hex(&secret, &message) {
        Ok(digest) => digest,
        Err(source) => {
            return Err(rollback_failure(
                database,
                SupporterManagementRollbackCause::Hash(source),
                retry_after_seconds,
            )
            .await);
        }
    };
    // require exact source digest shape
    if digest.len() != 64
        || !digest
            .bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f'))
    {
        return Err(rollback_failure(
            database,
            SupporterManagementRollbackCause::Policy(
                SupporterManagementAdmissionPolicyError::InvalidIpDigest,
            ),
            retry_after_seconds,
        )
        .await);
    }
    let mut principal = String::with_capacity(67);
    principal.push_str("v1:");
    principal.push_str(&digest);
    let ip_params = SupporterManagementWindowParams {
        action: SUPPORTER_MANAGEMENT_ACTION,
        principal_kind: SupporterManagementPrincipalKind::Ip,
        principal_key: &principal,
        window_start_millis,
        limit: SUPPORTER_MANAGEMENT_IP_LIMIT,
    };
    let ip_result = match database
        .upsert_window(UPSERT_SUPPORTER_MANAGEMENT_WINDOW_SQL, ip_params)
        .await
    {
        Ok(result) => result,
        Err(source) => {
            return Err(rollback_failure(
                database,
                SupporterManagementRollbackCause::Database {
                    phase: SupporterManagementAdmissionPhase::IpUpsert,
                    source,
                },
                retry_after_seconds,
            )
            .await);
        }
    };
    let ip_allowed = match classify_upsert(
        SupporterManagementPrincipalKind::Ip,
        SUPPORTER_MANAGEMENT_IP_LIMIT,
        ip_result,
    ) {
        Ok(allowed) => allowed,
        Err(source) => {
            return Err(rollback_failure(
                database,
                SupporterManagementRollbackCause::Policy(source),
                retry_after_seconds,
            )
            .await);
        }
    };
    // roll back both increments on ip denial
    if !ip_allowed {
        return Err(rollback_failure(
            database,
            SupporterManagementRollbackCause::RateLimited(SupporterManagementPrincipalKind::Ip),
            retry_after_seconds,
        )
        .await);
    }
    // never roll back an ambiguous commit
    if let Err(source) = database.commit().await {
        let discard_failure = database.discard_failed_commit().await.err();
        return Err(SupporterManagementAdmissionError::CommitUnknown {
            source,
            discard_failure,
        });
    }
    Ok(SupporterManagementAdmission {
        window_start_millis,
    })
}

/// classify exact returned-row cardinality
fn classify_upsert(
    principal_kind: SupporterManagementPrincipalKind,
    limit: i32,
    result: SupporterManagementWindowResult,
) -> Result<bool, SupporterManagementAdmissionPolicyError> {
    match (result.affected_rows, result.returned_count) {
        (0, None) => Ok(false),
        (1, Some(count)) if (1..=limit).contains(&count) => Ok(true),
        _ => Err(
            SupporterManagementAdmissionPolicyError::InvalidUpsertResult {
                principal_kind,
                affected_rows: result.affected_rows,
                returned_count: result.returned_count,
                limit,
            },
        ),
    }
}

/// calculate one source-equivalent fixed window
fn fixed_window_start(now_millis: i64) -> Result<i64, SupporterManagementAdmissionPolicyError> {
    // reject non-Date values
    if !(-SUPPORTER_MANAGEMENT_TIME_CLIP_MS..=SUPPORTER_MANAGEMENT_TIME_CLIP_MS)
        .contains(&now_millis)
    {
        return Err(SupporterManagementAdmissionPolicyError::InvalidClock);
    }
    Ok(now_millis.div_euclid(SUPPORTER_MANAGEMENT_WINDOW_MS) * SUPPORTER_MANAGEMENT_WINDOW_MS)
}

/// calculate the exact integer retry header
fn retry_after_seconds(now_millis: i64, window_start_millis: i64) -> u8 {
    let remaining = window_start_millis + SUPPORTER_MANAGEMENT_WINDOW_MS - now_millis;
    ((remaining + 999) / 1_000) as u8
}

/// settle one pre-commit failure
async fn rollback_failure<D, H>(
    database: &mut D,
    cause: SupporterManagementRollbackCause<D::Error, H>,
    retry_after_seconds: u8,
) -> SupporterManagementAdmissionError<D::Error, H>
where
    D: SupporterManagementAdmissionDatabase,
{
    // preserve rollback uncertainty
    if let Err(source) = database.rollback().await {
        let discard_failure = database.discard_failed_rollback().await.err();
        return SupporterManagementAdmissionError::RollbackUnknown {
            cause,
            source,
            discard_failure,
        };
    }
    match cause {
        SupporterManagementRollbackCause::Database { phase, source } => {
            SupporterManagementAdmissionError::Database { phase, source }
        }
        SupporterManagementRollbackCause::Hash(source) => {
            SupporterManagementAdmissionError::Hash(source)
        }
        SupporterManagementRollbackCause::Policy(source) => {
            SupporterManagementAdmissionError::Policy(source)
        }
        SupporterManagementRollbackCause::RateLimited(principal_kind) => {
            SupporterManagementAdmissionError::RateLimited {
                principal_kind,
                retry_after_seconds,
            }
        }
    }
}
