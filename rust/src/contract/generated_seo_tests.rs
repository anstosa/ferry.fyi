#[path = "generated_seo.rs"]
pub mod generated_seo;

use std::collections::BTreeMap;

use generated_seo::*;

// prove canonical constants retain their literal values and ordering
#[test]
fn canonical_seo_constants_match_typescript() {
    assert_eq!(SEO_GENERATED_DATA_EXPORT_COUNT, 22);
    assert_eq!(SEO_APP_NAME, "Ferry FYI");
    assert_eq!(SEO_CONTENT_LAST_MODIFIED, "2026-12-03");
    assert_eq!(SEO_DESCRIPTION_FAILURE_LENGTH, 100.0);
    assert_eq!(SEO_DESCRIPTION_TARGET_MIN_LENGTH, 120.0);
    assert_eq!(SEO_DESCRIPTION_TARGET_MAX_LENGTH, 160.0);
    assert_eq!(SEO_DESCRIPTION_EDITORIAL_REVIEW_LENGTH, 180.0);
    assert!(SEO_DESCRIPTION_SHORT_RATIONALES.is_empty());
    assert!(SEO_DESCRIPTION_LONG_REVIEW_NOTES.is_empty());
    assert_eq!(SEO_ROUTE_VIEWS.first(), Some(&SeoView::Cameras));
    assert_eq!(SEO_ROUTE_VIEWS.last(), Some(&SeoView::Navigation));
    assert_eq!(SEO_INDEXABLE_ROUTE_VIEWS.len(), 5);
    assert!(!SEO_INDEXABLE_ROUTE_VIEWS.contains(&SeoView::Terminal));
    assert_eq!(SEO_INDEXABLE_PATHS.first(), Some(&"/"));
    assert_eq!(SEO_INDEXABLE_PATHS.last(), Some(&"/terms"));
}

// prove every canonical SeoView literal round-trips without normalization
#[test]
fn canonical_seo_view_wire_literals_are_exhaustive() {
    let cases = [
        (SeoView::Schedule, "schedule"),
        (SeoView::Cameras, "cameras"),
        (SeoView::Terminal, "terminal"),
        (SeoView::Map, "map"),
        (SeoView::Alerts, "alerts"),
        (SeoView::Subscribe, "subscribe"),
        (SeoView::Fare, "fare"),
        (SeoView::Navigation, "navigation"),
    ];
    // check both generated directions for every canonical union member
    for (value, wire) in cases {
        assert_eq!(value.as_str(), wire);
        assert_eq!(SeoView::from_wire(wire), Some(value));
    }
    assert_eq!(SeoView::from_wire("Schedule"), None);
    assert_eq!(SeoView::from_wire("unknown"), None);
}

// prove every canonical robots literal round-trips without normalization
#[test]
fn canonical_seo_robots_wire_literals_are_exhaustive() {
    let cases = [
        (SeoMetadataRobots::IndexFollow, "index,follow"),
        (SeoMetadataRobots::NoindexFollow, "noindex,follow"),
    ];
    // check both generated directions for every canonical union member
    for (value, wire) in cases {
        assert_eq!(value.as_str(), wire);
        assert_eq!(SeoMetadataRobots::from_wire(wire), Some(value));
    }
    assert_eq!(SeoMetadataRobots::from_wire("index, follow"), None);
    assert_eq!(SeoMetadataRobots::from_wire("unknown"), None);
}

// prove owned Rust shapes preserve required optional and recursive JSON domains
#[test]
fn canonical_seo_transport_shapes_are_constructible() {
    let json_values = [
        JsonValue::Boolean(true),
        JsonValue::Null,
        JsonValue::Number(1.5),
        JsonValue::String("value".to_owned()),
        JsonValue::Array(Vec::new()),
        JsonValue::Object(JsonObject::new()),
    ];
    let mut schema = JsonObject::new();
    schema.insert("values".to_owned(), JsonValue::Array(json_values.into()));
    let metadata = SeoMetadata {
        canonical_path: "/".to_owned(),
        description: SEO_DEFAULT_DESCRIPTION.to_owned(),
        robots: SeoMetadataRobots::IndexFollow,
        schema,
        title: SEO_DEFAULT_TITLE.to_owned(),
    };
    let profile = SeoProfile {
        base_url: Some(SEO_HOW_MANY_BOATS_BASE_URL.to_owned()),
        metadata: metadata.clone(),
    };
    assert_eq!(profile.metadata, metadata);
    assert_eq!(SEO_HOW_MANY_BOATS_HOST, "howmanyboats.today");
    assert_ne!(
        SeoMetadataRobots::IndexFollow,
        SeoMetadataRobots::NoindexFollow
    );
    assert_ne!(SeoView::Schedule, SeoView::Navigation);
}

// prove audit payloads retain mutable-result and readonly-input ownership mappings
#[test]
fn canonical_seo_audit_shapes_are_constructible() {
    let entry = SeoDescriptionAuditEntry {
        canonical_path: "/about".to_owned(),
        description: "description".to_owned(),
    };
    let result = SeoDescriptionAuditResult {
        reviewed_long_urls: Vec::new(),
        short_rationale_urls: Vec::new(),
        target_urls: vec![entry.canonical_path.clone()],
    };
    let reviews = SeoDescriptionAuditReviews {
        long_review_notes: Some(BTreeMap::new()),
        short_rationales: None,
    };
    let terminal = SeoTerminal {
        name: "Seattle".to_owned(),
        slug: "seattle".to_owned(),
    };
    assert_eq!(result.target_urls, ["/about"]);
    assert!(reviews.long_review_notes.is_some());
    assert_eq!(terminal.slug, "seattle");
}
