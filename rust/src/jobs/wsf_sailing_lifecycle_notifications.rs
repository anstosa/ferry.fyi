//! project cached WSF sailings into lifecycle events and dispatch one-time notifications.

use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

use crate::contract::{MapPoint, Vessel};

use super::{
    wsf_lifecycle_vessel_observation::WsfLifecycleVesselObservation,
    wsf_notification_dispatch::{
        WsfArrivedOneTimeCleanup, WsfNotificationData, WsfNotificationDispatchError,
        WsfNotificationDispatchPort, WsfNotificationDispatchReport, WsfNotificationDispatchRequest,
        WsfNotificationRoute, dispatch_wsf_notification,
    },
    wsf_public_schedule_record::{WsfPublicScheduleRecord, WsfPublicScheduleSlot},
    wsf_schedule_pair_refresh::WsfScheduleSlotVessel,
    wsf_terminal_refresh::WsfTerminalCoordinatePresence,
};

#[path = "../../spikes/js_number_text.rs"]
mod js_number_text;

const ARRIVAL_DOCK_GRACE_SECONDS: f64 = 10.0 * 60.0;
const BOARDING_DOCK_GRACE_SECONDS: f64 = 10.0 * 60.0;
const DEPARTURE_GRACE_SECONDS: f64 = 10.0 * 60.0;
const DISEMBARK_ETA_SECONDS: f64 = 5.0 * 60.0;
const EARTH_RADIUS_MILES: f64 = 3_958.8;
const MAX_POST_ARRIVAL_SECONDS: f64 = 30.0 * 60.0;
const MAX_PRE_DEPARTURE_SECONDS: f64 = 3.0 * 60.0 * 60.0;
const NOTABLE_DELAY_SECONDS: f64 = 3.0 * 60.0;
const TERMINAL_DISTANCE_MILES: f64 = 0.35;

/// borrow the cached terminal fields read by lifecycle projection and copy formatting.
#[derive(Clone, Debug, PartialEq)]
pub struct WsfSailingLifecycleTerminal<'a> {
    pub has_overhead_loading: bool,
    pub id: Cow<'a, str>,
    pub latitude: WsfTerminalCoordinatePresence,
    pub longitude: WsfTerminalCoordinatePresence,
    pub name: Cow<'a, str>,
    pub slug: Cow<'a, str>,
}

/// read actual cached schedules, terminals, and current vessel observations.
pub trait WsfSailingLifecycleCache {
    /// borrow schedules in their installed cache order.
    fn schedules(&self) -> &[Rc<WsfPublicScheduleRecord>];

    /// borrow one current terminal model by its canonical identifier.
    fn terminal(&self, terminal_id: &str) -> Option<WsfSailingLifecycleTerminal<'_>>;

    /// borrow one current vessel model by its canonical identifier.
    fn vessel(&self, vessel_id: &str) -> Option<WsfLifecycleVesselObservation>;
}

/// preserve source clock reads without choosing a runtime clock implementation.
pub trait WsfSailingLifecycleClock {
    /// read local epoch seconds once before candidate projection.
    fn local_now_seconds(&mut self) -> f64;

    /// recompute the WSF service date for each cached schedule.
    fn service_date(&mut self) -> String;

    /// read `Date.now()` once for each formatted subscription query.
    fn date_now_millis(&mut self) -> i64;
}

/// name each source lifecycle event in its fixed evaluation order.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum WsfSailingLifecycleEventType {
    PrepareBoard,
    Departed,
    PrepareDisembark,
    Arrived,
}

impl WsfSailingLifecycleEventType {
    /// return the canonical TypeScript event literal.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PrepareBoard => "prepare-board",
            Self::Departed => "departed",
            Self::PrepareDisembark => "prepare-disembark",
            Self::Arrived => "arrived",
        }
    }
}

/// own the exact source event evidence before subscription lookup.
#[derive(Clone, Debug, PartialEq)]
pub struct WsfSailingLifecycleEvent {
    pub arrival_time: Option<f64>,
    pub departed_time: Option<f64>,
    pub docked_time: Option<f64>,
    pub estimated_arrival_time: Option<f64>,
    pub key: String,
    pub mate_id: String,
    pub route_date: String,
    pub terminal_id: String,
    pub time: f64,
    pub event_type: WsfSailingLifecycleEventType,
    pub vessel_id: String,
    pub vessel_name: String,
}

#[derive(Clone, Debug, PartialEq)]
struct WsfSailingLifecycleCandidate {
    arrival_time: Option<f64>,
    departed_time: Option<f64>,
    docked_time: Option<f64>,
    estimated_arrival_time: Option<f64>,
    is_at_arrival_dock: bool,
    is_at_departure_dock: bool,
    key: String,
    mate_id: String,
    route_date: String,
    terminal_id: String,
    time: f64,
    vessel_id: String,
    vessel_name: String,
}

/// retain marked lifecycle events across refreshes and remove inactive sailing keys.
#[derive(Clone, Default)]
pub struct WsfSailingLifecycleNotificationState {
    sent_by_key: BTreeMap<String, BTreeSet<WsfSailingLifecycleEventType>>,
}

impl WsfSailingLifecycleNotificationState {
    /// construct empty in-memory lifecycle deduplication state.
    pub const fn new() -> Self {
        Self {
            sent_by_key: BTreeMap::new(),
        }
    }

    /// clear all marked lifecycle events.
    pub fn reset(&mut self) {
        self.sent_by_key.clear();
    }

    /// report the number of active sailing identities retained for deduplication.
    pub fn active_key_count(&self) -> usize {
        self.sent_by_key.len()
    }

    /// project and mark source-ordered events before any notification I/O begins.
    pub fn collect_events<C, F>(
        &mut self,
        cache: &C,
        now: f64,
        mut service_date: F,
    ) -> Result<Vec<WsfSailingLifecycleEvent>, WsfSailingLifecycleProjectionError>
    where
        C: WsfSailingLifecycleCache,
        F: FnMut() -> String,
    {
        let mut active_keys = BTreeSet::new();
        let mut events = Vec::new();
        // preserve cached schedule order and the source's per-schedule date read
        for schedule in cache.schedules() {
            // skip schedules outside the service date observed for this iteration
            if schedule.date != service_date() {
                continue;
            }
            // preserve slot order within each directed schedule
            for slot in &schedule.slots {
                let Some(candidate) = sailing_candidate(cache, schedule, slot, now)? else {
                    continue;
                };
                active_keys.insert(candidate.key.clone());
                self.collect_candidate_events(&candidate, now, &mut events);
            }
        }
        // remove deduplication state once its sailing leaves the active window
        self.sent_by_key.retain(|key, _| active_keys.contains(key));
        Ok(events)
    }

    /// Evaluate four phases in source order and mark only boarding and departure.
    fn collect_candidate_events(
        &mut self,
        candidate: &WsfSailingLifecycleCandidate,
        now: f64,
        events: &mut Vec<WsfSailingLifecycleEvent>,
    ) {
        let recent_docking = candidate.docked_time.is_some_and(|docked_time| {
            now >= docked_time && now - docked_time <= ARRIVAL_DOCK_GRACE_SECONDS
        });
        let recent_departure = candidate.departed_time.is_some_and(|departed_time| {
            now >= departed_time && now - departed_time <= DEPARTURE_GRACE_SECONDS
        });
        let eta_seconds = candidate
            .estimated_arrival_time
            .filter(|value| js_truthy_number(*value))
            .map(|arrival_time| arrival_time - now);
        // mark boarding before later predicates and before any eventual dispatch
        if candidate.is_at_departure_dock
            && recent_docking
            && self.mark_once(candidate, WsfSailingLifecycleEventType::PrepareBoard)
        {
            events.push(create_event(
                candidate,
                WsfSailingLifecycleEventType::PrepareBoard,
            ));
        }
        // mark departure second without waiting for boarding dispatch
        if recent_departure && self.mark_once(candidate, WsfSailingLifecycleEventType::Departed) {
            events.push(create_event(
                candidate,
                WsfSailingLifecycleEventType::Departed,
            ));
        }
        // still-valid disembark evidence remains repeatable until durable staging
        if eta_seconds.is_some_and(|eta| (0.0..=DISEMBARK_ETA_SECONDS).contains(&eta))
            && !candidate.is_at_arrival_dock
        {
            events.push(create_event(
                candidate,
                WsfSailingLifecycleEventType::PrepareDisembark,
            ));
        }
        // committed phase and per-device intent state own arrival deduplication
        if candidate.is_at_arrival_dock && recent_docking {
            events.push(create_event(
                candidate,
                WsfSailingLifecycleEventType::Arrived,
            ));
        }
    }

    /// insert one event marker and report whether this refresh owns its first send.
    fn mark_once(
        &mut self,
        candidate: &WsfSailingLifecycleCandidate,
        event_type: WsfSailingLifecycleEventType,
    ) -> bool {
        self.sent_by_key
            .entry(candidate.key.clone())
            .or_default()
            .insert(event_type)
    }
}

/// hold one reviewed absolute base URL without silently normalizing unsafe input.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WsfSailingLifecycleBaseUrl(String);

impl WsfSailingLifecycleBaseUrl {
    /// accept an absolute canonical HTTP(S) base without query, fragment, or trailing slash.
    pub fn new(value: &str) -> Result<Self, WsfSailingLifecycleUrlError> {
        let (scheme, authority) = if let Some(authority) = value.strip_prefix("https://") {
            ("https", authority)
        } else if let Some(authority) = value.strip_prefix("http://") {
            ("http", authority)
        } else {
            return Err(WsfSailingLifecycleUrlError::InvalidBaseUrl);
        };
        // reject values that `URL` would reinterpret beyond the reviewed source domain
        if !valid_origin_authority(scheme, authority)
            || value
                .bytes()
                .any(|byte| byte.is_ascii_whitespace() || byte.is_ascii_control())
        {
            return Err(WsfSailingLifecycleUrlError::InvalidBaseUrl);
        }
        Ok(Self(value.to_owned()))
    }

    /// borrow the validated source base URL.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// name local formatting values that cannot be represented without URL reinterpretation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfSailingLifecycleUrlError {
    InvalidBaseUrl,
    InvalidRouteDate,
    InvalidSlug,
    NumberFormatting,
}

/// distinguish projection formatter refusal from an awaited shared-dispatch failure.
#[derive(Debug, PartialEq)]
pub enum WsfSailingLifecycleNotificationError<E> {
    Projection(WsfSailingLifecycleProjectionError),
    Url {
        event_index: usize,
        source: WsfSailingLifecycleUrlError,
    },
    Dispatch {
        event_index: usize,
        source: WsfNotificationDispatchError<E>,
    },
}

/// retain the exact JavaScript number formatter's bounded failure.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfSailingLifecycleProjectionError {
    NumberFormatting,
}

/// report aggregate source-ordered event and shared-dispatch completions.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WsfSailingLifecycleNotificationReport {
    pub cleanup_completed: usize,
    pub events_marked: usize,
    pub events_skipped_missing_route: usize,
    pub messages_awaited: usize,
}

/// collect all marked events, then dispatch each formatted request serially.
pub async fn send_wsf_sailing_lifecycle_notifications<C, K, P>(
    state: &mut WsfSailingLifecycleNotificationState,
    cache: &C,
    clock: &mut K,
    base_url: &WsfSailingLifecycleBaseUrl,
    port: &mut P,
) -> Result<WsfSailingLifecycleNotificationReport, WsfSailingLifecycleNotificationError<P::Error>>
where
    C: WsfSailingLifecycleCache,
    K: WsfSailingLifecycleClock,
    P: WsfNotificationDispatchPort,
{
    let now = clock.local_now_seconds();
    let events = state
        .collect_events(cache, now, || clock.service_date())
        .map_err(WsfSailingLifecycleNotificationError::Projection)?;
    let events_marked = events.len();
    let mut report = WsfSailingLifecycleNotificationReport {
        cleanup_completed: 0,
        events_marked,
        events_skipped_missing_route: 0,
        messages_awaited: 0,
    };
    // preserve event order and await one complete category dispatch at a time
    for (event_index, event) in events.iter().enumerate() {
        let Some(content) = format_wsf_sailing_lifecycle_notification(cache, base_url, event)
            .map_err(|source| WsfSailingLifecycleNotificationError::Url {
                event_index,
                source,
            })?
        else {
            report.events_skipped_missing_route += 1;
            continue;
        };
        let request = lifecycle_dispatch_request(event, content, clock.date_now_millis());
        let WsfNotificationDispatchReport {
            cleanup_completed,
            messages_awaited,
        } = dispatch_wsf_notification(&request, port)
            .await
            .map_err(|source| WsfSailingLifecycleNotificationError::Dispatch {
                event_index,
                source,
            })?;
        report.messages_awaited += messages_awaited;
        report.cleanup_completed += usize::from(cleanup_completed);
    }
    Ok(report)
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct WsfSailingLifecycleContent {
    body: String,
    title: String,
    url: String,
}

/// format exact lifecycle copy and its validated canonical sailing URL.
fn format_wsf_sailing_lifecycle_notification<C: WsfSailingLifecycleCache>(
    cache: &C,
    base_url: &WsfSailingLifecycleBaseUrl,
    event: &WsfSailingLifecycleEvent,
) -> Result<Option<WsfSailingLifecycleContent>, WsfSailingLifecycleUrlError> {
    let terminal = cache.terminal(&event.terminal_id);
    let mate = cache.terminal(&event.mate_id);
    // preserve both source lookups before the combined route-data guard
    let (Some(terminal), Some(mate)) = (terminal, mate) else {
        return Ok(None);
    };
    let url = sailing_url(base_url, terminal.slug.as_ref(), mate.slug.as_ref(), event)?;
    let content = match event.event_type {
        WsfSailingLifecycleEventType::PrepareBoard => {
            let walk_on_target = if terminal.has_overhead_loading {
                "the overhead passenger loading area"
            } else {
                "the dock"
            };
            WsfSailingLifecycleContent {
                body: format!(
                    "{} has docked. Return to your vehicle. Walk-on passengers should report to {walk_on_target}.",
                    event.vessel_name
                ),
                title: "Prepare to board".to_owned(),
                url,
            }
        }
        WsfSailingLifecycleEventType::Departed => {
            let delay = event
                .departed_time
                .filter(|value| js_truthy_number(*value))
                .map(|departure| departure - event.time);
            WsfSailingLifecycleContent {
                body: format!(
                    "{} departed {}.",
                    event.vessel_name,
                    delay_description(delay)
                ),
                title: "Vessel has departed".to_owned(),
                url,
            }
        }
        WsfSailingLifecycleEventType::PrepareDisembark => {
            let walk_on_target = if mate.has_overhead_loading {
                "the front of the passenger cabin"
            } else {
                "the front of the car deck"
            };
            WsfSailingLifecycleContent {
                body: format!(
                    "{} is about 5 mins from {}. Return to your vehicle. Walk-on passengers should report to {walk_on_target}.",
                    event.vessel_name, mate.name
                ),
                title: "Prepare to disembark".to_owned(),
                url,
            }
        }
        WsfSailingLifecycleEventType::Arrived => {
            let delay = match (event.docked_time, event.arrival_time) {
                (Some(docked), Some(arrival))
                    if js_truthy_number(docked) && js_truthy_number(arrival) =>
                {
                    Some(docked - arrival)
                }
                _ => None,
            };
            WsfSailingLifecycleContent {
                body: format!(
                    "{} arrived {}.",
                    event.vessel_name,
                    delay_description(delay)
                ),
                title: "Vessel has arrived".to_owned(),
                url,
            }
        }
    };
    Ok(Some(content))
}

/// Build one inert lifecycle candidate without resolving any destinations.
pub fn project_wsf_sailing_lifecycle_request<C: WsfSailingLifecycleCache, K: WsfSailingLifecycleClock>(
    cache: &C,
    clock: &mut K,
    base_url: &WsfSailingLifecycleBaseUrl,
    event: &WsfSailingLifecycleEvent,
) -> Result<Option<WsfNotificationDispatchRequest>, WsfSailingLifecycleUrlError> {
    Ok(format_wsf_sailing_lifecycle_notification(cache, base_url, event)?
        .map(|content| lifecycle_dispatch_request(event, content, clock.date_now_millis())))
}

/// build one typed lifecycle query with optional arrived-sailing cleanup.
fn lifecycle_dispatch_request(
    event: &WsfSailingLifecycleEvent,
    content: WsfSailingLifecycleContent,
    date_now_millis: i64,
) -> WsfNotificationDispatchRequest {
    WsfNotificationDispatchRequest::Lifecycle {
        arrived_cleanup: (event.event_type == WsfSailingLifecycleEventType::Arrived).then(|| {
            WsfArrivedOneTimeCleanup {
                sailing_time: event.time,
                terminal_id: event.terminal_id.clone(),
            }
        }),
        data: WsfNotificationData {
            body: content.body,
            date: date_now_millis.div_euclid(1_000).to_string(),
            terminal_id: event.terminal_id.clone(),
            title: content.title,
            url: content.url,
        },
        route: WsfNotificationRoute {
            departure_terminal_id: event.terminal_id.clone(),
            departure_times: vec![event.time],
            terminal_ids: vec![event.terminal_id.clone(), event.mate_id.clone()],
        },
    }
}

/// build a candidate from one non-cancelled active slot and current cache context.
fn sailing_candidate<C: WsfSailingLifecycleCache>(
    cache: &C,
    schedule: &WsfPublicScheduleRecord,
    slot: &WsfPublicScheduleSlot,
    now: f64,
) -> Result<Option<WsfSailingLifecycleCandidate>, WsfSailingLifecycleProjectionError> {
    // cancelled crossings never participate in lifecycle state
    if slot
        .crossing
        .as_ref()
        .is_some_and(|crossing| crossing.is_cancelled.is_truthy())
    {
        return Ok(None);
    }
    let terminal = cache.terminal(&schedule.terminal_id);
    let mate = cache.terminal(&schedule.mate_id);
    let slot_vessel = LifecycleVessel::from_slot(&slot.vessel);
    let current_vessel = cache.vessel(slot_vessel.id());
    // an incomplete current model still wins over the stale complete schedule snapshot
    let vessel = current_vessel
        .as_ref()
        .map(LifecycleVessel::Current)
        .unwrap_or(slot_vessel);
    // preserve all three source lookups before the combined route-data guard
    let (Some(terminal), Some(mate)) = (terminal, mate) else {
        return Ok(None);
    };
    if vessel.id().is_empty() {
        return Ok(None);
    }
    let estimated_arrival_time = estimated_arrival_time(slot, vessel);
    let window_start = slot.time - MAX_PRE_DEPARTURE_SECONDS;
    let window_end = estimated_arrival_time.unwrap_or(slot.time) + MAX_POST_ARRIVAL_SECONDS;
    // inactive sailings do not retain deduplication state
    if now < window_start || now > window_end {
        return Ok(None);
    }
    let time_text = js_number_text::number_to_string(slot.time)
        .map_err(|_| WsfSailingLifecycleProjectionError::NumberFormatting)?;
    Ok(Some(WsfSailingLifecycleCandidate {
        arrival_time: normalize_timestamp_seconds(slot.arrival_time),
        departed_time: normalize_timestamp_seconds(vessel.departed_time()),
        docked_time: normalize_timestamp_seconds(vessel.docked_time()),
        estimated_arrival_time,
        is_at_arrival_dock: is_at_arrival_dock(vessel, mate, slot.time, now),
        is_at_departure_dock: is_at_departure_dock(vessel, terminal, slot.time, now),
        key: format!(
            "{}:{}:{}:{}",
            schedule.terminal_id,
            schedule.mate_id,
            time_text.as_str(),
            slot_vessel.id()
        ),
        mate_id: schedule.mate_id.clone(),
        route_date: schedule.date.clone(),
        terminal_id: schedule.terminal_id.clone(),
        time: slot.time,
        vessel_id: vessel.id().to_owned(),
        vessel_name: vessel.name().to_owned(),
    }))
}

/// normalize optional WSF milliseconds with JavaScript truthiness and rounding.
fn normalize_timestamp_seconds(time: Option<f64>) -> Option<f64> {
    let time = time.filter(|value| js_truthy_number(*value))?;
    // milliseconds are rounded to the nearest whole source second
    if time > 100_000_000_000.0 {
        return Some((time / 1_000.0).round());
    }
    Some(time)
}

/// select current vessel ETA, GPS projection, or scheduled arrival in source order.
fn estimated_arrival_time(
    slot: &WsfPublicScheduleSlot,
    vessel: LifecycleVessel<'_>,
) -> Option<f64> {
    let vessel_eta = normalize_timestamp_seconds(vessel.estimated_arrival_time());
    // a truthy provider ETA wins before GPS and schedule projections
    if vessel_eta.is_some_and(js_truthy_number) {
        return vessel_eta;
    }
    // any present GPS detail supplies its projected scheduled arrival
    if let Some(gps_delay) = vessel.gps_delay() {
        return Some(gps_delay.signals.scheduled_arrival_time + gps_delay.delay_seconds);
    }
    normalize_timestamp_seconds(slot.arrival_time)
}

/// test current departure-dock identity, grace window, and location fallback.
fn is_at_departure_dock(
    vessel: LifecycleVessel<'_>,
    terminal: WsfSailingLifecycleTerminal<'_>,
    departure_time: f64,
    now: f64,
) -> bool {
    // a false or missing dock flag cannot establish departure boarding
    if vessel.is_at_dock() != Some(true) {
        return false;
    }
    // boarding closes ten minutes after scheduled departure
    if now > departure_time + BOARDING_DOCK_GRACE_SECONDS {
        return false;
    }
    vessel_terminal_ids_include(vessel, terminal.id.as_ref())
        || vessel_near_terminal(vessel, terminal)
}

/// test current arrival-dock identity after the scheduled departure boundary.
fn is_at_arrival_dock(
    vessel: LifecycleVessel<'_>,
    mate: WsfSailingLifecycleTerminal<'_>,
    departure_time: f64,
    now: f64,
) -> bool {
    // a false or missing dock flag cannot establish arrival
    if vessel.is_at_dock() != Some(true) {
        return false;
    }
    // arrival cannot fire before the sailing's scheduled departure
    if now < departure_time {
        return false;
    }
    vessel_terminal_ids_include(vessel, mate.id.as_ref()) || vessel_near_terminal(vessel, mate)
}

/// match either numeric WSF terminal identity using exact JavaScript number text.
fn vessel_terminal_ids_include(vessel: LifecycleVessel<'_>, terminal_id: &str) -> bool {
    [
        vessel.departing_terminal_id(),
        vessel.arriving_terminal_id(),
    ]
    .into_iter()
    .flatten()
    .any(|value| {
        js_number_text::number_to_string(value).is_ok_and(|text| text.as_str() == terminal_id)
    })
}

/// apply source haversine distance to the current vessel location.
fn vessel_near_terminal(
    vessel: LifecycleVessel<'_>,
    terminal: WsfSailingLifecycleTerminal<'_>,
) -> bool {
    let Some(location) = vessel.location() else {
        return false;
    };
    distance_miles(
        location,
        &MapPoint {
            // apply JavaScript subtraction coercion only where the source computes distance
            latitude: terminal.latitude.js_arithmetic_number(),
            longitude: terminal.longitude.js_arithmetic_number(),
        },
    ) <= TERMINAL_DISTANCE_MILES
}

/// compute source-order haversine distance without allocating intermediate points.
pub fn distance_miles(first: &MapPoint, second: &MapPoint) -> f64 {
    let latitude_delta = (second.latitude - first.latitude).to_radians();
    let longitude_delta = (second.longitude - first.longitude).to_radians();
    let first_latitude = first.latitude.to_radians();
    let second_latitude = second.latitude.to_radians();
    let haversine = (latitude_delta / 2.0).sin() * (latitude_delta / 2.0).sin()
        + first_latitude.cos()
            * second_latitude.cos()
            * (longitude_delta / 2.0).sin()
            * (longitude_delta / 2.0).sin();
    EARTH_RADIUS_MILES * 2.0 * haversine.sqrt().atan2((1.0 - haversine).sqrt())
}

/// copy one candidate into the public event shape while retaining only event predicates.
fn create_event(
    candidate: &WsfSailingLifecycleCandidate,
    event_type: WsfSailingLifecycleEventType,
) -> WsfSailingLifecycleEvent {
    WsfSailingLifecycleEvent {
        arrival_time: candidate.arrival_time,
        departed_time: candidate.departed_time,
        docked_time: candidate.docked_time,
        estimated_arrival_time: candidate.estimated_arrival_time,
        key: candidate.key.clone(),
        mate_id: candidate.mate_id.clone(),
        route_date: candidate.route_date.clone(),
        terminal_id: candidate.terminal_id.clone(),
        time: candidate.time,
        event_type,
        vessel_id: candidate.vessel_id.clone(),
        vessel_name: candidate.vessel_name.clone(),
    }
}

/// format late copy only beyond the strict three-minute threshold.
fn delay_description(delay_seconds: Option<f64>) -> String {
    // notable positive delay uses JavaScript's positive rounding behavior
    if let Some(delay) = delay_seconds.filter(|delay| *delay > NOTABLE_DELAY_SECONDS) {
        return format!("{} mins late", (delay / 60.0).round());
    }
    "on time".to_owned()
}

/// assemble the source query order over validated production-safe URL components.
fn sailing_url(
    base_url: &WsfSailingLifecycleBaseUrl,
    terminal_slug: &str,
    mate_slug: &str,
    event: &WsfSailingLifecycleEvent,
) -> Result<String, WsfSailingLifecycleUrlError> {
    // restrict slugs to the canonical public terminal path alphabet
    if !valid_slug(terminal_slug) || !valid_slug(mate_slug) {
        return Err(WsfSailingLifecycleUrlError::InvalidSlug);
    }
    // source route dates are canonical unescaped WSF service dates
    if !valid_route_date(&event.route_date) {
        return Err(WsfSailingLifecycleUrlError::InvalidRouteDate);
    }
    let sailing = js_number_text::number_to_string(event.time)
        .map_err(|_| WsfSailingLifecycleUrlError::NumberFormatting)?;
    Ok(format!(
        "{}/{}/{}?date={}&sailing={}&tab=sailing",
        base_url.as_str(),
        terminal_slug,
        mate_slug,
        event.route_date,
        sailing.as_str()
    ))
}

/// accept the installed lower-case terminal slug alphabet without percent reinterpretation.
fn valid_slug(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

/// accept the fixed source `YYYY-MM-DD` query representation.
fn valid_route_date(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes[..4].iter().all(u8::is_ascii_digit)
        && bytes[5..7].iter().all(u8::is_ascii_digit)
        && bytes[8..].iter().all(u8::is_ascii_digit)
}

/// accept one canonical origin authority that manual concatenation preserves byte-for-byte.
fn valid_origin_authority(scheme: &str, authority: &str) -> bool {
    // authority reinterpretation, paths, and empty labels stay outside the held domain
    if authority.is_empty()
        || authority.contains(['/', '\\', '@', '?', '#'])
        || authority.starts_with('.')
        || authority.ends_with('.')
    {
        return false;
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) if !host.contains(':') => (host, Some(port)),
        Some(_) => return false,
        None => (authority, None),
    };
    let labels: Vec<&str> = host.split('.').collect();
    // canonical host labels are lower-case ASCII and cannot begin or end with a hyphen
    if labels.iter().any(|label| {
        label.is_empty()
            || label.starts_with('-')
            || label.ends_with('-')
            || !label
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
    }) {
        return false;
    }
    let numeric_host = labels
        .iter()
        .all(|label| label.bytes().all(|byte| byte.is_ascii_digit()));
    // require full canonical dotted-decimal spelling when the host is numeric
    if numeric_host
        && (labels.len() != 4
            || labels.iter().any(|label| {
                (label.len() > 1 && label.starts_with('0')) || label.parse::<u8>().is_err()
            }))
    {
        return false;
    }
    let Some(port) = port else {
        return true;
    };
    let Ok(port) = port.parse::<u16>() else {
        return false;
    };
    // reject default ports because WHATWG URL serialization would remove them
    port != 0 && !((scheme == "https" && port == 443) || (scheme == "http" && port == 80))
}

/// borrow current live observations or the existing schedule vessel representation.
#[derive(Clone, Copy)]
enum LifecycleVessel<'a> {
    Current(&'a WsfLifecycleVesselObservation),
    Cached(&'a Vessel),
    Fallback { id: &'a str, name: &'a str },
}

impl<'a> LifecycleVessel<'a> {
    /// preserve cached-vessel completeness without filling provider fallback fields.
    fn from_slot(slot: &'a WsfScheduleSlotVessel<Vessel>) -> Self {
        match slot {
            WsfScheduleSlotVessel::Cached(vessel) => Self::Cached(vessel),
            WsfScheduleSlotVessel::Fallback { id, name, .. } => Self::Fallback { id, name },
        }
    }

    /// borrow the stable vessel identifier present in both source representations.
    fn id(self) -> &'a str {
        match self {
            Self::Current(vessel) => vessel.id(),
            Self::Cached(vessel) => &vessel.id,
            Self::Fallback { id, .. } => id,
        }
    }

    /// borrow the vessel display name present in both source representations.
    fn name(self) -> &'a str {
        match self {
            Self::Current(vessel) => vessel.name(),
            Self::Cached(vessel) => &vessel.name,
            Self::Fallback { name, .. } => name,
        }
    }

    /// preserve the absence of arrival identity on a provider fallback vessel.
    fn arriving_terminal_id(self) -> Option<f64> {
        match self {
            Self::Current(vessel) => vessel.arriving_terminal_id(),
            Self::Cached(vessel) => vessel.arriving_terminal_id,
            Self::Fallback { .. } => None,
        }
    }

    /// preserve the absence of departure identity on a provider fallback vessel.
    fn departing_terminal_id(self) -> Option<f64> {
        match self {
            Self::Current(vessel) => vessel.departing_terminal_id(),
            Self::Cached(vessel) => vessel.departing_terminal_id,
            Self::Fallback { .. } => None,
        }
    }

    /// preserve the absence of departure observation on a provider fallback vessel.
    fn departed_time(self) -> Option<f64> {
        match self {
            Self::Current(vessel) => vessel.departed_time(),
            Self::Cached(vessel) => vessel.departed_time,
            Self::Fallback { .. } => None,
        }
    }

    /// preserve the absence of dock observation on a provider fallback vessel.
    fn docked_time(self) -> Option<f64> {
        match self {
            Self::Current(vessel) => vessel.docked_time(),
            Self::Cached(vessel) => vessel.docked_time,
            Self::Fallback { .. } => None,
        }
    }

    /// preserve the absence of provider ETA on a fallback vessel.
    fn estimated_arrival_time(self) -> Option<f64> {
        match self {
            Self::Current(vessel) => vessel.estimated_arrival_time(),
            Self::Cached(vessel) => vessel.estimated_arrival_time,
            Self::Fallback { .. } => None,
        }
    }

    /// preserve the absence of GPS projection on a fallback vessel.
    fn gps_delay(self) -> Option<&'a crate::contract::GpsDelayDetails> {
        match self {
            Self::Current(vessel) => vessel.gps_delay(),
            Self::Cached(vessel) => vessel.gps_delay.as_ref(),
            Self::Fallback { .. } => None,
        }
    }

    /// preserve the absence of dock status on a fallback vessel.
    fn is_at_dock(self) -> Option<bool> {
        match self {
            Self::Current(vessel) => vessel.is_at_dock(),
            Self::Cached(vessel) => vessel.is_at_dock,
            Self::Fallback { .. } => None,
        }
    }

    /// preserve the absence of location on a fallback vessel.
    fn location(self) -> Option<&'a MapPoint> {
        match self {
            Self::Current(vessel) => vessel.location(),
            Self::Cached(vessel) => vessel.location.as_ref(),
            Self::Fallback { .. } => None,
        }
    }
}

/// reproduce JavaScript number truthiness for decoded binary64 values.
fn js_truthy_number(value: f64) -> bool {
    value != 0.0 && !value.is_nan()
}

#[cfg(test)]
#[path = "wsf_sailing_lifecycle_notifications_tests.rs"]
mod tests;
