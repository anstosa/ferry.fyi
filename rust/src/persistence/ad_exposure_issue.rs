//! held source owner for issuing one anonymous ad-measurement exposure.

use std::future::{Future, poll_fn};
use std::task::Poll;

use crate::contract::generated_ads::{
    AdCampaignCreative, AdExposure, AdSlotId, ParsedAdPlacementKey,
};
use crate::ssr::snapshot_scalars::ecmascript_iso;

/// preserve the source token namespace and exact two-hour lifetime.
pub const AD_EXPOSURE_PREFIX: &str = "adx_";
pub const AD_EXPOSURE_TTL_MILLIS: i64 = 2 * 60 * 60 * 1_000;
pub const AD_SITE_CONTROL_KEY: &str = "public";

/// select the complete installed placement row by its primary key.
pub const AD_EXPOSURE_PLACEMENT_SELECT_SQL: &str = r#"SELECT "advertiserName", "arrivalTerminalId", "body", "ctaLabel", "departureTerminalId", "enabled", "headline", "key", "slot", "targetUrl", "createdAt", "updatedAt" FROM "AdPlacements" AS "AdPlacement" WHERE "AdPlacement"."key" = $1;"#;

/// reuse the installed public singleton projection and exact defaults.
pub const AD_EXPOSURE_SITE_CONTROL_SELECT_SQL: &str = r#"SELECT "adsEnabled", "crawlerPolicy", "key", "leaderboardIndexingEnabled", "leaderboardSharingEnabled", "maintenanceEnabled", "maintenanceMessage", "createdAt", "updatedAt" FROM "SiteControls" AS "SiteControl" WHERE "SiteControl"."key" = $1;"#;

/// select the source's latest currently scheduled campaign without adding a tiebreaker.
pub const AD_EXPOSURE_CAMPAIGN_SELECT_SQL: &str = r#"SELECT "advertiserName", "arrivalTerminalId", "body", "ctaLabel", "departureTerminalId", "endedEarlyAt", "endsAt", "headline", "id", "placementKey", "reportName", "slot", "startsAt", "targetUrl", "createdAt", "updatedAt" FROM "AdCampaigns" AS "AdCampaign" WHERE ("AdCampaign"."endedEarlyAt" IS NULL OR "AdCampaign"."endedEarlyAt" > $1) AND "AdCampaign"."endsAt" > $2 AND "AdCampaign"."placementKey" = $3 AND "AdCampaign"."startsAt" <= $4 ORDER BY "AdCampaign"."startsAt" DESC LIMIT 1;"#;

/// insert one anonymous exposure with model defaults and one managed timestamp.
pub const AD_EXPOSURE_INSERT_SQL: &str = r#"INSERT INTO "AdMeasurementExposures" ("businessDate","businessHour","campaignId","clickClaimed","expiresAt","opportunityClaimed","placementKey","servable","servedClaimed","tokenHash","viewableClaimed","createdAt","updatedAt") VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13) RETURNING "businessDate","businessHour","campaignId","clickClaimed","expiresAt","opportunityClaimed","placementKey","servable","servedClaimed","tokenHash","viewableClaimed","createdAt","updatedAt";"#;

/// exact placement defaults passed to the installed find-or-create owner.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdExposurePlacementDefaults {
    pub advertiser_name: String,
    pub arrival_terminal_id: Option<String>,
    pub body: String,
    pub departure_terminal_id: Option<String>,
    pub enabled: bool,
    pub headline: String,
    pub key: String,
    pub slot: AdSlotId,
    pub target_url: String,
}

/// complete placement find-or-create input with no caller-controlled SQL.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdExposurePlacementRead {
    pub select_sql: &'static str,
    pub defaults: AdExposurePlacementDefaults,
}

/// complete singleton find-or-create input with fixed source defaults.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdExposureSiteControlRead {
    pub select_sql: &'static str,
    pub key: &'static str,
    pub ads_enabled: bool,
    pub crawler_policy_empty: bool,
    pub leaderboard_indexing_enabled: bool,
    pub leaderboard_sharing_enabled: bool,
    pub maintenance_enabled: bool,
    pub maintenance_message: &'static str,
}

/// exact scheduled-campaign predicates, including the repeated source clock.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdExposureCampaignRead {
    pub sql: &'static str,
    pub ended_early_after_millis: i64,
    pub ends_after_millis: i64,
    pub placement_key: String,
    pub starts_at_or_before_millis: i64,
}

/// retain only the placement field used after the read group settles.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdExposurePlacement {
    pub enabled: bool,
}

/// retain only the singleton field used by serving policy.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AdExposureSiteControl {
    pub ads_enabled: bool,
}

/// complete campaign projection consumed by the creative and exposure row.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdExposureCampaign {
    pub advertiser_name: String,
    pub body: String,
    pub headline: String,
    pub id: String,
    pub placement_key: String,
    pub target_url: String,
}

/// luxon-owned reporting projection at one already sampled instant.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdExposurePacificBucket {
    pub business_date: String,
    pub business_hour: i16,
}

/// exact values written through the installed exposure model.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdExposureInsertBind {
    pub business_date: String,
    pub business_hour: i16,
    pub campaign_id: Option<String>,
    pub click_claimed: bool,
    pub expires_at_millis: i64,
    pub opportunity_claimed: bool,
    pub placement_key: String,
    pub servable: bool,
    pub served_claimed: bool,
    pub token_hash: String,
    pub viewable_claimed: bool,
    pub created_updated_at_millis: i64,
}

/// one retained read completion numbered by actual settlement order.
#[derive(Debug, PartialEq)]
pub struct AdExposureSettled<T, E> {
    pub completion_sequence: u64,
    pub output: Result<T, AdExposureIssueError<E>>,
}

/// observation receipt backed by independently retained owner custody.
pub trait AdExposureStarted<T, E>: Send {
    /// Observe settlement without owning cancellation of the underlying operation.
    /// The group owner must publish each unique monotonically ordered sequence
    /// and its ready value atomically, before any later sequence becomes visible.
    fn settle(self) -> impl Future<Output = AdExposureSettled<T, E>> + Send;
}

/// observation receipt over an owner-retained exposure insert.
pub trait AdExposureInsertStarted<E>: Send {
    /// observe the final insert result without owning its connection or cancellation.
    fn settle(self) -> impl Future<Output = Result<(), E>> + Send;
}

/// preserve the exact source phase without leaking a physical driver choice.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdExposureIssuePhase {
    Placement,
    SiteControl,
    Campaign,
    Random,
    Hash,
    PacificBucket,
    ExposureInsert,
}

/// every source failure stays explicit; none becomes an empty exposure.
#[derive(Debug, PartialEq)]
pub enum AdExposureIssueError<E> {
    InvalidPlacement,
    Source {
        phase: AdExposureIssuePhase,
        source: E,
    },
    InvalidCompletionOrder,
    InvalidExpiry,
    InvalidPacificBucket,
}

/// the held physical owner starts all three reads and retains their survivor tasks.
pub trait AdExposureIssueOwner {
    type Error: Send;
    type Read<T: Send + 'static>: AdExposureStarted<T, Self::Error>;
    type Insert: AdExposureInsertStarted<Self::Error>;

    /// sample the default-argument Date before entering the function body.
    fn sample_default_now_millis(&mut self) -> i64;

    /// return the raw source environment value; only exact `false` disables work.
    fn measurement_enabled_value(&mut self) -> Option<String>;

    /// parse through the canonical TypeScript placement-key authority.
    fn parse_placement_key(&mut self, value: &str) -> Option<ParsedAdPlacementKey>;

    /// start or locally reject the installed placement find-or-create branch.
    ///
    /// the physical owner retains its transaction, conflict reread, and survivor task.
    fn start_placement(
        &mut self,
        request: Result<AdExposurePlacementRead, AdExposureIssueError<Self::Error>>,
    ) -> Self::Read<AdExposurePlacement>;

    /// start the installed singleton find-or-create branch second.
    ///
    /// the physical owner retains its transaction, conflict reread, and survivor task.
    fn start_site_control(
        &mut self,
        request: AdExposureSiteControlRead,
    ) -> Self::Read<AdExposureSiteControl>;

    /// start the scheduled-campaign branch third.
    fn start_campaign(
        &mut self,
        request: AdExposureCampaignRead,
    ) -> Self::Read<Option<AdExposureCampaign>>;

    /// generate exactly 32 cryptographically random bytes after serving reads settle.
    fn random_bytes_32(&mut self) -> Result<[u8; 32], Self::Error>;

    /// hash the complete prefixed token through the held native SHA-256 owner.
    fn sha256(&mut self, value: &str) -> Result<[u8; 32], Self::Error>;

    /// resolve the exact Pacific calendar date and hour through the held time authority.
    fn pacific_bucket(
        &mut self,
        now_millis: i64,
    ) -> Result<Option<AdExposurePacificBucket>, Self::Error>;

    /// sample Sequelize's managed timestamp immediately before the insert.
    fn sample_model_timestamp_millis(&mut self) -> i64;

    /// start the insert in field order with the managed timestamp bound twice.
    ///
    /// the physical owner continues after observer drop and retires unproven connection state.
    fn start_exposure_insert(
        &mut self,
        sql: &'static str,
        bind: AdExposureInsertBind,
    ) -> Self::Insert;
}

/// sample the actual default Date and then enter the source body.
pub async fn issue_ad_exposure<O: AdExposureIssueOwner>(
    owner: &mut O,
    placement_key: &str,
) -> Result<AdExposure, AdExposureIssueError<O::Error>> {
    let now_millis = owner.sample_default_now_millis();
    issue_ad_exposure_at(owner, placement_key, now_millis).await
}

/// execute one source-equivalent exposure at an explicitly supplied Date instant.
pub async fn issue_ad_exposure_at<O: AdExposureIssueOwner>(
    owner: &mut O,
    placement_key: &str,
    now_millis: i64,
) -> Result<AdExposure, AdExposureIssueError<O::Error>> {
    // only the exact string "false" disables measurement in the source
    if owner.measurement_enabled_value().as_deref() == Some("false") {
        return Ok(empty_exposure());
    }
    let (campaign, servable) = serving_decision(owner, placement_key, now_millis).await?;
    let random = owner
        .random_bytes_32()
        .map_err(|source| AdExposureIssueError::Source {
            phase: AdExposureIssuePhase::Random,
            source,
        })?;
    let token = format!("{AD_EXPOSURE_PREFIX}{}", base64url(&random));
    let expires_at_millis = now_millis
        .checked_add(AD_EXPOSURE_TTL_MILLIS)
        .ok_or(AdExposureIssueError::InvalidExpiry)?;
    let bucket = owner
        .pacific_bucket(now_millis)
        .map_err(|source| AdExposureIssueError::Source {
            phase: AdExposureIssuePhase::PacificBucket,
            source,
        })?
        .filter(valid_bucket)
        .ok_or(AdExposureIssueError::InvalidPacificBucket)?;
    let token_hash =
        hex_sha256(
            owner
                .sha256(&token)
                .map_err(|source| AdExposureIssueError::Source {
                    phase: AdExposureIssuePhase::Hash,
                    source,
                })?,
        );
    let bind = AdExposureInsertBind {
        business_date: bucket.business_date,
        business_hour: bucket.business_hour,
        campaign_id: campaign.as_ref().map(|value| value.id.clone()),
        click_claimed: false,
        expires_at_millis,
        opportunity_claimed: false,
        placement_key: placement_key.to_owned(),
        servable,
        served_claimed: false,
        token_hash,
        viewable_claimed: false,
        created_updated_at_millis: owner.sample_model_timestamp_millis(),
    };
    owner
        .start_exposure_insert(AD_EXPOSURE_INSERT_SQL, bind)
        .settle()
        .await
        .map_err(|source| AdExposureIssueError::Source {
            phase: AdExposureIssuePhase::ExposureInsert,
            source,
        })?;
    let creative = campaign.as_ref().filter(|_| servable).map(as_creative);
    let expires_at =
        ecmascript_iso(expires_at_millis).ok_or(AdExposureIssueError::InvalidExpiry)?;
    Ok(AdExposure {
        creative,
        expires_at: Some(expires_at),
        token: Some(token),
    })
}

/// Resolve the one source serving decision shared by token issuance and public SSR state.
pub(super) async fn serving_decision<O: AdExposureIssueOwner>(
    owner: &mut O,
    placement_key: &str,
    now_millis: i64,
) -> Result<(Option<AdExposureCampaign>, bool), AdExposureIssueError<O::Error>> {
    let placement = owner
        .parse_placement_key(placement_key)
        .map(|parsed| placement_read(placement_key, parsed))
        .ok_or(AdExposureIssueError::InvalidPlacement);
    // preserve Promise-all invocation order even when placement parsing already rejected
    let placement = owner.start_placement(placement);
    let control = owner.start_site_control(site_control_read());
    let campaign = owner.start_campaign(AdExposureCampaignRead {
        sql: AD_EXPOSURE_CAMPAIGN_SELECT_SQL,
        ended_early_after_millis: now_millis,
        ends_after_millis: now_millis,
        placement_key: placement_key.to_owned(),
        starts_at_or_before_millis: now_millis,
    });
    let (placement, control, campaign) =
        join_three_started(placement.settle(), control.settle(), campaign.settle()).await?;
    let servable = campaign.is_some() && placement.enabled && control.ads_enabled;
    Ok((campaign, servable))
}

/// build exact placement defaults only after canonical parsing succeeds.
fn placement_read(key: &str, parsed: ParsedAdPlacementKey) -> AdExposurePlacementRead {
    AdExposurePlacementRead {
        select_sql: AD_EXPOSURE_PLACEMENT_SELECT_SQL,
        defaults: AdExposurePlacementDefaults {
            advertiser_name: String::new(),
            arrival_terminal_id: parsed.arrival_terminal_id,
            body: String::new(),
            departure_terminal_id: parsed.departure_terminal_id,
            enabled: false,
            headline: String::new(),
            key: key.to_owned(),
            slot: parsed.slot,
            target_url: String::new(),
        },
    }
}

/// build the exact existing singleton defaults.
const fn site_control_read() -> AdExposureSiteControlRead {
    AdExposureSiteControlRead {
        select_sql: AD_EXPOSURE_SITE_CONTROL_SELECT_SQL,
        key: AD_SITE_CONTROL_KEY,
        ads_enabled: false,
        crawler_policy_empty: true,
        leaderboard_indexing_enabled: true,
        leaderboard_sharing_enabled: true,
        maintenance_enabled: false,
        maintenance_message: "",
    }
}

/// project only the six canonical public creative fields.
pub(super) fn as_creative(campaign: &AdExposureCampaign) -> AdCampaignCreative {
    AdCampaignCreative {
        advertiser_name: campaign.advertiser_name.clone(),
        body: campaign.body.clone(),
        campaign_id: campaign.id.clone(),
        headline: campaign.headline.clone(),
        placement_key: campaign.placement_key.clone(),
        target_url: campaign.target_url.clone(),
    }
}

/// disabled measurement returns the exact all-null envelope.
fn empty_exposure() -> AdExposure {
    AdExposure {
        creative: None,
        expires_at: None,
        token: None,
    }
}

/// reject invalid time-owner output before storage.
fn valid_bucket(value: &AdExposurePacificBucket) -> bool {
    !value.business_date.is_empty() && (0..=23).contains(&value.business_hour)
}

/// encode exactly 32 bytes with Node's unpadded base64url alphabet.
fn base64url(bytes: &[u8; 32]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut output = String::with_capacity(43);
    // every complete triple contributes four output bytes
    for chunk in bytes[..30].chunks_exact(3) {
        output.push(ALPHABET[(chunk[0] >> 2) as usize] as char);
        output.push(ALPHABET[(((chunk[0] & 3) << 4) | (chunk[1] >> 4)) as usize] as char);
        output.push(ALPHABET[(((chunk[1] & 15) << 2) | (chunk[2] >> 6)) as usize] as char);
        output.push(ALPHABET[(chunk[2] & 63) as usize] as char);
    }
    // the final two bytes contribute three unpadded output bytes
    output.push(ALPHABET[(bytes[30] >> 2) as usize] as char);
    output.push(ALPHABET[(((bytes[30] & 3) << 4) | (bytes[31] >> 4)) as usize] as char);
    output.push(ALPHABET[((bytes[31] & 15) << 2) as usize] as char);
    output
}

/// encode one SHA-256 result in the source's lowercase hexadecimal form.
pub(super) fn hex_sha256(bytes: [u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(64);
    // every digest byte contributes exactly two lowercase characters
    for byte in bytes {
        output.push(HEX[(byte >> 4) as usize] as char);
        output.push(HEX[(byte & 15) as usize] as char);
    }
    output
}

/// observe three retained receipts with Promise-all first-rejection behavior.
async fn join_three_started<A, B, C, E>(
    first: impl Future<Output = AdExposureSettled<A, E>>,
    second: impl Future<Output = AdExposureSettled<B, E>>,
    third: impl Future<Output = AdExposureSettled<C, E>>,
) -> Result<(A, B, C), AdExposureIssueError<E>> {
    let mut first = std::pin::pin!(first);
    let mut second = std::pin::pin!(second);
    let mut third = std::pin::pin!(third);
    let mut first_output = None;
    let mut second_output = None;
    let mut third_output = None;
    let mut first_finished = false;
    let mut second_finished = false;
    let mut third_finished = false;
    let mut sequences = Vec::with_capacity(3);
    poll_fn(|context| {
        let mut first_error = None::<(u64, AdExposureIssueError<E>)>;
        macro_rules! poll_branch {
            ($future:ident, $output:ident, $finished:ident) => {
                // never poll one completed branch again, including a rejected receipt
                if !$finished {
                    match $future.as_mut().poll(context) {
                        Poll::Ready(AdExposureSettled {
                            completion_sequence,
                            output: Ok(value),
                        }) => {
                            $finished = true;
                            sequences.push(completion_sequence);
                            $output = Some(value);
                        }
                        Poll::Ready(AdExposureSettled {
                            completion_sequence,
                            output: Err(error),
                        }) => {
                            $finished = true;
                            sequences.push(completion_sequence);
                            // choose the first actual rejection among all ready observers
                            if first_error
                                .as_ref()
                                .is_none_or(|(sequence, _)| completion_sequence < *sequence)
                            {
                                first_error = Some((completion_sequence, error));
                            }
                        }
                        Poll::Pending => {}
                    }
                }
            };
        }
        poll_branch!(first, first_output, first_finished);
        poll_branch!(second, second_output, second_finished);
        poll_branch!(third, third_output, third_finished);
        // a branch polled pending can publish an earlier settlement before a later
        // rejection is observed. The receipt contract publishes sequence and value
        // together, so one rescan after observing any rejection sees every earlier
        // publication without waiting for later survivor operations.
        if first_error.is_some() {
            poll_branch!(first, first_output, first_finished);
            poll_branch!(second, second_output, second_finished);
            poll_branch!(third, third_output, third_finished);
        }
        // duplicated or zero settlement identities cannot prove source ordering
        let coherent = sequences.iter().all(|value| *value != 0)
            && sequences
                .iter()
                .enumerate()
                .all(|(index, value)| !sequences[..index].contains(value));
        if !coherent {
            return Poll::Ready(Err(AdExposureIssueError::InvalidCompletionOrder));
        }
        if let Some((_, error)) = first_error {
            return Poll::Ready(Err(error));
        }
        // publish only after every successful result is retained
        if first_output.is_some() && second_output.is_some() && third_output.is_some() {
            return Poll::Ready(Ok((
                first_output.take().expect("checked placement output"),
                second_output.take().expect("checked control output"),
                third_output.take().expect("checked campaign output"),
            )));
        }
        Poll::Pending
    })
    .await
}

#[cfg(test)]
#[path = "ad_exposure_issue_tests.rs"]
mod tests;
