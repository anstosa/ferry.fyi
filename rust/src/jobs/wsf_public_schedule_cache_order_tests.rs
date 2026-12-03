//! Exact source-order fixtures for the public schedule cache.

use super::*;
use crate::{
    contract::{Crossing, Vessel},
    jobs::wsf_schedule_pair_refresh::{
        WsfSchedulePairData, WsfSchedulePairSlot, WsfScheduleSlotVessel,
    },
};

/// Build one directed schedule with a hyphenated non-index cache key.
fn schedule(
    departure: &str,
    arrival: &str,
    revision: f64,
) -> WsfSchedulePairData<Crossing, Vessel> {
    WsfSchedulePairData {
        date: "2026-11-24".to_owned(),
        forecast_source_updated_at: None,
        key: format!("{departure}-{arrival}-2026-11-24"),
        mate_id: arrival.to_owned(),
        slots: vec![WsfSchedulePairSlot {
            allows_passengers: true,
            allows_vehicles: true,
            arrival_time: Some(200.0),
            cancellation_reason: None,
            crossing: None,
            has_passed: false,
            mate_id: arrival.to_owned(),
            time: 100.0,
            vessel: WsfScheduleSlotVessel::Fallback {
                abbreviation: "fixture".to_owned(),
                id: "0".to_owned(),
                name: "Fixture".to_owned(),
                speed: 0.0,
                tall_vehicle_capacity: 0.0,
                vehicle_capacity: 0.0,
                vessel_watch_url: String::new(),
            },
            vessel_position: None,
            wuid: format!("{departure}-{arrival}"),
        }],
        source_updated_at: revision,
        terminal_id: departure.to_owned(),
        valid_range: None,
    }
}

/// Return ordered schedule keys without exposing internal storage.
fn ordered_keys(cache: &WsfPublicScheduleCache) -> Vec<String> {
    cache
        .ordered_handles()
        .iter()
        .map(|schedule| schedule.snapshot().key.clone())
        .collect()
}

/// Retain first creation order and handle identity when an existing key is replaced.
#[test]
fn replacement_preserves_object_values_order_and_handle_identity() {
    let cache = WsfPublicScheduleCache::default();
    let first = cache.publish(schedule("7", "8", 10.0));
    let second = cache.publish(schedule("8", "7", 11.0));
    assert_eq!(ordered_keys(&cache), ["7-8-2026-11-24", "8-7-2026-11-24"]);

    let replacement = cache.publish(schedule("7", "8", 12.0));
    assert!(!replacement.was_created);
    assert!(first.schedule.same_object(&replacement.schedule));
    assert!(
        cache
            .get("7-8-2026-11-24")
            .expect("constant-time keyed lookup")
            .same_object(&first.schedule)
    );
    assert_eq!(
        replacement.schedule.snapshot().source_updated_at,
        Some(Some(12.0))
    );
    assert_eq!(ordered_keys(&cache), ["7-8-2026-11-24", "8-7-2026-11-24"]);
    assert!(
        cache.ordered_handles()[1].same_object(&second.schedule),
        "later source identity stays in its original position"
    );
}

/// Clear map and order together, then append reinserted keys in their new creation order.
#[test]
fn purge_clears_order_and_reinsertion_creates_new_handles() {
    let cache = WsfPublicScheduleCache::default();
    let first = cache.publish(schedule("7", "8", 10.0)).schedule;
    let second = cache.publish(schedule("8", "7", 11.0)).schedule;
    let retained_first = first.snapshot();

    cache.purge();
    assert!(cache.get("7-8-2026-11-24").is_none());
    assert!(cache.ordered_handles().is_empty());
    assert_eq!(retained_first.key, "7-8-2026-11-24");

    let reinserted_second = cache.publish(schedule("8", "7", 20.0)).schedule;
    let reinserted_first = cache.publish(schedule("7", "8", 21.0)).schedule;
    assert_eq!(ordered_keys(&cache), ["8-7-2026-11-24", "7-8-2026-11-24"]);
    assert!(!second.same_object(&reinserted_second));
    assert!(!first.same_object(&reinserted_first));
}

/// Emit the exact creation, replacement, purge, and reinsertion source-order observation.
#[test]
fn source_schedule_cache_order_trace() {
    let cache = WsfPublicScheduleCache::default();
    let first = cache.publish(schedule("16", "21", 10.0)).schedule;
    cache.publish(schedule("21", "16", 11.0));
    cache.publish(schedule("1", "10", 12.0));
    let created = ordered_keys(&cache);
    let replacement = cache.publish(schedule("16", "21", 13.0));
    let replaced = ordered_keys(&cache);
    let same_handle = first.same_object(&replacement.schedule) && !replacement.was_created;

    cache.purge();
    let purged = ordered_keys(&cache);
    cache.publish(schedule("1", "10", 20.0));
    let reinserted_first = cache.publish(schedule("16", "21", 21.0)).schedule;
    let reinserted = ordered_keys(&cache);
    let retained_key = first.snapshot().key.clone();
    let new_identity = !first.same_object(&reinserted_first);

    assert_eq!(
        created,
        ["16-21-2026-11-24", "21-16-2026-11-24", "1-10-2026-11-24",]
    );
    assert_eq!(created, replaced);
    assert!(same_handle);
    assert!(purged.is_empty());
    assert_eq!(reinserted, ["1-10-2026-11-24", "16-21-2026-11-24"]);
    assert_eq!(retained_key, "16-21-2026-11-24");
    assert_eq!(first.snapshot().source_updated_at, Some(Some(13.0)));
    assert_eq!(
        reinserted_first.snapshot().source_updated_at,
        Some(Some(21.0))
    );
    assert!(new_identity);
    // serialize the actual canonical ASCII fixture keys without inserting list spaces
    let key_array = |keys: &[String]| {
        let quoted = keys
            .iter()
            .map(|key| format!("{key:?}"))
            .collect::<Vec<_>>();
        format!("[{}]", quoted.join(","))
    };
    println!(
        "\nTRACE [\"schedule-cache-order\",[{},{},{},{},{},{}]]",
        key_array(&created),
        key_array(&replaced),
        same_handle,
        key_array(&purged),
        key_array(&reinserted),
        new_identity && first.snapshot().source_updated_at == Some(Some(13.0)),
    );
}
