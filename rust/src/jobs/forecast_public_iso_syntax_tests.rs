use super::*;

/// Read the date tuple without depending on its private storage order.
fn date(value: PublicForecastIso<'_>) -> Option<(i32, u8, u8)> {
    value
        .date
        .map(|value| (value.year(), value.month(), value.day()))
}

#[test]
fn calendar_grammar_preserves_luxon_defaults_and_precedence() {
    let year = parse_public_forecast_iso("1234").expect("four digits are a year before a time");
    assert_eq!(date(year), Some((1234, 1, 1)));
    assert!(parse_public_forecast_iso("123456").is_none());
    let compact_time =
        parse_public_forecast_iso("123456.789123").expect("fraction disambiguates a time");
    assert_eq!(date(compact_time), None);
    assert_eq!(
        (
            compact_time.hour,
            compact_time.minute,
            compact_time.second,
            compact_time.millisecond,
        ),
        (12, 34, 56, 789),
    );
    assert_eq!(
        date(parse_public_forecast_iso("+012345-0607").expect("mixed separators remain valid")),
        Some((12_345, 6, 7)),
    );
    assert!(parse_public_forecast_iso("2023-02-29").is_none());
}

#[test]
fn week_and_ordinal_coordinates_convert_to_gregorian_dates() {
    assert_eq!(
        date(parse_public_forecast_iso("2020-W53-7").expect("valid ISO week")),
        Some((2021, 1, 3)),
    );
    assert!(parse_public_forecast_iso("2021-W53-1").is_none());
    assert_eq!(
        date(parse_public_forecast_iso("0000-W00-0T24:00").expect("falsy week fields")),
        None,
    );
    assert_eq!(
        date(parse_public_forecast_iso("2024-060").expect("leap ordinal")),
        Some((2024, 2, 29)),
    );
    assert!(parse_public_forecast_iso("2023-366").is_none());
}

#[test]
fn time_and_zone_grammar_matches_installed_extractor_order() {
    let end = parse_public_forecast_iso("24:00").expect("Luxon admits exact end of day");
    assert_eq!((end.hour, end.minute, end.second), (24, 0, 0));
    assert!(parse_public_forecast_iso("24:00:00.001").is_none());
    assert_eq!(
        parse_public_forecast_iso("12:34:56.000999999999999999999999999999")
            .expect("binary-rounded fraction")
            .millisecond,
        1,
    );
    assert!(parse_public_forecast_iso("12:34:56.999999999999999999999999999999").is_none());
    assert!(parse_public_forecast_iso("T12").is_none());
    assert_eq!(
        parse_public_forecast_iso("12+99:99")
            .expect("Luxon does not range-check fixed offsets")
            .zone,
        PublicForecastIsoZone::FixedMinutes(6_039),
    );
    assert_eq!(
        parse_public_forecast_iso("2024T12+02:00[America/Los_Angeles]")
            .expect("later named zone overrides the fixed offset")
            .zone,
        PublicForecastIsoZone::Named("America/Los_Angeles"),
    );
    assert!(parse_public_forecast_iso("12[America/Los Angeles]").is_none());
}

#[test]
fn unix_day_matches_known_gregorian_boundaries() {
    let epoch = ForecastLocalDate::new(1970, 1, 1).expect("epoch date");
    let leap = ForecastLocalDate::new(2024, 2, 29).expect("leap date");
    assert_eq!(public_iso_unix_day(epoch), 0);
    assert_eq!(public_iso_unix_day(leap), 19_782);
}
