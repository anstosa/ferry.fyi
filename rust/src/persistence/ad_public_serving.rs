//! Actual public cache-safe ad state without issuing a measurement token.

use crate::contract::generated_ads::AdCampaignCreative;
use crate::persistence::ad_exposure_issue::{
    AdExposureIssueError, AdExposureIssueOwner, AdExposureIssuePhase, as_creative, hex_sha256,
    serving_decision,
};
use crate::ssr::snapshot_scalars::push_json_string;

#[derive(Clone, Debug, PartialEq)]
pub struct PublicAdServingState {
    pub creative: Option<AdCampaignCreative>,
    pub fingerprint: String,
    pub placement_key: String,
}

/// Encode the exact source JSON.stringify array, preserving field order and nulls.
fn fingerprint_input(placement_key: &str, creative: Option<&AdCampaignCreative>) -> String {
    let mut bytes = Vec::new();
    bytes.push(b'[');
    push_json_string(&mut bytes, placement_key);
    let fields = [
        creative.map(|value| value.campaign_id.as_str()),
        creative.map(|value| value.advertiser_name.as_str()),
        creative.map(|value| value.headline.as_str()),
        creative.map(|value| value.body.as_str()),
        creative.map(|value| value.placement_key.as_str()),
        creative.map(|value| value.target_url.as_str()),
    ];
    // every optional creative field occupies its own array slot even without a campaign
    for field in fields {
        bytes.push(b',');
        match field {
            Some(value) => push_json_string(&mut bytes, value),
            None => bytes.extend_from_slice(b"null"),
        }
    }
    bytes.push(b']');
    String::from_utf8(bytes).expect("JSON scalar writer emits valid UTF-8")
}

/// Hash only the effective public serving decision over the source's exact field order.
pub fn public_ad_serving_fingerprint<O: AdExposureIssueOwner>(
    owner: &mut O,
    placement_key: &str,
    creative: Option<&AdCampaignCreative>,
) -> Result<String, AdExposureIssueError<O::Error>> {
    let input = fingerprint_input(placement_key, creative);
    owner
        .sha256(&input)
        .map(hex_sha256)
        .map_err(|source| AdExposureIssueError::Source {
            phase: AdExposureIssuePhase::Hash,
            source,
        })
}

/// Sample the source default Date before the environment gate.
pub async fn get_public_ad_serving_state<O: AdExposureIssueOwner>(
    owner: &mut O,
    placement_key: &str,
) -> Result<PublicAdServingState, AdExposureIssueError<O::Error>> {
    let now = owner.sample_default_now_millis();
    get_public_ad_serving_state_at(owner, placement_key, now).await
}

/// Resolve public creative state using exactly the same serving-decision owner as issuance.
pub async fn get_public_ad_serving_state_at<O: AdExposureIssueOwner>(
    owner: &mut O,
    placement_key: &str,
    now_ms: i64,
) -> Result<PublicAdServingState, AdExposureIssueError<O::Error>> {
    // literal false skips all serving reads but still hashes the empty decision
    let creative = if owner.measurement_enabled_value().as_deref() == Some("false") {
        None
    } else {
        let (campaign, servable) = serving_decision(owner, placement_key, now_ms).await?;
        campaign.as_ref().filter(|_| servable).map(as_creative)
    };
    let fingerprint = public_ad_serving_fingerprint(owner, placement_key, creative.as_ref())?;
    Ok(PublicAdServingState {
        creative,
        fingerprint,
        placement_key: placement_key.to_owned(),
    })
}

/// Read cache-safe content for SSR without allocating any measurement token.
pub async fn get_servable_ad_creative<O: AdExposureIssueOwner>(
    owner: &mut O,
    placement_key: &str,
) -> Result<Option<AdCampaignCreative>, AdExposureIssueError<O::Error>> {
    Ok(get_public_ad_serving_state(owner, placement_key)
        .await?
        .creative)
}

#[cfg(test)]
#[path = "ad_public_serving_tests.rs"]
mod tests;
