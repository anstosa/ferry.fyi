use super::*;

/// describe one event relative to its case timestamp before materialization.
#[derive(Clone, Copy)]
struct RelativeEvent {
    ends_delta_seconds: f64,
    event_type: DemandCalendarEventType,
    pressure: f64,
    starts_delta_seconds: f64,
}

/// hold one closed differential input and its explicit local observation.
struct ProfileCase {
    arrival_id: &'static str,
    departure_id: &'static str,
    events: Vec<DemandCalendarEvent>,
    id: String,
    time: DemandCalendarTime,
}

impl ProfileCase {
    /// construct one valid UTC observation and materialize relative event times.
    fn valid(
        id: impl Into<String>,
        civil: (i32, u8, u8, u8),
        departure_id: &'static str,
        arrival_id: &'static str,
        events: &[RelativeEvent],
    ) -> Self {
        let (year, month, day, hour) = civil;
        let timestamp = unix_seconds(year, month, day, hour);
        let local = ForecastLocalCalendar::new(year, month, day, hour)
            .expect("closed valid profile case has real local fields");
        Self {
            arrival_id,
            departure_id,
            events: materialize_events(timestamp, events),
            id: id.into(),
            time: DemandCalendarTime::valid(timestamp, local),
        }
    }

    /// construct one invalid Luxon observation with no fabricated local fields.
    fn invalid(
        id: impl Into<String>,
        departure_id: &'static str,
        arrival_id: &'static str,
    ) -> Self {
        Self {
            arrival_id,
            departure_id,
            events: Vec::new(),
            id: id.into(),
            time: DemandCalendarTime::invalid(f64::NAN),
        }
    }

    /// borrow this held case through the public profile boundary.
    fn input(&self) -> DemandCalendarInput<'_> {
        DemandCalendarInput {
            arrival_id: self.arrival_id,
            departure_id: self.departure_id,
            events: &self.events,
            time: self.time,
        }
    }
}

/// build owned held records with stable titles from relative source times.
fn materialize_events(timestamp: f64, events: &[RelativeEvent]) -> Vec<DemandCalendarEvent> {
    events
        .iter()
        .enumerate()
        .map(|(index, event)| DemandCalendarEvent {
            ends_at: timestamp + event.ends_delta_seconds,
            event_type: event.event_type,
            pressure: event.pressure,
            starts_at: timestamp + event.starts_delta_seconds,
            title: format!("held event {index}"),
        })
        .collect()
}

/// define one school event with a start-inclusive and end-exclusive relative window.
const fn school(
    starts_delta_seconds: f64,
    ends_delta_seconds: f64,
    pressure: f64,
) -> RelativeEvent {
    RelativeEvent {
        ends_delta_seconds,
        event_type: DemandCalendarEventType::SchoolBreak,
        pressure,
        starts_delta_seconds,
    }
}

/// define one sports event by its desired source hours-from-start value.
const fn sports(hours_from_start: f64, pressure: f64) -> RelativeEvent {
    RelativeEvent {
        ends_delta_seconds: 86_400.0,
        event_type: DemandCalendarEventType::Sports,
        pressure,
        starts_delta_seconds: -hours_from_start * 3_600.0,
    }
}

/// define one ignored event variant for event-order coverage.
const fn summer_event() -> RelativeEvent {
    RelativeEvent {
        ends_delta_seconds: 86_400.0,
        event_type: DemandCalendarEventType::SummerWeekend,
        pressure: 0.35,
        starts_delta_seconds: -86_400.0,
    }
}

/// return the complete terminal, date, boundary and numeric differential matrix.
fn profile_cases() -> Vec<ProfileCase> {
    let mut cases = vec![
        ProfileCase::invalid("invalid-nan", "1", "3"),
        ProfileCase::valid("winter-last", (2024, 1, 3, 23), "2", "6", &[]),
        ProfileCase::valid("winter-after", (2024, 1, 4, 0), "2", "6", &[]),
        ProfileCase::valid("spring-first", (2024, 4, 5, 0), "2", "6", &[]),
        ProfileCase::valid("spring-last", (2024, 4, 18, 23), "2", "6", &[]),
        ProfileCase::valid("spring-after", (2024, 4, 19, 0), "2", "6", &[]),
        ProfileCase::valid("midwinter-before", (2024, 2, 18, 23), "2", "6", &[]),
        ProfileCase::valid("midwinter-first", (2024, 2, 19, 0), "2", "6", &[]),
        ProfileCase::valid("midwinter-last", (2024, 2, 23, 23), "2", "6", &[]),
        ProfileCase::valid("midwinter-after", (2024, 2, 24, 0), "2", "6", &[]),
        ProfileCase::valid("midwinter-2025-first", (2025, 2, 17, 12), "2", "6", &[]),
        ProfileCase::valid(
            "school-start-inclusive",
            (2024, 5, 1, 12),
            "2",
            "6",
            &[school(0.0, 1.0, 0.2)],
        ),
        ProfileCase::valid(
            "school-end-exclusive",
            (2024, 5, 1, 12),
            "2",
            "6",
            &[school(-1.0, 0.0, 0.2)],
        ),
        ProfileCase::valid(
            "school-negative",
            (2024, 5, 1, 12),
            "2",
            "6",
            &[school(-1.0, 1.0, -0.2)],
        ),
        ProfileCase::valid(
            "school-positive-zero",
            (2024, 5, 1, 12),
            "2",
            "6",
            &[school(-1.0, 1.0, 0.0)],
        ),
        ProfileCase::valid(
            "school-negative-zero",
            (2024, 5, 1, 12),
            "2",
            "6",
            &[school(-1.0, 1.0, -0.0)],
        ),
        ProfileCase::valid(
            "school-nan",
            (2024, 5, 1, 12),
            "2",
            "6",
            &[school(-1.0, 1.0, f64::NAN)],
        ),
        ProfileCase::valid(
            "school-ordered-nan-fallback",
            (2024, 12, 20, 0),
            "2",
            "6",
            &[
                school(-1.0, 1.0, 0.2),
                school(-1.0, 1.0, f64::NAN),
                school(-1.0, 1.0, 0.3),
            ],
        ),
        ProfileCase::valid(
            "school-infinity",
            (2024, 5, 1, 12),
            "2",
            "6",
            &[school(-1.0, 1.0, f64::INFINITY)],
        ),
        ProfileCase::valid(
            "ignored-event-types",
            (2024, 5, 1, 12),
            "1",
            "3",
            &[summer_event(), school(2.0, 3.0, 0.3)],
        ),
        ProfileCase::valid(
            "sports-inbound-minus-four",
            (2024, 5, 1, 12),
            "3",
            "1",
            &[sports(-4.0, 0.2)],
        ),
        ProfileCase::valid(
            "sports-inbound-before",
            (2024, 5, 1, 12),
            "3",
            "1",
            &[sports(-4.000_000_001, 0.2)],
        ),
        ProfileCase::valid(
            "sports-inbound-plus-one",
            (2024, 5, 1, 12),
            "3",
            "1",
            &[sports(1.0, 0.2)],
        ),
        ProfileCase::valid(
            "sports-inbound-after",
            (2024, 5, 1, 12),
            "3",
            "1",
            &[sports(1.000_000_001, 0.2)],
        ),
        ProfileCase::valid(
            "sports-outbound-two",
            (2024, 5, 1, 12),
            "1",
            "3",
            &[sports(2.0, 0.2)],
        ),
        ProfileCase::valid(
            "sports-outbound-before",
            (2024, 5, 1, 12),
            "1",
            "3",
            &[sports(1.999_999_999, 0.2)],
        ),
        ProfileCase::valid(
            "sports-outbound-seven",
            (2024, 5, 1, 12),
            "1",
            "3",
            &[sports(7.0, 0.2)],
        ),
        ProfileCase::valid(
            "sports-outbound-after",
            (2024, 5, 1, 12),
            "1",
            "3",
            &[sports(7.000_000_001, 0.2)],
        ),
        ProfileCase::valid(
            "sports-zero-default",
            (2024, 5, 1, 12),
            "1",
            "3",
            &[sports(2.0, 0.0)],
        ),
        ProfileCase::valid(
            "sports-negative-zero-default",
            (2024, 5, 1, 12),
            "1",
            "3",
            &[sports(2.0, -0.0)],
        ),
        ProfileCase::valid(
            "sports-nan-default",
            (2024, 5, 1, 12),
            "1",
            "3",
            &[sports(2.0, f64::NAN)],
        ),
        ProfileCase::valid(
            "sports-negative",
            (2024, 5, 1, 12),
            "1",
            "3",
            &[sports(2.0, -0.2)],
        ),
        ProfileCase::valid(
            "sports-infinity",
            (2024, 5, 1, 12),
            "1",
            "3",
            &[sports(2.0, f64::INFINITY)],
        ),
        ProfileCase::valid(
            "sports-negative-infinity",
            (2024, 5, 1, 12),
            "1",
            "3",
            &[sports(2.0, f64::NEG_INFINITY)],
        ),
        ProfileCase::valid(
            "sports-ordered-sum-cap",
            (2024, 5, 1, 12),
            "1",
            "3",
            &[sports(2.0, 0.1), sports(3.0, 0.2), sports(4.0, -0.01)],
        ),
        ProfileCase::valid("summer-friday-before", (2024, 6, 7, 11), "1", "3", &[]),
        ProfileCase::valid("summer-friday-first", (2024, 6, 7, 12), "1", "3", &[]),
        ProfileCase::valid("summer-saturday-last", (2024, 6, 8, 13), "1", "3", &[]),
        ProfileCase::valid("summer-saturday-after", (2024, 6, 8, 14), "1", "3", &[]),
        ProfileCase::valid("summer-sunday-before", (2024, 6, 9, 9), "3", "1", &[]),
        ProfileCase::valid("summer-sunday-first", (2024, 6, 9, 10), "3", "1", &[]),
        ProfileCase::valid("summer-monday-last", (2024, 6, 10, 13), "3", "1", &[]),
        ProfileCase::valid("summer-monday-after", (2024, 6, 10, 14), "3", "1", &[]),
        ProfileCase::valid("summer-before-season", (2024, 5, 31, 12), "1", "3", &[]),
        ProfileCase::valid("summer-after-season", (2024, 10, 4, 12), "1", "3", &[]),
    ];
    // cover every exact gateway-set member in the outbound direction
    for gateway in ["1", "7", "8", "9", "14", "16", "17"] {
        cases.push(ProfileCase::valid(
            format!("gateway-{gateway}"),
            (2024, 6, 7, 12),
            gateway,
            "3",
            &[sports(2.0, 0.1)],
        ));
    }
    // cover every exact recreation-set member in the inbound direction
    for recreation in [
        "3", "4", "5", "10", "11", "12", "13", "15", "18", "20", "21", "22",
    ] {
        cases.push(ProfileCase::valid(
            format!("recreation-{recreation}"),
            (2024, 6, 9, 10),
            recreation,
            "1",
            &[sports(-4.0, 0.1)],
        ));
    }
    // reject nearby and coercion-prone identifiers in both directions
    for terminal in ["", "01", "2", "6", "19", "23"] {
        cases.push(ProfileCase::valid(
            format!("not-gateway-{terminal}"),
            (2024, 6, 7, 12),
            terminal,
            "3",
            &[sports(2.0, 0.1)],
        ));
        cases.push(ProfileCase::valid(
            format!("not-recreation-{terminal}"),
            (2024, 6, 9, 10),
            terminal,
            "1",
            &[sports(-4.0, 0.1)],
        ));
    }
    cases
}

/// convert one checked Gregorian UTC hour to Unix seconds without a date package.
fn unix_seconds(year: i32, month: u8, day: u8, hour: u8) -> f64 {
    (days_from_civil(year, month, day) * 86_400 + i64::from(hour) * 3_600) as f64
}

/// convert one proleptic Gregorian date to its day offset from the Unix epoch.
fn days_from_civil(year: i32, month: u8, day: u8) -> i64 {
    let adjusted_year = i64::from(year) - i64::from(month <= 2);
    let era = adjusted_year.div_euclid(400);
    let year_of_era = adjusted_year - era * 400;
    // map March through February onto the Gregorian calculation year
    let adjusted_month = i64::from(month) + if month > 2 { -3 } else { 9 };
    let day_of_year = (153 * adjusted_month + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// spell one binary64 value without decimal serialization ambiguity.
fn bits(value: f64) -> String {
    format!("{:016x}", value.to_bits())
}

/// encode one event variant for the differential transport.
const fn event_type_code(event_type: DemandCalendarEventType) -> &'static str {
    // encode only exact persisted variants admitted by the held enum
    match event_type {
        DemandCalendarEventType::SchoolBreak => "school-break",
        DemandCalendarEventType::Sports => "sports",
        DemandCalendarEventType::SummerWeekend => "summer-weekend",
    }
}

/// encode held inputs so Node evaluates the exact same binary64 observations.
fn input_protocol(cases: &[ProfileCase]) -> String {
    let mut lines = Vec::with_capacity(cases.len());
    // preserve case and event occurrence order in the wire format
    for case in cases {
        // retain explicit invalidity instead of inventing local fields
        let local = match case.time.local_calendar() {
            Some(local) => format!(
                "{},{},{},{},{}",
                local.date().year(),
                local.date().month(),
                local.date().day(),
                local.hour(),
                local.weekday(),
            ),
            None => String::from("invalid"),
        };
        let events = case
            .events
            .iter()
            .map(|event| {
                format!(
                    "{},{},{},{}",
                    event_type_code(event.event_type),
                    bits(event.ends_at),
                    bits(event.pressure),
                    bits(event.starts_at),
                )
            })
            .collect::<Vec<_>>()
            .join(";");
        lines.push(format!(
            "V\t{}\t{}\t{}\t{}\t{}\t{}",
            case.id,
            bits(case.time.epoch_seconds()),
            local,
            case.departure_id,
            case.arrival_id,
            events,
        ));
    }
    lines.join("\n")
}

/// encode every Rust result with exact binary64 payloads.
fn output_protocol(cases: &[ProfileCase]) -> String {
    let mut lines = Vec::with_capacity(cases.len());
    // calculate every profile through the public boundary in stable order
    for case in cases {
        let profile = get_demand_calendar_profile(case.input());
        lines.push(format!(
            "O\t{}\t{}\t{}\t{}\t{}",
            case.id,
            bits(profile.school_break_pressure),
            bits(profile.sports_event_pressure),
            bits(profile.summer_weekend_pressure),
            bits(profile.total_pressure),
        ));
    }
    lines.join("\n")
}

/// verify all exact terminal members and nearby strings stay uncoerced.
#[test]
fn direction_sets_are_exact_strings() {
    // every gateway member must classify outbound with one recreation member
    for gateway in ["1", "7", "8", "9", "14", "16", "17"] {
        assert_eq!(
            demand_route_direction(gateway, "3"),
            DemandRouteDirection::GatewayToRecreation
        );
    }
    // every recreation member must classify inbound with one gateway member
    for recreation in [
        "3", "4", "5", "10", "11", "12", "13", "15", "18", "20", "21", "22",
    ] {
        assert_eq!(
            demand_route_direction(recreation, "1"),
            DemandRouteDirection::RecreationToGateway
        );
    }
    // nearby values must not acquire JavaScript-style numeric coercion
    for other in ["", "01", "2", "6", "19", "23"] {
        assert_eq!(
            demand_route_direction(other, "3"),
            DemandRouteDirection::Other
        );
    }
}

/// verify shared sports travel thresholds are inclusive in both directions.
#[test]
fn sports_travel_windows_preserve_source_boundaries() {
    let start = 1_700_000_000.0;
    assert!(is_sports_travel_window(
        start - 4.0 * 3_600.0,
        "3",
        "1",
        start
    ));
    assert!(is_sports_travel_window(
        start + 1.0 * 3_600.0,
        "3",
        "1",
        start
    ));
    assert!(!is_sports_travel_window(
        start - 4.001 * 3_600.0,
        "3",
        "1",
        start
    ));
    assert!(is_sports_travel_window(
        start + 2.0 * 3_600.0,
        "1",
        "3",
        start
    ));
    assert!(is_sports_travel_window(
        start + 7.0 * 3_600.0,
        "1",
        "3",
        start
    ));
    assert!(!is_sports_travel_window(
        start + 7.001 * 3_600.0,
        "1",
        "3",
        start
    ));
    assert!(!is_sports_travel_window(f64::NAN, "1", "3", start));
}

/// verify held events own titles and expose their exact persisted variant.
#[test]
fn held_event_records_are_owned_and_reusable() {
    let event = DemandCalendarEvent {
        ends_at: 2.0,
        event_type: DemandCalendarEventType::Sports,
        pressure: 0.1,
        starts_at: 1.0,
        title: String::from("Seattle Storm"),
    };
    assert_eq!(event.title, "Seattle Storm");
    assert_eq!(event.event_type, DemandCalendarEventType::Sports);
}

/// verify invalid Luxon observations retain the source winter-string fallback.
#[test]
fn invalid_local_time_preserves_generic_school_break_quirk() {
    let profile = get_demand_calendar_profile(DemandCalendarInput {
        arrival_id: "3",
        departure_id: "1",
        events: &[],
        time: DemandCalendarTime::invalid(f64::NAN),
    });
    assert_eq!(profile.school_break_pressure.to_bits(), 0.08_f64.to_bits());
    assert_eq!(profile.sports_event_pressure.to_bits(), 0.0_f64.to_bits());
    assert_eq!(profile.summer_weekend_pressure.to_bits(), 0.0_f64.to_bits());
    assert_eq!(profile.total_pressure.to_bits(), 0.08_f64.to_bits());
}

/// verify and optionally emit the complete actual-source differential matrix.
#[test]
fn closed_typescript_oracle_vectors() {
    let cases = profile_cases();
    assert_eq!(cases.len(), 76);
    let inputs = input_protocol(&cases);
    let outputs = output_protocol(&cases);
    assert_eq!(inputs.lines().count(), cases.len());
    assert_eq!(outputs.lines().count(), cases.len());
    // emit only for the isolated differential checker
    if std::env::var_os("FORECAST_SOURCE_DEMAND_CALENDAR_EMIT_ORACLE").is_some() {
        println!("forecast source demand calendar vectors begin");
        println!("{inputs}");
        println!("forecast source demand calendar vectors end");
        println!("forecast source demand calendar oracle begin");
        println!("{outputs}");
        println!("forecast source demand calendar oracle end");
    }
}
