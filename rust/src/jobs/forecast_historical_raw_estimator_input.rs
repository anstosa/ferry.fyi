//! compose the diagnostic raw historical estimator prelude without running estimation

use std::{borrow::Cow, collections::BTreeSet};

use crate::jobs::{
    forecast_historical_candidates::{ForecastLocalCalendarProjection, ForecastLocalDate},
    forecast_historical_direct_selection::{
        ForecastHistoricalDirectSelectionError, select_comparable_historical_crossings,
    },
    forecast_historical_factors::{
        ForecastHistoricalDepartureTime, ForecastHistoricalRecordSummary,
        ForecastHistoricalRecordSummaryError, get_historical_record_summary,
    },
    forecast_historical_sample_preparation::ForecastHistoricalComparableOccurrence,
    forecast_worker_input::ForecastWorkerRouteIdRef,
};

/// Pair one accepted occurrence with its exact raw integer departure time.
pub struct ForecastHistoricalRawOccurrence<'a> {
    comparable: ForecastHistoricalComparableOccurrence<'a>,
    departure_time: ForecastHistoricalDepartureTime,
}

impl<'a> ForecastHistoricalRawOccurrence<'a> {
    /// Validate and bind the raw timestamp to this exact canonical occurrence.
    pub fn new(
        comparable: ForecastHistoricalComparableOccurrence<'a>,
        departure_time: ForecastHistoricalDepartureTime,
    ) -> Result<Self, ForecastHistoricalRawDepartureTimeMismatch> {
        let canonical = comparable.shared().departure_time;
        let observed = departure_time.value() as f64;
        // exact bits prevent rebinding a raw row to another canonical instant
        if canonical.to_bits() != observed.to_bits() {
            return Err(ForecastHistoricalRawDepartureTimeMismatch {
                canonical,
                observed: departure_time,
            });
        }
        Ok(Self {
            comparable,
            departure_time,
        })
    }

    /// Borrow the canonical crossing without cloning its shared fields.
    pub fn shared(
        &self,
    ) -> &crate::jobs::forecast_historical_sample_preparation::ForecastHistoricalCrossing<'a> {
        self.comparable.shared()
    }
}

/// Refuse a raw integer timestamp belonging to another canonical occurrence.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForecastHistoricalRawDepartureTimeMismatch {
    pub canonical: f64,
    pub observed: ForecastHistoricalDepartureTime,
}

/// Hold one explicit route context without converting its runtime ID shapes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ForecastHistoricalExplicitRawRoute<'a> {
    pub arrival_id: ForecastWorkerRouteIdRef<'a>,
    pub departure_id: ForecastWorkerRouteIdRef<'a>,
}

/// Bind the only source context that may carry an explicit record summary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ForecastHistoricalExplicitRawContext<'a> {
    pub record_summary: Option<ForecastHistoricalRecordSummary>,
    pub route: ForecastHistoricalExplicitRawRoute<'a>,
}

/// Retain only the implicit ID shape beside its already-owned canonical text.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ForecastHistoricalImplicitRouteShape {
    Int4(i32),
    Text,
}

impl ForecastHistoricalImplicitRouteShape {
    /// Capture one validated raw ID shape without cloning canonical text.
    const fn from_ref(route_id: ForecastWorkerRouteIdRef<'_>) -> Self {
        match route_id {
            ForecastWorkerRouteIdRef::Int4(value) => Self::Int4(value),
            ForecastWorkerRouteIdRef::Text(_) => Self::Text,
        }
    }

    /// Resolve this shape against its exact first-row canonical text.
    fn resolve<'a>(self, canonical: &'a str) -> ForecastWorkerRouteIdRef<'a> {
        match self {
            Self::Int4(value) => ForecastWorkerRouteIdRef::Int4(value),
            Self::Text => ForecastWorkerRouteIdRef::Text(canonical),
        }
    }
}

/// Preserve explicit, first-raw-row or empty-default route provenance.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ForecastHistoricalRawEstimatorRoute<'a, 'r> {
    source: ForecastHistoricalRawEstimatorRouteSource<'a, 'r>,
}

/// Keep route construction variants private behind exact read accessors.
#[derive(Clone, Debug, Eq, PartialEq)]
enum ForecastHistoricalRawEstimatorRouteSource<'a, 'r> {
    Explicit(ForecastHistoricalExplicitRawRoute<'r>),
    Implicit {
        arrival_id: ForecastHistoricalImplicitRouteShape,
        arrival_text: Cow<'a, str>,
        departure_id: ForecastHistoricalImplicitRouteShape,
        departure_text: Cow<'a, str>,
    },
    Empty,
}

impl ForecastHistoricalRawEstimatorRoute<'_, '_> {
    /// Read the exact effective arrival ID shape and value.
    pub fn arrival_id(&self) -> ForecastWorkerRouteIdRef<'_> {
        match &self.source {
            ForecastHistoricalRawEstimatorRouteSource::Explicit(route) => route.arrival_id,
            ForecastHistoricalRawEstimatorRouteSource::Implicit {
                arrival_id,
                arrival_text,
                ..
            } => arrival_id.resolve(arrival_text.as_ref()),
            ForecastHistoricalRawEstimatorRouteSource::Empty => ForecastWorkerRouteIdRef::Text(""),
        }
    }

    /// Read the exact effective departure ID shape and value.
    pub fn departure_id(&self) -> ForecastWorkerRouteIdRef<'_> {
        match &self.source {
            ForecastHistoricalRawEstimatorRouteSource::Explicit(route) => route.departure_id,
            ForecastHistoricalRawEstimatorRouteSource::Implicit {
                departure_id,
                departure_text,
                ..
            } => departure_id.resolve(departure_text.as_ref()),
            ForecastHistoricalRawEstimatorRouteSource::Empty => ForecastWorkerRouteIdRef::Text(""),
        }
    }

    /// Report whether an explicit route context overrode raw identity.
    pub const fn is_explicit(&self) -> bool {
        matches!(
            self.source,
            ForecastHistoricalRawEstimatorRouteSource::Explicit(_)
        )
    }

    /// Report whether empty input supplied both source default strings.
    pub const fn is_empty_default(&self) -> bool {
        matches!(
            self.source,
            ForecastHistoricalRawEstimatorRouteSource::Empty
        )
    }
}

/// Identify the exact route and slot passed to target-profile preparation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForecastHistoricalRawTargetProfileRequest<'a> {
    pub arrival_id: ForecastWorkerRouteIdRef<'a>,
    pub departure_id: ForecastWorkerRouteIdRef<'a>,
    pub target_departure_time: f64,
}

/// Prepare the target profile before any raw comparability filtering.
pub trait ForecastHistoricalRawTargetProfilePort {
    type Error;
    type Profile;

    /// Return one held target profile for the effective route and slot.
    fn prepare_target_profile(
        &mut self,
        request: ForecastHistoricalRawTargetProfileRequest<'_>,
    ) -> Result<Self::Profile, Self::Error>;
}

/// Hold either an explicit summary or unevaluated whole-raw timestamps.
pub struct ForecastHistoricalDeferredRecordSummary {
    source: ForecastHistoricalDeferredRecordSummarySource,
}

/// Keep deferred summary construction bound to this prelude's raw custody.
enum ForecastHistoricalDeferredRecordSummarySource {
    Explicit(ForecastHistoricalRecordSummary),
    Raw(Vec<ForecastHistoricalDepartureTime>),
}

impl ForecastHistoricalDeferredRecordSummary {
    /// Report whether an explicit context suppressed raw fallback inputs.
    pub const fn is_explicit(&self) -> bool {
        matches!(
            self.source,
            ForecastHistoricalDeferredRecordSummarySource::Explicit(_)
        )
    }

    /// Evaluate the accepted summary only when the downstream factor phase asks.
    pub fn resolve(
        &self,
    ) -> Result<ForecastHistoricalRecordSummary, ForecastHistoricalRecordSummaryError> {
        match &self.source {
            ForecastHistoricalDeferredRecordSummarySource::Explicit(summary) => Ok(*summary),
            ForecastHistoricalDeferredRecordSummarySource::Raw(departure_times) => {
                get_historical_record_summary(departure_times)
            }
        }
    }
}

/// Hold every retained prelude result without cloning canonical crossings.
pub struct ForecastHistoricalRawEstimatorInput<'a, 'r, T> {
    now_epoch_seconds: f64,
    record_summary: ForecastHistoricalDeferredRecordSummary,
    route: ForecastHistoricalRawEstimatorRoute<'a, 'r>,
    selected: Vec<ForecastHistoricalComparableOccurrence<'a>>,
    target_departure_time: f64,
    target_profile: T,
}

impl<'a, 'r, T> ForecastHistoricalRawEstimatorInput<'a, 'r, T> {
    /// Return the exact clock used by raw future and equality filtering.
    pub const fn now_epoch_seconds(&self) -> f64 {
        self.now_epoch_seconds
    }

    /// Borrow the lazy whole-raw or explicit summary authority.
    pub const fn record_summary(&self) -> &ForecastHistoricalDeferredRecordSummary {
        &self.record_summary
    }

    /// Borrow the exact effective route provenance.
    pub const fn route(&self) -> &ForecastHistoricalRawEstimatorRoute<'a, 'r> {
        &self.route
    }

    /// Borrow retained sealed occurrences in their raw input order.
    pub fn selected(&self) -> &[ForecastHistoricalComparableOccurrence<'a>] {
        &self.selected
    }

    /// Return the exact target slot timestamp used by profile and selection.
    pub const fn target_departure_time(&self) -> f64 {
        self.target_departure_time
    }

    /// Borrow the target profile prepared before raw selection.
    pub const fn target_profile(&self) -> &T {
        &self.target_profile
    }

    /// Consume the prelude into selected occurrences and retained downstream context.
    pub fn into_parts(
        self,
    ) -> (
        Vec<ForecastHistoricalComparableOccurrence<'a>>,
        T,
        ForecastHistoricalRawEstimatorRoute<'a, 'r>,
        ForecastHistoricalDeferredRecordSummary,
        f64,
        f64,
    ) {
        (
            self.selected,
            self.target_profile,
            self.route,
            self.record_summary,
            self.target_departure_time,
            self.now_epoch_seconds,
        )
    }
}

/// Hold all raw-prelude fields before profile and selection effects.
pub struct ForecastHistoricalRawEstimatorPrelude<'a, 'r> {
    pub explicit_context: Option<ForecastHistoricalExplicitRawContext<'r>>,
    pub now_epoch_seconds: f64,
    pub occurrences: Vec<ForecastHistoricalRawOccurrence<'a>>,
    pub target_departure_time: f64,
}

/// Preserve profile or selector failures without synthesizing retained rows.
#[derive(Debug, Eq, PartialEq)]
pub enum ForecastHistoricalRawEstimatorInputError<P, C> {
    Profile(P),
    Selection(ForecastHistoricalDirectSelectionError<C>),
}

/// Name the optional retained-input result across both effect error domains.
pub type ForecastHistoricalRawEstimatorInputResult<'a, 'r, T, P, C> = Result<
    Option<ForecastHistoricalRawEstimatorInput<'a, 'r, T>>,
    ForecastHistoricalRawEstimatorInputError<P, C>,
>;

/// Prepare target profile, raw selection and lazy whole-history summary custody.
pub fn prepare_historical_raw_estimator_input<'a, 'r, Q, C>(
    prelude: ForecastHistoricalRawEstimatorPrelude<'a, 'r>,
    holidays: &BTreeSet<ForecastLocalDate>,
    target_profile: &mut Q,
    calendar: &mut C,
) -> ForecastHistoricalRawEstimatorInputResult<'a, 'r, Q::Profile, Q::Error, C::Error>
where
    Q: ForecastHistoricalRawTargetProfilePort,
    C: ForecastLocalCalendarProjection,
{
    let ForecastHistoricalRawEstimatorPrelude {
        explicit_context,
        now_epoch_seconds,
        occurrences,
        target_departure_time,
    } = prelude;
    let route = effective_route(
        explicit_context.map(|context| context.route),
        occurrences.first(),
    );
    let prepared_profile = target_profile
        .prepare_target_profile(ForecastHistoricalRawTargetProfileRequest {
            arrival_id: route.arrival_id(),
            departure_id: route.departure_id(),
            target_departure_time,
        })
        .map_err(ForecastHistoricalRawEstimatorInputError::Profile)?;
    let selected_positions = {
        let selection = select_comparable_historical_crossings(
            target_departure_time,
            occurrences
                .iter()
                .map(ForecastHistoricalRawOccurrence::shared),
            now_epoch_seconds,
            holidays,
            calendar,
        )
        .map_err(ForecastHistoricalRawEstimatorInputError::Selection)?;
        // empty or fully rejected history stops before summary input retention
        if selection.is_empty() {
            return Ok(None);
        }
        selection
            .into_iter()
            .map(|selected| selected.position())
            .collect::<Vec<_>>()
    };
    let selected_count = selected_positions.len();
    let mut selected_positions = selected_positions.into_iter().peekable();
    let mut selected = Vec::with_capacity(selected_count);
    // explicit summary suppresses allocation of whole-raw fallback inputs
    let mut record_summary = explicit_context
        .and_then(|context| context.record_summary)
        .map_or_else(
            || ForecastHistoricalDeferredRecordSummary {
                source: ForecastHistoricalDeferredRecordSummarySource::Raw(Vec::with_capacity(
                    occurrences.len(),
                )),
            },
            |summary| ForecastHistoricalDeferredRecordSummary {
                source: ForecastHistoricalDeferredRecordSummarySource::Explicit(summary),
            },
        );
    // consume every paired raw occurrence exactly once after selection completes
    for (position, occurrence) in occurrences.into_iter().enumerate() {
        let ForecastHistoricalRawOccurrence {
            comparable,
            departure_time,
        } = occurrence;
        // fallback summary inputs retain every raw row including rejected rows
        if let ForecastHistoricalDeferredRecordSummarySource::Raw(departure_times) =
            &mut record_summary.source
        {
            departure_times.push(departure_time);
        }
        // only selector positions move into downstream preparation custody
        if selected_positions.next_if_eq(&position).is_some() {
            selected.push(comparable);
        }
    }
    Ok(Some(ForecastHistoricalRawEstimatorInput {
        now_epoch_seconds,
        record_summary,
        route,
        selected,
        target_departure_time,
        target_profile: prepared_profile,
    }))
}

/// Derive one source-compatible effective route before target profile work.
fn effective_route<'a, 'r>(
    explicit: Option<ForecastHistoricalExplicitRawRoute<'r>>,
    first: Option<&ForecastHistoricalRawOccurrence<'a>>,
) -> ForecastHistoricalRawEstimatorRoute<'a, 'r> {
    // an explicit route context always overrides raw first-row identity
    if let Some(route) = explicit {
        return ForecastHistoricalRawEstimatorRoute {
            source: ForecastHistoricalRawEstimatorRouteSource::Explicit(route),
        };
    }
    // empty raw input uses both source empty-string route defaults
    let Some(first) = first else {
        return ForecastHistoricalRawEstimatorRoute {
            source: ForecastHistoricalRawEstimatorRouteSource::Empty,
        };
    };
    let crossing = first.shared();
    ForecastHistoricalRawEstimatorRoute {
        source: ForecastHistoricalRawEstimatorRouteSource::Implicit {
            arrival_id: ForecastHistoricalImplicitRouteShape::from_ref(
                first.comparable.arrival_id(),
            ),
            arrival_text: crossing.arrival_id.clone(),
            departure_id: ForecastHistoricalImplicitRouteShape::from_ref(
                first.comparable.departure_id(),
            ),
            departure_text: crossing.departure_id.clone(),
        },
    }
}

#[cfg(test)]
#[path = "forecast_historical_raw_estimator_input_tests.rs"]
mod tests;
