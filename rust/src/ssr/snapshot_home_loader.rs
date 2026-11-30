//! Effects and admission for Rust-owned home snapshots.

use super::{
    document_admission::PublicDocumentPlan,
    document_cache::HostProfile,
    document_cache_fill::EffectiveAdServingBinding,
    document_render::{DocumentLoad, LoadedPublicSnapshot, SnapshotLoad, SnapshotLoadFailure},
    route_match::ROUTES,
    snapshot_home::{
        HomeNotices, HomeSelectedAd, HomeSnapshotInput, HomeTerminalSummary, produce_home_snapshot,
    },
    snapshot_json::{AdCampaignCreative, scalars::MAX_JAVASCRIPT_DATE_MILLIS},
};

struct AdmittedHomeSnapshot<'a> {
    plan: &'a PublicDocumentPlan,
    creative: Option<&'a AdCampaignCreative>,
    fixed_clock_millis: i64,
}

/// Retain the public collection fields used by the canonical home loader.
pub struct HomeCollectionView<'a> {
    pub terminals: &'a [HomeTerminalSummary<'a>],
    pub notices: HomeNotices<'a>,
}

/// Distinguish invalid held collection values from an unavailable source read.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HomeCollectionIntegrityFailure;

/// Borrow source projections without requiring their storage to outlive the fill.
pub trait HomeCollectionRead {
    /// Use a temporary projection of the owned or shared source result.
    fn with_public_values<T>(
        &self,
        use_values: impl FnOnce(HomeCollectionView<'_>) -> T,
    ) -> Result<T, HomeCollectionIntegrityFailure>;
}

impl HomeCollectionRead for HomeCollectionView<'_> {
    /// Already projected data can be borrowed without rebuilding the collections.
    fn with_public_values<T>(
        &self,
        use_values: impl FnOnce(HomeCollectionView<'_>) -> T,
    ) -> Result<T, HomeCollectionIntegrityFailure> {
        Ok(use_values(HomeCollectionView {
            terminals: self.terminals,
            notices: self.notices,
        }))
    }
}

/// Preserve an unavailable public source without disclosing adapter diagnostics.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HomeSourceReadFailure;

/// Read only public home sources after the cache owner has selected authoritative ad state.
pub trait HomeSnapshotServices {
    type Collections: HomeCollectionRead;

    /// Initiate terminal and notice reads together with independent effect custody.
    fn read_home_collections(&self) -> Result<Self::Collections, HomeSourceReadFailure>;

    /// Resolve the public feature only after both collection reads succeed.
    fn read_home_leaderboards_enabled(&self) -> Result<bool, HomeSourceReadFailure>;
}

/// Build home from validated route/source ownership without looking up ads again.
pub fn load_home_route_snapshot<S: HomeSnapshotServices>(
    request: SnapshotLoad<'_>,
    selected_ad: Option<EffectiveAdServingBinding<'_, AdCampaignCreative>>,
    services: &S,
) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
    let selected = admit_home_snapshot(request, selected_ad)?;
    let collections = services
        .read_home_collections()
        .map_err(|_| SnapshotLoadFailure::Unavailable)?;
    let leaderboards_enabled = services
        .read_home_leaderboards_enabled()
        .map_err(|_| SnapshotLoadFailure::Unavailable)?;
    let plan = selected.plan;
    // the original source settles the feature read before final snapshot validation
    let snapshot = collections
        .with_public_values(|values| {
            produce_home_snapshot(
                plan.matched.route,
                plan.host,
                selected.fixed_clock_millis,
                HomeSnapshotInput {
                    ad: HomeSelectedAd {
                        placement_key: "home",
                        creative: selected.creative,
                    },
                    terminals: values.terminals,
                    leaderboards_enabled,
                    notices: values.notices,
                },
            )
        })
        .map_err(|_| SnapshotLoadFailure::Integrity)?;
    Ok(LoadedPublicSnapshot::from_validated(
        plan.matched.clone(),
        snapshot
            .map_err(|_| SnapshotLoadFailure::Integrity)?
            .into_validated_snapshot(),
    ))
}

/// Use only the home route and the authoritative serving state selected for this attempt.
fn admit_home_snapshot<'a>(
    request: SnapshotLoad<'a>,
    selected_ad: Option<EffectiveAdServingBinding<'a, AdCampaignCreative>>,
) -> Result<AdmittedHomeSnapshot<'a>, SnapshotLoadFailure> {
    // a different public route or neutral 404 never uses home effects
    let DocumentLoad::Public(plan) = request.selected else {
        return Err(SnapshotLoadFailure::Unavailable);
    };
    let matched = &plan.matched;
    // dispatch unsupported public routes without sampling home sources
    if matched.route.id != "home" {
        return Err(SnapshotLoadFailure::Unavailable);
    }
    let canonical = ROUTES.iter().find(|route| route.id == "home");
    // reject a malformed admitted plan before reaching any owned read adapter
    if plan.host != HostProfile::FerryFyi
        || Some(matched.route) != canonical
        || matched.canonical_path != "/"
        || matched.route_path != "/"
        || !matched.query.query_key().0.is_empty()
        || matched.params != Default::default()
        || matched.params_json != "{}"
        // the canonical loader formats the fixed clock as an ECMAScript Date before reads
        || request.rendered_at_ms > MAX_JAVASCRIPT_DATE_MILLIS as u64
    {
        return Err(SnapshotLoadFailure::Integrity);
    }
    // a selected null creative is mandatory state, not a missing serving decision
    let Some(ad) = selected_ad else {
        return Err(SnapshotLoadFailure::Integrity);
    };
    let route = &ad.canonical.route_identity;
    // the selected creative cannot belong to a different placement or route
    if plan.ad_placement_binding.as_ref() != Some(ad.canonical)
        || ad.canonical.placement_key != "home"
        || route.route_id != "home"
        || route.canonical_path != "/"
        || route.departure_terminal_id.is_some()
        || route.arrival_terminal_id.is_some()
        || ad
            .creative
            .is_some_and(|creative| creative.placement_key != "home")
    {
        return Err(SnapshotLoadFailure::Integrity);
    }
    let fixed_clock_millis =
        i64::try_from(request.rendered_at_ms).map_err(|_| SnapshotLoadFailure::Integrity)?;
    Ok(AdmittedHomeSnapshot {
        plan,
        creative: ad.creative,
        fixed_clock_millis,
    })
}
