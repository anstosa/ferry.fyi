use super::{
    WSF_VESSEL_STATIC_JSON_SHA256, WSF_VESSEL_STATIC_UPDATE_SHA256, WsfVesselStaticAuthority,
};

/// Pin the exact reviewed JSON and TypeScript override owner bytes.
#[test]
fn generated_catalog_pins_actual_source_bytes() {
    assert_eq!(
        WSF_VESSEL_STATIC_JSON_SHA256,
        "da97052c472a3e18699bbf6e1d44a7d4d711add14dad20d7cffcc2b97289def6"
    );
    assert_eq!(
        WSF_VESSEL_STATIC_UPDATE_SHA256,
        "73ef0d38c888eab1a731502d6f23f284f9582eec47ad750d4ec12de6f45c3be4"
    );
}

/// Match current source lookup while retaining unknown and absent as no override.
#[test]
fn wifi_lookup_matches_actual_catalog() {
    let authority = WsfVesselStaticAuthority::new();
    assert_eq!(authority.len(), 1);
    assert!(!authority.is_empty());
    assert_eq!(authority.ordered_vessel_ids().collect::<Vec<_>>(), ["74"]);
    assert_eq!(authority.wifi_override("74"), Some(true));
    assert_eq!(authority.wifi_override("074"), None);
    assert_eq!(authority.wifi_override("missing"), None);
}
