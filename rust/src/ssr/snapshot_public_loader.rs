//! Select the implemented Rust snapshot owner without delegating assembly to Node.

use super::{
    document_cache_fill::EffectiveAdServingBinding,
    document_render::{DocumentLoad, LoadedPublicSnapshot, SnapshotLoad, SnapshotLoadFailure},
    snapshot_fixed_loader::load_fixed_route_snapshot,
    snapshot_fixed_routes::FixedEditorial,
    snapshot_identity::RouteKind,
    snapshot_json::AdCampaignCreative,
};

/// Route one admitted snapshot to its sole Rust producer and never read other sources.
pub fn load_public_snapshot<'request, 'ad>(
    request: SnapshotLoad<'request>,
    selected_ad: Option<EffectiveAdServingBinding<'ad, AdCampaignCreative>>,
    editorial: FixedEditorial<'_>,
    load_home: impl FnOnce(
        SnapshotLoad<'request>,
        Option<EffectiveAdServingBinding<'ad, AdCampaignCreative>>,
    ) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure>,
    load_today: impl FnOnce(SnapshotLoad<'request>) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure>,
) -> Result<LoadedPublicSnapshot, SnapshotLoadFailure> {
    match request.selected {
        DocumentLoad::Public(plan) if plan.matched.route.id == "home" => {
            load_home(request, selected_ad)
        }
        // all other implemented owners are explicitly independent of ad serving state
        _ if selected_ad.is_some() => Err(SnapshotLoadFailure::Integrity),
        DocumentLoad::Public(plan) if plan.matched.route.id == "today" => load_today(request),
        DocumentLoad::NotFound(_) => load_fixed_route_snapshot(request, None),
        DocumentLoad::Public(plan) if plan.matched.route.kind == RouteKind::Static => {
            load_fixed_route_snapshot(request, Some(editorial))
        }
        _ => Err(SnapshotLoadFailure::Unavailable),
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        canonical_resolver::{CanonicalAdPlacementBinding, CanonicalAdRouteIdentity},
        document_admission::PublicDocumentPlan,
        document_cache::HostProfile,
        route_match::{ParsedPublicUrl, match_public_ssr_route},
    };
    use super::*;
    use std::cell::Cell;

    const EDITORIAL: FixedEditorial<'static> = FixedEditorial {
        content_revision: "fixture-revision",
        published_at: None,
        version: "fixture-release",
    };

    /// Construct admission-shaped request metadata from the actual route policy.
    fn selected(path: &str) -> PublicDocumentPlan {
        PublicDocumentPlan {
            ad_placement_binding: None,
            host: HostProfile::FerryFyi,
            matched: match_public_ssr_route(
                ParsedPublicUrl {
                    hostname: "ferry.fyi",
                    pathname: path,
                    raw_search: "",
                },
                None,
            )
            .unwrap(),
        }
    }

    /// Prove fixed, unsupported and dynamic routes enter only their own producer.
    #[test]
    fn public_snapshot_owner_is_selected_once() {
        // include an unsupported dynamic route to rule out an implicit secondary producer
        for (path, expected) in [("/", 1), ("/today", 2), ("/about", 0), ("/leaderboards", 0)] {
            let owner = Cell::new(0);
            let plan = selected(path);
            let url = format!("https://ferry.fyi{path}");
            let result = load_public_snapshot(
                SnapshotLoad {
                    selected: DocumentLoad::Public(&plan),
                    canonical_url: &url,
                    rendered_at_ms: 1_775_000_000_000,
                },
                None,
                EDITORIAL,
                |_, _| {
                    assert_eq!(owner.replace(1), 0);
                    Err(SnapshotLoadFailure::Unavailable)
                },
                |_| {
                    assert_eq!(owner.replace(2), 0);
                    Err(SnapshotLoadFailure::Unavailable)
                },
            );
            assert_eq!(owner.get(), expected);
            assert_eq!(result.is_ok(), path == "/about");
        }
    }

    /// A detached ad result must be refused before any non-ad producer executes.
    #[test]
    fn today_refuses_unrelated_selected_ad_before_sources() {
        let plan = selected("/today");
        let canonical = CanonicalAdPlacementBinding {
            placement_key: "home".into(),
            route_identity: CanonicalAdRouteIdentity {
                arrival_terminal_id: None,
                canonical_path: "/".into(),
                departure_terminal_id: None,
                route_id: "home",
            },
        };
        let binding = EffectiveAdServingBinding {
            canonical: &canonical,
            creative: None,
            fingerprint: "fixture-ad",
        };
        let result = load_public_snapshot(
            SnapshotLoad {
                selected: DocumentLoad::Public(&plan),
                canonical_url: "https://ferry.fyi/today",
                rendered_at_ms: 1_775_000_000_000,
            },
            Some(binding),
            EDITORIAL,
            |_, _| panic!("unexpected home read"),
            |_| panic!("unexpected Today read"),
        );
        assert!(matches!(result, Err(SnapshotLoadFailure::Integrity)));
    }
}
