//! exact historical sample normalization and audit custody over comparable occurrences

use crate::{
    contract::Crossing,
    jobs::{
        forecast_historical_capacity_statistics::{
            HistoricalCapacitySampleInput, NormalizedHistoricalCapacitySample,
            normalize_historical_sample,
        },
        forecast_historical_sample_weight::{
            ForecastHistoricalSampleWeightCache, ForecastHistoricalSampleWeightCrossing,
            ForecastHistoricalSampleWeightInput, ForecastHistoricalSampleWeightTarget,
            calculate_forecast_historical_sample_weight,
        },
        forecast_worker_input::{ForecastWorkerRawRouteId, ForecastWorkerRouteIdRef},
    },
};

pub use crate::jobs::forecast_historical_capacity_statistics::{
    ForecastHistoricalCrossing, ForecastHistoricalDirectCrossing,
};

/// Preserve the source audit ID after its undefined-or-null collapse.
#[derive(Clone, Debug, PartialEq)]
pub enum ForecastHistoricalAuditId {
    Null,
    Number(f64),
    Text(String),
}

/// Borrow the exact audit ID without detaching it from its crossing occurrence.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ForecastHistoricalAuditIdRef<'a> {
    Null,
    Number(f64),
    Text(&'a str),
}

impl ForecastHistoricalAuditId {
    /// Borrow this exact held ID shape.
    fn as_ref(&self) -> ForecastHistoricalAuditIdRef<'_> {
        match self {
            Self::Null => ForecastHistoricalAuditIdRef::Null,
            Self::Number(value) => ForecastHistoricalAuditIdRef::Number(*value),
            Self::Text(value) => ForecastHistoricalAuditIdRef::Text(value),
        }
    }
}

/// Bind all raw audit fields observed for one exact comparable crossing.
#[derive(Clone, Debug, PartialEq)]
pub struct ForecastHistoricalComparableObservation {
    pub arrival_id: ForecastWorkerRawRouteId,
    pub audit_id: ForecastHistoricalAuditId,
    pub capacities: ForecastHistoricalRawCapacities,
    pub departure_id: ForecastWorkerRawRouteId,
}

/// Preserve nullable database capacities before canonical null-to-zero normalization.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForecastHistoricalRawCapacities {
    pub drive_up_capacity: Option<f64>,
    pub reservable_capacity: Option<f64>,
    pub total_capacity: Option<f64>,
}

/// Identify which raw route field disagreed with the canonical crossing.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastHistoricalRouteIdField {
    ArrivalId,
    DepartureId,
}

/// Return one raw route observation that cannot belong to the canonical occurrence.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ForecastHistoricalRouteIdMismatch {
    pub canonical: String,
    pub field: ForecastHistoricalRouteIdField,
    pub observed: ForecastWorkerRawRouteId,
}

/// Identify which raw nullable capacity disagreed with the canonical crossing.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastHistoricalCapacityField {
    DriveUpCapacity,
    ReservableCapacity,
    TotalCapacity,
}

/// Return one raw nullable capacity that cannot normalize to the canonical value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForecastHistoricalCapacityMismatch {
    pub canonical: f64,
    pub field: ForecastHistoricalCapacityField,
    pub observed: Option<f64>,
}

/// Preserve route or nullable-capacity binding failures without partial custody.
#[derive(Clone, Debug, PartialEq)]
pub enum ForecastHistoricalComparableOccurrenceError {
    Capacity(ForecastHistoricalCapacityMismatch),
    RouteId(ForecastHistoricalRouteIdMismatch),
}

/// Retain only a validated runtime shape beside canonical route text.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ForecastHistoricalRouteIdShape {
    Int4(i32),
    Text,
}

impl ForecastHistoricalRouteIdShape {
    /// Resolve this shape against its exact paired canonical string.
    fn resolve<'a>(self, canonical: &'a str) -> ForecastWorkerRouteIdRef<'a> {
        match self {
            Self::Int4(value) => ForecastWorkerRouteIdRef::Int4(value),
            Self::Text => ForecastWorkerRouteIdRef::Text(canonical),
        }
    }
}

/// Seal a canonical crossing and every raw audit field as one occurrence.
pub struct ForecastHistoricalComparableOccurrence<'a> {
    arrival_id: ForecastHistoricalRouteIdShape,
    audit_id: ForecastHistoricalAuditId,
    capacities: ForecastHistoricalRawCapacities,
    crossing: ForecastHistoricalCrossing<'a>,
    departure_id: ForecastHistoricalRouteIdShape,
}

impl<'a> ForecastHistoricalComparableOccurrence<'a> {
    /// Validate and bind raw fields to this exact canonical crossing.
    pub fn new(
        crossing: &'a Crossing,
        observation: ForecastHistoricalComparableObservation,
    ) -> Result<Self, ForecastHistoricalComparableOccurrenceError> {
        Self::from_historical_crossing(crossing.into(), observation)
    }

    /// Validate and bind raw fields to one source-exact historical crossing projection.
    pub fn from_historical_crossing(
        crossing: ForecastHistoricalCrossing<'a>,
        observation: ForecastHistoricalComparableObservation,
    ) -> Result<Self, ForecastHistoricalComparableOccurrenceError> {
        let arrival_id = validate_route_id(
            ForecastHistoricalRouteIdField::ArrivalId,
            crossing.arrival_id.as_ref(),
            observation.arrival_id,
        )
        .map_err(ForecastHistoricalComparableOccurrenceError::RouteId)?;
        let departure_id = validate_route_id(
            ForecastHistoricalRouteIdField::DepartureId,
            crossing.departure_id.as_ref(),
            observation.departure_id,
        )
        .map_err(ForecastHistoricalComparableOccurrenceError::RouteId)?;
        validate_capacity(
            ForecastHistoricalCapacityField::DriveUpCapacity,
            crossing.drive_up_capacity,
            observation.capacities.drive_up_capacity,
        )
        .map_err(ForecastHistoricalComparableOccurrenceError::Capacity)?;
        validate_capacity(
            ForecastHistoricalCapacityField::ReservableCapacity,
            crossing.reservable_capacity.unwrap_or(0.0),
            observation.capacities.reservable_capacity,
        )
        .map_err(ForecastHistoricalComparableOccurrenceError::Capacity)?;
        validate_capacity(
            ForecastHistoricalCapacityField::TotalCapacity,
            crossing.total_capacity,
            observation.capacities.total_capacity,
        )
        .map_err(ForecastHistoricalComparableOccurrenceError::Capacity)?;
        Ok(Self {
            arrival_id,
            audit_id: observation.audit_id,
            capacities: observation.capacities,
            crossing,
            departure_id,
        })
    }

    /// Borrow the complete canonical crossing paired with these raw fields.
    pub const fn shared(&self) -> &ForecastHistoricalCrossing<'a> {
        &self.crossing
    }

    /// Read the raw arrival ID without converting numeric-looking text.
    pub fn arrival_id(&self) -> ForecastWorkerRouteIdRef<'_> {
        self.arrival_id.resolve(self.crossing.arrival_id.as_ref())
    }

    /// Read the raw departure ID without converting numeric-looking text.
    pub fn departure_id(&self) -> ForecastWorkerRouteIdRef<'_> {
        self.departure_id
            .resolve(self.crossing.departure_id.as_ref())
    }

    /// Borrow the audit ID collapsed to number, string or null.
    pub fn audit_id(&self) -> ForecastHistoricalAuditIdRef<'_> {
        self.audit_id.as_ref()
    }

    /// Return the exact nullable database capacities paired with this crossing.
    pub const fn raw_capacities(&self) -> ForecastHistoricalRawCapacities {
        self.capacities
    }
}

/// Identify one exact occurrence at a lazy weight-projection miss.
#[derive(Clone, Copy)]
pub struct ForecastHistoricalWeightOccurrence<'a> {
    pub crossing: &'a ForecastHistoricalCrossing<'a>,
    pub occurrence_index: usize,
    pub arrival_id: ForecastWorkerRouteIdRef<'a>,
    pub departure_id: ForecastWorkerRouteIdRef<'a>,
}

/// Supply crossing-local held weight inputs only when the accepted cache misses.
pub trait ForecastHistoricalWeightProjection {
    type Error;

    /// Project one exact occurrence into the accepted weight arithmetic boundary.
    fn project_weight_crossing(
        &mut self,
        target_departure_time: f64,
        occurrence: ForecastHistoricalWeightOccurrence<'_>,
    ) -> Result<ForecastHistoricalSampleWeightCrossing, Self::Error>;
}

/// Preserve one lazy miss failure with its exact stable occurrence position.
#[derive(Debug, PartialEq)]
pub enum ForecastHistoricalSamplePreparationError<E> {
    WeightProjection { occurrence_index: usize, source: E },
}

/// Distinguish uncached source evaluation from one caller-owned per-slot cache.
pub enum ForecastHistoricalWeightScope<'a> {
    Cached(&'a mut ForecastHistoricalSampleWeightCache),
    Uncached(ForecastHistoricalSampleWeightTarget),
}

/// Hold exact top-level audit fields without duplicating sample occurrences.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForecastHistoricalAuditContext<'a> {
    pub arrival_id: &'a str,
    pub as_of: f64,
    pub departure_id: &'a str,
    pub target_departure_time: f64,
}

/// Own one normalized sample beside its indivisible canonical and raw occurrence.
struct ForecastHistoricalPreparedOccurrence<'a> {
    normalized: NormalizedHistoricalCapacitySample,
    source: ForecastHistoricalComparableOccurrence<'a>,
}

/// Own stable prepared occurrences and optional audit metadata.
pub struct ForecastHistoricalPreparedSamples<'a> {
    audit: Option<ForecastHistoricalAuditOwnedContext>,
    occurrences: Vec<ForecastHistoricalPreparedOccurrence<'a>>,
}

/// Own audit route labels while every sample remains in paired occurrence custody.
struct ForecastHistoricalAuditOwnedContext {
    arrival_id: String,
    as_of: f64,
    departure_id: String,
    target_capacity: f64,
    target_departure_time: f64,
}

impl<'a> ForecastHistoricalPreparedSamples<'a> {
    /// Visit normalized samples paired with their exact source occurrences.
    pub fn occurrences(
        &self,
    ) -> impl ExactSizeIterator<Item = ForecastHistoricalPreparedOccurrenceRef<'_>> {
        self.occurrences
            .iter()
            .map(|occurrence| ForecastHistoricalPreparedOccurrenceRef { occurrence })
    }

    /// Borrow the optional exact audit input without copying sample arrays.
    pub fn audit(&self) -> Option<ForecastHistoricalAuditRef<'_>> {
        self.audit
            .as_ref()
            .map(|context| ForecastHistoricalAuditRef {
                context,
                occurrences: &self.occurrences,
            })
    }

    /// Return the exact prepared occurrence count.
    pub fn len(&self) -> usize {
        self.occurrences.len()
    }

    /// Report whether preparation retained no occurrences.
    pub fn is_empty(&self) -> bool {
        self.occurrences.is_empty()
    }
}

/// Borrow one normalized sample and its exact source identity.
pub struct ForecastHistoricalPreparedOccurrenceRef<'a> {
    occurrence: &'a ForecastHistoricalPreparedOccurrence<'a>,
}

impl<'a> ForecastHistoricalPreparedOccurrenceRef<'a> {
    /// Borrow the canonical source crossing.
    pub fn shared(&self) -> &'a ForecastHistoricalCrossing<'a> {
        self.occurrence.source.shared()
    }

    /// Return the accepted normalized numeric sample.
    pub const fn normalized(&self) -> NormalizedHistoricalCapacitySample {
        self.occurrence.normalized
    }
}

/// Borrow exact top-level audit fields and paired sample projections.
pub struct ForecastHistoricalAuditRef<'a> {
    context: &'a ForecastHistoricalAuditOwnedContext,
    occurrences: &'a [ForecastHistoricalPreparedOccurrence<'a>],
}

impl<'a> ForecastHistoricalAuditRef<'a> {
    /// Borrow the route arrival label.
    pub fn arrival_id(&self) -> &'a str {
        &self.context.arrival_id
    }

    /// Return the exact audit clock observation.
    pub const fn as_of(&self) -> f64 {
        self.context.as_of
    }

    /// Borrow the route departure label.
    pub fn departure_id(&self) -> &'a str {
        &self.context.departure_id
    }

    /// Visit audit samples in the same stable prepared occurrence order.
    pub fn samples(&self) -> impl ExactSizeIterator<Item = ForecastHistoricalAuditSampleRef<'_>> {
        self.occurrences
            .iter()
            .map(|occurrence| ForecastHistoricalAuditSampleRef { occurrence })
    }

    /// Return the target capacity passed to normalization.
    pub const fn target_capacity(&self) -> f64 {
        self.context.target_capacity
    }

    /// Return the exact target slot departure time.
    pub const fn target_departure_time(&self) -> f64 {
        self.context.target_departure_time
    }
}

/// Borrow one audit row directly from its normalized occurrence custody.
pub struct ForecastHistoricalAuditSampleRef<'a> {
    occurrence: &'a ForecastHistoricalPreparedOccurrence<'a>,
}

impl<'a> ForecastHistoricalAuditSampleRef<'a> {
    /// Return the raw arrival route ID paired with the canonical crossing.
    pub fn arrival_id(&self) -> ForecastWorkerRouteIdRef<'a> {
        self.occurrence.source.arrival_id()
    }

    /// Return the raw departure route ID paired with the canonical crossing.
    pub fn departure_id(&self) -> ForecastWorkerRouteIdRef<'a> {
        self.occurrence.source.departure_id()
    }

    /// Return the source departure time.
    pub fn departure_time(&self) -> f64 {
        self.occurrence.source.shared().departure_time
    }

    /// Return the source drive-up capacity before normalization.
    pub const fn drive_up_capacity(&self) -> Option<f64> {
        self.occurrence.source.raw_capacities().drive_up_capacity
    }

    /// Return the number, string or null source audit ID.
    pub fn id(&self) -> ForecastHistoricalAuditIdRef<'a> {
        self.occurrence.source.audit_id()
    }

    /// Return the normalized drive-up capacity from this same occurrence.
    pub const fn normalized_drive_up_capacity(&self) -> f64 {
        self.occurrence.normalized.drive_up_capacity
    }

    /// Return the normalized reservable capacity from this same occurrence.
    pub const fn normalized_reservable_capacity(&self) -> f64 {
        self.occurrence.normalized.reservable_capacity
    }

    /// Return the source reservable capacity before normalization.
    pub const fn reservable_capacity(&self) -> Option<f64> {
        self.occurrence.source.raw_capacities().reservable_capacity
    }

    /// Return the source total vessel capacity.
    pub const fn total_capacity(&self) -> Option<f64> {
        self.occurrence.source.raw_capacities().total_capacity
    }

    /// Return the cached or newly computed sample weight.
    pub const fn weight(&self) -> f64 {
        self.occurrence.normalized.weight
    }
}

/// Prepare already-comparable occurrences for numeric estimation and optional audit.
pub fn prepare_historical_samples<'a, P>(
    comparable: Vec<ForecastHistoricalComparableOccurrence<'a>>,
    target_departure_time: f64,
    target_total_capacity: f64,
    mut weight_scope: ForecastHistoricalWeightScope<'_>,
    projection: &mut P,
    audit: Option<ForecastHistoricalAuditContext<'_>>,
) -> Result<
    Option<ForecastHistoricalPreparedSamples<'a>>,
    ForecastHistoricalSamplePreparationError<P::Error>,
>
where
    P: ForecastHistoricalWeightProjection,
{
    // the source sample guard stops before normalization and audit work
    if comparable.is_empty() {
        return Ok(None);
    }
    let mut occurrences = Vec::with_capacity(comparable.len());
    // preserve exact stable candidate order through weighting and normalization
    for (occurrence_index, source) in comparable.into_iter().enumerate() {
        let weight_occurrence = ForecastHistoricalWeightOccurrence {
            crossing: source.shared(),
            occurrence_index,
            arrival_id: source.arrival_id(),
            departure_id: source.departure_id(),
        };
        // cached scope stays lazy while uncached scope projects every occurrence
        let weight = match &mut weight_scope {
            ForecastHistoricalWeightScope::Cached(cache) => cache
                .try_get_sample_weight(source.shared().departure_time, || {
                    projection.project_weight_crossing(target_departure_time, weight_occurrence)
                }),
            ForecastHistoricalWeightScope::Uncached(target) => {
                let crossing =
                    projection.project_weight_crossing(target_departure_time, weight_occurrence);
                crossing.map(|crossing| {
                    calculate_forecast_historical_sample_weight(
                        &ForecastHistoricalSampleWeightInput {
                            crossing,
                            target: *target,
                        },
                    )
                })
            }
        }
        .map_err(
            |source| ForecastHistoricalSamplePreparationError::WeightProjection {
                occurrence_index,
                source,
            },
        )?;
        let normalized = normalize_historical_sample(
            HistoricalCapacitySampleInput {
                crossing: source.shared(),
                drive_up_capacity: source.raw_capacities().drive_up_capacity.unwrap_or(0.0),
                reservable_capacity: source.raw_capacities().reservable_capacity,
                weight,
            },
            target_total_capacity,
        );
        occurrences.push(ForecastHistoricalPreparedOccurrence { normalized, source });
    }
    let audit = audit.map(|context| ForecastHistoricalAuditOwnedContext {
        arrival_id: context.arrival_id.to_owned(),
        as_of: context.as_of,
        departure_id: context.departure_id.to_owned(),
        target_capacity: target_total_capacity,
        target_departure_time: context.target_departure_time,
    });
    Ok(Some(ForecastHistoricalPreparedSamples {
        audit,
        occurrences,
    }))
}

/// Preserve a raw route shape only when it names the canonical logical route.
fn validate_route_id(
    field: ForecastHistoricalRouteIdField,
    canonical: &str,
    observed: ForecastWorkerRawRouteId,
) -> Result<ForecastHistoricalRouteIdShape, ForecastHistoricalRouteIdMismatch> {
    let matches = match &observed {
        ForecastWorkerRawRouteId::Int4(value) => value.to_string() == canonical,
        ForecastWorkerRawRouteId::Text(value) => value == canonical,
    };
    // a mismatched raw value must not be relabeled as this canonical crossing
    if !matches {
        return Err(ForecastHistoricalRouteIdMismatch {
            canonical: canonical.to_owned(),
            field,
            observed,
        });
    }
    Ok(match observed {
        ForecastWorkerRawRouteId::Int4(value) => ForecastHistoricalRouteIdShape::Int4(value),
        ForecastWorkerRawRouteId::Text(_) => ForecastHistoricalRouteIdShape::Text,
    })
}

/// Validate one nullable database number against its canonical null-to-zero value.
fn validate_capacity(
    field: ForecastHistoricalCapacityField,
    canonical: f64,
    observed: Option<f64>,
) -> Result<(), ForecastHistoricalCapacityMismatch> {
    let normalized = observed.unwrap_or(0.0);
    // exact bits prevent silently rewriting negative zero or a NaN payload
    if normalized.to_bits() != canonical.to_bits() {
        return Err(ForecastHistoricalCapacityMismatch {
            canonical,
            field,
            observed,
        });
    }
    Ok(())
}

#[cfg(test)]
#[path = "forecast_historical_sample_preparation_tests.rs"]
mod tests;
