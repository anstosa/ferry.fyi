//! transaction-scoped owner ad campaign scheduling

extern crate alloc;

use alloc::string::{String, ToString};
use core::future::Future;

use super::admin_ad_campaign_routes::AdminAdCampaignObject;
use crate::contract::generated_ads::{AdCampaign, AdSlotId};
use crate::http::admin_typed_confirmation::AdminConfirmationJsonValue;

/// exact overlap predicate retained for the PostgreSQL adapter
pub const ADMIN_AD_CAMPAIGN_OVERLAP_SQL: &str = r#"SELECT "id" FROM "AdCampaigns"
WHERE "placementKey" = :placementKey
  AND "startsAt" < :endsAt
  AND LEAST("endsAt", COALESCE("endedEarlyAt", "endsAt")) > :startsAt
LIMIT 1"#;

/// one date after JavaScript-compatible parsing at the adapter boundary
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NormalizedAdminAdCampaignInstant {
    pub epoch_millis: i64,
    pub iso: String,
}

/// configured placement fields snapshotted into an immutable campaign
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StoredAdminAdCampaignPlacement {
    pub advertiser_name: String,
    pub arrival_terminal_id: Option<String>,
    pub body: String,
    pub cta_label: String,
    pub departure_terminal_id: Option<String>,
    pub headline: String,
    pub key: String,
    pub slot: AdSlotId,
    pub target_url: String,
}

impl StoredAdminAdCampaignPlacement {
    /// match the three source fields required before scheduling
    fn is_configured(&self) -> bool {
        !self.advertiser_name.is_empty()
            && !self.headline.is_empty()
            && self.target_url.starts_with("https://")
    }
}

/// exact immutable row supplied to the future persistence adapter
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NewStoredAdminAdCampaign {
    pub advertiser_name: String,
    pub arrival_terminal_id: Option<String>,
    pub body: String,
    pub cta_label: String,
    pub departure_terminal_id: Option<String>,
    pub ends_at: NormalizedAdminAdCampaignInstant,
    pub headline: String,
    pub id: String,
    pub placement_key: String,
    pub report_name: String,
    pub slot: AdSlotId,
    pub starts_at: NormalizedAdminAdCampaignInstant,
    pub target_url: String,
}

/// exact intentional service errors plus opaque adapter failures
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AdminAdCampaignScheduleError<EffectError> {
    Effect(EffectError),
    InvalidAdCampaign,
    PlacementNotConfigured,
    ScheduleOverlap,
}

impl<EffectError> AdminAdCampaignScheduleError<EffectError> {
    /// expose only source-defined scheduling messages
    pub const fn message(&self) -> Option<&'static str> {
        match self {
            Self::InvalidAdCampaign => Some("Invalid ad campaign"),
            Self::PlacementNotConfigured => {
                Some("Configure this placement before scheduling a campaign")
            }
            Self::ScheduleOverlap => Some("Campaign schedule overlaps an existing campaign"),
            Self::Effect(_) => None,
        }
    }
}

/// placement and campaign writes confined to one transaction
pub trait AdminAdCampaignScheduleTransaction {
    type Error: Send;

    /// lock and read one route-confirmed placement by primary key
    fn find_placement_for_update<'effect>(
        &'effect mut self,
        placement_key: &'effect str,
    ) -> impl Future<Output = Result<Option<StoredAdminAdCampaignPlacement>, Self::Error>> + Send + 'effect;

    /// apply the canonical strict interval-overlap predicate
    fn has_schedule_overlap<'effect>(
        &'effect mut self,
        placement_key: &'effect str,
        starts_at_epoch_millis: i64,
        ends_at_epoch_millis: i64,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send + 'effect;

    /// insert exactly one immutable placement snapshot
    fn insert_campaign(
        &mut self,
        campaign: NewStoredAdminAdCampaign,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;
}

/// date, identifier, and transaction effects outside campaign policy
pub trait AdminAdCampaignScheduleEffects {
    type Error: Send;
    type Transaction: AdminAdCampaignScheduleTransaction<Error = Self::Error> + Send;

    /// preserve the current JavaScript Date constructor acceptance boundary
    fn normalize_schedule_instant(&self, value: &str) -> Option<NormalizedAdminAdCampaignInstant>;

    /// begin one transaction whose drop path rolls back unless committed
    fn begin_transaction(
        &mut self,
    ) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send;

    /// produce the same opaque UUID identity class as the source service
    fn new_campaign_id(&mut self) -> String;

    /// commit one fully inserted immutable campaign snapshot
    fn commit_transaction(
        &mut self,
        transaction: Self::Transaction,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;
}

/// validate, lock, reject overlap, and snapshot one scheduled campaign
pub async fn schedule_admin_ad_campaign<E: AdminAdCampaignScheduleEffects>(
    body: &AdminAdCampaignObject,
    effects: &mut E,
) -> Result<AdCampaign, AdminAdCampaignScheduleError<E::Error>> {
    let Some(placement_key) = unique_string_field(body, "placementKey") else {
        return Err(AdminAdCampaignScheduleError::InvalidAdCampaign);
    };
    let report_name = unique_string_field(body, "reportName").and_then(normalize_report_name);
    let starts_at = unique_string_field(body, "startsAt")
        .and_then(|value| effects.normalize_schedule_instant(value));
    let ends_at = unique_string_field(body, "endsAt")
        .and_then(|value| effects.normalize_schedule_instant(value));
    // preserve eager normalization of all three fields before aggregate validation
    let (Some(report_name), Some(starts_at), Some(ends_at)) = (report_name, starts_at, ends_at)
    else {
        return Err(AdminAdCampaignScheduleError::InvalidAdCampaign);
    };
    // preserve the source's strict positive scheduling interval
    if starts_at.epoch_millis >= ends_at.epoch_millis {
        return Err(AdminAdCampaignScheduleError::InvalidAdCampaign);
    }
    let mut transaction = effects
        .begin_transaction()
        .await
        .map_err(AdminAdCampaignScheduleError::Effect)?;
    let placement = transaction
        .find_placement_for_update(placement_key)
        .await
        .map_err(AdminAdCampaignScheduleError::Effect)?;
    // combine missing and incomplete placements into the exact source error
    let Some(placement) = placement.filter(StoredAdminAdCampaignPlacement::is_configured) else {
        return Err(AdminAdCampaignScheduleError::PlacementNotConfigured);
    };
    let overlaps = transaction
        .has_schedule_overlap(&placement.key, starts_at.epoch_millis, ends_at.epoch_millis)
        .await
        .map_err(AdminAdCampaignScheduleError::Effect)?;
    // stop before identifier generation and insertion on any strict overlap
    if overlaps {
        return Err(AdminAdCampaignScheduleError::ScheduleOverlap);
    }
    let campaign_id = effects.new_campaign_id();
    let campaign = AdCampaign {
        advertiser_name: placement.advertiser_name.clone(),
        arrival_terminal_id: placement.arrival_terminal_id.clone(),
        body: placement.body.clone(),
        departure_terminal_id: placement.departure_terminal_id.clone(),
        ended_early_at: None,
        ends_at: ends_at.iso.clone(),
        headline: placement.headline.clone(),
        id: campaign_id.clone(),
        placement_key: placement.key.clone(),
        report_name: report_name.clone(),
        slot: placement.slot,
        starts_at: starts_at.iso.clone(),
        target_url: placement.target_url.clone(),
    };
    transaction
        .insert_campaign(NewStoredAdminAdCampaign {
            advertiser_name: placement.advertiser_name,
            arrival_terminal_id: placement.arrival_terminal_id,
            body: placement.body,
            cta_label: placement.cta_label,
            departure_terminal_id: placement.departure_terminal_id,
            ends_at,
            headline: placement.headline,
            id: campaign_id,
            placement_key: placement.key,
            report_name,
            slot: placement.slot,
            starts_at,
            target_url: placement.target_url,
        })
        .await
        .map_err(AdminAdCampaignScheduleError::Effect)?;
    effects
        .commit_transaction(transaction)
        .await
        .map_err(AdminAdCampaignScheduleError::Effect)?;
    Ok(campaign)
}

/// select one effective string field and reject adapter-only duplicate keys
fn unique_string_field<'body>(
    body: &'body AdminAdCampaignObject,
    target: &str,
) -> Option<&'body str> {
    let mut selected = None;
    // real parsed objects have one effective value for each property
    for (key, value) in body {
        // ignore unrelated scheduling properties
        if key != target {
            continue;
        }
        let AdminConfirmationJsonValue::String(value) = value else {
            return None;
        };
        // reject impossible duplicate adapter projections instead of choosing one
        if selected.replace(value.as_str()).is_some() {
            return None;
        }
    }
    selected
}

/// match ECMAScript trim and UTF-16 length for report names
fn normalize_report_name(value: &str) -> Option<String> {
    let trimmed = value.trim_matches(is_ecmascript_trim_character);
    // require a nonempty name no longer than 160 JavaScript code units
    if trimmed.is_empty() || trimmed.encode_utf16().count() > 160 {
        return None;
    }
    Some(trimmed.to_string())
}

/// recognize ECMAScript whitespace and line terminators used by string trim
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
