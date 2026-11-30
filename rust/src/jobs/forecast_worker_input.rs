//! complete owned production forecast worker input normalization

use crate::contract::{
    CancellationReason, CrossingEstimate, Schedule, Slot, SlotTide, SlotWeather, TsNumber,
    ValidRange, Vessel,
};
use crate::jobs::forecast_live_crossing::{ForecastEstimateCapacity, ForecastLiveCrossing};

/// Preserve either a complete public vessel or the real partial forecast fields.
#[derive(Clone, Debug, PartialEq)]
pub enum ForecastWorkVessel {
    Complete(Box<Vessel>),
    Partial {
        abbreviation: String,
        id: String,
        name: String,
        speed: TsNumber,
        tall_vehicle_capacity: TsNumber,
        vehicle_capacity: TsNumber,
        vessel_watch_url: String,
    },
}

impl ForecastWorkVessel {
    /// Read the actual vehicle capacity without synthesizing a complete vessel.
    pub fn vehicle_capacity(&self) -> TsNumber {
        match self {
            Self::Complete(vessel) => vessel.vehicle_capacity,
            Self::Partial {
                vehicle_capacity, ..
            } => *vehicle_capacity,
        }
    }

    /// Read the actual tall-vehicle capacity without synthesizing a complete vessel.
    pub fn tall_vehicle_capacity(&self) -> TsNumber {
        match self {
            Self::Complete(vessel) => vessel.tall_vehicle_capacity,
            Self::Partial {
                tall_vehicle_capacity,
                ..
            } => *tall_vehicle_capacity,
        }
    }
}

impl From<Vessel> for ForecastWorkVessel {
    /// Preserve a complete canonical vessel behind the detached work representation.
    fn from(vessel: Vessel) -> Self {
        Self::Complete(Box::new(vessel))
    }
}

/// Own the generated slot shape while admitting an honestly partial vessel.
#[derive(Clone, Debug, PartialEq)]
pub struct ForecastWorkSlot {
    pub allows_passengers: bool,
    pub allows_vehicles: bool,
    pub arrival_time: Option<TsNumber>,
    pub cancellation_reason: Option<CancellationReason>,
    pub crossing: Option<ForecastLiveCrossing>,
    pub estimate: Option<CrossingEstimate>,
    pub estimate_capacity: Option<ForecastEstimateCapacity>,
    pub has_passed: bool,
    pub mate_id: String,
    pub time: TsNumber,
    pub vessel: ForecastWorkVessel,
    pub vessel_position: Option<TsNumber>,
    pub tide: Option<SlotTide>,
    pub weather: Option<SlotWeather>,
    pub wuid: String,
}

impl From<Slot> for ForecastWorkSlot {
    /// Preserve every canonical slot field while wrapping its complete vessel.
    fn from(slot: Slot) -> Self {
        Self {
            allows_passengers: slot.allows_passengers,
            allows_vehicles: slot.allows_vehicles,
            arrival_time: slot.arrival_time,
            cancellation_reason: slot.cancellation_reason,
            crossing: slot.crossing.map(Into::into),
            estimate: slot.estimate,
            estimate_capacity: None,
            has_passed: slot.has_passed,
            mate_id: slot.mate_id,
            time: slot.time,
            vessel: slot.vessel.into(),
            vessel_position: slot.vessel_position,
            tide: slot.tide,
            weather: slot.weather,
            wuid: slot.wuid,
        }
    }
}

/// Own the generated schedule shape with detached forecast work slots.
#[derive(Clone, Debug, PartialEq)]
pub struct ForecastWorkSchedule {
    pub date: String,
    pub key: String,
    pub valid_range: Option<ValidRange>,
    pub slots: Vec<ForecastWorkSlot>,
    pub terminal_id: String,
    pub mate_id: String,
    pub source_updated_at: Option<Option<TsNumber>>,
}

impl From<Schedule> for ForecastWorkSchedule {
    /// Preserve every canonical schedule field in the detached work representation.
    fn from(schedule: Schedule) -> Self {
        Self {
            date: schedule.date,
            key: schedule.key,
            valid_range: schedule.valid_range,
            slots: schedule
                .slots
                .into_iter()
                .map(ForecastWorkSlot::from)
                .collect(),
            terminal_id: schedule.terminal_id,
            mate_id: schedule.mate_id,
            source_updated_at: schedule.source_updated_at,
        }
    }
}

/// Preserve the private model field's complete pre-normalization value space.
#[derive(Clone, Debug, PartialEq)]
pub enum ForecastCapacityReportingStartedAtObservation {
    Absent,
    Null,
    Number(f64),
}

/// Preserve the database-backed route ID's actual int4-versus-text runtime shape.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ForecastWorkerRawRouteId {
    Int4(i32),
    Text(String),
}

impl ForecastWorkerRawRouteId {
    /// Verify that this raw driver identity names the same canonical route string.
    pub(crate) fn matches_canonical(&self, canonical: &str) -> bool {
        match self {
            Self::Int4(value) => value.to_string() == canonical,
            Self::Text(value) => value == canonical,
        }
    }
}

/// Expose the native route-ID value while borrowing validated canonical text.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastWorkerRouteIdRef<'a> {
    Int4(i32),
    Text(&'a str),
}

/// Retain only the validated runtime shape because canonical text already owns its bytes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ForecastWorkerRouteIdShape {
    Int4(i32),
    Text,
}

impl ForecastWorkerRouteIdShape {
    /// Resolve this shape against the exact paired canonical route ID.
    fn resolve<'a>(self, canonical: &'a str) -> ForecastWorkerRouteIdRef<'a> {
        match self {
            Self::Int4(value) => ForecastWorkerRouteIdRef::Int4(value),
            Self::Text => ForecastWorkerRouteIdRef::Text(canonical),
        }
    }
}

/// Bind all private values to the same exact shared crossing observation.
#[derive(Clone, Debug, PartialEq)]
pub struct ForecastWorkerPrivateCrossingObservation {
    pub arrival_id: ForecastWorkerRawRouteId,
    pub capacity_reporting_started_at: ForecastCapacityReportingStartedAtObservation,
    pub departure_id: ForecastWorkerRawRouteId,
}

/// Identify which private route ID disagreed with the canonical logical crossing.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastWorkerRouteIdField {
    ArrivalId,
    DepartureId,
}

/// Refuse private route shapes that belong to a different logical crossing.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ForecastWorkerRouteIdMismatch {
    pub canonical: String,
    pub field: ForecastWorkerRouteIdField,
    pub observed: ForecastWorkerRawRouteId,
    pub schedule_index: usize,
    pub slot_index: usize,
}

/// Preserve why the required worker field became null while exposing its exact wire value.
#[derive(Clone, Debug, PartialEq)]
pub enum ForecastWorkerCapacityReportingStartedAt {
    NullFromAbsent,
    Null,
    Finite(f64),
    NullFromNonFinite { source_bits: u64 },
}

impl ForecastWorkerCapacityReportingStartedAt {
    /// Return the exact required worker number-or-null value.
    pub fn wire_value(&self) -> Option<f64> {
        match self {
            Self::Finite(value) => Some(*value),
            Self::NullFromAbsent | Self::Null | Self::NullFromNonFinite { .. } => None,
        }
    }

    /// Recover a nonfinite observed number without treating it as worker data.
    pub fn nonfinite_source_value(&self) -> Option<f64> {
        match self {
            Self::NullFromNonFinite { source_bits } => Some(f64::from_bits(*source_bits)),
            _ => None,
        }
    }
}

/// Borrow the exact crossing occurrence currently consumed by the owned projection.
pub struct ForecastWorkerCrossingIdentity<'a> {
    pub crossing: &'a ForecastLiveCrossing,
    pub schedule_index: usize,
    pub schedule_key: &'a str,
    pub slot_index: usize,
    pub slot_time: f64,
    pub slot_wuid: &'a str,
}

/// Observe worker-private state only while visiting its exact shared crossing occurrence.
pub trait ForecastWorkerPrivateCrossingPort {
    /// Return all private runtime values for this exact consumed crossing.
    fn observe_private_crossing(
        &mut self,
        identity: ForecastWorkerCrossingIdentity<'_>,
    ) -> ForecastWorkerPrivateCrossingObservation;
}

/// Carry private runtime shapes aligned to one exact canonical crossing.
#[derive(Clone, Debug, PartialEq)]
struct ForecastWorkerCrossingPrivateInput {
    arrival_id: ForecastWorkerRouteIdShape,
    capacity_reporting_started_at: ForecastWorkerCapacityReportingStartedAt,
    departure_id: ForecastWorkerRouteIdShape,
}

/// Reuse the canonical shared schedule while retaining aligned private crossing inputs.
#[derive(Clone, Debug, PartialEq)]
pub struct ForecastWorkerScheduleInput {
    shared: ForecastWorkSchedule,
    crossing_private_by_slot: Vec<Option<ForecastWorkerCrossingPrivateInput>>,
}

impl ForecastWorkerScheduleInput {
    /// Read the complete normalized canonical schedule.
    pub fn shared(&self) -> &ForecastWorkSchedule {
        &self.shared
    }

    /// Visit canonical slots paired with their exact aligned private crossing fields.
    pub fn slots(&self) -> impl ExactSizeIterator<Item = ForecastWorkerSlotInput<'_>> {
        self.shared
            .slots
            .iter()
            .zip(&self.crossing_private_by_slot)
            .map(|(slot, crossing_private)| ForecastWorkerSlotInput {
                slot,
                crossing_private: crossing_private.as_ref(),
            })
    }
}

/// Expose one immutable canonical slot with only its exact aligned private crossing field.
pub struct ForecastWorkerSlotInput<'a> {
    slot: &'a ForecastWorkSlot,
    crossing_private: Option<&'a ForecastWorkerCrossingPrivateInput>,
}

impl<'a> ForecastWorkerSlotInput<'a> {
    /// Read the complete normalized canonical slot.
    pub fn shared(&self) -> &'a ForecastWorkSlot {
        self.slot
    }

    /// Read the canonical crossing paired with only its exact private runtime data.
    pub fn crossing(&self) -> Option<ForecastWorkerCrossingInput<'a>> {
        match (self.slot.crossing.as_ref(), self.crossing_private) {
            (Some(shared), Some(private)) => Some(ForecastWorkerCrossingInput { shared, private }),
            (None, None) => None,
            // sealed construction always creates or omits both halves together
            _ => unreachable!("forecast worker crossing pair is misaligned"),
        }
    }
}

/// Pair one immutable canonical crossing with its exact private worker representation.
pub struct ForecastWorkerCrossingInput<'a> {
    shared: &'a ForecastLiveCrossing,
    private: &'a ForecastWorkerCrossingPrivateInput,
}

impl<'a> ForecastWorkerCrossingInput<'a> {
    /// Read the arrival ID without converting numeric-looking text to int4.
    pub fn arrival_id(&self) -> ForecastWorkerRouteIdRef<'a> {
        self.private.arrival_id.resolve(&self.shared.arrival_id)
    }

    /// Read the required worker-private crossing field and its source provenance.
    pub fn capacity_reporting_started_at(&self) -> &'a ForecastWorkerCapacityReportingStartedAt {
        &self.private.capacity_reporting_started_at
    }

    /// Read the departure ID without converting numeric-looking text to int4.
    pub fn departure_id(&self) -> ForecastWorkerRouteIdRef<'a> {
        self.private.departure_id.resolve(&self.shared.departure_id)
    }

    /// Read the complete canonical crossing paired with these private values.
    pub fn shared(&self) -> &'a ForecastLiveCrossing {
        self.shared
    }
}

/// Name the complete inert data sent to the production forecast worker.
#[derive(Clone, Debug, PartialEq)]
pub struct ForecastWorkerData {
    schedules: Vec<ForecastWorkerScheduleInput>,
}

impl ForecastWorkerData {
    /// Read complete normalized schedules without permitting pair realignment.
    pub fn schedules(&self) -> &[ForecastWorkerScheduleInput] {
        &self.schedules
    }
}

/// Observe exact private crossings, then consume and normalize complete worker data.
pub fn normalize_forecast_worker_input<P: ForecastWorkerPrivateCrossingPort>(
    schedules: Vec<Schedule>,
    private: &mut P,
) -> Result<ForecastWorkerData, ForecastWorkerRouteIdMismatch> {
    normalize_forecast_work_input(
        schedules
            .into_iter()
            .map(ForecastWorkSchedule::from)
            .collect(),
        private,
    )
}

/// Observe exact private crossings, then normalize detached forecast work data.
pub fn normalize_forecast_work_input<P: ForecastWorkerPrivateCrossingPort>(
    schedules: Vec<ForecastWorkSchedule>,
    private: &mut P,
) -> Result<ForecastWorkerData, ForecastWorkerRouteIdMismatch> {
    let schedules = schedules
        .into_iter()
        .enumerate()
        .map(|(schedule_index, schedule)| normalize_schedule(schedule_index, schedule, private))
        .collect::<Result<_, _>>()?;
    Ok(ForecastWorkerData { schedules })
}

/// Capture private crossings and normalize every exact slot in one owned traversal.
fn normalize_schedule<P: ForecastWorkerPrivateCrossingPort>(
    schedule_index: usize,
    mut schedule: ForecastWorkSchedule,
    private: &mut P,
) -> Result<ForecastWorkerScheduleInput, ForecastWorkerRouteIdMismatch> {
    schedule.source_updated_at = normalize_optional_nullable_finite(schedule.source_updated_at);
    let mut crossing_private_by_slot = Vec::with_capacity(schedule.slots.len());
    let schedule_key = schedule.key.as_str();
    // duplicate-looking schedules and slots retain their exact traversal indices
    for (slot_index, slot) in schedule.slots.iter_mut().enumerate() {
        let observed = slot.crossing.as_ref().map(|crossing| {
            let observed = private.observe_private_crossing(ForecastWorkerCrossingIdentity {
                crossing,
                schedule_index,
                schedule_key,
                slot_index,
                slot_time: slot.time,
                slot_wuid: &slot.wuid,
            });
            normalize_private_crossing(schedule_index, slot_index, crossing, observed)
        });
        crossing_private_by_slot.push(observed.transpose()?);
        normalize_slot(slot);
    }
    Ok(ForecastWorkerScheduleInput {
        shared: schedule,
        crossing_private_by_slot,
    })
}

/// Validate and normalize one indivisible private crossing observation.
fn normalize_private_crossing(
    schedule_index: usize,
    slot_index: usize,
    crossing: &ForecastLiveCrossing,
    observed: ForecastWorkerPrivateCrossingObservation,
) -> Result<ForecastWorkerCrossingPrivateInput, ForecastWorkerRouteIdMismatch> {
    let arrival_id = validate_route_id(
        schedule_index,
        slot_index,
        ForecastWorkerRouteIdField::ArrivalId,
        &crossing.arrival_id,
        observed.arrival_id,
    )?;
    let departure_id = validate_route_id(
        schedule_index,
        slot_index,
        ForecastWorkerRouteIdField::DepartureId,
        &crossing.departure_id,
        observed.departure_id,
    )?;
    Ok(ForecastWorkerCrossingPrivateInput {
        arrival_id,
        capacity_reporting_started_at: normalize_capacity_start(
            observed.capacity_reporting_started_at,
        ),
        departure_id,
    })
}

/// Preserve the raw route shape only when it names the canonical logical ID.
fn validate_route_id(
    schedule_index: usize,
    slot_index: usize,
    field: ForecastWorkerRouteIdField,
    canonical: &str,
    observed: ForecastWorkerRawRouteId,
) -> Result<ForecastWorkerRouteIdShape, ForecastWorkerRouteIdMismatch> {
    // mismatched raw data must not be relabeled as this canonical crossing
    if !observed.matches_canonical(canonical) {
        return Err(ForecastWorkerRouteIdMismatch {
            canonical: canonical.to_owned(),
            field,
            observed,
            schedule_index,
            slot_index,
        });
    }
    Ok(match observed {
        ForecastWorkerRawRouteId::Int4(value) => ForecastWorkerRouteIdShape::Int4(value),
        ForecastWorkerRawRouteId::Text(_) => ForecastWorkerRouteIdShape::Text,
    })
}

/// Normalize source optional/null freshness with the exact finite-or-null admission.
fn normalize_optional_nullable_finite(value: Option<Option<f64>>) -> Option<Option<f64>> {
    match value {
        Some(None) => Some(None),
        Some(Some(value)) if value.is_finite() => Some(Some(value)),
        Some(Some(_)) | None => None,
    }
}

/// Normalize one slot while preserving every required and forecast/environment field.
fn normalize_slot(slot: &mut ForecastWorkSlot) {
    slot.arrival_time = slot.arrival_time.filter(|value| value.is_finite());
    slot.vessel_position = slot.vessel_position.filter(|value| value.is_finite());
    slot.crossing = slot.crossing.take().map(normalize_crossing);
    normalize_vessel(&mut slot.vessel);
}

/// Normalize private crossing sentinels without losing their observed source category.
fn normalize_capacity_start(
    observed: ForecastCapacityReportingStartedAtObservation,
) -> ForecastWorkerCapacityReportingStartedAt {
    match observed {
        ForecastCapacityReportingStartedAtObservation::Absent => {
            ForecastWorkerCapacityReportingStartedAt::NullFromAbsent
        }
        ForecastCapacityReportingStartedAtObservation::Null => {
            ForecastWorkerCapacityReportingStartedAt::Null
        }
        ForecastCapacityReportingStartedAtObservation::Number(value) if value.is_finite() => {
            ForecastWorkerCapacityReportingStartedAt::Finite(value)
        }
        ForecastCapacityReportingStartedAtObservation::Number(value) => {
            ForecastWorkerCapacityReportingStartedAt::NullFromNonFinite {
                source_bits: value.to_bits(),
            }
        }
    }
}

/// Materialize nullish crossing metadata while preserving raw capacity and boolean fields.
fn normalize_crossing(mut crossing: ForecastLiveCrossing) -> ForecastLiveCrossing {
    crossing.capacity_report_updated_at = Some(crossing.capacity_report_updated_at.flatten());
    crossing.vessel_id = Some(crossing.vessel_id.flatten());
    crossing.vessel_name = Some(crossing.vessel_name.flatten());
    crossing
}

/// Apply the public-vessel whitelist only when the complete shape is present.
fn normalize_vessel(vessel: &mut ForecastWorkVessel) {
    // partial vessels already contain only observed forecast work fields
    let ForecastWorkVessel::Complete(vessel) = vessel else {
        return;
    };
    vessel.arriving_terminal_id = vessel
        .arriving_terminal_id
        .filter(|value| value.is_finite());
    vessel.scheduled_departure_time = vessel
        .scheduled_departure_time
        .filter(|value| value.is_finite());
    vessel.year_rebuilt = vessel.year_rebuilt.filter(|value| value.is_finite());
    vessel.info.ada = vessel.info.ada.take().filter(|value| !value.is_empty());
    vessel.info.crossing = vessel
        .info
        .crossing
        .take()
        .filter(|value| !value.is_empty());
}

#[cfg(test)]
#[path = "forecast_worker_input_tests.rs"]
mod tests;
