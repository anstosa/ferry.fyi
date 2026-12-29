//! focused fixtures for the composed category actors and real recipient scanner.

use std::{
    borrow::Cow,
    collections::{BTreeMap, VecDeque},
    future::{Future, ready},
    pin::pin,
    rc::Rc,
    task::{Context, Poll, Waker},
};

use crate::{
    contract::{
        Crossing, GpsDelayConfidence, GpsDelayDetails, GpsDelayDetailsSource, GpsDelaySignals,
        Vessel, VesselInfo,
    },
    jobs::{
        alert_metadata_normalization::{AlertMetadataJsonObject, AlertMetadataJsonValue},
        alert_subscription_rules::{
            AlertRulePacificClock, AlertRulePacificTime, AlertSubscriptionChannel,
            SailingAlertRuleInput, create_full_day_alert_rule, create_one_time_sailing_alert_rule,
        },
        forecast_live_crossing::{ForecastLiveCrossing, LiveCrossingValue},
        push_queue_submit::{AccountDevice, PushSendResult},
        wsf_capacity_projected_timing::WsfCapacityProjectedTimingClock,
        wsf_delay_notifications::{WsfDelayNotificationDirectory, WsfDelayNotificationTerminal},
        wsf_lifecycle_vessel_observation::WsfLifecycleVesselObservation,
        wsf_notification_recipients::{
            WsfNotificationRecipientsPort, WsfNotificationUserSettings, WsfRecipientPushMessage,
        },
        wsf_public_schedule_cache::{WsfPublicScheduleCache, WsfPublicScheduleHandle},
        wsf_public_schedule_record::{WsfPublicScheduleRecord, WsfPublicScheduleSlot},
        wsf_sailing_lifecycle_notifications::{
            WsfSailingLifecycleBaseUrl, WsfSailingLifecycleCache, WsfSailingLifecycleClock,
            WsfSailingLifecycleTerminal,
        },
        wsf_schedule_pair_refresh::{
            WsfSchedulePairData, WsfSchedulePairSlot, WsfScheduleSlotVessel,
        },
        wsf_terminal_refresh::WsfTerminalCoordinatePresence,
    },
};

use super::*;

const DATE: &str = "2026-07-05";
const DEPARTURE: f64 = 1_000.0;
const ARRIVAL: f64 = 2_600.0;
const DELAY_DEPARTURE: f64 = 1_800_000_000.0;

/// retain the terminal fields borrowed by one lifecycle snapshot.
struct TerminalFixture {
    has_overhead_loading: bool,
    id: String,
    latitude: WsfTerminalCoordinatePresence,
    longitude: WsfTerminalCoordinatePresence,
    name: String,
    slug: String,
}

/// own one immutable lifecycle category observation.
#[derive(Default)]
struct LifecycleSnapshot {
    schedules: Vec<Rc<WsfPublicScheduleRecord>>,
    terminals: BTreeMap<String, TerminalFixture>,
    vessels: BTreeMap<String, Vessel>,
}

impl WsfSailingLifecycleCache for LifecycleSnapshot {
    /// borrow schedules in their installed snapshot order.
    fn schedules(&self) -> &[Rc<WsfPublicScheduleRecord>] {
        &self.schedules
    }

    /// borrow one exact terminal projection from the snapshot.
    fn terminal(&self, terminal_id: &str) -> Option<WsfSailingLifecycleTerminal<'_>> {
        let terminal = self.terminals.get(terminal_id)?;
        Some(WsfSailingLifecycleTerminal {
            has_overhead_loading: terminal.has_overhead_loading,
            id: Cow::Borrowed(&terminal.id),
            latitude: terminal.latitude,
            longitude: terminal.longitude,
            name: Cow::Borrowed(&terminal.name),
            slug: Cow::Borrowed(&terminal.slug),
        })
    }

    /// borrow one current vessel observation from the snapshot.
    fn vessel(&self, vessel_id: &str) -> Option<WsfLifecycleVesselObservation> {
        self.vessels
            .get(vessel_id)
            .map(WsfLifecycleVesselObservation::from_contract)
    }
}

/// supply independently queued category snapshots and deterministic clocks.
struct Source {
    calls: Vec<&'static str>,
    cancellation: VecDeque<Result<Vec<Rc<WsfPublicScheduleRecord>>, &'static str>>,
    cancellation_runtime_error: Option<&'static str>,
    delay: VecDeque<Result<Vec<WsfPublicScheduleHandle>, &'static str>>,
    delay_projection_error: Option<&'static str>,
    lifecycle: VecDeque<Result<LifecycleSnapshot, &'static str>>,
    lifecycle_base_url: WsfSailingLifecycleBaseUrl,
}

impl Source {
    /// construct empty snapshot queues around one validated public origin.
    fn empty() -> Self {
        Self {
            calls: Vec::new(),
            cancellation: VecDeque::new(),
            cancellation_runtime_error: None,
            delay: VecDeque::new(),
            delay_projection_error: None,
            lifecycle: VecDeque::new(),
            lifecycle_base_url: WsfSailingLifecycleBaseUrl::new("https://ferry.test")
                .expect("fixture origin"),
        }
    }
}

impl WsfCapacityProjectedTimingClock for Source {
    type Error = &'static str;
    type PacificServiceDate = u8;

    /// record only the delay projection's local clock read.
    fn local_now_seconds(&mut self) -> f64 {
        self.calls.push("clock:delay-local");
        DELAY_DEPARTURE
    }

    /// preserve an injected timing rejection or one stable service date.
    fn pacific_service_date(
        &mut self,
        _epoch_seconds: f64,
    ) -> Result<Self::PacificServiceDate, Self::Error> {
        self.calls.push("clock:delay-service-date");
        // expose one typed projection failure without changing the source snapshot
        if let Some(error) = self.delay_projection_error {
            return Err(error);
        }
        Ok(1)
    }
}

impl WsfDelayNotificationDirectory for Source {
    /// resolve only the two terminals used by the composed delay fixture.
    fn delay_notification_terminal(
        &self,
        terminal_id: &str,
    ) -> Option<WsfDelayNotificationTerminal> {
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

    /// borrow the reviewed synthetic origin without rewriting it.
    fn delay_notification_base_url(&self) -> &str {
        "https://ferry.test"
    }
}

impl WsfSailingLifecycleClock for Source {
    /// record only the lifecycle actor's independently sampled instant.
    fn local_now_seconds(&mut self) -> f64 {
        self.calls.push("clock:lifecycle-local");
        ARRIVAL + 6.0 * 60.0
    }

    /// return the fixture service day for each lifecycle schedule.
    fn service_date(&mut self) -> String {
        self.calls.push("clock:lifecycle-service-date");
        DATE.to_owned()
    }

    /// sample the lifecycle notification timestamp at formatting time.
    fn date_now_millis(&mut self) -> i64 {
        self.calls.push("clock:lifecycle-notification");
        1_800_000_999_999
    }
}

impl WsfNotificationCategorySource for Source {
    type CancellationSnapshotError = &'static str;
    type DelaySnapshotError = &'static str;
    type LifecycleSnapshotError = &'static str;
    type CancellationRuntimeError = &'static str;
    type LifecycleSnapshot = LifecycleSnapshot;

    /// remove exactly one cancellation snapshot without observing other categories.
    fn cancellation_records(
        &mut self,
    ) -> Result<Vec<Rc<WsfPublicScheduleRecord>>, Self::CancellationSnapshotError> {
        self.calls.push("snapshot:cancellation");
        self.cancellation
            .pop_front()
            .expect("queued cancellation snapshot")
    }

    /// remove exactly one delay snapshot without observing other categories.
    fn delay_handles(&mut self) -> Result<Vec<WsfPublicScheduleHandle>, Self::DelaySnapshotError> {
        self.calls.push("snapshot:delay");
        self.delay.pop_front().expect("queued delay snapshot")
    }

    /// remove exactly one lifecycle snapshot without observing other categories.
    fn lifecycle_snapshot(
        &mut self,
    ) -> Result<Self::LifecycleSnapshot, Self::LifecycleSnapshotError> {
        self.calls.push("snapshot:lifecycle");
        self.lifecycle
            .pop_front()
            .expect("queued lifecycle snapshot")
    }

    /// return the current service day or the injected category-local failure.
    fn cancellation_service_date(&mut self) -> Result<String, Self::CancellationRuntimeError> {
        self.calls.push("clock:cancellation-service-date");
        // preserve the exact source failure before formatting or recipient work
        if let Some(error) = self.cancellation_runtime_error {
            return Err(error);
        }
        Ok(DATE.to_owned())
    }

    /// resolve only the fixture's directed route terminals.
    fn cancellation_terminal(&mut self, terminal_id: &str) -> Option<WsfNotificationTerminal> {
        match terminal_id {
            "14" => Some(WsfNotificationTerminal {
                name: "Mukilteo".to_owned(),
                slug: "mukilteo".to_owned(),
            }),
            "5" => Some(WsfNotificationTerminal {
                name: "Clinton".to_owned(),
                slug: "clinton".to_owned(),
            }),
            _ => None,
        }
    }

    /// return the fixture's installed local sailing label.
    fn cancellation_sailing_time_label(
        &mut self,
        _time: f64,
    ) -> Result<String, Self::CancellationRuntimeError> {
        self.calls.push("format:cancellation-time");
        Ok("12:00 AM".to_owned())
    }

    /// borrow the cancellation origin exactly as configured.
    fn cancellation_base_url(&self) -> &str {
        "https://ferry.test"
    }

    /// sample the cancellation notification wall clock.
    fn cancellation_now_epoch_millis(&mut self) -> i64 {
        self.calls.push("clock:cancellation-notification");
        1_800_000_999_999
    }

    /// sample the delay notification wall clock.
    fn delay_now_epoch_millis(&mut self) -> i64 {
        self.calls.push("clock:delay-notification");
        1_800_000_999_999
    }

    /// borrow the separately validated lifecycle origin.
    fn lifecycle_base_url(&self) -> &WsfSailingLifecycleBaseUrl {
        &self.lifecycle_base_url
    }
}

/// hold actual recipient rows and record only non-secret effect evidence.
struct RecipientPort {
    effects: Vec<String>,
    fail_load: bool,
    fail_submit: bool,
    now_calls: usize,
    projections: usize,
    route_groups: Vec<Vec<String>>,
    rows: Vec<(String, Option<AlertMetadataJsonObject>)>,
    submitted_titles: Vec<String>,
}

impl AlertRulePacificClock for RecipientPort {
    type Error = &'static str;

    /// record a fallback local-time read, which category queries must never request.
    fn current_local_time(&mut self) -> Result<Option<AlertRulePacificTime>, Self::Error> {
        self.now_calls += 1;
        Ok(AlertRulePacificTime::new(DATE.to_owned(), 7, 0, 0, 0))
    }

    /// project all admitted fixture departures to one matching Pacific civil time.
    fn project_pacific_time(
        &mut self,
        _epoch_seconds: f64,
    ) -> Result<Option<AlertRulePacificTime>, Self::Error> {
        self.projections += 1;
        Ok(AlertRulePacificTime::new(DATE.to_owned(), 7, 0, 0, 0))
    }
}

impl WsfNotificationRecipientsPort for RecipientPort {
    type RuntimeError = &'static str;

    /// clone one deterministic settings scan or reject at its typed boundary.
    fn load_user_settings(
        &mut self,
    ) -> impl Future<Output = Result<Vec<WsfNotificationUserSettings>, Self::RuntimeError>> + '_
    {
        self.effects.push("recipient:scan".to_owned());
        // stop before metadata reads when the storage boundary rejects
        if self.fail_load {
            return ready(Err("recipient load"));
        }
        ready(Ok(self
            .rows
            .iter()
            .map(|(subject, metadata)| WsfNotificationUserSettings {
                subject: subject.clone(),
                app_metadata: metadata.clone(),
            })
            .collect()))
    }

    /// persist normalized metadata in the synthetic source row.
    fn write_app_metadata(
        &mut self,
        subject: &str,
        app_metadata: &AlertMetadataJsonObject,
    ) -> impl Future<Output = Result<(), Self::RuntimeError>> + '_ {
        self.effects.push(format!("recipient:write:{subject}"));
        let row = self
            .rows
            .iter_mut()
            .find(|(candidate, _)| candidate == subject)
            .expect("fixture settings row");
        row.1 = Some(app_metadata.clone());
        ready(Ok(()))
    }

    /// borrow the only canonical route group used by metadata normalization.
    fn route_terminal_groups(&self) -> &[Vec<String>] {
        &self.route_groups
    }

    /// project one source-relative link under the inert fixture origin.
    fn project_web_link(&mut self, url: &str) -> Option<String> {
        Some(url.to_owned())
    }

    /// resolve the test-owned device identities for this fixture
    fn load_ready_devices<'a>(
        &'a mut self,
        subject: &'a str,
    ) -> impl std::future::Future<Output = Result<Vec<AccountDevice>, Self::RuntimeError>> + 'a
    {
        let stored = self
            .rows
            .iter()
            .find(|(owner, _)| owner == subject)
            .and_then(|(_, metadata)| metadata.as_ref())
            .and_then(|metadata| metadata.get("fcmToken"));
        let devices = match stored {
            Some(AlertMetadataJsonValue::String(label)) if !label.is_empty() => {
                vec![AccountDevice {
                    installation_id: label.clone(),
                    token_revision: 1,
                    binding_revision: 1,
                }]
            }
            _ => Vec::new(),
        };
        std::future::ready(Ok(devices))
    }

    /// record a token warning without retaining its metadata.
    fn warn_missing_fcm_token(&mut self, subject: &str) {
        self.effects.push(format!("recipient:warn:{subject}"));
    }

    /// record non-secret notification copy at the final queue boundary.
    fn submit_recipient_push(
        &mut self,
        message: WsfRecipientPushMessage,
    ) -> impl Future<Output = Result<PushSendResult, Self::RuntimeError>> + '_ {
        self.submitted_titles.push(message.data().title.clone());
        // retain one typed policy rejection without exposing the token
        if self.fail_submit {
            return ready(Err("recipient submit"));
        }
        ready(Ok(PushSendResult::AcceptedByProvider))
    }
}

/// project one rule builder instant without using recipient runtime state.
struct RuleClock;

impl AlertRulePacificClock for RuleClock {
    type Error = &'static str;

    /// the fixture always supplies an explicit sailing time.
    fn current_local_time(&mut self) -> Result<Option<AlertRulePacificTime>, Self::Error> {
        panic!("explicit fixture time expected")
    }

    /// project the one lifecycle departure to its matching date and label.
    fn project_pacific_time(
        &mut self,
        _epoch_seconds: f64,
    ) -> Result<Option<AlertRulePacificTime>, Self::Error> {
        Ok(AlertRulePacificTime::new(DATE.to_owned(), 7, 0, 0, 0))
    }
}

/// build one settings row subscribed to all three actual category actors.
fn recipient_port() -> RecipientPort {
    let terminal_ids = vec!["14".to_owned(), "5".to_owned()];
    let recurring = create_full_day_alert_rule(
        vec![
            AlertSubscriptionChannel::Cancellations,
            AlertSubscriptionChannel::Delays,
        ],
        "recurring".to_owned(),
        "14:5".to_owned(),
        vec!["14".to_owned()],
    );
    let one_time = create_one_time_sailing_alert_rule(
        SailingAlertRuleInput {
            channels: Some(&[AlertSubscriptionChannel::SailingUpdates]),
            id: "one-time",
            route_key: "14:5",
            sailing_time_seconds: DEPARTURE,
            terminal_ids: &terminal_ids,
        },
        &mut RuleClock,
    )
    .expect("fixture projection")
    .expect("valid fixture projection");
    let metadata = AlertMetadataJsonObject::new(vec![
        (
            "alertRules".to_owned(),
            AlertMetadataJsonValue::Array(vec![recurring.raw().clone(), one_time.raw().clone()]),
        ),
        (
            "fcmToken".to_owned(),
            AlertMetadataJsonValue::String("secret-fixture-token".to_owned()),
        ),
    ]);
    RecipientPort {
        effects: Vec::new(),
        fail_load: false,
        fail_submit: false,
        now_calls: 0,
        projections: 0,
        route_groups: vec![terminal_ids],
        rows: vec![("fixture-user".to_owned(), Some(metadata))],
        submitted_titles: Vec::new(),
    }
}

/// build one represented fallback vessel for cancellation and delay schedules.
fn fallback_vessel() -> WsfScheduleSlotVessel<Vessel> {
    WsfScheduleSlotVessel::Fallback {
        abbreviation: "TOK".to_owned(),
        id: "68".to_owned(),
        name: "Tokitae".to_owned(),
        speed: 0.0,
        tall_vehicle_capacity: 0.0,
        vehicle_capacity: 100.0,
        vessel_watch_url: String::new(),
    }
}

/// build one cancellation source record with a single observed state.
fn cancellation_record(cancelled: bool) -> WsfPublicScheduleRecord {
    WsfPublicScheduleRecord {
        date: DATE.to_owned(),
        forecast_source_updated_at: None,
        key: format!("14-5-{DATE}"),
        mate_id: "5".to_owned(),
        slots: vec![WsfPublicScheduleSlot {
            allows_passengers: true,
            allows_vehicles: true,
            arrival_time: Some(ARRIVAL),
            cancellation_reason: None,
            crossing: Some(ForecastLiveCrossing {
                arrival_id: "5".to_owned(),
                departure_delta: None,
                departure_id: "14".to_owned(),
                departure_time: DEPARTURE,
                drive_up_capacity: LiveCrossingValue::Value(10.0),
                capacity_report_updated_at: None,
                has_drive_up: LiveCrossingValue::Value(true),
                has_reservations: LiveCrossingValue::Value(false),
                is_cancelled: LiveCrossingValue::Value(cancelled),
                reservable_capacity: LiveCrossingValue::Value(0.0),
                total_capacity: LiveCrossingValue::Value(100.0),
                vessel_id: Some(None),
                vessel_name: Some(None),
            }),
            estimate: None,
            estimate_capacity: None,
            has_passed: false,
            mate_id: "5".to_owned(),
            time: DEPARTURE,
            vessel: fallback_vessel(),
            vessel_position: None,
            tide: None,
            weather: None,
            wuid: "fixture-cancellation".to_owned(),
        }],
        source_updated_at: Some(Some(1.0)),
        terminal_id: "14".to_owned(),
        valid_range: None,
    }
}

/// build one complete vessel with an optional GPS delay projection.
fn vessel(delay_mins: Option<f64>) -> Vessel {
    Vessel {
        abbreviation: "TOK".to_owned(),
        arriving_terminal_id: None,
        beam: String::new(),
        class_id: String::new(),
        departed_time: None,
        departure_delta: None,
        departing_terminal_id: Some(14.0),
        docked_time: None,
        estimated_arrival_time: Some(ARRIVAL),
        gps_delay: delay_mins.map(|delay| GpsDelayDetails {
            confidence: GpsDelayConfidence::High,
            delay_seconds: delay * 60.0,
            explanation: "fixture".to_owned(),
            signals: GpsDelaySignals {
                dock_delay_seconds: None,
                eta_delay_seconds: None,
                progress: 0.5,
                scheduled_arrival_time: DELAY_DEPARTURE + 1_200.0,
                scheduled_departure_time: DELAY_DEPARTURE,
            },
            source: GpsDelayDetailsSource::Gps,
        }),
        has_car_deck_restroom: false,
        has_elevator: false,
        has_galley: false,
        has_restroom: false,
        has_wi_fi: false,
        heading: None,
        horsepower: 0.0,
        id: "68".to_owned(),
        in_maintenance: false,
        in_service: true,
        info: VesselInfo {
            ada: None,
            crossing: None,
        },
        is_ada_accessible: true,
        is_at_dock: Some(false),
        length: None,
        location: None,
        max_clearance: 0.0,
        mmsi: None,
        name: "Tokitae".to_owned(),
        passenger_capacity: 0.0,
        scheduled_departure_time: Some(DELAY_DEPARTURE),
        speed: 0.0,
        tall_vehicle_capacity: 0.0,
        vehicle_capacity: 100.0,
        vessel_watch_url: String::new(),
        weight: 0.0,
        year_built: 0.0,
        year_rebuilt: None,
    }
}

/// publish one logical delay schedule carrying a recorded crossing delay.
fn delay_handle(delay_mins: f64) -> WsfPublicScheduleHandle {
    let cache = WsfPublicScheduleCache::default();
    cache
        .publish(WsfSchedulePairData {
            date: "2026-11-24".to_owned(),
            forecast_source_updated_at: None,
            key: "14-5-2026-11-24".to_owned(),
            mate_id: "5".to_owned(),
            slots: vec![WsfSchedulePairSlot {
                allows_passengers: true,
                allows_vehicles: true,
                arrival_time: Some(DELAY_DEPARTURE + 1_200.0),
                cancellation_reason: None,
                crossing: Some(Crossing {
                    arrival_id: "5".to_owned(),
                    departure_delta: Some(delay_mins * 60.0),
                    departure_id: "14".to_owned(),
                    departure_time: DELAY_DEPARTURE,
                    drive_up_capacity: 50.0,
                    capacity_report_updated_at: None,
                    has_drive_up: true,
                    has_reservations: false,
                    is_cancelled: false,
                    reservable_capacity: 0.0,
                    total_capacity: 100.0,
                    vessel_id: None,
                    vessel_name: None,
                }),
                has_passed: false,
                mate_id: "5".to_owned(),
                time: DELAY_DEPARTURE,
                vessel: fallback_vessel(),
                vessel_position: None,
                wuid: "fixture-delay".to_owned(),
            }],
            source_updated_at: 1.0,
            terminal_id: "14".to_owned(),
            valid_range: None,
        })
        .schedule
}

/// build one lifecycle terminal record.
fn terminal(id: &str, name: &str, slug: &str) -> TerminalFixture {
    TerminalFixture {
        has_overhead_loading: false,
        id: id.to_owned(),
        latitude: WsfTerminalCoordinatePresence::Value(47.0),
        longitude: WsfTerminalCoordinatePresence::Value(-122.0),
        name: name.to_owned(),
        slug: slug.to_owned(),
    }
}

/// build one arrival snapshot consumed by the actual lifecycle state actor.
fn lifecycle_snapshot() -> LifecycleSnapshot {
    let mut current = vessel(None);
    current.arriving_terminal_id = Some(5.0);
    current.departing_terminal_id = None;
    current.docked_time = Some(ARRIVAL + 5.0 * 60.0);
    current.estimated_arrival_time = None;
    current.is_at_dock = Some(true);
    current.scheduled_departure_time = Some(DEPARTURE);
    let mut terminals = BTreeMap::new();
    terminals.insert("14".to_owned(), terminal("14", "Mukilteo", "mukilteo"));
    terminals.insert("5".to_owned(), terminal("5", "Clinton", "clinton"));
    let mut vessels = BTreeMap::new();
    vessels.insert("68".to_owned(), current);
    LifecycleSnapshot {
        schedules: vec![Rc::new(cancellation_record(false))],
        terminals,
        vessels,
    }
}

/// poll one fixture future whose injected effects are deliberately ready.
fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    // pending would expose a fixture that failed to arrange a wake
    match future.as_mut().poll(&mut context) {
        Poll::Ready(output) => output,
        Poll::Pending => panic!("fixture future unexpectedly pending"),
    }
}

/// run each actual category actor against its own snapshot and one real recipient scanner.
#[test]
fn categories_keep_independent_snapshots_state_and_recipient_queries() {
    let mut source = Source::empty();
    source.cancellation.extend([
        Ok(vec![Rc::new(cancellation_record(false))]),
        Ok(vec![Rc::new(cancellation_record(true))]),
    ]);
    source
        .delay
        .extend([Ok(vec![delay_handle(14.0)]), Ok(vec![delay_handle(17.0)])]);
    source.lifecycle.push_back(Ok(lifecycle_snapshot()));
    let mut composition = WsfNotificationActorComposition::new(recipient_port());

    let cancellation_baseline =
        block_on(composition.send_cancellations(&mut source)).expect("cancellation baseline");
    let delay_baseline = block_on(composition.send_delays(&mut source)).expect("delay baseline");
    let lifecycle =
        block_on(composition.send_sailing_lifecycle(&mut source)).expect("lifecycle arrival");
    let cancellation =
        block_on(composition.send_cancellations(&mut source)).expect("cancellation transition");
    let delay = block_on(composition.send_delays(&mut source)).expect("delay transition");

    assert_eq!(cancellation_baseline.events, 0);
    assert_eq!(delay_baseline.events_generated, 0);
    assert_eq!(lifecycle.events_marked, 1);
    assert_eq!(lifecycle.messages_awaited, 1);
    assert_eq!(lifecycle.cleanup_completed, 1);
    assert_eq!(cancellation.events, 1);
    assert_eq!(cancellation.messages_awaited, 1);
    assert_eq!(delay.events_generated, 1);
    assert_eq!(delay.dispatches.len(), 1);
    assert_eq!(
        source
            .calls
            .iter()
            .copied()
            .filter(|call| call.starts_with("snapshot:"))
            .collect::<Vec<_>>(),
        [
            "snapshot:cancellation",
            "snapshot:delay",
            "snapshot:lifecycle",
            "snapshot:cancellation",
            "snapshot:delay",
        ]
    );
    let port = composition.into_recipient_port();
    assert_eq!(port.now_calls, 0, "category queries must omit currentTime");
    assert_eq!(port.projections, 4);
    assert_eq!(
        port.submitted_titles,
        [
            "Vessel has arrived",
            "Mukilteo/Clinton has cancellations",
            "Mukilteo/Clinton is 15+ mins behind",
        ]
    );
}

/// reject each category snapshot before clocks, recipient scans, or actor state can run.
#[test]
fn snapshot_failures_remain_category_specific_and_effect_free() {
    let mut cancellation_source = Source::empty();
    cancellation_source
        .cancellation
        .push_back(Err("cancellation snapshot"));
    let mut cancellation = WsfNotificationActorComposition::new(recipient_port());
    assert_eq!(
        block_on(cancellation.send_cancellations(&mut cancellation_source)),
        Err(WsfCancellationActorCompositionError::Snapshot(
            "cancellation snapshot"
        ))
    );

    let mut delay_source = Source::empty();
    delay_source.delay.push_back(Err("delay snapshot"));
    let mut delay = WsfNotificationActorComposition::new(recipient_port());
    assert_eq!(
        block_on(delay.send_delays(&mut delay_source)),
        Err(WsfDelayActorCompositionError::Snapshot("delay snapshot"))
    );

    let mut lifecycle_source = Source::empty();
    lifecycle_source
        .lifecycle
        .push_back(Err("lifecycle snapshot"));
    let mut lifecycle = WsfNotificationActorComposition::new(recipient_port());
    assert_eq!(
        block_on(lifecycle.send_sailing_lifecycle(&mut lifecycle_source)),
        Err(WsfLifecycleActorCompositionError::Snapshot(
            "lifecycle snapshot"
        ))
    );

    assert_eq!(
        cancellation.into_recipient_port().effects,
        Vec::<String>::new()
    );
    assert_eq!(delay.into_recipient_port().effects, Vec::<String>::new());
    assert_eq!(
        lifecycle.into_recipient_port().effects,
        Vec::<String>::new()
    );
}

/// preserve cancellation runtime and recipient failures as distinct typed actor evidence.
#[test]
fn cancellation_runtime_and_recipient_failures_stay_distinct() {
    let mut runtime_source = Source::empty();
    runtime_source.cancellation_runtime_error = Some("service date");
    runtime_source
        .cancellation
        .push_back(Ok(vec![Rc::new(cancellation_record(false))]));
    let mut runtime = WsfNotificationActorComposition::new(recipient_port());
    assert!(matches!(
        block_on(runtime.send_cancellations(&mut runtime_source)),
        Err(WsfCancellationActorCompositionError::Actor(
            WsfCancellationNotificationError::Runtime(WsfCancellationActorPortError::Source(
                "service date"
            ))
        ))
    ));

    let mut recipient_source = Source::empty();
    recipient_source.cancellation.extend([
        Ok(vec![Rc::new(cancellation_record(false))]),
        Ok(vec![Rc::new(cancellation_record(true))]),
    ]);
    let mut recipient_port = recipient_port();
    recipient_port.fail_load = true;
    let mut recipient = WsfNotificationActorComposition::new(recipient_port);
    block_on(recipient.send_cancellations(&mut recipient_source))
        .expect("first observation does not dispatch");
    assert!(matches!(
        block_on(recipient.send_cancellations(&mut recipient_source)),
        Err(WsfCancellationActorCompositionError::Actor(
            WsfCancellationNotificationError::Dispatch(
                crate::jobs::wsf_notification_dispatch::WsfNotificationDispatchError::Recipients(
                    WsfCancellationActorPortError::Recipients(
                        WsfNotificationRecipientsError::Load("recipient load")
                    )
                )
            )
        ))
    ));
}

/// preserve delay projection and lifecycle queue failures at their actual category boundaries.
#[test]
fn delay_projection_and_lifecycle_submit_failures_keep_typed_context() {
    let mut delay_source = Source::empty();
    delay_source.delay_projection_error = Some("timing");
    delay_source.delay.push_back(Ok(vec![delay_handle(17.0)]));
    let mut delay = WsfNotificationActorComposition::new(recipient_port());
    assert!(matches!(
        block_on(delay.send_delays(&mut delay_source)),
        Err(WsfDelayActorCompositionError::Actor(
            WsfDelayNotificationError::Projection(
                crate::jobs::wsf_delay_notifications::WsfDelayProjectionError {
                    source: "timing",
                    ..
                }
            )
        ))
    ));

    let mut lifecycle_source = Source::empty();
    lifecycle_source
        .lifecycle
        .push_back(Ok(lifecycle_snapshot()));
    let mut failing_port = recipient_port();
    failing_port.fail_submit = true;
    let mut lifecycle = WsfNotificationActorComposition::new(failing_port);
    assert!(matches!(
        block_on(lifecycle.send_sailing_lifecycle(&mut lifecycle_source)),
        Err(WsfLifecycleActorCompositionError::Actor(
            WsfSailingLifecycleNotificationError::Dispatch {
                source:
                    crate::jobs::wsf_notification_dispatch::WsfNotificationDispatchError::Push {
                        message_index: 0,
                        source: WsfNotificationRecipientsError::Submit("recipient submit"),
                    },
                ..
            }
        ))
    ));
    let port = lifecycle.into_recipient_port();
    assert_eq!(port.submitted_titles, ["Vessel has arrived"]);
    assert_eq!(
        port.effects
            .iter()
            .filter(|effect| effect.as_str() == "recipient:scan")
            .count(),
        1
    );
}
