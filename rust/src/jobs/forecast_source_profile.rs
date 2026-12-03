//! Build the source forecast's date, event and human-readable target profile.

use std::{collections::BTreeSet, future::Future};

use crate::jobs::{
    forecast_historical_candidates::{ForecastLocalCalendarProjection, ForecastLocalDate},
    forecast_historical_sample_weight::{ForecastWeightLocalTime, ForecastWeightTerminalLocation},
    forecast_historical_scheduled_pair::ForecastHistoricalScheduledProfile,
    forecast_local_calendar::{
        ForecastCalendarEvidenceError, ForecastLocalCalendarAuthority, ForecastServerLocalZone,
        LUXON_MAX_MILLIS, format_forecast_local_clock,
    },
    forecast_schedule_coordinator::{
        HeldForecastProfileInput, HeldForecastScheduleProjection, HeldForecastSlotClock,
    },
    forecast_source_demand_calendar::{
        DemandCalendarEvent, DemandCalendarEventType, DemandCalendarInput, DemandCalendarTime,
        get_demand_calendar_profile, is_sports_travel_window,
    },
    forecast_source_holiday_profile::{
        ForecastSourceHolidayProfileError, project_forecast_source_holiday_profile,
    },
};

const SEATTLE_TEAMS: [&str; 5] = [
    "Seattle Mariners",
    "Seattle Seahawks",
    "Seattle Kraken",
    "Seattle Sounders",
    "Seattle Storm",
];

/// Match the original DateTime seconds used by the shared demand-profile cache.
pub fn source_forecast_profile_seconds(epoch_seconds: f64) -> f64 {
    let millis = epoch_seconds * 1000.0;
    // invalid datetime observations all use one JavaScript map key
    if millis.is_finite() && millis.abs() <= LUXON_MAX_MILLIS {
        millis / 1000.0
    } else {
        f64::NAN
    }
}

/// Borrow the original route context and raw slot epoch without inferring a zone.
pub struct ForecastSourceProfileInput<'a> {
    pub epoch_seconds: f64,
    pub departure_id: &'a str,
    pub arrival_id: &'a str,
    /// Contains only matches from their original source year buckets.
    pub holidays: &'a BTreeSet<ForecastLocalDate>,
    pub events: &'a [DemandCalendarEvent],
    pub terminal: Option<ForecastWeightTerminalLocation>,
}

/// Preserve typed local-calendar and holiday projection failures.
#[derive(Debug, PartialEq)]
pub enum ForecastSourceProfileError {
    Calendar(ForecastCalendarEvidenceError),
    Holiday(ForecastSourceHolidayProfileError<ForecastCalendarEvidenceError>),
}

/// Keep the source scheduler's yield explicit and supplied by the eventual runtime.
pub trait ForecastSourceRefreshYield {
    /// Yield once before each source route and sailing.
    fn yield_refresh(&mut self) -> impl Future<Output = ()>;
}

/// Project target profiles and clocks through one caller-selected source authority.
pub struct ForecastSourceScheduleProjection<Y> {
    calendar: ForecastLocalCalendarAuthority,
    yield_port: Y,
}

impl<Y> ForecastSourceScheduleProjection<Y> {
    /// Bind the same admitted local calendar used by route reads and crossing weights.
    pub const fn new(calendar: ForecastLocalCalendarAuthority, yield_port: Y) -> Self {
        Self {
            calendar,
            yield_port,
        }
    }
}

impl<Y: ForecastSourceRefreshYield>
    HeldForecastScheduleProjection<
        ForecastWeightTerminalLocation,
        DemandCalendarEvent,
        ForecastServerLocalZone,
    > for ForecastSourceScheduleProjection<Y>
{
    type Error = ForecastSourceProfileError;

    /// Identify the selected local calendar authority before any slot work.
    fn binding(&self) -> ForecastServerLocalZone {
        self.calendar.zone()
    }

    /// Keep source-invalid Luxon clock fields distinct from missing timezone evidence.
    fn slot_time(&mut self, seconds: f64) -> Result<HeldForecastSlotClock, Self::Error> {
        self.calendar
            .project_held_slot_clock(seconds)
            .map_err(ForecastSourceProfileError::Calendar)
            .map(|clock| {
                clock.unwrap_or(HeldForecastSlotClock {
                    time_milliseconds: f64::NAN,
                    hour_seconds: f64::NAN,
                    local_hour: f64::NAN,
                    local_minute: f64::NAN,
                })
            })
    }

    /// Preserve the actual yield at the source loop boundary.
    fn yield_estimate_refresh(&mut self) -> impl Future<Output = ()> {
        self.yield_port.yield_refresh()
    }

    /// Project the source target context with the same algorithm as crossings.
    fn profile<'a>(
        &mut self,
        input: HeldForecastProfileInput<'a, ForecastWeightTerminalLocation, DemandCalendarEvent>,
    ) -> Result<ForecastHistoricalScheduledProfile<'a>, Self::Error> {
        project_forecast_source_profile(
            ForecastSourceProfileInput {
                epoch_seconds: input.clock.time_milliseconds / 1000.0,
                departure_id: input.departure_id,
                arrival_id: input.arrival_id,
                holidays: input.holidays,
                events: input.events,
                terminal: input.terminal.copied(),
            },
            &mut self.calendar,
        )
    }

    /// Format the already-projected clock only when the cancelled slot requests it.
    fn format_cancelled_label(&mut self, clock: HeldForecastSlotClock) -> String {
        format_forecast_local_clock(clock.local_hour, clock.local_minute)
    }
}

#[cfg(test)]
#[path = "forecast_source_profile_tests.rs"]
mod tests;

/// Preserve the source regex's escaped backslash and literal s run.
fn school_title(title: &str) -> &str {
    const PREFIX: &str = "Washington\\s";
    const SUFFIX: &str = "school break";
    let mut name = title;
    // ordinary unicode whitespace is not matched by the source pattern
    if let Some((prefix, suffix)) = title.split_at_checked(PREFIX.len())
        && prefix.eq_ignore_ascii_case(PREFIX)
    {
        name = suffix.trim_start_matches(['s', 'S']);
    }
    // the suffix requires an escaped backslash and at least one preceding s
    if let Some(split) = name.len().checked_sub(SUFFIX.len())
        && let Some((before, suffix)) = name.split_at_checked(split)
        && suffix.eq_ignore_ascii_case(SUFFIX)
        && before.ends_with(['s', 'S'])
        && let Some(kept) = before.trim_end_matches(['s', 'S']).strip_suffix('\\')
    {
        name = kept;
    }
    name
}

/// Choose the first inclusive school title without changing pressure's exclusive end.
fn school_name(
    epoch_seconds: f64,
    date: Option<ForecastLocalDate>,
    events: &[DemandCalendarEvent],
) -> &str {
    let event = events.iter().find(|event| {
        event.event_type == DemandCalendarEventType::SchoolBreak
            && epoch_seconds >= event.starts_at
            && epoch_seconds <= event.ends_at
    });
    // an empty first title does not authorize looking for later titles
    if let Some(event) = event.filter(|event| !event.title.is_empty()) {
        return school_title(&event.title);
    }
    match date.map(|date| (date.month(), date.day())) {
        // Luxon's "Invalid DateTime" also compares after "12-20" in the source
        None | Some((12, 20..=31) | (1, 1..=3)) => "winter break",
        Some((4, 5..=18)) => "spring break",
        Some(_) => "mid-winter break",
    }
}

/// Choose the first route-applicable sports title and recognize a Seattle team by source order.
fn sports_name<'a>(epoch_seconds: f64, input: &ForecastSourceProfileInput<'a>) -> Option<&'a str> {
    let event = input.events.iter().find(|event| {
        event.event_type == DemandCalendarEventType::Sports
            && is_sports_travel_window(
                epoch_seconds,
                input.departure_id,
                input.arrival_id,
                event.starts_at,
            )
    })?;
    Some(
        SEATTLE_TEAMS
            .iter()
            .copied()
            .find(|team| event.title.contains(team))
            .unwrap_or(&event.title),
    )
}

/// Carry Luxon's numeric invalid-date fields rather than fabricating a valid time.
const fn invalid_weight_local_time() -> ForecastWeightLocalTime {
    ForecastWeightLocalTime {
        hour: f64::NAN,
        minute: f64::NAN,
        month: f64::NAN,
        ordinal: f64::NAN,
        utc_offset_minutes: f64::NAN,
    }
}

/// Produce the source profile consumed by historical target weights and forecast factors.
pub fn project_forecast_source_profile<'a>(
    input: ForecastSourceProfileInput<'a>,
    calendar: &mut ForecastLocalCalendarAuthority,
) -> Result<ForecastHistoricalScheduledProfile<'a>, ForecastSourceProfileError> {
    let millis = input.epoch_seconds * 1000.0;
    let local_calendar = calendar
        .project_local_millis(millis)
        .map_err(ForecastSourceProfileError::Calendar)?;
    let seconds = source_forecast_profile_seconds(input.epoch_seconds);
    let pressure = get_demand_calendar_profile(DemandCalendarInput {
        arrival_id: input.arrival_id,
        departure_id: input.departure_id,
        events: input.events,
        time: local_calendar.map_or_else(
            || DemandCalendarTime::invalid(seconds),
            |local| DemandCalendarTime::valid(seconds, local),
        ),
    });
    let holidays = project_forecast_source_holiday_profile(millis, input.holidays, calendar)
        .map_err(ForecastSourceProfileError::Holiday)?;
    let local = calendar
        .observe_weight_local_time(input.epoch_seconds)
        .map_err(ForecastSourceProfileError::Calendar)?
        .unwrap_or_else(invalid_weight_local_time);
    Ok(ForecastHistoricalScheduledProfile {
        calendar_total_pressure: pressure.total_pressure,
        days_until_holiday: holidays.days_until_holiday,
        holiday_name: holidays.holiday_name,
        is_holiday_date: holidays.is_holiday_date,
        is_holiday_window: holidays.is_holiday_window,
        local,
        school_break_name: Some(school_name(
            seconds,
            local_calendar.map(|value| value.date()),
            input.events,
        )),
        school_break_pressure: pressure.school_break_pressure,
        sports_event_pressure: pressure.sports_event_pressure,
        sports_team_name: sports_name(seconds, &input),
        summer_weekend_pressure: pressure.summer_weekend_pressure,
        terminal: input.terminal,
    })
}
