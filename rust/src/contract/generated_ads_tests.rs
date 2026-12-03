//! Direct compile and data checks for isolated ad wire types.

#![forbid(unsafe_code)]

#[path = "generated_ads.rs"]
pub mod ads;

use ads::{AD_SLOT_IDS, AdCampaignReportTotals, AdExposure, AdReportShareCreated, AdSlotId};

/// Keep canonical slot order and exact case-sensitive wire parsing.
#[test]
fn ad_slots_come_from_the_typescript_tuple() {
    let strings: Vec<_> = AD_SLOT_IDS.iter().map(|slot| slot.as_str()).collect();
    assert_eq!(
        strings,
        [
            "home",
            "schedule",
            "navigation",
            "cameras",
            "terminal",
            "fare"
        ]
    );
    for slot in AD_SLOT_IDS {
        assert_eq!(AdSlotId::parse(slot.as_str()), Some(*slot));
    }
    assert_eq!(AdSlotId::parse("Schedule"), None);
}

/// Preserve atomic required-null replies and string metrics without narrowing.
#[test]
fn ad_shapes_preserve_nullability_and_large_counters() {
    let exposure = AdExposure {
        creative: None,
        expires_at: None,
        token: None,
    };
    assert!(exposure.creative.is_none() && exposure.token.is_none());
    let totals = AdCampaignReportTotals {
        click_count: "999999999999999999999999999999".into(),
        opportunity_count: "0".into(),
        served_count: "0".into(),
        viewable_count: "0".into(),
        click_through_rate: None,
        viewable_click_through_rate: None,
        viewability_rate: None,
    };
    assert_eq!(totals.click_count.len(), 30);
    assert_eq!(totals.click_through_rate, None);
    let share = AdReportShareCreated {
        campaign_id: "example".into(),
        created_at: "2026-11-23T20:00:00Z".into(),
        id: "private-fixture".into(),
        revoked_at: None,
        url: "https://example.invalid/report".into(),
    };
    assert!(share.revoked_at.is_none());
}
