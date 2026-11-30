//! typed route-to-service composition for owner ad campaign mutations

extern crate alloc;

use alloc::string::ToString;

use super::admin_ad_campaign_routes::{AdminAdCampaignMutationFailure, AdminAdCampaignObject};
use super::admin_ad_campaign_schedule::{
    AdminAdCampaignScheduleEffects, AdminAdCampaignScheduleError, schedule_admin_ad_campaign,
};
use super::admin_ad_campaign_service::{
    AdminAdCampaignServiceEffects, AdminAdCampaignServiceError, end_admin_ad_campaign,
};
use crate::contract::generated_ads::AdCampaign;

/// run one confirmed schedule request through the transaction-scoped service
pub async fn schedule_admin_ad_campaign_mutation<E: AdminAdCampaignScheduleEffects>(
    body: AdminAdCampaignObject,
    effects: &mut E,
) -> Result<AdCampaign, AdminAdCampaignMutationFailure> {
    schedule_admin_ad_campaign(&body, effects)
        .await
        .map_err(map_schedule_error)
}

/// run one confirmed end request through the transaction-scoped service
pub async fn end_admin_ad_campaign_mutation<E: AdminAdCampaignServiceEffects>(
    campaign_id: &str,
    effects: &mut E,
) -> Result<AdCampaign, AdminAdCampaignMutationFailure> {
    end_admin_ad_campaign(campaign_id, None, effects)
        .await
        .map_err(map_end_error)
}

/// expose only canonical schedule errors to the controller boundary
fn map_schedule_error<EffectError>(
    error: AdminAdCampaignScheduleError<EffectError>,
) -> AdminAdCampaignMutationFailure {
    // retain exact policy messages without interpreting opaque adapter data
    match error.message() {
        Some(message) => AdminAdCampaignMutationFailure::ErrorMessage(message.to_string()),
        None => AdminAdCampaignMutationFailure::NonError,
    }
}

/// expose only canonical end errors to the controller boundary
fn map_end_error<EffectError>(
    error: AdminAdCampaignServiceError<EffectError>,
) -> AdminAdCampaignMutationFailure {
    // retain exact policy messages without interpreting opaque adapter data
    match error.message() {
        Some(message) => AdminAdCampaignMutationFailure::ErrorMessage(message.to_string()),
        None => AdminAdCampaignMutationFailure::NonError,
    }
}
