//! Bind the durable RevenueCat webhook inbox to one physical PostgreSQL transaction.

use super::postgres::{Lease, Pool, QueryFailure, ReadinessDatabase};
use bytes::BytesMut;
use ferry_application::{
    contract::generated_supporter::SupporterEnvironment,
    jobs::{
        revenuecat_event_reconciliation::REVENUECAT_PROVIDER_PROJECT_KEY,
        revenuecat_webhook_ingest::{ParsedRevenueCatAppUserId, RevenueCatWebhookBodyHash},
    },
    persistence::{
        revenuecat_webhook_inbox::{
            REVENUECAT_WEBHOOK_CUSTOMER_FIND_SQL, REVENUECAT_WEBHOOK_EVENT_FIND_SQL,
            REVENUECAT_WEBHOOK_EVENT_INSERT_SQL, REVENUECAT_WEBHOOK_TARGET_INSERT_SQL,
            REVENUECAT_WEBHOOK_TERMINAL_EVENT_INSERT_SQL, RevenueCatWebhookEventCreateBind,
            RevenueCatWebhookEventFindOrCreate, RevenueCatWebhookEventScope,
            RevenueCatWebhookEventStatus, RevenueCatWebhookExistingEvent,
            RevenueCatWebhookInboxDatabase, RevenueCatWebhookInboxEnvelope,
            RevenueCatWebhookInboxError, RevenueCatWebhookInboxFailure,
            RevenueCatWebhookInboxTerminal, RevenueCatWebhookInboxTransaction,
            RevenueCatWebhookKnownCustomer, RevenueCatWebhookTargetCreateBind,
            ingest_revenuecat_webhook,
        },
        supporter_reconcile_request::{
            SUPPORTER_RECONCILE_FIND_SQL, SUPPORTER_RECONCILE_INSERT_SQL,
            SUPPORTER_RECONCILE_LOCK_SQL, SupporterReconcileBind, SupporterReconcileCreateBind,
            SupporterReconcileFindOrCreate, SupporterReconcileRequestTransaction,
            SupporterReconcileScope, SupporterReconcileState, SupporterReconcileUpdate,
            SupporterReconcileWork,
        },
    },
};
use std::{
    error::Error,
    fmt,
    future::Future,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::time::{Instant, timeout_at};
use tokio_postgres::{
    Row,
    types::{FromSql, IsNull, ToSql, Type, to_sql_checked},
};

const OPERATION_LIMIT: Duration = Duration::from_secs(3);
const FIXTURE_CUSTOMER_ID: &str = "11111111-1111-4111-8111-111111111111";

/// Own one reusable bounded pool while each ingestion owns its exact socket.
#[derive(Clone)]
pub(super) struct Database {
    pool: Arc<Pool>,
}

/// Name adapter failures without retaining SQL, credentials, or row data.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum DatabaseError {
    Conflict,
    Projection,
    Statement,
    Unavailable,
}

/// Retain a checked-out physical session until one terminal transaction boundary.
pub(super) struct Transaction {
    pool: Arc<Pool>,
    lease: Option<Lease>,
}

/// Carry UUID bytes without enabling a broad driver feature surface.
#[derive(Clone, Copy, Eq, PartialEq)]
struct SqlUuid([u8; 16]);

impl fmt::Debug for SqlUuid {
    /// Avoid exposing even fixture customer identifiers in driver diagnostics.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("SqlUuid(..)")
    }
}

impl ToSql for SqlUuid {
    /// Encode only PostgreSQL's fixed-width UUID representation.
    fn to_sql(
        &self,
        ty: &Type,
        out: &mut BytesMut,
    ) -> Result<IsNull, Box<dyn Error + Sync + Send>> {
        // reject alternate wire types
        if *ty != Type::UUID {
            return Err(Box::new(DriverProjection));
        }
        out.extend_from_slice(&self.0);
        Ok(IsNull::No)
    }

    /// Accept only the physical UUID type used by the reviewed schema.
    fn accepts(ty: &Type) -> bool {
        *ty == Type::UUID
    }

    to_sql_checked!();
}

impl<'a> FromSql<'a> for SqlUuid {
    /// Decode one exact PostgreSQL UUID payload.
    fn from_sql(ty: &Type, raw: &'a [u8]) -> Result<Self, Box<dyn Error + Sync + Send>> {
        // require the reviewed wire type and width
        if *ty != Type::UUID || raw.len() != 16 {
            return Err(Box::new(DriverProjection));
        }
        let mut bytes = [0; 16];
        bytes.copy_from_slice(raw);
        Ok(Self(bytes))
    }

    /// Accept only the physical UUID type used by the reviewed schema.
    fn accepts(ty: &Type) -> bool {
        *ty == Type::UUID
    }
}

#[derive(Debug)]
struct DriverProjection;

impl fmt::Display for DriverProjection {
    /// Keep driver conversion errors data-free.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("invalid PostgreSQL projection")
    }
}

impl Error for DriverProjection {}

impl Database {
    /// Build an inert database capability over the already-vetted local endpoint.
    pub(super) fn new(database: &ReadinessDatabase) -> Self {
        Self {
            pool: Arc::new(database.pool(2)),
        }
    }

    /// Close idle sessions after every admitted transaction has settled.
    pub(super) async fn close(&self) {
        self.pool.close().await;
    }
}

impl RevenueCatWebhookInboxDatabase for Database {
    type Error = DatabaseError;
    type Transaction = Transaction;

    /// Begin once on one checked-out physical session without replay.
    fn begin(&mut self) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send {
        let pool = Arc::clone(&self.pool);
        async move {
            let deadline = Instant::now() + OPERATION_LIMIT;
            let lease = timeout_at(deadline, pool.checkout())
                .await
                .ok()
                .flatten()
                .ok_or(DatabaseError::Unavailable)?;
            lease
                .bounded(deadline, lease.client().batch_execute("BEGIN"))
                .await
                .map_err(map_query_failure)?;
            Ok(Transaction {
                pool,
                lease: Some(lease),
            })
        }
    }

    /// A failed begin already drops its unpublishable checked-out session.
    fn discard_failed_begin(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        std::future::ready(Ok(()))
    }
}

impl SupporterReconcileRequestTransaction for Transaction {
    type Error = DatabaseError;

    /// Reproduce the exact reconcile-work find-or-create statement pair.
    async fn find_or_create(
        &mut self,
        find_sql: &'static str,
        insert_sql: &'static str,
        bind: SupporterReconcileCreateBind,
    ) -> Result<SupporterReconcileFindOrCreate<Self::Error>, Self::Error> {
        require_statement(find_sql, SUPPORTER_RECONCILE_FIND_SQL)?;
        require_statement(insert_sql, SUPPORTER_RECONCILE_INSERT_SQL)?;
        require_provider(&bind.provider_project_key)?;
        let customer_id = SqlUuid::parse(&bind.customer_id)?;
        let environment = bind.environment.as_str();
        let found = self
            .query_opt(
                find_sql,
                &[&customer_id, &environment, &bind.provider_project_key],
            )
            .await?;
        // preserve the initial discovery branch
        if found.is_some() {
            return Ok(SupporterReconcileFindOrCreate::Found);
        }
        let now = system_now_millis();
        let next_attempt = timestamp(bind.next_attempt_at_millis)?;
        let model_timestamp = timestamp(now)?;
        let zero = 0_i64;
        let state = SupporterReconcileState::Idle.as_str();
        let inserted = self
            .execute(
                insert_sql,
                &[
                    &0_i32,
                    &zero,
                    &zero,
                    &customer_id,
                    &environment,
                    &next_attempt,
                    &bind.provider_project_key,
                    &zero,
                    &state,
                    &model_timestamp,
                    &model_timestamp,
                ],
            )
            .await?;
        Ok(if inserted == 1 {
            SupporterReconcileFindOrCreate::Inserted
        } else if inserted == 0 {
            SupporterReconcileFindOrCreate::KeyConflict(DatabaseError::Conflict)
        } else {
            return Err(DatabaseError::Projection);
        })
    }

    /// Repeat only the reviewed unlocked composite recovery read.
    async fn read_after_key_conflict<'a>(
        &'a mut self,
        sql: &'static str,
        scope: &'a SupporterReconcileScope,
    ) -> Result<bool, Self::Error> {
        require_statement(sql, SUPPORTER_RECONCILE_FIND_SQL)?;
        let binds = reconcile_scope_binds(scope)?;
        Ok(self
            .query_opt(
                sql,
                &[
                    &binds.customer_id,
                    &binds.environment,
                    &binds.provider_project_key,
                ],
            )
            .await?
            .is_some())
    }

    /// Lock and decode the complete reviewed reconcile-work projection.
    async fn lock_work<'a>(
        &'a mut self,
        sql: &'static str,
        scope: &'a SupporterReconcileScope,
    ) -> Result<Option<SupporterReconcileWork>, Self::Error> {
        require_statement(sql, SUPPORTER_RECONCILE_LOCK_SQL)?;
        let binds = reconcile_scope_binds(scope)?;
        self.query_opt(
            sql,
            &[
                &binds.customer_id,
                &binds.environment,
                &binds.provider_project_key,
            ],
        )
        .await?
        .map(project_reconcile_work)
        .transpose()
    }

    /// Sample one wall-clock value at the application's requested source call site.
    fn source_now_millis(&mut self) -> i64 {
        system_now_millis()
    }

    /// Sample one wall-clock value for the Sequelize-managed update timestamp.
    fn model_timestamp_millis(&mut self) -> i64 {
        system_now_millis()
    }

    /// Execute only an update shape the typed application can generate.
    async fn update_work(&mut self, update: SupporterReconcileUpdate) -> Result<(), Self::Error> {
        let values = reviewed_update_values(&update)?;
        let references = values
            .iter()
            .map(|value| value.as_sql())
            .collect::<Vec<_>>();
        let updated = self.execute(&update.sql, &references).await?;
        // require the locked row to remain present
        if updated != 1 {
            return Err(DatabaseError::Projection);
        }
        Ok(())
    }

    /// Commit once and recycle only a server-confirmed successful session.
    async fn commit(&mut self) -> Result<(), Self::Error> {
        self.finish("COMMIT").await
    }

    /// Retire a session whose commit result was not confirmed.
    fn discard_failed_commit(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.lease.take();
        std::future::ready(Ok(()))
    }

    /// Roll back once and recycle only a server-confirmed successful session.
    async fn rollback(&mut self) -> Result<(), Self::Error> {
        self.finish("ROLLBACK").await
    }

    /// Retire a session whose rollback result was not confirmed.
    fn discard_failed_rollback(&mut self) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.lease.take();
        std::future::ready(Ok(()))
    }
}

impl RevenueCatWebhookInboxTransaction for Transaction {
    /// Reproduce the exact event find-or-create statement pair.
    async fn find_or_create_event(
        &mut self,
        find_sql: &'static str,
        insert_sql: &'static str,
        scope: &RevenueCatWebhookEventScope,
        bind: RevenueCatWebhookEventCreateBind,
    ) -> Result<RevenueCatWebhookEventFindOrCreate<Self::Error>, Self::Error> {
        require_event_bind(find_sql, insert_sql, scope, &bind)?;
        let found = self.read_event(find_sql, scope).await?;
        // return the stored collision identity before insertion
        if let Some(found) = found {
            return Ok(RevenueCatWebhookEventFindOrCreate::Found(found));
        }
        let event_timestamp = timestamp(bind.event_timestamp_millis)?;
        let next_attempt = timestamp(bind.next_attempt_at_millis)?;
        let model_timestamp = timestamp(system_now_millis())?;
        let environment = bind.environment.as_str();
        let status = bind.status.as_str();
        let inserted = match bind.processed_at_millis {
            Some(processed_at) => {
                // terminal events bind the additional processed timestamp
                let processed_at = timestamp(processed_at)?;
                self.execute(
                    insert_sql,
                    &[
                        &bind.app_id,
                        &0_i32,
                        &bind.body_hash,
                        &environment,
                        &bind.event_id,
                        &event_timestamp,
                        &bind.event_type,
                        &next_attempt,
                        &processed_at,
                        &bind.provider_project_key,
                        &status,
                        &model_timestamp,
                        &model_timestamp,
                    ],
                )
                .await?
            }
            None => {
                self.execute(
                    insert_sql,
                    &[
                        &bind.app_id,
                        &0_i32,
                        &bind.body_hash,
                        &environment,
                        &bind.event_id,
                        &event_timestamp,
                        &bind.event_type,
                        &next_attempt,
                        &bind.provider_project_key,
                        &status,
                        &model_timestamp,
                        &model_timestamp,
                    ],
                )
                .await?
            }
        };
        Ok(if inserted == 1 {
            RevenueCatWebhookEventFindOrCreate::Inserted
        } else if inserted == 0 {
            RevenueCatWebhookEventFindOrCreate::KeyConflict(DatabaseError::Conflict)
        } else {
            return Err(DatabaseError::Projection);
        })
    }

    /// Repeat only the reviewed event collision recovery read.
    async fn read_event_after_key_conflict<'a>(
        &'a mut self,
        sql: &'static str,
        scope: &'a RevenueCatWebhookEventScope,
    ) -> Result<Option<RevenueCatWebhookExistingEvent>, Self::Error> {
        require_statement(sql, REVENUECAT_WEBHOOK_EVENT_FIND_SQL)?;
        self.read_event(sql, scope).await
    }

    /// Resolve one parser-approved UUID through the exact customer projection.
    async fn find_customer<'a>(
        &'a mut self,
        sql: &'static str,
        app_user_id: &'a ParsedRevenueCatAppUserId,
    ) -> Result<Option<RevenueCatWebhookKnownCustomer>, Self::Error> {
        require_statement(sql, REVENUECAT_WEBHOOK_CUSTOMER_FIND_SQL)?;
        let customer_id = SqlUuid::parse(app_user_id.as_str())?;
        self.query_opt(sql, &[&customer_id])
            .await?
            .map(project_customer)
            .transpose()
    }

    /// Insert and decode one exact target row after its reconcile generation exists.
    async fn insert_target(
        &mut self,
        sql: &'static str,
        bind: RevenueCatWebhookTargetCreateBind,
    ) -> Result<(), Self::Error> {
        require_statement(sql, REVENUECAT_WEBHOOK_TARGET_INSERT_SQL)?;
        require_provider(&bind.provider_project_key)?;
        let customer_id = SqlUuid::parse(&bind.customer_id)?;
        let environment = bind.environment.as_str();
        let required_generation = bind
            .required_generation
            .parse::<i64>()
            .map_err(|_| DatabaseError::Projection)?;
        let status = bind.status.as_str();
        let created_at = timestamp(bind.created_at_millis)?;
        let updated_at = timestamp(bind.updated_at_millis)?;
        let row = self
            .query_one(
                sql,
                &[
                    &customer_id,
                    &environment,
                    &bind.event_id,
                    &bind.provider_project_key,
                    &required_generation,
                    &status,
                    &created_at,
                    &updated_at,
                ],
            )
            .await?;
        project_target(row, &bind, customer_id, required_generation)
    }
}

impl Transaction {
    /// Borrow the still-active checked-out lease.
    fn lease(&self) -> Result<&Lease, DatabaseError> {
        self.lease.as_ref().ok_or(DatabaseError::Unavailable)
    }

    /// Run one exact execute request under the non-retrying operation budget.
    async fn execute(
        &self,
        sql: &str,
        binds: &[&(dyn ToSql + Sync)],
    ) -> Result<u64, DatabaseError> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.lease()?;
        lease
            .bounded(deadline, lease.client().execute(sql, binds))
            .await
            .map_err(map_query_failure)
    }

    /// Run one exact optional-row request under the non-retrying operation budget.
    async fn query_opt(
        &self,
        sql: &str,
        binds: &[&(dyn ToSql + Sync)],
    ) -> Result<Option<Row>, DatabaseError> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.lease()?;
        lease
            .bounded(deadline, lease.client().query_opt(sql, binds))
            .await
            .map_err(map_query_failure)
    }

    /// Run one exact required-row request under the non-retrying operation budget.
    async fn query_one(
        &self,
        sql: &str,
        binds: &[&(dyn ToSql + Sync)],
    ) -> Result<Row, DatabaseError> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.lease()?;
        lease
            .bounded(deadline, lease.client().query_one(sql, binds))
            .await
            .map_err(map_query_failure)
    }

    /// Finish exactly once and never replay an uncertain transaction terminal.
    async fn finish(&mut self, statement: &'static str) -> Result<(), DatabaseError> {
        // admit only the two reviewed transaction terminals
        if !matches!(statement, "COMMIT" | "ROLLBACK") {
            return Err(DatabaseError::Statement);
        }
        let deadline = Instant::now() + OPERATION_LIMIT;
        let result = {
            let lease = self.lease()?;
            lease
                .bounded(deadline, lease.client().batch_execute(statement))
                .await
        };
        result.map_err(map_query_failure)?;
        let lease = self.lease.take().ok_or(DatabaseError::Unavailable)?;
        self.pool.release(lease);
        Ok(())
    }

    /// Read and decode the one field used for collision decisions.
    async fn read_event(
        &self,
        sql: &'static str,
        scope: &RevenueCatWebhookEventScope,
    ) -> Result<Option<RevenueCatWebhookExistingEvent>, DatabaseError> {
        require_provider(&scope.provider_project_key)?;
        self.query_opt(sql, &[&scope.event_id, &scope.provider_project_key])
            .await?
            .map(|row| {
                Ok(RevenueCatWebhookExistingEvent {
                    body_hash: row.try_get(2).map_err(|_| DatabaseError::Projection)?,
                })
            })
            .transpose()
    }
}

/// Retain scope bind owners while passing references to the driver.
struct ReconcileScopeBinds {
    customer_id: SqlUuid,
    environment: &'static str,
    provider_project_key: String,
}

/// Own every supported dynamic update bind in driver-ready form.
enum UpdateValue {
    BigInt(i64),
    NullableText(Option<String>),
    Text(String),
    Timestamp(SystemTime),
    Uuid(SqlUuid),
}

impl UpdateValue {
    /// Borrow one driver value without widening accepted Rust types.
    fn as_sql(&self) -> &(dyn ToSql + Sync) {
        match self {
            Self::BigInt(value) => value,
            Self::NullableText(value) => value,
            Self::Text(value) => value,
            Self::Timestamp(value) => value,
            Self::Uuid(value) => value,
        }
    }
}

impl SqlUuid {
    /// Parse canonical UUID text into the exact sixteen-byte wire form.
    fn parse(value: &str) -> Result<Self, DatabaseError> {
        let bytes = value.as_bytes();
        // require the canonical separator layout
        if bytes.len() != 36
            || bytes[8] != b'-'
            || bytes[13] != b'-'
            || bytes[18] != b'-'
            || bytes[23] != b'-'
        {
            return Err(DatabaseError::Projection);
        }
        let mut decoded = [0; 16];
        let mut source = 0;
        let mut target = 0;
        // decode every hexadecimal pair exactly once
        while target < decoded.len() {
            // skip canonical separators
            if matches!(source, 8 | 13 | 18 | 23) {
                source += 1;
            }
            let high = hex(bytes[source]).ok_or(DatabaseError::Projection)?;
            let low = hex(bytes[source + 1]).ok_or(DatabaseError::Projection)?;
            decoded[target] = (high << 4) | low;
            source += 2;
            target += 1;
        }
        Ok(Self(decoded))
    }

    /// Format one UUID exactly as the source customer key.
    fn canonical(self) -> String {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut output = String::with_capacity(36);
        // emit each byte with canonical separators
        for (index, byte) in self.0.into_iter().enumerate() {
            // insert canonical group separators
            if matches!(index, 4 | 6 | 8 | 10) {
                output.push('-');
            }
            output.push(char::from(HEX[usize::from(byte >> 4)]));
            output.push(char::from(HEX[usize::from(byte & 0x0f)]));
        }
        output
    }
}

/// Decode one ASCII hexadecimal digit.
fn hex(value: u8) -> Option<u8> {
    match value {
        b'0'..=b'9' => Some(value - b'0'),
        b'a'..=b'f' => Some(value - b'a' + 10),
        b'A'..=b'F' => Some(value - b'A' + 10),
        _ => None,
    }
}

/// Map transport outcomes without treating any uncertain result as retryable.
fn map_query_failure(failure: QueryFailure) -> DatabaseError {
    match failure {
        QueryFailure::Sql => DatabaseError::Statement,
        QueryFailure::Retired | QueryFailure::DeadlineCancelled | QueryFailure::DeadlineUnknown => {
            DatabaseError::Unavailable
        }
    }
}

/// Accept only the exact reviewed statement constant.
fn require_statement(actual: &str, expected: &str) -> Result<(), DatabaseError> {
    // refuse alternate SQL before touching a session
    if actual != expected {
        return Err(DatabaseError::Statement);
    }
    Ok(())
}

/// Accept only the fixed provider project key owned by this inbox.
fn require_provider(provider_project_key: &str) -> Result<(), DatabaseError> {
    // refuse cross-project mutation
    if provider_project_key != REVENUECAT_PROVIDER_PROJECT_KEY {
        return Err(DatabaseError::Projection);
    }
    Ok(())
}

/// Validate every event statement and duplicated scope bind before querying.
fn require_event_bind(
    find_sql: &str,
    insert_sql: &str,
    scope: &RevenueCatWebhookEventScope,
    bind: &RevenueCatWebhookEventCreateBind,
) -> Result<(), DatabaseError> {
    require_statement(find_sql, REVENUECAT_WEBHOOK_EVENT_FIND_SQL)?;
    require_provider(&scope.provider_project_key)?;
    require_provider(&bind.provider_project_key)?;
    // require the duplicated find-or-create keys to agree
    if scope.event_id != bind.event_id || scope.provider_project_key != bind.provider_project_key {
        return Err(DatabaseError::Projection);
    }
    let terminal = bind.processed_at_millis.is_some();
    // bind terminal status to its one reviewed insert shape
    if terminal
        != (insert_sql == REVENUECAT_WEBHOOK_TERMINAL_EVENT_INSERT_SQL
            && bind.status == RevenueCatWebhookEventStatus::Succeeded)
        || !terminal
            && (insert_sql != REVENUECAT_WEBHOOK_EVENT_INSERT_SQL
                || bind.status != RevenueCatWebhookEventStatus::Pending)
    {
        return Err(DatabaseError::Statement);
    }
    Ok(())
}

/// Convert one reconcile scope into owned exact-order driver binds.
fn reconcile_scope_binds(
    scope: &SupporterReconcileScope,
) -> Result<ReconcileScopeBinds, DatabaseError> {
    require_provider(&scope.provider_project_key)?;
    Ok(ReconcileScopeBinds {
        customer_id: SqlUuid::parse(&scope.customer_id)?,
        environment: scope.environment.as_str(),
        provider_project_key: scope.provider_project_key.clone(),
    })
}

/// Decode only the reconcile fields consumed by the typed application.
fn project_reconcile_work(row: Row) -> Result<SupporterReconcileWork, DatabaseError> {
    let customer_id: SqlUuid = row.try_get(4).map_err(|_| DatabaseError::Projection)?;
    let environment: String = row.try_get(5).map_err(|_| DatabaseError::Projection)?;
    let state: String = row.try_get(14).map_err(|_| DatabaseError::Projection)?;
    Ok(SupporterReconcileWork {
        customer_id: customer_id.canonical(),
        environment: SupporterEnvironment::parse(&environment).ok_or(DatabaseError::Projection)?,
        error_code: row.try_get(6).map_err(|_| DatabaseError::Projection)?,
        lease_expires_at_millis: optional_epoch_millis(
            row.try_get(7).map_err(|_| DatabaseError::Projection)?,
        )?,
        next_attempt_at_millis: epoch_millis(
            row.try_get(9).map_err(|_| DatabaseError::Projection)?,
        )?,
        provider_project_key: row.try_get(10).map_err(|_| DatabaseError::Projection)?,
        requested_at_millis: optional_epoch_millis(
            row.try_get(11).map_err(|_| DatabaseError::Projection)?,
        )?,
        requested_generation: row.try_get(12).map_err(|_| DatabaseError::Projection)?,
        state: parse_reconcile_state(&state)?,
    })
}

/// Decode one known customer UUID from the exact selected column.
fn project_customer(row: Row) -> Result<RevenueCatWebhookKnownCustomer, DatabaseError> {
    let customer_id: SqlUuid = row.try_get(2).map_err(|_| DatabaseError::Projection)?;
    Ok(RevenueCatWebhookKnownCustomer {
        customer_id: customer_id.canonical(),
    })
}

/// Decode and compare the complete target insert return projection.
fn project_target(
    row: Row,
    bind: &RevenueCatWebhookTargetCreateBind,
    customer_id: SqlUuid,
    required_generation: i64,
) -> Result<(), DatabaseError> {
    let returned_customer: SqlUuid = row.try_get(1).map_err(|_| DatabaseError::Projection)?;
    let environment: String = row.try_get(2).map_err(|_| DatabaseError::Projection)?;
    let status: String = row.try_get(7).map_err(|_| DatabaseError::Projection)?;
    let completed_at: Option<SystemTime> = row.try_get(0).map_err(|_| DatabaseError::Projection)?;
    let error_code: Option<String> = row.try_get(3).map_err(|_| DatabaseError::Projection)?;
    let created_at = epoch_millis(row.try_get(8).map_err(|_| DatabaseError::Projection)?)?;
    let updated_at = epoch_millis(row.try_get(9).map_err(|_| DatabaseError::Projection)?)?;
    // reject any database-side rewrite or projection drift
    if completed_at.is_some()
        || error_code.is_some()
        || returned_customer != customer_id
        || environment != bind.environment.as_str()
        || row
            .try_get::<_, String>(4)
            .map_err(|_| DatabaseError::Projection)?
            != bind.event_id
        || row
            .try_get::<_, String>(5)
            .map_err(|_| DatabaseError::Projection)?
            != bind.provider_project_key
        || row
            .try_get::<_, i64>(6)
            .map_err(|_| DatabaseError::Projection)?
            != required_generation
        || status != bind.status.as_str()
        || created_at != bind.created_at_millis
        || updated_at != bind.updated_at_millis
    {
        return Err(DatabaseError::Projection);
    }
    Ok(())
}

/// Parse only states allowed by the checked-in database constraint.
fn parse_reconcile_state(value: &str) -> Result<SupporterReconcileState, DatabaseError> {
    match value {
        "idle" => Ok(SupporterReconcileState::Idle),
        "pending" => Ok(SupporterReconcileState::Pending),
        "running" => Ok(SupporterReconcileState::Running),
        "failed" => Ok(SupporterReconcileState::Failed),
        _ => Err(DatabaseError::Projection),
    }
}

/// Validate and convert the exact dynamic dirty-field update allowlist.
fn reviewed_update_values(
    update: &SupporterReconcileUpdate,
) -> Result<Vec<UpdateValue>, DatabaseError> {
    let binds = &update.binds;
    // every legal update includes generation, updated timestamp, and three keys
    if binds.len() < 5 || binds.len() > 9 {
        return Err(DatabaseError::Statement);
    }
    let key_start = binds.len() - 3;
    let customer_id = match &binds[key_start] {
        SupporterReconcileBind::Text(value) => SqlUuid::parse(value)?,
        _ => return Err(DatabaseError::Statement),
    };
    let environment = match &binds[key_start + 1] {
        SupporterReconcileBind::Text(value) if SupporterEnvironment::parse(value).is_some() => {
            value.clone()
        }
        _ => return Err(DatabaseError::Statement),
    };
    let provider_project_key = match &binds[key_start + 2] {
        SupporterReconcileBind::Text(value) => {
            require_provider(value)?;
            value.clone()
        }
        _ => return Err(DatabaseError::Statement),
    };
    let mut index = 0;
    let mut columns = Vec::new();
    let mut values = Vec::new();
    let clears_error = update.sql.contains("\"errorCode\"=");
    let updates_next_attempt = update.sql.contains("\"nextAttemptAt\"=");
    let updates_requested_at = update.sql.contains("\"requestedAt\"=");
    let updates_state = update.sql.contains("\"state\"=");
    // error clearing may occur only first
    if clears_error {
        // require the only application-generated nullable assignment
        if !matches!(
            binds.get(index),
            Some(SupporterReconcileBind::NullableText(None))
        ) {
            return Err(DatabaseError::Statement);
        }
        columns.push("\"errorCode\"");
        values.push(UpdateValue::NullableText(None));
        index += 1;
    }
    // next-attempt date may occur only before requested-at
    if updates_next_attempt {
        let value = match binds.get(index) {
            Some(SupporterReconcileBind::TimestampMillis(value)) => *value,
            _ => return Err(DatabaseError::Statement),
        };
        columns.push("\"nextAttemptAt\"");
        values.push(UpdateValue::Timestamp(timestamp(value)?));
        index += 1;
    }
    // requested-at date may independently be omitted
    if updates_requested_at {
        let value = match binds.get(index) {
            Some(SupporterReconcileBind::TimestampMillis(value)) => *value,
            _ => return Err(DatabaseError::Statement),
        };
        columns.push("\"requestedAt\"");
        values.push(UpdateValue::Timestamp(timestamp(value)?));
        index += 1;
    }
    let generation = match binds.get(index) {
        Some(SupporterReconcileBind::BigInt(value)) if *value >= 1 => *value,
        _ => return Err(DatabaseError::Statement),
    };
    columns.push("\"requestedGeneration\"");
    values.push(UpdateValue::BigInt(generation));
    index += 1;
    // state changes may occur only after generation
    if updates_state {
        let value = match binds.get(index) {
            Some(SupporterReconcileBind::Text(value))
                if matches!(value.as_str(), "pending" | "running") =>
            {
                value
            }
            _ => return Err(DatabaseError::Statement),
        };
        columns.push("\"state\"");
        values.push(UpdateValue::Text(value.clone()));
        index += 1;
    }
    let updated_at = match binds.get(index) {
        Some(SupporterReconcileBind::TimestampMillis(value)) => *value,
        _ => return Err(DatabaseError::Statement),
    };
    columns.push("\"updatedAt\"");
    values.push(UpdateValue::Timestamp(timestamp(updated_at)?));
    index += 1;
    // require the dynamic columns to end before the three keys
    if index != key_start {
        return Err(DatabaseError::Statement);
    }
    let assignments = columns
        .iter()
        .enumerate()
        .map(|(position, column)| format!("{column}=${}", position + 1))
        .collect::<Vec<_>>()
        .join(",");
    let first_key = values.len() + 1;
    let expected = format!(
        "UPDATE \"SupporterReconcileWorks\" SET {assignments} WHERE \"customerId\" = ${first_key} AND \"environment\" = ${} AND \"providerProjectKey\" = ${}",
        first_key + 1,
        first_key + 2
    );
    // compare the complete generated SQL, including key positions
    if update.sql != expected {
        return Err(DatabaseError::Statement);
    }
    values.extend([
        UpdateValue::Uuid(customer_id),
        UpdateValue::Text(environment),
        UpdateValue::Text(provider_project_key),
    ]);
    Ok(values)
}

/// Convert signed JavaScript milliseconds to the driver's timestamp type.
fn timestamp(millis: i64) -> Result<SystemTime, DatabaseError> {
    let duration = Duration::from_millis(millis.unsigned_abs());
    // preserve dates on either side of the Unix epoch
    if millis < 0 {
        UNIX_EPOCH.checked_sub(duration)
    } else {
        UNIX_EPOCH.checked_add(duration)
    }
    .ok_or(DatabaseError::Projection)
}

/// Convert one driver timestamp to signed JavaScript milliseconds.
fn epoch_millis(value: SystemTime) -> Result<i64, DatabaseError> {
    let value = match value.duration_since(UNIX_EPOCH) {
        Ok(duration) => {
            i128::try_from(duration.as_millis()).map_err(|_| DatabaseError::Projection)?
        }
        Err(error) => {
            -i128::try_from(error.duration().as_millis()).map_err(|_| DatabaseError::Projection)?
        }
    };
    i64::try_from(value).map_err(|_| DatabaseError::Projection)
}

/// Convert one nullable driver timestamp without inventing a sentinel.
fn optional_epoch_millis(value: Option<SystemTime>) -> Result<Option<i64>, DatabaseError> {
    value.map(epoch_millis).transpose()
}

/// Sample current wall-clock milliseconds without panicking on clock drift.
fn system_now_millis() -> i64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(duration) => i64::try_from(duration.as_millis()).unwrap_or(i64::MAX),
        Err(error) => -i64::try_from(error.duration().as_millis()).unwrap_or(i64::MAX),
    }
}

/// Exercise terminal, duplicate, collision, and known-customer target lifecycles.
pub(super) async fn verify_disposable(database: &ReadinessDatabase) -> Result<(), DatabaseError> {
    database
        .require_fixture()
        .map_err(|_| DatabaseError::Unavailable)?;
    let terminal = RevenueCatWebhookInboxEnvelope::from_parser_boundary(
        Some("fixture-app".to_owned()),
        Vec::new(),
        SupporterEnvironment::Production,
        "fixture-terminal".to_owned(),
        1_800_000_000_123,
        "TEST".to_owned(),
    );
    let targeted = RevenueCatWebhookInboxEnvelope::from_parser_boundary(
        Some("fixture-app".to_owned()),
        vec![
            ParsedRevenueCatAppUserId::from_parser_boundary(FIXTURE_CUSTOMER_ID)
                .ok_or(DatabaseError::Projection)?,
        ],
        SupporterEnvironment::Production,
        "fixture-targeted".to_owned(),
        1_800_000_001_234,
        "TEST".to_owned(),
    );
    let first_hash = RevenueCatWebhookBodyHash::from_sha256_hex(&"1".repeat(64))
        .ok_or(DatabaseError::Projection)?;
    let second_hash = RevenueCatWebhookBodyHash::from_sha256_hex(&"2".repeat(64))
        .ok_or(DatabaseError::Projection)?;
    let mut store = Database::new(database);
    let first = ingest_revenuecat_webhook(&mut store, &terminal, &first_hash)
        .await
        .map_err(|_| DatabaseError::Unavailable)?;
    // require the initial terminal insertion
    if first.duplicate || first.event_id != "fixture-terminal" {
        return Err(DatabaseError::Projection);
    }
    let duplicate = ingest_revenuecat_webhook(&mut store, &terminal, &first_hash)
        .await
        .map_err(|_| DatabaseError::Unavailable)?;
    // require same-body duplicate recognition
    if !duplicate.duplicate || duplicate.event_id != "fixture-terminal" {
        return Err(DatabaseError::Projection);
    }
    let collision = ingest_revenuecat_webhook(&mut store, &terminal, &second_hash).await;
    // require collision rollback instead of overwrite
    if !matches!(
        collision,
        Err(RevenueCatWebhookInboxError {
            failure: RevenueCatWebhookInboxFailure::BodyHashCollision,
            terminal: RevenueCatWebhookInboxTerminal::RolledBack,
        })
    ) {
        return Err(DatabaseError::Projection);
    }
    let target = ingest_revenuecat_webhook(&mut store, &targeted, &second_hash)
        .await
        .map_err(|_| DatabaseError::Unavailable)?;
    // require the known-customer target lifecycle
    if target.duplicate || target.event_id != "fixture-targeted" {
        return Err(DatabaseError::Projection);
    }
    let target_duplicate = ingest_revenuecat_webhook(&mut store, &targeted, &second_hash)
        .await
        .map_err(|_| DatabaseError::Unavailable)?;
    // require duplicate short-circuit before a second generation
    if !target_duplicate.duplicate {
        return Err(DatabaseError::Projection);
    }
    store.close().await;
    Ok(())
}
