//! Preserve cancellation notification state and dispatch order over held WSF schedule records.

use std::collections::{HashMap, HashSet};

use crate::contract::CancellationReason;

use super::{
    forecast_operational_factors::{
        OperationalForecastFactorError, OperationalForecastSlot, get_tidal_cancellation_risk,
    },
    wsf_notification_dispatch::{
        WsfNotificationData, WsfNotificationDispatchError, WsfNotificationDispatchPort,
        WsfNotificationDispatchReport, WsfNotificationDispatchRequest, WsfNotificationRoute,
        dispatch_wsf_notification,
    },
    wsf_public_schedule_record::{WsfPublicScheduleRecord, WsfPublicScheduleSlot},
};

#[path = "../../spikes/js_number_text.rs"]
mod js_number_text;

/// Preserve the four source states stored between short refreshes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfCancellationState {
    CancelledNonTidal,
    CancelledTidal,
    Clear,
    TidalRisk,
}

/// Name each transition that can reach the cancellation notification queue.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfCancellationEventType {
    CancelledNonTidal,
    CancelledTidal,
    RiskCleared,
    TidalRisk,
}

/// Retain only state required to classify a later observation or service-day rollover.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WsfCancellationPreviousState {
    pub is_current_service_day: bool,
    pub state: WsfCancellationState,
}

/// Own process-local sailing state without relying on unordered cache iteration.
#[derive(Clone, Debug, Default)]
pub struct WsfCancellationNotificationState {
    previous_by_key: HashMap<String, WsfCancellationPreviousState>,
}

impl WsfCancellationNotificationState {
    /// Match the source reset helper by clearing every prior sailing observation.
    pub fn reset(&mut self) {
        self.previous_by_key.clear();
    }

    /// Expose state size for held diagnostics without leaking sailing identities.
    pub fn len(&self) -> usize {
        self.previous_by_key.len()
    }

    /// Report whether the local state has no retained sailing observations.
    pub fn is_empty(&self) -> bool {
        self.previous_by_key.is_empty()
    }
}

/// Carry the exact event fields consumed by formatting and subscription lookup.
#[derive(Clone, Debug, PartialEq)]
pub struct WsfCancellationNotificationEvent {
    pub event_type: WsfCancellationEventType,
    pub is_current_service_day: bool,
    pub key: String,
    pub mate_id: String,
    pub previous: Option<WsfCancellationPreviousState>,
    pub state: WsfCancellationState,
    pub terminal_id: String,
    pub time: f64,
}

/// Retain terminal display fields without exposing the cache implementation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WsfNotificationTerminal {
    pub name: String,
    pub slug: String,
}

/// Supply safe clock, format and cache lookups for cancellation projection.
pub trait WsfCancellationProjectionPort {
    type Error;

    /// Resolve the source's current 03:00-boundary service date for this candidate.
    fn current_service_date(&mut self) -> Result<String, Self::Error>;

    /// Read one held terminal by canonical identifier.
    fn terminal(&mut self, terminal_id: &str) -> Option<WsfNotificationTerminal>;

    /// Format one epoch sailing time with the installed server-local label authority.
    fn sailing_time_label(&mut self, time: f64) -> Result<String, Self::Error>;

    /// Return the configured public base URL without route-specific decisions.
    fn base_url(&self) -> &str;

    /// Sample Date.now at the exact per-event message-data call site.
    fn now_epoch_ms(&mut self) -> i64;
}

/// Separate local projection/runtime faults from shared dispatch rejection.
#[derive(Debug, PartialEq)]
pub enum WsfCancellationNotificationError<E> {
    NumberText(js_number_text::Error),
    Operational(OperationalForecastFactorError),
    Runtime(E),
    Dispatch(WsfNotificationDispatchError<E>),
}

/// Report source event count separately from messages accepted by final policy.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WsfCancellationNotificationReport {
    pub events: usize,
    pub messages_awaited: usize,
}

#[derive(Clone, Debug)]
struct CancellationCandidate {
    is_current_service_day: bool,
    key: String,
    mate_id: String,
    previous: Option<WsfCancellationPreviousState>,
    state: WsfCancellationState,
    terminal_id: String,
    time: f64,
}

/// Scan explicitly ordered schedule records, update local state, prune stale keys, and emit events.
pub fn get_wsf_cancellation_notification_events<'a, P, I>(
    state: &mut WsfCancellationNotificationState,
    schedules: I,
    port: &mut P,
) -> Result<Vec<WsfCancellationNotificationEvent>, WsfCancellationNotificationError<P::Error>>
where
    P: WsfCancellationProjectionPort,
    I: IntoIterator<Item = &'a WsfPublicScheduleRecord>,
{
    let mut active_keys = HashSet::new();
    let mut events = Vec::new();
    // preserve the caller's actual Object.values schedule order and each slot's source order
    for schedule in schedules {
        // every slot updates retained state even when it produces no event
        for slot in &schedule.slots {
            let candidate = cancellation_candidate(state, schedule, slot, port)?;
            active_keys.insert(candidate.key.clone());
            let event_type = cancellation_event_type(&candidate);
            let is_risk_clear_for_past_sailing =
                event_type == Some(WsfCancellationEventType::RiskCleared) && slot.has_passed;
            let is_initial_past_sailing = candidate.previous.is_none()
                && slot.has_passed
                && candidate.state != WsfCancellationState::Clear;
            // current-day transition events exclude past risk clears and initial past states
            if candidate.is_current_service_day
                && let Some(event_type) = event_type
                && !is_risk_clear_for_past_sailing
                && !is_initial_past_sailing
            {
                events.push(cancellation_event(candidate.clone(), event_type));
            }
            state.previous_by_key.insert(
                candidate.key,
                WsfCancellationPreviousState {
                    is_current_service_day: candidate.is_current_service_day,
                    state: candidate.state,
                },
            );
        }
    }
    // remove state for sailings absent from the complete current schedule scan
    state
        .previous_by_key
        .retain(|key, _| active_keys.contains(key));
    Ok(remove_risks_with_confirmed_cancellations(events))
}

/// Generate all state transitions first, then format/query/send each event serially.
pub async fn send_wsf_cancellation_notifications<'a, P, I>(
    state: &mut WsfCancellationNotificationState,
    schedules: I,
    port: &mut P,
) -> Result<
    WsfCancellationNotificationReport,
    WsfCancellationNotificationError<<P as WsfCancellationProjectionPort>::Error>,
>
where
    P: WsfCancellationProjectionPort
        + WsfNotificationDispatchPort<Error = <P as WsfCancellationProjectionPort>::Error>,
    I: IntoIterator<Item = &'a WsfPublicScheduleRecord>,
{
    let events = get_wsf_cancellation_notification_events(state, schedules, port)?;
    let event_count = events.len();
    let mut messages_awaited = 0;
    // source dispatches each complete event before formatting or querying the next
    for event in events {
        let Some(request) = project_wsf_cancellation_request(event, port)? else {
            continue;
        };
        let WsfNotificationDispatchReport {
            messages_awaited: awaited,
            ..
        } = dispatch_wsf_notification(&request, port)
            .await
            .map_err(WsfCancellationNotificationError::Dispatch)?;
        messages_awaited += awaited;
    }
    Ok(WsfCancellationNotificationReport {
        events: event_count,
        messages_awaited,
    })
}

/// Format one inert cancellation candidate with the installed source clock.
pub fn project_wsf_cancellation_request<P: WsfCancellationProjectionPort>(
    event: WsfCancellationNotificationEvent,
    port: &mut P,
) -> Result<Option<WsfNotificationDispatchRequest>, WsfCancellationNotificationError<P::Error>> {
    let Some(content) = cancellation_content(&event, port)? else {
        return Ok(None);
    };
    Ok(Some(WsfNotificationDispatchRequest::Cancellation {
        data: WsfNotificationData {
            body: content.body,
            date: port.now_epoch_ms().div_euclid(1_000).to_string(),
            terminal_id: event.terminal_id.clone(),
            title: content.title,
            url: content.url,
        },
        route: WsfNotificationRoute {
            departure_terminal_id: event.terminal_id.clone(),
            departure_times: vec![event.time],
            terminal_ids: vec![event.terminal_id, event.mate_id],
        },
    }))
}

/// Build one candidate from the exact retained slot and prior local state.
fn cancellation_candidate<P: WsfCancellationProjectionPort>(
    state: &WsfCancellationNotificationState,
    schedule: &WsfPublicScheduleRecord,
    slot: &WsfPublicScheduleSlot,
    port: &mut P,
) -> Result<CancellationCandidate, WsfCancellationNotificationError<P::Error>> {
    let time = js_number_text::number_to_string(slot.time)
        .map_err(WsfCancellationNotificationError::NumberText)?;
    let key = format!(
        "{}:{}:{}",
        schedule.terminal_id,
        schedule.mate_id,
        time.as_str()
    );
    let current_date = port
        .current_service_date()
        .map_err(WsfCancellationNotificationError::Runtime)?;
    Ok(CancellationCandidate {
        is_current_service_day: schedule.date == current_date,
        previous: state.previous_by_key.get(&key).copied(),
        state: cancellation_state(schedule, slot)
            .map_err(WsfCancellationNotificationError::Operational)?,
        key,
        mate_id: schedule.mate_id.clone(),
        terminal_id: schedule.terminal_id.clone(),
        time: slot.time,
    })
}

/// Classify confirmed cancellation before projected tidal risk.
fn cancellation_state(
    schedule: &WsfPublicScheduleRecord,
    slot: &WsfPublicScheduleSlot,
) -> Result<WsfCancellationState, OperationalForecastFactorError> {
    let is_cancelled = slot
        .crossing
        .as_ref()
        .is_some_and(|crossing| crossing.is_cancelled.is_truthy());
    // confirmed tidal state takes priority over every projected signal
    if is_cancelled && slot.cancellation_reason == Some(CancellationReason::Tidal) {
        return Ok(WsfCancellationState::CancelledTidal);
    }
    // any other confirmed cancellation suppresses tidal risk classification
    if is_cancelled {
        return Ok(WsfCancellationState::CancelledNonTidal);
    }
    let risk = get_tidal_cancellation_risk(
        &schedule.terminal_id,
        OperationalForecastSlot {
            cancellation_reason: slot.cancellation_reason,
            crossing: slot.crossing.as_ref(),
            has_passed: slot.has_passed,
            mate_id: &slot.mate_id,
            tide: slot.tide.as_ref(),
            weather: slot.weather.as_ref(),
        },
    )?;
    // only the exact projected-risk title enters notification state
    if risk.is_some_and(|risk| risk.title == "Tidal cancellation risk") {
        return Ok(WsfCancellationState::TidalRisk);
    }
    Ok(WsfCancellationState::Clear)
}

/// Apply first observation, rollover, deduplication, entry, and clear transition rules.
fn cancellation_event_type(candidate: &CancellationCandidate) -> Option<WsfCancellationEventType> {
    let previous = candidate.previous?;
    let is_current_day_rollover =
        !previous.is_current_service_day && candidate.is_current_service_day;
    // rollover re-emits any active cancellation or risk state
    if is_current_day_rollover {
        return match candidate.state {
            WsfCancellationState::CancelledTidal => Some(WsfCancellationEventType::CancelledTidal),
            WsfCancellationState::CancelledNonTidal => {
                Some(WsfCancellationEventType::CancelledNonTidal)
            }
            WsfCancellationState::TidalRisk => Some(WsfCancellationEventType::TidalRisk),
            WsfCancellationState::Clear => None,
        };
    }
    // repeated states never enqueue duplicate notifications
    if previous.state == candidate.state {
        return None;
    }
    match candidate.state {
        WsfCancellationState::CancelledTidal => Some(WsfCancellationEventType::CancelledTidal),
        WsfCancellationState::CancelledNonTidal => {
            Some(WsfCancellationEventType::CancelledNonTidal)
        }
        WsfCancellationState::TidalRisk => Some(WsfCancellationEventType::TidalRisk),
        WsfCancellationState::Clear if previous.state == WsfCancellationState::TidalRisk => {
            Some(WsfCancellationEventType::RiskCleared)
        }
        WsfCancellationState::Clear => None,
    }
}

/// Convert the internal candidate into the source event shape.
fn cancellation_event(
    candidate: CancellationCandidate,
    event_type: WsfCancellationEventType,
) -> WsfCancellationNotificationEvent {
    WsfCancellationNotificationEvent {
        event_type,
        is_current_service_day: candidate.is_current_service_day,
        key: candidate.key,
        mate_id: candidate.mate_id,
        previous: candidate.previous,
        state: candidate.state,
        terminal_id: candidate.terminal_id,
        time: candidate.time,
    }
}

/// Suppress projected risk on any route with a confirmed cancellation in the same batch.
fn remove_risks_with_confirmed_cancellations(
    events: Vec<WsfCancellationNotificationEvent>,
) -> Vec<WsfCancellationNotificationEvent> {
    let mut confirmed_routes = HashSet::new();
    // collect confirmed route keys before filtering any projected event
    for event in &events {
        // both confirmed categories suppress projected risk in either route direction
        if matches!(
            event.event_type,
            WsfCancellationEventType::CancelledTidal | WsfCancellationEventType::CancelledNonTidal
        ) {
            confirmed_routes.insert(route_event_key(&event.terminal_id, &event.mate_id));
        }
    }
    events
        .into_iter()
        .filter(|event| {
            // preserve every non-risk event and risks on routes without confirmation
            event.event_type != WsfCancellationEventType::TidalRisk
                || !confirmed_routes.contains(&route_event_key(&event.terminal_id, &event.mate_id))
        })
        .collect()
}

/// Generate the source's direction-independent lexicographic route key.
fn route_event_key(terminal_id: &str, mate_id: &str) -> String {
    let mut ids = [terminal_id, mate_id];
    ids.sort();
    ids.join(":")
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct CancellationContent {
    body: String,
    title: String,
    url: String,
}

/// Format exact content after resolving both held terminal records and the sailing label.
fn cancellation_content<P: WsfCancellationProjectionPort>(
    event: &WsfCancellationNotificationEvent,
    port: &mut P,
) -> Result<Option<CancellationContent>, WsfCancellationNotificationError<P::Error>> {
    let Some(terminal) = port.terminal(&event.terminal_id) else {
        return Ok(None);
    };
    let Some(mate) = port.terminal(&event.mate_id) else {
        return Ok(None);
    };
    let sailing_time = port
        .sailing_time_label(event.time)
        .map_err(WsfCancellationNotificationError::Runtime)?;
    let route_name = format!("{}/{}", terminal.name, mate.name);
    let route_url = format!("{}/{}/{}", port.base_url(), terminal.slug, mate.slug);
    let content = match event.event_type {
        WsfCancellationEventType::TidalRisk => CancellationContent {
            body: format!("The {sailing_time} sailing is at tidal cancellation risk."),
            title: format!("{route_name} may have cancellations"),
            url: route_url,
        },
        WsfCancellationEventType::CancelledTidal => CancellationContent {
            body: format!("WSF cancelled the {sailing_time} sailing due to tidal conditions."),
            title: format!("{route_name} has cancellations"),
            url: route_url,
        },
        WsfCancellationEventType::CancelledNonTidal => CancellationContent {
            body: format!("WSF cancelled the {sailing_time} sailing."),
            title: format!("{route_name} has cancellations"),
            url: format!("{route_url}/alerts"),
        },
        WsfCancellationEventType::RiskCleared => CancellationContent {
            body: format!("The {sailing_time} sailing is no longer projected to be cancelled."),
            title: format!("{route_name} cancellation risk cleared"),
            url: route_url,
        },
    };
    Ok(Some(content))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        contract::{SlotTide, Vessel},
        jobs::{
            forecast_live_crossing::{ForecastLiveCrossing, LiveCrossingValue},
            push_queue_submit::PushSendResult,
            wsf_notification_dispatch::{
                WsfCompletedOneTimeSailing, WsfNotificationRecipientQuery,
            },
            wsf_schedule_pair_refresh::WsfScheduleSlotVessel,
        },
    };
    use std::future::{Future, ready};

    const CANCELLATION_SOURCE: &str =
        include_str!("../../../server/lib/cancellationNotifications.ts");

    /// Record held runtime lookups and shared dispatch effects.
    struct Port {
        calls: Vec<String>,
        current_date: String,
        now_ms: i64,
    }

    impl WsfNotificationDispatchPort for Port {
        type Error = &'static str;
        type Message = u8;

        /// Record the exact cancellation query and return one synthetic message.
        fn query_recipients(
            &mut self,
            query: WsfNotificationRecipientQuery<'_>,
        ) -> impl Future<Output = Result<Vec<Self::Message>, Self::Error>> + '_ {
            self.calls.push(format!(
                "query:{:?}:{}:{}:{}:{}:{}",
                query.channel,
                query.data.body,
                query.data.date,
                query.departure_terminal_id,
                query.departure_times[0],
                query.terminal_ids.join(","),
            ));
            ready(Ok(vec![1]))
        }

        /// Record one mandatory queue policy call.
        fn submit_push(
            &mut self,
            message: Self::Message,
        ) -> impl Future<Output = Result<PushSendResult, Self::Error>> + '_ {
            self.calls.push(format!("push:{message}"));
            ready(Ok(PushSendResult::AcceptedByProvider))
        }

        /// Cancellation never requests one-time cleanup.
        fn remove_completed_one_time_sailing(
            &mut self,
            _completed: &WsfCompletedOneTimeSailing,
        ) -> impl Future<Output = Result<(), Self::Error>> + '_ {
            self.calls.push("unexpected-cleanup".to_owned());
            ready(Ok(()))
        }
    }

    impl WsfCancellationProjectionPort for Port {
        type Error = <Self as WsfNotificationDispatchPort>::Error;
        /// Return the fixture's current service date.
        fn current_service_date(&mut self) -> Result<String, Self::Error> {
            Ok(self.current_date.clone())
        }

        /// Resolve both route terminals from held fixture data.
        fn terminal(&mut self, terminal_id: &str) -> Option<WsfNotificationTerminal> {
            match terminal_id {
                "7" => Some(WsfNotificationTerminal {
                    name: "Seattle".to_owned(),
                    slug: "seattle".to_owned(),
                }),
                "8" => Some(WsfNotificationTerminal {
                    name: "Bremerton".to_owned(),
                    slug: "bremerton".to_owned(),
                }),
                _ => None,
            }
        }

        /// Return the exact synthetic server-local sailing label.
        fn sailing_time_label(&mut self, _time: f64) -> Result<String, Self::Error> {
            Ok("1:00 PM".to_owned())
        }

        /// Return the fixture public origin.
        fn base_url(&self) -> &str {
            "https://ferry.test"
        }

        /// Sample the fixture per-event clock.
        fn now_epoch_ms(&mut self) -> i64 {
            self.now_ms
        }
    }

    /// Build one complete source record with a single cancellation observation.
    fn schedule(
        date: &str,
        terminal_id: &str,
        mate_id: &str,
        cancelled: bool,
        reason: Option<CancellationReason>,
    ) -> WsfPublicScheduleRecord {
        let crossing = ForecastLiveCrossing {
            arrival_id: mate_id.to_owned(),
            departure_delta: None,
            departure_id: terminal_id.to_owned(),
            departure_time: 100.0,
            drive_up_capacity: LiveCrossingValue::Value(10.0),
            capacity_report_updated_at: Some(Some(90.0)),
            has_drive_up: LiveCrossingValue::Value(true),
            has_reservations: LiveCrossingValue::Value(false),
            is_cancelled: LiveCrossingValue::Value(cancelled),
            reservable_capacity: LiveCrossingValue::Value(0.0),
            total_capacity: LiveCrossingValue::Value(10.0),
            vessel_id: Some(None),
            vessel_name: Some(None),
        };
        WsfPublicScheduleRecord {
            date: date.to_owned(),
            forecast_source_updated_at: None,
            key: format!("{terminal_id}-{mate_id}-{date}"),
            mate_id: mate_id.to_owned(),
            slots: vec![WsfPublicScheduleSlot {
                allows_passengers: true,
                allows_vehicles: true,
                arrival_time: None,
                cancellation_reason: reason,
                crossing: Some(crossing),
                estimate: None,
                estimate_capacity: None,
                has_passed: false,
                mate_id: mate_id.to_owned(),
                time: 100.0,
                vessel: WsfScheduleSlotVessel::<Vessel>::Fallback {
                    abbreviation: "fallback".to_owned(),
                    id: "0".to_owned(),
                    name: "Fallback".to_owned(),
                    speed: 0.0,
                    tall_vehicle_capacity: 0.0,
                    vehicle_capacity: 0.0,
                    vessel_watch_url: String::new(),
                },
                vessel_position: None,
                tide: None,
                weather: None,
                wuid: "wuid".to_owned(),
            }],
            source_updated_at: Some(Some(1.0)),
            terminal_id: terminal_id.to_owned(),
            valid_range: None,
        }
    }

    /// Poll one immediately ready synthetic notification future.
    fn block_on_ready<F: Future>(future: F) -> F::Output {
        let mut context = std::task::Context::from_waker(std::task::Waker::noop());
        let mut future = std::pin::pin!(future);
        // synthetic runtime effects must not retain pending custody
        match future.as_mut().poll(&mut context) {
            std::task::Poll::Ready(output) => output,
            std::task::Poll::Pending => {
                panic!("synthetic cancellation future unexpectedly pending")
            }
        }
    }

    /// Preserve first-observation suppression, transition deduplication, and stale pruning.
    #[test]
    fn cancellation_state_transitions_and_prunes_stale_sailings() {
        let mut state = WsfCancellationNotificationState::default();
        let mut port = Port {
            calls: Vec::new(),
            current_date: "2026-11-24".to_owned(),
            now_ms: 100_000,
        };
        let clear = schedule("2026-11-24", "7", "8", false, None);
        assert!(
            get_wsf_cancellation_notification_events(&mut state, [&clear], &mut port)
                .unwrap()
                .is_empty()
        );
        let cancelled = schedule("2026-11-24", "7", "8", true, None);
        let events =
            get_wsf_cancellation_notification_events(&mut state, [&cancelled], &mut port).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(
            events[0].event_type,
            WsfCancellationEventType::CancelledNonTidal,
        );
        assert!(
            get_wsf_cancellation_notification_events(&mut state, [&cancelled], &mut port)
                .unwrap()
                .is_empty()
        );
        assert_eq!(state.len(), 1);
        assert!(
            get_wsf_cancellation_notification_events(&mut state, std::iter::empty(), &mut port,)
                .unwrap()
                .is_empty()
        );
        assert!(state.is_empty());
    }

    /// Pin the actual source boundaries represented by the held state and dispatch fixtures.
    #[test]
    fn source_fixture_retains_transition_and_serial_dispatch_contracts() {
        assert!(CANCELLATION_SOURCE.contains("state.set(candidate.key"));
        assert!(CANCELLATION_SOURCE.contains("new Map(previousCancellationStateByKey)"));
        assert!(CANCELLATION_SOURCE.contains("return { events, commit }"));
        assert!(CANCELLATION_SOURCE.contains("removeRisksWithConfirmedCancellations(events)"));
        assert!(CANCELLATION_SOURCE.contains("date: String(Math.floor(Date.now() / 1000))"));
        assert!(CANCELLATION_SOURCE.contains("for (const event of events)"));
        assert!(CANCELLATION_SOURCE.contains("for await (const message of getSubscribedRouteMessages("));
        assert!(CANCELLATION_SOURCE.contains("await sendPush({ ...message, stillOwned })"));
    }

    /// Re-emit an unchanged cancellation when its sailing rolls onto the current service day.
    #[test]
    fn current_day_rollover_reemits_active_cancellation() {
        let mut state = WsfCancellationNotificationState::default();
        let mut port = Port {
            calls: Vec::new(),
            current_date: "2026-11-24".to_owned(),
            now_ms: 100_000,
        };
        let future = schedule("2026-11-25", "7", "8", true, None);
        assert!(
            get_wsf_cancellation_notification_events(&mut state, [&future], &mut port)
                .unwrap()
                .is_empty()
        );
        port.current_date = "2026-11-25".to_owned();
        let events =
            get_wsf_cancellation_notification_events(&mut state, [&future], &mut port).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(
            events[0].event_type,
            WsfCancellationEventType::CancelledNonTidal,
        );
    }

    /// Emit risk entry and clear transitions while suppressing a past risk clear.
    #[test]
    fn tidal_risk_entry_and_clear_respect_past_sailing_guard() {
        let mut state = WsfCancellationNotificationState::default();
        let mut port = Port {
            calls: Vec::new(),
            current_date: "2026-11-24".to_owned(),
            now_ms: 100_000,
        };
        let clear = schedule("2026-11-24", "11", "17", false, None);
        get_wsf_cancellation_notification_events(&mut state, [&clear], &mut port).unwrap();
        let mut risk = clear.clone();
        risk.slots[0].tide = Some(SlotTide {
            arrival_station_id: None,
            arrival_water_level_m: None,
            lowest_water_level_m: Some(Some(-1.0)),
            station_id: "station".to_owned(),
            water_level_m: Some(-1.0),
        });
        let events =
            get_wsf_cancellation_notification_events(&mut state, [&risk], &mut port).unwrap();
        assert_eq!(events[0].event_type, WsfCancellationEventType::TidalRisk);
        let events =
            get_wsf_cancellation_notification_events(&mut state, [&clear], &mut port).unwrap();
        assert_eq!(events[0].event_type, WsfCancellationEventType::RiskCleared);

        let mut past_state = WsfCancellationNotificationState::default();
        get_wsf_cancellation_notification_events(&mut past_state, [&clear], &mut port).unwrap();
        get_wsf_cancellation_notification_events(&mut past_state, [&risk], &mut port).unwrap();
        let mut past_clear = clear.clone();
        past_clear.slots[0].has_passed = true;
        assert!(
            get_wsf_cancellation_notification_events(&mut past_state, [&past_clear], &mut port)
                .unwrap()
                .is_empty()
        );
    }

    /// Classify a confirmed tidal cancellation ahead of projected risk.
    #[test]
    fn confirmed_tidal_cancellation_has_distinct_event_type() {
        let mut state = WsfCancellationNotificationState::default();
        let mut port = Port {
            calls: Vec::new(),
            current_date: "2026-11-24".to_owned(),
            now_ms: 100_000,
        };
        let clear = schedule("2026-11-24", "11", "17", false, None);
        get_wsf_cancellation_notification_events(&mut state, [&clear], &mut port).unwrap();
        let cancelled = schedule(
            "2026-11-24",
            "11",
            "17",
            true,
            Some(CancellationReason::Tidal),
        );
        let events =
            get_wsf_cancellation_notification_events(&mut state, [&cancelled], &mut port).unwrap();
        assert_eq!(
            events[0].event_type,
            WsfCancellationEventType::CancelledTidal,
        );
    }

    /// Format, query, and await one transitioned cancellation in exact source order.
    #[test]
    fn cancellation_send_uses_typed_query_and_shared_queue() {
        let mut state = WsfCancellationNotificationState::default();
        let mut port = Port {
            calls: Vec::new(),
            current_date: "2026-11-24".to_owned(),
            now_ms: 100_999,
        };
        let clear = schedule("2026-11-24", "7", "8", false, None);
        get_wsf_cancellation_notification_events(&mut state, [&clear], &mut port).unwrap();
        let cancelled = schedule("2026-11-24", "7", "8", true, None);
        let report = block_on_ready(send_wsf_cancellation_notifications(
            &mut state,
            [&cancelled],
            &mut port,
        ))
        .unwrap();
        assert_eq!(report.events, 1);
        assert_eq!(report.messages_awaited, 1);
        assert_eq!(
            port.calls,
            vec![
                "query:Cancellations:WSF cancelled the 1:00 PM sailing.:100:7:100:7,8",
                "push:1",
            ],
        );
    }

    /// Suppress projected route risk when either direction has a confirmed cancellation.
    #[test]
    fn confirmed_route_cancellation_suppresses_projected_risk() {
        let event =
            |event_type, terminal_id: &str, mate_id: &str| WsfCancellationNotificationEvent {
                event_type,
                is_current_service_day: true,
                key: format!("{terminal_id}:{mate_id}:100"),
                mate_id: mate_id.to_owned(),
                previous: Some(WsfCancellationPreviousState {
                    is_current_service_day: true,
                    state: WsfCancellationState::Clear,
                }),
                state: WsfCancellationState::TidalRisk,
                terminal_id: terminal_id.to_owned(),
                time: 100.0,
            };
        let events = remove_risks_with_confirmed_cancellations(vec![
            event(WsfCancellationEventType::TidalRisk, "7", "8"),
            event(WsfCancellationEventType::CancelledNonTidal, "8", "7"),
        ]);
        assert_eq!(events.len(), 1);
        assert_eq!(
            events[0].event_type,
            WsfCancellationEventType::CancelledNonTidal,
        );
    }
}
