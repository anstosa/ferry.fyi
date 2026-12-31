//! Preserve WSF delay threshold state and serialize its shared-policy notifications.

use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
    rc::Rc,
};

use super::{
    wsf_capacity_projected_timing::{WsfCapacityProjectedTimingClock, wsf_projected_delay_minutes},
    wsf_gps_delay::EARLY_DEPARTURE_TOLERANCE_SECONDS,
    wsf_notification_dispatch::{
        WsfNotificationData, WsfNotificationDispatchError, WsfNotificationDispatchPort,
        WsfNotificationDispatchReport, WsfNotificationDispatchRequest, WsfNotificationRoute,
        dispatch_wsf_notification,
    },
    wsf_public_schedule_cache::WsfPublicScheduleHandle,
    wsf_public_schedule_record::{WsfPublicScheduleRecord, WsfPublicScheduleSlot},
    wsf_schedule_pair_refresh::WsfScheduleSlotVessel,
    wsf_vessel_model_cache::{WsfVesselPublication, WsfVesselStatusPublication},
};

const DELAY_THRESHOLDS: [i32; 4] = [15, 30, 45, 60];
const ON_SCHEDULE_THRESHOLD: i32 = 15;
const SOURCE_FRESHNESS_MS: i64 = 180_000;

/// Preserve the terminal fields read by the source formatter.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WsfDelayNotificationTerminal {
    pub name: String,
    pub slug: String,
}

/// Preserve one delayed vessel in source sort order.
#[derive(Clone, Debug, PartialEq)]
pub struct WsfRouteDelayVessel {
    pub delay_mins: f64,
    pub departure_time: f64,
    pub vessel_name: String,
}

/// Preserve the route aggregate shared by escalation and recovery events.
#[derive(Clone, Debug, PartialEq)]
pub struct WsfRouteDelayState {
    pub delay_mins: f64,
    pub departure_times: Vec<f64>,
    pub key: String,
    pub mate_id: String,
    pub terminal_id: String,
    pub vessels: Vec<WsfRouteDelayVessel>,
}

/// Name the exact route event emitted by the source threshold state machine.
#[derive(Clone, Debug, PartialEq)]
pub enum WsfDelayNotificationEvent {
    Behind {
        route: WsfRouteDelayState,
        threshold: i32,
    },
    OnSchedule {
        route: WsfRouteDelayState,
    },
}

impl WsfDelayNotificationEvent {
    /// Borrow the flattened route fields shared by both source event shapes.
    pub const fn route(&self) -> &WsfRouteDelayState {
        // retain one accessor instead of duplicating query construction
        match self {
            Self::Behind { route, .. } | Self::OnSchedule { route } => route,
        }
    }
}

/// Own the exact formatted data computed before recipient lookup.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WsfDelayNotificationContent {
    pub body: String,
    pub title: String,
    pub url: String,
}

/// Resolve static terminal display data without giving this held actor storage access.
pub trait WsfDelayNotificationDirectory {
    /// Return one terminal by its canonical string index.
    fn delay_notification_terminal(
        &self,
        terminal_id: &str,
    ) -> Option<WsfDelayNotificationTerminal>;

    /// Return the configured source base URL without normalization.
    fn delay_notification_base_url(&self) -> &str;

    /// borrow current vessel status independently of the schedule publication
    fn delay_notification_vessel(&self, _vessel_id: &str) -> Option<Rc<WsfVesselPublication>> {
        None
    }
}

/// Supply projection clocks, terminal data, recipient lookup, and final-policy pushes.
pub trait WsfDelayNotificationEffects:
    WsfCapacityProjectedTimingClock + WsfNotificationDispatchPort + WsfDelayNotificationDirectory
{
    /// Sample source wall time at each recipient-query construction site.
    fn delay_notification_now_millis(&mut self) -> i64;
}

/// Identify which schedule projection failed before source event generation completed.
#[derive(Debug, PartialEq)]
pub struct WsfDelayProjectionError<E> {
    pub schedule_index: usize,
    pub slot_index: usize,
    pub source: E,
}

/// Preserve a projection or awaited shared-dispatch rejection without retrying it.
#[derive(Debug, PartialEq)]
pub enum WsfDelayNotificationError<T, D> {
    Projection(WsfDelayProjectionError<T>),
    Dispatch {
        event_index: usize,
        source: WsfNotificationDispatchError<D>,
    },
}

/// Report completed source events without exposing recipient identities.
#[derive(Debug, PartialEq)]
pub struct WsfDelayNotificationReport {
    pub events_generated: usize,
    pub events_skipped_missing_route: usize,
    pub dispatches: Vec<WsfNotificationDispatchReport>,
}

/// Retain the module-level route thresholds owned by the installed sender.
#[derive(Clone, Default)]
pub struct WsfDelayNotifications {
    notified_threshold_by_route_key: HashMap<String, i32>,
}

#[derive(Clone)]
struct DelayCandidate {
    delay_mins: f64,
    timing_available: bool,
    departure_time: f64,
    mate_id: String,
    terminal_id: String,
    vessel_name: String,
}

impl WsfDelayNotifications {
    /// Clear all route hysteresis state at the source reset boundary.
    pub fn reset(&mut self) {
        self.notified_threshold_by_route_key.clear();
    }

    /// Generate source-ordered events and prune thresholds for routes no longer active.
    pub fn events<C>(
        &mut self,
        schedules: &[WsfPublicScheduleHandle],
        clock: &mut C,
    ) -> Result<Vec<WsfDelayNotificationEvent>, WsfDelayProjectionError<C::Error>>
    where
        C: WsfCapacityProjectedTimingClock + WsfDelayNotificationDirectory,
    {
        let mut active_keys = HashSet::new();
        let mut events = Vec::new();
        // preserve caller schedule order and duplicate route observations
        for (schedule_index, schedule) in schedules.iter().enumerate() {
            let record = schedule.snapshot();
            let candidates =
                schedule_delay_candidates(&record, clock).map_err(|(slot_index, source)| {
                    WsfDelayProjectionError {
                        schedule_index,
                        slot_index,
                        source,
                    }
                })?;
            // a route without a represented vessel is absent from active state
            if candidates.is_empty() {
                continue;
            }
            let timing_available = candidates
                .iter()
                .all(|candidate| candidate.timing_available);
            let route_state = route_delay_state(&record, candidates);
            // cached dates must not reset each other's notification thresholds
            let state_key = format!("{}:{}", route_state.key, record.date);
            let previous_threshold = self
                .notified_threshold_by_route_key
                .get(&state_key)
                .copied();
            let event =
                delay_notification_event(&route_state, previous_threshold, timing_available);
            active_keys.insert(state_key.clone());
            // preserve event order before updating its route threshold
            if let Some(event) = event.as_ref() {
                events.push(event.clone());
            }
            self.notified_threshold_by_route_key.insert(
                state_key,
                next_notified_threshold(
                    event.as_ref(),
                    previous_threshold,
                    &route_state,
                    timing_available,
                ),
            );
        }
        // remove state only after every supplied schedule was scanned
        self.notified_threshold_by_route_key
            .retain(|key, _| active_keys.contains(key));
        Ok(events)
    }

    /// Generate every event first, then query and push each formatted event serially.
    pub async fn send<E>(
        &mut self,
        schedules: &[WsfPublicScheduleHandle],
        effects: &mut E,
    ) -> Result<
        WsfDelayNotificationReport,
        WsfDelayNotificationError<
            <E as WsfCapacityProjectedTimingClock>::Error,
            <E as WsfNotificationDispatchPort>::Error,
        >,
    >
    where
        E: WsfDelayNotificationEffects,
    {
        let events = self
            .events(schedules, effects)
            .map_err(WsfDelayNotificationError::Projection)?;
        let mut dispatches = Vec::new();
        let mut skipped = 0;
        // preserve the source event queue and await each dispatch barrier
        for (event_index, event) in events.iter().enumerate() {
            let Some(content) = format_delay_notification(event, effects) else {
                skipped += 1;
                continue;
            };
            let route = event.route();
            let request =
                project_wsf_delay_request(route, content, effects.delay_notification_now_millis());
            let report = dispatch_wsf_notification(&request, effects)
                .await
                .map_err(|source| WsfDelayNotificationError::Dispatch {
                    event_index,
                    source,
                })?;
            dispatches.push(report);
        }
        Ok(WsfDelayNotificationReport {
            events_generated: events.len(),
            events_skipped_missing_route: skipped,
            dispatches,
        })
    }
}

/// Translate previously projected delay content into an inert dispatch candidate.
pub fn project_wsf_delay_request(
    route: &WsfRouteDelayState,
    content: WsfDelayNotificationContent,
    now_millis: i64,
) -> WsfNotificationDispatchRequest {
    WsfNotificationDispatchRequest::Delay {
        data: WsfNotificationData {
            body: content.body,
            date: now_millis.div_euclid(1_000).to_string(),
            terminal_id: route.terminal_id.clone(),
            title: content.title,
            url: content.url,
        },
        route: WsfNotificationRoute {
            departure_terminal_id: route.terminal_id.clone(),
            departure_times: route.departure_times.clone(),
            terminal_ids: vec![route.terminal_id.clone(), route.mate_id.clone()],
        },
    }
}

/// Format one event using the same terminal lookup and unnormalized base URL as the source.
pub fn format_delay_notification<D: WsfDelayNotificationDirectory>(
    event: &WsfDelayNotificationEvent,
    directory: &D,
) -> Option<WsfDelayNotificationContent> {
    let route = event.route();
    let terminal = directory.delay_notification_terminal(&route.terminal_id)?;
    let mate = directory.delay_notification_terminal(&route.mate_id)?;
    let route_name = format!("{}/{}", terminal.name, mate.name);
    let url = format!(
        "{}/{}/{}",
        directory.delay_notification_base_url(),
        terminal.slug,
        mate.slug
    );
    // recovery uses its fixed body and title
    if matches!(event, WsfDelayNotificationEvent::OnSchedule { .. }) {
        return Some(WsfDelayNotificationContent {
            body: "All ferries are back on schedule".to_owned(),
            title: format!("{route_name} is back on schedule"),
            url,
        });
    }
    let body = if route.vessels.is_empty() {
        "Ferries are running behind schedule".to_owned()
    } else {
        route
            .vessels
            .iter()
            .map(|vessel| {
                format!(
                    "{} is {}mins late",
                    vessel.vessel_name,
                    javascript_number_text(vessel.delay_mins)
                )
            })
            .collect::<Vec<_>>()
            .join("; ")
    };
    let WsfDelayNotificationEvent::Behind { threshold, .. } = event else {
        unreachable!("recovery returned before delayed formatting");
    };
    Some(WsfDelayNotificationContent {
        body,
        title: format!("{route_name} is {threshold}+ mins behind"),
        url,
    })
}

/// Select first live or matching-GPS slot per represented vessel in provider order.
fn schedule_delay_candidates<C>(
    record: &WsfPublicScheduleRecord,
    clock: &mut C,
) -> Result<Vec<DelayCandidate>, (usize, C::Error)>
where
    C: WsfCapacityProjectedTimingClock + WsfDelayNotificationDirectory,
{
    let now = clock.local_now_seconds();
    let mut active_record = record.clone();
    let route = record
        .terminal_id
        .parse()
        .ok()
        .zip(record.mate_id.parse().ok());
    let mut evidence = Vec::with_capacity(active_record.slots.len());
    // refresh timing on both vessel shapes while retaining original slot indices
    for slot in &mut active_record.slots {
        let live = clock.delay_notification_vessel(vessel_id(slot));
        let status = live
            .as_deref()
            .and_then(|vessel| fresh_delay_status(vessel, now));
        let timing = apply_live_timing(slot, status, route);
        // an exact gps leg can keep a genuinely delayed departure active
        if slot.time < now && timing.gps_seconds.is_none() {
            slot.has_passed = true;
        }
        evidence.push(timing);
    }
    let mut selected_vessel_ids = HashSet::new();
    let mut selected_slots = Vec::new();
    // match the source map's first accepted slot per string vessel identity
    for (slot_index, slot) in active_record.slots.iter().enumerate() {
        // cancelled crossings never represent a delay candidate
        if slot
            .crossing
            .as_ref()
            .is_some_and(|crossing| crossing.is_cancelled.is_truthy())
        {
            continue;
        }
        let vessel_id = vessel_id(slot);
        // empty strings are the only falsy values in the typed vessel ID domain
        if vessel_id.is_empty() || selected_vessel_ids.contains(vessel_id) {
            continue;
        }
        // use the refreshed timing flag and preserve exact overdue gps legs
        if (!slot.has_passed && slot.time >= now) || evidence[slot_index].gps_seconds.is_some() {
            selected_vessel_ids.insert(vessel_id.to_owned());
            selected_slots.push((slot_index, slot));
        }
    }
    selected_slots
        .into_iter()
        .map(|(slot_index, slot)| {
            let delay = projected_notification_delay(
                &active_record,
                slot,
                &evidence[slot_index],
                now,
                clock,
            )
            .map_err(|source| (slot_index, source))?;
            Ok(DelayCandidate {
                delay_mins: javascript_math_max(0.0, delay.unwrap_or(0.0)),
                timing_available: delay.is_some(),
                departure_time: slot.time,
                mate_id: record.mate_id.clone(),
                terminal_id: record.terminal_id.clone(),
                vessel_name: vessel_name(slot).to_owned(),
            })
        })
        .collect()
}

/// retain only the qualified timing fields needed by both vessel shapes
struct DelaySlotTiming {
    gps_seconds: Option<f64>,
    departed_at: Option<f64>,
    departure_delta: Option<f64>,
}

/// replace stale timing in the notification copy without fabricating fallback vessels
fn apply_live_timing(
    slot: &mut WsfPublicScheduleSlot,
    status: Option<&WsfVesselStatusPublication>,
    route: Option<(i64, i64)>,
) -> DelaySlotTiming {
    let leg = status.filter(|status| {
        // match both terminals and the observed scheduled departure
        route.is_some_and(|(departure, arrival)| {
            status.departing_terminal_id.as_option() == Some(&departure)
                && status.arriving_terminal_id.as_option() == Some(&arrival)
                && status.scheduled_departure_time.as_option() == Some(&slot.time)
        })
    });
    let gps = leg
        .and_then(|status| status.gps_delay.as_option())
        .filter(|delay| {
            delay.signals.scheduled_departure_time == slot.time && delay.delay_seconds.is_finite()
        });
    let timing = DelaySlotTiming {
        gps_seconds: gps.map(|delay| delay.delay_seconds),
        departed_at: leg.and_then(|status| status.departed_time.as_option().copied()),
        departure_delta: status
            .and_then(|status| status.departure_delta.as_option().copied())
            .filter(|delta| delta.is_finite()),
    };
    // use the shared projector's vessel fields only where the actual shape has them
    if let WsfScheduleSlotVessel::Cached(vessel) = &mut slot.vessel {
        vessel.gps_delay = gps.cloned();
        vessel.departed_time = timing.departed_at;
        vessel.departure_delta = timing.departure_delta;
        vessel.scheduled_departure_time = leg.map(|_| slot.time);
        vessel.is_at_dock = leg.and_then(|status| status.is_at_dock.as_option().copied());
    }
    timing
}

/// keep missing timing distinct from an observed zero delay
fn projected_notification_delay<C>(
    record: &WsfPublicScheduleRecord,
    slot: &WsfPublicScheduleSlot,
    timing: &DelaySlotTiming,
    now: f64,
    clock: &mut C,
) -> Result<Option<f64>, C::Error>
where
    C: WsfCapacityProjectedTimingClock,
{
    let fallback = matches!(slot.vessel, WsfScheduleSlotVessel::Fallback { .. });
    // an incomplete public vessel can still contribute its exact live timing
    if fallback && let Some(gps) = timing.gps_seconds {
        let observed = timing.departed_at.filter(|departure| {
            slot.has_passed
                && *departure > 0.0
                && *departure >= slot.time - EARLY_DEPARTURE_TOLERANCE_SECONDS
                && *departure <= now
        });
        return Ok(Some(delay_minutes(
            observed.map_or(gps, |departure| departure - slot.time),
        )));
    }
    let projected = wsf_projected_delay_minutes(record, slot, clock)?;
    let recorded = slot
        .crossing
        .as_ref()
        .and_then(|crossing| crossing.departure_delta);
    let mut live_delta = None;
    // vessel delay fallback still requires the current Pacific service day
    if timing.gps_seconds.is_none()
        && let Some(seconds) = timing.departure_delta
    {
        let same_day = clock.pacific_service_date(slot.time)? == clock.pacific_service_date(now)?;
        live_delta = same_day.then(|| delay_minutes(seconds));
    }
    let measured = timing.gps_seconds.is_some()
        || recorded.is_some_and(f64::is_finite)
        || live_delta.is_some();
    let delay = if fallback {
        javascript_math_max(projected, live_delta.unwrap_or(0.0))
    } else {
        projected
    };
    Ok((delay.is_finite() && (measured || delay > 0.0)).then_some(delay))
}

/// round like the shared projected timing source
fn delay_minutes(seconds: f64) -> f64 {
    let minutes = seconds / 60.0 + f64::EPSILON;
    let whole = minutes.floor();
    whole + f64::from(minutes - whole >= 0.5)
}

/// Aggregate one schedule's selected vessels into its route threshold input.
fn route_delay_state(
    record: &WsfPublicScheduleRecord,
    candidates: Vec<DelayCandidate>,
) -> WsfRouteDelayState {
    let mut delayed_vessels: Vec<WsfRouteDelayVessel> = candidates
        .iter()
        .filter(|candidate| candidate.delay_mins > 0.0)
        .map(|candidate| WsfRouteDelayVessel {
            delay_mins: candidate.delay_mins,
            departure_time: candidate.departure_time,
            vessel_name: candidate.vessel_name.clone(),
        })
        .collect();
    // stable-sort like the source comparator, including NaN ties
    delayed_vessels.sort_by(|left, right| {
        let difference = right.delay_mins - left.delay_mins;
        // only strict comparator signs reorder values
        if difference < 0.0 {
            Ordering::Less
        } else if difference > 0.0 {
            Ordering::Greater
        } else {
            Ordering::Equal
        }
    });
    let delay_mins = candidates.iter().fold(0.0, |maximum, candidate| {
        javascript_math_max(maximum, candidate.delay_mins)
    });
    debug_assert!(candidates.iter().all(|candidate| {
        candidate.terminal_id == record.terminal_id && candidate.mate_id == record.mate_id
    }));
    WsfRouteDelayState {
        delay_mins,
        departure_times: candidates
            .iter()
            .map(|candidate| candidate.departure_time)
            .collect(),
        key: format!("{}:{}", record.terminal_id, record.mate_id),
        mate_id: record.mate_id.clone(),
        terminal_id: record.terminal_id.clone(),
        vessels: delayed_vessels,
    }
}

/// Select an escalation or recovery from one previous route threshold.
fn delay_notification_event(
    route: &WsfRouteDelayState,
    previous_threshold: Option<i32>,
    timing_available: bool,
) -> Option<WsfDelayNotificationEvent> {
    let previous_threshold = previous_threshold?;
    // emit recovery only after the route previously reached notification range
    if timing_available && previous_threshold >= ON_SCHEDULE_THRESHOLD && route.delay_mins <= 0.0 {
        return Some(WsfDelayNotificationEvent::OnSchedule {
            route: route.clone(),
        });
    }
    let threshold = delay_threshold(route.delay_mins);
    // suppress the same or a lower threshold
    if threshold <= previous_threshold {
        return None;
    }
    Some(WsfDelayNotificationEvent::Behind {
        route: route.clone(),
        threshold,
    })
}

/// Reproduce the source's threshold hysteresis after one route observation.
fn next_notified_threshold(
    event: Option<&WsfDelayNotificationEvent>,
    previous_threshold: Option<i32>,
    route: &WsfRouteDelayState,
    timing_available: bool,
) -> i32 {
    let Some(previous_threshold) = previous_threshold else {
        return delay_threshold(route.delay_mins);
    };
    // recovery resets the route so a later crossing can notify again
    if matches!(event, Some(WsfDelayNotificationEvent::OnSchedule { .. })) {
        return 0;
    }
    // a truthy crossed threshold becomes the new notified watermark
    if let Some(WsfDelayNotificationEvent::Behind { threshold, .. }) = event
        && *threshold != 0
    {
        return *threshold;
    }
    // incomplete telemetry cannot lower the watermark and rearm a sent threshold
    if !timing_available {
        return previous_threshold;
    }
    previous_threshold.min(delay_threshold(route.delay_mins))
}

/// Return the highest configured threshold reached by one delay value.
fn delay_threshold(delay_mins: f64) -> i32 {
    let mut crossed_threshold = 0;
    // scan every threshold instead of assuming the list never changes
    for threshold in DELAY_THRESHOLDS {
        // retain the highest source threshold whose comparison succeeds
        if delay_mins >= f64::from(threshold) {
            crossed_threshold = threshold;
        }
    }
    crossed_threshold
}

/// Read identity from either public vessel representation.
fn vessel_id(slot: &WsfPublicScheduleSlot) -> &str {
    // preserve fallback identity rather than completing the vessel
    match &slot.vessel {
        WsfScheduleSlotVessel::Cached(vessel) => &vessel.id,
        WsfScheduleSlotVessel::Fallback { id, .. } => id,
    }
}

/// Read display name from either public vessel representation.
fn vessel_name(slot: &WsfPublicScheduleSlot) -> &str {
    // preserve fallback display data rather than completing the vessel
    match &slot.vessel {
        WsfScheduleSlotVessel::Cached(vessel) => &vessel.name,
        WsfScheduleSlotVessel::Fallback { name, .. } => name,
    }
}

/// accept only fresh live status from an in-service vessel
fn fresh_delay_status(
    vessel: &WsfVesselPublication,
    now: f64,
) -> Option<&WsfVesselStatusPublication> {
    let status = vessel.status.as_ref();
    let upstream = status.raw_source_status?;
    let receipt = *status.status_updated_at.as_option()?;
    let now_ms = now * 1_000.0;
    let fresh = [upstream.observed_at_ms, receipt]
        .into_iter()
        .all(|at| (0.0..=SOURCE_FRESHNESS_MS as f64).contains(&(now_ms - at as f64)));
    (fresh && upstream.in_service && vessel.metadata.in_service).then_some(status)
}

/// Reproduce JavaScript `Math.max` NaN and signed-zero behavior.
fn javascript_math_max(left: f64, right: f64) -> f64 {
    // propagate invalid operands
    if left.is_nan() || right.is_nan() {
        return f64::NAN;
    }
    // select positive zero when either equal operand is positive
    if left == 0.0 && right == 0.0 {
        return if left.is_sign_positive() || right.is_sign_positive() {
            0.0
        } else {
            -0.0
        };
    }
    // return the ordered maximum
    if left > right { left } else { right }
}

/// Reproduce JavaScript `String(number)` for source delay values.
fn javascript_number_text(value: f64) -> String {
    // preserve the three nonfinite JavaScript spellings
    if value.is_nan() {
        return "NaN".to_owned();
    }
    if value == f64::INFINITY {
        return "Infinity".to_owned();
    }
    if value == f64::NEG_INFINITY {
        return "-Infinity".to_owned();
    }
    // JavaScript stringifies either signed zero as zero
    if value == 0.0 {
        return "0".to_owned();
    }
    let raw = value.to_string();
    let absolute = value.abs();
    // JavaScript switches to exponential notation outside its fixed range
    if !(1e-6..1e21).contains(&absolute) {
        return fixed_to_javascript_exponential(&raw);
    }
    raw
}

/// Convert Rust's shortest fixed decimal to JavaScript's exponent spelling.
fn fixed_to_javascript_exponential(raw: &str) -> String {
    // normalize an exponent already selected by the formatter
    if let Some((mantissa, exponent)) = raw.split_once('e') {
        let exponent: i32 = exponent.parse().expect("Rust exponent is decimal");
        return format!("{mantissa}e{exponent:+}");
    }
    let (sign, unsigned) = raw
        .strip_prefix('-')
        .map_or(("", raw), |unsigned| ("-", unsigned));
    let decimal = unsigned.find('.');
    let digits: String = unsigned
        .chars()
        .filter(|character| *character != '.')
        .collect();
    let first = digits.find(|character| character != '0').unwrap_or(0);
    let mut significant = digits[first..].trim_end_matches('0').to_owned();
    // a finite nonzero source always retains at least one significant digit
    if significant.is_empty() {
        significant.push('0');
    }
    let exponent = match decimal {
        Some(decimal) => decimal as i32 - 1 - first as i32,
        None => digits.len() as i32 - 1 - first as i32,
    };
    let first_digit = significant.remove(0);
    let mantissa = if significant.is_empty() {
        format!("{sign}{first_digit}")
    } else {
        format!("{sign}{first_digit}.{significant}")
    };
    format!("{mantissa}e{exponent:+}")
}

#[cfg(test)]
#[path = "wsf_delay_notifications_tests.rs"]
mod tests;
