//! Bind owner-admin advertising routes to bounded physical PostgreSQL effects.

use super::postgres::{Pool, ReadinessDatabase};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use ferry_application::{
    api::{
        ad_report_service::{
            AdReportServiceEffects, AdReportTokenHash, StoredAdCampaign, StoredAdDailyMetrics,
            campaign_report_csv, get_ad_campaign_report,
        },
        admin_ad_campaign_routes::{
            AdminAdCampaignMutationFailure, AdminAdCampaignObject, AdminAdCampaignRoutesEffects,
        },
        admin_ad_configuration_routes::{
            AdminAdConfigurationEffects, AdminAdConfigurationMutationFailure,
            AdminAdConfigurationObject,
        },
        admin_ad_inventory_route::{
            AdminAdInventoryEffectFailure, AdminAdInventoryQueryValue, AdminAdInventoryRequest,
        },
    },
    contract::generated_ads::{
        AdCampaign, AdCampaignReport, AdConfiguration, AdInventoryDailyMetrics,
        AdInventoryHourMetrics, AdInventoryPlacementBreakdown, AdInventoryPlacementSummary,
        AdInventoryReport, AdInventoryWeekdayMetrics, AdPlacement, AdReportShareCreated,
        AdReportShareSummary, AdSlotId, ParsedAdPlacementKey,
    },
    http::admin_typed_confirmation::AdminConfirmationJsonValue,
};
use hyper::Uri;
use ring::rand::{SecureRandom, SystemRandom};
use sha2::{Digest, Sha256};
use std::{str::FromStr, time::Duration};
use tokio::time::Instant;
use tokio_postgres::Row;

const OPERATION_LIMIT: Duration = Duration::from_millis(2_500);
const SITE_CONTROL_INSERT: &str = r#"INSERT INTO "SiteControls" ("key","maintenanceEnabled","maintenanceMessage","leaderboardIndexingEnabled","leaderboardSharingEnabled","crawlerPolicy","adsEnabled","createdAt","updatedAt") VALUES ('public',FALSE,'',TRUE,TRUE,'{}'::jsonb,FALSE,NOW(),NOW()) ON CONFLICT ("key") DO NOTHING"#;
const CAMPAIGN_COLUMNS: &str = r#""advertiserName","arrivalTerminalId","body","departureTerminalId",to_char("endedEarlyAt" AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'),to_char("endsAt" AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'),"headline",id::text,"placementKey","reportName","slot",to_char("startsAt" AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'),"targetUrl""#;

/// one closed persistence failure with no driver diagnostics
#[derive(Clone, Copy, Debug)]
pub(super) struct DatabaseError;

/// retained owner advertising pool
pub(super) struct AdminAdsDatabase {
    pool: Pool,
}

impl AdminAdsDatabase {
    /// construct bounded advertising capacity from the vetted database
    pub(super) fn new(database: &ReadinessDatabase) -> Self {
        Self {
            pool: database.pool(4),
        }
    }

    /// close all retained advertising sessions
    pub(super) async fn close(&self) {
        self.pool.close().await;
    }

    /// read the complete owner configuration in stable key order
    pub(super) async fn configuration(&self) -> Result<AdConfiguration, DatabaseError> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.pool.checkout().await.ok_or(DatabaseError)?;
        ensure_site_control(&lease, deadline).await?;
        let control = lease
            .bounded(
                deadline,
                lease.client().query_one(
                    r#"SELECT "adsEnabled" FROM "SiteControls" WHERE "key"='public'"#,
                    &[],
                ),
            )
            .await
            .map_err(|_| DatabaseError)?;
        let rows = lease
            .bounded(
                deadline,
                lease.client().query(
                    r#"SELECT "advertiserName","arrivalTerminalId","body","departureTerminalId","enabled","headline","key","slot","targetUrl" FROM "AdPlacements" ORDER BY "key" ASC"#,
                    &[],
                ),
            )
            .await
            .map_err(|_| DatabaseError)?;
        self.pool.release(lease);
        let placements = rows
            .into_iter()
            .map(project_placement)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(AdConfiguration {
            ads_enabled: control.get(0),
            placements,
        })
    }

    /// replace the global advertising switch after typed confirmation
    pub(super) async fn save_global(
        &self,
        body: AdminAdConfigurationObject,
    ) -> Result<AdConfiguration, AdminAdConfigurationMutationFailure> {
        let Some(enabled) = unique_bool(&body, "adsEnabled") else {
            return Err(configuration_message("Invalid ad settings"));
        };
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self
            .pool
            .checkout()
            .await
            .ok_or(AdminAdConfigurationMutationFailure::NonError)?;
        ensure_site_control(&lease, deadline)
            .await
            .map_err(|_| AdminAdConfigurationMutationFailure::NonError)?;
        lease
            .bounded(
                deadline,
                lease.client().execute(
                    r#"UPDATE "SiteControls" SET "adsEnabled"=$1,"updatedAt"=NOW() WHERE "key"='public'"#,
                    &[&enabled],
                ),
            )
            .await
            .map_err(|_| AdminAdConfigurationMutationFailure::NonError)?;
        self.pool.release(lease);
        self.configuration()
            .await
            .map_err(|_| AdminAdConfigurationMutationFailure::NonError)
    }

    /// replace one canonical placement after validating every stored field
    pub(super) async fn save_placement(
        &self,
        route_key: &str,
        body: AdminAdConfigurationObject,
    ) -> Result<AdConfiguration, AdminAdConfigurationMutationFailure> {
        let Some(parsed_key) = parse_placement_key(route_key) else {
            return Err(configuration_message("Invalid ad placement"));
        };
        let Some(slot_text) = unique_string(&body, "slot") else {
            return Err(configuration_message("Invalid ad placement"));
        };
        let Some(slot) = AdSlotId::parse(slot_text) else {
            return Err(configuration_message("Invalid ad placement"));
        };
        let Some(departure) = unique_nullable_string(&body, "departureTerminalId") else {
            return Err(configuration_message("Invalid ad placement"));
        };
        let Some(arrival) = unique_nullable_string(&body, "arrivalTerminalId") else {
            return Err(configuration_message("Invalid ad placement"));
        };
        let Some(enabled) = unique_bool(&body, "enabled") else {
            return Err(configuration_message("Invalid ad placement"));
        };
        let Some(advertiser_name) = unique_string(&body, "advertiserName")
            .and_then(|value| normalized_required(value, 120))
        else {
            return Err(configuration_message("Invalid ad placement"));
        };
        let Some(headline) =
            unique_string(&body, "headline").and_then(|value| normalized_required(value, 180))
        else {
            return Err(configuration_message("Invalid ad placement"));
        };
        let Some(body_text) = optional_body(&body) else {
            return Err(configuration_message("Invalid ad placement"));
        };
        let Some(target_url) = unique_string(&body, "targetUrl").and_then(normalized_https_url)
        else {
            return Err(configuration_message("Invalid ad placement"));
        };
        // bind route identity to the submitted direction instead of trusting either alone
        if slot != parsed_key.slot
            || departure.as_deref() != parsed_key.departure_terminal_id.as_deref()
            || arrival.as_deref() != parsed_key.arrival_terminal_id.as_deref()
            || !optional_matching_key(&body, route_key)
        {
            return Err(configuration_message("Invalid ad placement"));
        }
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self
            .pool
            .checkout()
            .await
            .ok_or(AdminAdConfigurationMutationFailure::NonError)?;
        lease
            .bounded(
                deadline,
                lease.client().execute(
                    r#"INSERT INTO "AdPlacements" ("key","slot","departureTerminalId","arrivalTerminalId","enabled","advertiserName","headline","body","targetUrl","createdAt","updatedAt") VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,NOW(),NOW()) ON CONFLICT ("key") DO UPDATE SET "slot"=EXCLUDED."slot","departureTerminalId"=EXCLUDED."departureTerminalId","arrivalTerminalId"=EXCLUDED."arrivalTerminalId","enabled"=EXCLUDED."enabled","advertiserName"=EXCLUDED."advertiserName","headline"=EXCLUDED."headline","body"=EXCLUDED."body","targetUrl"=EXCLUDED."targetUrl","updatedAt"=NOW()"#,
                    &[&route_key, &slot.as_str(), &departure, &arrival, &enabled, &advertiser_name, &headline, &body_text, &target_url],
                ),
            )
            .await
            .map_err(|_| AdminAdConfigurationMutationFailure::NonError)?;
        self.pool.release(lease);
        self.configuration()
            .await
            .map_err(|_| AdminAdConfigurationMutationFailure::NonError)
    }

    /// list campaign snapshots with the source's optional exact placement filter
    pub(super) async fn campaigns(
        &self,
        placement_key: Option<&str>,
    ) -> Result<Vec<AdCampaign>, DatabaseError> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.pool.checkout().await.ok_or(DatabaseError)?;
        let placement_key = placement_key.filter(|key| !key.is_empty());
        let sql = format!(
            "SELECT {CAMPAIGN_COLUMNS} FROM \"AdCampaigns\"{} ORDER BY \"startsAt\" DESC",
            if placement_key.is_some() {
                " WHERE \"placementKey\"=$1"
            } else {
                ""
            }
        );
        let rows = match placement_key {
            Some(key) => {
                lease
                    .bounded(deadline, lease.client().query(&sql, &[&key]))
                    .await
            }
            None => {
                lease
                    .bounded(deadline, lease.client().query(&sql, &[]))
                    .await
            }
        }
        .map_err(|_| DatabaseError)?;
        self.pool.release(lease);
        rows.into_iter().map(project_campaign).collect()
    }

    /// validate, serialize, and snapshot one configured placement
    pub(super) async fn schedule_campaign(
        &self,
        body: AdminAdCampaignObject,
    ) -> Result<AdCampaign, AdminAdCampaignMutationFailure> {
        let Some(placement_key) = unique_string(&body, "placementKey") else {
            return Err(campaign_message("Invalid ad campaign"));
        };
        let Some(report_name) =
            unique_string(&body, "reportName").and_then(|value| normalized_required(value, 160))
        else {
            return Err(campaign_message("Invalid ad campaign"));
        };
        let (Some(starts_text), Some(ends_text)) = (
            unique_string(&body, "startsAt"),
            unique_string(&body, "endsAt"),
        ) else {
            return Err(campaign_message("Invalid ad campaign"));
        };
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self
            .pool
            .checkout()
            .await
            .ok_or(AdminAdCampaignMutationFailure::NonError)?;
        let normalized = lease
            .bounded(
                deadline,
                lease.client().query_one(
                    r#"SELECT $1::text::timestamptz,$2::text::timestamptz,to_char($1::text::timestamptz AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'),to_char($2::text::timestamptz AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.MS"Z"')"#,
                    &[&starts_text, &ends_text],
                ),
            )
            .await
            .map_err(|_| campaign_message("Invalid ad campaign"))?;
        let starts_at: std::time::SystemTime = normalized
            .try_get(0)
            .map_err(|_| campaign_message("Invalid ad campaign"))?;
        let ends_at: std::time::SystemTime = normalized
            .try_get(1)
            .map_err(|_| campaign_message("Invalid ad campaign"))?;
        // require a strict positive interval before acquiring any update lock
        if starts_at >= ends_at {
            self.pool.release(lease);
            return Err(campaign_message("Invalid ad campaign"));
        }
        let starts_iso: String = normalized.get(2);
        let ends_iso: String = normalized.get(3);
        lease
            .bounded(deadline, lease.client().batch_execute("BEGIN"))
            .await
            .map_err(|_| AdminAdCampaignMutationFailure::NonError)?;
        let placement = lease
            .bounded(
                deadline,
                lease.client().query_opt(
                    r#"SELECT "advertiserName","arrivalTerminalId","body","ctaLabel","departureTerminalId","headline","key","slot","targetUrl" FROM "AdPlacements" WHERE "key"=$1 FOR UPDATE"#,
                    &[&placement_key],
                ),
            )
            .await
            .map_err(|_| AdminAdCampaignMutationFailure::NonError)?;
        let Some(placement) = placement else {
            return Err(campaign_message(
                "Configure this placement before scheduling a campaign",
            ));
        };
        let advertiser_name: String = placement.get(0);
        let headline: String = placement.get(5);
        let target_url: String = placement.get(8);
        // reject incomplete historical placement rows at the same locked boundary
        if advertiser_name.is_empty() || headline.is_empty() || !target_url.starts_with("https://")
        {
            return Err(campaign_message(
                "Configure this placement before scheduling a campaign",
            ));
        }
        let overlap = lease
            .bounded(
                deadline,
                lease.client().query_opt(
                    r#"SELECT id FROM "AdCampaigns" WHERE "placementKey"=$1 AND "startsAt" < $2 AND LEAST("endsAt",COALESCE("endedEarlyAt","endsAt")) > $3 LIMIT 1"#,
                    &[&placement_key, &ends_at, &starts_at],
                ),
            )
            .await
            .map_err(|_| AdminAdCampaignMutationFailure::NonError)?;
        // preserve strict half-open schedule overlap semantics
        if overlap.is_some() {
            return Err(campaign_message(
                "Campaign schedule overlaps an existing campaign",
            ));
        }
        let id = random_uuid().ok_or(AdminAdCampaignMutationFailure::NonError)?;
        let arrival_terminal_id: Option<String> = placement.get(1);
        let creative_body: String = placement.get(2);
        let cta_label: String = placement.get(3);
        let departure_terminal_id: Option<String> = placement.get(4);
        let key: String = placement.get(6);
        let slot_text: String = placement.get(7);
        let Some(slot) = AdSlotId::parse(&slot_text) else {
            return Err(AdminAdCampaignMutationFailure::NonError);
        };
        lease
            .bounded(
                deadline,
                lease.client().execute(
                    r#"INSERT INTO "AdCampaigns" ("id","placementKey","slot","departureTerminalId","arrivalTerminalId","reportName","advertiserName","headline","body","ctaLabel","targetUrl","startsAt","endsAt","createdAt","updatedAt") VALUES ($1::text::uuid,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,NOW(),NOW())"#,
                    &[&id, &key, &slot.as_str(), &departure_terminal_id, &arrival_terminal_id, &report_name, &advertiser_name, &headline, &creative_body, &cta_label, &target_url, &starts_at, &ends_at],
                ),
            )
            .await
            .map_err(|_| AdminAdCampaignMutationFailure::NonError)?;
        lease
            .bounded(deadline, lease.client().batch_execute("COMMIT"))
            .await
            .map_err(|_| AdminAdCampaignMutationFailure::NonError)?;
        self.pool.release(lease);
        Ok(AdCampaign {
            advertiser_name,
            arrival_terminal_id,
            body: creative_body,
            departure_terminal_id,
            ended_early_at: None,
            ends_at: ends_iso,
            headline,
            id,
            placement_key: key,
            report_name,
            slot,
            starts_at: starts_iso,
            target_url,
        })
    }

    /// end one campaign using the placement-before-campaign lock order
    pub(super) async fn end_campaign(
        &self,
        campaign_id: &str,
    ) -> Result<AdCampaign, AdminAdCampaignMutationFailure> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self
            .pool
            .checkout()
            .await
            .ok_or(AdminAdCampaignMutationFailure::NonError)?;
        lease
            .bounded(deadline, lease.client().batch_execute("BEGIN"))
            .await
            .map_err(|_| AdminAdCampaignMutationFailure::NonError)?;
        let initial = lease
            .bounded(
                deadline,
                lease.client().query_opt(
                    r#"SELECT "placementKey" FROM "AdCampaigns" WHERE "id"=$1::text::uuid"#,
                    &[&campaign_id],
                ),
            )
            .await
            .map_err(|_| AdminAdCampaignMutationFailure::NonError)?;
        let Some(initial) = initial else {
            return Err(campaign_message("Ad campaign not found"));
        };
        let placement_key: String = initial.get(0);
        lease
            .bounded(
                deadline,
                lease.client().query_opt(
                    r#"SELECT "key" FROM "AdPlacements" WHERE "key"=$1 FOR UPDATE"#,
                    &[&placement_key],
                ),
            )
            .await
            .map_err(|_| AdminAdCampaignMutationFailure::NonError)?;
        let mut row = lease
            .bounded(
                deadline,
                lease.client().query_one(
                    &format!("SELECT {CAMPAIGN_COLUMNS} FROM \"AdCampaigns\" WHERE \"id\"=$1::text::uuid FOR UPDATE"),
                    &[&campaign_id],
                ),
            )
            .await
            .map_err(|_| AdminAdCampaignMutationFailure::NonError)?;
        let mut campaign =
            project_campaign(row.clone()).map_err(|_| AdminAdCampaignMutationFailure::NonError)?;
        // write the first bounded effective end only once
        if campaign.ended_early_at.is_none() {
            row = lease
                .bounded(
                    deadline,
                    lease.client().query_one(
                        r#"UPDATE "AdCampaigns" SET "endedEarlyAt"=LEAST(NOW(),"endsAt"),"updatedAt"=NOW() WHERE "id"=$1::text::uuid RETURNING to_char("endedEarlyAt" AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.MS"Z"')"#,
                        &[&campaign_id],
                    ),
                )
                .await
                .map_err(|_| AdminAdCampaignMutationFailure::NonError)?;
            campaign.ended_early_at = Some(row.get(0));
        }
        lease
            .bounded(deadline, lease.client().batch_execute("COMMIT"))
            .await
            .map_err(|_| AdminAdCampaignMutationFailure::NonError)?;
        self.pool.release(lease);
        Ok(campaign)
    }

    /// project one campaign aggregate through the canonical report service
    pub(super) async fn campaign_report(
        &self,
        campaign_id: &str,
    ) -> Result<AdCampaignReport, DatabaseError> {
        let mut effects = ReportEffects { database: self };
        get_ad_campaign_report(campaign_id, &mut effects)
            .await
            .map_err(|_| DatabaseError)
    }

    /// list one campaign's private share summaries newest first
    pub(super) async fn report_shares(
        &self,
        campaign_id: &str,
    ) -> Result<Vec<AdReportShareSummary>, DatabaseError> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.pool.checkout().await.ok_or(DatabaseError)?;
        let rows = lease
            .bounded(
                deadline,
                lease.client().query(
                    r#"SELECT "campaignId"::text,to_char("createdAt" AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'),id::text,to_char("revokedAt" AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') FROM "AdReportShares" WHERE "campaignId"=$1::text::uuid ORDER BY "createdAt" DESC"#,
                    &[&campaign_id],
                ),
            )
            .await
            .map_err(|_| DatabaseError)?;
        self.pool.release(lease);
        Ok(rows.into_iter().map(project_share).collect())
    }

    /// create one cryptographically opaque same-origin report share
    pub(super) async fn create_report_share(
        &self,
        campaign_id: &str,
    ) -> Result<AdReportShareCreated, AdminAdCampaignMutationFailure> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self
            .pool
            .checkout()
            .await
            .ok_or(AdminAdCampaignMutationFailure::NonError)?;
        let exists = lease
            .bounded(
                deadline,
                lease.client().query_opt(
                    r#"SELECT id FROM "AdCampaigns" WHERE id=$1::text::uuid"#,
                    &[&campaign_id],
                ),
            )
            .await
            .map_err(|_| AdminAdCampaignMutationFailure::NonError)?;
        // refuse shares for missing campaign identities
        if exists.is_none() {
            self.pool.release(lease);
            return Err(campaign_message("Ad campaign not found"));
        }
        let mut secret = [0_u8; 32];
        SystemRandom::new()
            .fill(&mut secret)
            .map_err(|_| AdminAdCampaignMutationFailure::NonError)?;
        let token = format!("adr_{}", URL_SAFE_NO_PAD.encode(secret));
        let token_hash = hex_digest(Sha256::digest(token.as_bytes()).as_slice());
        let id = random_uuid().ok_or(AdminAdCampaignMutationFailure::NonError)?;
        let row = lease
            .bounded(
                deadline,
                lease.client().query_one(
                    r#"INSERT INTO "AdReportShares" ("id","campaignId","tokenHash","createdAt","revokedAt") VALUES ($1::text::uuid,$2::text::uuid,$3,NOW(),NULL) RETURNING "campaignId"::text,to_char("createdAt" AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'),id::text,to_char("revokedAt" AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.MS"Z"')"#,
                    &[&id, &campaign_id, &token_hash],
                ),
            )
            .await
            .map_err(|_| AdminAdCampaignMutationFailure::NonError)?;
        self.pool.release(lease);
        let summary = project_share(row);
        Ok(AdReportShareCreated {
            campaign_id: summary.campaign_id,
            created_at: summary.created_at,
            id: summary.id,
            revoked_at: summary.revoked_at,
            url: format!("https://ferry.fyi/ad-reports/#{token}"),
        })
    }

    /// irreversibly revoke one share while preserving its first timestamp
    pub(super) async fn revoke_report_share(
        &self,
        share_id: &str,
    ) -> Result<AdReportShareSummary, AdminAdCampaignMutationFailure> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self
            .pool
            .checkout()
            .await
            .ok_or(AdminAdCampaignMutationFailure::NonError)?;
        lease
            .bounded(
                deadline,
                lease.client().execute(
                    r#"UPDATE "AdReportShares" SET "revokedAt"=COALESCE("revokedAt",NOW()) WHERE "id"=$1::text::uuid"#,
                    &[&share_id],
                ),
            )
            .await
            .map_err(|_| AdminAdCampaignMutationFailure::NonError)?;
        let row = lease
            .bounded(
                deadline,
                lease.client().query_opt(
                    r#"SELECT "campaignId"::text,to_char("createdAt" AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'),id::text,to_char("revokedAt" AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.MS"Z"') FROM "AdReportShares" WHERE "id"=$1::text::uuid"#,
                    &[&share_id],
                ),
            )
            .await
            .map_err(|_| AdminAdCampaignMutationFailure::NonError)?;
        self.pool.release(lease);
        row.map(project_share)
            .ok_or_else(|| campaign_message("Ad report share not found"))
    }

    /// aggregate one validated inventory interval entirely in PostgreSQL
    pub(super) async fn inventory(
        &self,
        request: AdminAdInventoryRequest<'_>,
    ) -> Result<AdInventoryReport, AdminAdInventoryEffectFailure> {
        let start_date = query_string(request.start_date)
            .and_then(parse_business_date)
            .ok_or_else(|| inventory_message("Invalid report range"))?;
        let end_date = query_string(request.end_date)
            .and_then(parse_business_date)
            .ok_or_else(|| inventory_message("Invalid report range"))?;
        let placement_key = match request.placement_key {
            AdminAdInventoryQueryValue::Missing => None,
            AdminAdInventoryQueryValue::String(value)
                if !value.is_empty() && value.encode_utf16().count() <= 255 =>
            {
                Some(value.as_str())
            }
            _ => return Err(inventory_message("Invalid ad placement")),
        };
        // reject reversed and overlarge inclusive calendar ranges before querying
        if start_date.ordinal > end_date.ordinal {
            return Err(inventory_message("Invalid report range"));
        }
        if end_date.ordinal - start_date.ordinal > 366 {
            return Err(inventory_message("Report range is too large"));
        }
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self
            .pool
            .checkout()
            .await
            .ok_or(AdminAdInventoryEffectFailure::NonError)?;
        let daily_rows = lease
            .bounded(
                deadline,
                lease.client().query(
                    r#"SELECT "businessDate"::text,"opportunityCount"::text,"placementKey" FROM "AdPlacementDailyMetrics" WHERE "businessDate" BETWEEN $1::text::date AND $2::text::date ORDER BY "businessDate" ASC,"placementKey" ASC"#,
                    &[&start_date.text, &end_date.text],
                ),
            )
            .await
            .map_err(|_| AdminAdInventoryEffectFailure::NonError)?;
        let summary_rows = lease
            .bounded(
                deadline,
                lease.client().query(
                    r#"WITH keys AS (SELECT "key" AS key FROM "AdPlacements" UNION SELECT "placementKey" AS key FROM "AdPlacementDailyMetrics" WHERE "businessDate" BETWEEN $1::text::date AND $2::text::date), totals AS (SELECT "placementKey" AS key,SUM("opportunityCount") AS total FROM "AdPlacementDailyMetrics" WHERE "businessDate" BETWEEN $1::text::date AND $2::text::date GROUP BY "placementKey") SELECT keys.key,COALESCE(totals.total,0)::text FROM keys LEFT JOIN totals USING (key) ORDER BY COALESCE(totals.total,0) DESC,keys.key ASC"#,
                    &[&start_date.text, &end_date.text],
                ),
            )
            .await
            .map_err(|_| AdminAdInventoryEffectFailure::NonError)?;
        let total_row = lease
            .bounded(
                deadline,
                lease.client().query_one(
                    r#"SELECT COALESCE(SUM("opportunityCount"),0)::text FROM "AdPlacementDailyMetrics" WHERE "businessDate" BETWEEN $1::text::date AND $2::text::date"#,
                    &[&start_date.text, &end_date.text],
                ),
            )
            .await
            .map_err(|_| AdminAdInventoryEffectFailure::NonError)?;
        let placements = summary_rows
            .into_iter()
            .map(|row| AdInventoryPlacementSummary {
                opportunity_count: row.get(1),
                placement_key: row.get(0),
            })
            .collect::<Vec<_>>();
        // accept a canonical current key or a configured/measured historical key
        if placement_key.is_some_and(|candidate| {
            parse_placement_key(candidate).is_none()
                && !placements
                    .iter()
                    .any(|placement| placement.placement_key == candidate)
        }) {
            self.pool.release(lease);
            return Err(inventory_message("Invalid ad placement"));
        }
        let selected_placement = match placement_key {
            Some(key) => Some(
                selected_inventory(&lease, deadline, &start_date.text, &end_date.text, key)
                    .await
                    .map_err(|_| AdminAdInventoryEffectFailure::NonError)?,
            ),
            None => None,
        };
        self.pool.release(lease);
        let daily = daily_rows
            .into_iter()
            .map(|row| AdInventoryDailyMetrics {
                business_date: row.get(0),
                opportunity_count: row.get(1),
                placement_key: row.get(2),
            })
            .collect();
        Ok(AdInventoryReport {
            daily,
            end_date: end_date.text,
            placements,
            selected_placement,
            start_date: start_date.text,
            total_opportunity_count: total_row.get(0),
        })
    }
}

/// A token-private, read-only report source with independently retained SQL custody.
pub(super) struct SharedReportSource(pub(super) std::sync::Arc<AdminAdsDatabase>);

impl AdReportServiceEffects for SharedReportSource {
    type Error = DatabaseError;

    /// Hash only opaque tokens already selected by the report service.
    fn hash_report_token(&mut self, token: &str) -> AdReportTokenHash {
        ReportEffects { database: &self.0 }.hash_report_token(token)
    }

    /// Read the active persisted share without granting any admin capability.
    async fn find_active_share_campaign_id(
        &mut self,
        hash: AdReportTokenHash,
    ) -> Result<Option<String>, DatabaseError> {
        ReportEffects { database: &self.0 }
            .find_active_share_campaign_id(hash)
            .await
    }

    /// Read only the slug already resolved by the private share service.
    async fn find_campaign<'effect>(
        &'effect mut self,
        campaign: &'effect str,
    ) -> Result<Option<StoredAdCampaign>, DatabaseError> {
        ReportEffects { database: &self.0 }
            .find_campaign(campaign)
            .await
    }

    /// Project aggregate days in exact database order.
    async fn list_campaign_daily_metrics_ascending<'effect>(
        &'effect mut self,
        campaign: &'effect str,
    ) -> Result<Vec<StoredAdDailyMetrics>, DatabaseError> {
        ReportEffects { database: &self.0 }
            .list_campaign_daily_metrics_ascending(campaign)
            .await
    }
}

impl AdminAdConfigurationEffects for super::admin_http::Effects<'_> {
    type ReadError = DatabaseError;

    /// validate route keys through the canonical route catalog
    fn is_safe_placement_key(&self, placement_key: &str) -> bool {
        placement_key.encode_utf16().count() <= 300 && parse_placement_key(placement_key).is_some()
    }

    /// read the complete physical configuration
    fn get_admin_ads(
        &self,
    ) -> impl std::future::Future<Output = Result<AdConfiguration, Self::ReadError>> + Send {
        self.ads.configuration()
    }

    /// persist the confirmed global setting
    fn set_ads_enabled(
        &self,
        body: AdminAdConfigurationObject,
    ) -> impl std::future::Future<
        Output = Result<AdConfiguration, AdminAdConfigurationMutationFailure>,
    > + Send {
        self.ads.save_global(body)
    }

    /// persist the confirmed canonical placement
    fn save_ad_placement<'effect>(
        &'effect self,
        placement_key: &'effect str,
        body: AdminAdConfigurationObject,
    ) -> impl std::future::Future<
        Output = Result<AdConfiguration, AdminAdConfigurationMutationFailure>,
    > + Send
    + 'effect {
        self.ads.save_placement(placement_key, body)
    }
}

impl AdminAdCampaignRoutesEffects for super::admin_http::Effects<'_> {
    type ReadError = DatabaseError;

    /// validate route keys through the canonical route catalog
    fn is_canonical_placement_key(&self, placement_key: &str) -> bool {
        parse_placement_key(placement_key).is_some()
    }

    /// list physical immutable campaign snapshots
    fn list_ad_campaigns<'effect>(
        &'effect self,
        placement_key: Option<&'effect str>,
    ) -> impl std::future::Future<Output = Result<Vec<AdCampaign>, Self::ReadError>> + Send + 'effect
    {
        self.ads.campaigns(placement_key)
    }

    /// schedule one confirmed campaign
    fn schedule_ad_campaign(
        &self,
        body: AdminAdCampaignObject,
    ) -> impl std::future::Future<Output = Result<AdCampaign, AdminAdCampaignMutationFailure>> + Send
    {
        self.ads.schedule_campaign(body)
    }

    /// end one confirmed campaign
    fn end_ad_campaign<'effect>(
        &'effect self,
        campaign_id: &'effect str,
    ) -> impl std::future::Future<Output = Result<AdCampaign, AdminAdCampaignMutationFailure>>
    + Send
    + 'effect {
        self.ads.end_campaign(campaign_id)
    }

    /// read one aggregate campaign report
    fn get_ad_campaign_report<'effect>(
        &'effect self,
        campaign_id: &'effect str,
    ) -> impl std::future::Future<Output = Result<AdCampaignReport, Self::ReadError>> + Send + 'effect
    {
        self.ads.campaign_report(campaign_id)
    }

    /// serialize through the canonical report owner
    fn campaign_report_csv(&self, report: &AdCampaignReport) -> String {
        campaign_report_csv(report)
    }

    /// list private share summaries
    fn list_ad_report_shares<'effect>(
        &'effect self,
        campaign_id: &'effect str,
    ) -> impl std::future::Future<Output = Result<Vec<AdReportShareSummary>, Self::ReadError>>
    + Send
    + 'effect {
        self.ads.report_shares(campaign_id)
    }

    /// create one confirmed private share
    fn create_ad_report_share<'effect>(
        &'effect self,
        campaign_id: &'effect str,
    ) -> impl std::future::Future<
        Output = Result<AdReportShareCreated, AdminAdCampaignMutationFailure>,
    > + Send
    + 'effect {
        self.ads.create_report_share(campaign_id)
    }

    /// revoke one confirmed private share
    fn revoke_ad_report_share<'effect>(
        &'effect self,
        share_id: &'effect str,
    ) -> impl std::future::Future<
        Output = Result<AdReportShareSummary, AdminAdCampaignMutationFailure>,
    > + Send
    + 'effect {
        self.ads.revoke_report_share(share_id)
    }
}

impl ferry_application::api::admin_ad_inventory_route::AdminAdInventoryEffects
    for super::admin_http::Effects<'_>
{
    /// read one bounded physical inventory aggregate
    fn get_inventory_report<'effect>(
        &'effect self,
        request: AdminAdInventoryRequest<'effect>,
    ) -> impl std::future::Future<Output = Result<AdInventoryReport, AdminAdInventoryEffectFailure>>
    + Send
    + 'effect {
        self.ads.inventory(request)
    }
}

struct ReportEffects<'database> {
    database: &'database AdminAdsDatabase,
}

impl AdReportServiceEffects for ReportEffects<'_> {
    type Error = DatabaseError;

    /// hash opaque report tokens for the shared service contract
    fn hash_report_token(&mut self, token: &str) -> AdReportTokenHash {
        AdReportTokenHash::from_sha256(Sha256::digest(token.as_bytes()).into())
    }

    /// resolve active shares for completeness although admin reads do not call this path
    async fn find_active_share_campaign_id(
        &mut self,
        token_hash: AdReportTokenHash,
    ) -> Result<Option<String>, Self::Error> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.database.pool.checkout().await.ok_or(DatabaseError)?;
        let row = lease
            .bounded(
                deadline,
                lease.client().query_opt(
                    r#"SELECT "campaignId"::text FROM "AdReportShares" WHERE "tokenHash"=$1 AND "revokedAt" IS NULL"#,
                    &[&hex_digest(token_hash.as_bytes())],
                ),
            )
            .await
            .map_err(|_| DatabaseError)?;
        self.database.pool.release(lease);
        Ok(row.map(|row| row.get(0)))
    }

    /// load one immutable campaign snapshot
    async fn find_campaign<'effect>(
        &'effect mut self,
        campaign_id: &'effect str,
    ) -> Result<Option<StoredAdCampaign>, Self::Error> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.database.pool.checkout().await.ok_or(DatabaseError)?;
        let row = lease
            .bounded(
                deadline,
                lease.client().query_opt(
                    r#"SELECT "advertiserName","arrivalTerminalId","body","departureTerminalId",to_char("endedEarlyAt" AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'),to_char("endsAt" AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'),"headline",id::text,"placementKey","reportName","slot",to_char("startsAt" AT TIME ZONE 'UTC','YYYY-MM-DD"T"HH24:MI:SS.MS"Z"'),"targetUrl" FROM "AdCampaigns" WHERE "id"=$1::text::uuid"#,
                    &[&campaign_id],
                ),
            )
            .await
            .map_err(|_| DatabaseError)?;
        self.database.pool.release(lease);
        row.map(project_stored_campaign).transpose()
    }

    /// load ascending daily rows with count text preserved
    async fn list_campaign_daily_metrics_ascending<'effect>(
        &'effect mut self,
        campaign_id: &'effect str,
    ) -> Result<Vec<StoredAdDailyMetrics>, Self::Error> {
        let deadline = Instant::now() + OPERATION_LIMIT;
        let lease = self.database.pool.checkout().await.ok_or(DatabaseError)?;
        let rows = lease
            .bounded(
                deadline,
                lease.client().query(
                    r#"SELECT "businessDate"::text,"clickCount"::text,"opportunityCount"::text,"servedCount"::text,"viewableCount"::text FROM "AdCampaignDailyMetrics" WHERE "campaignId"=$1::text::uuid ORDER BY "businessDate" ASC"#,
                    &[&campaign_id],
                ),
            )
            .await
            .map_err(|_| DatabaseError)?;
        self.database.pool.release(lease);
        Ok(rows
            .into_iter()
            .map(|row| StoredAdDailyMetrics {
                business_date: row.get(0),
                click_count: row.get(1),
                opportunity_count: row.get(2),
                served_count: row.get(3),
                viewable_count: row.get(4),
            })
            .collect())
    }
}

/// ensure the shared public singleton exists with source defaults
async fn ensure_site_control(
    lease: &super::postgres::Lease,
    deadline: Instant,
) -> Result<(), DatabaseError> {
    lease
        .bounded(deadline, lease.client().execute(SITE_CONTROL_INSERT, &[]))
        .await
        .map(|_| ())
        .map_err(|_| DatabaseError)
}

/// query and project the selected placement's weekday and hourly analytics
async fn selected_inventory(
    lease: &super::postgres::Lease,
    deadline: Instant,
    start_date: &str,
    end_date: &str,
    placement_key: &str,
) -> Result<AdInventoryPlacementBreakdown, DatabaseError> {
    let total = lease
        .bounded(
            deadline,
            lease.client().query_one(
                r#"SELECT COALESCE(SUM("opportunityCount"),0)::text FROM "AdPlacementDailyMetrics" WHERE "businessDate" BETWEEN $1::text::date AND $2::text::date AND "placementKey"=$3"#,
                &[&start_date, &end_date, &placement_key],
            ),
        )
        .await
        .map_err(|_| DatabaseError)?;
    let weekday_rows = lease
        .bounded(
            deadline,
            lease.client().query(
                r#"WITH totals AS (SELECT EXTRACT(ISODOW FROM "businessDate")::smallint AS weekday,SUM("opportunityCount") AS total FROM "AdPlacementDailyMetrics" WHERE "businessDate" BETWEEN $1::text::date AND $2::text::date AND "placementKey"=$3 GROUP BY 1) SELECT day,COALESCE(total,0)::text FROM generate_series(1,7) day LEFT JOIN totals ON totals.weekday=day ORDER BY day"#,
                &[&start_date, &end_date, &placement_key],
            ),
        )
        .await
        .map_err(|_| DatabaseError)?;
    let hour_rows = lease
        .bounded(
            deadline,
            lease.client().query(
                r#"WITH totals AS (SELECT "businessHour" AS hour,SUM("opportunityCount") AS total FROM "AdPlacementHourlyMetrics" WHERE "businessDate" BETWEEN $1::text::date AND $2::text::date AND "placementKey"=$3 GROUP BY 1), first_date AS (SELECT MIN("businessDate")::text AS value FROM "AdPlacementHourlyMetrics" WHERE "businessDate" BETWEEN $1::text::date AND $2::text::date AND "placementKey"=$3) SELECT hour,COALESCE(total,0)::text,first_date.value FROM generate_series(0,23) hour LEFT JOIN totals USING (hour) CROSS JOIN first_date ORDER BY hour"#,
                &[&start_date, &end_date, &placement_key],
            ),
        )
        .await
        .map_err(|_| DatabaseError)?;
    let hourly_data_start_date = hour_rows.first().and_then(|row| row.get(2));
    Ok(AdInventoryPlacementBreakdown {
        hour_of_day: hour_rows
            .into_iter()
            .map(|row| AdInventoryHourMetrics {
                hour: f64::from(row.get::<_, i32>(0)),
                opportunity_count: row.get(1),
            })
            .collect(),
        hourly_data_start_date,
        opportunity_count: total.get(0),
        placement_key: placement_key.to_owned(),
        weekday: weekday_rows
            .into_iter()
            .map(|row| AdInventoryWeekdayMetrics {
                opportunity_count: row.get(1),
                weekday: f64::from(row.get::<_, i32>(0)),
            })
            .collect(),
    })
}

/// project one placement row and reject unknown stored slots
fn project_placement(row: Row) -> Result<AdPlacement, DatabaseError> {
    let slot_text: String = row.get(7);
    let slot = AdSlotId::parse(&slot_text).ok_or(DatabaseError)?;
    Ok(AdPlacement {
        advertiser_name: row.get(0),
        arrival_terminal_id: row.get(1),
        body: row.get(2),
        departure_terminal_id: row.get(3),
        enabled: row.get(4),
        headline: row.get(5),
        key: row.get(6),
        slot,
        target_url: row.get(8),
    })
}

/// project one campaign row and reject unknown stored slots
fn project_campaign(row: Row) -> Result<AdCampaign, DatabaseError> {
    let slot_text: String = row.get(10);
    let slot = AdSlotId::parse(&slot_text).ok_or(DatabaseError)?;
    Ok(AdCampaign {
        advertiser_name: row.get(0),
        arrival_terminal_id: row.get(1),
        body: row.get(2),
        departure_terminal_id: row.get(3),
        ended_early_at: row.get(4),
        ends_at: row.get(5),
        headline: row.get(6),
        id: row.get(7),
        placement_key: row.get(8),
        report_name: row.get(9),
        slot,
        starts_at: row.get(11),
        target_url: row.get(12),
    })
}

/// project one campaign for the canonical aggregate report service
fn project_stored_campaign(row: Row) -> Result<StoredAdCampaign, DatabaseError> {
    let campaign = project_campaign(row)?;
    Ok(StoredAdCampaign {
        advertiser_name: campaign.advertiser_name,
        arrival_terminal_id: campaign.arrival_terminal_id,
        body: campaign.body,
        departure_terminal_id: campaign.departure_terminal_id,
        ended_early_at_iso: campaign.ended_early_at,
        ends_at_iso: campaign.ends_at,
        headline: campaign.headline,
        id: campaign.id,
        placement_key: campaign.placement_key,
        report_name: campaign.report_name,
        slot: campaign.slot,
        starts_at_iso: campaign.starts_at,
        target_url: campaign.target_url,
    })
}

/// project one private share summary
fn project_share(row: Row) -> AdReportShareSummary {
    AdReportShareSummary {
        campaign_id: row.get(0),
        created_at: row.get(1),
        id: row.get(2),
        revoked_at: row.get(3),
    }
}

/// parse one placement key through the installed route catalog
pub(super) fn parse_placement_key(key: &str) -> Option<ParsedAdPlacementKey> {
    // home is the only unscoped slot
    if key == "home" {
        return Some(ParsedAdPlacementKey {
            arrival_terminal_id: None,
            departure_terminal_id: None,
            slot: AdSlotId::Home,
        });
    }
    let parts = key.split("--").collect::<Vec<_>>();
    // navigation is scoped to one known departure terminal
    if parts.len() == 2 && parts[0] == "navigation" && canonical_terminal(parts[1]) {
        return Some(ParsedAdPlacementKey {
            arrival_terminal_id: None,
            departure_terminal_id: Some(parts[1].to_owned()),
            slot: AdSlotId::Navigation,
        });
    }
    // directional placements require one canonical route pair
    if parts.len() != 3 || parts[1] == parts[2] || !same_route(parts[1], parts[2]) {
        return None;
    }
    let slot = AdSlotId::parse(parts[0])?;
    if matches!(slot, AdSlotId::Home | AdSlotId::Navigation) {
        return None;
    }
    Some(ParsedAdPlacementKey {
        arrival_terminal_id: Some(parts[2].to_owned()),
        departure_terminal_id: Some(parts[1].to_owned()),
        slot,
    })
}

/// expose exact canonical key membership to the authentication allowlist
pub(super) fn is_canonical_placement_key(key: &str) -> bool {
    parse_placement_key(key).is_some()
}

/// test canonical terminal membership
fn canonical_terminal(value: &str) -> bool {
    [
        "1", "3", "4", "5", "7", "8", "9", "10", "11", "12", "13", "14", "15", "16", "17", "18",
        "20", "21", "22",
    ]
    .contains(&value)
}

/// test whether both terminals occur in one installed route
fn same_route(left: &str, right: &str) -> bool {
    const ROUTES: &[&[&str]] = &[
        &["16", "21"],
        &["4", "7"],
        &["3", "7"],
        &["12", "8"],
        &["14", "5"],
        &["11", "17"],
        &["1", "10", "13", "15", "18"],
        &["20", "9"],
        &["22", "9"],
        &["20", "22"],
    ];
    ROUTES
        .iter()
        .any(|route| route.contains(&left) && route.contains(&right))
}

/// extract one effective string field
fn unique_string<'body>(
    body: &'body [(String, AdminConfirmationJsonValue)],
    name: &str,
) -> Option<&'body str> {
    let mut found = None;
    // reject impossible duplicate adapter projections
    for (key, value) in body {
        if key != name {
            continue;
        }
        let AdminConfirmationJsonValue::String(value) = value else {
            return None;
        };
        if found.replace(value.as_str()).is_some() {
            return None;
        }
    }
    found
}

/// validate an absent or exact submitted placement key
fn optional_matching_key(body: &[(String, AdminConfirmationJsonValue)], expected: &str) -> bool {
    let mut found = None;
    // a present key must be one unique exact string
    for (key, value) in body {
        if key != "key" {
            continue;
        }
        let AdminConfirmationJsonValue::String(value) = value else {
            return false;
        };
        if found.replace(value.as_str()).is_some() {
            return false;
        }
    }
    found.is_none_or(|value| value == expected)
}

/// extract one required boolean field
fn unique_bool(body: &[(String, AdminConfirmationJsonValue)], name: &str) -> Option<bool> {
    let mut found = None;
    // reject impossible duplicate adapter projections
    for (key, value) in body {
        if key != name {
            continue;
        }
        let AdminConfirmationJsonValue::Bool(value) = value else {
            return None;
        };
        if found.replace(*value).is_some() {
            return None;
        }
    }
    found
}

/// extract one required nullable string field
fn unique_nullable_string(
    body: &[(String, AdminConfirmationJsonValue)],
    name: &str,
) -> Option<Option<String>> {
    let mut found = None;
    // reject impossible duplicate adapter projections
    for (key, value) in body {
        if key != name {
            continue;
        }
        let projected = match value {
            AdminConfirmationJsonValue::Null => None,
            AdminConfirmationJsonValue::String(value) => Some(value.clone()),
            _ => return None,
        };
        if found.replace(projected).is_some() {
            return None;
        }
    }
    found
}

/// normalize one required ECMAScript-trimmed string
fn normalized_required(value: &str, max_utf16: usize) -> Option<String> {
    let trimmed = value.trim_matches(is_ecmascript_trim_character);
    (!trimmed.is_empty() && trimmed.encode_utf16().count() <= max_utf16).then(|| trimmed.to_owned())
}

/// normalize the optional creative body
fn optional_body(body: &[(String, AdminConfirmationJsonValue)]) -> Option<String> {
    let mut found = None;
    // accept an omitted body as the source's empty default
    for (key, value) in body {
        if key != "body" {
            continue;
        }
        let AdminConfirmationJsonValue::String(value) = value else {
            return None;
        };
        if found.replace(value.as_str()).is_some() {
            return None;
        }
    }
    let trimmed = found
        .unwrap_or_default()
        .trim_matches(is_ecmascript_trim_character);
    (trimmed.encode_utf16().count() <= 1_000).then(|| trimmed.to_owned())
}

/// validate and minimally canonicalize one HTTPS URL without credentials
fn normalized_https_url(value: &str) -> Option<String> {
    if value.encode_utf16().count() > 2_048 {
        return None;
    }
    let trimmed = value.trim_matches(is_ecmascript_trim_character);
    let uri = Uri::from_str(trimmed).ok()?;
    let authority = uri.authority()?.as_str();
    if uri.scheme_str() != Some("https") || authority.is_empty() || authority.contains('@') {
        return None;
    }
    let mut normalized = uri.to_string();
    // WHATWG URL serialization includes the root slash
    if uri.path().is_empty() {
        normalized.push('/');
    }
    Some(normalized)
}

/// recognize ECMAScript whitespace and line terminators
const fn is_ecmascript_trim_character(character: char) -> bool {
    matches!(
        character,
        '\u{0009}'
            | '\u{000A}'
            | '\u{000B}'
            | '\u{000C}'
            | '\u{000D}'
            | '\u{0020}'
            | '\u{00A0}'
            | '\u{1680}'
            | '\u{2000}'
            ..='\u{200A}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202F}'
                | '\u{205F}'
                | '\u{3000}'
                | '\u{FEFF}'
    )
}

#[derive(Clone)]
struct BusinessDate {
    text: String,
    ordinal: i64,
}

/// parse one exact Gregorian ISO business date
fn parse_business_date(value: &str) -> Option<BusinessDate> {
    let bytes = value.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let year = decimal(&bytes[0..4])? as i32;
    let month = decimal(&bytes[5..7])? as u32;
    let day = decimal(&bytes[8..10])? as u32;
    let max_day = days_in_month(year, month)?;
    if day == 0 || day > max_day {
        return None;
    }
    Some(BusinessDate {
        text: value.to_owned(),
        ordinal: days_from_civil(year, month, day),
    })
}

/// parse one bounded ASCII decimal slice
fn decimal(bytes: &[u8]) -> Option<u32> {
    let mut value = 0_u32;
    // retain exactly one digit contribution per byte
    for byte in bytes {
        if !byte.is_ascii_digit() {
            return None;
        }
        value = value.checked_mul(10)?.checked_add(u32::from(byte - b'0'))?;
    }
    Some(value)
}

/// return one Gregorian month's valid day count
fn days_in_month(year: i32, month: u32) -> Option<u32> {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => Some(31),
        4 | 6 | 9 | 11 => Some(30),
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => Some(29),
        2 => Some(28),
        _ => None,
    }
}

/// map one civil date to a monotonic day number
fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let adjusted_year = year - i32::from(month <= 2);
    let era = adjusted_year.div_euclid(400);
    let year_of_era = adjusted_year - era * 400;
    let shifted_month = i32::try_from(month).unwrap_or(0) + if month > 2 { -3 } else { 9 };
    let day_of_year = (153 * shifted_month + 2) / 5 + i32::try_from(day).unwrap_or(0) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    i64::from(era * 146_097 + day_of_era)
}

/// accept only one string query value
fn query_string(value: &AdminAdInventoryQueryValue) -> Option<&str> {
    match value {
        AdminAdInventoryQueryValue::String(value) => Some(value),
        _ => None,
    }
}

/// generate one UUID v4 from the system CSPRNG
fn random_uuid() -> Option<String> {
    let mut bytes = [0_u8; 16];
    SystemRandom::new().fill(&mut bytes).ok()?;
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Some(format!(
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
    ))
}

/// encode one digest as lowercase hexadecimal
fn hex_digest(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len() * 2);
    // emit two lowercase digits for every digest byte
    for byte in bytes {
        output.push(char::from(HEX[(byte >> 4) as usize]));
        output.push(char::from(HEX[(byte & 0x0f) as usize]));
    }
    output
}

/// construct one intentional configuration failure
fn configuration_message(message: &str) -> AdminAdConfigurationMutationFailure {
    AdminAdConfigurationMutationFailure::ErrorMessage(message.to_owned())
}

/// construct one intentional campaign failure
fn campaign_message(message: &str) -> AdminAdCampaignMutationFailure {
    AdminAdCampaignMutationFailure::ErrorMessage(message.to_owned())
}

/// construct one intentional inventory failure
fn inventory_message(message: &str) -> AdminAdInventoryEffectFailure {
    AdminAdInventoryEffectFailure::ErrorMessage(message.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// keep placement parsing bound to installed route membership
    #[test]
    fn parses_only_canonical_placement_keys() {
        assert!(parse_placement_key("home").is_some());
        assert!(parse_placement_key("navigation--21").is_some());
        assert!(parse_placement_key("schedule--21--16").is_some());
        assert!(parse_placement_key("schedule--21--7").is_none());
        assert!(parse_placement_key("navigation--21--16").is_none());
    }

    /// validate leap dates and the bounded day metric
    #[test]
    fn parses_exact_business_dates() {
        let leap = parse_business_date("2028-02-29").expect("leap day");
        let next = parse_business_date("2028-03-01").expect("next day");
        assert_eq!(next.ordinal - leap.ordinal, 1);
        assert!(parse_business_date("2027-02-29").is_none());
        assert!(parse_business_date("2027-2-01").is_none());
    }
}
