use std::{
    future::{Future, ready},
    task::{Context, Poll, Waker},
};

use super::*;
use crate::{
    contract::{
        Crossing, GpsDelayConfidence, GpsDelayDetails, GpsDelayDetailsSource, GpsDelaySignals,
        MapPoint, Vessel, VesselInfo,
    },
    jobs::{
        push_queue_submit::PushSendResult,
        wsf_notification_cache_source::WsfNotificationCacheDirectory,
        wsf_notification_dispatch::{
            WsfCompletedOneTimeSailing, WsfNotificationChannel, WsfNotificationRecipientQuery,
        },
        wsf_notification_model_directory::WsfNotificationModelDirectory,
        wsf_public_schedule_cache::WsfPublicScheduleCache,
        wsf_schedule_pair_refresh::{
            WsfSchedulePairData, WsfSchedulePairSlot, WsfScheduleSlotVessel,
        },
        wsf_short_refresh_json::WsfOptionalNullable::{Absent, Value},
        wsf_terminal_model_cache::WsfTerminalModelCache,
        wsf_vessel_metadata_refresh::{VesselMetadataRecord, WsfVesselMetadataNumber},
        wsf_vessel_model_cache::WsfVesselModelCache,
        wsf_vessel_status_projection::{
            WsfRawVesselSourceStatus, WsfVesselStatusInfo, WsfVesselStatusUpdate,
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
    vessels: WsfVesselModelCache,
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
            vessels: WsfVesselModelCache::new(),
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

    /// exercise the real notification model lookup after each live replacement
    fn delay_notification_vessel(&self, vessel_id: &str) -> Option<Rc<WsfVesselPublication>> {
        let terminals = WsfTerminalModelCache::<(), (), ()>::new();
        WsfNotificationModelDirectory::new(&terminals, self.vessels.read_view())
            .notification_vessel_publication(vessel_id)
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

/// create live metadata independently of the schedule's cached vessel copy
fn live_metadata(in_service: bool) -> VesselMetadataRecord {
    let absent = WsfVesselMetadataNumber::Absent;
    VesselMetadataRecord {
        abbreviation: "TOK".to_owned(),
        beam: String::new(),
        class_id: String::new(),
        has_car_deck_restroom: false,
        has_elevator: false,
        has_galley: false,
        has_restroom: false,
        has_wifi: false,
        horsepower: absent,
        id: "18".to_owned(),
        in_maintenance: false,
        in_service,
        info_ada: None,
        is_ada_accessible: false,
        length: String::new(),
        max_clearance: absent,
        name: "Tokitae".to_owned(),
        passenger_capacity: absent,
        speed: absent,
        tall_vehicle_capacity: absent,
        vessel_watch_url: String::new(),
        vehicle_capacity: 120.0,
        weight: absent,
        year_built: absent,
        year_rebuilt: absent,
    }
}

/// create current status with independent upstream and receipt timestamps
fn live_status(time: f64, now: f64, delay_mins: f64) -> WsfVesselStatusUpdate {
    let gps = vessel("18", "Tokitae", time, Some(delay_mins))
        .gps_delay
        .unwrap();
    let now_ms = (now * 1_000.0) as i64;
    WsfVesselStatusUpdate {
        arriving_terminal_id: Value(5),
        departing_terminal_id: 14,
        departed_time: Absent,
        departure_delta: Value(gps.delay_seconds),
        scheduled_departure_time: time,
        gps_delay: Value(gps),
        docked_time: Absent,
        estimated_arrival_time: time + 1_200.0,
        heading: 0.0,
        id: "18".to_owned(),
        is_at_dock: true,
        location: MapPoint {
            latitude: 47.0,
            longitude: -122.0,
        },
        mmsi: Absent,
        speed: 0.0,
        status_updated_at: now_ms,
        raw_source_status: Some(WsfRawVesselSourceStatus {
            observed_at_ms: now_ms - 30_000,
            departed_seconds: 0.0,
            in_service: true,
        }),
        info: WsfVesselStatusInfo {
            ada: Absent,
            crossing: Absent,
        },
    }
}

/// publish an updated vessel while leaving copied schedule rows untouched
fn publish_live(effects: &mut Effects, status: WsfVesselStatusUpdate, in_service: bool) {
    let metadata = live_metadata(in_service);
    let handle = effects
        .vessels
        .get_or_create_metadata(metadata.clone())
        .unwrap()
        .vessel;
    effects.vessels.update_metadata(&handle, metadata).unwrap();
    effects.vessels.update_status(&handle, status).unwrap();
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

/// publish a replacement on the fixture service date
fn publish(
    cache: &WsfPublicScheduleCache,
    slots: Vec<WsfSchedulePairSlot<Crossing, Vessel>>,
) -> WsfPublicScheduleHandle {
    publish_on_date(cache, "2026-11-24", slots)
}

/// publish a distinct service date for the same route direction
fn publish_on_date(
    cache: &WsfPublicScheduleCache,
    date: &str,
    slots: Vec<WsfSchedulePairSlot<Crossing, Vessel>>,
) -> WsfPublicScheduleHandle {
    cache
        .publish(WsfSchedulePairData {
            date: date.to_owned(),
            forecast_source_updated_at: None,
            key: format!("14-5-{date}"),
            mate_id: "5".to_owned(),
            slots,
            source_updated_at: 1.0,
            terminal_id: "14".to_owned(),
            valid_range: None,
        })
        .schedule
}

/// represent a scheduled tokitae departure with a recorded fallback delay
fn fallback_delay_slot(time: f64, delay_mins: f64) -> WsfSchedulePairSlot<Crossing, Vessel> {
    slot(
        time,
        false,
        fallback_vessel("18", "Tokitae"),
        Some(crossing(delay_mins, false)),
    )
}

/// Publish one unpassed fallback vessel carrying a recorded delay.
fn publish_delay(cache: &WsfPublicScheduleCache, delay_mins: f64) -> WsfPublicScheduleHandle {
    publish(
        cache,
        vec![fallback_delay_slot(1_800_000_000.0, delay_mins)],
    )
}

/// isolate threshold transitions from another service date on the same route
#[test]
fn route_thresholds_escalate_recover_and_recross_without_repeating() {
    let cache = WsfPublicScheduleCache::default();
    let mut notifications = WsfDelayNotifications::default();
    let mut effects = Effects::default();
    let next_day = publish_on_date(
        &cache,
        "2026-11-25",
        vec![fallback_delay_slot(effects.now_seconds + 86_400.0, 0.0)],
    );

    let schedule = publish_delay(&cache, 14.0);
    assert_eq!(
        notifications
            .events(&[schedule, next_day.clone()], &mut effects)
            .unwrap(),
        vec![]
    );
    let schedule = publish_delay(&cache, 17.0);
    assert!(matches!(
        notifications
            .events(&[schedule, next_day.clone()], &mut effects)
            .unwrap()
            .as_slice(),
        [WsfDelayNotificationEvent::Behind { threshold: 15, .. }]
    ));
    let schedule = publish_delay(&cache, 29.0);
    assert_eq!(
        notifications
            .events(&[schedule, next_day.clone()], &mut effects)
            .unwrap(),
        vec![]
    );
    let schedule = publish_delay(&cache, 31.0);
    assert!(matches!(
        notifications
            .events(&[schedule.clone(), next_day.clone()], &mut effects)
            .unwrap()
            .as_slice(),
        [WsfDelayNotificationEvent::Behind { threshold: 30, .. }]
    ));
    // the next date's zero delay cannot rearm the same threshold
    assert!(
        notifications
            .events(&[schedule, next_day.clone()], &mut effects)
            .unwrap()
            .is_empty()
    );
    let schedule = publish_delay(&cache, 0.0);
    assert!(matches!(
        notifications
            .events(&[schedule, next_day.clone()], &mut effects)
            .unwrap()
            .as_slice(),
        [WsfDelayNotificationEvent::OnSchedule { .. }]
    ));
    let schedule = publish_delay(&cache, 17.0);
    assert!(matches!(
        notifications
            .events(&[schedule, next_day], &mut effects)
            .unwrap()
            .as_slice(),
        [WsfDelayNotificationEvent::Behind { threshold: 15, .. }]
    ));
}

/// reject elapsed cached slots before selecting the next vessel departure
#[test]
fn elapsed_upcoming_flags_do_not_keep_morning_watches_active() {
    let cache = WsfPublicScheduleCache::default();
    let mut notifications = WsfDelayNotifications::default();
    let mut effects = Effects::default();
    let morning = effects.now_seconds;
    let schedule = publish_delay(&cache, 14.0);
    notifications.events(&[schedule], &mut effects).unwrap();
    effects.now_seconds = morning + 3_600.0;
    let schedule = publish_delay(&cache, 60.0);
    assert!(
        notifications
            .events(&[schedule], &mut effects)
            .unwrap()
            .is_empty()
    );

    let next = effects.now_seconds + 300.0;
    // place the stale slot first for the same vessel
    let publish_next = |next_delay| {
        publish(
            &cache,
            vec![
                fallback_delay_slot(morning, 60.0),
                fallback_delay_slot(next, next_delay),
            ],
        )
    };
    let schedule = publish_next(14.0);
    assert!(
        notifications
            .events(&[schedule], &mut effects)
            .unwrap()
            .is_empty()
    );
    let schedule = publish_next(17.0);
    let events = notifications.events(&[schedule], &mut effects).unwrap();
    assert!(
        matches!(events.as_slice(), [WsfDelayNotificationEvent::Behind { route, threshold: 15 }]
        if route.departure_times == [next])
    );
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

/// retain fresh overdue legs through docked and underway status updates
#[test]
fn passed_slot_requires_matching_gps_and_stale_routes_restart_as_first_observations() {
    let cache = WsfPublicScheduleCache::default();
    let time = 1_800_000_000.0;
    // verify both live dock states for complete and incomplete public vessel shapes
    for (is_at_dock, fallback) in [(true, false), (false, false), (true, true), (false, true)] {
        let mut notifications = WsfDelayNotifications::default();
        let now = time + 2_000.0;
        let mut effects = Effects {
            now_seconds: now,
            ..Effects::default()
        };
        let represented = if fallback {
            fallback_vessel("18", "Tokitae")
        } else {
            WsfScheduleSlotVessel::Cached(vessel("18", "Tokitae", time, Some(60.0)))
        };
        let schedule = publish(&cache, vec![slot(time, true, represented, None)]);
        let mut status = live_status(time, now, 17.0);
        status.is_at_dock = is_at_dock;
        publish_live(&mut effects, status.clone(), true);
        assert!(
            notifications
                .events(std::slice::from_ref(&schedule), &mut effects)
                .unwrap()
                .is_empty()
        );
        assert!(notifications.events(&[], &mut effects).unwrap().is_empty());
        assert!(
            notifications
                .events(std::slice::from_ref(&schedule), &mut effects)
                .unwrap()
                .is_empty()
        );
        // use the current estimate even when the retained schedule still shows sixty minutes
        status.gps_delay = live_status(time, now, 31.0).gps_delay;
        // a confirmed departure supersedes the gps estimate for the underway sailing
        if !is_at_dock {
            status.gps_delay = live_status(time, now, 38.0).gps_delay;
            status.departed_time = Value(time + 31.0 * 60.0);
            status.raw_source_status.as_mut().unwrap().departed_seconds = time + 31.0 * 60.0;
        }
        publish_live(&mut effects, status, true);
        let publication = schedule.snapshot();
        let report =
            block_on(notifications.send(std::slice::from_ref(&schedule), &mut effects)).unwrap();
        assert_eq!(report.events_generated, 1);
        assert!(effects.calls.iter().any(|call| {
            matches!(call, Call::Query { data, departure_times, .. }
                if departure_times == &[time] && data.body == "Tokitae is 31mins late")
        }));
        assert!(Rc::ptr_eq(&publication, &schedule.snapshot()));
    }
}

/// expired live timing cannot announce recovery or rearm an already sent alert
#[test]
fn expired_live_delay_preserves_threshold_until_observed_recovery() {
    let cache = WsfPublicScheduleCache::default();
    let mut notifications = WsfDelayNotifications::default();
    let mut effects = Effects::default();
    let now = effects.now_seconds;
    let time = now + 1_800.0;
    let schedule = publish(
        &cache,
        vec![slot(
            time,
            false,
            WsfScheduleSlotVessel::Cached(vessel("18", "Tokitae", time, Some(60.0))),
            None,
        )],
    );
    publish_live(&mut effects, live_status(time, now, 14.0), true);
    assert!(
        notifications
            .events(std::slice::from_ref(&schedule), &mut effects)
            .unwrap()
            .is_empty()
    );
    publish_live(&mut effects, live_status(time, now, 31.0), true);
    assert!(matches!(
        notifications
            .events(std::slice::from_ref(&schedule), &mut effects)
            .unwrap()
            .as_slice(),
        [WsfDelayNotificationEvent::Behind { threshold: 30, .. }]
    ));

    let renewed_at = now + 181.0;
    effects.now_seconds = renewed_at;
    assert!(
        notifications
            .events(std::slice::from_ref(&schedule), &mut effects)
            .unwrap()
            .is_empty()
    );
    publish_live(&mut effects, live_status(time, renewed_at, 31.0), true);
    assert!(
        notifications
            .events(std::slice::from_ref(&schedule), &mut effects)
            .unwrap()
            .is_empty()
    );
    publish_live(&mut effects, live_status(time, renewed_at, 0.0), true);
    assert!(
        matches!(notifications.events(&[schedule], &mut effects).unwrap().as_slice(),
        [WsfDelayNotificationEvent::OnSchedule { route }] if route.departure_times == [time])
    );
}

/// exclude a cached morning match when live status cannot prove the same active leg
#[test]
fn stale_copied_gps_cannot_target_a_morning_watch_at_a_later_escalation() {
    type Change = fn(&mut WsfVesselStatusUpdate);
    // exercise invalid current observations while retaining the original cached gps on the slot
    let cases: [(&str, Option<Change>, bool); 10] = [
        ("missing live publication", None, true),
        (
            "moved to later leg",
            Some(|status| {
                status.scheduled_departure_time += 3_600.0;
            }),
            true,
        ),
        (
            "gps identifies another leg",
            Some(|status| {
                let Value(gps) = &mut status.gps_delay else {
                    unreachable!("fixture contains gps");
                };
                gps.signals.scheduled_departure_time += 3_600.0;
            }),
            true,
        ),
        (
            "upstream stale with fresh receipt",
            Some(|status| {
                status.raw_source_status.as_mut().unwrap().observed_at_ms =
                    status.status_updated_at - 180_001;
            }),
            true,
        ),
        (
            "stale receipt",
            Some(|status| status.status_updated_at -= 180_001),
            true,
        ),
        (
            "future upstream",
            Some(|status| {
                status.raw_source_status.as_mut().unwrap().observed_at_ms =
                    status.status_updated_at + 1;
            }),
            true,
        ),
        (
            "future receipt",
            Some(|status| status.status_updated_at += 1),
            true,
        ),
        (
            "live status out of service",
            Some(|status| {
                status.raw_source_status.as_mut().unwrap().in_service = false;
            }),
            true,
        ),
        ("metadata out of service", Some(|_| {}), false),
        (
            "reverse direction",
            Some(|status| {
                status.departing_terminal_id = 5;
                status.arriving_terminal_id = Value(14);
            }),
            true,
        ),
    ];
    // generate a route escalation from the other vessel in every invalid observation case
    for (name, change, metadata_in_service) in cases {
        let cache = WsfPublicScheduleCache::default();
        let mut notifications = WsfDelayNotifications::default();
        let mut effects = Effects::default();
        let later = effects.now_seconds + 300.0;
        let morning = effects.now_seconds - 3_600.0;
        let now = effects.now_seconds;
        let mut cached = vessel("18", "Tokitae", morning, Some(17.0));
        cached.departed_time = Some(morning + 1_020.0);
        cached.departure_delta = Some(1_020.0);
        // preserve exact stale gps and a false passed flag across both refreshes
        let publish_route = |delay| {
            publish(
                &cache,
                vec![
                    slot(
                        morning,
                        false,
                        WsfScheduleSlotVessel::Cached(cached.clone()),
                        None,
                    ),
                    slot(
                        later,
                        false,
                        fallback_vessel("19", "Suquamish"),
                        Some(crossing(delay, false)),
                    ),
                ],
            )
        };
        publish_live(&mut effects, live_status(morning, now, 17.0), true);
        let before = notifications
            .events(&[publish_route(14.0)], &mut effects)
            .unwrap();
        assert!(before.is_empty(), "{name}");
        // replace live authority independently of the cached morning slot
        if let Some(change) = change {
            let mut status = live_status(morning, now, 17.0);
            change(&mut status);
            publish_live(&mut effects, status, metadata_in_service);
        } else {
            effects.vessels.purge_all();
        }
        let schedule = publish_route(31.0);
        let before_projection = schedule.snapshot();
        let report =
            block_on(notifications.send(std::slice::from_ref(&schedule), &mut effects)).unwrap();
        assert_eq!(report.events_generated, 1, "{name}");
        let queries = effects
            .calls
            .iter()
            .filter_map(|call| {
                // inspect the exact times forwarded to recipient matching
                match call {
                    Call::Query {
                        departure_times, ..
                    } => Some(departure_times.as_slice()),
                    _ => None,
                }
            })
            .collect::<Vec<_>>();
        assert_eq!(queries, [&[later][..]], "{name}");
        assert!(
            Rc::ptr_eq(&before_projection, &schedule.snapshot()),
            "{name}"
        );
    }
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

/// report the provider slot index after ignoring an elapsed cached slot
#[test]
fn projection_error_preserves_schedule_and_slot_context() {
    let cache = WsfPublicScheduleCache::default();
    let mut notifications = WsfDelayNotifications::default();
    let mut effects = Effects {
        fail_service: true,
        ..Effects::default()
    };
    let schedule = publish(
        &cache,
        vec![
            fallback_delay_slot(effects.now_seconds - 3_600.0, 60.0),
            fallback_delay_slot(effects.now_seconds, 17.0),
        ],
    );

    assert_eq!(
        notifications.events(&[schedule], &mut effects),
        Err(WsfDelayProjectionError {
            schedule_index: 0,
            slot_index: 1,
            source: "service date unavailable",
        })
    );
}
