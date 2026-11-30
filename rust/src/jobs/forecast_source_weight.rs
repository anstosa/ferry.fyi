//! Project source-exact historical weight inputs through one route calendar.

use std::collections::BTreeSet;

use crate::jobs::{
    forecast_historical_candidates::ForecastLocalDate,
    forecast_historical_sample_preparation::{
        ForecastHistoricalCrossing, ForecastHistoricalWeightOccurrence,
        ForecastHistoricalWeightProjection,
    },
    forecast_historical_sample_weight::{
        ForecastHistoricalSampleWeightCrossing, ForecastWeightDemandProfile,
        ForecastWeightHolidayFlags, ForecastWeightTerminalLocation,
    },
    forecast_historical_scheduled_pair::ForecastHistoricalScheduledProfile,
    forecast_local_calendar::{ForecastCalendarEvidenceError, ForecastLocalCalendarAuthority},
    forecast_schedule_coordinator::{
        HeldForecastRouteEstimator, HeldForecastRouteEstimatorSource,
        HeldForecastRouteProfileCache, HeldForecastRouteProfileInput,
    },
    forecast_source_demand_calendar::DemandCalendarEvent,
    forecast_source_profile::{
        ForecastSourceProfileError, ForecastSourceProfileInput, project_forecast_source_profile,
        source_forecast_profile_seconds,
    },
};

/// Preserve the source operation that rejected one crossing weight projection.
#[derive(Debug, PartialEq)]
pub enum ForecastSourceWeightError {
    Weeks(ForecastCalendarEvidenceError),
    Profile(ForecastSourceProfileError),
}

/// Bind route facts to the same explicit calendar already admitted by the worker.
#[derive(Default)]
pub struct ForecastSourceWeightAuthority;

/// Share one route's target and crossing profiles without retaining external effects.
pub struct ForecastSourceWeightRoute<'a> {
    arrival_id: &'a str,
    calendar: ForecastLocalCalendarAuthority,
    departure_id: &'a str,
    events: &'a [DemandCalendarEvent],
    holidays: &'a BTreeSet<ForecastLocalDate>,
    profiles: HeldForecastRouteProfileCache<'a>,
    terminal: Option<ForecastWeightTerminalLocation>,
}

impl<'a> ForecastSourceWeightRoute<'a> {
    /// Project or reuse one source DateTime profile in route-local cache custody.
    pub fn profile(
        &mut self,
        epoch_seconds: f64,
    ) -> Result<ForecastHistoricalScheduledProfile<'a>, ForecastSourceWeightError> {
        let source_seconds = source_forecast_profile_seconds(epoch_seconds);
        let arrival_id = self.arrival_id;
        let departure_id = self.departure_id;
        let events = self.events;
        let holidays = self.holidays;
        let terminal = self.terminal;
        let calendar = &mut self.calendar;
        self.profiles.get_or_project(source_seconds, || {
            project_forecast_source_profile(
                ForecastSourceProfileInput {
                    epoch_seconds,
                    departure_id,
                    arrival_id,
                    holidays,
                    events,
                    terminal,
                },
                calendar,
            )
            .map_err(ForecastSourceWeightError::Profile)
        })
    }

    /// Project one canonical crossing after source recency observation succeeds.
    fn crossing(
        &mut self,
        target_departure_time: f64,
        crossing: &ForecastHistoricalCrossing<'_>,
    ) -> Result<ForecastHistoricalSampleWeightCrossing, ForecastSourceWeightError> {
        // source recency is evaluated before the cached demand profile
        let weeks = self
            .calendar
            .observe_weight_weeks(target_departure_time, crossing.departure_time)
            .map_err(ForecastSourceWeightError::Weeks)?;
        let profile = self.profile(crossing.departure_time)?;
        Ok(ForecastHistoricalSampleWeightCrossing {
            demand: ForecastWeightDemandProfile {
                sports_event_pressure: profile.sports_event_pressure,
                total_pressure: profile.calendar_total_pressure,
            },
            holiday: ForecastWeightHolidayFlags {
                is_date: profile.is_holiday_date,
                is_window: profile.is_holiday_window,
            },
            local: profile.local,
            target_minus_crossing_weeks: weeks,
        })
    }
}

impl ForecastHistoricalWeightProjection for ForecastSourceWeightRoute<'_> {
    type Error = ForecastSourceWeightError;

    /// Project only a lazy per-slot cache miss from the held canonical crossing.
    fn project_weight_crossing(
        &mut self,
        target_departure_time: f64,
        occurrence: ForecastHistoricalWeightOccurrence<'_>,
    ) -> Result<ForecastHistoricalSampleWeightCrossing, Self::Error> {
        self.crossing(target_departure_time, occurrence.crossing)
    }
}

impl<'a> HeldForecastRouteEstimator<'a> for ForecastSourceWeightRoute<'a> {
    /// Return the same cache used by target and crossing projections.
    fn profile_cache(&mut self) -> &mut HeldForecastRouteProfileCache<'a> {
        &mut self.profiles
    }
}

impl
    HeldForecastRouteEstimatorSource<
        ForecastWeightTerminalLocation,
        DemandCalendarEvent,
        ForecastLocalCalendarAuthority,
    > for ForecastSourceWeightAuthority
{
    type Error = ForecastSourceWeightError;
    type Route<'a> = ForecastSourceWeightRoute<'a>;

    /// Copy the proven calendar selector and borrow inert route observations.
    fn bind_route<'a>(
        &'a mut self,
        input: HeldForecastRouteProfileInput<
            'a,
            ForecastWeightTerminalLocation,
            DemandCalendarEvent,
        >,
        local_calendar: &ForecastLocalCalendarAuthority,
    ) -> Self::Route<'a>
    where
        ForecastWeightTerminalLocation: 'a,
        DemandCalendarEvent: 'a,
    {
        ForecastSourceWeightRoute {
            arrival_id: input.arrival_id,
            calendar: *local_calendar,
            departure_id: input.departure_id,
            events: input.events,
            holidays: input.holidays,
            profiles: HeldForecastRouteProfileCache::default(),
            terminal: input.terminal.copied(),
        }
    }
}

#[cfg(test)]
#[path = "forecast_source_weight_tests.rs"]
mod tests;
