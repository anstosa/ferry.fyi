//! bind loaded direct-backtest holidays, events and terminals to the raw estimator profile ports

use std::collections::BTreeSet;

use super::{
    forecast_historical_candidates::ForecastLocalDate,
    forecast_historical_raw_estimate::{
        ForecastHistoricalRawEstimateProfile, ForecastHistoricalRawWeightProjection,
        ForecastHistoricalRawWeightRequest,
    },
    forecast_historical_raw_estimator_input::{
        ForecastHistoricalRawTargetProfilePort, ForecastHistoricalRawTargetProfileRequest,
    },
    forecast_historical_sample_weight::{
        ForecastHistoricalSampleWeightCrossing, ForecastWeightDemandProfile,
        ForecastWeightHolidayFlags, ForecastWeightTerminalLocation,
    },
    forecast_historical_scheduled_pair::ForecastHistoricalScheduledProfile,
    forecast_local_calendar::{
        ForecastCalendarEvidenceError, ForecastLocalCalendarAuthority, ForecastServerLocalZone,
    },
    forecast_source_demand_calendar::DemandCalendarEvent,
    forecast_source_profile::{
        ForecastSourceProfileError, ForecastSourceProfileInput, project_forecast_source_profile,
    },
    forecast_worker_input::ForecastWorkerRouteIdRef,
};

/// Retain one exact target route identity from the loaded crossing rows.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ForecastBacktestSourceRoute<'a> {
    pub arrival_id: &'a str,
    pub departure_id: &'a str,
}

/// Retain one exact terminal-cache projection without inventing a missing location.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForecastBacktestTerminalLocation<'a> {
    pub terminal_id: &'a str,
    pub location: ForecastWeightTerminalLocation,
}

/// Refuse unbound target identity and preserve profile/calendar failures by phase.
#[derive(Debug, PartialEq)]
pub enum ForecastBacktestSourceProfileError {
    RouteNotHeld {
        arrival_id: String,
        departure_id: String,
    },
    TargetProfile(ForecastSourceProfileError),
    WeightWeeks(ForecastCalendarEvidenceError),
    CrossingProfile(ForecastSourceProfileError),
}

/// Borrow all provider results loaded once by the direct script and project pure profiles only.
pub struct ForecastBacktestSourceProfile<'a> {
    crossing_calendar: ForecastLocalCalendarAuthority,
    events: &'a [DemandCalendarEvent],
    holidays: &'a BTreeSet<ForecastLocalDate>,
    routes: &'a [ForecastBacktestSourceRoute<'a>],
    target_calendar: ForecastLocalCalendarAuthority,
    terminals: &'a [ForecastBacktestTerminalLocation<'a>],
}

impl<'a> ForecastBacktestSourceProfile<'a> {
    /// Bind explicit server-local evidence beside the source's fixed Pacific target zone.
    pub const fn new(
        crossing_zone: ForecastServerLocalZone,
        holidays: &'a BTreeSet<ForecastLocalDate>,
        events: &'a [DemandCalendarEvent],
        routes: &'a [ForecastBacktestSourceRoute<'a>],
        terminals: &'a [ForecastBacktestTerminalLocation<'a>],
    ) -> Self {
        Self {
            crossing_calendar: ForecastLocalCalendarAuthority::new(crossing_zone),
            events,
            holidays,
            routes,
            target_calendar: ForecastLocalCalendarAuthority::new(
                ForecastServerLocalZone::ReviewedAmericaLosAngelesTzif,
            ),
            terminals,
        }
    }

    /// Resolve raw runtime ID shapes back to one exact caller-owned route identity.
    fn route(
        &self,
        arrival_id: ForecastWorkerRouteIdRef<'_>,
        departure_id: ForecastWorkerRouteIdRef<'_>,
    ) -> Result<ForecastBacktestSourceRoute<'a>, ForecastBacktestSourceProfileError> {
        self.routes
            .iter()
            .copied()
            .find(|route| {
                route_id_matches(arrival_id, route.arrival_id)
                    && route_id_matches(departure_id, route.departure_id)
            })
            .ok_or_else(|| ForecastBacktestSourceProfileError::RouteNotHeld {
                arrival_id: route_id_text(arrival_id),
                departure_id: route_id_text(departure_id),
            })
    }

    /// Match Terminal.getByIndex on the exact target departure ID and preserve null.
    fn terminal(&self, departure_id: &str) -> Option<ForecastWeightTerminalLocation> {
        self.terminals
            .iter()
            .find(|terminal| terminal.terminal_id == departure_id)
            .map(|terminal| terminal.location)
    }

    /// Project the source demand/holiday/local profile through the selected zone authority.
    fn profile(
        route: ForecastBacktestSourceRoute<'a>,
        epoch_seconds: f64,
        terminal: Option<ForecastWeightTerminalLocation>,
        holidays: &'a BTreeSet<ForecastLocalDate>,
        events: &'a [DemandCalendarEvent],
        calendar: &mut ForecastLocalCalendarAuthority,
    ) -> Result<ForecastHistoricalScheduledProfile<'a>, ForecastSourceProfileError> {
        project_forecast_source_profile(
            ForecastSourceProfileInput {
                epoch_seconds,
                departure_id: route.departure_id,
                arrival_id: route.arrival_id,
                holidays,
                events,
                terminal,
            },
            calendar,
        )
    }
}

impl<'a> ForecastHistoricalRawTargetProfilePort for ForecastBacktestSourceProfile<'a> {
    type Error = ForecastBacktestSourceProfileError;
    type Profile = ForecastHistoricalRawEstimateProfile<'a>;

    /// Project targetTime through explicit America/Los_Angeles like the direct script.
    fn prepare_target_profile(
        &mut self,
        request: ForecastHistoricalRawTargetProfileRequest<'_>,
    ) -> Result<Self::Profile, Self::Error> {
        let route = self.route(request.arrival_id, request.departure_id)?;
        let terminal = self.terminal(route.departure_id);
        let profile = Self::profile(
            route,
            request.target_departure_time,
            terminal,
            self.holidays,
            self.events,
            &mut self.target_calendar,
        )
        .map_err(ForecastBacktestSourceProfileError::TargetProfile)?;
        Ok(raw_profile(profile))
    }
}

impl ForecastHistoricalRawWeightProjection for ForecastBacktestSourceProfile<'_> {
    type Error = ForecastBacktestSourceProfileError;

    /// Project DateTime.fromSeconds(crossing) in the frozen server-local zone and retain target route.
    fn project_raw_weight_crossing(
        &mut self,
        request: ForecastHistoricalRawWeightRequest<'_, '_>,
    ) -> Result<ForecastHistoricalSampleWeightCrossing, Self::Error> {
        let route = self.route(request.effective_arrival_id, request.effective_departure_id)?;
        // target.diff(crossing, "weeks") is anchored by the Pacific target DateTime.
        let weeks = self
            .target_calendar
            .observe_weight_weeks(
                request.target_departure_time,
                request.occurrence.crossing.departure_time,
            )
            .map_err(ForecastBacktestSourceProfileError::WeightWeeks)?;
        let terminal = self.terminal(route.departure_id);
        let profile = Self::profile(
            route,
            request.occurrence.crossing.departure_time,
            terminal,
            self.holidays,
            self.events,
            &mut self.crossing_calendar,
        )
        .map_err(ForecastBacktestSourceProfileError::CrossingProfile)?;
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

/// Convert the already-projected source profile without recomputing any field.
const fn raw_profile(
    profile: ForecastHistoricalScheduledProfile<'_>,
) -> ForecastHistoricalRawEstimateProfile<'_> {
    ForecastHistoricalRawEstimateProfile {
        calendar_total_pressure: profile.calendar_total_pressure,
        days_until_holiday: profile.days_until_holiday,
        holiday_name: profile.holiday_name,
        is_holiday_date: profile.is_holiday_date,
        is_holiday_window: profile.is_holiday_window,
        local: profile.local,
        school_break_name: profile.school_break_name,
        school_break_pressure: profile.school_break_pressure,
        sports_event_pressure: profile.sports_event_pressure,
        sports_team_name: profile.sports_team_name,
        summer_weekend_pressure: profile.summer_weekend_pressure,
        terminal: profile.terminal,
    }
}

/// Compare one raw ID to canonical source text without normalizing text-shaped IDs.
fn route_id_matches(route_id: ForecastWorkerRouteIdRef<'_>, canonical: &str) -> bool {
    match route_id {
        ForecastWorkerRouteIdRef::Int4(value) => value.to_string() == canonical,
        ForecastWorkerRouteIdRef::Text(value) => value == canonical,
    }
}

/// Preserve the source-visible route spelling in a missing-context diagnostic.
fn route_id_text(route_id: ForecastWorkerRouteIdRef<'_>) -> String {
    match route_id {
        ForecastWorkerRouteIdRef::Int4(value) => value.to_string(),
        ForecastWorkerRouteIdRef::Text(value) => value.to_owned(),
    }
}

#[cfg(test)]
#[path = "forecast_backtest_source_profile_tests.rs"]
mod tests;
