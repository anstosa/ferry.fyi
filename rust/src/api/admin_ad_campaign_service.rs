//! transaction-scoped owner ad campaign state transitions

extern crate alloc;

use alloc::string::String;
use core::future::Future;

use crate::contract::generated_ads::AdCampaign;

/// database projection needed to preserve end-campaign behavior
#[derive(Clone, Debug, PartialEq)]
pub struct StoredAdminAdCampaign {
    pub campaign: AdCampaign,
    pub ended_early_at_epoch_millis: Option<i64>,
    pub ends_at_epoch_millis: i64,
}

/// exact source-defined errors plus an opaque adapter failure
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AdminAdCampaignServiceError<EffectError> {
    Effect(EffectError),
    CampaignNotFound,
    CouldNotEndCampaign,
}

impl<EffectError> AdminAdCampaignServiceError<EffectError> {
    /// expose only the two intentional service messages
    pub const fn message(&self) -> Option<&'static str> {
        match self {
            Self::CampaignNotFound => Some("Ad campaign not found"),
            Self::CouldNotEndCampaign => Some("Could not end ad campaign"),
            Self::Effect(_) => None,
        }
    }
}

/// campaign reads and locks confined to one adapter-owned transaction
pub trait AdminAdCampaignEndTransaction {
    type Error: Send;

    /// read the route-selected campaign before locking its placement
    fn find_campaign<'effect>(
        &'effect mut self,
        campaign_id: &'effect str,
    ) -> impl Future<Output = Result<Option<StoredAdminAdCampaign>, Self::Error>> + Send + 'effect;

    /// serialize ending against scheduling through the placement row
    fn lock_placement_for_update<'effect>(
        &'effect mut self,
        placement_key: &'effect str,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'effect;

    /// reload the campaign under its update lock after the placement lock
    fn reload_campaign_for_update<'effect>(
        &'effect mut self,
        campaign_id: &'effect str,
    ) -> impl Future<Output = Result<StoredAdminAdCampaign, Self::Error>> + Send + 'effect;

    /// sample the transaction database clock only for a campaign not already ended
    fn database_now_epoch_millis(
        &mut self,
    ) -> impl Future<Output = Result<Option<i64>, Self::Error>> + Send;

    /// persist the bounded timestamp and return its canonical ISO serialization
    fn update_ended_early_at<'effect>(
        &'effect mut self,
        campaign_id: &'effect str,
        ended_early_at_epoch_millis: i64,
    ) -> impl Future<Output = Result<String, Self::Error>> + Send + 'effect;
}

/// transaction lifecycle retained outside the campaign domain
pub trait AdminAdCampaignServiceEffects {
    type Error: Send;
    type Transaction: AdminAdCampaignEndTransaction<Error = Self::Error> + Send;

    /// begin one transaction whose drop path rolls back unless committed
    fn begin_transaction(
        &mut self,
    ) -> impl Future<Output = Result<Self::Transaction, Self::Error>> + Send;

    /// commit a successfully completed end-campaign transition
    fn commit_transaction(
        &mut self,
        transaction: Self::Transaction,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;
}

/// end one campaign with the source lock order and idempotent timestamp behavior
pub async fn end_admin_ad_campaign<E: AdminAdCampaignServiceEffects>(
    campaign_id: &str,
    now_override_epoch_millis: Option<i64>,
    effects: &mut E,
) -> Result<AdCampaign, AdminAdCampaignServiceError<E::Error>> {
    let mut transaction = effects
        .begin_transaction()
        .await
        .map_err(AdminAdCampaignServiceError::Effect)?;
    let initial = transaction
        .find_campaign(campaign_id)
        .await
        .map_err(AdminAdCampaignServiceError::Effect)?;
    // match the explicit missing-campaign failure before either update lock
    let Some(initial) = initial else {
        return Err(AdminAdCampaignServiceError::CampaignNotFound);
    };
    transaction
        .lock_placement_for_update(&initial.campaign.placement_key)
        .await
        .map_err(AdminAdCampaignServiceError::Effect)?;
    let mut current = transaction
        .reload_campaign_for_update(campaign_id)
        .await
        .map_err(AdminAdCampaignServiceError::Effect)?;
    // preserve the first end timestamp across repeated owner requests
    if current.ended_early_at_epoch_millis.is_none() {
        let requested_end = match now_override_epoch_millis {
            Some(now) => now,
            None => transaction
                .database_now_epoch_millis()
                .await
                .map_err(AdminAdCampaignServiceError::Effect)?
                .ok_or(AdminAdCampaignServiceError::CouldNotEndCampaign)?,
        };
        // never move the effective end beyond the scheduled campaign end
        let ended_early_at = requested_end.min(current.ends_at_epoch_millis);
        let ended_early_at_iso = transaction
            .update_ended_early_at(campaign_id, ended_early_at)
            .await
            .map_err(AdminAdCampaignServiceError::Effect)?;
        current.ended_early_at_epoch_millis = Some(ended_early_at);
        current.campaign.ended_early_at = Some(ended_early_at_iso);
    }
    effects
        .commit_transaction(transaction)
        .await
        .map_err(AdminAdCampaignServiceError::Effect)?;
    Ok(current.campaign)
}
