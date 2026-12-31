//! Bind authenticated account application owners to physical PostgreSQL sessions.

use super::{
    feature_auth::{AccountDeletionIdentityCapability, FeatureAuthFailure},
    postgres::{Lease, Pool, ReadinessDatabase},
};
use bytes::{BufMut, BytesMut};
use ferry_application::api::account_deletion_effects::{
    AccountDeletionTaskOwner, AccountDeletionTerminalSink,
};
use ferry_application::{
    api::{
        admin_force_sign_out_route::{AdminForceSignOutDatabase, AdminForceSignOutTransaction},
        supporter_management::{
            SupporterManagementEnvironment, SupporterManagementLifecycleState,
            SupporterManagementStore,
        },
        ticket_lookup_ids::{TicketLookupUrl, TicketLookupUrlParser},
        user_settings_application::UserSettingsApplicationOwner,
    },
    contract::generated_supporter::{
        SupporterAccessState, SupporterLifecycleState, SupporterPlanInterval, SupporterStore,
    },
    http::application_revocation::{
        RevocationIdentityEffects, RevocationReadEffects, RevocationScope, RevocationWatermark,
    },
    jobs::alert_metadata_normalization::{AlertMetadataJsonObject, AlertMetadataJsonValue},
    persistence::{
        account_deletion_service::{
            AccountDeletionBind, AccountDeletionCleanupCompletion, AccountDeletionComplete,
            AccountDeletionDatabase, AccountDeletionEnrollment, AccountDeletionError,
            AccountDeletionMode, AccountDeletionPolicyFlag, AccountDeletionTransaction,
        },
        account_deletion_supporter_sql::{
            AccountBillingCustomer, AccountBillingDetachBind, AccountBillingSubscription,
            AccountBillingWork, AccountDeletionSupporterSqlTransport,
        },
        admin_session_revocation_sql::subject_hash_key,
        keyed_find_or_create::KeyedReadScope,
        native_enrollment_sql::{
            NativeEnrollmentPostgresType, NativeEnrollmentSqlBind, NativeEnrollmentSqlPlan,
        },
        supporter_customer_admission::{
            SupporterAdmissionCustomer, SupporterCustomerAdmissionDatabase,
            SupporterCustomerAdmissionTransaction, SupporterCustomerCreateBind,
        },
        supporter_management_admission::{
            SupporterManagementAdmissionDatabase, SupporterManagementHmacSecret,
            SupporterManagementIpHasher, SupporterManagementIpSecretSource,
            SupporterManagementWindowParams, SupporterManagementWindowResult,
            UPSERT_SUPPORTER_MANAGEMENT_WINDOW_SQL,
        },
        supporter_management_read_sql::{
            SupporterManagementPreparedRead, SupporterManagementReadBind,
            SupporterManagementSubscriptionRow, SupporterManagementSubscriptionSqlTransport,
        },
        supporter_preference_application::{
            PreferenceUpdate, SUPPORTER_PREFERENCE_UPDATE_SQL, SupporterPreferenceReadWrite,
            SupporterPreferenceTransaction,
        },
        supporter_provider_action_window_cleanup_sql::DELETE_EXPIRED_SUPPORTER_PROVIDER_ACTION_WINDOWS,
        supporter_runtime_read::{
            AuthorityJson, AuthorityPolicy, RuntimeCustomer, RuntimeEntitlement,
            RuntimeSubscription, ScopedRead, SupporterRuntimeRead,
        },
        supporter_status_application::{
            BadgeProfile, CustomerAdmissionError, LatestEntitlement, SupporterStatusRead,
        },
        user_settings_sql::{
            UserSettingsCreateBind, UserSettingsSqlBind, UserSettingsSqlRow,
            UserSettingsSqlTimestamp, UserSettingsSqlTransport, UserSettingsUpdateStatement,
        },
        user_ticket_cache_sql::{UserTicketBind, UserTicketCacheSqlTransport, UserTicketSqlRow},
    },
};
use ring::{hmac, rand as ring_rand};
use serde::{
    Serialize,
    de::{Deserialize, Deserializer, MapAccess, SeqAccess, Visitor},
    ser::{SerializeMap, SerializeSeq, Serializer},
};
use std::{
    cmp::Ordering,
    fmt,
    future::Future,
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering as AtomicOrdering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{sync::oneshot, task::JoinSet, time::Instant};
use tokio_postgres::types::{FromSql, IsNull, ToSql, Type, to_sql_checked};

const OPERATION_LIMIT: Duration = Duration::from_millis(2_500);
const ROUTE_DATA: &str = include_str!("../../../shared/data/wsf-core.json");

/// Hide every driver and projection detail at the account application boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum DatabaseError {
    Driver,
    TicketWalletChanged,
    Projection,
    Unavailable,
}

impl From<tokio_postgres::Error> for DatabaseError {
    /// Collapse driver decoding failures without exposing account data.
    fn from(_error: tokio_postgres::Error) -> Self {
        Self::Projection
    }
}

/// Share bounded account pools and the one configured revocation identity key.
pub(super) struct Database {
    pool: Pool,
    revocation_key: Option<hmac::Key>,
    route_terminal_groups: Vec<Vec<String>>,
    deletion_operation_sequence: AtomicU64,
    deletion_latest_terminal: AtomicU64,
    tasks: Mutex<JoinSet<()>>,
    ticket_email_deletion: std::sync::OnceLock<(
        Arc<super::ticket_email::Runtime>,
        super::feature_auth::FeatureAuth,
    )>,
}

impl Database {
    /// Create inert account storage without issuing a query.
    pub(super) fn new(database: &ReadinessDatabase, revocation_secret: Option<&[u8]>) -> Arc<Self> {
        Arc::new(Self {
            pool: database.pool(12),
            revocation_key: revocation_secret
                .filter(|secret| !secret.is_empty())
                .map(|secret| hmac::Key::new(hmac::HMAC_SHA256, secret)),
            route_terminal_groups: route_terminal_groups(),
            deletion_operation_sequence: AtomicU64::new(0),
            deletion_latest_terminal: AtomicU64::new(0),
            tasks: Mutex::new(JoinSet::new()),
            ticket_email_deletion: std::sync::OnceLock::new(),
        })
    }

    /// install retained mail custody on the same account deletion owner
    pub(super) fn install_ticket_email_deletion(
        &self,
        runtime: Arc<super::ticket_email::Runtime>,
        auth: super::feature_auth::FeatureAuth,
    ) -> bool {
        self.ticket_email_deletion.set((runtime, auth)).is_ok()
    }

    /// Create one request-local settings owner with retained write custody.
    pub(super) fn user_owner(self: &Arc<Self>) -> AccountOwner {
        AccountOwner(Arc::clone(self))
    }

    /// Create one independently mutable supporter read transport.
    pub(super) fn supporter_transport(self: &Arc<Self>) -> SupporterTransport {
        SupporterTransport(Arc::clone(self))
    }

    /// Create one empty durable management-admission transaction owner.
    pub(super) fn management_admission(self: &Arc<Self>) -> ManagementAdmission {
        ManagementAdmission {
            database: Arc::clone(self),
            lease: None,
        }
    }

    /// Create one retained account-deletion owner without opening a transaction.
    pub(super) fn deletion_owner(
        self: &Arc<Self>,
        identity: AccountDeletionIdentityCapability,
    ) -> DeletionOwner {
        DeletionOwner {
            database: Arc::clone(self),
            identity,
        }
    }

    /// create one request-local application revocation transaction owner
    pub(super) fn force_sign_out_database(self: &Arc<Self>) -> DeletionDatabase {
        DeletionDatabase(Arc::clone(self))
    }

    /// Delete one exact bounded batch of expired provider-action windows.
    pub(super) async fn cleanup_action_windows(&self) -> Result<u64, DatabaseError> {
        let statement = DELETE_EXPIRED_SUPPORTER_PROVIDER_ACTION_WINDOWS;
        if statement.expiry_minutes != 10 || statement.max_rows != 5_000 {
            return Err(DatabaseError::Projection);
        }
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.checkout(deadline).await?;
        let deleted = lease
            .bounded(deadline, lease.client().execute(statement.sql, &[]))
            .await
            .map_err(|_| DatabaseError::Driver)?;
        if deleted > u64::from(statement.max_rows) {
            return Err(DatabaseError::Projection);
        }
        self.pool.release(lease);
        Ok(deleted)
    }

    /// Stop new work and retire idle physical sessions after retained tasks settle.
    pub(super) async fn close(&self) {
        let mut tasks = std::mem::take(&mut *self.tasks.lock().expect("account tasks"));
        // wait for every already-admitted settings operation
        while tasks.join_next().await.is_some() {}
        self.pool.close().await;
    }

    /// authorize one wallet command again under the account deletion fence
    pub(super) async fn mutate_ticket_wallet(
        self: &Arc<Self>,
        user: &ferry_application::http::application_auth::AuthorizedUser<'_>,
        value: &serde_json::Value,
    ) -> Result<(), super::ticket_wallet::CommandError> {
        use super::ticket_wallet::{Command, CommandError};
        use ferry_application::api::ticket_lookup_ids::get_saved_ticket_lookup_id;
        let command = Command::parse(value)?;
        let owner = self.user_owner();
        let remove_lookup_id = command
            .removed_code()
            .map(|code| get_saved_ticket_lookup_id(code, &owner));
        let subject = user.subject();
        // do not let a token authenticated before erasure recreate the wallet
        let Some(mut transaction) = self
            .lock_account_session(user)
            .await
            .map_err(|_| CommandError::Unavailable)?
        else {
            return Err(CommandError::Unauthorized);
        };
        let lease = transaction
            .lease
            .as_ref()
            .ok_or(CommandError::Unavailable)?;
        let deadline = Instant::now() + OPERATION_LIMIT;
        lease
            .bounded(deadline, async {
                match command
                    .execute(lease.client(), subject, remove_lookup_id.as_deref())
                    .await
                {
                    // preserve only typed client failures before redaction
                    Err(error) => match CommandError::from_sql(&error) {
                        Some(known) => Ok(Err(known)),
                        None => Err(error),
                    },
                    Ok(()) => Ok(Ok(())),
                }
            })
            .await
            .map_err(|_| CommandError::Unavailable)??;
        transaction
            .commit()
            .await
            .map_err(|_| CommandError::Unavailable)
    }

    /// hold the subject fence through a signed account's verification request
    pub(super) async fn with_account_session<T>(
        self: &Arc<Self>,
        user: &ferry_application::http::application_auth::AuthorizedUser<'_>,
        effect: impl Future<Output = T>,
    ) -> Result<Option<T>, DatabaseError> {
        // reject a revoked session before polling the provider effect
        let Some(mut transaction) = self.lock_account_session(user).await? else {
            return Ok(None);
        };
        let result = effect.await;
        transaction.rollback().await?;
        Ok(Some(result))
    }

    /// take the account deletion fence and check the current revocation watermark
    async fn lock_account_session(
        self: &Arc<Self>,
        user: &ferry_application::http::application_auth::AuthorizedUser<'_>,
    ) -> Result<Option<AdmissionTransaction>, DatabaseError> {
        use ferry_application::{
            http::application_revocation::{subject_authorization_lock_keys, token_is_revoked},
            persistence::admin_session_revocation_sql::ACQUIRE_SUBJECT_AUTHORIZATION_LOCK,
        };
        let mut database = AdmissionDatabase(Arc::clone(self));
        let mut transaction = database.begin().await?;
        let subject = user.subject();
        let digest = transaction
            .subject_digest(subject)?
            .ok_or(DatabaseError::Unavailable)?;
        let (first, second) = subject_authorization_lock_keys(&digest);
        transaction
            .acquire_subject_lock(ACQUIRE_SUBJECT_AUTHORIZATION_LOCK, first, second)
            .await?;
        let revoked = token_is_revoked(
            &mut transaction,
            subject,
            user.issued_at_seconds(),
            now_millis(),
            RevocationScope::CallerTransaction { lock: true },
        )
        .await?;
        Ok((!revoked).then_some(transaction))
    }

    /// Check out one session inside the shared account deadline.
    async fn checkout(&self, deadline: Instant) -> Result<Lease, DatabaseError> {
        tokio::time::timeout_at(deadline, self.pool.checkout())
            .await
            .ok()
            .flatten()
            .ok_or(DatabaseError::Unavailable)
    }
}

type DeletionResult =
    Result<AccountDeletionComplete, AccountDeletionError<DatabaseError, FeatureAuthFailure>>;

/// Bind one account-deletion application to physical SQL and fixed Auth0 capabilities.
pub(super) struct DeletionOwner {
    database: Arc<Database>,
    identity: AccountDeletionIdentityCapability,
}

/// Start one physical account-deletion transaction from the shared bounded pool.
pub(super) struct DeletionDatabase(Arc<Database>);

/// Retain one PostgreSQL transaction across SQL cleanup and Auth0 deletion.
pub(super) struct DeletionTransaction {
    database: Arc<Database>,
    lease: Option<Arc<Lease>>,
    cleanup_sequence: Arc<AtomicU64>,
    cleanup_gate: Option<oneshot::Receiver<()>>,
}

/// Retain one terminal state under a process-local admitted operation number.
pub(super) struct DeletionTerminalSink {
    database: Arc<Database>,
    operation: u64,
}

impl AccountDeletionTerminalSink<DatabaseError, FeatureAuthFailure> for DeletionTerminalSink {
    /// Publish success, ordinary failure, or post-provider uncertainty before observation.
    fn retain_terminal(&mut self, result: &DeletionResult) {
        let state = match result {
            Ok(_) => 1_u64,
            Err(error)
                if error.identity
                    != ferry_application::persistence::account_deletion_service::AccountIdentityDeletion::NotAttempted =>
            {
                2
            }
            Err(_) => 3,
        };
        // the low two bits retain the private terminal class for the latest operation
        self.database.deletion_latest_terminal.store(
            self.operation.saturating_mul(4).saturating_add(state),
            AtomicOrdering::Release,
        );
    }
}

impl AccountDeletionTaskOwner for DeletionOwner {
    type Database = DeletionDatabase;
    type Identity = AccountDeletionIdentityCapability;
    type Receipt = Pin<Box<dyn Future<Output = DeletionResult> + Send>>;
    type TerminalSink = DeletionTerminalSink;

    /// Reserve one opaque process-local operation identity without retaining the subject.
    fn terminal_sink(&self, _subject: &str, _mode: AccountDeletionMode) -> Self::TerminalSink {
        let operation = self
            .database
            .deletion_operation_sequence
            .fetch_add(1, AtomicOrdering::AcqRel)
            .saturating_add(1);
        DeletionTerminalSink {
            database: Arc::clone(&self.database),
            operation,
        }
    }

    /// Create a transaction owner without checking out a connection yet.
    fn database(&self) -> Self::Database {
        DeletionDatabase(Arc::clone(&self.database))
    }

    /// Clone only the fixed Auth0 management deletion capability.
    fn identity(&self) -> Self::Identity {
        self.identity.clone()
    }

    /// Preserve the source default token lifetime rather than introducing another setting.
    fn configured_lifetime_seconds(&self) -> Option<String> {
        None
    }

    /// Transfer admitted deletion into runtime custody before returning its observer.
    fn issue(
        &self,
        operation: impl Future<Output = DeletionResult> + Send + 'static,
    ) -> Self::Receipt {
        let (sender, receiver) = oneshot::channel();
        let mut tasks = self.database.tasks.lock().expect("account tasks");
        // remove completed task handles before admitting another operation
        while tasks.try_join_next().is_some() {}
        tasks.spawn(async move {
            let result = operation.await;
            let _ = sender.send(result);
        });
        Box::pin(async move {
            receiver
                .await
                .expect("retained account deletion task must publish terminal state")
        })
    }
}

impl AccountDeletionDatabase for DeletionDatabase {
    type Transaction = DeletionTransaction;

    /// Begin one non-retried transaction on an exclusively checked-out physical session.
    async fn begin(&mut self) -> Result<Self::Transaction, DatabaseError> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.0.checkout(deadline).await?;
        lease
            .bounded(deadline, lease.client().batch_execute("BEGIN"))
            .await
            .map_err(|_| DatabaseError::Driver)?;
        let (cleanup_start, cleanup_gate) = oneshot::channel();
        cleanup_start.send(()).expect("fresh cleanup gate receiver");
        Ok(DeletionTransaction {
            database: Arc::clone(&self.0),
            lease: Some(Arc::new(lease)),
            cleanup_sequence: Arc::new(AtomicU64::new(0)),
            cleanup_gate: Some(cleanup_gate),
        })
    }
}

impl AdminForceSignOutDatabase for DeletionDatabase {
    type Error = DatabaseError;
    type Transaction = DeletionTransaction;

    /// begin one application revocation on an exclusively held physical session
    async fn begin(&mut self) -> Result<Self::Transaction, Self::Error> {
        AccountDeletionDatabase::begin(self).await
    }
}

impl DeletionTransaction {
    /// Borrow the retained session or reject an already-terminal transaction.
    fn lease(&self) -> Result<&Lease, DatabaseError> {
        self.lease.as_deref().ok_or(DatabaseError::Unavailable)
    }

    /// Finish one certain transaction and recycle only an exclusively owned session.
    async fn finish(&mut self, statement: &'static str) -> Result<(), DatabaseError> {
        let lease = self.lease.take().ok_or(DatabaseError::Unavailable)?;
        let lease = Arc::try_unwrap(lease).map_err(|_| DatabaseError::Unavailable)?;
        let deadline = Instant::now() + OPERATION_LIMIT;
        lease
            .bounded(deadline, lease.client().batch_execute(statement))
            .await
            .map_err(|_| DatabaseError::Driver)?;
        self.database.pool.release(lease);
        Ok(())
    }
}

impl RevocationIdentityEffects for DeletionTransaction {
    type Error = DatabaseError;

    /// Derive only the keyed subject digest used by revocation and advisory locking.
    fn subject_digest(&mut self, subject: &str) -> Result<Option<[u8; 32]>, Self::Error> {
        self.database
            .revocation_key
            .as_ref()
            .map(|key| {
                hmac::sign(key, subject.as_bytes())
                    .as_ref()
                    .try_into()
                    .map_err(|_| DatabaseError::Projection)
            })
            .transpose()
    }
}

impl ferry_application::http::application_revocation::RevocationWriteEffects
    for DeletionTransaction
{
    /// Upsert the exact token watermark inside the caller's retained transaction.
    async fn upsert(
        &mut self,
        digest: [u8; 32],
        watermark: RevocationWatermark,
        scope: ferry_application::http::application_revocation::RevocationWriteScope,
    ) -> Result<(), Self::Error> {
        use ferry_application::{
            http::application_revocation::RevocationWriteScope,
            persistence::admin_session_revocation_sql::UPSERT_WATERMARK,
        };
        // standalone writes would violate the account transaction's atomicity
        if scope != RevocationWriteScope::CallerTransaction {
            return Err(DatabaseError::Projection);
        }
        let key = subject_hash_key(&digest);
        let key = std::str::from_utf8(&key).map_err(|_| DatabaseError::Projection)?;
        let revoked = millis_to_time(watermark.revoked_after_ms)?;
        let expires = millis_to_time(watermark.expires_at_ms)?;
        let updated = millis_to_time(now_millis())?;
        let deadline = Instant::now() + OPERATION_LIMIT;
        self.lease()?
            .bounded(
                deadline,
                self.lease()?
                    .client()
                    .execute(UPSERT_WATERMARK, &[&key, &revoked, &expires, &updated]),
            )
            .await
            .map_err(|_| DatabaseError::Driver)?;
        Ok(())
    }
}

impl AdminForceSignOutTransaction for DeletionTransaction {
    /// serialize every token mutation for the subject inside this transaction
    async fn acquire_subject_authorization_lock(
        &mut self,
        first_key: i32,
        second_key: i32,
    ) -> Result<(), Self::Error> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        self.lease()?
            .bounded(
                deadline,
                self.lease()?.client().query_one(
                    "SELECT pg_advisory_xact_lock($1, $2)",
                    &[&first_key, &second_key],
                ),
            )
            .await
            .map_err(|_| DatabaseError::Driver)?;
        Ok(())
    }

    /// detach devices while the current subject lock and its revocation watermark remain held
    async fn detach_notification_installations(
        &mut self,
        subject: &str,
    ) -> Result<(), Self::Error> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.lease()?;
        // historical fixtures may exercise revocation before the notification migration
        if notification_schema_present(lease, deadline).await? {
            lease
                .bounded(
                    deadline,
                    lease
                        .client()
                        .execute(super::notification_sql::REVOKE_SUBJECT_SQL, &[
                            &subject,
                            &(ferry_application::contract::generated_notifications::NOTIFICATION_ANONYMOUS_IDLE_MS as f64),
                        ]),
                )
                .await
                .map_err(|_| DatabaseError::Driver)?;
        }
        Ok(())
    }

    /// publish the watermark before any best-effort provider revocation
    async fn commit(&mut self) -> Result<(), Self::Error> {
        self.finish("COMMIT").await
    }

    /// discard one known pre-commit failure and recycle the healthy session
    async fn rollback(&mut self) -> Result<(), Self::Error> {
        self.finish("ROLLBACK").await
    }

    /// retain no session after an ambiguous commit result
    async fn discard_failed_commit(&mut self) -> Result<(), Self::Error> {
        self.lease.take();
        Ok(())
    }

    /// retain no session after an unusable rollback result
    async fn discard_failed_rollback(&mut self) -> Result<(), Self::Error> {
        self.lease.take();
        Ok(())
    }
}

impl AccountDeletionSupporterSqlTransport for DeletionTransaction {
    type Error = DatabaseError;

    /// Lock the exact current billing customer without creating a billing identity.
    async fn lock_customer<'a>(
        &'a mut self,
        sql: &'static str,
        subject: &'a str,
    ) -> Result<Option<AccountBillingCustomer>, Self::Error> {
        use ferry_application::persistence::account_deletion_supporter_sql::ACCOUNT_BILLING_CUSTOMER_LOCK_SQL;
        if sql != ACCOUNT_BILLING_CUSTOMER_LOCK_SQL {
            return Err(DatabaseError::Projection);
        }
        let deadline = Instant::now() + OPERATION_LIMIT;
        let row = self
            .lease()?
            .bounded(deadline, self.lease()?.client().query_opt(sql, &[&subject]))
            .await
            .map_err(|_| DatabaseError::Driver)?;
        row.map(|row| {
            Ok(AccountBillingCustomer {
                id: row
                    .try_get::<_, PgUuid>(2)
                    .map_err(|_| DatabaseError::Projection)?
                    .canonical(),
                subject: row.try_get(4).map_err(|_| DatabaseError::Projection)?,
                detached_at_millis: optional_epoch(
                    row.try_get(1).map_err(|_| DatabaseError::Projection)?,
                )?,
                runtime_projection_generation: row
                    .try_get(3)
                    .map_err(|_| DatabaseError::Projection)?,
            })
        })
        .transpose()
    }

    /// Lock and project every reconciliation work row in source order.
    async fn lock_work<'a>(
        &'a mut self,
        sql: &'static str,
        customer_id: &'a str,
    ) -> Result<Vec<AccountBillingWork>, Self::Error> {
        use ferry_application::persistence::account_deletion_supporter_sql::ACCOUNT_BILLING_WORK_LOCK_SQL;
        if sql != ACCOUNT_BILLING_WORK_LOCK_SQL {
            return Err(DatabaseError::Projection);
        }
        let customer = PgUuid::parse(customer_id)?;
        let deadline = Instant::now() + OPERATION_LIMIT;
        let rows = self
            .lease()?
            .bounded(deadline, self.lease()?.client().query(sql, &[&customer]))
            .await
            .map_err(|_| DatabaseError::Driver)?;
        rows.into_iter()
            .map(|row| {
                Ok(AccountBillingWork {
                    customer_id: row
                        .try_get::<_, PgUuid>(4)
                        .map_err(|_| DatabaseError::Projection)?
                        .canonical(),
                    state: row.try_get(14).map_err(|_| DatabaseError::Projection)?,
                })
            })
            .collect()
    }

    /// Lock and project every subscription fact used by the acknowledgement guard.
    async fn lock_subscriptions<'a>(
        &'a mut self,
        sql: &'static str,
        customer_id: &'a str,
    ) -> Result<Vec<AccountBillingSubscription>, Self::Error> {
        use ferry_application::persistence::account_deletion_supporter_sql::ACCOUNT_BILLING_SUBSCRIPTION_LOCK_SQL;
        if sql != ACCOUNT_BILLING_SUBSCRIPTION_LOCK_SQL {
            return Err(DatabaseError::Projection);
        }
        let customer = PgUuid::parse(customer_id)?;
        let deadline = Instant::now() + OPERATION_LIMIT;
        let rows = self
            .lease()?
            .bounded(deadline, self.lease()?.client().query(sql, &[&customer]))
            .await
            .map_err(|_| DatabaseError::Driver)?;
        rows.into_iter()
            .map(|row| {
                Ok(AccountBillingSubscription {
                    customer_id: row
                        .try_get::<_, PgUuid>(2)
                        .map_err(|_| DatabaseError::Projection)?
                        .canonical(),
                    lifecycle_state: row.try_get(4).map_err(|_| DatabaseError::Projection)?,
                    current_period_ends_at_millis: optional_epoch(
                        row.try_get(1).map_err(|_| DatabaseError::Projection)?,
                    )?,
                })
            })
            .collect()
    }

    /// Sample the source Date at the exact billing predicate or detach point.
    fn source_now_millis(&mut self) -> i64 {
        now_millis()
    }

    /// Sample the independently managed model update timestamp.
    fn model_timestamp_millis(&mut self) -> i64 {
        now_millis()
    }

    /// Detach only the locked customer row and require its exact one-row update.
    async fn detach_customer<'a>(
        &'a mut self,
        sql: &'static str,
        bind: AccountBillingDetachBind,
    ) -> Result<(), Self::Error> {
        use ferry_application::persistence::account_deletion_supporter_sql::ACCOUNT_BILLING_DETACH_SQL;
        if sql != ACCOUNT_BILLING_DETACH_SQL {
            return Err(DatabaseError::Projection);
        }
        let detached = millis_to_time(bind.detached_at_millis)?;
        let updated = millis_to_time(bind.updated_at_millis)?;
        let customer = PgUuid::parse(&bind.customer_id)?;
        let deadline = Instant::now() + OPERATION_LIMIT;
        let affected = self
            .lease()?
            .bounded(
                deadline,
                self.lease()?.client().execute(
                    sql,
                    &[
                        &detached,
                        &bind.runtime_projection_generation,
                        &bind.subject,
                        &updated,
                        &customer,
                    ],
                ),
            )
            .await
            .map_err(|_| DatabaseError::Driver)?;
        if affected != 1 {
            return Err(DatabaseError::Projection);
        }
        Ok(())
    }
}

impl AccountDeletionTransaction for DeletionTransaction {
    type DeleteReceipt =
        Pin<Box<dyn Future<Output = AccountDeletionCleanupCompletion<DatabaseError>> + Send>>;

    /// Find or create and lock one canonical feature flag in deterministic source order.
    async fn lock_policy_flag(
        &mut self,
        flag: AccountDeletionPolicyFlag,
    ) -> Result<i64, DatabaseError> {
        const INSERT: &str = r#"INSERT INTO "FeatureFlags" ("name","enabled","killSwitch","serverPolicyGeneration","createdAt","updatedAt") VALUES ($1,FALSE,FALSE,0,$2,$2) ON CONFLICT ("name") DO NOTHING"#;
        const LOCK: &str =
            r#"SELECT "serverPolicyGeneration" FROM "FeatureFlags" WHERE "name"=$1 FOR UPDATE"#;
        let timestamp = millis_to_time(now_millis())?;
        let deadline = Instant::now() + OPERATION_LIMIT;
        self.lease()?
            .bounded(
                deadline,
                self.lease()?
                    .client()
                    .execute(INSERT, &[&flag.as_str(), &timestamp]),
            )
            .await
            .map_err(|_| DatabaseError::Driver)?;
        let deadline = Instant::now() + OPERATION_LIMIT;
        let row = self
            .lease()?
            .bounded(
                deadline,
                self.lease()?.client().query_one(LOCK, &[&flag.as_str()]),
            )
            .await
            .map_err(|_| DatabaseError::Driver)?;
        row.try_get(0).map_err(|_| DatabaseError::Projection)
    }

    /// Execute only one of the deletion service's fixed prepared statements.
    async fn execute<'a>(
        &'a mut self,
        sql: &'static str,
        binds: &'a [AccountDeletionBind<'a>],
    ) -> Result<(), DatabaseError> {
        use ferry_application::persistence::{
            account_deletion_service::*,
            admin_session_revocation_sql::ACQUIRE_SUBJECT_AUTHORIZATION_LOCK,
        };
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.lease()?;
        match (sql, binds) {
            (
                ACQUIRE_SUBJECT_AUTHORIZATION_LOCK,
                [
                    AccountDeletionBind::Int4(first),
                    AccountDeletionBind::Int4(second),
                ],
            ) => {
                lease
                    .bounded(deadline, lease.client().query_one(sql, &[first, second]))
                    .await
                    .map_err(|_| DatabaseError::Driver)?;
            }
            (
                ACCOUNT_DELETE_ALLOWLIST_LOCK_SQL,
                [
                    AccountDeletionBind::Text(name),
                    AccountDeletionBind::Text(subject),
                ],
            ) => {
                lease
                    .bounded(deadline, lease.client().query(sql, &[name, subject]))
                    .await
                    .map_err(|_| DatabaseError::Driver)?;
            }
            (
                ACCOUNT_DELETE_PROFILE_LOCK_SQL
                | ACCOUNT_DELETE_PRESENCES_LOCK_SQL
                | ACCOUNT_DELETE_CHECKINS_LOCK_SQL,
                [AccountDeletionBind::Text(subject)],
            ) => {
                lease
                    .bounded(deadline, lease.client().query(sql, &[subject]))
                    .await
                    .map_err(|_| DatabaseError::Driver)?;
            }
            (
                ACCOUNT_DELETE_RECEIPTS_LOCK_SQL | ACCOUNT_DELETE_RECEIPTS_SQL,
                [AccountDeletionBind::UuidArray(ids)],
            ) => {
                let ids = ids
                    .iter()
                    .map(|id| PgUuid::parse(id))
                    .collect::<Result<Vec<_>, _>>()?;
                lease
                    .bounded(deadline, lease.client().query(sql, &[&ids]))
                    .await
                    .map_err(|_| DatabaseError::Driver)?;
            }
            (
                ACCOUNT_DELETE_ENROLLMENTS_SQL
                | ACCOUNT_DELETE_PRESENCES_SQL
                | ACCOUNT_DELETE_PROFILE_SQL,
                [AccountDeletionBind::Text(subject)],
            ) => {
                lease
                    .bounded(deadline, lease.client().execute(sql, &[subject]))
                    .await
                    .map_err(|_| DatabaseError::Driver)?;
            }
            (
                ACCOUNT_ANONYMIZE_CHECKINS_SQL,
                [
                    AccountDeletionBind::Text(anonymous),
                    AccountDeletionBind::DateMillis(updated),
                    AccountDeletionBind::Text(subject),
                ],
            ) => {
                let updated = millis_to_time(*updated)?;
                lease
                    .bounded(
                        deadline,
                        lease.client().execute(sql, &[anonymous, &updated, subject]),
                    )
                    .await
                    .map_err(|_| DatabaseError::Driver)?;
            }
            _ => return Err(DatabaseError::Projection),
        }
        Ok(())
    }

    /// Decode only ordered enrollment identity and subject fields from the held rows.
    async fn lock_enrollments<'a>(
        &'a mut self,
        sql: &'static str,
        subject: &'a str,
    ) -> Result<Vec<AccountDeletionEnrollment>, DatabaseError> {
        use ferry_application::persistence::account_deletion_service::ACCOUNT_DELETE_ENROLLMENTS_LOCK_SQL;
        if sql != ACCOUNT_DELETE_ENROLLMENTS_LOCK_SQL {
            return Err(DatabaseError::Projection);
        }
        let deadline = Instant::now() + OPERATION_LIMIT;
        let rows = self
            .lease()?
            .bounded(deadline, self.lease()?.client().query(sql, &[&subject]))
            .await
            .map_err(|_| DatabaseError::Driver)?;
        rows.into_iter()
            .map(|row| {
                Ok(AccountDeletionEnrollment {
                    enrollment_id: row
                        .try_get::<_, PgUuid>(3)
                        .map_err(|_| DatabaseError::Projection)?
                        .canonical(),
                    subject: row.try_get(15).map_err(|_| DatabaseError::Projection)?,
                })
            })
            .collect()
    }

    /// Generate one cryptographically random canonical RFC 4122 version-four UUID.
    fn random_uuid_v4(&mut self) -> String {
        let mut bytes = [0_u8; 16];
        ring_rand::SecureRandom::fill(&ring_rand::SystemRandom::new(), &mut bytes)
            .expect("system random UUID");
        bytes[6] = (bytes[6] & 0x0f) | 0x40;
        bytes[8] = (bytes[8] & 0x3f) | 0x80;
        format_uuid(bytes)
    }

    /// Execute the guarded automatic policy generation advance and require one row.
    async fn advance_generation(
        &mut self,
        plan: NativeEnrollmentSqlPlan<'static, 4>,
    ) -> Result<(), DatabaseError> {
        use ferry_application::persistence::native_enrollment_sql::ADVANCE_AUTOMATIC_POLICY_GENERATION_SQL;
        let [
            NativeEnrollmentSqlBind::FeatureFlagName(name),
            NativeEnrollmentSqlBind::PolicyGeneration(current),
            NativeEnrollmentSqlBind::PolicyGeneration(next),
            NativeEnrollmentSqlBind::ModelUpdatedAtMilliseconds(updated),
        ] = plan.binds
        else {
            return Err(DatabaseError::Projection);
        };
        if plan.statement != ADVANCE_AUTOMATIC_POLICY_GENERATION_SQL
            || !plan.rows.accepts(1)
            || plan
                .binds
                .iter()
                .map(|bind| bind.postgres_type())
                .collect::<Vec<_>>()
                != [
                    NativeEnrollmentPostgresType::Text,
                    NativeEnrollmentPostgresType::BigInt,
                    NativeEnrollmentPostgresType::BigInt,
                    NativeEnrollmentPostgresType::TimestampWithTimeZone,
                ]
        {
            return Err(DatabaseError::Projection);
        }
        let updated = millis_to_time(updated)?;
        let deadline = Instant::now() + OPERATION_LIMIT;
        let rows = self
            .lease()?
            .bounded(
                deadline,
                self.lease()?
                    .client()
                    .query(plan.statement, &[&name, &current, &next, &updated]),
            )
            .await
            .map_err(|_| DatabaseError::Driver)?;
        if !plan.rows.accepts(rows.len() as u64) {
            return Err(DatabaseError::Projection);
        }
        Ok(())
    }

    /// Start one cleanup statement immediately and number its actual settlement.
    fn issue_cleanup(&mut self, sql: &'static str, subject: String) -> Self::DeleteReceipt {
        use ferry_application::persistence::account_deletion_service::{
            ACCOUNT_DELETE_ALLOWLIST_SQL, ACCOUNT_DELETE_SETTINGS_SQL, ACCOUNT_DELETE_TICKETS_SQL,
        };
        let permitted = matches!(
            sql,
            ACCOUNT_DELETE_SETTINGS_SQL | ACCOUNT_DELETE_TICKETS_SQL | ACCOUNT_DELETE_ALLOWLIST_SQL
        );
        let lease = self.lease.clone();
        let sequence = Arc::clone(&self.cleanup_sequence);
        let task_sequence = Arc::clone(&sequence);
        let predecessor = self.cleanup_gate.take();
        let (successor, cleanup_gate) = oneshot::channel();
        self.cleanup_gate = Some(cleanup_gate);
        let ticket_email = self.database.ticket_email_deletion.get().cloned();
        let task = tokio::spawn(async move {
            // preserve source issue order while all three receipts remain concurrently owned
            let predecessor_complete = match predecessor {
                Some(predecessor) => predecessor.await.is_ok(),
                None => false,
            };
            let outcome = match (permitted, lease, predecessor_complete) {
                (true, Some(lease), true) => {
                    async {
                        // fence a verified mailbox even if signup tickets were never claimed
                        if sql == ACCOUNT_DELETE_SETTINGS_SQL
                            && let Some((runtime, auth)) = ticket_email
                        {
                            tokio::time::timeout(
                                Duration::from_secs(12),
                                runtime.fence_account_deletion(&lease, &auth, &subject),
                            )
                            .await
                            .map_err(|_| DatabaseError::Unavailable)?
                            .map_err(|_| DatabaseError::Unavailable)?;
                        }
                        // keep cascaded installation and intent deletion under sorted device locks
                        if sql == ACCOUNT_DELETE_SETTINGS_SQL {
                            let deadline = Instant::now() + OPERATION_LIMIT;
                            if notification_schema_present(&lease, deadline).await? {
                                lease
                                    .bounded(
                                        deadline,
                                        lease.client().query(
                                            r#"SELECT id FROM "NotificationInstallations"
                                        WHERE subject=$1 ORDER BY id FOR UPDATE"#,
                                            &[&subject],
                                        ),
                                    )
                                    .await
                                    .map_err(|_| DatabaseError::Driver)?;
                            }
                        }
                        lease
                            .bounded(
                                Instant::now() + OPERATION_LIMIT,
                                lease.client().execute(sql, &[&subject]),
                            )
                            .await
                            .map(|_| ())
                            .map_err(|_| DatabaseError::Driver)
                    }
                    .await
                }
                _ => Err(DatabaseError::Projection),
            };
            let _ = successor.send(());
            AccountDeletionCleanupCompletion {
                sequence: task_sequence.fetch_add(1, AtomicOrdering::AcqRel) + 1,
                outcome,
            }
        });
        Box::pin(async move {
            task.await.unwrap_or(AccountDeletionCleanupCompletion {
                sequence: sequence.fetch_add(1, AtomicOrdering::AcqRel) + 1,
                outcome: Err(DatabaseError::Unavailable),
            })
        })
    }

    /// Commit a certain callback and recycle only confirmed session state.
    async fn commit(&mut self) -> Result<(), DatabaseError> {
        self.finish("COMMIT").await
    }

    /// Retire a commit-uncertain physical session without an unsafe rollback.
    async fn discard_failed_commit(&mut self) -> Result<(), DatabaseError> {
        self.lease.take();
        Ok(())
    }

    /// Roll back one certain callback failure.
    async fn rollback(&mut self) -> Result<(), DatabaseError> {
        self.finish("ROLLBACK").await
    }

    /// Retire a rollback-uncertain physical session without reuse.
    async fn discard_failed_rollback(&mut self) -> Result<(), DatabaseError> {
        self.lease.take();
        Ok(())
    }
}

/// detect whether historical disposable schemas include notification custody
async fn notification_schema_present(
    lease: &Lease,
    deadline: Instant,
) -> Result<bool, DatabaseError> {
    let row = lease
        .bounded(
            deadline,
            lease.client().query_one(
                r#"SELECT to_regclass('"NotificationInstallations"') IS NOT NULL"#,
                &[],
            ),
        )
        .await
        .map_err(|_| DatabaseError::Driver)?;
    row.try_get(0).map_err(|_| DatabaseError::Projection)
}

/// Supply the exact typed settings composition with request-owned transports.
pub(super) struct AccountOwner(Arc<Database>);

impl TicketLookupUrlParser for AccountOwner {
    /// Parse the absolute HTTP ticket URLs emitted by the WSF QR surface.
    fn parse_ticket_lookup_url(&self, input: &str) -> Option<TicketLookupUrl> {
        let without_fragment = input.split_once('#').map_or(input, |(url, _)| url);
        let uri: hyper::Uri = without_fragment.parse().ok()?;
        // saved ticket links must retain an absolute origin
        if uri.scheme().is_none() || uri.authority().is_none() {
            return None;
        }
        Some(TicketLookupUrl {
            pathname: uri.path().to_owned(),
            search: uri
                .query()
                .map_or_else(String::new, |query| format!("?{query}")),
        })
    }
}

impl ferry_application::api::ticket_delete::TicketDeleteEffects for AccountOwner {
    type Error = ferry_application::persistence::user_ticket_cache_sql::UserTicketCacheSqlError<
        DatabaseError,
    >;

    /// Forget only the decoded canonical cache lookup key belonging to the signed caller.
    async fn forget_ticket(&self, subject: &str, raw_id: &str) -> Result<(), Self::Error> {
        let id = ferry_application::api::ticket_lookup_ids::get_ticket_lookup_id(raw_id, self);
        ferry_application::persistence::user_ticket_cache_sql::delete_user_ticket(
            &mut TicketTransport(Arc::clone(&self.0)),
            subject,
            &id,
        )
        .await
    }
}

impl UserSettingsApplicationOwner for AccountOwner {
    type SettingsTransport = SettingsTransport;
    type TicketTransport = TicketTransport;
    type SupporterTransport = SupporterTransport;

    /// Create one settings transport without opening a connection.
    fn settings_transport(&self) -> Self::SettingsTransport {
        SettingsTransport(Arc::clone(&self.0))
    }

    /// Create the account-scoped ticket cleanup port.
    fn ticket_transport(&self) -> Self::TicketTransport {
        TicketTransport(Arc::clone(&self.0))
    }

    /// Return the canonical route topology used by legacy metadata migration.
    fn route_terminal_groups(&self) -> &[Vec<String>] {
        &self.0.route_terminal_groups
    }

    /// Preserve ferry route identifier ordering without process-global locale state.
    fn compare_favorite_route_ids(&self, left: &str, right: &str) -> Ordering {
        left.cmp(right)
    }

    /// Create a read-only supporter projection driver.
    fn supporter_transport(&self) -> Self::SupporterTransport {
        SupporterTransport(Arc::clone(&self.0))
    }

    /// Retain detached settings work until its terminal result is published.
    fn spawn_user_settings_task(&self, task: Pin<Box<dyn Future<Output = ()> + Send + 'static>>) {
        let mut tasks = self.0.tasks.lock().expect("account tasks");
        // remove completed task handles before admitting another operation
        while tasks.try_join_next().is_some() {}
        tasks.spawn(task);
    }
}

/// Own one find-or-create transaction and release it only after a confirmed commit.
pub(super) struct SettingsTransaction {
    lease: Option<Lease>,
    database: Arc<Database>,
}

/// Execute user-settings statements through the exact typed persistence owner.
pub(super) struct SettingsTransport(Arc<Database>);

impl UserSettingsSqlTransport for SettingsTransport {
    type Error = DatabaseError;
    type Transaction = SettingsTransaction;

    /// Begin the internal find-or-create transaction.
    async fn begin_user_settings(&mut self) -> Result<Self::Transaction, Self::Error> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.0.checkout(deadline).await?;
        lease
            .bounded(deadline, lease.client().batch_execute("BEGIN"))
            .await
            .map_err(|_| DatabaseError::Driver)?;
        Ok(SettingsTransaction {
            lease: Some(lease),
            database: Arc::clone(&self.0),
        })
    }

    /// Read the subject from the requested inside or conflict-reread scope.
    async fn select_user_settings<'a>(
        &'a mut self,
        scope: KeyedReadScope<'a, Self::Transaction>,
        sql: &'static str,
        subject: &'a str,
    ) -> Result<Option<UserSettingsSqlRow>, Self::Error> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        match scope {
            KeyedReadScope::Inside(transaction) => {
                let lease = transaction
                    .lease
                    .as_ref()
                    .ok_or(DatabaseError::Unavailable)?;
                let row = lease
                    .bounded(deadline, lease.client().query_opt(sql, &[&subject]))
                    .await
                    .map_err(|_| DatabaseError::Driver)?;
                row.map(settings_row).transpose()
            }
            KeyedReadScope::Outside => {
                let lease = self.0.checkout(deadline).await?;
                let row = lease
                    .bounded(deadline, lease.client().query_opt(sql, &[&subject]))
                    .await
                    .map_err(|_| DatabaseError::Driver)?;
                self.0.pool.release(lease);
                row.map(settings_row).transpose()
            }
        }
    }

    /// Sample one model clock only after the initial lookup is absent.
    fn sample_create_timestamp(&mut self) -> UserSettingsSqlTimestamp {
        UserSettingsSqlTimestamp {
            unix_micros: now_micros(),
        }
    }

    /// Insert empty settings without overwriting a concurrent winner.
    async fn insert_user_settings<'a>(
        &'a mut self,
        transaction: &'a mut Self::Transaction,
        sql: &'static str,
        bind: UserSettingsCreateBind,
    ) -> Result<Option<UserSettingsSqlRow>, Self::Error> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = transaction
            .lease
            .as_ref()
            .ok_or(DatabaseError::Unavailable)?;
        let metadata = Jsonb(alert_object_to_json(&bind.app_metadata));
        let favorites = Jsonb(OrderedJson::Array(
            bind.favorite_route_ids
                .into_iter()
                .map(OrderedJson::String)
                .collect(),
        ));
        let timestamp = micros_to_time(bind.created_updated_at.unix_micros)?;
        let row = lease
            .bounded(
                deadline,
                lease
                    .client()
                    .query_opt(sql, &[&metadata, &favorites, &bind.subject, &timestamp]),
            )
            .await
            .map_err(|_| DatabaseError::Driver)?;
        row.map(settings_row).transpose()
    }

    /// Commit and return only a confirmed healthy session to the pool.
    async fn commit_user_settings(
        &mut self,
        mut transaction: Self::Transaction,
    ) -> Result<(), Self::Error> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = transaction.lease.take().ok_or(DatabaseError::Unavailable)?;
        lease
            .bounded(deadline, lease.client().batch_execute("COMMIT"))
            .await
            .map_err(|_| DatabaseError::Driver)?;
        transaction.database.pool.release(lease);
        Ok(())
    }

    /// Sample one managed update clock only for dirty fields.
    fn sample_update_timestamp(&mut self) -> UserSettingsSqlTimestamp {
        UserSettingsSqlTimestamp {
            unix_micros: now_micros(),
        }
    }

    /// identify the database guard conflict without string parsing
    fn is_ticket_wallet_conflict(error: &Self::Error) -> bool {
        *error == DatabaseError::TicketWalletChanged
    }

    /// Bind one typed metadata or favorites update exactly once.
    async fn execute_user_settings_update<'a>(
        &'a mut self,
        statement: &'a UserSettingsUpdateStatement<'a>,
    ) -> Result<(), Self::Error> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.0.checkout(deadline).await?;
        let next = statement.binds.iter().find_map(|bind| match bind {
            UserSettingsSqlBind::AppMetadata(value) => Some(*value),
            _ => None,
        });
        let subject = statement
            .binds
            .iter()
            .find_map(|bind| match bind {
                UserSettingsSqlBind::Subject(value) => Some(*value),
                _ => None,
            })
            .ok_or(DatabaseError::Projection)?;
        let revisioned = next.is_some() && notification_schema_present(&lease, deadline).await?;
        let transactional = revisioned || statement.legacy_ticket_write;
        // label the explicit wallet replacement inside the caller transaction
        if transactional {
            let begin = if statement.legacy_ticket_write {
                "BEGIN; SELECT set_config('ferry.ticket_wallet_write','legacy',true)"
            } else {
                "BEGIN"
            };
            lease
                .bounded(deadline, lease.client().batch_execute(begin))
                .await
                .map_err(|_| DatabaseError::Driver)?;
        }
        // serialize revised rule authority with the account's other writes
        if revisioned {
            let previous = statement
                .previous_metadata
                .ok_or(DatabaseError::Projection)?;
            lock_current_notification_settings(
                &self.0,
                &lease,
                deadline,
                subject,
                previous,
                statement.legacy_ticket_write,
            )
            .await?;
            update_notification_rule_revisions(
                &lease,
                deadline,
                subject,
                previous,
                next.ok_or(DatabaseError::Projection)?,
            )
            .await?;
        }
        let affected = execute_settings_update(&lease, deadline, statement).await?;
        // reject a scope mismatch instead of reporting a cross-account write
        if affected != 1 {
            return Err(DatabaseError::Projection);
        }
        // commit metadata and any changed revisions together
        if transactional {
            lease
                .bounded(deadline, lease.client().batch_execute("COMMIT"))
                .await
                .map_err(|_| DatabaseError::Driver)?;
        }
        self.0.pool.release(lease);
        Ok(())
    }
}

/// compare the previous settings under the same subject lock used by account deletion
async fn lock_current_notification_settings(
    database: &Database,
    lease: &Lease,
    deadline: Instant,
    subject: &str,
    previous: &AlertMetadataJsonObject,
    legacy_ticket_write: bool,
) -> Result<(), DatabaseError> {
    use ferry_application::{
        http::application_revocation::subject_authorization_lock_keys,
        persistence::admin_session_revocation_sql::ACQUIRE_SUBJECT_AUTHORIZATION_LOCK,
    };
    let key = database
        .revocation_key
        .as_ref()
        .ok_or(DatabaseError::Unavailable)?;
    let signature = hmac::sign(key, subject.as_bytes());
    let digest = signature
        .as_ref()
        .try_into()
        .map_err(|_| DatabaseError::Projection)?;
    let (first, second) = subject_authorization_lock_keys(digest);
    lease
        .bounded(
            deadline,
            lease
                .client()
                .query(ACQUIRE_SUBJECT_AUTHORIZATION_LOCK, &[&first, &second]),
        )
        .await
        .map_err(|_| DatabaseError::Driver)?;
    let previous = Jsonb(alert_object_to_json(previous));
    let current = lease
        .bounded(
            deadline,
            lease.client().query_opt(
                r#"SELECT "appMetadata"=$2 FROM "UserSettings" WHERE subject=$1 FOR UPDATE"#,
                &[&subject, &previous],
            ),
        )
        .await
        .map_err(|_| DatabaseError::Driver)?;
    // stop concurrent settings edits from restoring stale rule or wallet state
    if !current
        .map(|row| row.try_get(0))
        .transpose()?
        .unwrap_or(false)
    {
        return Err(if legacy_ticket_write {
            DatabaseError::TicketWalletChanged
        } else {
            DatabaseError::Projection
        });
    }
    Ok(())
}

/// index normalized exact sailing follows for lifecycle revisioning
fn notification_follow_rules(
    metadata: &AlertMetadataJsonObject,
) -> Result<
    std::collections::BTreeMap<
        String,
        ferry_application::jobs::alert_subscription_rules::AlertRule,
    >,
    DatabaseError,
> {
    use ferry_application::jobs::{
        alert_metadata_normalization::normalize_app_metadata,
        alert_subscription_rules::{AlertSubscriptionChannel, is_one_time_alert_rule},
    };
    let normalized =
        normalize_app_metadata(metadata, &[]).map_err(|_| DatabaseError::Projection)?;
    Ok(normalized
        .typed_alert_rules()
        .unwrap_or_default()
        .iter()
        .filter(|rule| {
            is_one_time_alert_rule(rule)
                && rule.start_time == rule.end_time
                && rule.enabled != Some(false)
                && rule
                    .channels
                    .contains(&AlertSubscriptionChannel::SailingUpdates)
        })
        .map(|rule| (rule.id.clone(), rule.clone()))
        .collect())
}

/// retire changed rule origins and create distinct revision instances
async fn update_notification_rule_revisions(
    lease: &Lease,
    deadline: Instant,
    subject: &str,
    previous: &AlertMetadataJsonObject,
    next: &AlertMetadataJsonObject,
) -> Result<(), DatabaseError> {
    let before = notification_follow_rules(previous)?;
    let after = notification_follow_rules(next)?;
    // retire changed revisions and their explicit delivery origins
    for (id, rule) in &before {
        if after.get(id) != Some(rule) {
            let digest = super::notification_sql::digest(id);
            lease.bounded(deadline, lease.client().execute(
                r#"DELETE FROM "NotificationFollowRuleRevisions" WHERE subject=$1 AND "ruleIdDigest"=$2"#,
                &[&subject, &digest],
            )).await.map_err(|_| DatabaseError::Driver)?;
        }
    }
    // revisions are independent of both device tokens and account bindings
    for (id, rule) in &after {
        if before.get(id) != Some(rule) {
            let digest = super::notification_sql::digest(id);
            lease.bounded(deadline, lease.client().execute(
                r#"INSERT INTO "NotificationFollowRuleRevisions" (subject,"ruleIdDigest") VALUES ($1,$2)"#,
                &[&subject, &digest],
            )).await.map_err(|_| DatabaseError::Driver)?;
        }
    }
    Ok(())
}

/// Execute the four closed settings statement shapes without dynamic SQL values.
async fn execute_settings_update(
    lease: &Lease,
    deadline: Instant,
    statement: &UserSettingsUpdateStatement<'_>,
) -> Result<u64, DatabaseError> {
    use ferry_application::persistence::user_settings_sql::{
        USER_SETTINGS_UPDATE_BOTH_SQL, USER_SETTINGS_UPDATE_FAVORITES_SQL,
        USER_SETTINGS_UPDATE_METADATA_SQL,
    };
    match statement.sql {
        USER_SETTINGS_UPDATE_METADATA_SQL => {
            let [
                UserSettingsSqlBind::AppMetadata(metadata),
                UserSettingsSqlBind::Timestamp(time),
                UserSettingsSqlBind::Subject(subject),
            ] = statement.binds.as_slice()
            else {
                return Err(DatabaseError::Projection);
            };
            let metadata = Jsonb(alert_object_to_json(metadata));
            let time = micros_to_time(time.unix_micros)?;
            guarded_settings_update(lease, deadline, statement.sql, &[&metadata, &time, subject])
                .await
        }
        USER_SETTINGS_UPDATE_FAVORITES_SQL => {
            let [
                UserSettingsSqlBind::FavoriteRouteIds(favorites),
                UserSettingsSqlBind::Timestamp(time),
                UserSettingsSqlBind::Subject(subject),
            ] = statement.binds.as_slice()
            else {
                return Err(DatabaseError::Projection);
            };
            let favorites = Jsonb(OrderedJson::Array(
                favorites.iter().cloned().map(OrderedJson::String).collect(),
            ));
            let time = micros_to_time(time.unix_micros)?;
            guarded_settings_update(
                lease,
                deadline,
                statement.sql,
                &[&favorites, &time, subject],
            )
            .await
        }
        USER_SETTINGS_UPDATE_BOTH_SQL => {
            let [
                UserSettingsSqlBind::AppMetadata(metadata),
                UserSettingsSqlBind::FavoriteRouteIds(favorites),
                UserSettingsSqlBind::Timestamp(time),
                UserSettingsSqlBind::Subject(subject),
            ] = statement.binds.as_slice()
            else {
                return Err(DatabaseError::Projection);
            };
            let metadata = Jsonb(alert_object_to_json(metadata));
            let favorites = Jsonb(OrderedJson::Array(
                favorites.iter().cloned().map(OrderedJson::String).collect(),
            ));
            let time = micros_to_time(time.unix_micros)?;
            guarded_settings_update(
                lease,
                deadline,
                statement.sql,
                &[&metadata, &favorites, &time, subject],
            )
            .await
        }
        _ => Err(DatabaseError::Projection),
    }
}

/// classify the one known server refusal before the pool redacts driver errors
async fn guarded_settings_update(
    lease: &Lease,
    deadline: Instant,
    sql: &str,
    binds: &[&(dyn ToSql + Sync)],
) -> Result<u64, DatabaseError> {
    lease
        .bounded(deadline, async {
            match lease.client().execute(sql, binds).await {
                // retain only the non-sensitive wallet conflict code
                Err(error) if error.code().is_some_and(|state| state.code() == "PT409") => {
                    Ok(Err(DatabaseError::TicketWalletChanged))
                }
                result => result.map(Ok),
            }
        })
        .await
        .map_err(|_| DatabaseError::Driver)?
}

/// Execute only the account-scoped ticket cleanup used by current-user updates.
pub(super) struct TicketTransport(Arc<Database>);

/// skip stale legacy pruning once any command protects the imported wallet
const LEGACY_TICKET_PRUNE_EMPTY_GUARDED: &str = r#"DELETE FROM "UserTickets"
WHERE subject=$1 AND NOT EXISTS (SELECT 1 FROM "UserSettings"
WHERE subject=$1 AND "appMetadata" ? 'emailImportedTickets')"#;
const LEGACY_TICKET_PRUNE_GUARDED: &str = r#"DELETE FROM "UserTickets"
WHERE subject=$1 AND NOT ("ticketId" = ANY($2::text[]))
AND NOT EXISTS (SELECT 1 FROM "UserSettings"
WHERE subject=$1 AND "appMetadata" ? 'emailImportedTickets')"#;

impl UserTicketCacheSqlTransport for TicketTransport {
    type Error = DatabaseError;

    /// Sample a source-compatible millisecond clock.
    fn now_millis(&mut self) -> i64 {
        now_millis()
    }

    /// Reject reads on the read-only account adapter.
    async fn select<'a>(
        &'a mut self,
        _sql: &'static str,
        _binds: &'a [UserTicketBind<'a>],
    ) -> Result<Option<UserTicketSqlRow>, Self::Error> {
        Err(DatabaseError::Unavailable)
    }

    /// Delete only unsaved tickets for the already-verified account subject.
    async fn execute<'a>(
        &'a mut self,
        sql: &'static str,
        binds: &'a [UserTicketBind<'a>],
    ) -> Result<(), Self::Error> {
        use ferry_application::persistence::user_ticket_cache_sql::{
            USER_TICKET_DELETE_SQL, USER_TICKET_PRUNE_EMPTY_SQL, USER_TICKET_PRUNE_SQL,
        };
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.0.checkout(deadline).await?;
        match (sql, binds) {
            (
                USER_TICKET_DELETE_SQL,
                [UserTicketBind::Text(subject), UserTicketBind::Text(ticket)],
            ) => {
                lease
                    .bounded(deadline, lease.client().execute(sql, &[subject, ticket]))
                    .await
                    .map_err(|_| DatabaseError::Driver)?;
            }
            (USER_TICKET_PRUNE_EMPTY_SQL, [UserTicketBind::Text(subject)]) => {
                lease
                    .bounded(
                        deadline,
                        lease
                            .client()
                            .execute(LEGACY_TICKET_PRUNE_EMPTY_GUARDED, &[subject]),
                    )
                    .await
                    .map_err(|_| DatabaseError::Driver)?;
            }
            (
                USER_TICKET_PRUNE_SQL,
                [
                    UserTicketBind::Text(subject),
                    UserTicketBind::TextArray(ticket_ids),
                ],
            ) => {
                lease
                    .bounded(
                        deadline,
                        lease
                            .client()
                            .execute(LEGACY_TICKET_PRUNE_GUARDED, &[subject, ticket_ids]),
                    )
                    .await
                    .map_err(|_| DatabaseError::Driver)?;
            }
            _ => return Err(DatabaseError::Projection),
        }
        self.0.pool.release(lease);
        Ok(())
    }
}

/// Execute supporter source reads without sharing request-local mutable state.
pub(super) struct SupporterTransport(Arc<Database>);

impl SupporterRuntimeRead for SupporterTransport {
    type Error = DatabaseError;

    /// Read the unique attached customer for one exact subject.
    async fn customer<'a>(
        &'a mut self,
        _sql: &'static str,
        subject: &'a str,
    ) -> Result<Option<RuntimeCustomer>, Self::Error> {
        const SQL: &str = r#"SELECT "adsEnabled", "id"::text, "runtimeProjectionGeneration" FROM "SupporterCustomers" WHERE "subject" = $1;"#;
        let row = query_opt(&self.0, SQL, &[&subject]).await?;
        row.map(|row| {
            Ok(RuntimeCustomer {
                ads_enabled: row.try_get(0).map_err(|_| DatabaseError::Projection)?,
                id: row.try_get(1).map_err(|_| DatabaseError::Projection)?,
                generation: row.try_get(2).map_err(|_| DatabaseError::Projection)?,
            })
        })
        .transpose()
    }

    /// Read the single deployment authority policy.
    async fn authority_policy(
        &mut self,
        _sql: &'static str,
        id: &'static str,
    ) -> Result<Option<AuthorityPolicy>, Self::Error> {
        const SQL: &str = r#"SELECT "authoritySet", "generation" FROM "SupporterAuthorityPolicies" WHERE "id" = $1;"#;
        let row = query_opt(&self.0, SQL, &[&id]).await?;
        row.map(|row| {
            let Jsonb(authority) = row.try_get(0).map_err(|_| DatabaseError::Projection)?;
            Ok(AuthorityPolicy {
                authority_set: authority_json(authority),
                generation: row.try_get(1).map_err(|_| DatabaseError::Projection)?,
            })
        })
        .transpose()
    }

    /// Sample the same optional sandbox switch as the Node process.
    fn sandbox_runtime_switch(&mut self) -> Option<String> {
        std::env::var("SUPPORTER_SANDBOX_RUNTIME_ENABLED").ok()
    }

    /// Read one exact sandbox authority allowlist entry.
    async fn sandbox_allowlist<'a>(
        &'a mut self,
        _sql: &'static str,
        name: &'static str,
        subject: &'a str,
    ) -> Result<bool, Self::Error> {
        const SQL: &str =
            r#"SELECT 1 FROM "FeatureFlagAllowlists" WHERE "name" = $1 AND "subject" = $2;"#;
        Ok(query_opt(&self.0, SQL, &[&name, &subject]).await?.is_some())
    }

    /// Parse a legacy serialized authority object with ordered JSON semantics.
    fn parse_serialized_authority(&mut self, text: &str) -> Option<AuthorityJson> {
        serde_json::from_str::<OrderedJson>(text)
            .ok()
            .map(authority_json)
    }

    /// Sample the projection clock immediately before policy reads.
    fn now_millis(&mut self) -> i64 {
        now_millis()
    }

    /// Read exact authority-scoped entitlement rows in database order.
    async fn entitlements<'a>(
        &'a mut self,
        query: ScopedRead,
    ) -> Result<Vec<RuntimeEntitlement>, Self::Error> {
        let parameters = scoped_parameters(&query, true)?;
        let refs = parameter_refs(&parameters);
        let rows = query_rows(&self.0, &query.sql, &refs).await?;
        rows.into_iter()
            .map(|row| {
                Ok(RuntimeEntitlement {
                    access_state: parse(row.try_get(0)?, SupporterAccessState::parse)?,
                    active_until_millis: optional_epoch(row.try_get(1)?)?,
                    lifecycle_state: parse(row.try_get(8)?, SupporterLifecycleState::parse)?,
                })
            })
            .collect()
    }

    /// Read exact authority-scoped subscription rows in database order.
    async fn subscriptions<'a>(
        &'a mut self,
        query: ScopedRead,
    ) -> Result<Vec<RuntimeSubscription>, Self::Error> {
        let parameters = scoped_parameters(&query, false)?;
        let refs = parameter_refs(&parameters);
        let rows = query_rows(&self.0, &query.sql, &refs).await?;
        rows.into_iter()
            .map(|row| {
                Ok(RuntimeSubscription {
                    period_ends_at_millis: optional_epoch(row.try_get(1)?)?,
                    lifecycle_state: parse(row.try_get(4)?, SupporterLifecycleState::parse)?,
                    plan_interval: parse(row.try_get(5)?, SupporterPlanInterval::parse)?,
                    product_identifier: row.try_get(6)?,
                    store: parse(row.try_get(13)?, SupporterStore::parse)?,
                    will_renew: row.try_get(14)?,
                })
            })
            .collect()
    }
}

impl SupporterStatusRead for SupporterTransport {
    /// Allocate or return one revocation-checked immutable billing customer.
    async fn admitted_customer<'a>(
        &'a mut self,
        subject: &'a str,
        issued_at_seconds: f64,
    ) -> Result<RuntimeCustomer, CustomerAdmissionError<Self::Error>> {
        let mut database = AdmissionDatabase(Arc::clone(&self.0));
        ferry_application::persistence::supporter_customer_admission::admit_supporter_customer(
            &mut database,
            subject,
            issued_at_seconds,
        )
        .await
        .map_err(|error| match error.failure {
            ferry_application::persistence::supporter_customer_admission::SupporterCustomerAdmissionFailure::Unauthorized => {
                CustomerAdmissionError::Unauthorized
            }
            _ => CustomerAdmissionError::Failed(DatabaseError::Driver),
        })
    }

    /// read the newest verification across provider scopes
    async fn last_entitlement<'a>(
        &'a mut self,
        _sql: &'static str,
        customer_id: &'a str,
    ) -> Result<Option<LatestEntitlement>, Self::Error> {
        const SQL: &str = r#"SELECT "lastReconciledAt", "lastVerifiedAt" FROM "SupporterEntitlements" WHERE "customerId" = $1 ORDER BY "lastVerifiedAt" DESC LIMIT 1;"#;
        let customer_id = PgUuid::parse(customer_id)?;
        let row = query_opt(&self.0, SQL, &[&customer_id]).await?;
        row.map(|row| {
            Ok(LatestEntitlement {
                reconciled_at_millis: epoch(row.try_get(0)?)?,
                verified_at_millis: epoch(row.try_get(1)?)?,
            })
        })
        .transpose()
    }

    /// Read the exact account's explicit badge preference.
    async fn badge_profile<'a>(
        &'a mut self,
        _sql: &'static str,
        subject: &'a str,
    ) -> Result<Option<BadgeProfile>, Self::Error> {
        const SQL: &str = r#"SELECT "supporterBadgePreferenceSet", "supporterBadgeVisible" FROM "LeaderboardProfiles" WHERE "subject" = $1;"#;
        let row = query_opt(&self.0, SQL, &[&subject]).await?;
        row.map(|row| {
            Ok(BadgeProfile {
                preference_set: row.try_get(0).map_err(|_| DatabaseError::Projection)?,
                visible: row.try_get(1).map_err(|_| DatabaseError::Projection)?,
            })
        })
        .transpose()
    }

    /// Sample one checkout availability switch without fallback.
    fn checkout_switch(&mut self, name: &'static str) -> Option<String> {
        std::env::var(name).ok()
    }
}

impl SupporterManagementSubscriptionSqlTransport for SupporterTransport {
    /// Execute the typed authority-scoped management source query in database order.
    async fn management_subscriptions(
        &mut self,
        read: SupporterManagementPreparedRead,
    ) -> Result<Vec<SupporterManagementSubscriptionRow>, Self::Error> {
        let customer_index = read
            .binds
            .len()
            .checked_sub(6)
            .ok_or(DatabaseError::Projection)?;
        let values = read
            .binds
            .into_iter()
            .enumerate()
            .map(|(index, bind)| match bind {
                SupporterManagementReadBind::Text(value) if index == customer_index => {
                    PgUuid::parse(&value).map(ScopedParameter::Uuid)
                }
                SupporterManagementReadBind::Text(value) => Ok(ScopedParameter::Text(value)),
            })
            .collect::<Result<Vec<_>, _>>()?;
        let parameters = parameter_refs(&values);
        let rows = query_rows(&self.0, &read.sql, &parameters).await?;
        rows.into_iter()
            .map(|row| {
                Ok(SupporterManagementSubscriptionRow {
                    current_period_ends_at_ms: optional_epoch(
                        row.try_get(1).map_err(|_| DatabaseError::Projection)?,
                    )?,
                    customer_id: row
                        .try_get::<_, PgUuid>(2)
                        .map_err(|_| DatabaseError::Projection)?
                        .canonical(),
                    environment: match row
                        .try_get::<_, String>(3)
                        .map_err(|_| DatabaseError::Projection)?
                        .as_str()
                    {
                        "production" => SupporterManagementEnvironment::Production,
                        "sandbox" => SupporterManagementEnvironment::Sandbox,
                        _ => return Err(DatabaseError::Projection),
                    },
                    lifecycle_state: match row
                        .try_get::<_, String>(4)
                        .map_err(|_| DatabaseError::Projection)?
                        .as_str()
                    {
                        "active" => SupporterManagementLifecycleState::Active,
                        "billing-issue" => SupporterManagementLifecycleState::BillingIssue,
                        "cancelled-active" => SupporterManagementLifecycleState::CancelledActive,
                        "grace" => SupporterManagementLifecycleState::Grace,
                        _ => return Err(DatabaseError::Projection),
                    },
                    provider_project_key: row.try_get(7).map_err(|_| DatabaseError::Projection)?,
                    provider_subscription_id: row
                        .try_get(8)
                        .map_err(|_| DatabaseError::Projection)?,
                    store: match row
                        .try_get::<_, String>(13)
                        .map_err(|_| DatabaseError::Projection)?
                        .as_str()
                    {
                        "rc_billing" => SupporterManagementStore::RevenueCatBilling,
                        _ => return Err(DatabaseError::Projection),
                    },
                })
            })
            .collect()
    }
}

/// Hold both fixed-window increments on one retained transaction.
pub(super) struct ManagementAdmission {
    database: Arc<Database>,
    lease: Option<Lease>,
}

impl ManagementAdmission {
    /// Settle one transaction terminal and recycle only confirmed state.
    async fn finish(&mut self, statement: &'static str) -> Result<(), DatabaseError> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.lease.take().ok_or(DatabaseError::Unavailable)?;
        lease
            .bounded(deadline, lease.client().batch_execute(statement))
            .await
            .map_err(|_| DatabaseError::Driver)?;
        self.database.pool.release(lease);
        Ok(())
    }
}

impl SupporterManagementAdmissionDatabase for ManagementAdmission {
    type Error = DatabaseError;

    /// Begin one atomic dual-principal admission transaction.
    async fn begin(&mut self) -> Result<(), Self::Error> {
        if self.lease.is_some() {
            return Err(DatabaseError::Projection);
        }
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.database.checkout(deadline).await?;
        lease
            .bounded(deadline, lease.client().batch_execute("BEGIN"))
            .await
            .map_err(|_| DatabaseError::Driver)?;
        self.lease = Some(lease);
        Ok(())
    }

    /// Failed checkout retains no reusable session.
    async fn discard_failed_begin(&mut self) -> Result<(), Self::Error> {
        self.lease.take();
        Ok(())
    }

    /// Execute only the exact fixed-window upsert with prepared values.
    async fn upsert_window<'a>(
        &'a mut self,
        sql: &'static str,
        params: SupporterManagementWindowParams<'a>,
    ) -> Result<SupporterManagementWindowResult, Self::Error> {
        if sql != UPSERT_SUPPORTER_MANAGEMENT_WINDOW_SQL {
            return Err(DatabaseError::Projection);
        }
        let window = millis_to_time(params.window_start_millis)?;
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.lease.as_ref().ok_or(DatabaseError::Unavailable)?;
        let rows = lease
            .bounded(
                deadline,
                lease.client().query(
                    sql,
                    &[
                        &params.action,
                        &params.principal_kind.as_str(),
                        &params.principal_key,
                        &window,
                        &params.limit,
                    ],
                ),
            )
            .await
            .map_err(|_| DatabaseError::Driver)?;
        let returned_count = rows
            .first()
            .map(|row| row.try_get(0).map_err(|_| DatabaseError::Projection))
            .transpose()?;
        Ok(SupporterManagementWindowResult {
            affected_rows: rows.len() as u64,
            returned_count,
        })
    }

    /// Commit both admitted principals exactly once.
    async fn commit(&mut self) -> Result<(), Self::Error> {
        self.finish("COMMIT").await
    }

    /// Retire a commit-uncertain admission without reuse.
    async fn discard_failed_commit(&mut self) -> Result<(), Self::Error> {
        self.lease.take();
        Ok(())
    }

    /// Roll back both principals after a certain denial.
    async fn rollback(&mut self) -> Result<(), Self::Error> {
        self.finish("ROLLBACK").await
    }

    /// Retire a rollback-uncertain admission without reuse.
    async fn discard_failed_rollback(&mut self) -> Result<(), Self::Error> {
        self.lease.take();
        Ok(())
    }
}

/// Read only the two installed management-action secrets.
pub(super) struct ManagementSecrets;

impl SupporterManagementIpSecretSource for ManagementSecrets {
    /// Return the dedicated action secret without trimming or fallback.
    fn supporter_action_hmac_secret(&mut self) -> Option<String> {
        std::env::var("SUPPORTER_ACTION_HMAC_SECRET").ok()
    }

    /// Return the Node-compatible fallback secret without trimming.
    fn auth0_server_secret(&mut self) -> Option<String> {
        std::env::var("AUTH0_SERVER_SECRET").ok()
    }
}

/// Derive privacy-minimal IP principals through ring HMAC-SHA256.
pub(super) struct ManagementHasher;

impl SupporterManagementIpHasher for ManagementHasher {
    type Error = DatabaseError;

    /// Return the exact lowercase digest without retaining raw IP or secret.
    fn hmac_sha256_hex(
        &mut self,
        secret: &SupporterManagementHmacSecret,
        message: &str,
    ) -> Result<String, Self::Error> {
        let key = hmac::Key::new(hmac::HMAC_SHA256, secret.expose_to_hasher().as_bytes());
        let tag = hmac::sign(&key, message.as_bytes());
        Ok(tag
            .as_ref()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect())
    }
}

impl SupporterPreferenceReadWrite for SupporterTransport {
    type Transaction = PreferenceTransaction;

    /// Begin one independent preference transaction after customer admission.
    async fn begin_preference(&mut self) -> Result<Self::Transaction, Self::Error> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.0.checkout(deadline).await?;
        lease
            .bounded(deadline, lease.client().batch_execute("BEGIN"))
            .await
            .map_err(|_| DatabaseError::Driver)?;
        Ok(PreferenceTransaction {
            database: Arc::clone(&self.0),
            lease: Some(lease),
        })
    }
}

/// Hold one preference transaction until its certain or retired terminal.
pub(super) struct PreferenceTransaction {
    database: Arc<Database>,
    lease: Option<Lease>,
}

impl PreferenceTransaction {
    /// Finish one exact transaction boundary and recycle only confirmed state.
    async fn finish(&mut self, statement: &'static str) -> Result<(), DatabaseError> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.lease.take().ok_or(DatabaseError::Unavailable)?;
        lease
            .bounded(deadline, lease.client().batch_execute(statement))
            .await
            .map_err(|_| DatabaseError::Driver)?;
        self.database.pool.release(lease);
        Ok(())
    }
}

impl SupporterPreferenceTransaction for PreferenceTransaction {
    type Error = DatabaseError;

    /// Lock the currently attached customer instead of trusting the admission receipt.
    async fn lock_customer<'a>(
        &'a mut self,
        sql: &'static str,
        subject: &'a str,
    ) -> Result<Option<RuntimeCustomer>, Self::Error> {
        use ferry_application::persistence::account_deletion_supporter_sql::ACCOUNT_BILLING_CUSTOMER_LOCK_SQL;
        if sql != ACCOUNT_BILLING_CUSTOMER_LOCK_SQL {
            return Err(DatabaseError::Projection);
        }
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.lease.as_ref().ok_or(DatabaseError::Unavailable)?;
        let row = lease
            .bounded(deadline, lease.client().query_opt(sql, &[&subject]))
            .await
            .map_err(|_| DatabaseError::Driver)?;
        row.map(|row| {
            Ok(RuntimeCustomer {
                ads_enabled: row.try_get(0).map_err(|_| DatabaseError::Projection)?,
                id: row
                    .try_get::<_, PgUuid>(2)
                    .map_err(|_| DatabaseError::Projection)?
                    .canonical(),
                generation: row.try_get(3).map_err(|_| DatabaseError::Projection)?,
            })
        })
        .transpose()
    }

    /// Sample one managed timestamp only for a changed preference.
    fn model_timestamp_millis(&mut self) -> i64 {
        now_millis()
    }

    /// Update only the locked customer ID and require one affected row.
    async fn update(
        &mut self,
        sql: &'static str,
        bind: PreferenceUpdate,
    ) -> Result<(), Self::Error> {
        if sql != SUPPORTER_PREFERENCE_UPDATE_SQL {
            return Err(DatabaseError::Projection);
        }
        let customer = PgUuid::parse(&bind.customer_id)?;
        let timestamp = millis_to_time(bind.updated_at_millis)?;
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.lease.as_ref().ok_or(DatabaseError::Unavailable)?;
        let affected = lease
            .bounded(
                deadline,
                lease.client().execute(
                    sql,
                    &[&bind.ads_enabled, &bind.generation, &timestamp, &customer],
                ),
            )
            .await
            .map_err(|_| DatabaseError::Driver)?;
        if affected != 1 {
            return Err(DatabaseError::Projection);
        }
        Ok(())
    }

    /// Commit once and return only confirmed reusable state.
    async fn commit(&mut self) -> Result<(), Self::Error> {
        self.finish("COMMIT").await
    }

    /// Retire a commit-uncertain session without reuse.
    async fn discard_failed_commit(&mut self) -> Result<(), Self::Error> {
        self.lease.take();
        Ok(())
    }

    /// Roll back one certain callback failure.
    async fn rollback(&mut self) -> Result<(), Self::Error> {
        self.finish("ROLLBACK").await
    }

    /// Retire a rollback-uncertain session without reuse.
    async fn discard_failed_rollback(&mut self) -> Result<(), Self::Error> {
        self.lease.take();
        Ok(())
    }
}

/// Adapt one retained account pool to the typed customer-admission transaction.
struct AdmissionDatabase(Arc<Database>);

impl SupporterCustomerAdmissionDatabase for AdmissionDatabase {
    type Error = DatabaseError;
    type Transaction = AdmissionTransaction;

    /// Begin exactly one customer-admission transaction.
    async fn begin(&mut self) -> Result<Self::Transaction, Self::Error> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.0.checkout(deadline).await?;
        lease
            .bounded(deadline, lease.client().batch_execute("BEGIN"))
            .await
            .map_err(|_| DatabaseError::Driver)?;
        Ok(AdmissionTransaction {
            database: Arc::clone(&self.0),
            lease: Some(lease),
        })
    }

    /// A failed checkout has no retained session to retire.
    async fn discard_failed_begin(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }
}

/// Hold one subject-locked customer admission transaction to a certain terminal.
struct AdmissionTransaction {
    database: Arc<Database>,
    lease: Option<Lease>,
}

impl RevocationIdentityEffects for AdmissionTransaction {
    type Error = DatabaseError;

    /// Derive only the HMAC digest used by persisted revocation watermarks.
    fn subject_digest(&mut self, subject: &str) -> Result<Option<[u8; 32]>, Self::Error> {
        self.database
            .revocation_key
            .as_ref()
            .map(|key| {
                hmac::sign(key, subject.as_bytes())
                    .as_ref()
                    .try_into()
                    .map_err(|_| DatabaseError::Projection)
            })
            .transpose()
    }
}

impl RevocationReadEffects for AdmissionTransaction {
    /// Caller transactions never run unrelated expiry cleanup.
    async fn cleanup_expired(&mut self, _now_ms: i64) -> Result<(), Self::Error> {
        Err(DatabaseError::Projection)
    }

    /// Read the locked revocation watermark from the held transaction.
    async fn read(
        &mut self,
        digest: [u8; 32],
        scope: RevocationScope,
    ) -> Result<Option<RevocationWatermark>, Self::Error> {
        use ferry_application::persistence::admin_session_revocation_sql::READ_BY_SUBJECT_HASH_FOR_UPDATE;
        // only the caller-transaction locking scope is valid here
        if scope != (RevocationScope::CallerTransaction { lock: true }) {
            return Err(DatabaseError::Projection);
        }
        let key = subject_hash_key(&digest);
        let key = std::str::from_utf8(&key).map_err(|_| DatabaseError::Projection)?;
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.lease.as_ref().ok_or(DatabaseError::Unavailable)?;
        let row = lease
            .bounded(
                deadline,
                lease
                    .client()
                    .query_opt(READ_BY_SUBJECT_HASH_FOR_UPDATE, &[&key]),
            )
            .await
            .map_err(|_| DatabaseError::Driver)?;
        row.map(|row| {
            Ok(RevocationWatermark {
                expires_at_ms: epoch(row.try_get(0)?)?,
                revoked_after_ms: epoch(row.try_get(1)?)?,
            })
        })
        .transpose()
    }
}

impl SupporterCustomerAdmissionTransaction for AdmissionTransaction {
    type TransactionError = DatabaseError;

    /// Acquire the subject-scoped advisory transaction lock.
    async fn acquire_subject_lock(
        &mut self,
        sql: &'static str,
        first_key: i32,
        second_key: i32,
    ) -> Result<(), Self::TransactionError> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.lease.as_ref().ok_or(DatabaseError::Unavailable)?;
        lease
            .bounded(
                deadline,
                lease.client().query_one(sql, &[&first_key, &second_key]),
            )
            .await
            .map_err(|_| DatabaseError::Driver)?;
        Ok(())
    }

    /// Sample source time at the exact revocation read site.
    fn source_now_millis(&mut self) -> i64 {
        now_millis()
    }

    /// Lock the unique current subject mapping.
    async fn lock_customer<'a>(
        &'a mut self,
        _sql: &'static str,
        subject: &'a str,
    ) -> Result<Option<SupporterAdmissionCustomer>, Self::TransactionError> {
        const SQL: &str = r#"SELECT "adsEnabled", "detachedAt", "id"::text, "runtimeProjectionGeneration", "subject" FROM "SupporterCustomers" WHERE "subject" = $1 FOR UPDATE;"#;
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.lease.as_ref().ok_or(DatabaseError::Unavailable)?;
        let row = lease
            .bounded(deadline, lease.client().query_opt(SQL, &[&subject]))
            .await
            .map_err(|_| DatabaseError::Driver)?;
        row.map(admission_customer).transpose()
    }

    /// Generate one cryptographically random RFC 4122 version-four UUID.
    fn random_uuid_v4(&mut self) -> String {
        let mut bytes = [0_u8; 16];
        ring_rand::SecureRandom::fill(&ring_rand::SystemRandom::new(), &mut bytes)
            .expect("system random UUID");
        bytes[6] = (bytes[6] & 0x0f) | 0x40;
        bytes[8] = (bytes[8] & 0x3f) | 0x80;
        format_uuid(bytes)
    }

    /// Sample one shared model timestamp for both managed columns.
    fn model_timestamp_millis(&mut self) -> i64 {
        now_millis()
    }

    /// Insert one immutable billing customer and decode its exact projection.
    async fn insert_customer(
        &mut self,
        _sql: &'static str,
        bind: SupporterCustomerCreateBind,
    ) -> Result<SupporterAdmissionCustomer, Self::TransactionError> {
        const SQL: &str = r#"INSERT INTO "SupporterCustomers" ("adsEnabled","id","runtimeProjectionGeneration","subject","createdAt","updatedAt") VALUES ($1,$2,$3,$4,$5,$6) RETURNING "adsEnabled","detachedAt","id"::text,"runtimeProjectionGeneration","subject";"#;
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.lease.as_ref().ok_or(DatabaseError::Unavailable)?;
        let id = PgUuid::parse(&bind.id)?;
        let created = millis_to_time(bind.created_at_millis)?;
        let updated = millis_to_time(bind.updated_at_millis)?;
        let row = lease
            .bounded(
                deadline,
                lease.client().query_one(
                    SQL,
                    &[
                        &bind.ads_enabled,
                        &id,
                        &bind.runtime_projection_generation,
                        &bind.subject,
                        &created,
                        &updated,
                    ],
                ),
            )
            .await
            .map_err(|_| DatabaseError::Driver)?;
        admission_customer(row)
    }

    /// Commit once and return only a confirmed session to the pool.
    async fn commit(&mut self) -> Result<(), Self::TransactionError> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.lease.take().ok_or(DatabaseError::Unavailable)?;
        lease
            .bounded(deadline, lease.client().batch_execute("COMMIT"))
            .await
            .map_err(|_| DatabaseError::Driver)?;
        self.database.pool.release(lease);
        Ok(())
    }

    /// Drop an ambiguous commit session without reuse.
    async fn discard_failed_commit(&mut self) -> Result<(), Self::TransactionError> {
        self.lease.take();
        Ok(())
    }

    /// Roll back a certain application failure.
    async fn rollback(&mut self) -> Result<(), Self::TransactionError> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.lease.take().ok_or(DatabaseError::Unavailable)?;
        lease
            .bounded(deadline, lease.client().batch_execute("ROLLBACK"))
            .await
            .map_err(|_| DatabaseError::Driver)?;
        self.database.pool.release(lease);
        Ok(())
    }

    /// Drop a rollback-uncertain session without reuse.
    async fn discard_failed_rollback(&mut self) -> Result<(), Self::TransactionError> {
        self.lease.take();
        Ok(())
    }
}

/// Decode one settings model row with ordered JSONB values.
fn settings_row(row: tokio_postgres::Row) -> Result<UserSettingsSqlRow, DatabaseError> {
    let Jsonb(metadata) = row.try_get(0).map_err(|_| DatabaseError::Projection)?;
    let Jsonb(favorites) = row.try_get(1).map_err(|_| DatabaseError::Projection)?;
    let OrderedJson::Array(favorites) = favorites else {
        return Err(DatabaseError::Projection);
    };
    let favorite_route_ids = favorites
        .into_iter()
        .map(|value| match value {
            OrderedJson::String(value) => Ok(value),
            _ => Err(DatabaseError::Projection),
        })
        .collect::<Result<_, _>>()?;
    Ok(UserSettingsSqlRow {
        app_metadata: json_to_alert_object(metadata)?,
        favorite_route_ids,
        subject: row.try_get(2).map_err(|_| DatabaseError::Projection)?,
        created_at: UserSettingsSqlTimestamp {
            unix_micros: time_to_micros(row.try_get(3).map_err(|_| DatabaseError::Projection)?)?,
        },
        updated_at: UserSettingsSqlTimestamp {
            unix_micros: time_to_micros(row.try_get(4).map_err(|_| DatabaseError::Projection)?)?,
        },
    })
}

/// Decode one supporter customer projection returned inside admission.
fn admission_customer(
    row: tokio_postgres::Row,
) -> Result<SupporterAdmissionCustomer, DatabaseError> {
    Ok(SupporterAdmissionCustomer {
        ads_enabled: row.try_get(0).map_err(|_| DatabaseError::Projection)?,
        detached_at_millis: optional_epoch(row.try_get(1).map_err(|_| DatabaseError::Projection)?)?,
        id: row.try_get(2).map_err(|_| DatabaseError::Projection)?,
        runtime_projection_generation: row.try_get(3).map_err(|_| DatabaseError::Projection)?,
        subject: row.try_get(4).map_err(|_| DatabaseError::Projection)?,
    })
}

/// Query one optional row with a fresh bounded lease.
async fn query_opt(
    database: &Database,
    sql: &str,
    parameters: &[&(dyn ToSql + Sync)],
) -> Result<Option<tokio_postgres::Row>, DatabaseError> {
    let deadline = Instant::now() + OPERATION_LIMIT;
    let lease = database.checkout(deadline).await?;
    let row = lease
        .bounded(deadline, lease.client().query_opt(sql, parameters))
        .await
        .map_err(|_| DatabaseError::Driver)?;
    database.pool.release(lease);
    Ok(row)
}

/// Query ordered rows with a fresh bounded lease.
async fn query_rows(
    database: &Database,
    sql: &str,
    parameters: &[&(dyn ToSql + Sync)],
) -> Result<Vec<tokio_postgres::Row>, DatabaseError> {
    let deadline = Instant::now() + OPERATION_LIMIT;
    let lease = database.checkout(deadline).await?;
    let rows = lease
        .bounded(deadline, lease.client().query(sql, parameters))
        .await
        .map_err(|_| DatabaseError::Driver)?;
    database.pool.release(lease);
    Ok(rows)
}

/// Own one dynamic supporter parameter with its exact PostgreSQL type.
enum ScopedParameter {
    Text(String),
    Uuid(PgUuid),
}

/// Convert typed source values to prepared dynamic-query parameters.
fn scoped_parameters(
    query: &ScopedRead,
    entitlement: bool,
) -> Result<Vec<ScopedParameter>, DatabaseError> {
    let customer_index = query
        .values
        .len()
        .checked_sub(if entitlement { 2 } else { 1 })
        .ok_or(DatabaseError::Projection)?;
    query
        .values
        .iter()
        .enumerate()
        .map(|(index, value)| {
            // bind only the known customer slot as UUID
            if index == customer_index {
                PgUuid::parse(value).map(ScopedParameter::Uuid)
            } else {
                Ok(ScopedParameter::Text(value.clone()))
            }
        })
        .collect()
}

/// Borrow one homogeneous trait-object slice from owned scoped parameters.
fn parameter_refs(parameters: &[ScopedParameter]) -> Vec<&(dyn ToSql + Sync)> {
    parameters
        .iter()
        .map(|parameter| match parameter {
            ScopedParameter::Text(value) => value as &(dyn ToSql + Sync),
            ScopedParameter::Uuid(value) => value as &(dyn ToSql + Sync),
        })
        .collect()
}

/// Parse one exact generated supporter enum literal.
fn parse<T>(value: String, parser: impl FnOnce(&str) -> Option<T>) -> Result<T, DatabaseError> {
    parser(&value).ok_or(DatabaseError::Projection)
}

/// Read canonical route terminal groups from the checked-in WSF topology.
fn route_terminal_groups() -> Vec<Vec<String>> {
    let value: serde_json::Value = serde_json::from_str(ROUTE_DATA).expect("wsf-core JSON");
    value
        .get("routes")
        .and_then(serde_json::Value::as_object)
        .expect("wsf-core routes")
        .values()
        .map(|route| {
            route
                .get("terminalIds")
                .and_then(serde_json::Value::as_array)
                .expect("route terminalIds")
                .iter()
                .map(|id| id.as_str().expect("terminal id").to_owned())
                .collect()
        })
        .collect()
}

/// Preserve arbitrary JSON property order through the JSONB transport.
#[derive(Clone, Debug, PartialEq)]
enum OrderedJson {
    Null,
    Boolean(bool),
    Number(f64),
    String(String),
    Array(Vec<OrderedJson>),
    Object(Vec<(String, OrderedJson)>),
}

impl<'de> Deserialize<'de> for OrderedJson {
    /// Decode through an ordered visitor instead of serde_json's map container.
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        deserializer.deserialize_any(OrderedJsonVisitor)
    }
}

struct OrderedJsonVisitor;

impl<'de> Visitor<'de> for OrderedJsonVisitor {
    type Value = OrderedJson;

    /// Describe the accepted complete JSON value family.
    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a JSON value")
    }

    /// Preserve null.
    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(OrderedJson::Null)
    }

    /// Preserve booleans.
    fn visit_bool<E>(self, value: bool) -> Result<Self::Value, E> {
        Ok(OrderedJson::Boolean(value))
    }

    /// Preserve signed numeric values with JavaScript precision.
    fn visit_i64<E>(self, value: i64) -> Result<Self::Value, E> {
        Ok(OrderedJson::Number(value as f64))
    }

    /// Preserve unsigned numeric values with JavaScript precision.
    fn visit_u64<E>(self, value: u64) -> Result<Self::Value, E> {
        Ok(OrderedJson::Number(value as f64))
    }

    /// Preserve floating numeric values.
    fn visit_f64<E>(self, value: f64) -> Result<Self::Value, E> {
        Ok(OrderedJson::Number(value))
    }

    /// Preserve borrowed strings as owned values.
    fn visit_str<E>(self, value: &str) -> Result<Self::Value, E> {
        Ok(OrderedJson::String(value.to_owned()))
    }

    /// Preserve string ownership.
    fn visit_string<E>(self, value: String) -> Result<Self::Value, E> {
        Ok(OrderedJson::String(value))
    }

    /// Preserve array order recursively.
    fn visit_seq<A>(self, mut sequence: A) -> Result<Self::Value, A::Error>
    where
        A: SeqAccess<'de>,
    {
        let mut values = Vec::new();
        // consume every array member in source order
        while let Some(value) = sequence.next_element()? {
            values.push(value);
        }
        Ok(OrderedJson::Array(values))
    }

    /// Preserve object entry order recursively.
    fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
    where
        A: MapAccess<'de>,
    {
        let mut fields = Vec::new();
        // consume every object property in source order
        while let Some((name, value)) = map.next_entry()? {
            fields.push((name, value));
        }
        Ok(OrderedJson::Object(fields))
    }
}

impl Serialize for OrderedJson {
    /// Encode ordered objects without substituting a map implementation.
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match self {
            Self::Null => serializer.serialize_unit(),
            Self::Boolean(value) => serializer.serialize_bool(*value),
            Self::Number(value) => serializer.serialize_f64(*value),
            Self::String(value) => serializer.serialize_str(value),
            Self::Array(values) => {
                let mut sequence = serializer.serialize_seq(Some(values.len()))?;
                // serialize each array member in source order
                for value in values {
                    sequence.serialize_element(value)?;
                }
                sequence.end()
            }
            Self::Object(fields) => {
                let mut map = serializer.serialize_map(Some(fields.len()))?;
                // serialize each property in source order
                for (name, value) in fields {
                    map.serialize_entry(name, value)?;
                }
                map.end()
            }
        }
    }
}

/// Bind and decode PostgreSQL JSON or JSONB without enabling a second crate feature.
#[derive(Debug)]
struct Jsonb(OrderedJson);

impl<'a> FromSql<'a> for Jsonb {
    /// Decode the JSONB version prefix before ordered JSON parsing.
    fn from_sql(
        ty: &Type,
        raw: &'a [u8],
    ) -> Result<Self, Box<dyn std::error::Error + Sync + Send>> {
        let json = if *ty == Type::JSONB {
            // only PostgreSQL JSONB version one is supported
            if raw.first() != Some(&1) {
                return Err("unsupported JSONB version".into());
            }
            &raw[1..]
        } else {
            raw
        };
        Ok(Self(serde_json::from_slice(json)?))
    }

    /// Accept only the two native JSON wire types.
    fn accepts(ty: &Type) -> bool {
        *ty == Type::JSON || *ty == Type::JSONB
    }
}

impl ToSql for Jsonb {
    /// Encode JSONB with its required version prefix.
    fn to_sql(
        &self,
        ty: &Type,
        output: &mut BytesMut,
    ) -> Result<IsNull, Box<dyn std::error::Error + Sync + Send>> {
        // prefix only the binary JSONB representation
        if *ty == Type::JSONB {
            output.extend_from_slice(&[1]);
        }
        serde_json::to_writer((&mut *output).writer(), &self.0)?;
        Ok(IsNull::No)
    }

    /// Accept only the two native JSON wire types.
    fn accepts(ty: &Type) -> bool {
        *ty == Type::JSON || *ty == Type::JSONB
    }

    to_sql_checked!();
}

/// Bind UUID values without adding a duplicate UUID dependency.
#[derive(Debug)]
struct PgUuid([u8; 16]);

impl PgUuid {
    /// Parse one canonical or compact hexadecimal UUID.
    fn parse(value: &str) -> Result<Self, DatabaseError> {
        let compact: String = value
            .chars()
            .filter(|character| *character != '-')
            .collect();
        // a UUID is exactly sixteen hexadecimal bytes
        if compact.len() != 32 {
            return Err(DatabaseError::Projection);
        }
        let mut bytes = [0_u8; 16];
        // decode each complete hexadecimal pair
        for (index, byte) in bytes.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&compact[index * 2..index * 2 + 2], 16)
                .map_err(|_| DatabaseError::Projection)?;
        }
        Ok(Self(bytes))
    }

    /// Format one native UUID in canonical lowercase form.
    fn canonical(self) -> String {
        let value = self.0;
        format!(
            "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
            value[0],
            value[1],
            value[2],
            value[3],
            value[4],
            value[5],
            value[6],
            value[7],
            value[8],
            value[9],
            value[10],
            value[11],
            value[12],
            value[13],
            value[14],
            value[15]
        )
    }
}

impl<'a> FromSql<'a> for PgUuid {
    /// Decode only the native sixteen-byte UUID representation.
    fn from_sql(
        ty: &Type,
        raw: &'a [u8],
    ) -> Result<Self, Box<dyn std::error::Error + Sync + Send>> {
        if *ty != Type::UUID || raw.len() != 16 {
            return Err(Box::new(std::io::Error::other("invalid UUID projection")));
        }
        let mut bytes = [0_u8; 16];
        bytes.copy_from_slice(raw);
        Ok(Self(bytes))
    }

    /// Accept only the native UUID type.
    fn accepts(ty: &Type) -> bool {
        *ty == Type::UUID
    }
}

impl ToSql for PgUuid {
    /// Write the native sixteen-byte UUID representation.
    fn to_sql(
        &self,
        _ty: &Type,
        output: &mut BytesMut,
    ) -> Result<IsNull, Box<dyn std::error::Error + Sync + Send>> {
        output.extend_from_slice(&self.0);
        Ok(IsNull::No)
    }

    /// Accept only the native UUID type.
    fn accepts(ty: &Type) -> bool {
        *ty == Type::UUID
    }

    to_sql_checked!();
}

/// Convert ordered JSONB into the metadata normalizer's exact carrier.
fn json_to_alert_object(value: OrderedJson) -> Result<AlertMetadataJsonObject, DatabaseError> {
    let OrderedJson::Object(fields) = value else {
        return Err(DatabaseError::Projection);
    };
    Ok(AlertMetadataJsonObject::new(
        fields
            .into_iter()
            .map(|(name, value)| Ok((name, json_to_alert(value)?)))
            .collect::<Result<_, DatabaseError>>()?,
    ))
}

/// Convert one ordered JSON value into the metadata normalizer's carrier.
fn json_to_alert(value: OrderedJson) -> Result<AlertMetadataJsonValue, DatabaseError> {
    Ok(match value {
        OrderedJson::Null => AlertMetadataJsonValue::Null,
        OrderedJson::Boolean(value) => AlertMetadataJsonValue::Bool(value),
        OrderedJson::Number(value) if value.is_finite() => AlertMetadataJsonValue::Number(value),
        OrderedJson::Number(_) => return Err(DatabaseError::Projection),
        OrderedJson::String(value) => AlertMetadataJsonValue::String(value),
        OrderedJson::Array(values) => AlertMetadataJsonValue::Array(
            values
                .into_iter()
                .map(json_to_alert)
                .collect::<Result<_, _>>()?,
        ),
        OrderedJson::Object(fields) => {
            AlertMetadataJsonValue::Object(AlertMetadataJsonObject::new(
                fields
                    .into_iter()
                    .map(|(name, value)| Ok((name, json_to_alert(value)?)))
                    .collect::<Result<_, DatabaseError>>()?,
            ))
        }
    })
}

/// Convert normalized metadata to the ordered JSONB bind carrier.
fn alert_object_to_json(value: &AlertMetadataJsonObject) -> OrderedJson {
    OrderedJson::Object(
        value
            .entries()
            .iter()
            .map(|(name, value)| (name.clone(), alert_to_json(value)))
            .collect(),
    )
}

/// Convert one normalized metadata value to ordered JSON.
fn alert_to_json(value: &AlertMetadataJsonValue) -> OrderedJson {
    match value {
        AlertMetadataJsonValue::Null => OrderedJson::Null,
        AlertMetadataJsonValue::Bool(value) => OrderedJson::Boolean(*value),
        AlertMetadataJsonValue::Number(value) => OrderedJson::Number(*value),
        AlertMetadataJsonValue::String(value) => OrderedJson::String(value.clone()),
        AlertMetadataJsonValue::Array(values) => {
            OrderedJson::Array(values.iter().map(alert_to_json).collect())
        }
        AlertMetadataJsonValue::Object(value) => alert_object_to_json(value),
    }
}

/// Convert one ordered JSON value into the supporter authority carrier.
fn authority_json(value: OrderedJson) -> AuthorityJson {
    match value {
        OrderedJson::Null => AuthorityJson::Null,
        OrderedJson::Boolean(value) => AuthorityJson::Boolean(value),
        OrderedJson::Number(value) => AuthorityJson::Number(value),
        OrderedJson::String(value) => AuthorityJson::String(value),
        OrderedJson::Array(values) => {
            AuthorityJson::Array(values.into_iter().map(authority_json).collect())
        }
        OrderedJson::Object(fields) => AuthorityJson::Object(
            fields
                .into_iter()
                .map(|(name, value)| (name, authority_json(value)))
                .collect(),
        ),
    }
}

/// Sample a signed Unix millisecond clock.
fn now_millis() -> i64 {
    time_to_millis(SystemTime::now()).expect("system clock in JavaScript range")
}

/// Sample a signed Unix microsecond clock.
fn now_micros() -> i64 {
    time_to_micros(SystemTime::now()).expect("system clock in PostgreSQL range")
}

/// Convert signed milliseconds to a typed PostgreSQL timestamp.
fn millis_to_time(value: i64) -> Result<SystemTime, DatabaseError> {
    signed_time(value, 1_000)
}

/// Convert signed microseconds to a typed PostgreSQL timestamp.
fn micros_to_time(value: i64) -> Result<SystemTime, DatabaseError> {
    signed_time(value, 1_000_000)
}

/// Convert one signed epoch unit count without wrapping.
fn signed_time(value: i64, units_per_second: u64) -> Result<SystemTime, DatabaseError> {
    let units = value.unsigned_abs();
    let seconds = units / units_per_second;
    let nanos = (units % units_per_second) * (1_000_000_000 / units_per_second);
    let duration = Duration::new(seconds, nanos as u32);
    // preserve signed epochs on either side of Unix zero
    if value < 0 {
        UNIX_EPOCH.checked_sub(duration)
    } else {
        UNIX_EPOCH.checked_add(duration)
    }
    .ok_or(DatabaseError::Projection)
}

/// Convert one PostgreSQL timestamp to signed Unix milliseconds.
fn epoch(value: SystemTime) -> Result<i64, DatabaseError> {
    time_to_millis(value)
}

/// Convert one nullable PostgreSQL timestamp to signed Unix milliseconds.
fn optional_epoch(value: Option<SystemTime>) -> Result<Option<i64>, DatabaseError> {
    value.map(epoch).transpose()
}

/// Convert one timestamp to signed Unix milliseconds.
fn time_to_millis(value: SystemTime) -> Result<i64, DatabaseError> {
    let units = match value.duration_since(UNIX_EPOCH) {
        Ok(offset) => i128::try_from(offset.as_millis()).map_err(|_| DatabaseError::Projection)?,
        Err(error) => {
            -i128::try_from(error.duration().as_millis()).map_err(|_| DatabaseError::Projection)?
        }
    };
    i64::try_from(units).map_err(|_| DatabaseError::Projection)
}

/// Convert one timestamp to signed Unix microseconds.
fn time_to_micros(value: SystemTime) -> Result<i64, DatabaseError> {
    let units = match value.duration_since(UNIX_EPOCH) {
        Ok(offset) => i128::try_from(offset.as_micros()).map_err(|_| DatabaseError::Projection)?,
        Err(error) => {
            -i128::try_from(error.duration().as_micros()).map_err(|_| DatabaseError::Projection)?
        }
    };
    i64::try_from(units).map_err(|_| DatabaseError::Projection)
}

/// Format one UUID byte array without allocating intermediate hexadecimal text.
fn format_uuid(bytes: [u8; 16]) -> String {
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0],
        bytes[1],
        bytes[2],
        bytes[3],
        bytes[4],
        bytes[5],
        bytes[6],
        bytes[7],
        bytes[8],
        bytes[9],
        bytes[10],
        bytes[11],
        bytes[12],
        bytes[13],
        bytes[14],
        bytes[15]
    )
}
