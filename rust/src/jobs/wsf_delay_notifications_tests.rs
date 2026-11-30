use std::{
    future::{Future, ready},
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    contract::{
        Crossing, GpsDelayConfidence, GpsDelayDetails, GpsDelayDetailsSource, GpsDelaySignals,
        Vessel, VesselInfo,
    },
    jobs::{
        push_queue_submit::PushSendResult,
        wsf_notification_dispatch::{
            WsfCompletedOneTimeSailing, WsfNotificationChannel, WsfNotificationRecipientQuery,
        },
        wsf_public_schedule_cache::WsfPublicScheduleCache,
        wsf_schedule_pair_refresh::{
            WsfSchedulePairData, WsfSchedulePairSlot, WsfScheduleSlotVessel,
        },
    },
};

#[derive(Clone, Debug, PartialEq)]
enum Call {
    Now,
    Service(u64),
    NotificationNow,
    Query {
        channel: WsfNotificationChannel,
        data: WsfNotificationData,
        departure_terminal_id: String,
        departure_times: Vec<f64>,
        one_time_only: bool,
        terminal_ids: Vec<String>,
    },
    Push(String),
    Cleanup,
}

struct Effects {
    calls: Vec<Call>,
    fail_message: Option<String>,
    fail_service: bool,
    messages: Vec<String>,
    missing_terminal: Option<String>,
    now_millis: i64,
    now_seconds: f64,
}

impl Default for Effects {
    /// Construct deterministic source clocks and an empty recipient result.
    fn default() -> Self {
        Self {
            calls: Vec::new(),
            fail_message: None,
            fail_service: false,
            messages: Vec::new(),
            missing_terminal: None,
            now_millis: 1_800_000_999_000,
            now_seconds: 1_800_000_000.0,
        }
    }
}

impl WsfCapacityProjectedTimingClock for Effects {
    type Error = &'static str;
    type PacificServiceDate = u8;

    /// Record one live timing observation.
    fn local_now_seconds(&mut self) -> f64 {
        self.calls.push(Call::Now);
        self.now_seconds
    }

    /// Keep every fixture on one service day unless failure is requested.
    fn pacific_service_date(
        &mut self,
        epoch_seconds: f64,
    ) -> Result<Self::PacificServiceDate, Self::Error> {
        self.calls.push(Call::Service(epoch_seconds.to_bits()));
        // preserve a typed projection rejection for the error fixture
        if self.fail_service {
            return Err("service date unavailable");
        }
        Ok(1)
    }
}

impl WsfDelayNotificationDirectory for Effects {
    /// Resolve only the two canonical terminals used by formatting fixtures.
    fn delay_notification_terminal(
        &self,
        terminal_id: &str,
    ) -> Option<WsfDelayNotificationTerminal> {
        // preserve a missing terminal lookup without manufacturing display data
        if self.missing_terminal.as_deref() == Some(terminal_id) {
            return None;
        }
        // retain missing lookup behavior for every other identifier
        match terminal_id {
            "14" => Some(WsfDelayNotificationTerminal {
                name: "Mukilteo".to_owned(),
                slug: "mukilteo".to_owned(),
            }),
            "5" => Some(WsfDelayNotificationTerminal {
                name: "Clinton".to_owned(),
                slug: "clinton".to_owned(),
            }),
            _ => None,
        }
    }

    /// Return the configured URL without a trailing-slash rewrite.
    fn delay_notification_base_url(&self) -> &str {
        "https://ferry.test"
    }
}

impl WsfNotificationDispatchPort for Effects {
    type Error = &'static str;
    type Message = String;

    /// Copy one borrowed query before returning source-ordered messages.
    fn query_recipients(
        &mut self,
        query: WsfNotificationRecipientQuery<'_>,
    ) -> impl Future<Output = Result<Vec<Self::Message>, Self::Error>> + '_ {
        self.calls.push(Call::Query {
            channel: query.channel,
            data: query.data.clone(),
            departure_terminal_id: query.departure_terminal_id.to_owned(),
            departure_times: query.departure_times.to_vec(),
            one_time_only: query.one_time_only,
            terminal_ids: query.terminal_ids.to_vec(),
        });
        ready(Ok(std::mem::take(&mut self.messages)))
    }

    /// Record the shared final-policy queue order.
    fn submit_push(
        &mut self,
        message: Self::Message,
    ) -> impl Future<Output = Result<PushSendResult, Self::Error>> + '_ {
        self.calls.push(Call::Push(message.clone()));
        // fail only the selected synthetic message after recording its attempt
        if self.fail_message.as_ref() == Some(&message) {
            return ready(Err("push failure"));
        }
        ready(Ok(PushSendResult::AcceptedByProvider))
    }

    /// Reject unexpected lifecycle cleanup use by recording it.
    fn remove_completed_one_time_sailing(
        &mut self,
        _completed: &WsfCompletedOneTimeSailing,
    ) -> impl Future<Output = Result<(), Self::Error>> + '_ {
        self.calls.push(Call::Cleanup);
        ready(Ok(()))
    }
}

impl WsfDelayNotificationEffects for Effects {
    /// Sample notification wall time only after content is available.
    fn delay_notification_now_millis(&mut self) -> i64 {
        self.calls.push(Call::NotificationNow);
        self.now_millis
    }
}

/// Poll one fixture future that is deliberately ready at every injected boundary.
fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = Box::pin(future);
    let mut context = Context::from_waker(Waker::noop());
    // every synthetic effect uses `ready`, so pending would expose a fixture defect
    match future.as_mut().poll(&mut context) {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("synthetic future unexpectedly pending"),
    }
}

/// Construct one complete vessel with optional matching GPS delay.
fn vessel(id: &str, name: &str, time: f64, delay_mins: Option<f64>) -> Vessel {
    Vessel {
        abbreviation: name.to_owned(),
        arriving_terminal_id: None,
        departing_terminal_id: None,
        beam: String::new(),
        class_id: String::new(),
        departed_time: None,
        departure_delta: None,
        scheduled_departure_time: Some(time),
        gps_delay: delay_mins.map(|delay_mins| GpsDelayDetails {
            confidence: GpsDelayConfidence::High,
            delay_seconds: delay_mins * 60.0,
            explanation: "fixture".to_owned(),
            signals: GpsDelaySignals {
                dock_delay_seconds: None,
                eta_delay_seconds: None,
                progress: 0.5,
                scheduled_arrival_time: time + 1_200.0,
                scheduled_departure_time: time,
            },
            source: GpsDelayDetailsSource::Gps,
        }),
        docked_time: None,
        estimated_arrival_time: None,
        has_car_deck_restroom: false,
        has_elevator: false,
        has_galley: false,
        has_restroom: false,
        has_wi_fi: false,
        heading: None,
        horsepower: 0.0,
        id: id.to_owned(),
        in_maintenance: false,
        in_service: true,
        info: VesselInfo {
            ada: None,
            crossing: None,
        },
        is_ada_accessible: false,
        is_at_dock: None,
        length: None,
        location: None,
        max_clearance: 0.0,
        mmsi: None,
        name: name.to_owned(),
        passenger_capacity: 0.0,
        speed: 0.0,
        tall_vehicle_capacity: 20.0,
        vessel_watch_url: String::new(),
        vehicle_capacity: 120.0,
        weight: 0.0,
        year_built: 0.0,
        year_rebuilt: None,
    }
}

/// Construct one represented fallback vessel.
fn fallback_vessel(id: &str, name: &str) -> WsfScheduleSlotVessel<Vessel> {
    WsfScheduleSlotVessel::Fallback {
        abbreviation: name.to_owned(),
        id: id.to_owned(),
        name: name.to_owned(),
        speed: 0.0,
        tall_vehicle_capacity: 20.0,
        vehicle_capacity: 120.0,
        vessel_watch_url: String::new(),
    }
}

/// Construct one provider crossing with an explicit recorded delay.
fn crossing(delay_mins: f64, cancelled: bool) -> Crossing {
    Crossing {
        arrival_id: "5".to_owned(),
        departure_delta: Some(delay_mins * 60.0),
        departure_id: "14".to_owned(),
        departure_time: 0.0,
        drive_up_capacity: 50.0,
        capacity_report_updated_at: None,
        has_drive_up: true,
        has_reservations: false,
        is_cancelled: cancelled,
        reservable_capacity: 0.0,
        total_capacity: 100.0,
        vessel_id: None,
        vessel_name: None,
    }
}

/// Construct one pair slot without normalizing provider order.
fn slot(
    time: f64,
    has_passed: bool,
    vessel: WsfScheduleSlotVessel<Vessel>,
    crossing: Option<Crossing>,
) -> WsfSchedulePairSlot<Crossing, Vessel> {
    WsfSchedulePairSlot {
        allows_passengers: true,
        allows_vehicles: true,
        arrival_time: Some(time + 1_200.0),
        cancellation_reason: None,
        crossing,
        has_passed,
        mate_id: "5".to_owned(),
        time,
        vessel,
        vessel_position: None,
        wuid: format!("fixture-{time}"),
    }
}

/// Publish one replacement under the same logical schedule key.
fn publish(
    cache: &WsfPublicScheduleCache,
    slots: Vec<WsfSchedulePairSlot<Crossing, Vessel>>,
) -> WsfPublicScheduleHandle {
    cache
        .publish(WsfSchedulePairData {
            date: "2026-11-24".to_owned(),
            forecast_source_updated_at: None,
            key: "14-5-2026-11-24".to_owned(),
            mate_id: "5".to_owned(),
            slots,
            source_updated_at: 1.0,
            terminal_id: "14".to_owned(),
            valid_range: None,
        })
        .schedule
}

/// Publish one unpassed fallback vessel carrying a recorded delay.
fn publish_delay(cache: &WsfPublicScheduleCache, delay_mins: f64) -> WsfPublicScheduleHandle {
    publish(
        cache,
        vec![slot(
            1_800_000_000.0,
            false,
            fallback_vessel("18", "Tokitae"),
            Some(crossing(delay_mins, false)),
        )],
    )
}

#[test]
fn route_thresholds_escalate_recover_and_recross_without_repeating() {
    let cache = WsfPublicScheduleCache::default();
    let mut notifications = WsfDelayNotifications::default();
    let mut effects = Effects::default();

    let schedule = publish_delay(&cache, 14.0);
    assert_eq!(
        notifications.events(&[schedule], &mut effects).unwrap(),
        vec![]
    );
    let schedule = publish_delay(&cache, 17.0);
    assert!(matches!(
        notifications
            .events(&[schedule], &mut effects)
            .unwrap()
            .as_slice(),
        [WsfDelayNotificationEvent::Behind { threshold: 15, .. }]
    ));
    let schedule = publish_delay(&cache, 29.0);
    assert_eq!(
        notifications.events(&[schedule], &mut effects).unwrap(),
        vec![]
    );
    let schedule = publish_delay(&cache, 31.0);
    assert!(matches!(
        notifications
            .events(&[schedule], &mut effects)
            .unwrap()
            .as_slice(),
        [WsfDelayNotificationEvent::Behind { threshold: 30, .. }]
    ));
    let schedule = publish_delay(&cache, 0.0);
    assert!(matches!(
        notifications
            .events(&[schedule], &mut effects)
            .unwrap()
            .as_slice(),
        [WsfDelayNotificationEvent::OnSchedule { .. }]
    ));
    let schedule = publish_delay(&cache, 17.0);
    assert!(matches!(
        notifications
            .events(&[schedule], &mut effects)
            .unwrap()
            .as_slice(),
        [WsfDelayNotificationEvent::Behind { threshold: 15, .. }]
    ));
}

#[test]
fn candidates_keep_first_eligible_vessel_and_sort_route_delays_descending() {
    let cache = WsfPublicScheduleCache::default();
    let mut notifications = WsfDelayNotifications::default();
    let mut effects = Effects::default();
    let schedule = publish(
        &cache,
        vec![
            slot(
                1_799_999_000.0,
                true,
                fallback_vessel("18", "ignored passed"),
                Some(crossing(60.0, false)),
            ),
            slot(
                1_800_000_000.0,
                false,
                fallback_vessel("18", "Tokitae"),
                Some(crossing(14.0, false)),
            ),
            slot(
                1_800_001_000.0,
                false,
                fallback_vessel("18", "ignored duplicate"),
                Some(crossing(60.0, false)),
            ),
            slot(
                1_800_002_000.0,
                false,
                fallback_vessel("19", "Suquamish"),
                Some(crossing(14.0, false)),
            ),
            slot(
                1_800_003_000.0,
                false,
                fallback_vessel("20", "cancelled"),
                Some(crossing(60.0, true)),
            ),
        ],
    );

    assert!(
        notifications
            .events(&[schedule], &mut effects)
            .unwrap()
            .is_empty()
    );
    let schedule = publish(
        &cache,
        vec![
            slot(
                1_800_000_000.0,
                false,
                fallback_vessel("18", "Tokitae"),
                Some(crossing(17.0, false)),
            ),
            slot(
                1_800_002_000.0,
                false,
                fallback_vessel("19", "Suquamish"),
                Some(crossing(31.0, false)),
            ),
        ],
    );
    let events = notifications.events(&[schedule], &mut effects).unwrap();
    let [WsfDelayNotificationEvent::Behind { route, threshold }] = events.as_slice() else {
        panic!("expected one escalation");
    };
    assert_eq!(*threshold, 30);
    assert_eq!(route.delay_mins, 31.0);
    assert_eq!(
        route.departure_times,
        vec![1_800_000_000.0, 1_800_002_000.0]
    );
    assert_eq!(
        route
            .vessels
            .iter()
            .map(|vessel| (vessel.vessel_name.as_str(), vessel.delay_mins))
            .collect::<Vec<_>>(),
        vec![("Suquamish", 31.0), ("Tokitae", 17.0)]
    );
}

#[test]
fn passed_slot_requires_matching_gps_and_stale_routes_restart_as_first_observations() {
    let cache = WsfPublicScheduleCache::default();
    let mut notifications = WsfDelayNotifications::default();
    let mut effects = Effects::default();
    let time = 1_800_000_000.0;
    let schedule = publish(
        &cache,
        vec![slot(
            time,
            true,
            WsfScheduleSlotVessel::Cached(vessel("18", "Tokitae", time, Some(17.0))),
            None,
        )],
    );
    assert!(
        notifications
            .events(&[schedule], &mut effects)
            .unwrap()
            .is_empty()
    );
    assert!(notifications.events(&[], &mut effects).unwrap().is_empty());
    let schedule = publish(
        &cache,
        vec![slot(
            time,
            true,
            WsfScheduleSlotVessel::Cached(vessel("18", "Tokitae", time, Some(17.0))),
            None,
        )],
    );
    assert!(
        notifications
            .events(&[schedule], &mut effects)
            .unwrap()
            .is_empty()
    );

    let mut mismatched = vessel("18", "Tokitae", time + 1.0, Some(60.0));
    mismatched
        .gps_delay
        .as_mut()
        .unwrap()
        .signals
        .scheduled_departure_time = time + 1.0;
    let schedule = publish(
        &cache,
        vec![slot(
            time,
            true,
            WsfScheduleSlotVessel::Cached(mismatched),
            None,
        )],
    );
    assert!(
        notifications
            .events(&[schedule], &mut effects)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn formatter_matches_route_content_and_javascript_number_spelling() {
    let effects = Effects::default();
    let route = WsfRouteDelayState {
        delay_mins: f64::INFINITY,
        departure_times: vec![100.0],
        key: "14:5".to_owned(),
        mate_id: "5".to_owned(),
        terminal_id: "14".to_owned(),
        vessels: vec![WsfRouteDelayVessel {
            delay_mins: f64::INFINITY,
            departure_time: 100.0,
            vessel_name: "Tokitae".to_owned(),
        }],
    };
    let content = format_delay_notification(
        &WsfDelayNotificationEvent::Behind {
            route: route.clone(),
            threshold: 60,
        },
        &effects,
    )
    .unwrap();
    assert_eq!(content.body, "Tokitae is Infinitymins late");
    assert_eq!(content.title, "Mukilteo/Clinton is 60+ mins behind");
    assert_eq!(content.url, "https://ferry.test/mukilteo/clinton");

    let recovery =
        format_delay_notification(&WsfDelayNotificationEvent::OnSchedule { route }, &effects)
            .unwrap();
    assert_eq!(recovery.body, "All ferries are back on schedule");
    assert_eq!(recovery.title, "Mukilteo/Clinton is back on schedule");
    assert_eq!(javascript_number_text(1e21), "1e+21");
    assert_eq!(javascript_number_text(1e-7), "1e-7");
}

#[test]
fn sender_queries_each_event_once_and_awaits_shared_pushes_in_order() {
    let cache = WsfPublicScheduleCache::default();
    let mut notifications = WsfDelayNotifications::default();
    let mut effects = Effects::default();
    let schedule = publish_delay(&cache, 14.0);
    notifications.events(&[schedule], &mut effects).unwrap();
    effects.calls.clear();
    effects.messages = vec!["first".to_owned(), "second".to_owned()];
    let schedule = publish_delay(&cache, 31.0);

    let report = block_on(notifications.send(&[schedule], &mut effects)).unwrap();

    assert_eq!(report.events_generated, 1);
    assert_eq!(report.events_skipped_missing_route, 0);
    assert_eq!(
        report.dispatches,
        vec![WsfNotificationDispatchReport {
            cleanup_completed: false,
            messages_awaited: 2,
        }]
    );
    let query_index = effects
        .calls
        .iter()
        .position(|call| matches!(call, Call::Query { .. }))
        .unwrap();
    assert!(matches!(
        &effects.calls[query_index],
        Call::Query {
            channel: WsfNotificationChannel::Delays,
            data: WsfNotificationData { body, date, terminal_id, title, url },
            departure_terminal_id,
            departure_times,
            one_time_only: false,
            terminal_ids,
        } if body == "Tokitae is 31mins late"
            && date == "1800000999"
            && terminal_id == "14"
            && title == "Mukilteo/Clinton is 30+ mins behind"
            && url == "https://ferry.test/mukilteo/clinton"
            && departure_terminal_id == "14"
            && departure_times == &[1_800_000_000.0]
            && terminal_ids == &["14".to_owned(), "5".to_owned()]
    ));
    assert_eq!(
        &effects.calls[query_index + 1..],
        &[
            Call::Push("first".to_owned()),
            Call::Push("second".to_owned())
        ]
    );
}

#[test]
fn missing_route_skips_clock_query_and_dispatch_after_state_generation() {
    let cache = WsfPublicScheduleCache::default();
    let mut notifications = WsfDelayNotifications::default();
    let mut effects = Effects::default();
    let schedule = publish_delay(&cache, 14.0);
    notifications.events(&[schedule], &mut effects).unwrap();
    let schedule = publish(
        &cache,
        vec![slot(
            1_800_000_000.0,
            false,
            fallback_vessel("18", "Tokitae"),
            Some(crossing(31.0, false)),
        )],
    );
    let mut missing = Effects {
        missing_terminal: Some("5".to_owned()),
        ..Effects::default()
    };
    missing.calls.clear();
    let report = block_on(notifications.send(&[schedule], &mut missing)).unwrap();
    assert_eq!(report.events_generated, 1);
    assert_eq!(report.events_skipped_missing_route, 1);
    assert!(
        missing
            .calls
            .iter()
            .all(|call| !matches!(call, Call::NotificationNow | Call::Query { .. }))
    );
}

#[test]
fn dispatch_failure_preserves_event_and_message_context_without_replay() {
    let cache = WsfPublicScheduleCache::default();
    let mut notifications = WsfDelayNotifications::default();
    let mut effects = Effects::default();
    let schedule = publish_delay(&cache, 14.0);
    notifications.events(&[schedule], &mut effects).unwrap();
    effects.calls.clear();
    effects.messages = vec!["first".to_owned(), "second".to_owned(), "third".to_owned()];
    effects.fail_message = Some("second".to_owned());
    let schedule = publish_delay(&cache, 31.0);

    assert_eq!(
        block_on(notifications.send(std::slice::from_ref(&schedule), &mut effects)),
        Err(WsfDelayNotificationError::Dispatch {
            event_index: 0,
            source: WsfNotificationDispatchError::Push {
                message_index: 1,
                source: "push failure",
            },
        })
    );
    assert!(effects.calls.ends_with(&[
        Call::Push("first".to_owned()),
        Call::Push("second".to_owned()),
    ]));
    effects.fail_message = None;
    assert!(
        notifications
            .events(&[schedule], &mut effects)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn projection_error_preserves_schedule_and_slot_context() {
    let cache = WsfPublicScheduleCache::default();
    let schedule = publish_delay(&cache, 17.0);
    let mut notifications = WsfDelayNotifications::default();
    let mut effects = Effects {
        fail_service: true,
        ..Effects::default()
    };

    assert_eq!(
        notifications.events(&[schedule], &mut effects),
        Err(WsfDelayProjectionError {
            schedule_index: 0,
            slot_index: 0,
            source: "service date unavailable",
        })
    );
}
