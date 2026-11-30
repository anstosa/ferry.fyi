use std::{format, string::String, vec, vec::Vec};

use super::*;
use crate::{
    contract::{CrossingEstimate, Schedule, Slot, Vessel, VesselInfo},
    jobs::{
        forecast_exact_async_custody::ExactForecastLiveSchedule,
        forecast_public_named_zone::{PublicForecastNamedZoneError, PublicForecastNamedZones},
    },
};

const ORDINARY_NOW: f64 = 1_795_521_600_000.0;

/// Provide the required generated vessel shape without forecast behavior.
fn vessel() -> Vessel {
    Vessel {
        abbreviation: String::new(),
        arriving_terminal_id: None,
        beam: String::new(),
        class_id: String::new(),
        departed_time: None,
        departing_terminal_id: None,
        departure_delta: None,
        docked_time: None,
        estimated_arrival_time: None,
        gps_delay: None,
        has_car_deck_restroom: false,
        has_elevator: false,
        has_galley: false,
        has_restroom: false,
        has_wi_fi: false,
        heading: None,
        horsepower: 0.0,
        id: "fixture".to_owned(),
        in_maintenance: false,
        in_service: true,
        info: VesselInfo {
            ada: None,
            crossing: None,
        },
        is_ada_accessible: false,
        is_at_dock: None,
        length: None,
        location: None,
        max_clearance: 0.0,
        mmsi: None,
        name: String::new(),
        passenger_capacity: 0.0,
        scheduled_departure_time: None,
        speed: 0.0,
        tall_vehicle_capacity: 0.0,
        vehicle_capacity: 0.0,
        vessel_watch_url: String::new(),
        weight: 0.0,
        year_built: 0.0,
        year_rebuilt: None,
    }
}

/// Provide one truthy estimate object in the generated contract.
const fn estimate() -> CrossingEstimate {
    CrossingEstimate {
        confidence: None,
        drive_up_capacity: 0.0,
        factors: None,
        full_probability: None,
        full_risk: None,
        reservable_capacity: None,
        route_class: None,
        sample_size: None,
        source: None,
    }
}

/// Construct one slot with only readiness-relevant fields varied.
fn slot(allows_vehicles: bool, has_estimate: bool) -> Slot {
    Slot {
        allows_passengers: true,
        allows_vehicles,
        arrival_time: None,
        cancellation_reason: None,
        crossing: None,
        estimate: has_estimate.then_some(estimate()),
        has_passed: false,
        mate_id: "14".to_owned(),
        time: 0.0,
        vessel: vessel(),
        vessel_position: None,
        tide: None,
        weather: None,
        wuid: String::new(),
    }
}

/// Construct one exact live schedule while preserving nested nullable stamps.
fn live(
    date: &str,
    slots: Vec<Slot>,
    source_updated_at: Option<Option<f64>>,
    forecast_source_updated_at: Option<Option<f64>>,
) -> ExactForecastLiveSchedule {
    ExactForecastLiveSchedule {
        schedule: Schedule {
            date: date.to_owned(),
            key: "5-14-fixture".to_owned(),
            valid_range: None,
            slots,
            terminal_id: "5".to_owned(),
            mate_id: "14".to_owned(),
            source_updated_at,
        },
        forecast_source_updated_at,
    }
}

/// Encode one supported case in the same order as the extracted source fixture.
fn line(name: &str, now: f64, value: &ExactForecastLiveSchedule) -> String {
    format!(
        "case;{name};{};{}",
        is_public_forecast_ready(value),
        needs_public_forecast_refresh(value, now).expect("supported readiness case"),
    )
}

/// Return every source differential case with exact ordering retained.
fn oracle_lines() -> Vec<String> {
    let mut lines = vec![
        line(
            "future-missing",
            ORDINARY_NOW,
            &live("2026-11-25", vec![slot(true, false)], None, None),
        ),
        line(
            "future-estimated",
            ORDINARY_NOW,
            &live("2026-11-25", vec![slot(true, true)], None, None),
        ),
        line(
            "passenger-only",
            ORDINARY_NOW,
            &live("2026-11-25", vec![slot(false, false)], None, None),
        ),
        line(
            "empty-slots",
            ORDINARY_NOW,
            &live("2026-11-25", vec![], None, None),
        ),
        line(
            "finite-stamp",
            ORDINARY_NOW,
            &live(
                "2026-11-25",
                vec![slot(true, false)],
                Some(Some(42.0)),
                Some(Some(42.0)),
            ),
        ),
        line(
            "signed-zero-stamp",
            ORDINARY_NOW,
            &live(
                "2026-11-25",
                vec![slot(true, false)],
                Some(Some(-0.0)),
                Some(Some(0.0)),
            ),
        ),
        line(
            "null-stamp",
            ORDINARY_NOW,
            &live(
                "2026-11-25",
                vec![slot(true, false)],
                Some(None),
                Some(None),
            ),
        ),
        line(
            "nan-stamp",
            ORDINARY_NOW,
            &live(
                "2026-11-25",
                vec![slot(true, false)],
                Some(Some(f64::NAN)),
                Some(Some(f64::NAN)),
            ),
        ),
        line(
            "infinite-stamp",
            ORDINARY_NOW,
            &live(
                "2026-11-25",
                vec![slot(true, false)],
                Some(Some(f64::INFINITY)),
                Some(Some(f64::INFINITY)),
            ),
        ),
        line(
            "past-missing",
            ORDINARY_NOW,
            &live("2026-11-23", vec![slot(true, false)], None, None),
        ),
        line(
            "same-day-missing",
            ORDINARY_NOW,
            &live("2026-11-24", vec![slot(true, false)], None, None),
        ),
        line(
            "spring-before-midnight",
            1_772_956_799_999.0,
            &live("2026-03-08", vec![slot(true, false)], None, None),
        ),
        line(
            "spring-at-midnight",
            1_772_956_800_000.0,
            &live("2026-03-08", vec![slot(true, false)], None, None),
        ),
        line(
            "fall-before-midnight",
            1_793_516_399_999.0,
            &live("2026-11-01", vec![slot(true, false)], None, None),
        ),
        line(
            "fall-at-midnight",
            1_793_516_400_000.0,
            &live("2026-11-01", vec![slot(true, false)], None, None),
        ),
        line(
            "invalid-canonical",
            ORDINARY_NOW,
            &live("2026-02-30", vec![slot(true, false)], None, None),
        ),
    ];
    // retain the installed Luxon corpus order after the readiness-only cases
    lines.extend(
        [
            ("year-reduced-past", ORDINARY_NOW, "2026"),
            ("compact-month-past", ORDINARY_NOW, "202611"),
            ("compact-date-future", ORDINARY_NOW, "20261125"),
            ("hyphen-month-past", ORDINARY_NOW, "2026-11"),
            ("signed-expanded-future", ORDINARY_NOW, "+002026-11-25"),
            ("signed-compact-future", ORDINARY_NOW, "+0020261125"),
            ("week-expanded-future", ORDINARY_NOW, "2026-W48-3"),
            ("week-compact-future", ORDINARY_NOW, "2026W483"),
            ("week-default-day-past", ORDINARY_NOW, "2026-W48"),
            ("ordinal-expanded-future", ORDINARY_NOW, "2026-329"),
            ("ordinal-compact-future", ORDINARY_NOW, "2026329"),
            ("datetime-local-future", ORDINARY_NOW, "2026-11-25T23:59:00"),
            ("datetime-compact-future", ORDINARY_NOW, "20261125T2359"),
            ("lowercase-time-z-future", ORDINARY_NOW, "2026-11-25t23:59z"),
            ("hour-only-future", ORDINARY_NOW, "2026-11-25T12"),
            ("mixed-date-left-future", ORDINARY_NOW, "2026-1125"),
            ("mixed-date-right-future", ORDINARY_NOW, "202611-25"),
            (
                "midnight-24-rolls-forward",
                ORDINARY_NOW,
                "2026-11-25T24:00",
            ),
            (
                "long-fraction-future",
                ORDINARY_NOW,
                "2026-11-25T23:59:59.123456789012345678901234567890",
            ),
            (
                "comma-fraction-future",
                ORDINARY_NOW,
                "2026-11-25T00:00:00,123",
            ),
            ("utc-rolls-to-current", ORDINARY_NOW, "2026-11-25T00:30Z"),
            (
                "plus-14-rolls-to-current",
                ORDINARY_NOW,
                "2026-11-25T00:30+14:00",
            ),
            (
                "minus-14-rolls-forward",
                ORDINARY_NOW,
                "2026-11-25T23:30-14:00",
            ),
            (
                "numeric-offset-future",
                ORDINARY_NOW,
                "2026-11-25T23:30-0800",
            ),
            (
                "offset-24-rolls-back",
                ORDINARY_NOW,
                "2026-11-25T00:30+24:00",
            ),
            (
                "offset-minute-99-rolls-back",
                ORDINARY_NOW,
                "2026-11-25T00:30+05:99",
            ),
            (
                "pacific-named-zone-future",
                ORDINARY_NOW,
                "2026-11-25T12:00[America/Los_Angeles]",
            ),
            (
                "utc-named-zone-future",
                ORDINARY_NOW,
                "2026-11-25T12:00[UTC]",
            ),
            (
                "named-zone-overrides-offset-current",
                ORDINARY_NOW,
                "2026-11-25T00:30+0100[UTC]",
            ),
            (
                "pacific-zone-overrides-offset-future",
                ORDINARY_NOW,
                "2026-11-25T00:30+0100[America/Los_Angeles]",
            ),
            ("etc-gmt-current", ORDINARY_NOW, "2026-11-25T00:30[Etc/GMT]"),
            ("etc-utc-current", ORDINARY_NOW, "2026-11-25T00:30[Etc/UTC]"),
            (
                "etc-gmt-plus-8-future",
                ORDINARY_NOW,
                "2026-11-25T00:30[Etc/GMT+8]",
            ),
            (
                "etc-gmt-minus-14-current",
                ORDINARY_NOW,
                "2026-11-25T00:30[Etc/GMT-14]",
            ),
            ("time-only-current", ORDINARY_NOW, "23:59"),
            ("time-only-utc-current", ORDINARY_NOW, "23:59Z"),
            ("time-only-plus-14-future", ORDINARY_NOW, "23:59+14:00"),
            (
                "time-only-pacific-current",
                ORDINARY_NOW,
                "23:59[America/Los_Angeles]",
            ),
            (
                "spring-nonexistent-future",
                1_772_956_799_999.0,
                "2026-03-08T02:30[America/Los_Angeles]",
            ),
            (
                "fall-ambiguous-future",
                1_793_516_399_999.0,
                "2026-11-01T01:30[America/Los_Angeles]",
            ),
            ("clip-limit-invalid", ORDINARY_NOW, "+275760-09-13"),
            ("clip-day-before-future", ORDINARY_NOW, "+275760-09-12"),
            ("clip-utc-edge-future", ORDINARY_NOW, "+275760-09-13T00:00Z"),
            (
                "clip-named-pacific-day-before-future",
                ORDINARY_NOW,
                "+275760-09-12T00:00[America/Los_Angeles]",
            ),
            (
                "clip-named-pacific-overflow",
                ORDINARY_NOW,
                "+275760-09-13T00:00[America/Los_Angeles]",
            ),
            (
                "clip-named-utc-edge-future",
                ORDINARY_NOW,
                "+275760-09-13T00:00[UTC]",
            ),
            (
                "clip-la-summer-guess-valid",
                1_782_864_000_000.0,
                "+275760-09-12T17:00",
            ),
            (
                "clip-la-winter-guess-invalid",
                ORDINARY_NOW,
                "+275760-09-12T17:00",
            ),
            (
                "clip-named-la-summer-guess-valid",
                1_782_864_000_000.0,
                "+275760-09-12T17:00[America/Los_Angeles]",
            ),
            (
                "clip-named-la-winter-guess-invalid",
                ORDINARY_NOW,
                "+275760-09-12T17:00[America/Los_Angeles]",
            ),
            (
                "clip-offset-overflow-invalid",
                ORDINARY_NOW,
                "+275760-09-14T00:00+99:99",
            ),
            ("invalid-week", ORDINARY_NOW, "2026-W99"),
            ("invalid-weekday", ORDINARY_NOW, "2026-W48-0"),
            ("invalid-ordinal", ORDINARY_NOW, "2026-366"),
            ("invalid-ordinal-zero", ORDINARY_NOW, "2026-000"),
            (
                "invalid-midnight-fraction",
                ORDINARY_NOW,
                "2026-11-25T24:00:00.001",
            ),
            ("invalid-minute", ORDINARY_NOW, "2026-11-25T23:60"),
            ("unparsable", ORDINARY_NOW, "not-a-date"),
            ("empty", ORDINARY_NOW, ""),
            ("leading-t-time", ORDINARY_NOW, "T23:59Z"),
            ("space-time-separator", ORDINARY_NOW, "2026-11-25 23:59"),
            ("empty-time-extension", ORDINARY_NOW, "2026-11-25T"),
            ("signed-ordinal-unparsable", ORDINARY_NOW, "+002026-329"),
            ("signed-week-unparsable", ORDINARY_NOW, "+002026-W48-3"),
            ("ambiguous-four-digits-is-year", ORDINARY_NOW, "1125"),
            (
                "fraction-rounds-to-invalid-second",
                ORDINARY_NOW,
                "2026-11-25T00:00:00.99999999999999999999999999",
            ),
            (
                "fraction-rounds-to-invalid-midnight",
                ORDINARY_NOW,
                "2026-11-24T24:00:00.000999999999999999999999999999",
            ),
            ("zero-week-date-uses-today", ORDINARY_NOW, "0000-W00T24:00"),
            ("zero-weekday-uses-today", ORDINARY_NOW, "0000-W00-0T24:00"),
            (
                "nonzero-weekday-retains-zero-week",
                ORDINARY_NOW,
                "0000-W00-1T24:00",
            ),
        ]
        .map(|(name, now, date)| line(name, now, &live(date, vec![slot(true, false)], None, None))),
    );
    lines
}

#[test]
fn readiness_matches_finite_revision_and_vehicle_slot_edges() {
    let lines = oracle_lines();
    assert_eq!(lines.len(), 86);
    assert_eq!(lines[0], "case;future-missing;false;true");
    assert_eq!(lines[1], "case;future-estimated;true;false");
    assert_eq!(lines[4], "case;finite-stamp;true;false");
    assert_eq!(lines[5], "case;signed-zero-stamp;true;false");
    assert_eq!(lines[6], "case;null-stamp;false;true");
    assert_eq!(lines[7], "case;nan-stamp;false;true");
    assert_eq!(lines[8], "case;infinite-stamp;false;true");
}

#[test]
fn pacific_local_midnight_gates_spring_and_fall_dates() {
    let lines = oracle_lines();
    assert_eq!(lines[11], "case;spring-before-midnight;false;true");
    assert_eq!(lines[12], "case;spring-at-midnight;false;false");
    assert_eq!(lines[13], "case;fall-before-midnight;false;true");
    assert_eq!(lines[14], "case;fall-at-midnight;false;false");
}

#[test]
fn invalid_dates_and_broad_iso_forms_match_source_future_decisions() {
    let lines = oracle_lines();
    let invalid = live("2026-02-30", vec![slot(true, false)], None, None);
    assert_eq!(
        needs_public_forecast_refresh(&invalid, ORDINARY_NOW),
        Ok(false)
    );
    // look up named cases instead of coupling independent regression checks to fixture order
    for expected in [
        "case;compact-date-future;false;true",
        "case;week-expanded-future;false;true",
        "case;ordinal-expanded-future;false;true",
        "case;invalid-week;false;false",
        "case;invalid-weekday;false;false",
        "case;invalid-ordinal;false;false",
        "case;unparsable;false;false",
    ] {
        assert!(lines.iter().any(|row| row == expected), "{expected}");
    }
}

#[test]
fn invalid_current_time_and_missing_reviewed_evidence_fail_typed() {
    let value = live("2026-11-25", vec![slot(true, false)], None, None);
    assert_eq!(
        needs_public_forecast_refresh(&value, f64::NAN),
        Err(ForecastPublicReadinessError::InvalidCurrentTime)
    );
    assert_eq!(
        needs_public_forecast_refresh(&value, 946_684_799_999.0),
        Err(ForecastPublicReadinessError::CalendarEvidence(
            ForecastCalendarEvidenceError::OutsideReviewedOffsetEvidence,
        ))
    );
}

struct InjectedNamedZones;

impl PublicForecastNamedZones for InjectedNamedZones {
    /// Resolve one real source zone and prove one syntactically valid name absent.
    fn offset_seconds(
        &mut self,
        name: &str,
        _utc_millis: i64,
    ) -> Result<Option<i32>, PublicForecastNamedZoneError> {
        // this date remains on central european standard time for every solver probe
        if name == "Europe/Paris" {
            return Ok(Some(3_600));
        }
        // the actual installed IANA authority rejects this syntactically valid zone name
        if name == "Invalid/Zone" {
            return Ok(None);
        }
        // preserve a provider-side evidence fault instead of reclassifying the zone
        if name == "Evidence/Zone" {
            return Err(PublicForecastNamedZoneError::CalendarEvidence(
                ForecastCalendarEvidenceError::InvalidOffsetEvidence,
            ));
        }
        Err(PublicForecastNamedZoneError::UnsupportedNamedTimeZone)
    }
}

#[test]
fn unsupported_named_zone_authority_is_typed_and_injectable() {
    let paris = live(
        "2026-11-25T08:30[Europe/Paris]",
        vec![slot(true, false)],
        None,
        None,
    );
    assert_eq!(
        needs_public_forecast_refresh(&paris, ORDINARY_NOW),
        Err(ForecastPublicReadinessError::UnsupportedNamedTimeZone)
    );
    let invalid = live(
        "2026-11-25T08:30[Invalid/Zone]",
        vec![slot(true, false)],
        None,
        None,
    );
    assert_eq!(
        needs_public_forecast_refresh(&invalid, ORDINARY_NOW),
        Err(ForecastPublicReadinessError::UnsupportedNamedTimeZone)
    );
    let mut named_zones = InjectedNamedZones;
    assert_eq!(
        needs_public_forecast_refresh_with_named_zones(&paris, ORDINARY_NOW, &mut named_zones,),
        Ok(false)
    );
    assert_eq!(
        needs_public_forecast_refresh_with_named_zones(&invalid, ORDINARY_NOW, &mut named_zones,),
        Ok(false)
    );
    let evidence = live(
        "2026-11-25T08:30[Evidence/Zone]",
        vec![slot(true, false)],
        None,
        None,
    );
    assert_eq!(
        needs_public_forecast_refresh_with_named_zones(&evidence, ORDINARY_NOW, &mut named_zones,),
        Err(ForecastPublicReadinessError::CalendarEvidence(
            ForecastCalendarEvidenceError::InvalidOffsetEvidence,
        ))
    );
}

#[test]
fn held_source_oracle_vectors() {
    println!("forecast public readiness oracle begin");
    // retain exact fixture order for byte comparison with the extracted source
    for line in oracle_lines() {
        println!("{line}");
    }
    println!("forecast public readiness oracle end");
}
