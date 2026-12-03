use super::*;

/// shorten owned fixture strings
fn text(value: &str) -> ForecastHolidayJsonValue {
    ForecastHolidayJsonValue::String(value.to_owned())
}

/// construct one decoded array
fn array(values: Vec<ForecastHolidayJsonValue>) -> ForecastHolidayJsonValue {
    ForecastHolidayJsonValue::Array(values)
}

/// construct one decoded object while preserving duplicate keys
fn object(values: Vec<(&str, ForecastHolidayJsonValue)>) -> ForecastHolidayJsonValue {
    ForecastHolidayJsonValue::Object(
        values
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value))
            .collect(),
    )
}

/// construct the common provider entry fields
fn holiday(
    types: ForecastHolidayJsonValue,
    global: ForecastHolidayJsonValue,
    counties: ForecastHolidayJsonValue,
    date: ForecastHolidayJsonValue,
    name: ForecastHolidayJsonValue,
) -> ForecastHolidayJsonValue {
    object(vec![
        ("types", types),
        ("global", global),
        ("counties", counties),
        ("date", date),
        ("name", name),
    ])
}

/// render the lookup-equivalent date protocol
fn date_text(date: ForecastLocalDate) -> String {
    format!("{:04}-{:02}-{:02}", date.year(), date.month(), date.day())
}

/// render one exact source result or catch message
fn protocol(
    result: Result<BTreeSet<ForecastLocalDate>, ForecastHolidayProviderResponseError>,
) -> String {
    match result {
        Ok(dates) => format!(
            "ok;{}",
            dates
                .into_iter()
                .map(date_text)
                .collect::<Vec<_>>()
                .join(",")
        ),
        Err(error) => format!("error;{}", error.source_message()),
    }
}

/// compare valid, malformed, foreign-year and invalid-year source behavior
#[test]
fn provider_response_differential() {
    use ForecastHolidayJsonValue::{Bool, Null, Number};
    let public = || array(vec![text("Public")]);
    let cases = vec![
        (
            "federal-alias",
            ForecastHolidayYear::Calendar(2022),
            array(vec![
                holiday(
                    public(),
                    Bool(true),
                    Null,
                    text("2021-12-31"),
                    text("New Year's Day (observed)"),
                ),
                holiday(
                    public(),
                    Bool(true),
                    Null,
                    text("2022-07-04"),
                    text("Christmas and Independence Day"),
                ),
            ]),
        ),
        (
            "washington-string-includes",
            ForecastHolidayYear::Calendar(2026),
            array(vec![holiday(
                text("NonPublicSuffix"),
                Bool(false),
                text("prefix US-WA suffix"),
                text("2026-02-03"),
                Bool(false),
            )]),
        ),
        (
            "excluded-short-circuit",
            ForecastHolidayYear::Calendar(2026),
            array(vec![
                holiday(
                    array(vec![text("Bank")]),
                    Bool(false),
                    object(Vec::new()),
                    text("2026-01-02"),
                    object(Vec::new()),
                ),
                holiday(
                    public(),
                    Bool(false),
                    array(vec![text("US-OR")]),
                    text("2026-01-03"),
                    text(""),
                ),
            ]),
        ),
        (
            "truthy-global",
            ForecastHolidayYear::Calendar(2026),
            array(vec![holiday(
                public(),
                array(Vec::new()),
                Number(4.0),
                text("2026-03-04"),
                array(Vec::new()),
            )]),
        ),
        (
            "unreachable-dates",
            ForecastHolidayYear::Calendar(2026),
            array(vec![
                holiday(public(), Bool(true), Null, text("2025-12-31"), text("")),
                holiday(public(), Bool(true), Null, text("2026-2-03"), text("")),
                holiday(public(), Bool(true), Null, Number(3.0), text("")),
                holiday(public(), Bool(true), Null, text("2026-02-30"), text("")),
                holiday(
                    public(),
                    Bool(true),
                    Null,
                    text("2026-02-03T00:00:00"),
                    text(""),
                ),
            ]),
        ),
        (
            "name-array",
            ForecastHolidayYear::Calendar(2026),
            array(vec![holiday(
                public(),
                Bool(true),
                Null,
                text("2025-11-10"),
                array(vec![text("Veterans Day")]),
            )]),
        ),
        (
            "empty",
            ForecastHolidayYear::Calendar(2026),
            array(Vec::new()),
        ),
        (
            "invalid-year-no-alias",
            ForecastHolidayYear::Invalid,
            array(vec![holiday(
                public(),
                Bool(true),
                Null,
                text("2026-01-01"),
                text(""),
            )]),
        ),
        (
            "invalid-year-alias",
            ForecastHolidayYear::Invalid,
            array(vec![holiday(
                public(),
                Bool(true),
                Null,
                text("2026-12-25"),
                text("Christmas"),
            )]),
        ),
        (
            "invalid-list",
            ForecastHolidayYear::Calendar(2026),
            object(Vec::new()),
        ),
        (
            "null-entry",
            ForecastHolidayYear::Calendar(2026),
            array(vec![Null]),
        ),
        (
            "missing-types",
            ForecastHolidayYear::Calendar(2026),
            array(vec![object(Vec::new())]),
        ),
        (
            "null-types",
            ForecastHolidayYear::Calendar(2026),
            array(vec![object(vec![("types", Null)])]),
        ),
        (
            "numeric-types",
            ForecastHolidayYear::Calendar(2026),
            array(vec![object(vec![("types", Number(4.0))])]),
        ),
        (
            "bad-counties",
            ForecastHolidayYear::Calendar(2026),
            array(vec![holiday(
                public(),
                Bool(false),
                Number(4.0),
                text("2026-01-01"),
                text(""),
            )]),
        ),
        (
            "bad-name",
            ForecastHolidayYear::Calendar(2026),
            array(vec![holiday(
                public(),
                Bool(true),
                Null,
                text("2026-01-01"),
                object(Vec::new()),
            )]),
        ),
        (
            "filter-precedence",
            ForecastHolidayYear::Calendar(2026),
            array(vec![
                holiday(
                    public(),
                    Bool(true),
                    Null,
                    text("2026-01-01"),
                    object(Vec::new()),
                ),
                object(vec![("types", Number(4.0))]),
            ]),
        ),
    ];
    println!("forecast holiday provider response oracle begin");
    // preserve fixture order for byte-exact comparison
    for (name, year, payload) in cases {
        println!(
            "{name};{}",
            protocol(normalize_forecast_holiday_provider_response(year, payload))
        );
    }
    println!("forecast holiday provider response oracle end");
}

/// prove duplicate decoded keys use the final JSON object value
#[test]
fn duplicate_object_keys_use_last_value() {
    let payload = array(vec![object(vec![
        ("types", ForecastHolidayJsonValue::Number(4.0)),
        ("types", array(vec![text("Public")])),
        ("global", ForecastHolidayJsonValue::Bool(true)),
        ("date", text("2026-01-01")),
        ("date", text("2026-01-02")),
        ("name", text("")),
    ])]);
    let dates =
        normalize_forecast_holiday_provider_response(ForecastHolidayYear::Calendar(2026), payload)
            .unwrap();
    assert_eq!(dates, [ForecastLocalDate::new(2026, 1, 2).unwrap()].into());
}

/// prove source filter errors precede earlier flat-map errors
#[test]
fn filter_failure_precedes_name_failure() {
    let payload = array(vec![
        object(vec![
            ("types", array(vec![text("Public")])),
            ("global", ForecastHolidayJsonValue::Bool(true)),
            ("date", text("2026-01-01")),
            ("name", object(Vec::new())),
        ]),
        object(vec![("types", ForecastHolidayJsonValue::Number(4.0))]),
    ]);
    let error =
        normalize_forecast_holiday_provider_response(ForecastHolidayYear::Calendar(2026), payload)
            .unwrap_err();
    assert_eq!(
        error,
        ForecastHolidayProviderResponseError::InvalidHolidayEntry {
            index: 1,
            field: ForecastHolidayProviderField::Types,
            fault: ForecastHolidayProviderFault::TypesNotIncludes,
        }
    );
    assert_eq!(
        error.warning_message(),
        "Unable to fetch Washington holidays"
    );
    assert_eq!(
        error.source_message(),
        "holiday.types.includes is not a function"
    );
}
