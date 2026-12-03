#[path = "generated_alert_subscriptions.rs"]
pub mod generated_alert_subscriptions;

use std::collections::HashSet;

use generated_alert_subscriptions::*;

/// Verify every generated registry row and computed ID retain canonical order.
#[test]
fn preserves_channel_registry_and_computed_id_order() {
    assert_eq!(ALERT_SUBSCRIPTION_CHANNELS.len(), 5);
    assert_eq!(ALERT_SUBSCRIPTION_CHANNEL_IDS.len(), 5);
    assert_eq!(ALERT_SUBSCRIPTION_CHANNELS[0].id.as_str(), "delays");
    assert_eq!(ALERT_SUBSCRIPTION_CHANNELS[0].label, "Delays");
    assert_eq!(ALERT_SUBSCRIPTION_CHANNELS[4].id.as_str(), "service-alerts");
    assert_eq!(ALERT_SUBSCRIPTION_CHANNELS[4].label, "Service alerts");
    assert_eq!(
        ALERT_SUBSCRIPTION_CHANNELS[2].description,
        "Boarding, departure, disembark, and arrival alerts for one sailing."
    );
    assert_eq!(
        ALERT_SUBSCRIPTION_CHANNEL_IDS,
        ALERT_SUBSCRIPTION_CHANNELS.map(|option| option.id)
    );
}

/// Verify channel parsing, spelling, and labels round-trip without widening.
#[test]
fn preserves_closed_channel_union_round_trips() {
    let mut identities = HashSet::new();
    // inspect each generated identity once
    for channel in ALERT_SUBSCRIPTION_CHANNEL_IDS {
        assert!(identities.insert(channel.as_str()));
        assert_eq!(
            AlertSubscriptionChannel::from_wire(channel.as_str()),
            Some(channel)
        );
        assert!(!channel.label().is_empty());
    }
    assert_eq!(identities.len(), 5);
    assert_eq!(AlertSubscriptionChannel::from_wire("Delays"), None);
    assert_eq!(AlertSubscriptionChannel::from_wire("unknown"), None);
}

/// Verify the three day partitions and one-time subset preserve source values.
#[test]
fn preserves_day_partitions_and_one_time_subset() {
    assert_eq!(WEEKDAY_DAYS, [1.0, 2.0, 3.0, 4.0, 5.0]);
    assert_eq!(WEEKEND_DAYS, [6.0, 7.0]);
    assert_eq!(EVERY_DAY_DAYS, [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0]);
    assert_eq!(
        ONE_TIME_SAILING_ALERT_CHANNELS,
        [
            AlertSubscriptionChannel::Delays,
            AlertSubscriptionChannel::Cancellations,
            AlertSubscriptionChannel::SailingUpdates,
        ]
    );
}

/// Verify generated hashes remain complete lowercase SHA-256 values.
#[test]
fn preserves_complete_source_and_schema_hashes() {
    // validate every emitted digest uniformly
    for hash in [
        ALERT_SUBSCRIPTIONS_SOURCE_SHA256,
        ALERT_SUBSCRIPTIONS_USER_SOURCE_SHA256,
        ALERT_SUBSCRIPTIONS_SCHEMA_SHA256,
    ] {
        assert_eq!(hash.len(), 64);
        assert!(hash.bytes().all(|byte| byte.is_ascii_hexdigit()));
        assert_eq!(hash, hash.to_ascii_lowercase());
    }
}
