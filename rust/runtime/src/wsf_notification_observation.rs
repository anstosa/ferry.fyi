//! Capture public short-refresh evidence without recipient or provider access.

use super::{
    notification_delivery::{
        DOCK_MS, PHASE_MS, PhaseObservation, PublicCrossing, VesselDockObservation, VesselObservation
    },
    notification_http::TripHint,
    terminal_actor::{notification_crossing_at, notification_slot_matches},
    wsf_notification_clock,
    wsf_seed_models::WsfSeedModels,
};
use ferry_application::{
    contract::{MapPoint, generated_notifications::NotificationCrossingPhase},
    jobs::{
        wsf_cancellation_notifications::{
            WsfCancellationNotificationState, WsfCancellationProjectionPort,
            WsfNotificationTerminal, get_wsf_cancellation_notification_events,
            project_wsf_cancellation_request,
        },
        wsf_delay_notifications::{
            WsfDelayNotifications, format_delay_notification, project_wsf_delay_request,
        },
        wsf_notification_actor_composition::WsfNotificationCategorySource,
        wsf_notification_cache_source::WsfNotificationCacheSource,
        wsf_notification_dispatch::WsfNotificationDispatchRequest,
        wsf_notification_model_directory::WsfNotificationModelDirectory,
        wsf_public_schedule_cache::{WsfPublicScheduleCache, WsfPublicScheduleHandle},
        wsf_public_schedule_record::WsfPublicScheduleSlot,
        wsf_sailing_lifecycle_notifications::{
            WsfSailingLifecycleBaseUrl, WsfSailingLifecycleClock,
            WsfSailingLifecycleEventType, distance_miles, project_wsf_sailing_lifecycle_request,
        },
        wsf_terminal_refresh::WsfTerminalCoordinatePresence,
        wsf_vessel_model_cache::{WsfVesselModelCache, WsfVesselPublication},
    },
};
use std::collections::BTreeMap;

const SOURCE_FRESHNESS_MS: i64 = 180_000;
const TERMINAL_DISTANCE_MILES: f64 = 0.35;
const MAX_CROSSING_AGE_SECONDS: f64 = 4.0 * 3_600.0;

#[derive(Clone, Default)]
pub(super) struct TransitionState {
    cancellation: WsfCancellationNotificationState,
    delay: WsfDelayNotifications,
    lifecycle: ferry_application::jobs::wsf_sailing_lifecycle_notifications::WsfSailingLifecycleNotificationState,
}

/// retain qualified public evidence independently of legacy markers and sql handoff
#[derive(Default)]
pub(super) struct QualifiedTransitions(BTreeMap<String, QualifiedCrossing>);

struct QualifiedCrossing {
    crossing: PublicCrossing,
    departed: u64,
    underway_ms: u64,
    prepare: Option<PhaseObservation>,
    arrival: Option<PhaseObservation>
}

impl QualifiedTransitions {
    /// project only actual public status for the durable explicit origin
    pub(super) fn observe(
        &mut self,
        vessels: &[VesselObservation],
        schedules: &WsfPublicScheduleCache,
        now_ms: u64
    ) -> Vec<PhaseObservation> {
        self.0.retain(|_, anchor| {
            now_ms.saturating_sub(anchor.underway_ms) <= DOCK_MS
                || anchor.arrival.as_ref().is_some_and(|arrival| {
                    now_ms.saturating_sub(arrival.observed_ms) < PHASE_MS
                })
        });
        vessels.iter().filter_map(|vessel| self.phase(vessel, schedules, now_ms)).collect()
    }

    /// capture a bounded phase anchor without marking it sent
    fn phase(
        &mut self,
        vessel: &VesselObservation,
        schedules: &WsfPublicScheduleCache,
        now_ms: u64
    ) -> Option<PhaseObservation> {
        let departed = vessel.departed_seconds?;
        // freshness and live service gate both phases before the shared due key
        if !vessel.fresh_at(now_ms) {
            return None;
        }
        // only newer unique underway evidence can replace the captured crossing
        if let Some(crossing) = &vessel.underway {
            let anchor = self.0.entry(vessel.vessel.clone()).or_insert_with(|| {
                QualifiedCrossing::underway(crossing, departed, vessel.source_ms)
            });
            if vessel.source_ms < anchor.underway_ms {
                return None;
            }
            if anchor.crossing != *crossing || anchor.departed != departed {
                if vessel.source_ms == anchor.underway_ms {
                    return None;
                }
                *anchor = QualifiedCrossing::underway(crossing, departed, vessel.source_ms);
            }
            anchor.underway_ms = vessel.source_ms;
            let eta = vessel.disembark_eta()?;
            return anchor.arrival.is_none().then(|| {
                anchor.prepare.get_or_insert_with(|| {
                    qualified_phase(crossing, departed, vessel, NotificationCrossingPhase::PrepareDisembark, Some(eta))
                }).clone()
            });
        }
        let anchor = self.0.get_mut(&vessel.vessel)?;
        // ignore stale and contradictory docks without consuming the underway anchor
        if anchor.departed != departed || !vessel.destination_dock(&anchor.crossing) {
            return None;
        }
        let crossing = &anchor.crossing;
        notification_slot_matches(schedules, &crossing.departure, &crossing.arrival,
            &crossing.service_date, crossing.scheduled_seconds as f64, &crossing.vessel)?;
        // replay the qualified dock during its first deadline, even after legacy dockedTime clears
        if let Some(arrival) = &anchor.arrival {
            return (Some(vessel.source_ms) >= arrival.source_ms).then(|| arrival.clone());
        }
        if !vessel.follows_underway(anchor.underway_ms) {
            return None;
        }
        let arrival = qualified_phase(crossing, departed, vessel, NotificationCrossingPhase::Arrived, None);
        anchor.arrival = Some(arrival.clone());
        Some(arrival)
    }
}

impl QualifiedCrossing {
    /// begin fresh evidence for one exact departed slot
    fn underway(crossing: &PublicCrossing, departed: u64, source_ms: u64) -> Self {
        Self { crossing: crossing.clone(), departed, underway_ms: source_ms, prepare: None, arrival: None }
    }
}

pub(super) struct ShortObservation {
    pub(super) legacy: Option<Vec<WsfNotificationDispatchRequest>>,
    pub(super) transitions: TransitionState,
    pub(super) phases: Vec<PhaseObservation>,
    pub(super) vessels: Vec<VesselObservation>,
    pub(super) cancelled: Vec<PublicCrossing>,
}

/// Project category candidates in source order using only the actor's current cache.
pub(super) fn capture(
    models: &WsfSeedModels,
    vessels: &WsfVesselModelCache,
    schedules: &WsfPublicScheduleCache,
    base_url: &WsfSailingLifecycleBaseUrl,
    mut transitions: TransitionState,
    qualified: &mut QualifiedTransitions
) -> ShortObservation {
    let directory =
        WsfNotificationModelDirectory::new(models.terminal_cache(), vessels.read_view());
    let mut clock = wsf_notification_clock::Clock::new();
    let mut source =
        WsfNotificationCacheSource::new(schedules, &directory, &mut clock, base_url.clone());
    let mut legacy = project_cancellation_and_delay(&mut transitions, &mut source).ok();
    let handles = schedules.ordered_handles();
    let snapshot = source
        .lifecycle_snapshot()
        .expect("cache snapshot is infallible");
    let now = source.local_now_seconds();
    let lifecycle = transitions
        .lifecycle
        .collect_events(&snapshot, now, || source.service_date());
    let lifecycle = lifecycle.unwrap_or_else(|_| {
        legacy = None;
        Vec::new()
    });
    // only boarding and departure stay in the nonpersistent queue
    for event in lifecycle {
        match event.event_type {
            WsfSailingLifecycleEventType::PrepareBoard | WsfSailingLifecycleEventType::Departed => {
                let projected =
                    project_wsf_sailing_lifecycle_request(&snapshot, &mut source, base_url, &event);
                match (&mut legacy, projected) {
                    (Some(batch), Ok(candidate)) => batch.extend(candidate),
                    (_, Err(_)) => legacy = None,
                    _ => {}
                }
            }
            WsfSailingLifecycleEventType::PrepareDisembark
            | WsfSailingLifecycleEventType::Arrived => {}
        }
    }
    let now_ms = (now * 1_000.0).round() as i64;
    let cancelled = capture_cancellations(&handles, now);
    let terminals = models
        .terminal_cache()
        .ordered_handles()
        .into_iter()
        .filter_map(|handle| {
            let terminal = handle.publication();
            let record = &terminal.record;
            let (
                WsfTerminalCoordinatePresence::Value(latitude),
                WsfTerminalCoordinatePresence::Value(longitude),
            ) = (record.latitude, record.longitude)
            else {
                return None;
            };
            Some((
                record.id.clone(),
                MapPoint {
                    latitude,
                    longitude,
                },
            ))
        })
        .collect::<Vec<_>>();
    let observations = vessels
        .ordered_handles()
        .into_iter()
        .filter_map(|handle| {
            observe_vessel(
                &handle.publication(),
                vessels,
                schedules,
                &terminals,
                now_ms,
            )
        })
        .collect::<Vec<_>>();
    let phases = qualified.observe(&observations, schedules, now_ms.max(0) as u64);
    ShortObservation {
        legacy,
        transitions,
        phases,
        vessels: observations,
        cancelled,
    }
}

/// Preserve existing cancellation-before-delay projection and formatter order.
fn project_cancellation_and_delay<S: WsfNotificationCategorySource>(
    transitions: &mut TransitionState,
    source: &mut S,
) -> Result<Vec<WsfNotificationDispatchRequest>, ()> {
    let records = source.cancellation_records().map_err(|_| ())?;
    let mut cancellation = CancellationSource(source);
    let events = get_wsf_cancellation_notification_events(
        &mut transitions.cancellation,
        records.iter().map(std::rc::Rc::as_ref),
        &mut cancellation,
    )
    .map_err(|_| ())?;
    let mut legacy = Vec::new();
    // cancellation transitions remain first in the admitted batch
    for event in events {
        legacy.extend(project_wsf_cancellation_request(event, &mut cancellation).map_err(|_| ())?);
    }
    let handles = source.delay_handles().map_err(|_| ())?;
    let delays = transitions.delay.events(&handles, source).map_err(|_| ())?;
    // threshold and recovery events follow all cancellation work
    for event in delays {
        // missing terminal display data skips the original candidate
        if let Some(content) = format_delay_notification(&event, source) {
            legacy.push(project_wsf_delay_request(
                event.route(),
                content,
                source.delay_now_epoch_millis(),
            ));
        }
    }
    Ok(legacy)
}

struct CancellationSource<'a, S>(&'a mut S);

impl<S: WsfNotificationCategorySource> WsfCancellationProjectionPort for CancellationSource<'_, S> {
    type Error = S::CancellationRuntimeError;

    /// Sample the existing cancellation service-date authority.
    fn current_service_date(&mut self) -> Result<String, Self::Error> {
        self.0.cancellation_service_date()
    }

    /// Look up the source terminal label and slug.
    fn terminal(&mut self, terminal_id: &str) -> Option<WsfNotificationTerminal> {
        self.0.cancellation_terminal(terminal_id)
    }

    /// Use the existing cancellation sailing label formatter.
    fn sailing_time_label(&mut self, time: f64) -> Result<String, Self::Error> {
        self.0.cancellation_sailing_time_label(time)
    }

    /// Borrow the reviewed public base URL.
    fn base_url(&self) -> &str {
        self.0.cancellation_base_url()
    }

    /// Read the original cancellation payload clock.
    fn now_epoch_ms(&mut self) -> i64 {
        self.0.cancellation_now_epoch_millis()
    }
}

/// use the actual first qualifying receipt as durable expiry authority
fn qualified_phase(
    crossing: &PublicCrossing,
    departed: u64,
    vessel: &VesselObservation,
    phase: NotificationCrossingPhase,
    eta_seconds: Option<u64>
) -> PhaseObservation {
    PhaseObservation {
        crossing: crossing.clone(),
        phase,
        observed_ms: vessel.received_ms,
        source_ms: Some(vessel.source_ms),
        departed_seconds: Some(departed),
        eta_seconds
    }
}

/// share the canonical directed slot cancellation gate with enrollment
pub(super) fn notification_slot_cancelled(slot: &WsfPublicScheduleSlot) -> bool {
    slot.cancellation_reason.is_some()
        || slot.crossing.as_ref().is_some_and(|crossing| crossing.is_cancelled.is_truthy())
}

/// capture definitive cancellation independently of live vessel status
pub(super) fn capture_cancellations(handles: &[WsfPublicScheduleHandle], now: f64) -> Vec<PublicCrossing> {
    handles
        .iter()
        .flat_map(|handle| {
            let schedule = handle.snapshot();
            schedule
                .slots
                .iter()
                .filter_map(|slot| {
                    // both canonical cancellation forms retire a matching trip
                    if slot.time < now - MAX_CROSSING_AGE_SECONDS
                        || slot.time > now + MAX_CROSSING_AGE_SECONDS
                        || !notification_slot_cancelled(slot)
                    {
                        return None;
                    }
                    Some(PublicCrossing {
                        service_date: schedule.date.clone(),
                        departure: schedule.terminal_id.clone(),
                        arrival: schedule.mate_id.clone(),
                        vessel: String::new(),
                        scheduled_seconds: whole_seconds(slot.time)?,
                    })
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

/// Capture source identity, optional dock corroboration and the unique underway slot.
fn observe_vessel(
    vessel: &WsfVesselPublication,
    vessels: &WsfVesselModelCache,
    schedules: &WsfPublicScheduleCache,
    terminals: &[(String, MapPoint)],
    now_ms: i64,
) -> Option<VesselObservation> {
    let status = vessel.status.as_ref();
    let upstream = status.raw_source_status?;
    let received_ms = *status.status_updated_at.as_option()?;
    // an updated fetch does not make an old upstream vessel row current
    if ![upstream.observed_at_ms, received_ms]
        .into_iter()
        .all(|at| (0..=SOURCE_FRESHNESS_MS).contains(&now_ms.saturating_sub(at)))
    {
        return None;
    }
    let at_dock = *status.is_at_dock.as_option()?;
    let departed_seconds = whole_seconds(upstream.departed_seconds);
    let departing = status
        .departing_terminal_id
        .as_option()
        .map(ToString::to_string);
    let arriving = status
        .arriving_terminal_id
        .as_option()
        .map(ToString::to_string);
    let underway = (|| {
        let crossing = notification_crossing_at(
            vessels,
            schedules,
            TripHint {
                vessel_id: vessel.metadata.id.clone(),
                departed_at: departed_seconds?,
                departure_terminal_id: departing.clone()?,
                arrival_terminal_id: arriving.clone()?,
            },
            now_ms,
        )?;
        Some(PublicCrossing {
            service_date: crossing.service_date,
            departure: crossing.departure,
            arrival: crossing.arrival,
            vessel: crossing.vessel,
            scheduled_seconds: crossing.scheduled_seconds,
        })
    })();
    let dock = at_dock.then(|| VesselDockObservation {
        departing,
        arriving,
        loading: None,
        present_terminal: status
            .location
            .as_option()
            .and_then(|location| unique_nearby_terminal(location, terminals)),
    });
    Some(VesselObservation {
        vessel: vessel.metadata.id.clone(),
        source_ms: upstream.observed_at_ms.try_into().ok()?,
        received_ms: received_ms.try_into().ok()?,
        departed_seconds,
        in_service: upstream.in_service
            && vessel.metadata.in_service
            && !vessel.metadata.in_maintenance,
        at_dock,
        underway,
        eta_seconds: status
            .estimated_arrival_time
            .as_option()
            .copied()
            .and_then(whole_seconds),
        dock,
    })
}

/// Require exclusive proximity to corroborate a terminal-field flip.
fn unique_nearby_terminal(location: &MapPoint, terminals: &[(String, MapPoint)]) -> Option<String> {
    let mut nearby = terminals
        .iter()
        .filter(|(_, point)| distance_miles(location, point) <= TERMINAL_DISTANCE_MILES);
    let (terminal, _) = nearby.next()?;
    nearby.next().is_none().then(|| terminal.clone())
}

/// Accept only normalized integral public sailing timestamps.
fn whole_seconds(seconds: f64) -> Option<u64> {
    (seconds.fract() == 0.0 && (1.0..=253_402_300_799.0).contains(&seconds))
        .then_some(seconds as u64)
}
