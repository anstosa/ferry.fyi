//! Bind the existing public-content SQL owner to bounded physical PostgreSQL sessions.

use super::postgres::{Lease, Pool, ReadinessDatabase};
use bytes::{BufMut, BytesMut};
use ferry_application::{
    api::public_content_read::{
        PUBLIC_SITE_CONTROL_READ_OR_CREATE, PublicAnnouncement, PublicAnnouncementRead,
        PublicSiteControlReadOrCreate, PublicSiteControlRow, StartedPublicContentRead,
        StoredCrawlerPolicy,
    },
    persistence::{
        keyed_find_or_create::KeyedReadScope,
        public_content_sql::{
            PublicContentSqlEffects, PublicContentSqlError, PublicContentSqlReadKind,
            PublicContentSqlTaskOwner, PublicContentSqlTransport, PublicSiteControlCreateBind,
        },
    },
};
use serde_json::Value as JsonValue;
use std::{
    error::Error,
    future::Future,
    io,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    runtime::Handle,
    sync::{Semaphore, oneshot},
    task::JoinSet,
    time::timeout,
};
use tokio_postgres::{
    Client, Row,
    types::{FromSql, IsNull, ToSql, Type, to_sql_checked},
};

const OPERATION_LIMIT: Duration = Duration::from_millis(2_500);
type ContentResult<T> = Result<T, PublicContentSqlError<DatabaseError>>;

pub(super) struct Database {
    primary: Pool,
    conflicts: Pool,
    admission: Arc<Semaphore>,
    // keep connection drivers on the construction runtime
    runtime: Handle,
    tasks: Mutex<JoinSet<()>>,
}

impl Database {
    /// Reserve primary capacity for both detached reads and separate conflict-reread sessions.
    pub(super) fn new(database: &ReadinessDatabase) -> Arc<Self> {
        Arc::new(Self {
            primary: database.pool(4),
            conflicts: database.pool(2),
            admission: Arc::new(Semaphore::new(32)),
            runtime: Handle::current(),
            tasks: Mutex::new(JoinSet::new()),
        })
    }

    /// Give the application owner only its exact typed content SQL effects.
    pub(super) fn effects(self: &Arc<Self>) -> Effects {
        PublicContentSqlEffects::new(Owner(Arc::clone(self)))
    }

    /// Drain admitted operations before closing both private pools.
    pub(super) async fn close(&self) {
        self.admission.close();
        let mut tasks = std::mem::take(&mut *self.tasks.lock().expect("content tasks"));
        // bound shutdown even if PostgreSQL stops responding mid-query
        if timeout(OPERATION_LIMIT, async {
            while tasks.join_next().await.is_some() {}
        })
        .await
        .is_err()
        {
            tasks.shutdown().await;
        }
        futures_util::future::join(self.primary.close(), self.conflicts.close()).await;
    }
}

pub(super) struct Owner(Arc<Database>);
pub(super) type Effects = PublicContentSqlEffects<Owner>;

#[derive(Debug, Eq, PartialEq)]
pub(super) struct DatabaseError;

pub(super) struct Started<T>(oneshot::Receiver<ContentResult<T>>);

impl<T: Send> StartedPublicContentRead for Started<T> {
    type Output = T;
    type Error = PublicContentSqlError<DatabaseError>;

    /// Observe an already-owned operation without making its lifetime depend on HTTP.
    async fn settle(self) -> ContentResult<T> {
        self.0
            .await
            .unwrap_or(Err(PublicContentSqlError::ExecutionUnavailable))
    }
}

impl PublicContentSqlTaskOwner for Owner {
    type Transport = Transport;
    type Read<T: Send + 'static> = Started<T>;

    /// Share only the selected physical content pools.
    fn transport(&mut self, _: PublicContentSqlReadKind) -> Transport {
        Transport(Arc::clone(&self.0))
    }

    /// Own every admitted operation even if its sibling or HTTP observation is dropped.
    fn issue<T: Send + 'static>(
        &mut self,
        operation: impl Future<Output = ContentResult<T>> + Send + 'static,
    ) -> Started<T> {
        let (sender, receiver) = oneshot::channel();
        // reject excess or shutdown work before acquiring a database session
        let Ok(permit) = Arc::clone(&self.0.admission).try_acquire_owned() else {
            let _ = sender.send(Err(PublicContentSqlError::ExecutionUnavailable));
            return Started(receiver);
        };
        let mut tasks = self.0.tasks.lock().expect("content tasks");
        // keep completed detached operations out of the retained task roster
        while tasks.try_join_next().is_some() {}
        // preserve one stable runtime across caller lanes
        tasks.spawn_on(
            async move {
                let _permit = permit;
                let result = timeout(OPERATION_LIMIT, operation)
                    .await
                    .unwrap_or(Err(PublicContentSqlError::ExecutionUnavailable));
                let _ = sender.send(result);
            },
            &self.0.runtime,
        );
        Started(receiver)
    }
}

pub(super) struct Transport(Arc<Database>);

pub(super) struct Transaction {
    lease: Lease,
    failed: bool,
}

impl PublicContentSqlTransport for Transport {
    type Error = DatabaseError;
    type Transaction = Transaction;

    /// Open the singleton's internal transaction on an exclusively owned session.
    async fn begin_site_control(&mut self) -> Result<Transaction, DatabaseError> {
        let lease = self.0.primary.checkout().await.ok_or(DatabaseError)?;
        lease
            .client()
            .batch_execute("BEGIN")
            .await
            .map_err(|_| DatabaseError)?;
        Ok(Transaction {
            lease,
            failed: false,
        })
    }

    /// Read inside the transaction or through the independently reserved conflict pool.
    async fn select_site_control<'a>(
        &'a mut self,
        scope: KeyedReadScope<'a, Transaction>,
        sql: &'static str,
        request: PublicSiteControlReadOrCreate,
    ) -> Result<Option<PublicSiteControlRow>, DatabaseError> {
        match scope {
            KeyedReadScope::Inside(transaction) => {
                let result = select_site_control(transaction.lease.client(), sql, request).await;
                transaction.failed |= result.is_err();
                result
            }
            KeyedReadScope::Outside => {
                let lease = self.0.conflicts.checkout().await.ok_or(DatabaseError)?;
                let result = select_site_control(lease.client(), sql, request).await;
                // never recycle a partially observed outside read
                if result.is_ok() {
                    self.0.conflicts.release(lease);
                }
                result
            }
        }
    }

    /// Sample the model-managed clock only after the initial singleton lookup is absent.
    fn sample_site_control_create_millis(&mut self) -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|elapsed| elapsed.as_millis().try_into().ok())
            .unwrap_or(-1)
    }

    /// Insert exact model defaults and return None only for the named-key conflict.
    async fn insert_site_control<'a>(
        &'a mut self,
        transaction: &'a mut Transaction,
        sql: &'static str,
        bind: PublicSiteControlCreateBind,
    ) -> Result<Option<PublicSiteControlRow>, DatabaseError> {
        let result = insert_site_control(transaction.lease.client(), sql, bind).await;
        transaction.failed |= result.is_err();
        result
    }

    /// Observe finally-commit semantics and retire any session that saw a failed body operation.
    async fn commit_site_control(&mut self, transaction: Transaction) -> Result<(), DatabaseError> {
        transaction
            .lease
            .client()
            .batch_execute("COMMIT")
            .await
            .map_err(|_| DatabaseError)?;
        // only a completely successful transaction may rejoin the idle pool
        if !transaction.failed {
            self.0.primary.release(transaction.lease);
        }
        Ok(())
    }

    /// Read published notices on primary capacity independent of the singleton transaction.
    async fn select_public_announcements(
        &mut self,
        sql: &'static str,
        request: PublicAnnouncementRead,
    ) -> Result<Vec<PublicAnnouncement>, DatabaseError> {
        let lease = self.0.primary.checkout().await.ok_or(DatabaseError)?;
        let result = select_announcements(lease.client(), sql, request).await;
        // only a complete ordered result may return its session to the pool
        if result.is_ok() {
            self.0.primary.release(lease);
        }
        result
    }
}

/// Bind the fixed singleton key and project its exact public fields.
async fn select_site_control(
    client: &Client,
    sql: &'static str,
    request: PublicSiteControlReadOrCreate,
) -> Result<Option<PublicSiteControlRow>, DatabaseError> {
    // reject changed keys or defaults even when called outside the typed application owner
    if request != PUBLIC_SITE_CONTROL_READ_OR_CREATE {
        return Err(DatabaseError);
    }
    let row = client
        .query_opt(sql, &[&request.key])
        .await
        .map_err(|_| DatabaseError)?;
    row.map(|row| project_site_control(row, request.key))
        .transpose()
}

/// Bind the exact singleton defaults, JSONB policy and shared creation/update timestamp.
async fn insert_site_control(
    client: &Client,
    sql: &'static str,
    bind: PublicSiteControlCreateBind,
) -> Result<Option<PublicSiteControlRow>, DatabaseError> {
    // the physical adapter accepts only the application's canonical create bind
    if bind.request != PUBLIC_SITE_CONTROL_READ_OR_CREATE || bind.ads_enabled {
        return Err(DatabaseError);
    }
    let millis = u64::try_from(bind.created_updated_at_millis).map_err(|_| DatabaseError)?;
    let timestamp = UNIX_EPOCH
        .checked_add(Duration::from_millis(millis))
        .ok_or(DatabaseError)?;
    let defaults = bind.request.defaults;
    let crawler_policy = StoredJson(serde_json::json!({
        "aiCrawlers": defaults.crawler_ai_crawlers,
        "disallowPaths": defaults.crawler_disallow_paths,
    }));
    let row = client
        .query_opt(
            sql,
            &[
                &bind.request.key,
                &crawler_policy,
                &defaults.leaderboard_indexing_enabled,
                &defaults.leaderboard_sharing_enabled,
                &defaults.maintenance_enabled,
                &defaults.maintenance_message,
                &bind.ads_enabled,
                &timestamp,
            ],
        )
        .await
        .map_err(|_| DatabaseError)?;
    row.map(|row| project_site_control(row, bind.request.key))
        .transpose()
}

/// Execute the exact public announcement query and preserve database order.
async fn select_announcements(
    client: &Client,
    sql: &'static str,
    _: PublicAnnouncementRead,
) -> Result<Vec<PublicAnnouncement>, DatabaseError> {
    let rows = client.query(sql, &[]).await.map_err(|_| DatabaseError)?;
    // projection preserves the query's existing order
    rows.into_iter().map(project_announcement).collect()
}

/// Project public singleton fields and reject any row for another key.
fn project_site_control(
    row: Row,
    expected_key: &str,
) -> Result<PublicSiteControlRow, DatabaseError> {
    // the fixed primary key remains a custody check even though it is not public output
    if row.try_get::<_, &str>(2).map_err(|_| DatabaseError)? != expected_key {
        return Err(DatabaseError);
    }
    let StoredJson(policy) = row.try_get(1).map_err(|_| DatabaseError)?;
    Ok(PublicSiteControlRow {
        crawler_policy: stored_policy(policy),
        leaderboard_indexing_enabled: row.try_get(3).map_err(|_| DatabaseError)?,
        leaderboard_sharing_enabled: row.try_get(4).map_err(|_| DatabaseError)?,
        maintenance_enabled: row.try_get(5).map_err(|_| DatabaseError)?,
        maintenance_message: row.try_get(6).map_err(|_| DatabaseError)?,
    })
}

/// Preserve malformed stored field types as absent for the existing normalizer.
fn stored_policy(value: JsonValue) -> StoredCrawlerPolicy {
    let Some(object) = value.as_object() else {
        return StoredCrawlerPolicy::default();
    };
    let ai_crawlers = object
        .get("aiCrawlers")
        .and_then(JsonValue::as_str)
        .map(str::to_owned);
    let disallow_paths = object
        .get("disallowPaths")
        .and_then(JsonValue::as_array)
        .map(|paths| {
            paths
                .iter()
                .map(|path| path.as_str().map(str::to_owned))
                .collect()
        });
    StoredCrawlerPolicy {
        ai_crawlers,
        disallow_paths,
    }
}

/// Project only the three public announcement columns.
fn project_announcement(row: Row) -> Result<PublicAnnouncement, DatabaseError> {
    Ok(PublicAnnouncement {
        id: row.try_get::<_, UuidText>(0).map_err(|_| DatabaseError)?.0,
        title: row.try_get(1).map_err(|_| DatabaseError)?,
        body: row.try_get(2).map_err(|_| DatabaseError)?,
    })
}

#[derive(Debug)]
struct StoredJson(JsonValue);

impl<'a> FromSql<'a> for StoredJson {
    /// Decode PostgreSQL JSON/JSONB without enabling an extra driver feature.
    fn from_sql(ty: &Type, raw: &'a [u8]) -> Result<Self, Box<dyn Error + Sync + Send>> {
        let bytes = if *ty == Type::JSONB {
            // PostgreSQL JSONB binary format begins with the supported version byte
            if raw.first() != Some(&1) {
                return Err(Box::new(io::Error::other("unsupported jsonb version")));
            }
            &raw[1..]
        } else {
            raw
        };
        Ok(Self(serde_json::from_slice(bytes)?))
    }

    /// Admit only the two PostgreSQL JSON wire types.
    fn accepts(ty: &Type) -> bool {
        *ty == Type::JSON || *ty == Type::JSONB
    }
}

impl ToSql for StoredJson {
    /// Encode the exact JSON value using PostgreSQL's JSON or JSONB wire format.
    fn to_sql(
        &self,
        ty: &Type,
        output: &mut BytesMut,
    ) -> Result<IsNull, Box<dyn Error + Sync + Send>> {
        // JSONB binary format requires its supported version byte
        if *ty == Type::JSONB {
            output.put_u8(1);
        }
        serde_json::to_writer(output.writer(), &self.0)?;
        Ok(IsNull::No)
    }

    /// Admit only the two PostgreSQL JSON wire types.
    fn accepts(ty: &Type) -> bool {
        *ty == Type::JSON || *ty == Type::JSONB
    }

    to_sql_checked!();
}

struct UuidText(String);

impl<'a> FromSql<'a> for UuidText {
    /// Format a PostgreSQL UUID from its fixed 16-byte binary representation.
    fn from_sql(_: &Type, raw: &'a [u8]) -> Result<Self, Box<dyn Error + Sync + Send>> {
        let bytes: [u8; 16] = raw
            .try_into()
            .map_err(|_| io::Error::other("invalid uuid width"))?;
        Ok(Self(format!(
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
        )))
    }

    /// Admit only PostgreSQL UUID values.
    fn accepts(ty: &Type) -> bool {
        *ty == Type::UUID
    }
}
