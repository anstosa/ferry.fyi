//! Project one WSF vessel location into the existing in-memory vessel cache.

use crate::contract::{GpsDelayDetails, MapPoint};

use super::{
    leaderboard_vessel_snapshot_row::parse_wsf_source_observed_at_ms,
    wsf_corrected_departure::{
        CorrectedDepartureEffects, CorrectedDepartureError, CorrectedDepartureSummary,
        StartedCorrectedDeparture, corrected_departure_input, start_corrected_departure,
    },
    wsf_gps_delay::{
        FindGpsDelayLegInput, GpsDelayForLegInput, GpsDelaySchedule, GpsDelayTerminal,
        GpsDelayTerminalId, ResolveVesselDepartureInput, calculate_gps_delay_for_leg,
        find_gps_delay_leg, resolve_vessel_departure_time,
    },
    wsf_schedule_pair_refresh::wsf_date_to_timestamp,
    wsf_short_refresh_json::{WsfOptionalNullable, WsfVesselLocation},
    wsf_vessel_status_refresh::WsfVesselStatusMutation,
};

/// Pair original cache objects needed for corrections with their GPS projections.
#[derive(Clone, Debug, PartialEq)]
pub struct WsfVesselStatusSchedules<S> {
    pub correction_schedules: Vec<S>,
    pub gps_schedules: Vec<GpsDelaySchedule>,
}

/// Preserve cached fields read before constructing one `Object.assign` update.
#[derive(Clone, Debug, PartialEq)]
pub struct WsfCachedVesselStatus {
    pub departure_delta: WsfOptionalNullable<f64>,
    pub info: WsfVesselStatusInfo,
    pub is_at_dock: WsfOptionalNullable<bool>,
}

/// Preserve optional and nullable fields spread from the current vessel info object.
#[derive(Clone, Debug, PartialEq)]
pub struct WsfVesselStatusInfo {
    pub ada: WsfOptionalNullable<String>,
    pub crossing: WsfOptionalNullable<String>,
}

/// retain public source evidence on the server's private vessel publication
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WsfRawVesselSourceStatus {
    pub observed_at_ms: i64,
    pub departed_seconds: f64,
    pub in_service: bool,
}

/// Carry every field explicitly assigned by `vessel.update(data)`.
#[derive(Clone, Debug, PartialEq)]
pub struct WsfVesselStatusUpdate {
    pub arriving_terminal_id: WsfOptionalNullable<i64>,
    pub departing_terminal_id: i64,
    pub departed_time: WsfOptionalNullable<f64>,
    pub departure_delta: WsfOptionalNullable<f64>,
    pub scheduled_departure_time: f64,
    pub gps_delay: WsfOptionalNullable<GpsDelayDetails>,
    pub docked_time: WsfOptionalNullable<i64>,
    pub estimated_arrival_time: f64,
    pub heading: f64,
    pub id: String,
    pub is_at_dock: bool,
    pub location: MapPoint,
    pub mmsi: WsfOptionalNullable<f64>,
    pub speed: f64,
    pub status_updated_at: i64,
    pub raw_source_status: Option<WsfRawVesselSourceStatus>,
    pub info: WsfVesselStatusInfo,
}

/// Name a correction timestamp that cannot enter the accepted integer port.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfCorrectionTimestampField {
    Observed,
    Resolved,
    Reported,
}

/// Preserve a local adaptation failure or the accepted correction-port failure.
#[derive(Debug, Eq, PartialEq)]
pub enum WsfCorrectedDepartureFailure<E> {
    InvalidTimestampDomain { field: WsfCorrectionTimestampField },
    Port(CorrectedDepartureError<E>),
}

/// Hold either an active correction barrier or its already-deferred rejection.
///
/// The outer `await_corrected_departures` adapter must take custody of the complete
/// receipt vector before observing any rejection, matching `Promise.all` attachment.
/// Returning after completing only the first receipt would abandon sibling custody.
#[derive(Debug, Eq, PartialEq)]
#[must_use = "a corrected-departure receipt must be joined exactly once"]
pub enum WsfCorrectedDepartureReceipt<T, E> {
    Started(StartedCorrectedDeparture<T>),
    Rejected(WsfCorrectedDepartureFailure<E>),
}

impl<T, E> WsfCorrectedDepartureReceipt<T, E> {
    /// Join one already-attached receipt without replaying a deferred rejection.
    pub fn complete<C>(
        self,
        effects: &mut C,
    ) -> Result<CorrectedDepartureSummary, WsfCorrectedDepartureFailure<E>>
    where
        C: CorrectedDepartureEffects<Error = E, UpdateTask = T>,
    {
        match self {
            Self::Started(started) => started
                .complete(effects)
                .map_err(WsfCorrectedDepartureFailure::Port),
            Self::Rejected(error) => Err(error),
        }
    }
}

/// Keep cache access and publication adjacent to the accepted correction port.
pub trait WsfVesselStatusProjectionEffects: CorrectedDepartureEffects {
    type Vessel;

    /// Return the exact cached vessel handle indexed by its public string ID.
    fn find_cached_vessel(&mut self, vessel_id: &str) -> Option<Self::Vessel>;

    /// Snapshot the fields read from the cached vessel before mutation.
    fn cached_vessel_status(&mut self, vessel: &Self::Vessel) -> WsfCachedVesselStatus;

    /// Apply every field, treating `Absent` as explicit JavaScript `undefined`.
    fn update_cached_vessel(&mut self, vessel: &mut Self::Vessel, update: WsfVesselStatusUpdate);

    /// Publish the already-mutated vessel through the existing cache save operation.
    fn save_cached_vessel(&mut self, vessel: &mut Self::Vessel);

    /// Refresh mutable schedule fields that a prior synchronous correction start changed.
    fn refresh_gps_schedule_deltas(
        &mut self,
        _schedules: &mut WsfVesselStatusSchedules<Self::Schedule>,
    ) {
    }

    /// Delegate one outer `WsfVesselStatusEffects::process_location` call.
    fn project_location(
        &mut self,
        location: &WsfVesselLocation,
        schedules: &WsfVesselStatusSchedules<Self::Schedule>,
        terminals: &[GpsDelayTerminal],
        received_at_ms: i64,
    ) -> WsfVesselStatusMutation<WsfCorrectedDepartureReceipt<Self::UpdateTask, Self::Error>>
    where
        Self: Sized,
    {
        process_wsf_vessel_location(self, location, schedules, terminals, received_at_ms)
    }
}

/// Apply one location after refreshing only prior synchronous schedule mutations.
pub fn process_live_wsf_vessel_location<E: WsfVesselStatusProjectionEffects>(
    effects: &mut E,
    location: &WsfVesselLocation,
    schedules: &mut WsfVesselStatusSchedules<E::Schedule>,
    terminals: &[GpsDelayTerminal],
    received_at_ms: i64,
) -> WsfVesselStatusMutation<WsfCorrectedDepartureReceipt<E::UpdateTask, E::Error>> {
    let vessel_id = location.vessel_id.to_string();
    // missing metadata skips schedule reads and every downstream mutation
    let Some(vessel) = effects.find_cached_vessel(&vessel_id) else {
        return WsfVesselStatusMutation::SkippedMissingMetadata;
    };
    effects.refresh_gps_schedule_deltas(schedules);
    process_cached_wsf_vessel_location(
        effects,
        vessel,
        vessel_id,
        location,
        schedules,
        terminals,
        received_at_ms,
    )
}

/// Apply the exact per-location branch used by the current vessel-status refresh.
pub fn process_wsf_vessel_location<E: WsfVesselStatusProjectionEffects>(
    effects: &mut E,
    location: &WsfVesselLocation,
    schedules: &WsfVesselStatusSchedules<E::Schedule>,
    terminals: &[GpsDelayTerminal],
    received_at_ms: i64,
) -> WsfVesselStatusMutation<WsfCorrectedDepartureReceipt<E::UpdateTask, E::Error>> {
    let vessel_id = location.vessel_id.to_string();
    // missing metadata skips every downstream read and mutation
    let Some(vessel) = effects.find_cached_vessel(&vessel_id) else {
        return WsfVesselStatusMutation::SkippedMissingMetadata;
    };
    process_cached_wsf_vessel_location(
        effects,
        vessel,
        vessel_id,
        location,
        schedules,
        terminals,
        received_at_ms,
    )
}

/// Project one location after its exact metadata object and schedule view are selected.
fn process_cached_wsf_vessel_location<E: WsfVesselStatusProjectionEffects>(
    effects: &mut E,
    mut vessel: E::Vessel,
    vessel_id: String,
    location: &WsfVesselLocation,
    schedules: &WsfVesselStatusSchedules<E::Schedule>,
    terminals: &[GpsDelayTerminal],
    received_at_ms: i64,
) -> WsfVesselStatusMutation<WsfCorrectedDepartureReceipt<E::UpdateTask, E::Error>> {
    let previous = effects.cached_vessel_status(&vessel);
    let departed_time = parse_optional_wsf_date(location.left_dock.as_deref());
    let reported_departure_time = parse_optional_wsf_date(location.scheduled_departure.as_deref());
    let vessel_location = MapPoint {
        latitude: location.latitude,
        longitude: location.longitude,
    };
    let arrival_terminal_id = gps_terminal_id(&location.arriving_terminal_id);
    let departure_terminal_id = GpsDelayTerminalId::Number(location.departing_terminal_id as f64);
    let now_seconds = received_at_ms as f64 / 1_000.0;
    let departure_time = resolve_vessel_departure_time(ResolveVesselDepartureInput {
        arrival_terminal_id,
        departed_time: Some(departed_time),
        departure_terminal_id: Some(departure_terminal_id),
        is_at_dock: Some(location.at_dock),
        now: Some(now_seconds),
        scheduled_departure_time: Some(reported_departure_time),
        schedules: &schedules.gps_schedules,
        terminals,
        vessel_id: &vessel_id,
        vessel_location: Some(&vessel_location),
    })
    .unwrap_or(reported_departure_time);
    let is_unobserved_docked_rollover =
        location.at_dock && departure_time != reported_departure_time;
    // withhold the stale dock event after rollover
    let observed_departed_time = if is_unobserved_docked_rollover {
        None
    } else {
        Some(departed_time)
    };
    let estimated_arrival_time = parse_optional_wsf_date(location.eta.as_deref());
    let observed_departure_delta = observed_departed_time
        .filter(|value| is_js_number_truthy(*value) && is_js_number_truthy(departure_time))
        .map(|value| value - departure_time);
    // retain the prior delta without a complete dock event
    let departure_delta = if let Some(value) = observed_departure_delta {
        WsfOptionalNullable::Value(value)
    } else {
        previous.departure_delta.clone()
    };
    let corrected_departure = corrected_departure_receipt(
        effects,
        &schedules.correction_schedules,
        observed_departed_time,
        location.departing_terminal_id,
        departure_time,
        reported_departure_time,
        &vessel_id,
    );
    let gps_delay_leg = find_gps_delay_leg(FindGpsDelayLegInput {
        arrival_terminal_id,
        departure_terminal_id: Some(departure_terminal_id),
        scheduled_departure_time: Some(departure_time),
        schedules: &schedules.gps_schedules,
        terminals,
        vessel_id: &vessel_id,
    });
    let dock_delay_seconds = observed_departure_delta;
    let eta_delay_seconds = gps_delay_leg.as_ref().and_then(|leg| {
        // javascript skips a falsey eta before subtraction
        is_js_number_truthy(estimated_arrival_time)
            .then_some(estimated_arrival_time - leg.scheduled_arrival_time)
    });
    let gps_delay = gps_delay_leg.as_ref().and_then(|leg| {
        calculate_gps_delay_for_leg(GpsDelayForLegInput {
            dock_delay_seconds,
            eta_delay_seconds,
            leg,
            now: now_seconds,
            vessel_location: Some(&vessel_location),
        })
    });
    // timestamp only a new dock transition
    let docked_time = if location.at_dock && previous.is_at_dock.as_option() != Some(&true) {
        WsfOptionalNullable::Value(received_at_ms)
    } else {
        WsfOptionalNullable::Absent
    };
    let mut info = previous.info;
    info.crossing = location.eta_basis.clone();
    let update = WsfVesselStatusUpdate {
        arriving_terminal_id: location.arriving_terminal_id.clone(),
        departing_terminal_id: location.departing_terminal_id,
        departed_time: observed_departed_time
            .map_or(WsfOptionalNullable::Absent, WsfOptionalNullable::Value),
        departure_delta,
        scheduled_departure_time: departure_time,
        gps_delay: gps_delay.map_or(WsfOptionalNullable::Absent, WsfOptionalNullable::Value),
        docked_time,
        estimated_arrival_time,
        heading: location.heading,
        id: vessel_id,
        is_at_dock: location.at_dock,
        location: vessel_location,
        mmsi: location
            .mmsi
            .map_or(WsfOptionalNullable::Absent, WsfOptionalNullable::Value),
        speed: location.speed,
        status_updated_at: received_at_ms,
        raw_source_status: parse_wsf_source_observed_at_ms(&location.time_stamp)
            .map(|observed_at_ms| WsfRawVesselSourceStatus {
                observed_at_ms,
                departed_seconds: departed_time,
                in_service: location.in_service,
            }),
        info,
    };
    effects.update_cached_vessel(&mut vessel, update);
    effects.save_cached_vessel(&mut vessel);
    WsfVesselStatusMutation::Updated {
        at_dock: location.at_dock,
        corrected_departure,
    }
}

/// Parse a missing WSF date through the same zero fallback as the source helper.
fn parse_optional_wsf_date(value: Option<&str>) -> f64 {
    wsf_date_to_timestamp(value.unwrap_or(""))
}

/// Adapt an optional-nullable arrival ID to the GPS helper input.
fn gps_terminal_id(value: &WsfOptionalNullable<i64>) -> Option<GpsDelayTerminalId<'static>> {
    value
        .as_option()
        .map(|value| GpsDelayTerminalId::Number(*value as f64))
}

/// Start the accepted corrected-departure task before the public cache update.
fn corrected_departure_receipt<E: WsfVesselStatusProjectionEffects>(
    effects: &mut E,
    schedules: &[E::Schedule],
    observed_departed_time: Option<f64>,
    departure_terminal_id: i64,
    departure_time: f64,
    reported_departure_time: f64,
    vessel_id: &str,
) -> Option<WsfCorrectedDepartureReceipt<E::UpdateTask, E::Error>> {
    // a withheld dock event requests no correction
    let observed_value = observed_departed_time?;
    // mirror the source correction guard
    if !is_js_number_truthy(observed_value)
        || !is_js_number_truthy(departure_time)
        || !is_js_number_truthy(reported_departure_time)
        || departure_time == reported_departure_time
    {
        return None;
    }
    // adapt the observed timestamp without saturation
    let observed_departed_time = match exact_seconds(observed_value) {
        Some(value) => value,
        None => {
            return Some(WsfCorrectedDepartureReceipt::Rejected(
                WsfCorrectedDepartureFailure::InvalidTimestampDomain {
                    field: WsfCorrectionTimestampField::Observed,
                },
            ));
        }
    };
    // adapt the resolved timestamp without saturation
    let departure_time = match exact_seconds(departure_time) {
        Some(value) => value,
        None => {
            return Some(WsfCorrectedDepartureReceipt::Rejected(
                WsfCorrectedDepartureFailure::InvalidTimestampDomain {
                    field: WsfCorrectionTimestampField::Resolved,
                },
            ));
        }
    };
    // adapt the reported timestamp without saturation
    let reported_departure_time = match exact_seconds(reported_departure_time) {
        Some(value) => value,
        None => {
            return Some(WsfCorrectedDepartureReceipt::Rejected(
                WsfCorrectedDepartureFailure::InvalidTimestampDomain {
                    field: WsfCorrectionTimestampField::Reported,
                },
            ));
        }
    };
    // reuse the accepted correction guard and input
    let input = corrected_departure_input(
        Some(observed_departed_time),
        departure_terminal_id.to_string(),
        departure_time,
        reported_departure_time,
        vessel_id.to_owned(),
    )?;
    // preserve a synchronous setup error as a deferred rejection
    Some(
        match start_corrected_departure(&input, schedules, effects) {
            Ok(started) => WsfCorrectedDepartureReceipt::Started(started),
            Err(error) => {
                WsfCorrectedDepartureReceipt::Rejected(WsfCorrectedDepartureFailure::Port(error))
            }
        },
    )
}

/// Convert rounded WSF seconds into the accepted correction-port domain.
fn exact_seconds(value: f64) -> Option<i64> {
    const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;
    // accept finite nonnegative javascript-safe integer seconds
    if !value.is_finite() || value.fract() != 0.0 || !(0.0..=MAX_SAFE_INTEGER).contains(&value) {
        return None;
    }
    Some(value as i64)
}

/// Match JavaScript number truthiness for source timestamp guards.
fn is_js_number_truthy(value: f64) -> bool {
    value != 0.0 && !value.is_nan()
}
