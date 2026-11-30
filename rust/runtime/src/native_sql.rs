//! Physical enrollment authentication and policy transactions for native routes.

use super::{
    native_http::ConfigPorts,
    postgres::{Lease, Pool, ReadinessDatabase},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use bytes::BytesMut;
use ferry_application::{
    api::authenticated_enrollment_revoke_route::AuthenticatedEnrollmentAdmission,
    http::{
        native_access::{
            AuthorizedNativeAccess, NativeAuthenticationResult, revoke::NativeRevokeEffectFailure,
        },
        native_authentication_service::{
            DiscoveredNativeEnrollment, NativeAuthenticationServiceEffects, NativeCredentialDigest,
            NativeCredentialMatch, authenticate_native_enrollment,
            retire_conflicting_native_service_matches, verify_unique_native_service_match,
        },
        native_config_service_reads::{NativeConfigClock, NativeConfigServiceReadEffects},
        native_config_task_receipt::{
            NativeConfigOwnedTask, NativeConfigTaskOwner, StartedNativeConfigReceipt,
            issue_native_config_read,
        },
        native_enrollment_crypto::{NativeEnrollmentCryptoAdapter, NativeEnrollmentHmacSha256},
        native_policy_service_adapter::{
            CommittedNativeBootstrapPolicy, CommittedNativeStatusResponse,
            NativePolicyEnrollmentRow, read_authorized_native_bootstrap_policy,
            read_authorized_native_status,
        },
        native_policy_status::NativePolicyStatusHandlerFailure,
        native_revoke_service_adapter::{
            CommittedNativeRevokeResponse, revoke_authenticated_enrollment,
        },
        native_terminal_config_loader::{
            CurrentNativeTerminalConfigQuery, LoadedNativeTerminalConfig,
            NativeTerminalConfigInstant, NativeTerminalConfigLoadPolicy,
            NativeTerminalConfigReader, StoredNativeTerminalConfigGeneration,
            StoredNativeTerminalConfigRow, load_current_native_terminal_config,
        },
    },
    native_checkin_policy::AutomaticCheckinNativeScope,
    persistence::{
        authenticated_enrollment_account::{
            AUTHENTICATED_ENROLLMENT_ACCOUNT_LOCK_SQL,
            AUTHENTICATED_ENROLLMENT_DISABLE_PROFILE_SQL, AuthenticatedEnrollmentAccountDatabase,
            AuthenticatedEnrollmentExpiryChanges, AuthenticatedEnrollmentHealth,
            AuthenticatedEnrollmentPlatform, AuthenticatedEnrollmentProfile,
            LockedAuthenticatedEnrollment,
        },
        automatic_enrollment_cleanup::{
            EnrollmentCleanupCandidateOrder, EnrollmentCleanupDateMilliseconds as Millis,
        },
        native_enrollment_admission::NativeEnrollmentPlatform,
        native_enrollment_conflict::NativeEnrollmentConflictDatabase,
        native_enrollment_create::{
            IssuedNativeEnrollmentCredential, NativeEnrollmentCreateReadiness,
            NativeEnrollmentCreateRecord, NativeEnrollmentCredentialIssueError,
        },
        native_enrollment_create_service::{
            NativeEnrollmentCreateServiceDatabase, NativeEnrollmentCreateServiceIssuer,
            NativeEnrollmentCreateServiceRow,
        },
        native_enrollment_expiry::EnrollmentExpiryUpdate,
        native_enrollment_health_ack::{
            NativeEnrollmentHealthChanges, NativeEnrollmentRotationAcknowledgement,
        },
        native_enrollment_health_ack_service::{
            NativeEnrollmentHealthAckRow, NativeEnrollmentHealthAckServiceDatabase,
        },
        native_enrollment_revocation::{
            LockedNativeEnrollment, LockedNativePolicyGeneration,
            NativeEnrollmentRevocationChanges, NativeEnrollmentRevocationDatabase,
            NativePolicyGeneration,
        },
        native_enrollment_rotate::{
            NativeEnrollmentRotationChanges, NativeEnrollmentRotationReadiness,
        },
        native_enrollment_rotate_service::{
            NativeEnrollmentRotationCredentialIssueError, NativeEnrollmentRotationCredentialIssuer,
            NativeEnrollmentRotationIssuedCredential, NativeEnrollmentRotationRow,
            NativeEnrollmentRotationServiceDatabase,
        },
        native_enrollment_sql::{
            ADVANCE_AUTOMATIC_POLICY_GENERATION_SQL, FIND_CREDENTIAL_MATCHES_SQL,
            LOCK_AUTH_ENROLLMENT_SQL, LOCK_SUBJECT_CONFLICT_ENROLLMENTS_SQL,
            OBSERVE_ENROLLMENT_EXPIRY_SQL, REVOKE_ENROLLMENT_SQL,
        },
        native_subject_policy_transaction::{
            NativeManagedPolicyDatabase, NativePolicyFlagFacts, NativePolicyProfileFacts,
            NativeSubjectEnrollmentIdentity, NativeSubjectPolicyDatabase,
        },
        native_terminal_config_read_sql::SELECT_CURRENT_NATIVE_TERMINAL_CONFIG_SQL,
        native_unique_enrollment_authentication::UniqueNativeEnrollmentRow,
    },
};
use ring::{
    hmac,
    rand::{SecureRandom, SystemRandom},
};
use std::{
    fmt::Write,
    future::Future,
    io,
    marker::PhantomData,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    runtime::Handle,
    sync::Semaphore,
    time::{Instant, timeout_at},
};
use tokio_postgres::{
    Row,
    types::{FromSql, IsNull, ToSql, Type, to_sql_checked},
};

#[path = "native_candidate_sql.rs"]
mod candidate;
#[path = "native_retention_sql.rs"]
mod retention;
pub(super) use retention::CleanupDatabase;

const OPERATION_LIMIT: Duration = Duration::from_secs(4);
const PARENT: &str = "leaderboards";
const AUTOMATIC: &str = "automaticLeaderboardCheckins";
const FIND_FLAG: &str = r#"SELECT "enabled","killSwitch","serverPolicyGeneration" FROM "FeatureFlags" WHERE "name"=$1 FOR UPDATE"#;
const ENSURE_FLAG: &str = r#"INSERT INTO "FeatureFlags" ("name","enabled","killSwitch","serverPolicyGeneration","createdAt","updatedAt") VALUES ($1,FALSE,FALSE,0,$2,$2) ON CONFLICT ("name") DO NOTHING"#;
const ALLOWLIST: &str = r#"SELECT 1 FROM "FeatureFlagAllowlists" WHERE "name"=$1 AND "subject"=$2"#;
const PROFILE: &str = r#"SELECT "optedOut","automaticCheckinsEnabled" FROM "LeaderboardProfiles" WHERE "subject"=$1 FOR UPDATE"#;
const LOCK_STATUS_ROW: &str = r#"SELECT "enrollmentId","subject","health","detectorEnabled","revokedAt","tokenExpiresAt","expiryObservedAt","scopes" FROM "LeaderboardAutomaticEnrollments" WHERE "subject"=$1 AND "enrollmentId"=$2 ORDER BY "enrollmentId" ASC FOR UPDATE"#;

const LOCK_REVOKE_ROW: &str = r#"SELECT "enrollmentId","revokedAt" FROM "LeaderboardAutomaticEnrollments" WHERE "subject"=$1 AND "enrollmentId"=$2 ORDER BY "enrollmentId" ASC FOR UPDATE"#;

#[derive(Clone)]
pub(super) struct Database {
    pool: Arc<Pool>,
    pepper: Arc<str>,
    config_slots: Arc<Semaphore>,
}

impl Database {
    /// bind only the configured dedicated native pepper to this database owner
    pub(super) fn new(database: &ReadinessDatabase, pepper: String) -> io::Result<Self> {
        NativeEnrollmentCryptoAdapter::new(Some(&pepper), RingHmac)
            .map_err(|_| io::Error::other("invalid native credential configuration"))?;
        // never retain an unbounded secret in worker state
        if pepper.len() > 16_384 {
            return Err(io::Error::other("invalid native credential configuration"));
        }
        Ok(Self {
            pool: Arc::new(database.pool(4)),
            pepper: Arc::from(pepper),
            config_slots: Arc::new(Semaphore::new(32)),
        })
    }

    /// retire reused SQL sessions after the enclosing HTTP drain
    pub(super) async fn close(&self) {
        self.pool.close().await;
    }

    /// execute only the closed bearer authentication pipeline
    pub(super) async fn authenticate(
        &self,
        scope: AutomaticCheckinNativeScope,
        bearer: &str,
    ) -> NativeAuthenticationResult {
        authenticate_native_enrollment(bearer, scope, &mut self.clone()).await
    }

    /// read status through the same managed transaction and lock ordering as authentication
    pub(super) async fn status(
        &self,
        authorization: AuthorizedNativeAccess,
    ) -> Result<CommittedNativeStatusResponse, NativePolicyStatusHandlerFailure> {
        let database = self.clone();
        let runtime = Handle::current();
        tokio::task::spawn_blocking(move || {
            let now = current_time().map_err(|_| NativePolicyStatusHandlerFailure::Unavailable)?;
            read_authorized_native_status(
                &mut Transaction::<NativePolicyEnrollmentRow>::new(database.pool, runtime),
                authorization,
                now,
            )
        })
        .await
        .unwrap_or(Err(NativePolicyStatusHandlerFailure::Unavailable))
    }

    /// revoke only the authenticated enrollment in a committed policy transaction
    pub(super) async fn revoke(
        &self,
        authorization: AuthorizedNativeAccess,
    ) -> Result<CommittedNativeRevokeResponse, NativeRevokeEffectFailure> {
        let pool = Arc::clone(&self.pool);
        let runtime = Handle::current();
        tokio::task::spawn_blocking(move || {
            let now = current_time().map_err(|_| NativeRevokeEffectFailure::Unavailable)?;
            revoke_authenticated_enrollment(
                &mut Transaction::<LockedNativeEnrollment>::new(pool, runtime),
                authorization,
                now,
            )
        })
        .await
        .unwrap_or(Err(NativeRevokeEffectFailure::Unavailable))
    }

    /// create one request-local account-management transaction owner
    pub(super) fn enrollment_account_database(
        &self,
    ) -> impl AuthenticatedEnrollmentAccountDatabase<Error = PgError> {
        Transaction::<LockedAuthenticatedEnrollment>::new(Arc::clone(&self.pool), Handle::current())
    }

    /// create one request-local subject-owned revocation transaction owner
    pub(super) fn enrollment_revoke_database(
        &self,
    ) -> impl NativeEnrollmentRevocationDatabase<Error = PgError> {
        Transaction::<LockedNativeEnrollment>::new(Arc::clone(&self.pool), Handle::current())
    }

    /// create one request-local enrollment creation transaction owner
    pub(super) fn enrollment_create_database(
        &self,
    ) -> impl NativeEnrollmentCreateServiceDatabase<Error = PgError> {
        Transaction::<NativeEnrollmentCreateServiceRow>::new(
            Arc::clone(&self.pool),
            Handle::current(),
        )
    }

    /// create one request-local enrollment health and acknowledgement owner
    pub(super) fn enrollment_health_database(
        &self,
    ) -> impl NativeEnrollmentHealthAckServiceDatabase<Error = PgError> {
        Transaction::<NativeEnrollmentHealthAckRow>::new(Arc::clone(&self.pool), Handle::current())
    }

    /// create one request-local enrollment rotation transaction owner
    pub(super) fn enrollment_rotation_database(
        &self,
    ) -> impl NativeEnrollmentRotationServiceDatabase<Error = PgError> {
        Transaction::<NativeEnrollmentRotationRow>::new(Arc::clone(&self.pool), Handle::current())
    }

    /// create one durable terminal-configuration readiness owner
    pub(super) fn enrollment_readiness(&self) -> EnrollmentReadiness {
        EnrollmentReadiness {
            pool: Arc::clone(&self.pool),
            runtime: Handle::current(),
        }
    }

    /// create one secret-bearing credential issuer with no database authority
    pub(super) fn enrollment_issuer(&self) -> EnrollmentIssuer {
        EnrollmentIssuer {
            pepper: Arc::clone(&self.pepper),
        }
    }

    /// lend the already validated dedicated pepper only to issuance configuration validation
    pub(super) fn enrollment_pepper(&self) -> &str {
        &self.pepper
    }

    /// evaluate one subject-aware feature without opening a mutation transaction
    async fn subject_feature(&self, feature: &'static str, subject: &str) -> Result<bool, PgError> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = timeout_at(deadline, self.pool.checkout())
            .await
            .ok()
            .flatten()
            .ok_or(PgError::Unavailable)?;
        lease
            .bounded(
                deadline,
                lease.client().execute(
                    r#"INSERT INTO "FeatureFlags" ("name","enabled","killSwitch","serverPolicyGeneration","createdAt","updatedAt") VALUES ($1,FALSE,FALSE,0,NOW(),NOW()) ON CONFLICT ("name") DO NOTHING"#,
                    &[&feature],
                ),
            )
            .await
            .map_err(|_| PgError::Unavailable)?;
        let row = lease
            .bounded(
                deadline,
                lease.client().query_one(
                    r#"SELECT NOT "killSwitch" AND ("enabled" OR EXISTS (SELECT 1 FROM "FeatureFlagAllowlists" WHERE "name"=$1 AND "subject"=$2)) FROM "FeatureFlags" WHERE "name"=$1"#,
                    &[&feature, &subject],
                ),
            )
            .await
            .map_err(|_| PgError::Unavailable)?;
        self.pool.release(lease);
        get(&row, 0)
    }

    /// keep credential discovery bounded before opening a managed mutation transaction
    async fn discover(&self, digest: &str) -> Result<NativeCredentialMatch, PgError> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = timeout_at(deadline, self.pool.checkout())
            .await
            .ok()
            .flatten()
            .ok_or(PgError::Unavailable)?;
        let rows = lease
            .bounded(
                deadline,
                lease
                    .client()
                    .query(FIND_CREDENTIAL_MATCHES_SQL, &[&digest]),
            )
            .await
            .map_err(|_| PgError::Unavailable)?;
        self.pool.release(lease);
        // a duplicate digest must never authenticate either subject
        let mut matches = rows
            .iter()
            .map(|row| {
                Ok(DiscoveredNativeEnrollment {
                    enrollment_id: get::<Uuid>(row, 0)?.text(),
                    subject: get(row, 1)?,
                })
            })
            .collect::<Result<Vec<_>, PgError>>()?;
        Ok(match matches.len() {
            0 => NativeCredentialMatch::None,
            1 => NativeCredentialMatch::Unique(matches.pop().expect("one row")),
            2 => NativeCredentialMatch::Conflict(
                matches.try_into().map_err(|_| PgError::Projection)?,
            ),
            _ => return Err(PgError::Projection),
        })
    }
}

impl AuthenticatedEnrollmentAdmission for Database {
    type Error = PgError;

    /// evaluate the parent feature through its exact subject-aware policy
    async fn leaderboards_enabled<'effect>(
        &'effect mut self,
        subject: &'effect str,
    ) -> Result<bool, Self::Error> {
        self.subject_feature(PARENT, subject).await
    }

    /// evaluate the automatic feature independently after parent admission
    async fn automatic_checkins_enabled<'effect>(
        &'effect mut self,
        subject: &'effect str,
    ) -> Result<bool, Self::Error> {
        self.subject_feature(AUTOMATIC, subject).await
    }
}

impl NativeConfigTaskOwner for Database {
    type Error = PgError;

    /// admit bounded snapshot work independent of its request lifetime
    fn issue_native_config_task(&self, effect: NativeConfigOwnedTask) -> Result<(), PgError> {
        let slot = Arc::clone(&self.config_slots)
            .try_acquire_owned()
            .map_err(|_| PgError::Unavailable)?;
        tokio::task::spawn_blocking(move || {
            let _slot = slot;
            effect();
        });
        Ok(())
    }
}

impl NativeConfigServiceReadEffects for Database {
    type ImmutableConfig = LoadedNativeTerminalConfig;
    type Error = PgError;

    /// read the same millisecond clock the existing config contract uses
    async fn read_database_now(&self) -> Result<NativeConfigClock, PgError> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = timeout_at(deadline, self.pool.checkout())
            .await
            .ok()
            .flatten()
            .ok_or(PgError::Unavailable)?;
        let row = lease
            .bounded(
                deadline,
                lease.client().query_one(
                    r#"SELECT (EXTRACT(EPOCH FROM CURRENT_TIMESTAMP) * 1000)::bigint AS "nowMs""#,
                    &[],
                ),
            )
            .await
            .map_err(|_| PgError::Unavailable)?;
        self.pool.release(lease);
        NativeConfigClock::from_epoch_ms(get(&row, 0)?).ok_or(PgError::Projection)
    }

    /// load immutable row and authenticate its canonical geometry on an owned worker
    fn start_terminal_config(
        &self,
        clock: NativeConfigClock,
    ) -> Result<StartedNativeConfigReceipt<LoadedNativeTerminalConfig, PgError>, PgError> {
        let pool = Arc::clone(&self.pool);
        let runtime = Handle::current();
        issue_native_config_read(self, move || {
            let mut reader = ConfigReader { pool, runtime };
            load_current_native_terminal_config(
                &mut reader,
                NativeTerminalConfigInstant::new(clock.time().get()).ok_or(PgError::Projection)?,
                NativeTerminalConfigLoadPolicy::current().ok_or(PgError::Projection)?,
                &ConfigPorts,
            )
            .map_err(|_| PgError::Projection)
        })
    }

    /// commit the scoped bootstrap policy using that same database time
    fn start_bootstrap_policy(
        &self,
        authorization: AuthorizedNativeAccess,
        clock: NativeConfigClock,
    ) -> Result<StartedNativeConfigReceipt<CommittedNativeBootstrapPolicy, PgError>, PgError> {
        let pool = Arc::clone(&self.pool);
        let runtime = Handle::current();
        issue_native_config_read(self, move || {
            read_authorized_native_bootstrap_policy(
                &mut Transaction::<NativePolicyEnrollmentRow>::new(pool, runtime),
                authorization,
                clock.time(),
            )
            .map_err(|_| PgError::Unavailable)
        })
    }
}

struct ConfigReader {
    pool: Arc<Pool>,
    runtime: Handle,
}

impl NativeTerminalConfigReader for ConfigReader {
    type Error = PgError;

    /// read only the latest generation active at the request clock
    fn find_latest_active(
        &mut self,
        query: CurrentNativeTerminalConfigQuery,
    ) -> Result<Option<StoredNativeTerminalConfigRow>, PgError> {
        let now = timestamp(Millis::new(query.activated_at_lte.get()).ok_or(PgError::Projection)?)?;
        let row = tokio::task::block_in_place(|| {
            self.runtime.block_on(async {
                let deadline = Instant::now() + OPERATION_LIMIT;
                let lease = timeout_at(deadline, self.pool.checkout())
                    .await
                    .ok()
                    .flatten()
                    .ok_or(PgError::Unavailable)?;
                let row = lease
                    .bounded(
                        deadline,
                        lease
                            .client()
                            .query_opt(SELECT_CURRENT_NATIVE_TERMINAL_CONFIG_SQL, &[&now]),
                    )
                    .await
                    .map_err(|_| PgError::Unavailable)?;
                self.pool.release(lease);
                Ok(row)
            })
        })?;
        row.as_ref().map(config_row).transpose()
    }
}

/// verify durable terminal configuration before issuing enrollment credentials
pub(super) struct EnrollmentReadiness {
    pool: Arc<Pool>,
    runtime: Handle,
}

impl EnrollmentReadiness {
    /// load and authenticate the latest active durable configuration
    fn ready(&mut self, now: Millis) -> Result<(), PgError> {
        let mut reader = ConfigReader {
            pool: Arc::clone(&self.pool),
            runtime: self.runtime.clone(),
        };
        load_current_native_terminal_config(
            &mut reader,
            NativeTerminalConfigInstant::new(now.get()).ok_or(PgError::Projection)?,
            NativeTerminalConfigLoadPolicy::current().ok_or(PgError::Projection)?,
            &ConfigPorts,
        )
        .map(|_| ())
        .map_err(|_| PgError::Projection)
    }
}

impl NativeEnrollmentCreateReadiness for EnrollmentReadiness {
    type Error = PgError;

    /// require one canonical durable terminal configuration before creation
    fn ensure_config_ready(&mut self, now: Millis) -> Result<(), Self::Error> {
        self.ready(now)
    }
}

impl NativeEnrollmentRotationReadiness for EnrollmentReadiness {
    type Error = PgError;

    /// require one canonical durable terminal configuration before rotation
    fn ensure_rotation_ready(&mut self, now: Millis) -> Result<(), Self::Error> {
        self.ready(now)
    }
}

/// issue one-time credentials while retaining only the configured HMAC key
pub(super) struct EnrollmentIssuer {
    pepper: Arc<str>,
}

impl EnrollmentIssuer {
    /// generate one canonical bearer and its domain-separated persistence digest
    fn issue(&self) -> Result<(String, String), PgError> {
        let mut bytes = [0_u8; 32];
        SystemRandom::new()
            .fill(&mut bytes)
            .map_err(|_| PgError::Unavailable)?;
        let bearer = URL_SAFE_NO_PAD.encode(bytes);
        bytes.fill(0);
        let mut crypto = NativeEnrollmentCryptoAdapter::new(Some(&self.pepper), RingHmac)
            .map_err(|_| PgError::Unavailable)?;
        let digest = crypto
            .token_digest(&bearer)
            .map_err(|_| PgError::Unavailable)?;
        Ok((bearer, hex(digest.as_bytes())))
    }
}

impl NativeEnrollmentCreateServiceIssuer for EnrollmentIssuer {
    type Error = PgError;

    /// issue one response bearer and digest after locked creation admission
    fn issue_create_credential(
        &mut self,
    ) -> Result<IssuedNativeEnrollmentCredential, NativeEnrollmentCredentialIssueError<Self::Error>>
    {
        let (bearer, digest) = self
            .issue()
            .map_err(NativeEnrollmentCredentialIssueError::Driver)?;
        IssuedNativeEnrollmentCredential::new(bearer, digest)
            .ok_or(NativeEnrollmentCredentialIssueError::ConfigurationUnavailable)
    }
}

impl NativeEnrollmentRotationCredentialIssuer for EnrollmentIssuer {
    type Error = PgError;

    /// issue one response bearer and digest after locked rotation admission
    fn issue_rotation_credential(
        &mut self,
    ) -> Result<
        NativeEnrollmentRotationIssuedCredential,
        NativeEnrollmentRotationCredentialIssueError<Self::Error>,
    > {
        let (bearer, digest) = self
            .issue()
            .map_err(NativeEnrollmentRotationCredentialIssueError::Driver)?;
        NativeEnrollmentRotationIssuedCredential::new(bearer, digest)
            .ok_or(NativeEnrollmentRotationCredentialIssueError::ConfigurationUnavailable)
    }
}

/// decode the fixed stored configuration projection
fn config_row(row: &Row) -> Result<StoredNativeTerminalConfigRow, PgError> {
    /// convert PostgreSQL timestamps to the persisted millisecond contract
    fn instant(row: &Row, index: usize) -> Result<NativeTerminalConfigInstant, PgError> {
        NativeTerminalConfigInstant::new(time(get(row, index)?)?.get()).ok_or(PgError::Projection)
    }
    Ok(StoredNativeTerminalConfigRow {
        activated_at: instant(row, 0)?,
        config_generation: StoredNativeTerminalConfigGeneration::Decimal(
            get::<i64>(row, 1)?.to_string(),
        ),
        content_hash: get(row, 2)?,
        generated_at: instant(row, 3)?,
        region_json: get(row, 4)?,
        retain_until: instant(row, 5)?,
        schema_version: u32::try_from(get::<i32>(row, 6)?).map_err(|_| PgError::Projection)?,
    })
}

impl NativeAuthenticationServiceEffects for Database {
    type Error = PgError;

    /// HMAC only after the canonical opaque bearer check
    fn prepare_digest(
        &mut self,
        bearer: &str,
    ) -> Result<(NativeCredentialDigest, Millis), Self::Error> {
        let mut crypto = NativeEnrollmentCryptoAdapter::new(Some(&self.pepper), RingHmac)
            .map_err(|_| PgError::Unavailable)?;
        Ok((
            crypto
                .token_digest(bearer)
                .map_err(|_| PgError::Unavailable)?,
            current_time()?,
        ))
    }

    /// select the first two candidate rows using one bound digest
    async fn discover_digest(
        &mut self,
        digest: &NativeCredentialDigest,
        limit: u8,
    ) -> Result<NativeCredentialMatch, Self::Error> {
        if limit != 2 {
            return Err(PgError::Projection);
        }
        self.discover(&hex(digest.as_bytes())).await
    }

    /// verify the unique discovered identity under actual PostgreSQL row locks
    async fn verify_unique_match(
        &mut self,
        matched: DiscoveredNativeEnrollment,
        digest: &NativeCredentialDigest,
        scope: AutomaticCheckinNativeScope,
        now: Millis,
    ) -> Result<NativeAuthenticationResult, Self::Error> {
        let database = self.clone();
        let digest = NativeCredentialDigest::from_hmac(*digest.as_bytes());
        let runtime = Handle::current();
        tokio::task::spawn_blocking(move || {
            let mut crypto = NativeEnrollmentCryptoAdapter::new(Some(&database.pepper), RingHmac)
                .map_err(|_| PgError::Unavailable)?;
            Ok(verify_unique_native_service_match(
                &mut Transaction::<UniqueNativeEnrollmentRow>::new(database.pool, runtime),
                &mut crypto,
                matched,
                &digest,
                scope,
                now,
            ))
        })
        .await
        .map_err(|_| PgError::Unavailable)?
    }

    /// retire both ambiguous identities in one policy transaction
    async fn retire_conflicting_matches(
        &mut self,
        matches: [DiscoveredNativeEnrollment; 2],
        now: Millis,
    ) -> Result<NativePolicyGeneration, Self::Error> {
        let pool = Arc::clone(&self.pool);
        let runtime = Handle::current();
        tokio::task::spawn_blocking(move || {
            retire_conflicting_native_service_matches(
                &mut Transaction::<UniqueNativeEnrollmentRow>::new(pool, runtime),
                matches,
                now,
            )
            .map_err(|_| PgError::Unavailable)
        })
        .await
        .map_err(|_| PgError::Unavailable)?
    }
}

/// approved key operation leaves no temporary shared bearer storage
struct RingHmac;

impl NativeEnrollmentHmacSha256 for RingHmac {
    type Error = ();

    /// process exact domain-separated source bytes
    fn hmac_sha256(&mut self, key: &[u8], message_segments: &[&[u8]]) -> Result<[u8; 32], ()> {
        let key = hmac::Key::new(hmac::HMAC_SHA256, key);
        let mut hash = hmac::Context::with_key(&key);
        // preserve the contract's segment order without reserialization
        for segment in message_segments {
            hash.update(segment);
        }
        hash.sign().as_ref().try_into().map_err(|_| ())
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) enum PgError {
    Rollback,
    Projection,
    Unavailable,
}

struct Transaction<R> {
    pool: Arc<Pool>,
    runtime: Handle,
    lease: Option<Lease>,
    deadline: Instant,
    generation: Option<i64>,
    subject: Option<String>,
    presence: Option<candidate::HeldPresence>,
    terminals: Option<Arc<super::terminal_actor::TerminalActor>>,
    row: PhantomData<R>,
}

impl<R> Transaction<R> {
    /// construct inert transaction custody on the blocking executor
    fn new(pool: Arc<Pool>, runtime: Handle) -> Self {
        Self {
            pool,
            runtime,
            lease: None,
            deadline: Instant::now(),
            generation: None,
            subject: None,
            presence: None,
            terminals: None,
            row: PhantomData,
        }
    }

    /// bridge synchronous application ports onto the existing multithread runtime
    fn block_on<T>(&self, future: impl Future<Output = T>) -> T {
        tokio::task::block_in_place(|| self.runtime.block_on(future))
    }

    /// run one raw prepared statement while retaining SQLSTATE for safe retry classification
    fn query(&self, sql: &str, binds: &[&(dyn ToSql + Sync)]) -> Result<Vec<Row>, PgError> {
        let client = self.lease.as_ref().ok_or(PgError::Unavailable)?.client();
        self.block_on(async { timeout_at(self.deadline, client.query(sql, binds)).await })
            .map_err(|_| PgError::Unavailable)?
            .map_err(classify)
    }

    /// run a bounded scalar mutation inside the same transaction
    fn execute(&self, sql: &str, binds: &[&(dyn ToSql + Sync)]) -> Result<u64, PgError> {
        let client = self.lease.as_ref().ok_or(PgError::Unavailable)?.client();
        self.block_on(async { timeout_at(self.deadline, client.execute(sql, binds)).await })
            .map_err(|_| PgError::Unavailable)?
            .map_err(classify)
    }

    /// lock or create the requested exact global policy row
    fn flag(&self, name: &'static str) -> Result<(NativePolicyFlagFacts, i64), PgError> {
        let mut rows = self.query(FIND_FLAG, &[&name])?;
        // initial databases can lack one flag until its canonical defaults are needed
        if rows.is_empty() {
            self.execute(ENSURE_FLAG, &[&name, &SystemTime::now()])?;
            rows = self.query(FIND_FLAG, &[&name])?;
        }
        let row = rows.first().ok_or(PgError::Projection)?;
        Ok((
            NativePolicyFlagFacts {
                enabled: get(row, 0)?,
                kill_switch: get(row, 1)?,
            },
            get(row, 2)?,
        ))
    }

    /// retain the installed generation fact until the source validates it
    fn automatic(
        &mut self,
    ) -> Result<(NativePolicyFlagFacts, LockedNativePolicyGeneration), PgError> {
        let (facts, generation) = self.flag(AUTOMATIC)?;
        self.generation = Some(generation);
        let normalized = u64::try_from(generation)
            .ok()
            .and_then(NativePolicyGeneration::new);
        Ok((
            facts,
            normalized.map_or(
                LockedNativePolicyGeneration::Invalid,
                LockedNativePolicyGeneration::Safe,
            ),
        ))
    }

    /// read exact subject membership only after both global locks
    fn allowed(&self, flag: &'static str, subject: &str) -> Result<bool, PgError> {
        Ok(!self.query(ALLOWLIST, &[&flag, &subject])?.is_empty())
    }

    /// lock the existing profile without creating an identity
    fn profile(&self, subject: &str) -> Result<Option<NativePolicyProfileFacts>, PgError> {
        self.query(PROFILE, &[&subject])?
            .first()
            .map(|row| {
                Ok(NativePolicyProfileFacts {
                    opted_out: get(row, 0)?,
                    automatic_checkins_enabled: get(row, 1)?,
                })
            })
            .transpose()
    }

    /// fence the exact monotonic generation advance with the held predecessor
    fn bump(&mut self, generation: NativePolicyGeneration) -> Result<(), PgError> {
        let old = self.generation.ok_or(PgError::Projection)?;
        let value = generation.get() as i64;
        require_one(self.query(
            ADVANCE_AUTOMATIC_POLICY_GENERATION_SQL,
            &[&AUTOMATIC, &old, &value, &SystemTime::now()],
        )?)?;
        self.generation = Some(value);
        Ok(())
    }

    /// execute transaction control under the same retained server connection
    fn settle(&mut self, command: &'static str) -> Result<(), PgError> {
        let lease = self.lease.take().ok_or(PgError::Unavailable)?;
        self.block_on(async {
            timeout_at(self.deadline, lease.client().batch_execute(command)).await
        })
        .map_err(|_| PgError::Unavailable)?
        .map_err(classify)?;
        self.pool.release(lease);
        Ok(())
    }
}

impl<R> NativeManagedPolicyDatabase for Transaction<R> {
    type Error = PgError;

    /// start exactly one fresh managed attempt under a total bounded deadline
    fn begin(&mut self) -> Result<(), PgError> {
        if self.lease.is_some() {
            return Err(PgError::Projection);
        }
        self.generation = None;
        self.subject = None;
        self.presence = None;
        self.deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self
            .block_on(async { timeout_at(self.deadline, self.pool.checkout()).await })
            .ok()
            .flatten()
            .ok_or(PgError::Unavailable)?;
        self.block_on(async {
            timeout_at(self.deadline, lease.client().batch_execute("BEGIN")).await
        })
        .map_err(|_| PgError::Unavailable)?
        .map_err(classify)?;
        self.lease = Some(lease);
        Ok(())
    }

    /// a failed begin never leaves a reusable checked-out lease
    fn discard_failed_begin(&mut self) -> Result<(), PgError> {
        self.lease.take();
        Ok(())
    }

    /// allow publication only after a successful COMMIT
    fn commit(&mut self) -> Result<(), PgError> {
        self.settle("COMMIT")
    }

    /// discard ambiguous outcomes and never blindly replay them
    fn discard_failed_commit(&mut self) -> Result<(), PgError> {
        self.lease.take();
        Ok(())
    }

    /// discard callback writes before the installed retry policy considers a new attempt
    fn rollback(&mut self) -> Result<(), PgError> {
        self.settle("ROLLBACK")
    }

    /// retry only documented PostgreSQL rollback SQLSTATEs
    fn is_retryable_rollback(error: &PgError) -> bool {
        matches!(error, PgError::Rollback)
    }
}

trait Projection: NativeSubjectEnrollmentIdentity {
    const SQL: &'static str;
    fn project(row: &Row) -> Result<Self, PgError>
    where
        Self: Sized;
}

impl<R: Projection> NativeSubjectPolicyDatabase for Transaction<R> {
    type Enrollment = R;

    /// take the parent feature lock before every other policy lock
    fn lock_parent_flag(&mut self) -> Result<NativePolicyFlagFacts, PgError> {
        self.flag(PARENT).map(|flag| flag.0)
    }

    /// take the automatic lock second with deferred generation validation
    fn lock_automatic_flag(
        &mut self,
    ) -> Result<(NativePolicyFlagFacts, LockedNativePolicyGeneration), PgError> {
        self.automatic()
    }

    /// respect the parent allowlist while its flag is held
    fn read_parent_allowlist(&mut self, subject: &str) -> Result<bool, PgError> {
        self.allowed(PARENT, subject)
    }

    /// respect the child allowlist under both global locks
    fn read_automatic_allowlist(&mut self, subject: &str) -> Result<bool, PgError> {
        self.allowed(AUTOMATIC, subject)
    }

    /// take the optional subject lock after feature admission reads
    fn lock_profile(&mut self, subject: &str) -> Result<Option<NativePolicyProfileFacts>, PgError> {
        self.profile(subject)
    }

    /// lock only the identified row using one closed projection query
    fn lock_enrollment(
        &mut self,
        subject: &str,
        enrollment_id: &str,
        _order: EnrollmentCleanupCandidateOrder,
    ) -> Result<Option<R>, PgError> {
        self.query(R::SQL, &[&subject, &Uuid::parse(enrollment_id)?])?
            .first()
            .map(R::project)
            .transpose()
    }

    /// durably observe expiry once under the same locked credential
    fn mark_expiry(
        &mut self,
        subject: &str,
        enrollment_id: &str,
        update: EnrollmentExpiryUpdate,
    ) -> Result<(), PgError> {
        let at = timestamp(update.expiry_observed_at)?;
        require_one(self.query(
            OBSERVE_ENROLLMENT_EXPIRY_SQL,
            &[
                &subject,
                &Uuid::parse(enrollment_id)?,
                &at,
                &SystemTime::now(),
            ],
        )?)
    }

    /// update generation only while the exact automatic flag is locked
    fn advance_generation(&mut self, generation: NativePolicyGeneration) -> Result<(), PgError> {
        self.bump(generation)
    }
}

impl NativeEnrollmentConflictDatabase for Transaction<UniqueNativeEnrollmentRow> {
    type Error = PgError;

    /// conflict retirement owns one non-retried multi-subject transaction
    fn begin_transaction(&mut self) -> Result<(), PgError> {
        NativeManagedPolicyDatabase::begin(self)
    }

    /// lock the parent flag first for each sorted subject
    fn lock_parent_flag(&mut self, _subject: &str) -> Result<(), PgError> {
        self.flag(PARENT).map(|_| ())
    }

    /// retain one exact generation observation per subject
    fn lock_automatic_flag(
        &mut self,
        _subject: &str,
    ) -> Result<LockedNativePolicyGeneration, PgError> {
        self.automatic().map(|flag| flag.1)
    }

    /// read parent admission under the global policy locks
    fn read_parent_allowlist(&mut self, subject: &str) -> Result<bool, PgError> {
        self.allowed(PARENT, subject)
    }

    /// read automatic admission under the global policy locks
    fn read_automatic_allowlist(&mut self, subject: &str) -> Result<bool, PgError> {
        self.allowed(AUTOMATIC, subject)
    }

    /// observe whether the conflicting subject still has a profile
    fn lock_profile(&mut self, subject: &str) -> Result<bool, PgError> {
        Ok(self.profile(subject)?.is_some())
    }

    /// lock all rows for this subject in deterministic identity order
    fn lock_enrollments(
        &mut self,
        subject: &str,
        _order: EnrollmentCleanupCandidateOrder,
    ) -> Result<Vec<LockedNativeEnrollment>, PgError> {
        self.subject = Some(subject.to_owned());
        self.query(LOCK_SUBJECT_CONFLICT_ENROLLMENTS_SQL, &[&subject])?
            .iter()
            .map(|row| {
                Ok(LockedNativeEnrollment {
                    enrollment_id: get::<Uuid>(row, 0)?.text(),
                    revoked_at: optional_time(get(row, 1)?)?,
                })
            })
            .collect()
    }

    /// revoke only the row matched by the conflict owner
    fn update_enrollment(
        &mut self,
        enrollment_id: &str,
        changes: NativeEnrollmentRevocationChanges,
    ) -> Result<(), PgError> {
        let subject = self.subject.as_deref().ok_or(PgError::Projection)?;
        require_one(self.query(
            REVOKE_ENROLLMENT_SQL,
            &[
                &subject,
                &Uuid::parse(enrollment_id)?,
                &timestamp(changes.revoked_at)?,
                &SystemTime::now(),
            ],
        )?)
    }

    /// persist the next generation after successful revocation
    fn update_policy_generation(
        &mut self,
        subject: &str,
        generation: NativePolicyGeneration,
    ) -> Result<(), PgError> {
        if self.subject.as_deref() != Some(subject) {
            return Err(PgError::Projection);
        }
        self.bump(generation)
    }

    /// release only committed conflict results
    fn commit(&mut self) -> Result<(), PgError> {
        NativeManagedPolicyDatabase::commit(self)
    }

    /// roll back a failed multi-subject result before returning
    fn rollback(&mut self) -> Result<(), PgError> {
        NativeManagedPolicyDatabase::rollback(self)
    }
}

impl Projection for UniqueNativeEnrollmentRow {
    const SQL: &'static str = LOCK_AUTH_ENROLLMENT_SQL;

    /// decode all held credential fields before applying typed authorization
    fn project(row: &Row) -> Result<Self, PgError> {
        let platform = match get::<&str>(row, 10)? {
            "android" => NativeEnrollmentPlatform::Android,
            "ios" => NativeEnrollmentPlatform::Ios,
            _ => return Err(PgError::Projection),
        };
        Ok(Self {
            enrollment_id: get::<Uuid>(row, 0)?.text(),
            subject: get(row, 1)?,
            current_token_digest: get(row, 2)?,
            predecessor_token_digest: get(row, 3)?,
            predecessor_acknowledged_at: optional_time(get(row, 4)?)?,
            predecessor_valid_until: optional_time(get(row, 5)?)?,
            token_expires_at: time(get(row, 6)?)?,
            revoked_at: optional_time(get(row, 7)?)?,
            expiry_observed_at: optional_time(get(row, 8)?)?,
            scopes: scopes(get(row, 9)?)?,
            platform,
        })
    }
}

impl Projection for NativePolicyEnrollmentRow {
    const SQL: &'static str = LOCK_STATUS_ROW;

    /// decode only the lock-protected policy fields returned by the status query
    fn project(row: &Row) -> Result<Self, PgError> {
        Ok(Self {
            enrollment_id: get::<Uuid>(row, 0)?.text(),
            subject: get(row, 1)?,
            health_is_healthy: get::<&str>(row, 2)? == "healthy",
            detector_enabled: get(row, 3)?,
            revoked_at: optional_time(get(row, 4)?)?,
            token_expires_at: time(get(row, 5)?)?,
            expiry_observed_at: optional_time(get(row, 6)?)?,
            scopes: scopes(get(row, 7)?)?,
        })
    }
}

impl Projection for NativeEnrollmentHealthAckRow {
    const SQL: &'static str = r#"SELECT "enrollmentId","subject","detectorEnabled","health","installationNonceHash","platform","predecessorAcknowledgedAt",("predecessorTokenDigest" IS NOT NULL),"predecessorValidUntil","revokedAt","scopes","tokenExpiresAt","tokenRotatedAt","expiryObservedAt" FROM "LeaderboardAutomaticEnrollments" WHERE "subject"=$1 AND "enrollmentId"=$2 ORDER BY "enrollmentId" FOR UPDATE"#;

    /// decode only fields consumed by health and acknowledgement transitions
    fn project(row: &Row) -> Result<Self, PgError> {
        let health = match get::<&str>(row, 3)? {
            "degraded" => AuthenticatedEnrollmentHealth::Degraded,
            "disabled" => AuthenticatedEnrollmentHealth::Disabled,
            "healthy" => AuthenticatedEnrollmentHealth::Healthy,
            "pending" => AuthenticatedEnrollmentHealth::Pending,
            _ => return Err(PgError::Projection),
        };
        let platform = match get::<&str>(row, 5)? {
            "android" => ferry_application::contract::generated_native_checkin_policy::AutomaticEnrollmentPlatform::Android,
            "ios" => ferry_application::contract::generated_native_checkin_policy::AutomaticEnrollmentPlatform::Ios,
            _ => return Err(PgError::Projection),
        };
        Ok(Self {
            detector_enabled: get(row, 2)?,
            enrollment_id: get::<Uuid>(row, 0)?.text(),
            expiry_observed_at: optional_time(get(row, 13)?)?,
            health,
            installation_nonce_hash: get(row, 4)?,
            platform,
            predecessor_acknowledged_at: optional_time(get(row, 6)?)?,
            predecessor_token_digest_present: get(row, 7)?,
            predecessor_valid_until: optional_time(get(row, 8)?)?,
            revoked_at: optional_time(get(row, 9)?)?,
            scopes: scopes(get(row, 10)?)?,
            subject: get(row, 1)?,
            token_expires_at: time(get(row, 11)?)?,
            token_rotated_at: optional_time(get(row, 12)?)?,
        })
    }
}

impl Projection for NativeEnrollmentRotationRow {
    const SQL: &'static str = r#"SELECT "enrollmentId","subject","currentTokenDigest","expiryObservedAt","installationNonceHash","predecessorAcknowledgedAt","predecessorTokenDigest","predecessorValidUntil","revokedAt","tokenExpiresAt" FROM "LeaderboardAutomaticEnrollments" WHERE "subject"=$1 AND "enrollmentId"=$2 ORDER BY "enrollmentId" FOR UPDATE"#;

    /// decode only fields consumed by credential rotation transitions
    fn project(row: &Row) -> Result<Self, PgError> {
        Ok(Self {
            current_token_digest: get(row, 2)?,
            enrollment_id: get::<Uuid>(row, 0)?.text(),
            expiry_observed_at: optional_time(get(row, 3)?)?,
            installation_nonce_hash: get(row, 4)?,
            predecessor_acknowledged_at: optional_time(get(row, 5)?)?,
            predecessor_token_digest: get(row, 6)?,
            predecessor_valid_until: optional_time(get(row, 7)?)?,
            revoked_at: optional_time(get(row, 8)?)?,
            subject: get(row, 1)?,
            token_expires_at: time(get(row, 9)?)?,
        })
    }
}

impl AuthenticatedEnrollmentAccountDatabase for Transaction<LockedAuthenticatedEnrollment> {
    /// lock or create the parent feature row before every subject row
    fn lock_parent_flag(&mut self) -> Result<(), PgError> {
        self.flag(PARENT).map(|_| ())
    }

    /// lock the automatic feature row and retain its validated generation
    fn lock_automatic_flag(&mut self) -> Result<LockedNativePolicyGeneration, PgError> {
        self.automatic().map(|flag| flag.1)
    }

    /// read exact parent allowlist membership under both feature locks
    fn read_parent_allowlist(&mut self, subject: &str) -> Result<bool, PgError> {
        self.allowed(PARENT, subject)
    }

    /// read exact child allowlist membership after the parent lookup
    fn read_automatic_allowlist(&mut self, subject: &str) -> Result<bool, PgError> {
        self.allowed(AUTOMATIC, subject)
    }

    /// lock only an existing profile without allocating an account
    fn lock_profile(
        &mut self,
        subject: &str,
    ) -> Result<Option<AuthenticatedEnrollmentProfile>, PgError> {
        self.profile(subject).map(|profile| {
            profile.map(|profile| AuthenticatedEnrollmentProfile {
                automatic_checkins_enabled: profile.automatic_checkins_enabled,
            })
        })
    }

    /// lock and project every subject-owned enrollment in canonical order
    fn lock_enrollments(
        &mut self,
        subject: &str,
        _order: EnrollmentCleanupCandidateOrder,
    ) -> Result<Vec<LockedAuthenticatedEnrollment>, PgError> {
        self.subject = Some(subject.to_owned());
        self.query(AUTHENTICATED_ENROLLMENT_ACCOUNT_LOCK_SQL, &[&subject])?
            .iter()
            .map(|row| {
                let health = match get::<&str>(row, 5)? {
                    "degraded" => AuthenticatedEnrollmentHealth::Degraded,
                    "disabled" => AuthenticatedEnrollmentHealth::Disabled,
                    "healthy" => AuthenticatedEnrollmentHealth::Healthy,
                    "pending" => AuthenticatedEnrollmentHealth::Pending,
                    _ => return Err(PgError::Projection),
                };
                let platform = match get::<&str>(row, 8)? {
                    "android" => AuthenticatedEnrollmentPlatform::Android,
                    "ios" => AuthenticatedEnrollmentPlatform::Ios,
                    _ => return Err(PgError::Projection),
                };
                Ok(LockedAuthenticatedEnrollment {
                    detector_enabled: get(row, 2)?,
                    enrollment_id: get::<Uuid>(row, 3)?.text(),
                    expiry_observed_at: optional_time(get(row, 4)?)?,
                    health,
                    platform,
                    revoked_at: optional_time(get(row, 12)?)?,
                    subject: get(row, 14)?,
                    token_expires_at: time(get(row, 15)?)?,
                })
            })
            .collect()
    }

    /// persist one first expiry observation on the exact held row
    fn observe_expiry(
        &mut self,
        enrollment_id: &str,
        changes: AuthenticatedEnrollmentExpiryChanges,
    ) -> Result<(), PgError> {
        if changes.detector_enabled
            || changes.health != ferry_application::persistence::native_enrollment_revocation::NativeEnrollmentHealth::Disabled
        {
            return Err(PgError::Projection);
        }
        let subject = self.subject.as_deref().ok_or(PgError::Projection)?;
        require_one(self.query(
            OBSERVE_ENROLLMENT_EXPIRY_SQL,
            &[
                &subject,
                &Uuid::parse(enrollment_id)?,
                &timestamp(changes.expiry_observed_at)?,
                &SystemTime::now(),
            ],
        )?)
    }

    /// disable only the already locked subject profile preference
    fn disable_profile(&mut self, subject: &str) -> Result<(), PgError> {
        require_one(self.query(
            AUTHENTICATED_ENROLLMENT_DISABLE_PROFILE_SQL,
            &[&subject, &SystemTime::now()],
        )?)
    }

    /// revoke only one active enrollment from the held subject set
    fn revoke_enrollment(
        &mut self,
        enrollment_id: &str,
        changes: NativeEnrollmentRevocationChanges,
    ) -> Result<(), PgError> {
        let subject = self.subject.as_deref().ok_or(PgError::Projection)?;
        require_one(self.query(
            REVOKE_ENROLLMENT_SQL,
            &[
                &subject,
                &Uuid::parse(enrollment_id)?,
                &timestamp(changes.revoked_at)?,
                &SystemTime::now(),
            ],
        )?)
    }

    /// advance only the automatic generation held by this transaction
    fn advance_generation(&mut self, generation: NativePolicyGeneration) -> Result<(), PgError> {
        self.bump(generation)
    }
}

impl NativeEnrollmentCreateServiceDatabase for Transaction<NativeEnrollmentCreateServiceRow> {
    /// lock or create the parent feature row before creation effects
    fn lock_create_parent_flag(&mut self) -> Result<NativePolicyFlagFacts, PgError> {
        self.flag(PARENT).map(|flag| flag.0)
    }

    /// lock the automatic feature and retain its generation
    fn lock_create_automatic_flag(
        &mut self,
    ) -> Result<(NativePolicyFlagFacts, LockedNativePolicyGeneration), PgError> {
        self.automatic()
    }

    /// read exact parent allowlist membership under both feature locks
    fn read_create_parent_allowlist(&mut self, subject: &str) -> Result<bool, PgError> {
        self.allowed(PARENT, subject)
    }

    /// read exact automatic allowlist membership after the parent lookup
    fn read_create_automatic_allowlist(&mut self, subject: &str) -> Result<bool, PgError> {
        self.allowed(AUTOMATIC, subject)
    }

    /// create the default profile if absent and lock its policy facts
    fn lock_or_create_profile(
        &mut self,
        subject: &str,
    ) -> Result<Option<NativePolicyProfileFacts>, PgError> {
        self.execute(
            r#"INSERT INTO "LeaderboardProfiles" ("subject","automaticCheckinsEnabled","displayName","notificationsEnabled","optedOut","supporterBadgePreferenceSet","supporterBadgeVisible","useFullName","verboseNotificationsEnabled","createdAt","updatedAt") VALUES ($1,FALSE,'',TRUE,FALSE,FALSE,TRUE,FALSE,FALSE,NOW(),NOW()) ON CONFLICT ("subject") DO NOTHING"#,
            &[&subject],
        )?;
        self.profile(subject)
    }

    /// lock every subject enrollment in canonical identity order
    fn lock_create_enrollments(
        &mut self,
        subject: &str,
        _order: EnrollmentCleanupCandidateOrder,
    ) -> Result<Vec<NativeEnrollmentCreateServiceRow>, PgError> {
        self.subject = Some(subject.to_owned());
        self.query(
            r#"SELECT "enrollmentId","installationNonceHash","revokedAt","subject" FROM "LeaderboardAutomaticEnrollments" WHERE "subject"=$1 ORDER BY "enrollmentId" FOR UPDATE"#,
            &[&subject],
        )?
        .iter()
        .map(|row| {
            NativeEnrollmentCreateServiceRow::new(
                get::<Uuid>(row, 0)?.text(),
                get(row, 1)?,
                optional_time(get(row, 2)?)?,
                get(row, 3)?,
            )
            .ok_or(PgError::Projection)
        })
        .collect()
    }

    /// revoke only an exact row from the held subject enrollment set
    fn revoke_create_enrollment(
        &mut self,
        subject: &str,
        enrollment_id: &str,
        changes: NativeEnrollmentRevocationChanges,
    ) -> Result<(), PgError> {
        if self.subject.as_deref() != Some(subject) {
            return Err(PgError::Projection);
        }
        require_one(self.query(
            REVOKE_ENROLLMENT_SQL,
            &[
                &subject,
                &Uuid::parse(enrollment_id)?,
                &timestamp(changes.revoked_at)?,
                &SystemTime::now(),
            ],
        )?)
    }

    /// insert one privacy-minimal enrollment without receiving its bearer
    fn insert_create_enrollment(
        &mut self,
        record: NativeEnrollmentCreateRecord<'_>,
    ) -> Result<String, PgError> {
        if self.subject.as_deref() != Some(record.subject) {
            return Err(PgError::Projection);
        }
        let enrollment_id = Uuid::random()?;
        let scopes = record
            .scopes
            .iter()
            .map(|scope| scope.as_str())
            .collect::<Vec<_>>();
        let expiry_observed_at = record.expiry_observed_at.map(timestamp).transpose()?;
        let predecessor_acknowledged_at = record
            .predecessor_acknowledged_at
            .map(timestamp)
            .transpose()?;
        let predecessor_valid_until = record.predecessor_valid_until.map(timestamp).transpose()?;
        let revoked_at = record.revoked_at.map(timestamp).transpose()?;
        let token_rotated_at = record.token_rotated_at.map(timestamp).transpose()?;
        let rows = self.query(
            r#"INSERT INTO "LeaderboardAutomaticEnrollments" ("enrollmentId","subject","platform","capabilityVersion","installationNonceHash","currentTokenDigest","predecessorTokenDigest","scopes","detectorEnabled","health","healthUpdatedAt","tokenIssuedAt","tokenExpiresAt","tokenRotatedAt","predecessorValidUntil","predecessorAcknowledgedAt","revokedAt","expiryObservedAt","createdAt","updatedAt") VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,NOW(),NOW()) RETURNING "enrollmentId""#,
            &[
                &enrollment_id,
                &record.subject,
                &record.platform.as_str(),
                &i32::try_from(record.capability_version).map_err(|_| PgError::Projection)?,
                &record.installation_nonce_hash,
                &record.current_token_digest,
                &record.predecessor_token_digest,
                &scopes,
                &record.detector_enabled,
                &record.health.as_str(),
                &timestamp(record.health_updated_at)?,
                &timestamp(record.token_issued_at)?,
                &timestamp(record.token_expires_at)?,
                &token_rotated_at,
                &predecessor_valid_until,
                &predecessor_acknowledged_at,
                &revoked_at,
                &expiry_observed_at,
            ],
        )?;
        if rows.len() != 1 {
            return Err(PgError::Projection);
        }
        get::<Uuid>(&rows[0], 0).map(|id| id.text())
    }

    /// advance the automatic generation held by the creation transaction
    fn advance_create_generation(
        &mut self,
        generation: NativePolicyGeneration,
    ) -> Result<(), PgError> {
        self.bump(generation)
    }
}

impl NativeEnrollmentHealthAckServiceDatabase for Transaction<NativeEnrollmentHealthAckRow> {
    /// revoke only the exact health row held by this subject transaction
    fn revoke_health_ack_enrollment(
        &mut self,
        subject: &str,
        enrollment_id: &str,
        changes: NativeEnrollmentRevocationChanges,
    ) -> Result<(), PgError> {
        require_one(self.query(
            REVOKE_ENROLLMENT_SQL,
            &[
                &subject,
                &Uuid::parse(enrollment_id)?,
                &timestamp(changes.revoked_at)?,
                &SystemTime::now(),
            ],
        )?)
    }

    /// persist one accepted detector health observation on the held row
    fn update_health_ack_enrollment(
        &mut self,
        subject: &str,
        enrollment_id: &str,
        changes: NativeEnrollmentHealthChanges,
    ) -> Result<(), PgError> {
        require_one(self.query(
            r#"UPDATE "LeaderboardAutomaticEnrollments" SET "detectorEnabled"=$3,"health"=$4,"healthUpdatedAt"=$5,"updatedAt"=NOW() WHERE "subject"=$1 AND "enrollmentId"=$2 RETURNING "enrollmentId""#,
            &[
                &subject,
                &Uuid::parse(enrollment_id)?,
                &changes.detector_enabled,
                &changes.health.as_str(),
                &timestamp(changes.health_updated_at)?,
            ],
        )?)
    }

    /// end predecessor overlap on the first valid acknowledgement
    fn acknowledge_health_ack_rotation(
        &mut self,
        subject: &str,
        enrollment_id: &str,
        changes: NativeEnrollmentRotationAcknowledgement,
    ) -> Result<(), PgError> {
        require_one(self.query(
            r#"UPDATE "LeaderboardAutomaticEnrollments" SET "predecessorAcknowledgedAt"=$3,"predecessorValidUntil"=$4,"updatedAt"=NOW() WHERE "subject"=$1 AND "enrollmentId"=$2 AND "predecessorTokenDigest" IS NOT NULL RETURNING "enrollmentId""#,
            &[
                &subject,
                &Uuid::parse(enrollment_id)?,
                &timestamp(changes.predecessor_acknowledged_at)?,
                &timestamp(changes.predecessor_valid_until)?,
            ],
        )?)
    }
}

impl NativeEnrollmentRotationServiceDatabase for Transaction<NativeEnrollmentRotationRow> {
    /// revoke only the exact rotation row held by this subject transaction
    fn revoke_rotation_enrollment(
        &mut self,
        subject: &str,
        enrollment_id: &str,
        changes: NativeEnrollmentRevocationChanges,
    ) -> Result<(), PgError> {
        require_one(self.query(
            REVOKE_ENROLLMENT_SQL,
            &[
                &subject,
                &Uuid::parse(enrollment_id)?,
                &timestamp(changes.revoked_at)?,
                &SystemTime::now(),
            ],
        )?)
    }

    /// persist one admitted digest-only rotation on the exact held row
    fn update_rotation_enrollment(
        &mut self,
        subject: &str,
        enrollment_id: &str,
        changes: NativeEnrollmentRotationChanges<'_>,
    ) -> Result<(), PgError> {
        require_one(self.query(
            r#"UPDATE "LeaderboardAutomaticEnrollments" SET "currentTokenDigest"=$3,"predecessorTokenDigest"=$4,"tokenIssuedAt"=$5,"tokenExpiresAt"=$6,"tokenRotatedAt"=$7,"predecessorValidUntil"=$8,"predecessorAcknowledgedAt"=$9,"expiryObservedAt"=$10,"updatedAt"=NOW() WHERE "subject"=$1 AND "enrollmentId"=$2 RETURNING "enrollmentId""#,
            &[
                &subject,
                &Uuid::parse(enrollment_id)?,
                &changes.current_token_digest.as_str(),
                &changes.predecessor_token_digest.as_str(),
                &timestamp(changes.token_issued_at)?,
                &timestamp(changes.token_expires_at)?,
                &timestamp(changes.token_rotated_at)?,
                &timestamp(changes.predecessor_valid_until)?,
                &changes
                    .predecessor_acknowledged_at
                    .map(timestamp)
                    .transpose()?,
                &changes.expiry_observed_at.map(timestamp).transpose()?,
            ],
        )?)
    }
}

/// reject unknown opaque-token scopes instead of widening admission
fn scopes(raw: Vec<String>) -> Result<Vec<AutomaticCheckinNativeScope>, PgError> {
    raw.iter()
        .map(|scope| AutomaticCheckinNativeScope::parse(scope).ok_or(PgError::Projection))
        .collect()
}

/// retire unhealthy SQL connections and classify only confirmed rollback errors
fn classify(error: tokio_postgres::Error) -> PgError {
    match error.code().map(|state| state.code()) {
        Some("40001" | "40P01") => PgError::Rollback,
        _ => PgError::Unavailable,
    }
}

/// narrow all driver row errors to an opaque private projection failure
fn get<'a, T: FromSql<'a>>(row: &'a Row, index: usize) -> Result<T, PgError> {
    row.try_get(index).map_err(|_| PgError::Projection)
}

/// demand the exact effect row before returning success
fn require_one(rows: Vec<Row>) -> Result<(), PgError> {
    if rows.len() == 1 {
        Ok(())
    } else {
        Err(PgError::Projection)
    }
}

/// preserve authenticated time at installed Unix millisecond precision
fn current_time() -> Result<Millis, PgError> {
    time(SystemTime::now())
}

/// decode one future-facing database timestamp
fn time(time: SystemTime) -> Result<Millis, PgError> {
    let millis = time
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|time| i64::try_from(time.as_millis()).ok())
        .ok_or(PgError::Projection)?;
    Millis::new(millis).ok_or(PgError::Projection)
}

/// preserve null predecessor and revocation fields
fn optional_time(value: Option<SystemTime>) -> Result<Option<Millis>, PgError> {
    value.map(time).transpose()
}

/// bind the exact source time to PostgreSQL
fn timestamp(value: Millis) -> Result<SystemTime, PgError> {
    UNIX_EPOCH
        .checked_add(Duration::from_millis(
            u64::try_from(value.get()).map_err(|_| PgError::Projection)?,
        ))
        .ok_or(PgError::Projection)
}

/// encode exact digest bytes without exposing the source bearer
fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    // use fixed-width lowercase spelling for indexed lookup keys
    for byte in bytes {
        write!(out, "{byte:02x}").expect("write to String");
    }
    out
}

#[derive(Debug)]
pub(super) struct Uuid([u8; 16]);

type WireError = Box<dyn std::error::Error + Send + Sync>;

impl Uuid {
    /// generate one RFC 4122 version-four identifier from the system generator
    fn random() -> Result<Self, PgError> {
        let mut bytes = [0_u8; 16];
        SystemRandom::new()
            .fill(&mut bytes)
            .map_err(|_| PgError::Unavailable)?;
        bytes[6] = (bytes[6] & 0x0f) | 0x40;
        bytes[8] = (bytes[8] & 0x3f) | 0x80;
        Ok(Self(bytes))
    }

    /// decode a canonical hyphen-separated identifier to a typed binary binding
    pub(super) fn parse(value: &str) -> Result<Self, PgError> {
        let mut out = [0; 16];
        let mut nybbles = value.bytes().filter(|byte| *byte != b'-');
        // consume exactly two fixed-width hex digits per output byte
        for byte in &mut out {
            let high = nybbles
                .next()
                .map(char::from)
                .and_then(|v| v.to_digit(16))
                .ok_or(PgError::Projection)?;
            let low = nybbles
                .next()
                .map(char::from)
                .and_then(|v| v.to_digit(16))
                .ok_or(PgError::Projection)?;
            *byte = ((high << 4) | low) as u8;
        }
        let uuid = Self(out);
        if nybbles.next().is_none() && uuid.text() == value {
            Ok(uuid)
        } else {
            Err(PgError::Projection)
        }
    }

    /// restore the database's fixed identity spelling
    pub(super) fn text(&self) -> String {
        let raw = hex(&self.0);
        format!(
            "{}-{}-{}-{}-{}",
            &raw[..8],
            &raw[8..12],
            &raw[12..16],
            &raw[16..20],
            &raw[20..]
        )
    }
}

impl ToSql for Uuid {
    /// send the PostgreSQL UUID binary representation rather than arbitrary text
    fn to_sql(&self, _kind: &Type, out: &mut BytesMut) -> Result<IsNull, WireError> {
        out.extend_from_slice(&self.0);
        Ok(IsNull::No)
    }
    /// accept only the UUID scalar type
    fn accepts(kind: &Type) -> bool {
        *kind == Type::UUID
    }
    to_sql_checked!();
}

impl<'a> FromSql<'a> for Uuid {
    /// require the exact sixteen binary identity bytes
    fn from_sql(_kind: &Type, raw: &'a [u8]) -> Result<Self, WireError> {
        Ok(Self(raw.try_into()?))
    }
    /// accept only the UUID scalar type
    fn accepts(kind: &Type) -> bool {
        *kind == Type::UUID
    }
}

impl NativeEnrollmentRevocationDatabase for Transaction<LockedNativeEnrollment> {
    type Error = PgError;

    /// open the managed revoke attempt before acquiring policy locks
    fn begin_policy_transaction(&mut self) -> Result<(), PgError> {
        NativeManagedPolicyDatabase::begin(self)
    }

    /// establish the source's first global lock
    fn lock_parent_flag(&mut self) -> Result<(), PgError> {
        self.flag(PARENT).map(|_| ())
    }

    /// establish the second global lock without changing an invalid generation
    fn lock_automatic_flag(&mut self) -> Result<LockedNativePolicyGeneration, PgError> {
        self.automatic().map(|flag| flag.1)
    }

    /// read the parent's exact allowlist membership
    fn read_parent_allowlist(&mut self, subject: &str) -> Result<bool, PgError> {
        self.allowed(PARENT, subject)
    }

    /// read the automatic flag's exact allowlist membership
    fn read_automatic_allowlist(&mut self, subject: &str) -> Result<bool, PgError> {
        self.allowed(AUTOMATIC, subject)
    }

    /// lock only an existing authenticated profile
    fn lock_profile(&mut self, subject: &str) -> Result<bool, PgError> {
        Ok(self.profile(subject)?.is_some())
    }

    /// retain the row whose subject and id were both proved by authorization
    fn lock_enrollments(
        &mut self,
        subject: &str,
        enrollment_id: &str,
        _order: EnrollmentCleanupCandidateOrder,
    ) -> Result<Vec<LockedNativeEnrollment>, PgError> {
        self.subject = Some(subject.to_owned());
        self.query(LOCK_REVOKE_ROW, &[&subject, &Uuid::parse(enrollment_id)?])?
            .iter()
            .map(|row| {
                Ok(LockedNativeEnrollment {
                    enrollment_id: get::<Uuid>(row, 0)?.text(),
                    revoked_at: optional_time(get(row, 1)?)?,
                })
            })
            .collect()
    }

    /// return success only after updating the exact held first-revocation row
    fn update_enrollment(
        &mut self,
        enrollment_id: &str,
        changes: NativeEnrollmentRevocationChanges,
    ) -> Result<(), PgError> {
        let subject = self.subject.as_deref().ok_or(PgError::Projection)?;
        require_one(self.query(
            REVOKE_ENROLLMENT_SQL,
            &[
                &subject,
                &Uuid::parse(enrollment_id)?,
                &timestamp(changes.revoked_at)?,
                &SystemTime::now(),
            ],
        )?)
    }

    /// invalidate the relevant generation with the same transactional lock
    fn update_policy_generation(
        &mut self,
        generation: NativePolicyGeneration,
    ) -> Result<(), PgError> {
        self.bump(generation)
    }

    /// publish only a committed revoke outcome
    fn commit(&mut self) -> Result<(), PgError> {
        NativeManagedPolicyDatabase::commit(self)
    }

    /// discard a failed callback on its original transaction before retry
    fn rollback(&mut self) -> Result<(), PgError> {
        NativeManagedPolicyDatabase::rollback(self)
    }

    /// retry only an actual server-confirmed transaction rollback
    fn is_retryable_transaction_error(error: &PgError) -> bool {
        <Self as NativeManagedPolicyDatabase>::is_retryable_rollback(error)
    }
}
