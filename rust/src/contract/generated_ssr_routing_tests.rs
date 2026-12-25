use super::*;

/// preserve complete literal unions in source order.
#[test]
fn canonical_literal_unions_are_exact() {
    // check every generated literal union through its exact parser
    macro_rules! assert_round_trip {
        ($type:ty) => {{
            for value in <$type>::ALL {
                assert_eq!(<$type>::parse_exact(value.as_str()), Some(value));
            }
            assert_eq!(<$type>::parse_exact("__invalid__"), None);
        }};
    }
    assert_round_trip!(PublicSsrRouteKind);
    assert_round_trip!(PublicSsrRouteId);
    assert_round_trip!(PublicSsrQueryName);
    assert_round_trip!(PublicSsrSourceKey);
    assert_round_trip!(PublicSsrIndexabilityPolicy);
    assert_round_trip!(PublicSsrLoader);
    assert_round_trip!(PublicSsrPlaceholder);
    assert_round_trip!(PublicSsrRefresh);
    assert_round_trip!(PublicSsrView);
    assert_eq!(
        PublicSsrRouteKind::ALL.map(PublicSsrRouteKind::as_str),
        ["static", "dynamic", "private", "redirect", "not-found"]
    );
    assert_eq!(PublicSsrRouteId::ALL.len(), 42);
    assert_eq!(PublicSsrRouteId::ALL[0].as_str(), "home");
    assert_eq!(PublicSsrRouteId::ALL[41].as_str(), "unknown-public-path");
    assert_eq!(
        PublicSsrRouteId::parse_exact("ticket-email-erase"),
        Some(PublicSsrRouteId::TicketEmailErase)
    );
    assert_eq!(
        PublicSsrQueryName::ALL.map(PublicSsrQueryName::as_str),
        [
            "date",
            "fareMode",
            "fareVehicle",
            "fareAdults",
            "fareChildren",
            "fareSeniors",
            "fareDriver",
            "fareLength",
        ]
    );
    assert_eq!(PublicSsrSourceKey::ALL.len(), 17);
    assert_eq!(PublicSsrSourceKey::ALL[16].as_str(), "leaderboard");
}

/// preserve Partial record keys as separate optional strings.
#[test]
fn route_params_retain_typed_optional_keys() {
    let params = PublicSsrRouteParams {
        terminal_slug: Some("seattle".into()),
        mate_slug: None,
        terminal_id: Some("7".into()),
        vessel_id: None,
    };
    assert_eq!(params.terminal_slug.as_deref(), Some("seattle"));
    assert_eq!(params.terminal_id.as_deref(), Some("7"));
    assert_eq!(params.mate_slug, None);
    assert_eq!(params.vessel_id, None);
}

/// preserve required fields and optional keys without an opaque value carrier.
#[test]
fn route_definition_retains_requiredness() {
    let definition = PublicSsrRouteDefinition {
        allowed_query: Vec::new(),
        boundary_label: "fixture".into(),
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
    };
    assert_eq!(definition.id.as_str(), "about");
    assert_eq!(definition.path, "/about");
    assert_eq!(definition.browser_mount, None);
    assert_eq!(definition.redirect_to, None);
    assert_eq!(definition.view, None);
}
