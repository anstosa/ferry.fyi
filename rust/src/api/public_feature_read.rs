//! Actual anonymous feature reads shared by the API and held SSR source owners.

use crate::contract::WsfStatus;

use super::{
    public_content_read::{StartedPublicRead, join_started_reads},
    public_features::{
        FeatureFlagReadRequest, FeatureFlagRow, PUBLIC_FEATURE_READS, PublicFeatureFlagRows,
        PublicFeatureFlags, PublicFeatureReadOutcome, PublicFeaturesResponse,
        handle_get_public_features,
    },
};

/// Admit only ordinary public flag reads; this port cannot perform subject lookups.
pub trait PublicFeatureReadEffects {
    type Error;
    type Read: StartedPublicRead<Output = FeatureFlagRow, Error = Self::Error>;

    /// Start the exact find-or-create operation under independently retained custody.
    fn start_public_flag(&mut self, request: FeatureFlagReadRequest) -> Self::Read;
}

/// Resolve the single public leaderboard flag used by SSR and discovery.
pub async fn read_public_leaderboards_enabled<E: PublicFeatureReadEffects>(
    effects: &mut E,
) -> Result<bool, E::Error> {
    let row = effects
        .start_public_flag(PUBLIC_FEATURE_READS[0])
        .settle()
        .await?;
    Ok(row.publicly_enabled())
}

/// Resolve the independent automatic gate only after its parent admits it.
pub async fn read_public_automatic_checkins_enabled<E: PublicFeatureReadEffects>(
    effects: &mut E,
) -> Result<bool, E::Error> {
    // the source standalone automatic decision short-circuits on a disabled parent
    if !read_public_leaderboards_enabled(effects).await? {
        return Ok(false);
    }
    let automatic = effects
        .start_public_flag(PUBLIC_FEATURE_READS[1])
        .settle()
        .await?;
    Ok(automatic.publicly_enabled())
}

/// Start both public flag reads before observing either result, as the API source does.
pub async fn read_public_feature_rows<E: PublicFeatureReadEffects>(
    effects: &mut E,
) -> Result<PublicFeatureFlagRows, E::Error> {
    let manual = effects.start_public_flag(PUBLIC_FEATURE_READS[0]);
    let automatic = effects.start_public_flag(PUBLIC_FEATURE_READS[1]);
    let (leaderboards, automatic_leaderboard_checkins) =
        join_started_reads(manual.settle(), automatic.settle()).await?;
    Ok(PublicFeatureFlagRows {
        automatic_leaderboard_checkins,
        leaderboards,
    })
}

/// Apply the existing anonymous parent/kill-switch policy after both reads settle.
pub async fn read_public_feature_flags<E: PublicFeatureReadEffects>(
    effects: &mut E,
) -> Result<PublicFeatureFlags, E::Error> {
    Ok(PublicFeatureFlags::from_rows(
        read_public_feature_rows(effects).await?,
    ))
}

/// Run the real API decision using actual reads and sample WSF status only at response time.
pub async fn respond_public_features<E: PublicFeatureReadEffects>(
    effects: &mut E,
    status: impl FnOnce() -> WsfStatus,
) -> PublicFeaturesResponse {
    let outcome = match read_public_feature_rows(effects).await {
        Ok(rows) => PublicFeatureReadOutcome::Rows(rows),
        Err(_) => PublicFeatureReadOutcome::Failed,
    };
    handle_get_public_features(outcome, status())
}
