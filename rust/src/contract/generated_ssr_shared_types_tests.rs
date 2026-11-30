use super::super::generated_ssr_routing::{
    PublicSsrIndexabilityPolicy, PublicSsrLoader, PublicSsrPlaceholder, PublicSsrRefresh,
    PublicSsrRouteKind,
};
use super::*;

/// preserve ad route nullability and canonical route identity typing.
#[test]
fn ad_route_identity_is_typed() {
    let identity = PublicSsrAdRouteIdentity {
        arrival_terminal_id: None,
        canonical_path: "/".into(),
        departure_terminal_id: None,
        route_id: PublicSsrRouteId::Home,
    };
    let binding = PublicSsrAdPlacementBinding {
        placement_key: "home".into(),
        route_identity: identity,
    };
    assert_eq!(binding.placement_key, "home");
    assert_eq!(binding.route_identity.route_id.as_str(), "home");
    assert_eq!(binding.route_identity.arrival_terminal_id, None);
}

/// preserve flattened serving fields and the generated ad creative dependency.
#[test]
fn ad_serving_binding_reuses_generated_creative() {
    let creative = AdCampaignCreative {
        advertiser_name: "Ferry FYI".into(),
        body: "body".into(),
        campaign_id: "campaign".into(),
        headline: "headline".into(),
        placement_key: "home".into(),
        target_url: "https://ferry.fyi".into(),
    };
    let serving = PublicSsrAdServingBinding {
        placement_key: "home".into(),
        route_identity: PublicSsrAdRouteIdentity {
            arrival_terminal_id: None,
            canonical_path: "/".into(),
            departure_terminal_id: None,
            route_id: PublicSsrRouteId::Home,
        },
        creative: Some(creative),
        fingerprint: "fingerprint".into(),
    };
    assert_eq!(
        serving
            .creative
            .as_ref()
            .map(|value| value.campaign_id.as_str()),
        Some("campaign")
    );
}

/// preserve normalized rejected values and arbitrary string-keyed values.
#[test]
fn normalized_query_is_typed() {
    let mut values = BTreeMap::new();
    values.insert("date".into(), "2026-11-27".into());
    let query = NormalizedPublicQuery {
        rejected: vec!["fareLength".into()],
        values,
    };
    assert_eq!(query.rejected, ["fareLength"]);
    assert_eq!(
        query.values.get("date").map(String::as_str),
        Some("2026-11-27")
    );
}

/// preserve exact public host profile literals.
#[test]
fn host_profiles_are_exact() {
    assert_eq!(PublicSsrHostProfile::FerryFyi.as_str(), "ferry.fyi");
    assert_eq!(
        PublicSsrHostProfile::HowmanyboatsToday.as_str(),
        "howmanyboats.today"
    );
}

/// preserve the complete canonical route-match data boundary.
#[test]
fn route_match_reuses_generated_routing_types() {
    let route_match = PublicSsrRouteMatch {
        canonical_path: "/about".into(),
        route_path: "/about".into(),
        params: PublicSsrRouteParams::default(),
        query: NormalizedPublicQuery {
            rejected: Vec::new(),
            values: BTreeMap::new(),
        },
        route: PublicSsrRouteDefinition {
            allowed_query: Vec::new(),
            boundary_label: "about".into(),
            browser_mount: None,
            id: PublicSsrRouteId::About,
            indexability_policy: PublicSsrIndexabilityPolicy::Seo,
            kind: PublicSsrRouteKind::Static,
            loader: PublicSsrLoader::None,
            path: "/about".into(),
            placeholder: PublicSsrPlaceholder::None,
            refresh: PublicSsrRefresh::None,
            required_sources: Vec::new(),
            redirect_to: None,
            view: None,
        },
    };
    assert_eq!(route_match.canonical_path, "/about");
    assert_eq!(route_match.route.id.as_str(), "about");
}
