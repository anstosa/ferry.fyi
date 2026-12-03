use super::*;

use crate::jobs::{
    forecast_local_calendar::ForecastCalendarEvidenceError,
    forecast_public_named_zone::{PublicForecastNamedZoneError, ReviewedPublicForecastNamedZones},
};

const ORDINARY_NOW: f64 = 1_795_700_000_000.0;

/// Resolve one completed date through the default reviewed timezone authority.
fn completed(
    date: &str,
    now_milliseconds: f64,
) -> Result<Option<PublicScheduleHistoricalBounds>, ForecastPublicReadinessError> {
    completed_public_schedule_day(
        date,
        now_milliseconds,
        &mut ReviewedPublicForecastNamedZones,
    )
}

/// Require one completed fixture while keeping failure diagnostics typed.
fn bounds(date: &str, now_milliseconds: f64) -> PublicScheduleHistoricalBounds {
    completed(date, now_milliseconds)
        .expect("fixture has Pacific evidence")
        .expect("fixture service day has completed")
}

#[test]
fn standard_and_offset_dates_use_the_displayed_pacific_service_day() {
    let ordinary = bounds("2026-11-24", ORDINARY_NOW);
    assert_eq!(ordinary.from_seconds, 1_795_518_000.0);
    assert_eq!(ordinary.to_seconds, 1_795_604_400.0);
    // the +14 input instant displays as November 24 in Pacific time
    assert_eq!(bounds("2026-11-25T00:30+14:00", ORDINARY_NOW), ordinary);
}

#[test]
fn local_three_am_bounds_preserve_spring_and_fall_elapsed_lengths() {
    let spring = bounds("2026-03-07", ORDINARY_NOW);
    assert_eq!(spring.from_seconds, 1_772_881_200.0);
    assert_eq!(spring.to_seconds, 1_772_964_000.0);
    assert_eq!(spring.to_seconds - spring.from_seconds, 23.0 * 3_600.0);
    let fall = bounds("2026-10-31", ORDINARY_NOW);
    assert_eq!(fall.from_seconds, 1_793_440_800.0);
    assert_eq!(fall.to_seconds, 1_793_530_800.0);
    assert_eq!(fall.to_seconds - fall.from_seconds, 25.0 * 3_600.0);
}

#[test]
fn completion_is_inclusive_only_at_the_service_day_end() {
    const END: f64 = 1_795_604_400_000.0;
    assert_eq!(completed("2026-11-24", END - 0.25), Ok(None));
    assert!(
        completed("2026-11-24", END)
            .expect("end has evidence")
            .is_some()
    );
}

#[test]
fn invalid_and_incomplete_dates_return_none_without_provider_work() {
    assert_eq!(completed("not-a-date", ORDINARY_NOW), Ok(None));
    assert_eq!(completed("2026-11-25", 1_795_521_600_000.0), Ok(None));
}

#[test]
fn an_unreviewed_old_pacific_boundary_remains_a_typed_evidence_gap() {
    assert_eq!(
        completed("1999-12-31", ORDINARY_NOW),
        Err(ForecastPublicReadinessError::CalendarEvidence(
            ForecastCalendarEvidenceError::OutsideReviewedOffsetEvidence,
        ))
    );
}

struct Paris;

impl PublicForecastNamedZones for Paris {
    /// Retain the fixed winter offset used by this one installed-Luxon fixture.
    fn offset_seconds(
        &mut self,
        name: &str,
        _utc_millis: i64,
    ) -> Result<Option<i32>, PublicForecastNamedZoneError> {
        // only the exact fixture identity is proved by this authority
        if name == "Europe/Paris" {
            return Ok(Some(3_600));
        }
        Err(PublicForecastNamedZoneError::UnsupportedNamedTimeZone)
    }

    /// Prove that this fixture's only supported zone is fixed at one hour.
    fn offset_bounds_seconds(&self, name: &str) -> (i32, i32) {
        // preserve a conservative generic bound for every unsupported identity
        if name == "Europe/Paris" {
            return (3_600, 3_600);
        }
        (-86_400, 86_400)
    }
}

#[test]
fn injected_named_zone_evidence_selects_the_resulting_pacific_date() {
    let actual =
        completed_public_schedule_day("2026-11-25T08:30[Europe/Paris]", ORDINARY_NOW, &mut Paris)
            .expect("injected named zone is proved")
            .expect("the resulting November 24 Pacific day has completed");
    assert_eq!(actual, bounds("2026-11-24", ORDINARY_NOW));
}
