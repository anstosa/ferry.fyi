use super::*;

use crate::jobs::{
    forecast_local_calendar::ForecastServerLocalZone,
    forecast_source_holiday_profile::normalize_forecast_source_holidays,
};

/// Convert one original date into the already-held typed holiday key.
fn calendar(y: i32, m: u8, d: u8) -> ForecastLocalDate {
    ForecastLocalDate::new(y, m, d).expect("held calendar date")
}

/// Construct the original event fields without querying a provider.
fn event(
    kind: DemandCalendarEventType,
    start: f64,
    end: f64,
    pressure: f64,
    title: &str,
) -> DemandCalendarEvent {
    DemandCalendarEvent {
        event_type: kind,
        starts_at: start,
        ends_at: end,
        pressure,
        title: title.to_owned(),
    }
}

/// Encode exact values including signed zero and invalid DateTime sentinel fields.
fn bits(value: f64) -> String {
    // Luxon produces NaN rather than a numeric projection for invalid dates
    if value.is_nan() {
        "nan".to_owned()
    } else {
        format!("{:016x}", value.to_bits())
    }
}

/// Compare original profile pressure, label, holiday and local-clock observations.
#[test]
fn forecast_source_profile_differential() {
    use DemandCalendarEventType::{SchoolBreak, Sports};
    let monday = 1_783_364_400.125;
    let friday = 1_783_108_800.0;
    let spring = 1_775_415_600.0;
    let autumn = 1_795_802_400.0;
    let mut local =
        ForecastLocalCalendarAuthority::new(ForecastServerLocalZone::ReviewedAmericaLosAngelesTzif);
    let cases = [
        (
            "inclusive-name",
            monday,
            "5",
            "14",
            vec![calendar(2026, 7, 5), calendar(2026, 7, 7)],
            vec![
                event(
                    SchoolBreak,
                    monday - 3600.0,
                    monday,
                    0.2,
                    "WaShInGtOn\u{00A0}East\u{FEFF}school break",
                ),
                event(
                    Sports,
                    monday + 7200.0,
                    monday + 12000.0,
                    0.1,
                    "Seattle Seahawks vs Seattle Mariners",
                ),
                event(Sports, monday, monday, 0.0, "local"),
            ],
        ),
        (
            "escaped-school",
            monday,
            "5",
            "14",
            Vec::new(),
            vec![event(
                SchoolBreak,
                monday - 1.0,
                monday + 1.0,
                0.2,
                "wAsHiNgToN\\sSSCascade\\sSschool break",
            )],
        ),
        (
            "observed-name",
            friday,
            "14",
            "5",
            vec![calendar(2026, 7, 3)],
            vec![
                event(SchoolBreak, friday - 3600.0, friday + 3600.0, 0.12, ""),
                event(
                    SchoolBreak,
                    friday - 3600.0,
                    friday + 3600.0,
                    0.1,
                    "not selected",
                ),
                event(
                    Sports,
                    friday - 25200.0,
                    friday - 20000.0,
                    0.16,
                    "Seattle Storm",
                ),
            ],
        ),
        (
            "spring",
            spring,
            "5",
            "14",
            vec![calendar(2026, 4, 4)],
            Vec::new(),
        ),
        ("invalid", f64::NAN, "5", "14", Vec::new(), Vec::new()),
        (
            "heritage",
            autumn,
            "5",
            "14",
            vec![calendar(2026, 11, 27)],
            Vec::new(),
        ),
        (
            "foreign-year",
            1_640_980_800.0,
            "5",
            "14",
            vec![calendar(2021, 12, 31), calendar(2022, 1, 1)],
            Vec::new(),
        ),
    ];
    println!("forecast source profile oracle begin");
    // retain exact parity fixture order
    for (name, time, departure, arrival, days, events) in cases {
        // the 2022 response carries a foreign prior-year observed alias
        let bucket = if name == "foreign-year" { 2022 } else { 2026 };
        let holidays =
            normalize_forecast_source_holidays(days.into_iter().map(|date| (bucket, date)));
        let profile = project_forecast_source_profile(
            ForecastSourceProfileInput {
                epoch_seconds: time,
                departure_id: departure,
                arrival_id: arrival,
                holidays: &holidays,
                events: &events,
                terminal: None,
            },
            &mut local,
        )
        .expect("bounded profile observation");
        println!(
            "{name};{};{};{};{};{};{};{};{};{};{};{};{};{};{};{}",
            bits(profile.school_break_pressure),
            bits(profile.sports_event_pressure),
            bits(profile.summer_weekend_pressure),
            bits(profile.calendar_total_pressure),
            profile.days_until_holiday.map_or("-".to_owned(), bits),
            profile.holiday_name.unwrap_or("-"),
            profile.is_holiday_date,
            profile.is_holiday_window,
            profile.school_break_name.unwrap_or("-"),
            profile.sports_team_name.unwrap_or("-"),
            bits(profile.local.hour),
            bits(profile.local.minute),
            bits(profile.local.month),
            bits(profile.local.ordinal),
            bits(profile.local.utc_offset_minutes),
        );
    }
    println!("forecast source profile oracle end");
}
