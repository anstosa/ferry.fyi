//! Bind public ad serving and idempotent event claims to scoped PostgreSQL sessions.

use super::{
    admin_ads_sql::parse_placement_key,
    fare_sql::PgDate,
    native_sql::Uuid,
    openai_camera_prepare::lower_hash,
    postgres::{Lease, Pool, ReadinessDatabase},
    production_http::unix_time_milliseconds,
};
use ferry_application::{
    contract::generated_ads::ParsedAdPlacementKey,
    jobs::forecast_public_named_zone::{
        PublicForecastNamedZones, ReviewedPublicForecastNamedZones,
    },
    persistence::{
        ad_exposure_claim::{
            AdClaimError, AdClaimTransaction, AdClaimTransport, AdClickTransport,
            CampaignIncrement, ClaimExposure, ClaimUpdate,
        },
        ad_exposure_issue::{
            AdExposureCampaign, AdExposureCampaignRead, AdExposureInsertBind,
            AdExposurePacificBucket, AdExposurePlacement, AdExposureSiteControl,
        },
        ad_serving_sql::{
            AdPlacementCreateBind, AdServingFindKind, AdServingSqlTransport,
            AdSiteControlCreateBind,
        },
        ad_serving_task_bridge::{AdExposureInsertTransport, AdServingTaskRuntime},
        keyed_find_or_create::KeyedReadScope,
    },
    ssr::snapshot_scalars::ecmascript_iso,
};
use ring::rand::{SecureRandom, SystemRandom};
use sha2::{Digest, Sha256};
use std::{
    future::Future,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    task::JoinSet,
    time::{Instant, timeout, timeout_at},
};
use tokio_postgres::{
    Row,
    types::{FromSql, ToSql},
};

const LIMIT: Duration = Duration::from_secs(4);

#[derive(Clone)]
pub(super) struct Database {
    pool: Arc<Pool>,
    tasks: Arc<Mutex<JoinSet<()>>>,
    enabled: Option<Arc<str>>,
}

impl Database {
    /// Use only the shared process measurement switch and already verified PostgreSQL.
    pub(super) fn new(database: &ReadinessDatabase, enabled: Option<String>) -> Self {
        Self {
            pool: Arc::new(database.pool(4)),
            tasks: Arc::new(Mutex::new(JoinSet::new())),
            enabled: enabled.map(Arc::from),
        }
    }

    /// Allow already issued database receipts to settle before closing their pool.
    pub(super) async fn close(&self) {
        let mut tasks = std::mem::take(&mut *self.tasks.lock().expect("public ad tasks"));
        if timeout(LIMIT, async { while tasks.join_next().await.is_some() {} })
            .await
            .is_err()
        {
            tasks.shutdown().await;
        }
        self.pool.close().await;
    }

    /// Capture one bounded session, handing it out only after BEGIN settles.
    async fn begin_statement(&self) -> Result<Transaction, Error> {
        let deadline = Instant::now() + LIMIT;
        let lease = timeout_at(deadline, self.pool.checkout())
            .await
            .ok()
            .flatten()
            .ok_or(Error)?;
        lease
            .bounded(deadline, lease.client().batch_execute("BEGIN"))
            .await
            .map_err(|_| Error)?;
        Ok(Transaction {
            pool: Arc::clone(&self.pool),
            lease: Some(lease),
            deadline,
        })
    }

    /// Run an indexed read with exact SQL and return only a definitely reusable lease.
    async fn read(
        &self,
        sql: &'static str,
        binds: &[&(dyn ToSql + Sync)],
    ) -> Result<Vec<Row>, Error> {
        let deadline = Instant::now() + LIMIT;
        let lease = timeout_at(deadline, self.pool.checkout())
            .await
            .ok()
            .flatten()
            .ok_or(Error)?;
        let rows = lease
            .bounded(deadline, lease.client().query(sql, binds))
            .await
            .map_err(|_| Error)?;
        self.pool.release(lease);
        Ok(rows)
    }

    /// Use the same bound query for either retained or out-of-transaction reads.
    async fn keyed(
        &self,
        scope: KeyedReadScope<'_, Transaction>,
        sql: &'static str,
        key: &str,
    ) -> Result<Vec<Row>, Error> {
        match scope {
            KeyedReadScope::Inside(tx) => tx.query(sql, &[&key]).await,
            KeyedReadScope::Outside => self.read(sql, &[&key]).await,
        }
    }
}

/// Opaque physical failure excludes row, token and query contents from diagnostics.
#[derive(Clone, Copy, Debug)]
pub(super) struct Error;

pub(super) struct Transaction {
    pool: Arc<Pool>,
    lease: Option<Lease>,
    deadline: Instant,
}

impl Transaction {
    /// Execute only the current transaction's query against its retained driver.
    async fn query(&self, sql: &str, binds: &[&(dyn ToSql + Sync)]) -> Result<Vec<Row>, Error> {
        let lease = self.lease.as_ref().ok_or(Error)?;
        lease
            .bounded(self.deadline, lease.client().query(sql, binds))
            .await
            .map_err(|_| Error)
    }

    /// Preserve transactional ordering for one result-free typed mutation.
    async fn mutate(&mut self, sql: &str, binds: &[&(dyn ToSql + Sync)]) -> Result<u64, Error> {
        let lease = self.lease.as_ref().ok_or(Error)?;
        lease
            .bounded(self.deadline, lease.client().execute(sql, binds))
            .await
            .map_err(|_| Error)
    }

    /// Return to the pool only after the exact settled transaction command.
    async fn finish(&mut self, command: &'static str) -> Result<(), Error> {
        let lease = self.lease.take().ok_or(Error)?;
        lease
            .bounded(self.deadline, lease.client().batch_execute(command))
            .await
            .map_err(|_| Error)?;
        self.pool.release(lease);
        Ok(())
    }
}

impl AdServingSqlTransport for Database {
    type Error = Error;
    type Transaction = Transaction;

    /// Admit independently started placement and singleton transactions.
    async fn begin(&mut self, _: AdServingFindKind) -> Result<Transaction, Error> {
        self.begin_statement().await
    }

    /// Read the exact key using existing find-or-create scope.
    async fn select_placement<'a>(
        &'a mut self,
        scope: KeyedReadScope<'a, Transaction>,
        sql: &'static str,
        key: &'a str,
    ) -> Result<Option<AdExposurePlacement>, Error> {
        self.keyed(scope, sql, key)
            .await?
            .first()
            .map(placement)
            .transpose()
    }

    /// Read the exact singleton under its retained source ordering.
    async fn select_site_control<'a>(
        &'a mut self,
        scope: KeyedReadScope<'a, Transaction>,
        sql: &'static str,
        key: &'static str,
    ) -> Result<Option<AdExposureSiteControl>, Error> {
        self.keyed(scope, sql, key)
            .await?
            .first()
            .map(site)
            .transpose()
    }

    /// Sample one write clock separate from the read decision.
    fn sample_model_timestamp(&mut self) -> i64 {
        now()
    }

    /// Bind placement defaults and preserve target-key conflict as an empty result.
    async fn create_placement<'a>(
        &'a mut self,
        tx: &'a mut Transaction,
        sql: &'static str,
        bind: AdPlacementCreateBind<'a>,
    ) -> Result<Option<AdExposurePlacement>, Error> {
        let defaults = &bind.request.defaults;
        let at = timestamp(bind.created_updated_at_ms)?;
        tx.query(
            sql,
            &[
                &defaults.advertiser_name,
                &defaults.arrival_terminal_id,
                &defaults.body,
                &bind.cta_label,
                &defaults.departure_terminal_id,
                &defaults.enabled,
                &defaults.headline,
                &defaults.key,
                &defaults.slot.as_str(),
                &defaults.target_url,
                &at,
                &at,
            ],
        )
        .await?
        .first()
        .map(placement)
        .transpose()
    }

    /// Use the exact fixed singleton defaults shared with the existing admin owner.
    async fn create_site_control<'a>(
        &'a mut self,
        tx: &'a mut Transaction,
        sql: &'static str,
        bind: AdSiteControlCreateBind,
    ) -> Result<Option<AdExposureSiteControl>, Error> {
        let default = bind.request;
        let at = timestamp(bind.created_updated_at_ms)?;
        let policy = EmptyPolicy;
        tx.query(
            sql,
            &[
                &default.ads_enabled,
                &policy,
                &default.key,
                &default.leaderboard_indexing_enabled,
                &default.leaderboard_sharing_enabled,
                &default.maintenance_enabled,
                &default.maintenance_message,
                &at,
                &at,
            ],
        )
        .await?
        .first()
        .map(site)
        .transpose()
    }

    /// settle the internal find-or-create transaction exactly once
    async fn commit(&mut self, mut tx: Transaction) -> Result<(), Error> {
        tx.finish("COMMIT").await
    }

    /// Read only the latest source-eligible campaign across the identical time predicates.
    async fn select_campaign(
        &mut self,
        query: AdExposureCampaignRead,
    ) -> Result<Option<AdExposureCampaign>, Error> {
        let args: &[&(dyn ToSql + Sync)] = &[
            &timestamp(query.ended_early_after_millis)?,
            &timestamp(query.ends_after_millis)?,
            &query.placement_key,
            &timestamp(query.starts_at_or_before_millis)?,
        ];
        self.read(query.sql, args)
            .await?
            .first()
            .map(|row| {
                Ok(AdExposureCampaign {
                    advertiser_name: get(row, 0)?,
                    body: get(row, 2)?,
                    headline: get(row, 7)?,
                    id: get::<Uuid>(row, 8)?.text(),
                    placement_key: get(row, 9)?,
                    target_url: get(row, 13)?,
                })
            })
            .transpose()
    }
}

#[derive(Debug)]
struct EmptyPolicy;

impl ToSql for EmptyPolicy {
    /// encode the source's empty crawler object as PostgreSQL JSONB
    fn to_sql(
        &self,
        _: &tokio_postgres::types::Type,
        out: &mut bytes::BytesMut,
    ) -> Result<tokio_postgres::types::IsNull, Box<dyn std::error::Error + Send + Sync>> {
        out.extend_from_slice(b"\x01{}");
        Ok(tokio_postgres::types::IsNull::No)
    }

    /// refuse any legacy type which is not the reviewed singleton column
    fn accepts(kind: &tokio_postgres::types::Type) -> bool {
        *kind == tokio_postgres::types::Type::JSONB
    }

    tokio_postgres::types::to_sql_checked!();
}

/// Obtain the exact owned placement flag from a canonical projection.
fn placement(row: &Row) -> Result<AdExposurePlacement, Error> {
    Ok(AdExposurePlacement {
        enabled: get(row, 5)?,
    })
}

/// Obtain the exact singleton measurement flag from a canonical projection.
fn site(row: &Row) -> Result<AdExposureSiteControl, Error> {
    Ok(AdExposureSiteControl {
        ads_enabled: get(row, 0)?,
    })
}

impl AdExposureInsertTransport for Database {
    type Error = Error;

    /// Insert only minimal exposure state and the token hash, never the raw token.
    async fn insert(&mut self, sql: &'static str, bind: AdExposureInsertBind) -> Result<(), Error> {
        let at = timestamp(bind.created_updated_at_millis)?;
        let campaign = bind
            .campaign_id
            .as_deref()
            .map(Uuid::parse)
            .transpose()
            .map_err(|_| Error)?;
        let rows = self
            .read(
                sql,
                &[
                    &date(&bind.business_date)?,
                    &bind.business_hour,
                    &campaign,
                    &bind.click_claimed,
                    &timestamp(bind.expires_at_millis)?,
                    &bind.opportunity_claimed,
                    &bind.placement_key,
                    &bind.servable,
                    &bind.served_claimed,
                    &bind.token_hash,
                    &bind.viewable_claimed,
                    &at,
                    &at,
                ],
            )
            .await?;
        exactly_one(rows.len() as u64)
    }
}

impl AdServingTaskRuntime for Database {
    type Error = Error;
    type Placement = Self;
    type SiteControl = Self;
    type Campaign = Self;
    type Insert = Self;

    /// Sample the source Date before evaluation and billing.
    fn sample_default_now_millis(&mut self) -> i64 {
        now()
    }

    /// Preserve exact literal false behavior.
    fn measurement_enabled_value(&mut self) -> Option<String> {
        self.enabled.as_deref().map(str::to_owned)
    }

    /// Reuse the owner and public placement authority.
    fn parse_placement_key(&mut self, value: &str) -> Option<ParsedAdPlacementKey> {
        parse_placement_key(value)
    }

    /// Clone only the shared bounded SQL pool.
    fn placement_transport(&mut self) -> Self {
        self.clone()
    }

    /// Clone only the shared bounded SQL pool.
    fn site_control_transport(&mut self) -> Self {
        self.clone()
    }

    /// Clone only the shared bounded SQL pool.
    fn campaign_transport(&mut self) -> Self {
        self.clone()
    }

    /// Use native cryptographic randomness for one opaque token.
    fn random_bytes_32(&mut self) -> Result<[u8; 32], Error> {
        let mut bytes = [0; 32];
        SystemRandom::new().fill(&mut bytes).map_err(|_| Error)?;
        Ok(bytes)
    }

    /// Hash the complete namespaced token rather than storing it.
    fn sha256(&mut self, value: &str) -> Result<[u8; 32], Error> {
        Ok(Sha256::digest(value).into())
    }

    /// Bind business clocks to the reviewed Pacific daylight transition authority.
    fn pacific_bucket(&mut self, at: i64) -> Result<Option<AdExposurePacificBucket>, Error> {
        let offset = ReviewedPublicForecastNamedZones
            .offset_seconds("America/Los_Angeles", at)
            .map_err(|_| Error)?
            .ok_or(Error)?;
        let local = at.checked_add(i64::from(offset) * 1000).ok_or(Error)?;
        Ok(ecmascript_iso(local).and_then(|iso| {
            Some(AdExposurePacificBucket {
                business_date: iso.get(..10)?.to_owned(),
                business_hour: iso.get(11..13)?.parse().ok()?,
            })
        }))
    }

    /// Sample the independently admitted insert clock.
    fn sample_model_timestamp_millis(&mut self) -> i64 {
        now()
    }

    /// Clone the shared bounded SQL pool for the retained insert.
    fn insert_transport(&mut self) -> Self {
        self.clone()
    }

    /// Keep issued tasks alive until settlement, even after the request drops.
    fn spawn(&mut self, task: impl Future<Output = ()> + Send + 'static) {
        let mut tasks = self.tasks.lock().expect("public ad tasks");
        while tasks.try_join_next().is_some() {}
        tasks.spawn(task);
    }
}

impl AdClaimTransport for Database {
    type Error = Error;
    type Transaction = Transaction;

    /// Preserve the independent claim clock boundary.
    fn source_now_millis(&mut self) -> i64 {
        now()
    }

    /// Retain exact literal false behavior for already issued tokens.
    fn measurement_enabled_value(&mut self) -> Option<String> {
        self.enabled.as_deref().map(str::to_owned)
    }

    /// Open one transaction without replaying ambiguous writes.
    async fn begin(&mut self) -> Result<Transaction, Error> {
        self.begin_statement().await
    }
}

impl AdClaimTransaction for Transaction {
    type Error = Error;

    /// Digest only the exact submitted token.
    fn token_hash(&mut self, token: &str) -> Result<String, Error> {
        Ok(lower_hash(&Sha256::digest(token)))
    }

    /// Validate the exact expiry, lock and token hash predicate.
    async fn lock_exposure<'a>(
        &'a mut self,
        sql: &'static str,
        at: i64,
        hash: &'a str,
    ) -> Result<Option<ClaimExposure>, Error> {
        let rows = self.query(sql, &[&timestamp(at)?, &hash]).await?;
        rows.first()
            .map(|row| {
                Ok(ClaimExposure {
                    business_date: get::<PgDate>(row, 0)?.text().map_err(|_| Error)?,
                    business_hour: get(row, 1)?,
                    campaign_id: get::<Option<Uuid>>(row, 2)?.as_ref().map(Uuid::text),
                    click_claimed: get(row, 3)?,
                    opportunity_claimed: get(row, 5)?,
                    placement_key: get(row, 6)?,
                    servable: get(row, 7)?,
                    served_claimed: get(row, 8)?,
                    token_hash: get(row, 9)?,
                    viewable_claimed: get(row, 10)?,
                })
            })
            .transpose()
    }

    /// Atomically update the stored opportunity's required placement totals.
    async fn increment_placement<'a>(
        &'a mut self,
        sql: &'static str,
        business_date: &'a str,
        hour: i16,
        key: &'a str,
    ) -> Result<(), Error> {
        let count = self
            .mutate(sql, &[&date(business_date)?, &hour, &key])
            .await?;
        exactly_one(count)
    }

    /// Increment only the installed campaign counters in the same transaction.
    async fn increment_campaign(
        &mut self,
        sql: &'static str,
        increment: CampaignIncrement,
    ) -> Result<(), Error> {
        let campaign = Uuid::parse(&increment.campaign_id).map_err(|_| Error)?;
        let count = self
            .mutate(
                sql,
                &[
                    &date(&increment.business_date)?,
                    &campaign,
                    &i64::from(increment.opportunity),
                    &i64::from(increment.served),
                    &i64::from(increment.viewable),
                    &i64::from(increment.click),
                ],
            )
            .await?;
        exactly_one(count)
    }

    /// Read the source's actual model timestamp for the dirty update.
    fn model_timestamp_millis(&mut self) -> i64 {
        now()
    }

    /// Apply only the documented preselected update fields under the original lock.
    async fn update_claim(&mut self, update: ClaimUpdate) -> Result<(), Error> {
        let at = timestamp(update.model_time_millis)?;
        let mut binds: Vec<&(dyn ToSql + Sync)> = vec![&true; update.true_values];
        binds.extend([&at as &(dyn ToSql + Sync), &update.token_hash]);
        let count = self.mutate(&update.sql, &binds).await?;
        exactly_one(count)
    }

    /// Commit the sole exposure's complete event transaction.
    async fn commit(&mut self) -> Result<(), Error> {
        self.finish("COMMIT").await
    }

    /// Retire any still-held session after failed commit.
    async fn discard_failed_commit(&mut self) -> Result<(), Error> {
        self.lease.take();
        Ok(())
    }

    /// Roll back a proved callback failure.
    async fn rollback(&mut self) -> Result<(), Error> {
        self.finish("ROLLBACK").await
    }

    /// Retire any still-held session after failed rollback.
    async fn discard_failed_rollback(&mut self) -> Result<(), Error> {
        self.lease.take();
        Ok(())
    }
}

impl AdClickTransport for Database {
    /// Resolve only persistence-owned HTTPS click metadata.
    async fn destination<'a>(
        &'a mut self,
        sql: &'static str,
        campaign: &'a str,
    ) -> Result<Option<String>, Error> {
        let campaign = Uuid::parse(campaign).map_err(|_| Error)?;
        self.read(sql, &[&campaign])
            .await?
            .first()
            .map(|row| get(row, 1))
            .transpose()
    }

    /// Keep transaction failure diagnostic independent of the submitted opaque token.
    fn warn_measurement_failure(&mut self, _: &AdClaimError<Error>) {
        eprintln!("ad click event was not confirmed");
    }
}

/// Return only one definitely affected source row.
fn exactly_one(count: u64) -> Result<(), Error> {
    (count == 1).then_some(()).ok_or(Error)
}

/// Decode one exact driver field without exposing row contents.
fn get<'a, T: FromSql<'a>>(row: &'a Row, index: usize) -> Result<T, Error> {
    row.try_get(index).map_err(|_| Error)
}

/// Convert a reviewed calendar date into the audited wire scalar.
fn date(value: &str) -> Result<PgDate, Error> {
    PgDate::parse(value).map_err(|_| Error)
}

/// Sample the default wall time only at the source boundary.
fn now() -> i64 {
    unix_time_milliseconds().unwrap_or(-1)
}

/// Convert a nonnegative source Date to a timestamp bind.
fn timestamp(at: i64) -> Result<SystemTime, Error> {
    UNIX_EPOCH
        .checked_add(Duration::from_millis(u64::try_from(at).map_err(|_| Error)?))
        .ok_or(Error)
}
