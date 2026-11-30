//! Project WSF notification clocks through the reviewed Pacific transition authority.

use ferry_application::jobs::{
    forecast_pacific_calendar::{ForecastPacificCalendar, ForecastPacificCalendarError},
    wsf_notification_cache_source::WsfNotificationCacheClock,
};
use std::time::{SystemTime, UNIX_EPOCH};

const MILLIS_PER_SECOND: i64 = 1_000;
const SECONDS_PER_DAY: i64 = 86_400;
const SECONDS_PER_HOUR: i64 = 3_600;
const SECONDS_PER_MINUTE: i64 = 60;

/// Reject clocks that cannot be projected by the pinned production timezone evidence.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Error {
    Clock,
    Pacific,
}

/// Supply independent source-compatible wall-clock observations for all three categories.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Clock;

impl Clock {
    /// Construct the stateless production notification clock.
    pub(super) const fn new() -> Self {
        Self
    }

    /// Sample the process wall clock in integer milliseconds.
    fn now_millis() -> Result<i64, Error> {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|duration| i64::try_from(duration.as_millis()).ok())
            .ok_or(Error::Clock)
    }

    /// Project the current instant to the canonical 03:00-boundary service date.
    fn current_service_date() -> Result<String, Error> {
        let seconds = Self::now_millis()? as f64 / MILLIS_PER_SECOND as f64;
        ForecastPacificCalendar::project_service_date(seconds)
            .map_err(|_| Error::Pacific)?
            .ok_or(Error::Pacific)
    }
}

impl WsfNotificationCacheClock for Clock {
    type Error = Error;
    type PacificServiceDate = String;

    /// Sample the delay projection clock independently at its source call site.
    fn projected_timing_local_now_seconds(&mut self) -> f64 {
        Self::now_millis().map_or(f64::NAN, |millis| millis as f64 / MILLIS_PER_SECOND as f64)
    }

    /// Apply the canonical Pacific service-day boundary to one sailing instant.
    fn projected_timing_pacific_service_date(
        &mut self,
        epoch_seconds: f64,
    ) -> Result<Self::PacificServiceDate, Self::Error> {
        ForecastPacificCalendar::project_service_date(epoch_seconds)
            .map_err(|_| Error::Pacific)?
            .ok_or(Error::Pacific)
    }

    /// Recompute the current cancellation service date for each candidate.
    fn cancellation_service_date(&mut self) -> Result<String, Self::Error> {
        Self::current_service_date()
    }

    /// Format one departure as the installed `h:mm a` Pacific label.
    fn cancellation_sailing_time_label(
        &mut self,
        epoch_seconds: f64,
    ) -> Result<String, Self::Error> {
        let civil = pacific_civil(epoch_seconds)?;
        let suffix = if civil.hour < 12 { "AM" } else { "PM" };
        let hour = match civil.hour % 12 {
            0 => 12,
            hour => hour,
        };
        Ok(format!("{hour}:{:02} {suffix}", civil.minute))
    }

    /// Sample the cancellation payload timestamp at message construction.
    fn cancellation_now_epoch_millis(&mut self) -> i64 {
        Self::now_millis().unwrap_or(i64::MAX)
    }

    /// Sample the delay payload timestamp at message construction.
    fn delay_now_epoch_millis(&mut self) -> i64 {
        Self::now_millis().unwrap_or(i64::MAX)
    }

    /// Sample the lifecycle projection clock independently of other categories.
    fn lifecycle_local_now_seconds(&mut self) -> f64 {
        Self::now_millis().map_or(f64::NAN, |millis| millis as f64 / MILLIS_PER_SECOND as f64)
    }

    /// Fail closed with no matching schedule when the reviewed calendar is unavailable.
    fn lifecycle_service_date(&mut self) -> String {
        Self::current_service_date().unwrap_or_default()
    }

    /// Sample the lifecycle payload timestamp at message construction.
    fn lifecycle_date_now_millis(&mut self) -> i64 {
        Self::now_millis().unwrap_or(i64::MAX)
    }
}

/// Retain only civil fields used by the fixed cancellation label.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct PacificCivil {
    hour: u8,
    minute: u8,
}

/// Project one finite reviewed instant through the pinned Pacific offset table.
fn pacific_civil(epoch_seconds: f64) -> Result<PacificCivil, Error> {
    // JavaScript Date and Luxon both reject nonfinite instants.
    if !epoch_seconds.is_finite() {
        return Err(Error::Pacific);
    }
    let millis = epoch_seconds * MILLIS_PER_SECOND as f64;
    // Preserve Date's truncation while refusing integer overflow.
    if millis < i64::MIN as f64 || millis > i64::MAX as f64 {
        return Err(Error::Pacific);
    }
    let utc_millis = millis.trunc() as i64;
    // Notification labels use only the same reviewed transition interval as service dates.
    if !(ferry_application::ssr::pacific_projection::REVIEWED_START_MILLIS
        ..ferry_application::ssr::pacific_projection::REVIEWED_END_MILLIS)
        .contains(&utc_millis)
    {
        return Err(Error::Pacific);
    }
    let utc_seconds = utc_millis.div_euclid(MILLIS_PER_SECOND);
    let offset = ferry_application::ssr::pacific_projection::offset_at_utc(utc_seconds);
    let local_seconds = utc_seconds + i64::from(offset);
    let second_of_day = local_seconds.rem_euclid(SECONDS_PER_DAY);
    let hour = u8::try_from(second_of_day / SECONDS_PER_HOUR).map_err(|_| Error::Pacific)?;
    let minute = u8::try_from(second_of_day.rem_euclid(SECONDS_PER_HOUR) / SECONDS_PER_MINUTE)
        .map_err(|_| Error::Pacific)?;
    Ok(PacificCivil { hour, minute })
}

impl From<ForecastPacificCalendarError> for Error {
    /// Collapse calendar details without widening the runtime's error surface.
    fn from(_: ForecastPacificCalendarError) -> Self {
        Self::Pacific
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Preserve Pacific labels on both sides of a daylight-saving transition.
    #[test]
    fn formats_reviewed_pacific_departures() {
        assert_eq!(
            pacific_civil(1_795_554_000.0),
            Ok(PacificCivil {
                hour: 13,
                minute: 0,
            })
        );
        let mut clock = Clock::new();
        assert_eq!(
            clock
                .cancellation_sailing_time_label(1_795_554_000.0)
                .unwrap(),
            "1:00 PM"
        );
    }

    /// Reject nonfinite and out-of-review instants rather than inventing a timezone.
    #[test]
    fn rejects_unreviewed_instants() {
        assert_eq!(pacific_civil(f64::NAN), Err(Error::Pacific));
        assert_eq!(pacific_civil(0.0), Err(Error::Pacific));
    }
}
