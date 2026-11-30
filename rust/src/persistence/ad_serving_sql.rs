//! Actual placement and site-control find-or-create owners plus the scheduled campaign query.

use super::ad_exposure_issue::{
    AD_EXPOSURE_CAMPAIGN_SELECT_SQL, AD_EXPOSURE_PLACEMENT_SELECT_SQL,
    AD_EXPOSURE_SITE_CONTROL_SELECT_SQL, AD_SITE_CONTROL_KEY, AdExposureCampaign,
    AdExposureCampaignRead, AdExposurePlacement, AdExposurePlacementRead, AdExposureSiteControl,
    AdExposureSiteControlRead,
};
use super::keyed_find_or_create::{
    KeyedFindOrCreateError, KeyedFindOrCreatePort, KeyedReadScope, keyed_find_or_create,
};
use std::future::Future;

/// Exact model insert with the primary-key conflict branch and full returned row.
pub const CREATE_PLACEMENT_SQL: &str = r#"INSERT INTO "AdPlacements" ("advertiserName","arrivalTerminalId","body","ctaLabel","departureTerminalId","enabled","headline","key","slot","targetUrl","createdAt","updatedAt") VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12) ON CONFLICT ("key") DO NOTHING RETURNING "advertiserName","arrivalTerminalId","body","ctaLabel","departureTerminalId","enabled","headline","key","slot","targetUrl","createdAt","updatedAt";"#;
/// Ad source creates empty crawler JSON, unlike the independent normalized public singleton source.
pub const CREATE_AD_SITE_CONTROL_SQL: &str = r#"INSERT INTO "SiteControls" ("adsEnabled","crawlerPolicy","key","leaderboardIndexingEnabled","leaderboardSharingEnabled","maintenanceEnabled","maintenanceMessage","createdAt","updatedAt") VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9) ON CONFLICT ("key") DO NOTHING RETURNING "adsEnabled","crawlerPolicy","key","leaderboardIndexingEnabled","leaderboardSharingEnabled","maintenanceEnabled","maintenanceMessage","createdAt","updatedAt";"#;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdServingFindKind {
    Placement,
    SiteControl,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdPlacementCreateBind<'a> {
    pub request: &'a AdExposurePlacementRead,
    pub cta_label: &'static str,
    pub created_updated_at_ms: i64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdSiteControlCreateBind {
    pub request: AdExposureSiteControlRead,
    pub crawler_policy_json: &'static str,
    pub created_updated_at_ms: i64,
}

#[derive(Debug, Eq, PartialEq)]
pub enum AdServingSqlError<E> {
    NoncanonicalRequest,
    FindOrCreate(KeyedFindOrCreateError<E>),
    Campaign(E),
}

/// One independently retained serving branch owns its own physical driver.
pub trait AdServingSqlTransport: Send {
    type Error: Send;
    type Transaction: Send;

    /// Start the installed internal transaction, retiring failed begin state.
    fn begin(
        &mut self,
        kind: AdServingFindKind,
    ) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send;
    /// Read the exact placement inside the transaction or outside after a unique race.
    fn select_placement<'a>(
        &'a mut self,
        scope: KeyedReadScope<'a, Self::Transaction>,
        sql: &'static str,
        key: &'a str,
    ) -> impl Future<Output = Result<Option<AdExposurePlacement>, Self::Error>> + Send + 'a;
    /// Select the exact site singleton throughout the installed find-or-create sequence.
    fn select_site_control<'a>(
        &'a mut self,
        scope: KeyedReadScope<'a, Self::Transaction>,
        sql: &'static str,
        key: &'static str,
    ) -> impl Future<Output = Result<Option<AdExposureSiteControl>, Self::Error>> + Send + 'a;
    /// Sample the installed model timestamp only on the absent-row create branch.
    fn sample_model_timestamp(&mut self) -> i64;
    /// Return None only for the precise target-key conflict, not general failures.
    fn create_placement<'a>(
        &'a mut self,
        tx: &'a mut Self::Transaction,
        sql: &'static str,
        bind: AdPlacementCreateBind<'a>,
    ) -> impl Future<Output = Result<Option<AdExposurePlacement>, Self::Error>> + Send + 'a;
    /// Return the actual inserted singleton or the exact same-key conflict.
    fn create_site_control<'a>(
        &'a mut self,
        tx: &'a mut Self::Transaction,
        sql: &'static str,
        bind: AdSiteControlCreateBind,
    ) -> impl Future<Output = Result<Option<AdExposureSiteControl>, Self::Error>> + Send + 'a;
    /// Commit the internal transaction even when the body rejects; retire unproven state.
    fn commit(
        &mut self,
        tx: Self::Transaction,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;
    /// Read one source campaign at its exact sampled instant without an added tiebreaker.
    fn select_campaign(
        &mut self,
        request: AdExposureCampaignRead,
    ) -> impl Future<Output = Result<Option<AdExposureCampaign>, Self::Error>> + Send;
}

struct PlacementPort<'a, T>(&'a mut T);
impl<'r, T: AdServingSqlTransport> KeyedFindOrCreatePort for PlacementPort<'r, T> {
    type Request = &'r AdExposurePlacementRead;
    type Row = AdExposurePlacement;
    type Transaction = T::Transaction;
    type Error = T::Error;
    /// Open the distinct placement transaction.
    fn begin(&mut self) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send {
        self.0.begin(AdServingFindKind::Placement)
    }
    /// Preserve the shared primary-key conflict reread scope.
    fn select<'a>(
        &'a mut self,
        scope: KeyedReadScope<'a, Self::Transaction>,
        request: Self::Request,
    ) -> impl Future<Output = Result<Option<Self::Row>, Self::Error>> + Send + 'a {
        self.0.select_placement(
            scope,
            AD_EXPOSURE_PLACEMENT_SELECT_SQL,
            &request.defaults.key,
        )
    }
    /// Bind the actual default ctaLabel and one model timestamp.
    fn create<'a>(
        &'a mut self,
        tx: &'a mut Self::Transaction,
        request: Self::Request,
    ) -> impl Future<Output = Result<Option<Self::Row>, Self::Error>> + Send + 'a {
        let bind = AdPlacementCreateBind {
            request,
            cta_label: "",
            created_updated_at_ms: self.0.sample_model_timestamp(),
        };
        self.0.create_placement(tx, CREATE_PLACEMENT_SQL, bind)
    }
    /// Use the shared installed finally precedence.
    fn commit(
        &mut self,
        tx: Self::Transaction,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.0.commit(tx)
    }
}

struct SiteControlPort<'a, T>(&'a mut T);
impl<T: AdServingSqlTransport> KeyedFindOrCreatePort for SiteControlPort<'_, T> {
    type Request = AdExposureSiteControlRead;
    type Row = AdExposureSiteControl;
    type Transaction = T::Transaction;
    type Error = T::Error;
    /// Open the independently owned singleton transaction.
    fn begin(&mut self) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send {
        self.0.begin(AdServingFindKind::SiteControl)
    }
    /// Preserve the exact singleton key and transaction scope.
    fn select<'a>(
        &'a mut self,
        scope: KeyedReadScope<'a, Self::Transaction>,
        request: Self::Request,
    ) -> impl Future<Output = Result<Option<Self::Row>, Self::Error>> + Send + 'a {
        self.0
            .select_site_control(scope, AD_EXPOSURE_SITE_CONTROL_SELECT_SQL, request.key)
    }
    /// Bind the ad source's empty JSON and independently managed time.
    fn create<'a>(
        &'a mut self,
        tx: &'a mut Self::Transaction,
        request: Self::Request,
    ) -> impl Future<Output = Result<Option<Self::Row>, Self::Error>> + Send + 'a {
        let bind = AdSiteControlCreateBind {
            request,
            crawler_policy_json: "{}",
            created_updated_at_ms: self.0.sample_model_timestamp(),
        };
        self.0
            .create_site_control(tx, CREATE_AD_SITE_CONTROL_SQL, bind)
    }
    /// Observe the same internal transaction even on rejection.
    fn commit(
        &mut self,
        tx: Self::Transaction,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        self.0.commit(tx)
    }
}

/// Resolve one already canonical parsed placement through the exact nested source transaction.
pub async fn load_ad_placement<T: AdServingSqlTransport>(
    driver: &mut T,
    request: &AdExposurePlacementRead,
) -> Result<AdExposurePlacement, AdServingSqlError<T::Error>> {
    let defaults = &request.defaults;
    // reject a fabricated serving default or SQL address before touching the database
    if request.select_sql != AD_EXPOSURE_PLACEMENT_SELECT_SQL
        || !defaults.advertiser_name.is_empty()
        || !defaults.body.is_empty()
        || defaults.enabled
        || !defaults.headline.is_empty()
        || !defaults.target_url.is_empty()
    {
        return Err(AdServingSqlError::NoncanonicalRequest);
    }
    keyed_find_or_create(&mut PlacementPort(driver), request)
        .await
        .map_err(AdServingSqlError::FindOrCreate)
}

/// Resolve the singleton with the original ad-serving defaults.
pub async fn load_ad_site_control<T: AdServingSqlTransport>(
    driver: &mut T,
    request: AdExposureSiteControlRead,
) -> Result<AdExposureSiteControl, AdServingSqlError<T::Error>> {
    // the source key and complete defaults must remain fixed
    if request.select_sql != AD_EXPOSURE_SITE_CONTROL_SELECT_SQL
        || request.key != AD_SITE_CONTROL_KEY
        || request.ads_enabled
        || !request.crawler_policy_empty
        || !request.leaderboard_indexing_enabled
        || !request.leaderboard_sharing_enabled
        || request.maintenance_enabled
        || !request.maintenance_message.is_empty()
    {
        return Err(AdServingSqlError::NoncanonicalRequest);
    }
    keyed_find_or_create(&mut SiteControlPort(driver), request)
        .await
        .map_err(AdServingSqlError::FindOrCreate)
}

/// Read the currently scheduled campaign using only its source predicates.
pub async fn load_ad_campaign<T: AdServingSqlTransport>(
    driver: &mut T,
    request: AdExposureCampaignRead,
) -> Result<Option<AdExposureCampaign>, AdServingSqlError<T::Error>> {
    // source uses the same already sampled Date in all three predicates
    if request.sql != AD_EXPOSURE_CAMPAIGN_SELECT_SQL
        || request.ended_early_after_millis != request.ends_after_millis
        || request.ended_early_after_millis != request.starts_at_or_before_millis
    {
        return Err(AdServingSqlError::NoncanonicalRequest);
    }
    driver
        .select_campaign(request)
        .await
        .map_err(AdServingSqlError::Campaign)
}

#[cfg(test)]
#[path = "ad_serving_sql_tests.rs"]
mod tests;
