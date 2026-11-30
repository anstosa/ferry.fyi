use std::rc::Rc;

use crate::{
    api::{
        public_content_read::{
            PublicAnnouncement, PublicContent, PublicCrawlerAccess, PublicCrawlerPolicy,
            PublicMaintenance,
        },
        public_schedule_service::{PublicSchedulePayload, PublicScheduleServiceResult},
    },
    contract,
    jobs::{
        forecast_live_crossing::{ForecastLiveCrossing, LiveCrossingValue},
        wsf_public_schedule_record::{WsfPublicScheduleRecord, WsfPublicScheduleSlot},
        wsf_schedule_pair_refresh::WsfScheduleSlotVessel,
    },
};

use super::*;

/// Construct one valid live schedule with only map-irrelevant optional children absent.
fn schedule(date: &str, crossing: Option<ForecastLiveCrossing>) -> WsfPublicScheduleRecord {
    WsfPublicScheduleRecord {
        date: date.to_owned(),
        key: format!("17-11-{date}"),
        mate_id: "11".to_owned(),
        terminal_id: "17".to_owned(),
        slots: vec![WsfPublicScheduleSlot {
            allows_passengers: true,
            allows_vehicles: true,
            arrival_time: None,
            cancellation_reason: None,
            crossing,
            estimate: None,
            estimate_capacity: None,
            has_passed: false,
            mate_id: "11".to_owned(),
            time: 1_800_000_000.0,
            vessel: WsfScheduleSlotVessel::Fallback {
                abbreviation: "WAL".to_owned(),
                id: "999".to_owned(),
                name: "Fallback vessel".to_owned(),
                speed: 12.0,
                tall_vehicle_capacity: 7.0,
                vehicle_capacity: 88.0,
                vessel_watch_url: "https://ferry.fyi/vessels/999".to_owned(),
            },
            vessel_position: None,
            tide: None,
            weather: None,
            wuid: "Fri-12-00".to_owned(),
        }],
        source_updated_at: Some(Some(1_800_000_050.0)),
        forecast_source_updated_at: None,
        valid_range: None,
    }
}

/// Construct one actual raw crossing with one deliberately missing required value.
fn malformed_crossing() -> ForecastLiveCrossing {
    ForecastLiveCrossing {
        arrival_id: "11".to_owned(),
        capacity_report_updated_at: None,
        departure_delta: None,
        departure_id: "17".to_owned(),
        departure_time: 1_800_000_000.0,
        drive_up_capacity: LiveCrossingValue::Value(80.0),
        has_drive_up: LiveCrossingValue::Missing,
        has_reservations: LiveCrossingValue::Value(false),
        is_cancelled: LiveCrossingValue::Value(false),
        reservable_capacity: LiveCrossingValue::Null,
        total_capacity: LiveCrossingValue::Value(88.0),
        vessel_id: None,
        vessel_name: None,
    }
}

/// Construct the actual public-content owner with observable notice order.
fn public_content() -> PublicContent {
    PublicContent {
        announcements: vec![
            PublicAnnouncement {
                body: "First body".to_owned(),
                id: "first".to_owned(),
                title: "First".to_owned(),
            },
            PublicAnnouncement {
                body: "Second body".to_owned(),
                id: "second".to_owned(),
                title: "Second".to_owned(),
            },
        ],
        crawler_policy: PublicCrawlerPolicy {
            ai_crawlers: PublicCrawlerAccess::Allow,
            disallow_paths: Vec::new(),
        },
        leaderboard_indexing_enabled: true,
        leaderboard_sharing_enabled: true,
        maintenance: PublicMaintenance {
            enabled: true,
            message: "Maintenance".to_owned(),
        },
    }
}

/// Borrow both actual schedules, ordered notices, and the exact WSF value together.
#[test]
fn borrows_complete_actual_group_without_escaping_adapter_storage() {
    let group = ActualDirectionalScheduleGroup {
        current: PublicScheduleServiceResult::Available {
            schedule: PublicSchedulePayload::Live(Rc::new(schedule("2027-01-15", None))),
            timestamp: 1_800_000_100.0,
        },
        next: PublicScheduleServiceResult::Available {
            schedule: PublicSchedulePayload::Live(Rc::new(schedule("2027-01-16", None))),
            timestamp: 1_800_000_101.0,
        },
        notices: public_content(),
        wsf: contract::WsfStatus {
            core_ready: Some(true),
            offline: false,
            warming: Some(false),
        },
    };
    group.with_values(|values| {
        let DirectionalScheduleRead::Available(Ok(current)) = values.current else {
            panic!("current available projection");
        };
        let DirectionalScheduleRead::Available(Ok(next)) = values.next else {
            panic!("next available projection");
        };
        assert_eq!(current.schedule.date, "2027-01-15");
        assert_eq!(next.schedule.date, "2027-01-16");
        assert_eq!(values.notices.announcements[0].id, "first");
        assert_eq!(values.notices.announcements[1].id, "second");
        assert!(values.notices.maintenance_enabled);
        assert_eq!(values.wsf.core_ready, Some(true));
    });
}

/// Passive statuses remain distinct after all settled companion values are retained.
#[test]
fn preserves_passive_statuses_and_actual_companions() {
    let group = ActualDirectionalScheduleGroup {
        current: PublicScheduleServiceResult::NotFound,
        next: PublicScheduleServiceResult::Refreshing,
        notices: public_content(),
        wsf: contract::WsfStatus {
            core_ready: None,
            offline: true,
            warming: Some(true),
        },
    };
    group.with_values(|values| {
        assert_eq!(values.current, DirectionalScheduleRead::NotFound);
        assert_eq!(values.next, DirectionalScheduleRead::Refreshing);
        assert_eq!(values.notices.announcements.len(), 2);
        assert!(values.wsf.offline);
    });
}

/// Malformed available data remains typed after notices and WSF have settled successfully.
#[test]
fn defers_exact_malformed_available_gap_without_marking_source_unavailable() {
    let group = ActualDirectionalScheduleGroup {
        current: PublicScheduleServiceResult::Available {
            schedule: PublicSchedulePayload::Live(Rc::new(schedule(
                "2027-01-15",
                Some(malformed_crossing()),
            ))),
            timestamp: 1_800_000_100.0,
        },
        next: PublicScheduleServiceResult::Warming,
        notices: public_content(),
        wsf: contract::WsfStatus {
            core_ready: Some(false),
            offline: false,
            warming: Some(true),
        },
    };
    group.with_values(|values| {
        let DirectionalScheduleRead::Available(Err(invalid)) = values.current else {
            panic!("typed malformed available result");
        };
        assert_eq!(
            invalid,
            DirectionalScheduleMalformedAvailable {
                field: DirectionalScheduleMalformedField::CrossingHasDriveUp,
                slot_index: 0,
                state: DirectionalScheduleMalformedState::Missing,
            }
        );
        assert_eq!(values.next, DirectionalScheduleRead::Warming);
        assert_eq!(values.notices.maintenance_message, "Maintenance");
        assert_eq!(values.wsf.warming, Some(true));
    });
}
