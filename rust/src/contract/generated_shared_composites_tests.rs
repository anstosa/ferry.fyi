use super::*;

/// Canonical literal values and compiler-resolved constant reexports remain exact.
#[test]
fn canonical_literal_values() {
    assert_eq!(BOARDING_CUTOFF_SECONDS, 180.0);
    assert_eq!(
        SAILING_DAY_BOUNDARY_HOUR,
        super::super::generated_shared_scalars::SAILING_DAY_BOUNDARY_HOUR
    );
    assert_eq!(
        SAILING_DAY_ZONE,
        super::super::generated_shared_scalars::SAILING_DAY_ZONE
    );
}

/// Cardinality is the only retained SEO mate attribute.
#[test]
fn semantic_cardinality_only() {
    let terminal = SeoRouteTerminal {
        terminal: super::super::generated_seo::SeoTerminal {
            name: "fixture-name".into(),
            slug: "fixture-slug".into(),
        },
        mates_count: 2,
    };
    assert_eq!(terminal.mates_count, 2);
    assert_eq!(terminal.terminal.slug, "fixture-slug");
}

/// Preserve distinct JSON primitive alternatives.
#[test]
fn json_scalar_domains() {
    assert_ne!(JsonScalar::Number(1.0), JsonScalar::String("1".into()));
    assert_ne!(JsonScalar::Null, JsonScalar::Boolean(false));
}
