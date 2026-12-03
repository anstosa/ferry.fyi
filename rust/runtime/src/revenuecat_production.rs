//! Bind RevenueCat provider reads and durable reconciliation to production owners.

use super::{
    fixture_https::{Authority, HttpsClient, HttpsResponse},
    postgres::{Lease, Pool, ReadinessDatabase},
};
use bytes::BytesMut;
use ferry_application::{
    contract::generated_supporter::{
        SupporterAccessState, SupporterEnvironment, SupporterLifecycleState, SupporterPlanInterval,
        SupporterStore,
    },
    persistence::{
        revenuecat_subscription_normalization::RevenueCatScalarRuntime,
        revenuecat_subscriptions_source::{
            REVENUECAT_ORIGIN, RevenueCatListRequest, RevenueCatListResponse,
            RevenueCatSubscriptionSource, list_revenuecat_subscriptions,
        },
        revenuecat_webhook_processor::{
            COUNT_TARGETS_SQL, FIND_EVENT_SQL, FIND_TARGETS_SQL, FIND_WORK_SQL,
            RevenueCatProcessorBind, RevenueCatProcessorStatement, RevenueCatWebhookEvent,
            RevenueCatWebhookProcessorStore, RevenueCatWebhookStatus, RevenueCatWebhookTarget,
            process_revenuecat_webhook_event,
        },
        supporter_pending_recovery::{
            DUE_RECONCILE_WORK_SQL, DUE_WEBHOOK_EVENT_SQL, PendingSupporterRecoveryStore,
            process_pending_supporter_work,
        },
        supporter_reconcile_commit::{
            LOCK_CUSTOMER_SQL, LOCK_ENTITLEMENT_SQL, LOCK_SUBSCRIPTIONS_SQL, ReconcileCommitBind,
            ReconcileCommitCustomer, ReconcileCommitEntitlement, ReconcileCommitStatement,
            ReconcileCommitWork, SupporterReconcileCommitStore,
            SupporterReconcileCommitTransaction, commit_supporter_reconcile,
        },
        supporter_reconcile_lease::{
            LOCK_WORK_SQL, LeaseBind, LeaseUpdate, ReconcileLease, ReconcileLeaseKey,
            ReconcileLeaseRow, ReconcileLeaseStore, ReconcileLeaseTransaction, ReconcileRunStore,
        },
        supporter_reconcile_projection::{ReconcileStoredSubscription, ReconcileSubscription},
        supporter_reconcile_request::{
            SUPPORTER_RECONCILE_FIND_SQL, SUPPORTER_RECONCILE_INSERT_SQL,
            SUPPORTER_RECONCILE_LOCK_SQL, SupporterReconcileBind, SupporterReconcileCreateBind,
            SupporterReconcileFindOrCreate, SupporterReconcileRequestDatabase,
            SupporterReconcileRequestTransaction, SupporterReconcileScope, SupporterReconcileState,
            SupporterReconcileUpdate, SupporterReconcileWork,
        },
        supporter_runtime_read::AuthorityJson,
    },
};
use hyper::Uri;
use ring::rand::{SecureRandom, SystemRandom};
use rustls::RootCertStore;
use serde_json::Value;
use std::{
    cmp::Ordering,
    error::Error,
    fmt, io,
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{task::JoinSet, time::Instant};
use tokio_postgres::{
    Row,
    types::{FromSql, IsNull, ToSql, Type, to_sql_checked},
};

const OPERATION_LIMIT: Duration = Duration::from_secs(10);
const MAX_PROVIDER_BODY: usize = 2 * 1024 * 1024;

/// Collapse private provider and database details into stable runtime phases.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum RuntimeError {
    Configuration,
    Provider,
    Database,
    Projection,
    Unavailable,
}

/// Own fixed provider configuration without exposing either credential in diagnostics.
#[derive(Clone)]
struct Provider {
    client: HttpsClient,
    project_id: Arc<str>,
    secret: Arc<str>,
}

/// Retain one bounded provider response through its JSON body read.
struct ProviderResponse {
    response: HttpsResponse,
    deadline: Instant,
}

impl RevenueCatListResponse for ProviderResponse {
    type Error = RuntimeError;

    /// Read the actual response status without consuming its representation.
    fn status(&self) -> u16 {
        self.response.status().as_u16()
    }

    /// Decode one bounded JSON representation without accepting content coding.
    async fn json(self) -> Result<AuthorityJson, Self::Error> {
        let body = self
            .response
            .body(MAX_PROVIDER_BODY, self.deadline)
            .await
            .map_err(|_| RuntimeError::Provider)?;
        let value: Value = serde_json::from_slice(&body).map_err(|_| RuntimeError::Projection)?;
        Ok(authority_json(value))
    }
}

impl RevenueCatScalarRuntime for Provider {
    type Error = RuntimeError;

    /// Reproduce JavaScript String coercion for the decoded JSON value family.
    fn js_string(&mut self, value: Option<&AuthorityJson>) -> Result<String, Self::Error> {
        Ok(js_string(value))
    }

    /// Parse the provider's ISO date values with ECMAScript-compatible UTC offsets.
    fn date_parse_millis(&mut self, value: &str) -> Option<i64> {
        parse_iso_millis(value)
    }
}

impl RevenueCatSubscriptionSource for Provider {
    type Response = ProviderResponse;

    /// Return the startup-validated project identifier for this operation.
    fn project_id_value(&mut self) -> Option<String> {
        Some(self.project_id.to_string())
    }

    /// Return the retained secret only at the typed authorization boundary.
    fn secret_value(&mut self) -> Option<String> {
        Some(self.secret.to_string())
    }

    /// Send only the typed fixed-origin GET under its original provider deadline.
    async fn fetch(
        &mut self,
        request: RevenueCatListRequest,
    ) -> Result<Self::Response, Self::Error> {
        if request.method != "GET"
            || request.accept != "application/json"
            || request.timeout_millis != 10_000
            || !request.url.starts_with(REVENUECAT_ORIGIN)
        {
            return Err(RuntimeError::Configuration);
        }
        let absolute: Uri = request
            .url
            .parse()
            .map_err(|_| RuntimeError::Configuration)?;
        if absolute.scheme_str() != Some("https")
            || absolute.authority().map(|value| value.as_str()) != Some("api.revenuecat.com")
        {
            return Err(RuntimeError::Configuration);
        }
        let target: Uri = absolute
            .path_and_query()
            .ok_or(RuntimeError::Configuration)?
            .as_str()
            .parse()
            .map_err(|_| RuntimeError::Configuration)?;
        let deadline = Instant::now() + Duration::from_millis(u64::from(request.timeout_millis));
        let response = self
            .client
            .get_revenuecat_json(
                target,
                request
                    .authorization
                    .expose_for_transport()
                    .strip_prefix("Bearer ")
                    .ok_or(RuntimeError::Configuration)?,
                deadline,
            )
            .await
            .map_err(|_| RuntimeError::Provider)?;
        Ok(ProviderResponse { response, deadline })
    }

    /// Extract only the cursor from a returned URL without granting fetch authority.
    fn starting_after_from_url(&mut self, value: &str, base: &'static str) -> Option<String> {
        let absolute = if value.starts_with("https://") {
            value.to_owned()
        } else if value.starts_with('/') {
            format!("{base}{value}")
        } else {
            format!("{base}/{value}")
        };
        let uri: Uri = absolute.parse().ok()?;
        uri.query()?.split('&').find_map(|part| {
            let (name, value) = part.split_once('=')?;
            (name == "starting_after").then(|| percent_decode(value))
        })
    }
}

impl Provider {
    /// Build a live provider only from complete bounded configuration and trusted roots.
    fn production(roots: RootCertStore) -> Result<Option<Self>, RuntimeError> {
        let project_id = optional_environment("REVENUECAT_PROJECT_ID");
        let secret = optional_environment("REVENUECAT_V2_SECRET_API_KEY");
        match (project_id, secret) {
            (None, None) => Ok(None),
            (Some(project_id), Some(secret)) => Ok(Some(Self {
                client: HttpsClient::production_revenuecat(roots)
                    .map_err(|_| RuntimeError::Configuration)?,
                project_id: project_id.into(),
                secret: secret.into(),
            })),
            // Node reads provider config lazily; incomplete config leaves mutations inert
            _ => Ok(None),
        }
    }

    /// Bind a synthetic provider to one reviewed loopback TLS endpoint.
    fn fixture(
        endpoint: SocketAddr,
        roots: RootCertStore,
        project_id: String,
        secret: String,
    ) -> Result<Self, RuntimeError> {
        if project_id.is_empty()
            || secret.is_empty()
            || project_id.len() > 4096
            || secret.len() > 4096
            || project_id.contains(['\r', '\n'])
            || secret.contains(['\r', '\n'])
        {
            return Err(RuntimeError::Configuration);
        }
        Ok(Self {
            client: HttpsClient::new(endpoint, roots, Authority::RevenueCat)
                .map_err(|_| RuntimeError::Configuration)?,
            project_id: project_id.into(),
            secret: secret.into(),
        })
    }

    /// Execute one typed management request through the same fixed provider authority.
    async fn management_request(
        &self,
        url: &str,
        authorization: &str,
    ) -> Result<(u16, Option<String>, Option<String>), RuntimeError> {
        let absolute: Uri = url.parse().map_err(|_| RuntimeError::Configuration)?;
        let expected_prefix = format!(
            "/v2/projects/{}/subscriptions/",
            encode_path(&self.project_id)
        );
        if absolute.scheme_str() != Some("https")
            || absolute.authority().map(|value| value.as_str()) != Some("api.revenuecat.com")
            || !absolute.path().starts_with(&expected_prefix)
            || !absolute.path().ends_with("/authenticated_management_url")
            || absolute.query().is_some()
        {
            return Err(RuntimeError::Configuration);
        }
        let api_key = authorization
            .strip_prefix("Bearer ")
            .filter(|value| *value == self.secret.as_ref())
            .ok_or(RuntimeError::Configuration)?;
        let target: Uri = absolute
            .path_and_query()
            .ok_or(RuntimeError::Configuration)?
            .as_str()
            .parse()
            .map_err(|_| RuntimeError::Configuration)?;
        let deadline = Instant::now() + OPERATION_LIMIT;
        let response = self
            .client
            .get_revenuecat_json(target, api_key, deadline)
            .await
            .map_err(|_| RuntimeError::Provider)?;
        let status = response.status().as_u16();
        if !(200..300).contains(&status) {
            return Ok((status, None, None));
        }
        let body = response
            .body(MAX_PROVIDER_BODY, deadline)
            .await
            .map_err(|_| RuntimeError::Provider)?;
        let value: Value = serde_json::from_slice(&body).map_err(|_| RuntimeError::Projection)?;
        let url = value.get("url").and_then(Value::as_str).map(str::to_owned);
        let management_url = value
            .get("management_url")
            .and_then(Value::as_str)
            .map(str::to_owned);
        Ok((status, url, management_url))
    }
}

/// Own every physical session and detached processor started by this runtime.
#[derive(Clone)]
pub(super) struct Runtime(Arc<RuntimeInner>);

struct RuntimeInner {
    pool: Arc<Pool>,
    provider: Provider,
    tasks: Mutex<JoinSet<()>>,
}

impl Runtime {
    /// Enable production reconciliation only when the complete provider config is installed.
    pub(super) fn production(
        database: &ReadinessDatabase,
        roots: RootCertStore,
    ) -> Result<Option<Self>, RuntimeError> {
        let Some(provider) = Provider::production(roots)? else {
            return Ok(None);
        };
        Ok(Some(Self(Arc::new(RuntimeInner {
            pool: Arc::new(database.pool(8)),
            provider,
            tasks: Mutex::new(JoinSet::new()),
        }))))
    }

    /// Enable the same physical runtime only against disposable PostgreSQL and loopback TLS.
    pub(super) fn fixture(
        database: &ReadinessDatabase,
        endpoint: SocketAddr,
        roots: RootCertStore,
        project_id: String,
        secret: String,
    ) -> Result<Self, RuntimeError> {
        database
            .require_fixture()
            .map_err(|_| RuntimeError::Configuration)?;
        let provider = Provider::fixture(endpoint, roots, project_id, secret)?;
        Ok(Self(Arc::new(RuntimeInner {
            pool: Arc::new(database.pool(8)),
            provider,
            tasks: Mutex::new(JoinSet::new()),
        })))
    }

    /// Return one independent store sharing the physical pool and fixed provider.
    pub(super) fn store(&self) -> Store {
        Store(self.clone())
    }

    /// Start one durable event processor after the HTTP acknowledgement was written.
    pub(super) fn defer_event(&self, event_id: String) {
        let mut store = self.store();
        let mut tasks = self.0.tasks.lock().expect("RevenueCat tasks");
        // reap completed tasks before retaining another processor
        while tasks.try_join_next().is_some() {}
        tasks.spawn(async move {
            let _ = process_revenuecat_webhook_event(&mut store, &event_id).await;
        });
    }

    /// Execute one admitted fixed-origin management request.
    pub(super) async fn management_request(
        &self,
        url: &str,
        authorization: &str,
    ) -> Result<(u16, Option<String>, Option<String>), RuntimeError> {
        self.0.provider.management_request(url, authorization).await
    }

    /// Run one source-bounded recovery batch for the scheduler's admitted cadence.
    pub(super) async fn recover_pending(&self) -> Result<(), RuntimeError> {
        let mut store = self.store();
        process_pending_supporter_work(&mut store)
            .await
            .map(|_| ())
            .map_err(|_| RuntimeError::Database)
    }

    /// Drain admitted processors before closing their shared pool.
    pub(super) async fn close(&self) {
        let mut tasks = std::mem::take(&mut *self.0.tasks.lock().expect("RevenueCat tasks"));
        // wait for every already-admitted processor terminal
        while tasks.join_next().await.is_some() {}
        self.0.pool.close().await;
    }
}

/// Supply one independently mutable typed SQL and provider owner.
#[derive(Clone)]
pub(super) struct Store(Runtime);

/// Retain one physical transaction until its exact terminal boundary.
pub(super) struct Transaction {
    pool: Arc<Pool>,
    lease: Option<Lease>,
}

impl Transaction {
    /// Borrow the checked-out session only while the transaction is live.
    fn lease(&self) -> Result<&Lease, RuntimeError> {
        self.lease.as_ref().ok_or(RuntimeError::Unavailable)
    }

    /// Execute one dynamic typed statement under the shared operation budget.
    async fn execute(
        &self,
        sql: &str,
        parameters: &[&(dyn ToSql + Sync)],
    ) -> Result<u64, RuntimeError> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        self.lease()?
            .bounded(deadline, self.lease()?.client().execute(sql, parameters))
            .await
            .map_err(|_| RuntimeError::Database)
    }

    /// Finish a transaction and release only a confirmed reusable session.
    async fn finish(&mut self, sql: &'static str) -> Result<(), RuntimeError> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.lease.take().ok_or(RuntimeError::Unavailable)?;
        lease
            .bounded(deadline, lease.client().batch_execute(sql))
            .await
            .map_err(|_| RuntimeError::Database)?;
        self.pool.release(lease);
        Ok(())
    }
}

impl ReconcileLeaseTransaction for Transaction {
    type Error = RuntimeError;

    /// Lock and project the exact reconcile work row.
    async fn lock_work<'a>(
        &'a mut self,
        sql: &'static str,
        key: &'a ReconcileLeaseKey,
    ) -> Result<Option<ReconcileLeaseRow>, Self::Error> {
        if sql != LOCK_WORK_SQL {
            return Err(RuntimeError::Projection);
        }
        let customer = SqlUuid::parse(&key.customer_id)?;
        let deadline = Instant::now() + OPERATION_LIMIT;
        let row = self
            .lease()?
            .bounded(
                deadline,
                self.lease()?.client().query_opt(
                    sql,
                    &[
                        &customer,
                        &key.environment.as_str(),
                        &key.provider_project_key,
                    ],
                ),
            )
            .await
            .map_err(|_| RuntimeError::Database)?;
        row.map(project_lease_row).transpose()
    }

    /// Sample the wall clock at the typed lease boundary.
    fn now_millis(&mut self) -> i64 {
        now_millis()
    }

    /// Produce a cryptographically random UUID v4 for the lease fence.
    fn random_uuid_v4(&mut self) -> Result<String, Self::Error> {
        random_uuid()
    }

    /// Sample the managed model clock independently.
    fn model_timestamp_millis(&mut self) -> i64 {
        now_millis()
    }

    /// Execute the typed lease update with exact bind order.
    async fn update_work(&mut self, update: LeaseUpdate) -> Result<(), Self::Error> {
        let values = lease_values(&update.binds)?;
        let refs = sql_refs(&values);
        Transaction::execute(self, &update.sql, &refs)
            .await
            .map(|_| ())
    }

    /// Commit once and return a confirmed session to the pool.
    async fn commit(&mut self) -> Result<(), Self::Error> {
        self.finish("COMMIT").await
    }

    /// Drop an ambiguous transaction without reusing its session.
    async fn discard_failed_commit(&mut self) -> Result<(), Self::Error> {
        self.lease.take();
        Ok(())
    }

    /// Roll back once and release only the confirmed session.
    async fn rollback(&mut self) -> Result<(), Self::Error> {
        self.finish("ROLLBACK").await
    }

    /// Drop a rollback-uncertain transaction without reuse.
    async fn discard_failed_rollback(&mut self) -> Result<(), Self::Error> {
        self.lease.take();
        Ok(())
    }
}

impl SupporterReconcileRequestDatabase for Store {
    type Error = RuntimeError;
    type Transaction = Transaction;

    /// Begin one durable reconcile-request transaction without replay.
    async fn begin(&mut self) -> Result<Self::Transaction, Self::Error> {
        begin_transaction(&self.0.0.pool).await
    }

    /// A failed checkout retains no reusable session.
    async fn discard_failed_begin(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }
}

impl SupporterReconcileRequestTransaction for Transaction {
    type Error = RuntimeError;

    /// Find or create the exact scoped work row inside the retained transaction.
    async fn find_or_create(
        &mut self,
        find_sql: &'static str,
        insert_sql: &'static str,
        bind: SupporterReconcileCreateBind,
    ) -> Result<SupporterReconcileFindOrCreate<Self::Error>, Self::Error> {
        if find_sql != SUPPORTER_RECONCILE_FIND_SQL || insert_sql != SUPPORTER_RECONCILE_INSERT_SQL
        {
            return Err(RuntimeError::Projection);
        }
        let customer = SqlUuid::parse(&bind.customer_id)?;
        let found = query_opt_transaction(
            self,
            find_sql,
            &[
                &customer,
                &bind.environment.as_str(),
                &bind.provider_project_key,
            ],
        )
        .await?;
        if found.is_some() {
            return Ok(SupporterReconcileFindOrCreate::Found);
        }
        let zero = 0_i64;
        let attempts = 0_i32;
        let next_attempt = millis(bind.next_attempt_at_millis)?;
        let model_time = millis(now_millis())?;
        let state = SupporterReconcileState::Idle.as_str();
        let environment = bind.environment.as_str();
        let parameters: [&(dyn ToSql + Sync); 11] = [
            &attempts,
            &zero,
            &zero,
            &customer,
            &environment,
            &next_attempt,
            &bind.provider_project_key,
            &zero,
            &state,
            &model_time,
            &model_time,
        ];
        let inserted = Transaction::execute(self, insert_sql, &parameters).await?;
        match inserted {
            1 => Ok(SupporterReconcileFindOrCreate::Inserted),
            0 => Ok(SupporterReconcileFindOrCreate::KeyConflict(
                RuntimeError::Database,
            )),
            _ => Err(RuntimeError::Projection),
        }
    }

    /// Re-read one scope after a unique-key conflict.
    async fn read_after_key_conflict<'a>(
        &'a mut self,
        sql: &'static str,
        scope: &'a SupporterReconcileScope,
    ) -> Result<bool, Self::Error> {
        if sql != SUPPORTER_RECONCILE_FIND_SQL {
            return Err(RuntimeError::Projection);
        }
        let customer = SqlUuid::parse(&scope.customer_id)?;
        Ok(query_opt_transaction(
            self,
            sql,
            &[
                &customer,
                &scope.environment.as_str(),
                &scope.provider_project_key,
            ],
        )
        .await?
        .is_some())
    }

    /// Lock the exact requested work row for generation advancement.
    async fn lock_work<'a>(
        &'a mut self,
        sql: &'static str,
        scope: &'a SupporterReconcileScope,
    ) -> Result<Option<SupporterReconcileWork>, Self::Error> {
        if sql != SUPPORTER_RECONCILE_LOCK_SQL {
            return Err(RuntimeError::Projection);
        }
        let customer = SqlUuid::parse(&scope.customer_id)?;
        let row = query_opt_transaction(
            self,
            sql,
            &[
                &customer,
                &scope.environment.as_str(),
                &scope.provider_project_key,
            ],
        )
        .await?;
        row.map(project_request_work).transpose()
    }

    /// Sample the request source clock independently.
    fn source_now_millis(&mut self) -> i64 {
        now_millis()
    }

    /// Sample the request model clock independently.
    fn model_timestamp_millis(&mut self) -> i64 {
        now_millis()
    }

    /// Apply one typed work-generation update.
    async fn update_work(&mut self, update: SupporterReconcileUpdate) -> Result<(), Self::Error> {
        let values = request_values(&update.binds)?;
        let refs = sql_refs(&values);
        Transaction::execute(self, &update.sql, &refs)
            .await
            .map(|_| ())
    }

    /// Commit one request transaction exactly once.
    async fn commit(&mut self) -> Result<(), Self::Error> {
        self.finish("COMMIT").await
    }

    /// Retire an ambiguous request commit without reuse.
    async fn discard_failed_commit(&mut self) -> Result<(), Self::Error> {
        self.lease.take();
        Ok(())
    }

    /// Roll back one certain request failure.
    async fn rollback(&mut self) -> Result<(), Self::Error> {
        self.finish("ROLLBACK").await
    }

    /// Retire an uncertain request rollback without reuse.
    async fn discard_failed_rollback(&mut self) -> Result<(), Self::Error> {
        self.lease.take();
        Ok(())
    }
}

impl ReconcileLeaseStore for Store {
    type Error = RuntimeError;
    type Transaction = Transaction;

    /// Begin one lease transaction without automatic replay.
    async fn begin_lease(&mut self) -> Result<Self::Transaction, Self::Error> {
        begin_transaction(&self.0.0.pool).await
    }

    /// Sample source failure time at its own call site.
    fn failure_now_millis(&mut self) -> i64 {
        now_millis()
    }

    /// Sample source managed failure time independently.
    fn failure_model_timestamp_millis(&mut self) -> i64 {
        now_millis()
    }

    /// Apply only the exact typed failure update.
    async fn fail_work(
        &mut self,
        sql: &'static str,
        binds: Vec<LeaseBind>,
    ) -> Result<(), Self::Error> {
        let values = lease_values(&binds)?;
        execute_pool(&self.0.0.pool, sql, &values).await.map(|_| ())
    }
}

impl ReconcileRunStore for Store {
    type Subscriptions = Vec<ReconcileSubscription>;

    /// List all provider pages for the selected customer and environment.
    async fn list_subscriptions<'a>(
        &'a mut self,
        customer: &'a str,
        environment: SupporterEnvironment,
    ) -> Result<Self::Subscriptions, Self::Error> {
        let mut provider = self.0.0.provider.clone();
        list_revenuecat_subscriptions(&mut provider, customer, environment)
            .await
            .map_err(|_| RuntimeError::Provider)
    }

    /// Commit one provider snapshot behind the admitted lease fence.
    async fn commit_projection<'a>(
        &'a mut self,
        key: &'a ReconcileLeaseKey,
        lease: &'a ReconcileLease,
        subscriptions: Self::Subscriptions,
    ) -> Result<bool, Self::Error> {
        commit_supporter_reconcile(self, key, lease, &subscriptions)
            .await
            .map_err(|_| RuntimeError::Database)
    }
}

impl SupporterReconcileCommitStore for Store {
    type Error = RuntimeError;
    type Transaction = Transaction;

    /// Begin one retained projection transaction.
    async fn begin_commit(&mut self) -> Result<Self::Transaction, Self::Error> {
        begin_transaction(&self.0.0.pool).await
    }
}

impl SupporterReconcileCommitTransaction for Transaction {
    type Error = RuntimeError;

    /// Lock and project the selected customer revision.
    async fn lock_customer<'a>(
        &'a mut self,
        sql: &'static str,
        customer_id: &'a str,
    ) -> Result<Option<ReconcileCommitCustomer>, Self::Error> {
        if sql != LOCK_CUSTOMER_SQL {
            return Err(RuntimeError::Projection);
        }
        let customer = SqlUuid::parse(customer_id)?;
        let row = query_opt_transaction(self, sql, &[&customer]).await?;
        row.map(|row| {
            Ok(ReconcileCommitCustomer {
                runtime_projection_generation: row.try_get(3).map_err(driver)?,
            })
        })
        .transpose()
    }

    /// Lock and project the complete work fence.
    async fn lock_work<'a>(
        &'a mut self,
        sql: &'static str,
        key: &'a ReconcileLeaseKey,
    ) -> Result<Option<ReconcileCommitWork>, Self::Error> {
        if sql != LOCK_WORK_SQL {
            return Err(RuntimeError::Projection);
        }
        let customer = SqlUuid::parse(&key.customer_id)?;
        let row = query_opt_transaction(
            self,
            sql,
            &[
                &customer,
                &key.environment.as_str(),
                &key.provider_project_key,
            ],
        )
        .await?;
        row.map(project_commit_work).transpose()
    }

    /// Lock all stored subscriptions in database order.
    async fn lock_subscriptions<'a>(
        &'a mut self,
        sql: &'static str,
        key: &'a ReconcileLeaseKey,
    ) -> Result<Vec<ReconcileStoredSubscription>, Self::Error> {
        if sql != LOCK_SUBSCRIPTIONS_SQL {
            return Err(RuntimeError::Projection);
        }
        let customer = SqlUuid::parse(&key.customer_id)?;
        let rows = query_transaction(
            self,
            sql,
            &[
                &customer,
                &key.environment.as_str(),
                &key.provider_project_key,
            ],
        )
        .await?;
        rows.into_iter().map(project_stored_subscription).collect()
    }

    /// Use deterministic Unicode ordering without mutating process locale.
    fn locale_compare(&mut self, left: &str, right: &str) -> Ordering {
        left.cmp(right)
    }

    /// Execute one typed projection mutation exactly once.
    async fn execute(&mut self, statement: ReconcileCommitStatement) -> Result<(), Self::Error> {
        let values = commit_values(&statement.binds)?;
        let refs = sql_refs(&values);
        Transaction::execute(self, &statement.sql, &refs)
            .await
            .map(|_| ())
    }

    /// Sample one model time per typed operation.
    fn model_timestamp_millis(&mut self) -> i64 {
        now_millis()
    }

    /// Sample the source wall clock before entitlement projection.
    fn source_now_millis(&mut self) -> i64 {
        now_millis()
    }

    /// Lock and project the one entitlement fence.
    async fn lock_entitlement<'a>(
        &'a mut self,
        sql: &'static str,
        key: &'a ReconcileLeaseKey,
        entitlement_identifier: &'static str,
    ) -> Result<Option<ReconcileCommitEntitlement>, Self::Error> {
        if sql != LOCK_ENTITLEMENT_SQL {
            return Err(RuntimeError::Projection);
        }
        let customer = SqlUuid::parse(&key.customer_id)?;
        let row = query_opt_transaction(
            self,
            sql,
            &[
                &customer,
                &entitlement_identifier,
                &key.environment.as_str(),
                &key.provider_project_key,
            ],
        )
        .await?;
        row.map(project_commit_entitlement).transpose()
    }

    /// Commit the exact projection transaction once.
    async fn commit(&mut self) -> Result<(), Self::Error> {
        self.finish("COMMIT").await
    }

    /// Retire an ambiguous commit without reuse.
    async fn discard_failed_commit(&mut self) -> Result<(), Self::Error> {
        self.lease.take();
        Ok(())
    }

    /// Roll back one certain callback failure.
    async fn rollback(&mut self) -> Result<(), Self::Error> {
        self.finish("ROLLBACK").await
    }

    /// Retire an uncertain rollback without reuse.
    async fn discard_failed_rollback(&mut self) -> Result<(), Self::Error> {
        self.lease.take();
        Ok(())
    }
}

impl RevenueCatWebhookProcessorStore for Store {
    type Error = RuntimeError;
    type RunStore = Store;

    /// Read the one fixed-scope durable event.
    async fn find_event(
        &mut self,
        statement: RevenueCatProcessorStatement,
    ) -> Result<Option<RevenueCatWebhookEvent>, Self::Error> {
        if statement.sql != FIND_EVENT_SQL {
            return Err(RuntimeError::Projection);
        }
        let values = processor_values(&statement.binds)?;
        let row = query_opt_pool(&self.0.0.pool, &statement.sql, &values).await?;
        row.map(project_event).transpose()
    }

    /// Apply one typed event mutation.
    async fn update_event(
        &mut self,
        statement: RevenueCatProcessorStatement,
    ) -> Result<(), Self::Error> {
        let values = processor_values(&statement.binds)?;
        execute_pool(&self.0.0.pool, &statement.sql, &values)
            .await
            .map(|_| ())
    }

    /// Read non-succeeded targets in database order.
    async fn find_targets(
        &mut self,
        statement: RevenueCatProcessorStatement,
    ) -> Result<Vec<RevenueCatWebhookTarget>, Self::Error> {
        if statement.sql != FIND_TARGETS_SQL {
            return Err(RuntimeError::Projection);
        }
        let values = processor_values(&statement.binds)?;
        let rows = query_pool(&self.0.0.pool, &statement.sql, &values).await?;
        rows.into_iter().map(project_target).collect()
    }

    /// Return one independently mutable lease/provider/commit owner.
    fn reconcile_store(&mut self, _target: &RevenueCatWebhookTarget) -> Self::RunStore {
        self.clone()
    }

    /// Reload only the completed work generation after reconcile settles.
    async fn find_completed_generation(
        &mut self,
        statement: RevenueCatProcessorStatement,
    ) -> Result<Option<String>, Self::Error> {
        if statement.sql != FIND_WORK_SQL {
            return Err(RuntimeError::Projection);
        }
        let values = processor_values(&statement.binds)?;
        let row = query_opt_pool(&self.0.0.pool, &statement.sql, &values).await?;
        row.map(|row| {
            row.try_get::<_, i64>(3)
                .map(|value| value.to_string())
                .map_err(driver)
        })
        .transpose()
    }

    /// Apply one typed target mutation.
    async fn update_target(
        &mut self,
        statement: RevenueCatProcessorStatement,
    ) -> Result<(), Self::Error> {
        let values = processor_values(&statement.binds)?;
        execute_pool(&self.0.0.pool, &statement.sql, &values)
            .await
            .map(|_| ())
    }

    /// Count authoritative remaining targets.
    async fn count_targets(
        &mut self,
        statement: RevenueCatProcessorStatement,
    ) -> Result<u64, Self::Error> {
        if statement.sql != COUNT_TARGETS_SQL {
            return Err(RuntimeError::Projection);
        }
        let values = processor_values(&statement.binds)?;
        let row = query_opt_pool(&self.0.0.pool, &statement.sql, &values)
            .await?
            .ok_or(RuntimeError::Projection)?;
        let count: i64 = row.try_get(0).map_err(driver)?;
        u64::try_from(count).map_err(|_| RuntimeError::Projection)
    }

    /// Sample source new-Date time independently.
    fn source_now_millis(&mut self) -> i64 {
        now_millis()
    }

    /// Sample source Date.now time independently.
    fn source_date_now_millis(&mut self) -> i64 {
        now_millis()
    }

    /// Sample model-managed update time independently.
    fn model_timestamp_millis(&mut self) -> i64 {
        now_millis()
    }
}

impl PendingSupporterRecoveryStore for Store {
    type Error = RuntimeError;
    type EventStore = Store;
    type RunStore = Store;

    /// Sample the single recovery selection clock before either bounded query.
    fn source_now_millis(&mut self) -> i64 {
        now_millis()
    }

    /// Select ordered due reconcile scopes using the source's repeated clock bind.
    async fn find_due_work(
        &mut self,
        sql: &'static str,
        date_binds_ms: [i64; 2],
    ) -> Result<Vec<ReconcileLeaseKey>, Self::Error> {
        if sql != DUE_RECONCILE_WORK_SQL {
            return Err(RuntimeError::Projection);
        }
        let values = vec![
            SqlValue::Timestamp(millis(date_binds_ms[0])?),
            SqlValue::Timestamp(millis(date_binds_ms[1])?),
        ];
        let rows = query_pool(&self.0.0.pool, sql, &values).await?;
        rows.into_iter()
            .map(|row| {
                Ok(ReconcileLeaseKey {
                    customer_id: row.try_get::<_, SqlUuid>(4).map_err(driver)?.canonical(),
                    environment: parse(
                        row.try_get(5).map_err(driver)?,
                        SupporterEnvironment::parse,
                    )?,
                    provider_project_key: row.try_get(10).map_err(driver)?,
                })
            })
            .collect()
    }

    /// Select ordered due event identifiers without widening provider scope.
    async fn find_due_events(
        &mut self,
        sql: &'static str,
        date_bind_ms: i64,
    ) -> Result<Vec<String>, Self::Error> {
        if sql != DUE_WEBHOOK_EVENT_SQL {
            return Err(RuntimeError::Projection);
        }
        let values = vec![SqlValue::Timestamp(millis(date_bind_ms)?)];
        let rows = query_pool(&self.0.0.pool, sql, &values).await?;
        rows.into_iter()
            .map(|row| row.try_get(5).map_err(driver))
            .collect()
    }

    /// Return one independent lease/provider/commit owner for a selected scope.
    fn run_store(&mut self, _key: &ReconcileLeaseKey) -> Self::RunStore {
        self.clone()
    }

    /// Return one independent event processor for a selected durable event.
    fn event_store(&mut self, _event_id: &str) -> Self::EventStore {
        self.clone()
    }
}

/// Start one transaction and retain its physical session.
async fn begin_transaction(pool: &Arc<Pool>) -> Result<Transaction, RuntimeError> {
    let deadline = Instant::now() + OPERATION_LIMIT;
    let lease = tokio::time::timeout_at(deadline, pool.checkout())
        .await
        .ok()
        .flatten()
        .ok_or(RuntimeError::Unavailable)?;
    lease
        .bounded(deadline, lease.client().batch_execute("BEGIN"))
        .await
        .map_err(|_| RuntimeError::Database)?;
    Ok(Transaction {
        pool: Arc::clone(pool),
        lease: Some(lease),
    })
}

/// Execute one statement on a fresh pool lease.
async fn execute_pool(
    pool: &Arc<Pool>,
    sql: &str,
    values: &[SqlValue],
) -> Result<u64, RuntimeError> {
    let deadline = Instant::now() + OPERATION_LIMIT;
    let lease = pool.checkout().await.ok_or(RuntimeError::Unavailable)?;
    let refs = sql_refs(values);
    let result = lease
        .bounded(deadline, lease.client().execute(sql, &refs))
        .await
        .map_err(|_| RuntimeError::Database)?;
    pool.release(lease);
    Ok(result)
}

/// Query one optional row on a fresh pool lease.
async fn query_opt_pool(
    pool: &Arc<Pool>,
    sql: &str,
    values: &[SqlValue],
) -> Result<Option<Row>, RuntimeError> {
    let deadline = Instant::now() + OPERATION_LIMIT;
    let lease = pool.checkout().await.ok_or(RuntimeError::Unavailable)?;
    let refs = sql_refs(values);
    let result = lease
        .bounded(deadline, lease.client().query_opt(sql, &refs))
        .await
        .map_err(|_| RuntimeError::Database)?;
    pool.release(lease);
    Ok(result)
}

/// Query ordered rows on a fresh pool lease.
async fn query_pool(
    pool: &Arc<Pool>,
    sql: &str,
    values: &[SqlValue],
) -> Result<Vec<Row>, RuntimeError> {
    let deadline = Instant::now() + OPERATION_LIMIT;
    let lease = pool.checkout().await.ok_or(RuntimeError::Unavailable)?;
    let refs = sql_refs(values);
    let result = lease
        .bounded(deadline, lease.client().query(sql, &refs))
        .await
        .map_err(|_| RuntimeError::Database)?;
    pool.release(lease);
    Ok(result)
}

/// Query one optional row inside a retained transaction.
async fn query_opt_transaction(
    transaction: &Transaction,
    sql: &str,
    parameters: &[&(dyn ToSql + Sync)],
) -> Result<Option<Row>, RuntimeError> {
    let deadline = Instant::now() + OPERATION_LIMIT;
    transaction
        .lease()?
        .bounded(
            deadline,
            transaction.lease()?.client().query_opt(sql, parameters),
        )
        .await
        .map_err(|_| RuntimeError::Database)
}

/// Query ordered rows inside a retained transaction.
async fn query_transaction(
    transaction: &Transaction,
    sql: &str,
    parameters: &[&(dyn ToSql + Sync)],
) -> Result<Vec<Row>, RuntimeError> {
    let deadline = Instant::now() + OPERATION_LIMIT;
    transaction
        .lease()?
        .bounded(
            deadline,
            transaction.lease()?.client().query(sql, parameters),
        )
        .await
        .map_err(|_| RuntimeError::Database)
}

/// Own one typed PostgreSQL bind while a dynamic statement runs.
enum SqlValue {
    Boolean(bool),
    FlexibleText(SqlFlexibleText),
    I32(i32),
    I64(i64),
    Null(SqlNull),
    Timestamp(SystemTime),
}

/// Borrow heterogeneous PostgreSQL values for one prepared call.
fn sql_refs(values: &[SqlValue]) -> Vec<&(dyn ToSql + Sync)> {
    values
        .iter()
        .map(|value| match value {
            SqlValue::Boolean(value) => value as &(dyn ToSql + Sync),
            SqlValue::FlexibleText(value) => value as &(dyn ToSql + Sync),
            SqlValue::I32(value) => value as &(dyn ToSql + Sync),
            SqlValue::I64(value) => value as &(dyn ToSql + Sync),
            SqlValue::Null(value) => value as &(dyn ToSql + Sync),
            SqlValue::Timestamp(value) => value as &(dyn ToSql + Sync),
        })
        .collect()
}

/// Convert lease binds and recognize UUID predicate positions by canonical shape.
fn lease_values(binds: &[LeaseBind]) -> Result<Vec<SqlValue>, RuntimeError> {
    binds
        .iter()
        .map(|bind| match bind {
            LeaseBind::Integer(value) => i32::try_from(*value)
                .map(SqlValue::I32)
                .map_err(|_| RuntimeError::Projection),
            LeaseBind::Bigint(value) => Ok(SqlValue::I64(*value)),
            LeaseBind::DateMillis(value) => millis(*value).map(SqlValue::Timestamp),
            LeaseBind::Text(value) => Ok(SqlValue::FlexibleText(SqlFlexibleText(value.clone()))),
            LeaseBind::Null => Ok(SqlValue::Null(SqlNull)),
        })
        .collect()
}

/// Convert commit binds with UUID recognition on canonical customer identifiers.
fn commit_values(binds: &[ReconcileCommitBind]) -> Result<Vec<SqlValue>, RuntimeError> {
    binds
        .iter()
        .map(|bind| match bind {
            ReconcileCommitBind::Bigint(value) => Ok(SqlValue::I64(*value)),
            ReconcileCommitBind::Boolean(value) => Ok(SqlValue::Boolean(*value)),
            ReconcileCommitBind::DateMillis(value) => millis(*value).map(SqlValue::Timestamp),
            ReconcileCommitBind::Integer(value) => i32::try_from(*value)
                .map(SqlValue::I32)
                .map_err(|_| RuntimeError::Projection),
            ReconcileCommitBind::Text(value) => {
                Ok(SqlValue::FlexibleText(SqlFlexibleText(value.clone())))
            }
            ReconcileCommitBind::Null => Ok(SqlValue::Null(SqlNull)),
        })
        .collect()
}

/// Convert processor binds while preserving event strings and Date values.
fn processor_values(binds: &[RevenueCatProcessorBind]) -> Result<Vec<SqlValue>, RuntimeError> {
    binds
        .iter()
        .map(|bind| match bind {
            RevenueCatProcessorBind::Integer(value) => i32::try_from(*value)
                .map(SqlValue::I32)
                .map_err(|_| RuntimeError::Projection),
            RevenueCatProcessorBind::DateMillis(value) => millis(*value).map(SqlValue::Timestamp),
            RevenueCatProcessorBind::Text(value) => {
                Ok(SqlValue::FlexibleText(SqlFlexibleText(value.clone())))
            }
            RevenueCatProcessorBind::Null => Ok(SqlValue::Null(SqlNull)),
        })
        .collect()
}

/// Convert reconcile-request binds and preserve nullable text identity.
fn request_values(binds: &[SupporterReconcileBind]) -> Result<Vec<SqlValue>, RuntimeError> {
    binds
        .iter()
        .map(|bind| match bind {
            SupporterReconcileBind::BigInt(value) => Ok(SqlValue::I64(*value)),
            SupporterReconcileBind::NullableText(Some(value)) => {
                Ok(SqlValue::FlexibleText(SqlFlexibleText(value.clone())))
            }
            SupporterReconcileBind::NullableText(None) => Ok(SqlValue::Null(SqlNull)),
            SupporterReconcileBind::Text(value) => {
                Ok(SqlValue::FlexibleText(SqlFlexibleText(value.clone())))
            }
            SupporterReconcileBind::TimestampMillis(value) => {
                millis(*value).map(SqlValue::Timestamp)
            }
        })
        .collect()
}

/// Project a lease row from its fixed model column order.
fn project_lease_row(row: Row) -> Result<ReconcileLeaseRow, RuntimeError> {
    Ok(ReconcileLeaseRow {
        attempt_count: row.try_get(0).map_err(driver)?,
        claimed_generation: row.try_get(1).map_err(driver)?,
        completed_generation: row.try_get(3).map_err(driver)?,
        lease_expires_at_ms: optional_epoch(row.try_get(7).map_err(driver)?)?,
        lease_token: row
            .try_get::<_, Option<SqlUuid>>(8)
            .map_err(driver)?
            .map(SqlUuid::canonical),
        requested_generation: row.try_get(12).map_err(driver)?,
        started_at_ms: optional_epoch(row.try_get(13).map_err(driver)?)?,
        state: row.try_get(14).map_err(driver)?,
    })
}

/// Project request-owned work fields from the fixed source select.
fn project_request_work(row: Row) -> Result<SupporterReconcileWork, RuntimeError> {
    Ok(SupporterReconcileWork {
        customer_id: row.try_get::<_, SqlUuid>(4).map_err(driver)?.canonical(),
        environment: parse(row.try_get(5).map_err(driver)?, SupporterEnvironment::parse)?,
        error_code: row.try_get(6).map_err(driver)?,
        lease_expires_at_millis: optional_epoch(row.try_get(7).map_err(driver)?)?,
        next_attempt_at_millis: epoch(row.try_get(9).map_err(driver)?)?,
        provider_project_key: row.try_get(10).map_err(driver)?,
        requested_at_millis: optional_epoch(row.try_get(11).map_err(driver)?)?,
        requested_generation: row.try_get(12).map_err(driver)?,
        state: match row.try_get::<_, String>(14).map_err(driver)?.as_str() {
            "idle" => SupporterReconcileState::Idle,
            "pending" => SupporterReconcileState::Pending,
            "running" => SupporterReconcileState::Running,
            "failed" => SupporterReconcileState::Failed,
            _ => return Err(RuntimeError::Projection),
        },
    })
}

/// Project a commit work fence from the shared fixed select.
fn project_commit_work(row: Row) -> Result<ReconcileCommitWork, RuntimeError> {
    Ok(ReconcileCommitWork {
        claimed_generation: row.try_get(1).map_err(driver)?,
        completed_at_ms: optional_epoch(row.try_get(2).map_err(driver)?)?,
        completed_generation: row.try_get(3).map_err(driver)?,
        error_code: row.try_get(6).map_err(driver)?,
        lease_expires_at_ms: optional_epoch(row.try_get(7).map_err(driver)?)?,
        lease_token: row
            .try_get::<_, Option<SqlUuid>>(8)
            .map_err(driver)?
            .map(SqlUuid::canonical),
        requested_generation: row.try_get(12).map_err(driver)?,
        state: row.try_get(14).map_err(driver)?,
    })
}

/// Project one stored source for typed comparison.
fn project_stored_subscription(row: Row) -> Result<ReconcileStoredSubscription, RuntimeError> {
    use ferry_application::persistence::supporter_reconcile_projection::ComparableSubscription;
    Ok(ReconcileStoredSubscription {
        comparable: ComparableSubscription {
            billing_issue_at_ms: optional_epoch(row.try_get(0).map_err(driver)?)?,
            current_period_ends_at_ms: optional_epoch(row.try_get(1).map_err(driver)?)?,
            lifecycle_state: parse(
                row.try_get(4).map_err(driver)?,
                SupporterLifecycleState::parse,
            )?,
            plan_interval: parse(
                row.try_get(5).map_err(driver)?,
                SupporterPlanInterval::parse,
            )?,
            product_identifier: row.try_get(6).map_err(driver)?,
            provider_subscription_id: row.try_get(8).map_err(driver)?,
            refunded_at_ms: optional_epoch(row.try_get(10).map_err(driver)?)?,
            revoked_at_ms: optional_epoch(row.try_get(11).map_err(driver)?)?,
            starts_at_ms: optional_epoch(row.try_get(12).map_err(driver)?)?,
            store: parse(row.try_get(13).map_err(driver)?, SupporterStore::parse)?,
            will_renew: row.try_get(14).map_err(driver)?,
        },
        provider_updated_at_ms: optional_epoch(row.try_get(9).map_err(driver)?)?,
    })
}

/// Project the exact entitlement fields compared by the commit owner.
fn project_commit_entitlement(row: Row) -> Result<ReconcileCommitEntitlement, RuntimeError> {
    let source_count: i32 = row.try_get(12).map_err(driver)?;
    Ok(ReconcileCommitEntitlement {
        access_state: parse(row.try_get(0).map_err(driver)?, SupporterAccessState::parse)?,
        active_until_ms: optional_epoch(row.try_get(1).map_err(driver)?)?,
        lifecycle_state: parse(
            row.try_get(8).map_err(driver)?,
            SupporterLifecycleState::parse,
        )?,
        primary_store: row
            .try_get::<_, Option<String>>(9)
            .map_err(driver)?
            .map(|value| parse(value, SupporterStore::parse))
            .transpose()?,
        source_count: usize::try_from(source_count).map_err(|_| RuntimeError::Projection)?,
    })
}

/// Project one durable event for the processor.
fn project_event(row: Row) -> Result<RevenueCatWebhookEvent, RuntimeError> {
    Ok(RevenueCatWebhookEvent {
        attempt_count: row.try_get(1).map_err(driver)?,
        error_code: row.try_get(4).map_err(driver)?,
        next_attempt_at_millis: epoch(row.try_get(8).map_err(driver)?)?,
        processed_at_millis: optional_epoch(row.try_get(9).map_err(driver)?)?,
        status: webhook_status(row.try_get(11).map_err(driver)?)?,
    })
}

/// Project one durable event target for serial reconcile.
fn project_target(row: Row) -> Result<RevenueCatWebhookTarget, RuntimeError> {
    Ok(RevenueCatWebhookTarget {
        completed_at_millis: optional_epoch(row.try_get(0).map_err(driver)?)?,
        customer_id: row.try_get::<_, SqlUuid>(1).map_err(driver)?.canonical(),
        environment: parse(row.try_get(2).map_err(driver)?, SupporterEnvironment::parse)?,
        error_code: row.try_get(3).map_err(driver)?,
        event_id: row.try_get(4).map_err(driver)?,
        provider_project_key: row.try_get(5).map_err(driver)?,
        required_generation: row.try_get::<_, i64>(6).map_err(driver)?.to_string(),
        status: webhook_status(row.try_get(7).map_err(driver)?)?,
    })
}

/// Parse one durable webhook status literal.
fn webhook_status(value: String) -> Result<RevenueCatWebhookStatus, RuntimeError> {
    match value.as_str() {
        "failed" => Ok(RevenueCatWebhookStatus::Failed),
        "pending" => Ok(RevenueCatWebhookStatus::Pending),
        "processing" => Ok(RevenueCatWebhookStatus::Processing),
        "succeeded" => Ok(RevenueCatWebhookStatus::Succeeded),
        _ => Err(RuntimeError::Projection),
    }
}

/// Map a driver projection failure without retaining its detail.
fn driver(_error: tokio_postgres::Error) -> RuntimeError {
    RuntimeError::Projection
}

/// Parse one generated enum literal.
fn parse<T>(value: String, parser: impl FnOnce(&str) -> Option<T>) -> Result<T, RuntimeError> {
    parser(&value).ok_or(RuntimeError::Projection)
}

/// Read one bounded optional environment value with JavaScript trimming semantics.
fn optional_environment(name: &str) -> Option<String> {
    let value = match std::env::var(name) {
        Ok(value) => value.trim().to_owned(),
        Err(std::env::VarError::NotPresent | std::env::VarError::NotUnicode(_)) => return None,
    };
    if value.is_empty() || value.len() > 4096 || value.contains(['\r', '\n']) {
        return None;
    }
    Some(value)
}

/// Convert decoded serde JSON into the application's ordered authority representation.
fn authority_json(value: Value) -> AuthorityJson {
    match value {
        Value::Null => AuthorityJson::Null,
        Value::Bool(value) => AuthorityJson::Boolean(value),
        Value::Number(value) => AuthorityJson::Number(value.as_f64().unwrap_or(f64::NAN)),
        Value::String(value) => AuthorityJson::String(value),
        Value::Array(values) => {
            AuthorityJson::Array(values.into_iter().map(authority_json).collect())
        }
        Value::Object(values) => AuthorityJson::Object(
            values
                .into_iter()
                .map(|(key, value)| (key, authority_json(value)))
                .collect(),
        ),
    }
}

/// Reproduce JavaScript String for values provider normalization can observe.
fn js_string(value: Option<&AuthorityJson>) -> String {
    match value {
        None => "undefined".into(),
        Some(AuthorityJson::Null) => "null".into(),
        Some(AuthorityJson::Boolean(value)) => value.to_string(),
        Some(AuthorityJson::Number(value)) if value.is_nan() => "NaN".into(),
        Some(AuthorityJson::Number(value)) if *value == 0.0 => "0".into(),
        Some(AuthorityJson::Number(value)) => value.to_string(),
        Some(AuthorityJson::String(value)) => value.clone(),
        Some(AuthorityJson::Array(values)) => values
            .iter()
            .map(|value| match value {
                AuthorityJson::Null => String::new(),
                value => js_string(Some(value)),
            })
            .collect::<Vec<_>>()
            .join(","),
        Some(AuthorityJson::Object(_)) => "[object Object]".into(),
    }
}

/// Parse the provider's common ISO-8601 form without adding a date dependency.
fn parse_iso_millis(value: &str) -> Option<i64> {
    let (date, time) = value.split_once('T')?;
    let mut date = date.split('-');
    let year: i64 = date.next()?.parse().ok()?;
    let month: i64 = date.next()?.parse().ok()?;
    let day: i64 = date.next()?.parse().ok()?;
    if date.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let (clock, offset_seconds) = if let Some(clock) = time.strip_suffix('Z') {
        (clock, 0_i64)
    } else {
        let index = time.rfind(['+', '-'])?;
        let (clock, offset) = time.split_at(index);
        let sign = if offset.starts_with('+') { 1 } else { -1 };
        let mut fields = offset[1..].split(':');
        let hours: i64 = fields.next()?.parse().ok()?;
        let minutes: i64 = fields.next()?.parse().ok()?;
        if fields.next().is_some() || hours > 23 || minutes > 59 {
            return None;
        }
        (clock, sign * (hours * 3600 + minutes * 60))
    };
    let mut fields = clock.split(':');
    let hour: i64 = fields.next()?.parse().ok()?;
    let minute: i64 = fields.next()?.parse().ok()?;
    let second_field = fields.next()?;
    if fields.next().is_some() || hour > 23 || minute > 59 {
        return None;
    }
    let (second, millis) = second_field.split_once('.').map_or_else(
        || second_field.parse::<i64>().ok().map(|second| (second, 0)),
        |(second, fraction)| {
            let second = second.parse::<i64>().ok()?;
            if fraction.is_empty() || !fraction.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            let mut digits = fraction.bytes().take(3).collect::<Vec<_>>();
            while digits.len() < 3 {
                digits.push(b'0');
            }
            let millis = std::str::from_utf8(&digits).ok()?.parse().ok()?;
            Some((second, millis))
        },
    )?;
    if second > 59 {
        return None;
    }
    let days = days_from_civil(year, month, day)?;
    days.checked_mul(86_400_000)?
        .checked_add(hour * 3_600_000 + minute * 60_000 + second * 1_000 + millis)?
        .checked_sub(offset_seconds * 1_000)
}

/// Convert one Gregorian civil date to days since the Unix epoch.
fn days_from_civil(year: i64, month: i64, day: i64) -> Option<i64> {
    let leap = |year: i64| year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let month_days = [
        31,
        28 + i64::from(leap(year)),
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if day > *month_days.get(usize::try_from(month - 1).ok()?)? {
        return None;
    }
    let adjusted_year = year - i64::from(month <= 2);
    let era = adjusted_year.div_euclid(400);
    let year_of_era = adjusted_year - era * 400;
    let adjusted_month = month + if month > 2 { -3 } else { 9 };
    let day_of_year = (153 * adjusted_month + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    Some(era * 146_097 + day_of_era - 719_468)
}

/// Percent-encode one path component with the JavaScript encodeURIComponent safe set.
fn encode_path(value: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut encoded = String::new();
    // retain only the exact unescaped path bytes
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')'
            )
        {
            encoded.push(char::from(byte));
        } else {
            encoded.push('%');
            encoded.push(char::from(HEX[usize::from(byte >> 4)]));
            encoded.push(char::from(HEX[usize::from(byte & 15)]));
        }
    }
    encoded
}

/// Decode only percent escapes in a returned pagination cursor.
fn percent_decode(value: &str) -> String {
    let mut output = Vec::with_capacity(value.len());
    let bytes = value.as_bytes();
    let mut index = 0;
    // preserve malformed escapes literally instead of granting alternate URL semantics
    while index < bytes.len() {
        if bytes[index] == b'%'
            && index + 2 < bytes.len()
            && let (Some(high), Some(low)) = (hex(bytes[index + 1]), hex(bytes[index + 2]))
        {
            output.push(high << 4 | low);
            index += 3;
        } else {
            output.push(if bytes[index] == b'+' {
                b' '
            } else {
                bytes[index]
            });
            index += 1;
        }
    }
    String::from_utf8_lossy(&output).into_owned()
}

/// Parse one hexadecimal digit.
fn hex(value: u8) -> Option<u8> {
    match value {
        b'0'..=b'9' => Some(value - b'0'),
        b'a'..=b'f' => Some(value - b'a' + 10),
        b'A'..=b'F' => Some(value - b'A' + 10),
        _ => None,
    }
}

/// Sample current Unix milliseconds without panicking before the epoch.
fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|value| i64::try_from(value.as_millis()).ok())
        .unwrap_or(0)
}

/// Convert one source millisecond timestamp to the PostgreSQL system-time type.
fn millis(value: i64) -> Result<SystemTime, RuntimeError> {
    if value >= 0 {
        UNIX_EPOCH
            .checked_add(Duration::from_millis(value as u64))
            .ok_or(RuntimeError::Projection)
    } else {
        UNIX_EPOCH
            .checked_sub(Duration::from_millis(value.unsigned_abs()))
            .ok_or(RuntimeError::Projection)
    }
}

/// Convert one PostgreSQL timestamp to signed Unix milliseconds.
fn epoch(value: SystemTime) -> Result<i64, RuntimeError> {
    match value.duration_since(UNIX_EPOCH) {
        Ok(value) => i64::try_from(value.as_millis()).map_err(|_| RuntimeError::Projection),
        Err(value) => i64::try_from(value.duration().as_millis())
            .ok()
            .and_then(i64::checked_neg)
            .ok_or(RuntimeError::Projection),
    }
}

/// Convert one nullable PostgreSQL timestamp.
fn optional_epoch(value: Option<SystemTime>) -> Result<Option<i64>, RuntimeError> {
    value.map(epoch).transpose()
}

/// Generate a canonical cryptographic UUID v4.
fn random_uuid() -> Result<String, RuntimeError> {
    let mut bytes = [0_u8; 16];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| RuntimeError::Unavailable)?;
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Ok(SqlUuid(bytes).canonical())
}

/// Encode one string according to the prepared column's exact text or UUID type.
struct SqlFlexibleText(String);

impl fmt::Debug for SqlFlexibleText {
    /// Keep prepared private values out of driver diagnostics.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("SqlFlexibleText(..)")
    }
}

impl ToSql for SqlFlexibleText {
    /// Delegate text values or parse the same source value as a native UUID.
    fn to_sql(
        &self,
        ty: &Type,
        out: &mut BytesMut,
    ) -> Result<IsNull, Box<dyn Error + Sync + Send>> {
        if *ty == Type::UUID {
            let uuid = SqlUuid::parse(&self.0).map_err(|_| UuidProjection)?;
            return uuid.to_sql(ty, out);
        }
        self.0.to_sql(ty, out)
    }

    /// Accept native UUID and every driver-supported String type.
    fn accepts(ty: &Type) -> bool {
        *ty == Type::UUID || <String as ToSql>::accepts(ty)
    }

    to_sql_checked!();
}

/// Bind SQL NULL while allowing the prepared statement to own its physical type.
#[derive(Debug)]
struct SqlNull;

impl ToSql for SqlNull {
    /// Emit no payload for the prepared column's nullable type.
    fn to_sql(
        &self,
        _ty: &Type,
        _out: &mut BytesMut,
    ) -> Result<IsNull, Box<dyn Error + Sync + Send>> {
        Ok(IsNull::Yes)
    }

    /// Permit the prepared statement to select any nullable physical type.
    fn accepts(_ty: &Type) -> bool {
        true
    }

    to_sql_checked!();
}

/// Carry UUID bytes without enabling a broad driver feature surface.
#[derive(Clone, Copy)]
struct SqlUuid([u8; 16]);

impl SqlUuid {
    /// Parse one canonical dashed UUID.
    fn parse(value: &str) -> Result<Self, RuntimeError> {
        if value.len() != 36 {
            return Err(RuntimeError::Projection);
        }
        let mut bytes = [0_u8; 16];
        let mut source = value.bytes().filter(|byte| *byte != b'-');
        // decode exactly sixteen byte pairs
        for byte in &mut bytes {
            let high = hex(source.next().ok_or(RuntimeError::Projection)?)
                .ok_or(RuntimeError::Projection)?;
            let low = hex(source.next().ok_or(RuntimeError::Projection)?)
                .ok_or(RuntimeError::Projection)?;
            *byte = high << 4 | low;
        }
        if source.next().is_some()
            || !value
                .char_indices()
                .filter(|(_, value)| *value == '-')
                .map(|(index, _)| index)
                .eq([8, 13, 18, 23])
        {
            return Err(RuntimeError::Projection);
        }
        Ok(Self(bytes))
    }

    /// Format the canonical lowercase database identity.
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

impl fmt::Debug for SqlUuid {
    /// Avoid exposing customer identifiers in diagnostics.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("SqlUuid(..)")
    }
}

#[derive(Debug)]
struct UuidProjection;

impl fmt::Display for UuidProjection {
    /// Keep driver errors data-free.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("invalid UUID projection")
    }
}

impl Error for UuidProjection {}

impl ToSql for SqlUuid {
    /// Encode only PostgreSQL UUID wire bytes.
    fn to_sql(
        &self,
        ty: &Type,
        out: &mut BytesMut,
    ) -> Result<IsNull, Box<dyn Error + Sync + Send>> {
        if *ty != Type::UUID {
            return Err(Box::new(UuidProjection));
        }
        out.extend_from_slice(&self.0);
        Ok(IsNull::No)
    }

    /// Accept only the UUID database type.
    fn accepts(ty: &Type) -> bool {
        *ty == Type::UUID
    }

    to_sql_checked!();
}

impl<'a> FromSql<'a> for SqlUuid {
    /// Decode only a fixed-width UUID value.
    fn from_sql(ty: &Type, raw: &'a [u8]) -> Result<Self, Box<dyn Error + Sync + Send>> {
        if *ty != Type::UUID || raw.len() != 16 {
            return Err(Box::new(UuidProjection));
        }
        let mut bytes = [0_u8; 16];
        bytes.copy_from_slice(raw);
        Ok(Self(bytes))
    }

    /// Accept only the UUID database type.
    fn accepts(ty: &Type) -> bool {
        *ty == Type::UUID
    }
}

impl From<RuntimeError> for io::Error {
    /// Collapse production configuration failures at startup.
    fn from(_value: RuntimeError) -> Self {
        io::Error::other("invalid RevenueCat production runtime")
    }
}
