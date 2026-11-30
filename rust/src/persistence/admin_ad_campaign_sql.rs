//! prepared PostgreSQL ownership for owner ad-campaign scheduling and ending.

use std::future::Future;

use crate::api::{
    admin_ad_campaign_schedule::{
        AdminAdCampaignScheduleEffects, AdminAdCampaignScheduleTransaction,
        NewStoredAdminAdCampaign, NormalizedAdminAdCampaignInstant, StoredAdminAdCampaignPlacement,
    },
    admin_ad_campaign_service::{
        AdminAdCampaignEndTransaction, AdminAdCampaignServiceEffects, StoredAdminAdCampaign,
    },
};
/// select the installed placement field mask and serialize scheduling through its primary key.
pub const ADMIN_AD_CAMPAIGN_PLACEMENT_FOR_UPDATE_SQL: &str = r#"SELECT "advertiserName", "arrivalTerminalId", "body", "ctaLabel", "departureTerminalId", "enabled", "headline", "key", "slot", "targetUrl", "createdAt", "updatedAt" FROM "AdPlacements" AS "AdPlacement" WHERE "AdPlacement"."key" = $1 FOR UPDATE;"#;

/// apply the source's strict half-open overlap predicate after locking the placement.
pub const ADMIN_AD_CAMPAIGN_OVERLAP_SQL: &str = r#"SELECT "id" FROM "AdCampaigns"
WHERE "placementKey" = $1
  AND "startsAt" < $2
  AND LEAST("endsAt", COALESCE("endedEarlyAt", "endsAt")) > $3
LIMIT 1"#;

/// insert one immutable placement snapshot with Sequelize-managed creation timestamps.
pub const ADMIN_AD_CAMPAIGN_INSERT_SQL: &str = r#"INSERT INTO "AdCampaigns" ("advertiserName","arrivalTerminalId","body","ctaLabel","departureTerminalId","endsAt","headline","id","placementKey","reportName","slot","startsAt","targetUrl","createdAt","updatedAt") VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$14) RETURNING "advertiserName","arrivalTerminalId","body","ctaLabel","departureTerminalId","endedEarlyAt","endsAt","headline","id","placementKey","reportName","slot","startsAt","targetUrl","createdAt","updatedAt";"#;

/// read the complete installed campaign model projection before taking either update lock.
pub const ADMIN_AD_CAMPAIGN_SELECT_BY_ID_SQL: &str = r#"SELECT "advertiserName", "arrivalTerminalId", "body", "ctaLabel", "departureTerminalId", "endedEarlyAt", "endsAt", "headline", "id", "placementKey", "reportName", "slot", "startsAt", "targetUrl", "createdAt", "updatedAt" FROM "AdCampaigns" AS "AdCampaign" WHERE "AdCampaign"."id" = $1;"#;

/// reload the complete campaign projection only after the placement row is locked.
pub const ADMIN_AD_CAMPAIGN_RELOAD_FOR_UPDATE_SQL: &str = r#"SELECT "advertiserName", "arrivalTerminalId", "body", "ctaLabel", "departureTerminalId", "endedEarlyAt", "endsAt", "headline", "id", "placementKey", "reportName", "slot", "startsAt", "targetUrl", "createdAt", "updatedAt" FROM "AdCampaigns" AS "AdCampaign" WHERE "AdCampaign"."id" = $1 FOR UPDATE;"#;

/// sample PostgreSQL's transaction clock only for a campaign that has not ended early.
pub const ADMIN_AD_CAMPAIGN_DATABASE_NOW_SQL: &str = r#"SELECT NOW() AS "now""#;

/// persist the one mutable campaign field plus Sequelize's managed update timestamp.
pub const ADMIN_AD_CAMPAIGN_END_UPDATE_SQL: &str =
    r#"UPDATE "AdCampaigns" SET "endedEarlyAt"=$1,"updatedAt"=$2 WHERE "id" = $3"#;

/// bind the source overlap replacements in their reviewed positional order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminAdCampaignOverlapBind {
    pub placement_key: String,
    pub ends_at_epoch_millis: i64,
    pub starts_at_epoch_millis: i64,
}

/// bind one immutable snapshot and the single clock shared by both managed timestamps.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminAdCampaignInsertBind {
    pub campaign: NewStoredAdminAdCampaign,
    pub created_updated_at_epoch_millis: i64,
}

/// bind the bounded early-end timestamp and the separately sampled model update clock.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdminAdCampaignEndUpdateBind {
    pub campaign_id: String,
    pub ended_early_at_epoch_millis: i64,
    pub updated_at_epoch_millis: i64,
}

/// identify the exact persistence phase without exposing driver diagnostics to route policy.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminAdCampaignSqlPhase {
    Begin,
    PlacementRead,
    OverlapRead,
    CampaignInsert,
    CampaignRead,
    PlacementLock,
    CampaignReload,
    DatabaseNow,
    CampaignUpdate,
    Commit,
}

/// preserve the failed phase while retaining the driver's opaque error value.
#[derive(Debug, PartialEq)]
pub struct AdminAdCampaignSqlError<E> {
    pub phase: AdminAdCampaignSqlPhase,
    pub source: E,
}

impl<E> AdminAdCampaignSqlError<E> {
    /// attach one closed persistence phase to an opaque driver failure.
    const fn at(phase: AdminAdCampaignSqlPhase, source: E) -> Self {
        Self { phase, source }
    }
}

/// execute the exact source-ordered prepared statements inside one rollback-on-drop transaction.
pub trait AdminAdCampaignSqlTransaction: Send {
    type Error: Send;

    /// read and lock one placement while decoding only fields admitted by campaign policy.
    fn select_placement_for_update<'a>(
        &'a mut self,
        sql: &'static str,
        placement_key: &'a str,
    ) -> impl Future<Output = Result<Option<StoredAdminAdCampaignPlacement>, Self::Error>> + Send + 'a;

    /// return whether the exact strict interval predicate finds one row.
    fn select_schedule_overlap<'a>(
        &'a mut self,
        sql: &'static str,
        bind: AdminAdCampaignOverlapBind,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'a;

    /// sample the model-managed clock immediately before one insert or update statement.
    fn sample_model_timestamp_epoch_millis(&mut self) -> i64;

    /// insert one immutable campaign snapshot and discard only its source RETURNING projection.
    fn insert_campaign<'a>(
        &'a mut self,
        sql: &'static str,
        bind: AdminAdCampaignInsertBind,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'a;

    /// read one complete campaign projection without an update lock.
    fn select_campaign<'a>(
        &'a mut self,
        sql: &'static str,
        campaign_id: &'a str,
    ) -> impl Future<Output = Result<Option<StoredAdminAdCampaign>, Self::Error>> + Send + 'a;

    /// reload one complete campaign projection under its update lock.
    fn select_campaign_for_update<'a>(
        &'a mut self,
        sql: &'static str,
        campaign_id: &'a str,
    ) -> impl Future<Output = Result<StoredAdminAdCampaign, Self::Error>> + Send + 'a;

    /// decode the optional database clock row as Unix milliseconds.
    fn select_database_now_epoch_millis(
        &mut self,
        sql: &'static str,
    ) -> impl Future<Output = Result<Option<i64>, Self::Error>> + Send;

    /// execute the early-end update and return its canonical JavaScript-compatible ISO value.
    fn update_campaign_end<'a>(
        &'a mut self,
        sql: &'static str,
        bind: AdminAdCampaignEndUpdateBind,
    ) -> impl Future<Output = Result<String, Self::Error>> + Send + 'a;
}

/// own transaction lifecycle, JavaScript-compatible date parsing, and UUID generation.
pub trait AdminAdCampaignSqlOwner: Send {
    type Error: Send;
    type Transaction: AdminAdCampaignSqlTransaction<Error = Self::Error> + Send;

    /// preserve the current JavaScript Date parsing boundary outside SQL policy.
    fn normalize_schedule_instant(&self, value: &str) -> Option<NormalizedAdminAdCampaignInstant>;

    /// generate the same opaque UUID identity class as the TypeScript source.
    fn new_campaign_id(&mut self) -> String;

    /// begin one transaction whose uncommitted drop path must roll back.
    fn begin_transaction(
        &mut self,
    ) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send;

    /// commit the exact transaction after all source-ordered statements succeed.
    fn commit_transaction(
        &mut self,
        transaction: Self::Transaction,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;
}

/// retain one concrete owner across both typed campaign mutation services.
pub struct AdminAdCampaignSqlEffects<O> {
    owner: O,
}

impl<O> AdminAdCampaignSqlEffects<O> {
    /// construct a prepared SQL adapter around its transaction owner.
    pub const fn new(owner: O) -> Self {
        Self { owner }
    }

    /// return the owner after a bounded adapter lifetime.
    pub fn into_owner(self) -> O {
        self.owner
    }
}

/// map a driver-owned transaction into the two existing campaign service ports.
pub struct AdminAdCampaignSqlTransactionHandle<T> {
    transaction: T,
}

impl<T> AdminAdCampaignSqlTransactionHandle<T> {
    /// wrap one begun rollback-on-drop transaction without changing its lifetime.
    const fn new(transaction: T) -> Self {
        Self { transaction }
    }
}

impl<T: AdminAdCampaignSqlTransaction> AdminAdCampaignScheduleTransaction
    for AdminAdCampaignSqlTransactionHandle<T>
{
    type Error = AdminAdCampaignSqlError<T::Error>;

    /// lock and decode the exact configured-placement source row.
    async fn find_placement_for_update<'effect>(
        &'effect mut self,
        placement_key: &'effect str,
    ) -> Result<Option<StoredAdminAdCampaignPlacement>, Self::Error> {
        self.transaction
            .select_placement_for_update(ADMIN_AD_CAMPAIGN_PLACEMENT_FOR_UPDATE_SQL, placement_key)
            .await
            .map_err(|source| {
                AdminAdCampaignSqlError::at(AdminAdCampaignSqlPhase::PlacementRead, source)
            })
    }

    /// bind the strict overlap predicate without interpolating campaign data.
    async fn has_schedule_overlap<'effect>(
        &'effect mut self,
        placement_key: &'effect str,
        starts_at_epoch_millis: i64,
        ends_at_epoch_millis: i64,
    ) -> Result<bool, Self::Error> {
        self.transaction
            .select_schedule_overlap(
                ADMIN_AD_CAMPAIGN_OVERLAP_SQL,
                AdminAdCampaignOverlapBind {
                    placement_key: placement_key.to_owned(),
                    ends_at_epoch_millis,
                    starts_at_epoch_millis,
                },
            )
            .await
            .map_err(|source| {
                AdminAdCampaignSqlError::at(AdminAdCampaignSqlPhase::OverlapRead, source)
            })
    }

    /// sample one managed clock and insert the immutable snapshot.
    async fn insert_campaign(
        &mut self,
        campaign: NewStoredAdminAdCampaign,
    ) -> Result<(), Self::Error> {
        let created_updated_at_epoch_millis =
            self.transaction.sample_model_timestamp_epoch_millis();
        self.transaction
            .insert_campaign(
                ADMIN_AD_CAMPAIGN_INSERT_SQL,
                AdminAdCampaignInsertBind {
                    campaign,
                    created_updated_at_epoch_millis,
                },
            )
            .await
            .map_err(|source| {
                AdminAdCampaignSqlError::at(AdminAdCampaignSqlPhase::CampaignInsert, source)
            })
    }
}

impl<T: AdminAdCampaignSqlTransaction> AdminAdCampaignEndTransaction
    for AdminAdCampaignSqlTransactionHandle<T>
{
    type Error = AdminAdCampaignSqlError<T::Error>;

    /// preserve the source's unlocked initial campaign lookup.
    async fn find_campaign<'effect>(
        &'effect mut self,
        campaign_id: &'effect str,
    ) -> Result<Option<StoredAdminAdCampaign>, Self::Error> {
        self.transaction
            .select_campaign(ADMIN_AD_CAMPAIGN_SELECT_BY_ID_SQL, campaign_id)
            .await
            .map_err(|source| {
                AdminAdCampaignSqlError::at(AdminAdCampaignSqlPhase::CampaignRead, source)
            })
    }

    /// lock the placement after the initial campaign lookup and ignore its optional row.
    async fn lock_placement_for_update<'effect>(
        &'effect mut self,
        placement_key: &'effect str,
    ) -> Result<(), Self::Error> {
        self.transaction
            .select_placement_for_update(ADMIN_AD_CAMPAIGN_PLACEMENT_FOR_UPDATE_SQL, placement_key)
            .await
            .map(|_| ())
            .map_err(|source| {
                AdminAdCampaignSqlError::at(AdminAdCampaignSqlPhase::PlacementLock, source)
            })
    }

    /// reload the campaign only after its placement has serialized scheduling.
    async fn reload_campaign_for_update<'effect>(
        &'effect mut self,
        campaign_id: &'effect str,
    ) -> Result<StoredAdminAdCampaign, Self::Error> {
        self.transaction
            .select_campaign_for_update(ADMIN_AD_CAMPAIGN_RELOAD_FOR_UPDATE_SQL, campaign_id)
            .await
            .map_err(|source| {
                AdminAdCampaignSqlError::at(AdminAdCampaignSqlPhase::CampaignReload, source)
            })
    }

    /// sample the database clock only when the typed service requests it.
    async fn database_now_epoch_millis(&mut self) -> Result<Option<i64>, Self::Error> {
        self.transaction
            .select_database_now_epoch_millis(ADMIN_AD_CAMPAIGN_DATABASE_NOW_SQL)
            .await
            .map_err(|source| {
                AdminAdCampaignSqlError::at(AdminAdCampaignSqlPhase::DatabaseNow, source)
            })
    }

    /// persist the bounded end timestamp with one independently sampled update clock.
    async fn update_ended_early_at<'effect>(
        &'effect mut self,
        campaign_id: &'effect str,
        ended_early_at_epoch_millis: i64,
    ) -> Result<String, Self::Error> {
        let updated_at_epoch_millis = self.transaction.sample_model_timestamp_epoch_millis();
        self.transaction
            .update_campaign_end(
                ADMIN_AD_CAMPAIGN_END_UPDATE_SQL,
                AdminAdCampaignEndUpdateBind {
                    campaign_id: campaign_id.to_owned(),
                    ended_early_at_epoch_millis,
                    updated_at_epoch_millis,
                },
            )
            .await
            .map_err(|source| {
                AdminAdCampaignSqlError::at(AdminAdCampaignSqlPhase::CampaignUpdate, source)
            })
    }
}

impl<O: AdminAdCampaignSqlOwner> AdminAdCampaignScheduleEffects for AdminAdCampaignSqlEffects<O> {
    type Error = AdminAdCampaignSqlError<O::Error>;
    type Transaction = AdminAdCampaignSqlTransactionHandle<O::Transaction>;

    /// delegate JavaScript-compatible parsing to the runtime boundary.
    fn normalize_schedule_instant(&self, value: &str) -> Option<NormalizedAdminAdCampaignInstant> {
        self.owner.normalize_schedule_instant(value)
    }

    /// begin the rollback-on-drop transaction before the placement lookup.
    async fn begin_transaction(&mut self) -> Result<Self::Transaction, Self::Error> {
        self.owner
            .begin_transaction()
            .await
            .map(AdminAdCampaignSqlTransactionHandle::new)
            .map_err(|source| AdminAdCampaignSqlError::at(AdminAdCampaignSqlPhase::Begin, source))
    }

    /// generate the UUID only after the overlap query admits creation.
    fn new_campaign_id(&mut self) -> String {
        self.owner.new_campaign_id()
    }

    /// commit the same transaction only after its insert succeeds.
    async fn commit_transaction(
        &mut self,
        transaction: Self::Transaction,
    ) -> Result<(), Self::Error> {
        self.owner
            .commit_transaction(transaction.transaction)
            .await
            .map_err(|source| AdminAdCampaignSqlError::at(AdminAdCampaignSqlPhase::Commit, source))
    }
}

impl<O: AdminAdCampaignSqlOwner> AdminAdCampaignServiceEffects for AdminAdCampaignSqlEffects<O> {
    type Error = AdminAdCampaignSqlError<O::Error>;
    type Transaction = AdminAdCampaignSqlTransactionHandle<O::Transaction>;

    /// begin the rollback-on-drop transaction before the initial campaign lookup.
    async fn begin_transaction(&mut self) -> Result<Self::Transaction, Self::Error> {
        self.owner
            .begin_transaction()
            .await
            .map(AdminAdCampaignSqlTransactionHandle::new)
            .map_err(|source| AdminAdCampaignSqlError::at(AdminAdCampaignSqlPhase::Begin, source))
    }

    /// commit the same transaction only after all source end steps succeed.
    async fn commit_transaction(
        &mut self,
        transaction: Self::Transaction,
    ) -> Result<(), Self::Error> {
        self.owner
            .commit_transaction(transaction.transaction)
            .await
            .map_err(|source| AdminAdCampaignSqlError::at(AdminAdCampaignSqlPhase::Commit, source))
    }
}

#[cfg(test)]
#[path = "admin_ad_campaign_sql_tests.rs"]
mod tests;
