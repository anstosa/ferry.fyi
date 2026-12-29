use super::*;
use crate::contract::VesselInfo;
use crate::jobs::{
    forecast_live_crossing::{ForecastLiveCrossing, LiveCrossingValue},
    push_queue_submit::{PushNotSubmittedReason, PushSendResult},
    wsf_notification_dispatch::{
        WsfCompletedOneTimeSailing, WsfNotificationChannel, WsfNotificationRecipientQuery,
    },
    wsf_public_schedule_record::{WsfPublicScheduleRecord, WsfPublicScheduleSlot},
    wsf_schedule_pair_refresh::WsfScheduleSlotVessel,
};
use std::{
    borrow::Cow,
    cell::Cell,
    collections::BTreeMap,
    future::{Future, ready},
    pin::Pin,
    rc::Rc,
    task::{Context, Poll, Waker},
};

const DATE: &str = "2026-07-05";
const DEPARTURE: f64 = 1_000.0;
const ARRIVAL: f64 = 2_600.0;

struct TerminalFixture {
    has_overhead_loading: bool,
    id: String,
    latitude: WsfTerminalCoordinatePresence,
    longitude: WsfTerminalCoordinatePresence,
    name: String,
    slug: String,
}

#[derive(Default)]
struct Cache {
    schedules: Vec<Rc<WsfPublicScheduleRecord>>,
    terminals: BTreeMap<String, TerminalFixture>,
    vessels: BTreeMap<String, Vessel>,
}

impl WsfSailingLifecycleCache for Cache {
    /// borrow fixture schedules in insertion order.
    fn schedules(&self) -> &[Rc<WsfPublicScheduleRecord>] {
        &self.schedules
    }

    /// borrow one fixture terminal projection.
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

    /// borrow one fixture vessel by its installed identifier.
    fn vessel(&self, vessel_id: &str) -> Option<WsfLifecycleVesselObservation> {
        self.vessels
            .get(vessel_id)
            .map(WsfLifecycleVesselObservation::from_contract)
    }
}

struct Clock {
    date_millis: i64,
    now: f64,
    service_dates: Vec<String>,
    service_date_calls: usize,
}

impl WsfSailingLifecycleClock for Clock {
    /// return the fixed projection clock.
    fn local_now_seconds(&mut self) -> f64 {
        self.now
    }

    /// return service dates in fixture call order.
    fn service_date(&mut self) -> String {
        let value = self
            .service_dates
            .get(self.service_date_calls)
            .cloned()
            .unwrap_or_else(|| DATE.to_owned());
        self.service_date_calls += 1;
        value
    }

    /// return the fixed per-event notification clock.
    fn date_now_millis(&mut self) -> i64 {
        self.date_millis
    }
}

#[derive(Default)]
struct Dispatch {
    cleanup: Vec<WsfCompletedOneTimeSailing>,
    queries: Vec<OwnedQuery>,
    refresh_after_first_push: Option<Rc<Cell<bool>>>,
    trace: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
struct OwnedQuery {
    body: String,
    channel: WsfNotificationChannel,
    date: String,
    departure_terminal_id: String,
    departure_times: Vec<f64>,
    one_time_only: bool,
    terminal_ids: Vec<String>,
    title: String,
    url: String,
}

impl WsfNotificationDispatchPort for Dispatch {
    type Error = &'static str;
    type Message = usize;

    /// capture the typed query and return two source-ordered recipients.
    fn query_recipients(
        &mut self,
        query: WsfNotificationRecipientQuery<'_>,
    ) -> impl Future<Output = Result<Vec<Self::Message>, Self::Error>> + '_ {
        self.trace.push("query".to_owned());
        self.queries.push(OwnedQuery {
            body: query.data.body.clone(),
            channel: query.channel,
            date: query.data.date.clone(),
            departure_terminal_id: query.departure_terminal_id.to_owned(),
            departure_times: query.departure_times.to_vec(),
            one_time_only: query.one_time_only,
            terminal_ids: query.terminal_ids.to_vec(),
            title: query.data.title.clone(),
            url: query.data.url.clone(),
        });
        ready(Ok(vec![0, 1]))
    }

    /// treat both synthetic provider outcomes as accepted shared-policy completions.
    fn submit_push(
        &mut self,
        message: Self::Message,
    ) -> impl Future<Output = Result<PushSendResult, Self::Error>> + '_ {
        self.trace.push(format!("push-{message}"));
        // expose a directory revision only after the first event starts awaiting pushes
        if let Some(refresh) = self.refresh_after_first_push.as_ref()
            && !refresh.get()
        {
            refresh.set(true);
        }
        let outcome = if message == 0 {
            PushSendResult::AcceptedByProvider
        } else {
            PushSendResult::NotSubmitted(PushNotSubmittedReason::Paused)
        };
        ready(Ok(outcome))
    }

    /// capture cleanup only after both push futures have completed.
    fn remove_completed_one_time_sailing(
        &mut self,
        completed: &WsfCompletedOneTimeSailing,
    ) -> impl Future<Output = Result<(), Self::Error>> + '_ {
        self.trace.push("cleanup".to_owned());
        self.cleanup.push(completed.clone());
        ready(Ok(()))
    }
}

struct FreshFormattingCache {
    fresh: Rc<Cell<bool>>,
    fresh_mate: TerminalFixture,
    inner: Cache,
}

impl WsfSailingLifecycleCache for FreshFormattingCache {
    /// borrow the two retained schedule slots without copying their source record
    fn schedules(&self) -> &[Rc<WsfPublicScheduleRecord>] {
        &self.inner.schedules
    }

    /// resolve the destination from the current directory revision on every call
    fn terminal(&self, terminal_id: &str) -> Option<WsfSailingLifecycleTerminal<'_>> {
        let terminal = if terminal_id == "5" && self.fresh.get() {
            &self.fresh_mate
        } else {
            self.inner.terminals.get(terminal_id)?
        };
        Some(WsfSailingLifecycleTerminal {
            has_overhead_loading: terminal.has_overhead_loading,
            id: Cow::Borrowed(&terminal.id),
            latitude: terminal.latitude,
            longitude: terminal.longitude,
            name: Cow::Borrowed(&terminal.name),
            slug: Cow::Borrowed(&terminal.slug),
        })
    }

    /// borrow each current vessel observation by the schedule slot identifier
    fn vessel(&self, vessel_id: &str) -> Option<WsfLifecycleVesselObservation> {
        self.inner
            .vessels
            .get(vessel_id)
            .map(WsfLifecycleVesselObservation::from_contract)
    }
}

/// build one terminal fixture with exact route copy fields.
fn terminal(
    id: &str,
    name: &str,
    slug: &str,
    latitude: f64,
    longitude: f64,
    has_overhead_loading: bool,
) -> TerminalFixture {
    TerminalFixture {
        has_overhead_loading,
        id: id.to_owned(),
        latitude: WsfTerminalCoordinatePresence::Value(latitude),
        longitude: WsfTerminalCoordinatePresence::Value(longitude),
        name: name.to_owned(),
        slug: slug.to_owned(),
    }
}

/// build a complete generated vessel with lifecycle fields supplied by each test.
fn vessel() -> Vessel {
    Vessel {
        abbreviation: "TOK".to_owned(),
        arriving_terminal_id: None,
        departing_terminal_id: Some(14.0),
        beam: String::new(),
        class_id: String::new(),
        departed_time: None,
        departure_delta: None,
        scheduled_departure_time: Some(DEPARTURE),
        gps_delay: None,
        docked_time: None,
        estimated_arrival_time: Some(ARRIVAL),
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
        speed: 0.0,
        tall_vehicle_capacity: 0.0,
        vessel_watch_url: String::new(),
        vehicle_capacity: 100.0,
        weight: 0.0,
        year_built: 0.0,
        year_rebuilt: None,
    }
}

/// build the actual generated directed schedule and slot shapes.
fn schedule() -> WsfPublicScheduleRecord {
    WsfPublicScheduleRecord {
        date: DATE.to_owned(),
        key: format!("14-5-{DATE}"),
        valid_range: None,
        slots: vec![WsfPublicScheduleSlot {
            allows_passengers: true,
            allows_vehicles: true,
            arrival_time: Some(ARRIVAL),
            cancellation_reason: None,
            crossing: Some(ForecastLiveCrossing {
                arrival_id: "5".to_owned(),
                departure_delta: Some(0.0),
                departure_id: "14".to_owned(),
                departure_time: DEPARTURE,
                drive_up_capacity: LiveCrossingValue::Value(20.0),
                capacity_report_updated_at: None,
                has_drive_up: LiveCrossingValue::Value(true),
                has_reservations: LiveCrossingValue::Value(false),
                is_cancelled: LiveCrossingValue::Value(false),
                reservable_capacity: LiveCrossingValue::Value(0.0),
                total_capacity: LiveCrossingValue::Value(100.0),
                vessel_id: Some(Some("68".to_owned())),
                vessel_name: Some(Some("Tokitae".to_owned())),
            }),
            estimate: None,
            estimate_capacity: None,
            has_passed: false,
            mate_id: "5".to_owned(),
            time: DEPARTURE,
            vessel: WsfScheduleSlotVessel::Cached(vessel()),
            vessel_position: None,
            tide: None,
            weather: None,
            wuid: "Sun-12-05".to_owned(),
        }],
        terminal_id: "14".to_owned(),
        mate_id: "5".to_owned(),
        source_updated_at: None,
        forecast_source_updated_at: None,
    }
}

/// install the directed route, terminal metadata, and current vessel observation.
fn cache(current_vessel: Vessel) -> Cache {
    let mut terminals = BTreeMap::new();
    terminals.insert(
        "14".to_owned(),
        terminal("14", "Mukilteo", "mukilteo", 47.95, -122.3, true),
    );
    terminals.insert(
        "5".to_owned(),
        terminal("5", "Clinton", "clinton", 47.97, -122.35, false),
    );
    let mut vessels = BTreeMap::new();
    vessels.insert("68".to_owned(), current_vessel);
    Cache {
        schedules: vec![Rc::new(schedule())],
        terminals,
        vessels,
    }
}

#[test]
fn events_mark_in_source_order_deduplicate_and_clear_after_inactivity() {
    let mut current = vessel();
    current.is_at_dock = Some(true);
    current.docked_time = Some(1_050.0);
    current.departed_time = Some(1_040.0);
    current.estimated_arrival_time = Some(1_300.0);
    let cache = cache(current);
    let mut state = WsfSailingLifecycleNotificationState::new();

    let first = state
        .collect_events(&cache, 1_100.0, || DATE.to_owned())
        .unwrap();
    let duplicate = state
        .collect_events(&cache, 1_100.0, || DATE.to_owned())
        .unwrap();
    let inactive = state
        .collect_events(&cache, 1_100.0, || "2026-07-06".to_owned())
        .unwrap();
    let repeated = state
        .collect_events(&cache, 1_100.0, || DATE.to_owned())
        .unwrap();

    assert_eq!(
        first
            .iter()
            .map(|event| event.event_type)
            .collect::<Vec<_>>(),
        vec![
            WsfSailingLifecycleEventType::PrepareBoard,
            WsfSailingLifecycleEventType::Departed,
            WsfSailingLifecycleEventType::PrepareDisembark,
        ]
    );
    assert_eq!(&duplicate, &first[2..]);
    assert!(inactive.is_empty());
    assert_eq!(repeated.len(), 3);
    assert_eq!(state.active_key_count(), 1);
}

#[test]
fn current_vessel_timestamp_and_location_override_slot_fallback() {
    let mut current = vessel();
    current.is_at_dock = Some(true);
    current.arriving_terminal_id = Some(5.0);
    current.departing_terminal_id = None;
    current.docked_time = Some(2_900.0);
    current.estimated_arrival_time = Some(2_600.0);
    let cache = cache(current);
    let mut state = WsfSailingLifecycleNotificationState::new();

    let events = state
        .collect_events(&cache, 2_901.0, || DATE.to_owned())
        .unwrap();

    assert_eq!(events.len(), 1);
    assert_eq!(events[0].event_type, WsfSailingLifecycleEventType::Arrived);
    assert_eq!(events[0].docked_time, Some(2_900.0));
    assert_eq!(events[0].estimated_arrival_time, Some(2_600.0));
    assert_eq!(
        normalize_timestamp_seconds(Some(1_800_000_000_499.0)),
        Some(1_800_000_000.0)
    );
}

#[test]
fn nullable_crossing_and_provider_fallback_do_not_invent_vessel_observations() {
    let mut cache = cache(vessel());
    cache.vessels.clear();
    let slot = &mut Rc::make_mut(&mut cache.schedules[0]).slots[0];
    slot.crossing.as_mut().unwrap().is_cancelled = LiveCrossingValue::Null;
    slot.vessel = WsfScheduleSlotVessel::Fallback {
        abbreviation: "TOK".to_owned(),
        id: "68".to_owned(),
        name: "Tokitae".to_owned(),
        speed: 0.0,
        tall_vehicle_capacity: 0.0,
        vehicle_capacity: 100.0,
        vessel_watch_url: String::new(),
    };
    let mut state = WsfSailingLifecycleNotificationState::new();

    let fallback_events = state
        .collect_events(&cache, 1_100.0, || DATE.to_owned())
        .unwrap();
    Rc::make_mut(&mut cache.schedules[0]).slots[0]
        .crossing
        .as_mut()
        .unwrap()
        .is_cancelled = LiveCrossingValue::Value(true);
    let cancelled_events = state
        .collect_events(&cache, 1_100.0, || DATE.to_owned())
        .unwrap();

    assert!(fallback_events.is_empty());
    assert!(cancelled_events.is_empty());
}

#[test]
fn dispatch_formats_arrival_and_cleans_up_after_all_ignored_push_outcomes() {
    let mut current = vessel();
    current.is_at_dock = Some(true);
    current.arriving_terminal_id = Some(5.0);
    current.departing_terminal_id = None;
    current.docked_time = Some(ARRIVAL + 5.0 * 60.0);
    current.estimated_arrival_time = None;
    let cache = cache(current);
    let mut state = WsfSailingLifecycleNotificationState::new();
    let mut clock = Clock {
        date_millis: 1_800_000_999_999,
        now: ARRIVAL + 6.0 * 60.0,
        service_dates: vec![DATE.to_owned()],
        service_date_calls: 0,
    };
    let base_url = WsfSailingLifecycleBaseUrl::new("https://ferry.fyi").unwrap();
    let mut dispatch = Dispatch::default();

    let report = block_on(send_wsf_sailing_lifecycle_notifications(
        &mut state,
        &cache,
        &mut clock,
        &base_url,
        &mut dispatch,
    ))
    .unwrap();

    assert_eq!(
        report,
        WsfSailingLifecycleNotificationReport {
            cleanup_completed: 1,
            events_marked: 1,
            events_skipped_missing_route: 0,
            messages_awaited: 2,
        }
    );
    assert_eq!(dispatch.trace, ["query", "push-0", "push-1", "cleanup"]);
    assert_eq!(dispatch.queries.len(), 1);
    assert_eq!(
        dispatch.queries[0],
        OwnedQuery {
            body: "Tokitae arrived 5 mins late.".to_owned(),
            channel: WsfNotificationChannel::SailingLifecycle,
            date: "1800000999".to_owned(),
            departure_terminal_id: "14".to_owned(),
            departure_times: vec![DEPARTURE],
            one_time_only: true,
            terminal_ids: vec!["14".to_owned(), "5".to_owned()],
            title: "Vessel has arrived".to_owned(),
            url: format!("https://ferry.fyi/mukilteo/clinton?date={DATE}&sailing=1000&tab=sailing"),
        }
    );
    assert_eq!(
        dispatch.cleanup,
        [WsfCompletedOneTimeSailing {
            route_key: "14:5".to_owned(),
            sailing_time: DEPARTURE,
            terminal_id: "14".to_owned(),
        }]
    );
}

#[test]
fn later_event_formatting_rereads_directory_after_prior_push_awaits() {
    let mut current = vessel();
    current.is_at_dock = Some(true);
    current.arriving_terminal_id = Some(5.0);
    current.departing_terminal_id = None;
    current.docked_time = Some(ARRIVAL + 5.0 * 60.0);
    current.estimated_arrival_time = None;
    let mut inner = cache(current.clone());
    let record = Rc::make_mut(&mut inner.schedules[0]);
    let mut second = record.slots[0].clone();
    second.time = DEPARTURE + 100.0;
    second.arrival_time = Some(ARRIVAL + 100.0);
    let WsfScheduleSlotVessel::Cached(second_fallback) = &mut second.vessel else {
        panic!("fixture slot must retain its cached vessel")
    };
    second_fallback.id = "69".to_owned();
    second_fallback.name = "Kitsap".to_owned();
    record.slots.push(second);
    current.id = "69".to_owned();
    current.name = "Kitsap".to_owned();
    inner.vessels.insert("69".to_owned(), current);
    let fresh = Rc::new(Cell::new(false));
    let cache = FreshFormattingCache {
        fresh: fresh.clone(),
        fresh_mate: terminal("5", "Fresh Clinton", "fresh-clinton", 47.97, -122.35, false),
        inner,
    };
    let mut state = WsfSailingLifecycleNotificationState::new();
    let mut clock = Clock {
        date_millis: 1_800_000_999_999,
        now: ARRIVAL + 6.0 * 60.0,
        service_dates: vec![DATE.to_owned()],
        service_date_calls: 0,
    };
    let base_url = WsfSailingLifecycleBaseUrl::new("https://ferry.fyi").unwrap();
    let mut dispatch = Dispatch {
        refresh_after_first_push: Some(fresh),
        ..Dispatch::default()
    };

    let report = block_on(send_wsf_sailing_lifecycle_notifications(
        &mut state,
        &cache,
        &mut clock,
        &base_url,
        &mut dispatch,
    ))
    .unwrap();

    assert_eq!(report.events_marked, 2);
    assert_eq!(report.messages_awaited, 4);
    assert_eq!(report.cleanup_completed, 2);
    assert_eq!(dispatch.queries.len(), 2);
    assert_eq!(
        dispatch.queries[0].url,
        format!("https://ferry.fyi/mukilteo/clinton?date={DATE}&sailing=1000&tab=sailing")
    );
    assert_eq!(
        dispatch.queries[1].url,
        format!("https://ferry.fyi/mukilteo/fresh-clinton?date={DATE}&sailing=1100&tab=sailing")
    );
}

#[test]
fn boarding_copy_uses_overhead_loading_and_marks_before_recipient_failure() {
    struct RejectingDispatch {
        calls: usize,
    }

    impl WsfNotificationDispatchPort for RejectingDispatch {
        type Error = &'static str;
        type Message = ();

        /// reject recipient lookup after capturing the one attempted event.
        fn query_recipients(
            &mut self,
            query: WsfNotificationRecipientQuery<'_>,
        ) -> impl Future<Output = Result<Vec<Self::Message>, Self::Error>> + '_ {
            self.calls += 1;
            assert_eq!(query.data.title, "Prepare to board");
            assert_eq!(
                query.data.body,
                "Tokitae has docked. Return to your vehicle. Walk-on passengers should report to the overhead passenger loading area."
            );
            ready(Err("recipients"))
        }

        /// no push can begin after recipient rejection.
        fn submit_push(
            &mut self,
            _message: Self::Message,
        ) -> impl Future<Output = Result<PushSendResult, Self::Error>> + '_ {
            ready(Ok(PushSendResult::AcceptedByProvider))
        }

        /// no cleanup can begin for a boarding event.
        fn remove_completed_one_time_sailing(
            &mut self,
            _completed: &WsfCompletedOneTimeSailing,
        ) -> impl Future<Output = Result<(), Self::Error>> + '_ {
            ready(Ok(()))
        }
    }

    let mut current = vessel();
    current.is_at_dock = Some(true);
    current.docked_time = Some(1_050.0);
    current.estimated_arrival_time = Some(2_000.0);
    let cache = cache(current);
    let mut state = WsfSailingLifecycleNotificationState::new();
    let mut clock = Clock {
        date_millis: 1_800_000_000_000,
        now: 1_100.0,
        service_dates: vec![DATE.to_owned(), DATE.to_owned()],
        service_date_calls: 0,
    };
    let base_url = WsfSailingLifecycleBaseUrl::new("https://ferry.fyi").unwrap();
    let mut dispatch = RejectingDispatch { calls: 0 };

    let first = block_on(send_wsf_sailing_lifecycle_notifications(
        &mut state,
        &cache,
        &mut clock,
        &base_url,
        &mut dispatch,
    ));
    let second = block_on(send_wsf_sailing_lifecycle_notifications(
        &mut state,
        &cache,
        &mut clock,
        &base_url,
        &mut dispatch,
    ));

    assert!(matches!(
        first,
        Err(WsfSailingLifecycleNotificationError::Dispatch {
            event_index: 0,
            source: WsfNotificationDispatchError::Recipients("recipients"),
        })
    ));
    assert_eq!(second.unwrap().events_marked, 0);
    assert_eq!(dispatch.calls, 1);
}

#[test]
fn url_domain_rejects_ambiguous_base_and_slug_inputs() {
    assert_eq!(
        WsfSailingLifecycleBaseUrl::new("https://ferry.fyi/"),
        Err(WsfSailingLifecycleUrlError::InvalidBaseUrl)
    );
    assert_eq!(
        WsfSailingLifecycleBaseUrl::new("javascript:alert(1)"),
        Err(WsfSailingLifecycleUrlError::InvalidBaseUrl)
    );
    assert_eq!(
        WsfSailingLifecycleBaseUrl::new("https://user@ferry.fyi"),
        Err(WsfSailingLifecycleUrlError::InvalidBaseUrl)
    );
    assert_eq!(
        WsfSailingLifecycleBaseUrl::new("https://ferry.fyi:443"),
        Err(WsfSailingLifecycleUrlError::InvalidBaseUrl)
    );
    assert_eq!(
        WsfSailingLifecycleBaseUrl::new("http://127.1:4040"),
        Err(WsfSailingLifecycleUrlError::InvalidBaseUrl)
    );

    let mut cache = cache(vessel());
    cache.terminals.get_mut("14").unwrap().slug = "mukilteo?x".to_owned();
    let event = WsfSailingLifecycleEvent {
        arrival_time: Some(ARRIVAL),
        departed_time: None,
        docked_time: None,
        estimated_arrival_time: Some(ARRIVAL),
        key: "14:5:1000:68".to_owned(),
        mate_id: "5".to_owned(),
        route_date: DATE.to_owned(),
        terminal_id: "14".to_owned(),
        time: DEPARTURE,
        event_type: WsfSailingLifecycleEventType::Departed,
        vessel_id: "68".to_owned(),
        vessel_name: "Tokitae".to_owned(),
    };
    let base = WsfSailingLifecycleBaseUrl::new("https://ferry.fyi").unwrap();
    assert_eq!(
        format_wsf_sailing_lifecycle_notification(&cache, &base, &event),
        Err(WsfSailingLifecycleUrlError::InvalidSlug)
    );
}

/// poll one immediately-ready fixture future without a runtime dependency.
fn block_on<F: Future>(future: F) -> F::Output {
    let mut context = Context::from_waker(Waker::noop());
    let mut future = std::pin::pin!(future);
    // fixture futures must never yield pending without arranging a wake
    loop {
        match Pin::as_mut(&mut future).poll(&mut context) {
            Poll::Ready(output) => return output,
            Poll::Pending => std::thread::yield_now(),
        }
    }
}

/// Read actual live current Vessel models while retaining the existing schedule fixture.
struct LiveCurrentCache<'a> {
    fixture: &'a Cache,
    live: &'a crate::jobs::wsf_vessel_model_cache::WsfVesselModelCache,
}

impl WsfSailingLifecycleCache for LiveCurrentCache<'_> {
    /// Retain source schedule order without replacing the fixture's stale slot vessel.
    fn schedules(&self) -> &[Rc<WsfPublicScheduleRecord>] {
        &self.fixture.schedules
    }

    /// Resolve current terminal metadata at the same source lookup.
    fn terminal(&self, terminal_id: &str) -> Option<WsfSailingLifecycleTerminal<'_>> {
        self.fixture.terminal(terminal_id)
    }

    /// Resolve the actual current publication even when public Vessel projection fails.
    fn vessel(&self, vessel_id: &str) -> Option<WsfLifecycleVesselObservation> {
        self.live
            .get(vessel_id)
            .map(|vessel| WsfLifecycleVesselObservation::current(&vessel))
    }
}

/// Construct a metadata-only model without inventing required numeric public values.
fn live_metadata(name: &str) -> crate::jobs::wsf_vessel_metadata_refresh::VesselMetadataRecord {
    use crate::jobs::wsf_vessel_metadata_refresh::{
        VesselMetadataRecord, WsfVesselMetadataNumber::Absent,
    };
    VesselMetadataRecord {
        abbreviation: "CH".to_owned(),
        beam: String::new(),
        class_id: "1".to_owned(),
        has_car_deck_restroom: false,
        has_elevator: false,
        has_galley: false,
        has_restroom: false,
        has_wifi: false,
        horsepower: Absent,
        id: "74".to_owned(),
        in_maintenance: false,
        in_service: true,
        info_ada: None,
        is_ada_accessible: true,
        length: String::new(),
        max_clearance: Absent,
        name: name.to_owned(),
        passenger_capacity: Absent,
        speed: Absent,
        tall_vehicle_capacity: Absent,
        vessel_watch_url: String::new(),
        vehicle_capacity: 0.0,
        weight: Absent,
        year_built: Absent,
        year_rebuilt: Absent,
    }
}

/// Construct the source's two retained same-object status assignments.
fn live_status(updated: bool) -> crate::jobs::wsf_vessel_status_projection::WsfVesselStatusUpdate {
    use crate::jobs::{
        wsf_short_refresh_json::WsfOptionalNullable::{Absent, Null, Value},
        wsf_vessel_status_projection::{WsfVesselStatusInfo, WsfVesselStatusUpdate},
    };
    WsfVesselStatusUpdate {
        arriving_terminal_id: if updated { Value(8) } else { Null },
        departing_terminal_id: if updated { 7 } else { 0 },
        departed_time: if updated { Value(1001.0) } else { Null },
        departure_delta: Value(0.0),
        scheduled_departure_time: 1000.0,
        gps_delay: if updated { Absent } else { Null },
        docked_time: if updated { Value(0) } else { Null },
        estimated_arrival_time: if updated { 1900.0 } else { 0.0 },
        heading: 0.0,
        id: "74".to_owned(),
        info: WsfVesselStatusInfo {
            ada: Absent,
            crossing: Absent,
        },
        is_at_dock: updated,
        location: if updated {
            MapPoint {
                latitude: 47.602,
                longitude: -122.339,
            }
        } else {
            MapPoint {
                latitude: 0.0,
                longitude: 0.0,
            }
        },
        mmsi: Absent,
        speed: 0.0,
        status_updated_at: 0,
        raw_source_status: None,
    }
}

/// Derive the exact source candidate values from the actual lifecycle actor.
fn live_candidate_trace(candidate: &WsfSailingLifecycleCandidate) -> String {
    // nullish source timestamps are explicit null in the differential observation
    let number =
        |value: Option<f64>| value.map_or_else(|| "null".to_owned(), |value| value.to_string());
    format!(
        "[{:?},{},{},{},{},{}]",
        candidate.vessel_name,
        number(candidate.departed_time),
        number(candidate.docked_time),
        number(candidate.estimated_arrival_time),
        candidate.is_at_departure_dock,
        candidate.is_at_arrival_dock
    )
}

/// An actual incomplete current Vessel suppresses the stale completed schedule model.
#[test]
fn current_partial_model_overrides_stale_schedule_lifecycle_observation() {
    use crate::jobs::wsf_vessel_model_cache::WsfVesselModelCache;

    let mut stale = vessel();
    stale.id = "74".to_owned();
    stale.name = "Stale schedule snapshot".to_owned();
    stale.arriving_terminal_id = Some(8.0);
    stale.departing_terminal_id = Some(7.0);
    stale.departed_time = Some(1001.0);
    stale.docked_time = Some(1900.0);
    stale.estimated_arrival_time = Some(1900.0);
    stale.is_at_dock = Some(true);
    stale.location = Some(MapPoint {
        latitude: 47.602,
        longitude: -122.339,
    });
    let mut schedule = schedule();
    schedule.date = "2026-11-24".to_owned();
    schedule.terminal_id = "7".to_owned();
    schedule.mate_id = "8".to_owned();
    schedule.slots[0].mate_id = "8".to_owned();
    schedule.slots[0].time = 1000.0;
    schedule.slots[0].arrival_time = Some(2000.0);
    schedule.slots[0].crossing = None;
    schedule.slots[0].vessel = WsfScheduleSlotVessel::Cached(stale);
    let fixture = Cache {
        schedules: vec![Rc::new(schedule)],
        terminals: BTreeMap::from([
            (
                "7".to_owned(),
                terminal("7", "Source", "source", 47.602, -122.339, false),
            ),
            (
                "8".to_owned(),
                terminal("8", "Mate", "mate", 47.81, -122.38, false),
            ),
        ]),
        vessels: BTreeMap::new(),
    };
    let mut live = WsfVesselModelCache::new();
    let current = live
        .get_or_create_metadata(live_metadata("Current metadata"))
        .unwrap()
        .vessel;
    assert!(current.public_vessel().is_err());
    let project = |live: &WsfVesselModelCache, now| {
        let cache = LiveCurrentCache {
            fixture: &fixture,
            live,
        };
        let schedule = &fixture.schedules[0];
        sailing_candidate(&cache, schedule, &schedule.slots[0], now)
            .unwrap()
            .unwrap()
    };
    let metadata = project(&live, 1000.0);
    assert_eq!(metadata.vessel_name, "Current metadata");
    assert_eq!(metadata.departed_time, None);
    assert_eq!(metadata.estimated_arrival_time, Some(2000.0));
    assert!(!metadata.is_at_departure_dock);
    assert!(!metadata.is_at_arrival_dock);
    live.update_status(&current, live_status(false)).unwrap();
    live.save(&current).unwrap();
    let falsey = project(&live, 1000.0);
    assert_eq!(falsey.estimated_arrival_time, Some(2000.0));
    assert!(!falsey.is_at_departure_dock);
    live.update_metadata(&current, live_metadata("Current status"))
        .unwrap();
    live.update_status(&current, live_status(true)).unwrap();
    live.save(&current).unwrap();
    let updated = project(&live, 1001.0);
    assert_eq!(updated.vessel_name, "Current status");
    assert_eq!(updated.departed_time, Some(1001.0));
    assert_eq!(updated.docked_time, None);
    assert_eq!(updated.estimated_arrival_time, Some(1900.0));
    assert!(updated.is_at_departure_dock);
    assert!(updated.is_at_arrival_dock);
    println!(
        "TRACE [\"lifecycle-current-model\",[{},{},{}]]",
        live_candidate_trace(&metadata),
        live_candidate_trace(&falsey),
        live_candidate_trace(&updated)
    );
}

/// preserve JavaScript coordinate coercion at the actual lifecycle distance predicate.
#[test]
fn terminal_distance_distinguishes_absent_null_and_zero() {
    let mut vessel = vessel();
    vessel.location = Some(MapPoint {
        latitude: 0.0,
        longitude: 0.0,
    });
    let projected = LifecycleVessel::Cached(&vessel);
    let observe = |latitude, longitude| {
        vessel_near_terminal(
            projected,
            WsfSailingLifecycleTerminal {
                has_overhead_loading: false,
                id: Cow::Borrowed("999"),
                latitude,
                longitude,
                name: Cow::Borrowed("Unknown"),
                slug: Cow::Borrowed("undefined"),
            },
        )
    };
    assert!(!observe(
        WsfTerminalCoordinatePresence::Absent,
        WsfTerminalCoordinatePresence::Null
    ));
    assert!(!observe(
        WsfTerminalCoordinatePresence::Null,
        WsfTerminalCoordinatePresence::Absent
    ));
    assert!(observe(
        WsfTerminalCoordinatePresence::Null,
        WsfTerminalCoordinatePresence::Value(0.0)
    ));
    assert!(observe(
        WsfTerminalCoordinatePresence::Value(0.0),
        WsfTerminalCoordinatePresence::Null
    ));
}
