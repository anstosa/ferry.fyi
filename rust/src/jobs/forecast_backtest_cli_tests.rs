//! verify source CLI and read intent without loading runtime modules

use super::*;

const NODE_SOURCE: &str = include_str!("../../../server/scripts/backtestForecasts.ts");

#[derive(Clone, Debug, Eq, PartialEq)]
struct Instant {
    day: i32,
    year: i32,
}

#[derive(Default)]
struct Calendar {
    calls: Vec<String>,
}

impl Calendar {
    /// preserve a deterministic synthetic epoch for query-shape assertions
    fn instant(year: i32, day: i32) -> Instant {
        Instant { day, year }
    }
}

impl BacktestCliCalendar for Calendar {
    type Error = String;
    type Instant = Instant;

    /// record default-year construction
    fn year_start(&mut self, year: f64) -> Result<Self::Instant, Self::Error> {
        self.calls.push(format!("year:{year}"));
        // reject values a real Luxon DateTime cannot expose as a valid year
        if !year.is_finite() || year.fract() != 0.0 {
            return Err("invalid year".into());
        }
        Ok(Self::instant(year as i32, 1))
    }

    /// parse the focused canonical date fixtures
    fn parse_iso_day_start(
        &mut self,
        value: &str,
    ) -> Result<Self::Instant, BacktestCliDateParseError<Self::Error>> {
        self.calls.push(format!("parse:{value}"));
        match value {
            "2026-06-10" => Ok(Self::instant(2026, 161)),
            "2026-06-12" => Ok(Self::instant(2026, 163)),
            "evidence-gap" => Err(BacktestCliDateParseError::Calendar(
                "calendar evidence unavailable".into(),
            )),
            _ => Err(BacktestCliDateParseError::InvalidDate),
        }
    }

    /// shift synthetic local years without changing ordinal position
    fn shift_local_years(
        &mut self,
        instant: &Self::Instant,
        years: i32,
    ) -> Result<Self::Instant, Self::Error> {
        self.calls.push(format!("years:{years}"));
        Ok(Self::instant(instant.year + years, instant.day))
    }

    /// shift synthetic local days within the focused fixtures
    fn shift_local_days(
        &mut self,
        instant: &Self::Instant,
        days: i32,
    ) -> Result<Self::Instant, Self::Error> {
        self.calls.push(format!("days:{days}"));
        Ok(Self::instant(instant.year, instant.day + days))
    }

    /// return the synthetic civil year
    fn year(&self, instant: &Self::Instant) -> i32 {
        instant.year
    }

    /// map synthetic civil coordinates into stable query seconds
    fn epoch_seconds(&self, instant: &Self::Instant) -> f64 {
        f64::from(instant.year * 1_000 + instant.day)
    }

    /// compare synthetic local instants chronologically
    fn compare(&self, left: &Self::Instant, right: &Self::Instant) -> Ordering {
        (left.year, left.day).cmp(&(right.year, right.day))
    }
}

/// convert literals into owned CLI values
fn args(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_owned()).collect()
}

/// prove help returns before calendar parsing and ignores malformed trailing controls
#[test]
fn help_precedes_all_runtime_setup() {
    let mut calendar = Calendar::default();
    let result = plan_backtest_cli(
        &args(&["--lead-minutes", "-1", "--help", "--year", "nope"]),
        &mut calendar,
    );

    assert_eq!(result, Ok(BacktestCliPlan::Help(BACKTEST_HELP)));
    assert!(calendar.calls.is_empty());
}

/// prove defaults and all five read scopes preserve source boundaries
#[test]
fn defaults_build_exact_read_plan() {
    let mut calendar = Calendar::default();
    let BacktestCliPlan::Run(options) =
        plan_backtest_cli(&[], &mut calendar).expect("default options")
    else {
        panic!("default invocation runs")
    };
    assert_eq!(options.lead_minutes, 30.0);
    assert_eq!(options.limit, None);
    assert_eq!(options.max_candidates, 5.0);
    assert_eq!(options.pair, None);
    assert_eq!(options.from, Calendar::instant(2025, 1));
    assert_eq!(options.to, Calendar::instant(2026, 1));

    let reads = build_backtest_read_plan(&options, &mut calendar).expect("read plan");
    assert_eq!(reads.targets.attributes, BACKTEST_CROSSING_ATTRIBUTES);
    assert_eq!(reads.targets.departure_time_gte, 2_025_001.0);
    assert_eq!(reads.targets.departure_time_lt, 2_026_001.0);
    assert_eq!(reads.targets.total_capacity_gt, 0.0);
    assert!(!reads.targets.is_cancelled);
    assert!(reads.targets.raw);
    assert!(reads.targets.order_departure_time_ascending);
    assert_eq!(reads.history.departure_time_gte, 2_023_001.0);
    assert_eq!(reads.history.departure_time_lt, 2_026_001.0);
    assert_eq!(reads.demand_events.starts_at_gte, 2_023_001.0);
    assert_eq!(reads.demand_events.starts_at_lte, 2_026_002.0);
    assert_eq!(reads.holiday_years, [2023, 2024, 2025, 2026]);
    assert_eq!(reads.calibrations, None);
}

/// prove first occurrence, string truthiness, pair splitting and conditional calibration
#[test]
fn explicit_options_preserve_javascript_argument_semantics() {
    let mut calendar = Calendar::default();
    let arguments = args(&[
        "--year",
        "2024",
        "--year",
        "2030",
        "--from",
        "2026-06-10",
        "--to",
        "2026-06-12",
        "--lead-minutes",
        "0x20",
        "--limit",
        "0",
        "--max-candidates",
        "",
        "--pair",
        "5-14-extra",
        "--compare-demand-shock",
        "--persist-calibration",
        "--use-calibration",
        "--json",
        "--assert",
    ]);
    let BacktestCliPlan::Run(options) =
        plan_backtest_cli(&arguments, &mut calendar).expect("explicit options")
    else {
        panic!("explicit invocation runs")
    };

    assert_eq!(options.lead_minutes, 32.0);
    assert_eq!(options.limit, Some(0.0));
    assert_eq!(options.max_candidates, 5.0);
    assert!(options.assert_thresholds);
    assert!(options.compare_demand_shock);
    assert!(options.json);
    assert!(options.persist_calibration);
    let reads = build_backtest_read_plan(&options, &mut calendar).expect("explicit reads");
    assert_eq!(
        reads.targets.pair,
        Some(BacktestPairFilter {
            arrival_id: Some("14".into()),
            departure_id: "5".into(),
        })
    );
    assert_eq!(reads.holiday_years, [2024, 2025, 2026]);
    assert_eq!(
        reads.calibrations,
        Some(BacktestCalibrationRead {
            raw: true,
            year_lte: 2026,
        })
    );
}

/// prove empty pair and missing arrival retain the distinct source outcomes
#[test]
fn pair_filter_preserves_truthiness_and_undefined_arrival() {
    let mut calendar = Calendar::default();
    let empty =
        parse_backtest_options(&args(&["--pair", ""]), &mut calendar).expect("empty pair option");
    let empty_reads = build_backtest_read_plan(&empty, &mut calendar).expect("empty pair reads");
    assert_eq!(empty.pair.as_deref(), Some(""));
    assert_eq!(empty_reads.targets.pair, None);

    let mut calendar = Calendar::default();
    let missing = parse_backtest_options(&args(&["--pair", "5"]), &mut calendar)
        .expect("single segment pair");
    let missing_reads =
        build_backtest_read_plan(&missing, &mut calendar).expect("single segment reads");
    assert_eq!(
        missing_reads.targets.pair,
        Some(BacktestPairFilter {
            arrival_id: None,
            departure_id: "5".into(),
        })
    );
}

/// prove malformed dates and leads fail before any read intent exists
#[test]
fn malformed_inputs_fail_closed() {
    let mut calendar = Calendar::default();
    assert_eq!(
        parse_backtest_options(&args(&["--from", "bad"]), &mut calendar),
        Err(BacktestCliError::InvalidDate {
            value: "bad".into(),
        })
    );
    let invalid = BacktestCliError::<String>::InvalidDate {
        value: "bad".into(),
    };
    assert_eq!(
        invalid.source_diagnostic().as_deref(),
        Some("Invalid date: bad")
    );
    let mut calendar = Calendar::default();
    let negative = parse_backtest_options(&args(&["--lead-minutes", "-1"]), &mut calendar)
        .expect_err("negative lead");
    assert_eq!(
        negative,
        BacktestCliError::InvalidLeadMinutes { value: "-1".into() }
    );
    assert_eq!(
        negative.source_diagnostic().as_deref(),
        Some("Invalid lead minutes: -1")
    );
    let mut calendar = Calendar::default();
    assert_eq!(
        parse_backtest_options(&args(&["--lead-minutes", "invalid"]), &mut calendar),
        Err(BacktestCliError::InvalidLeadMinutes {
            value: "invalid".into(),
        })
    );
    let mut calendar = Calendar::default();
    let evidence = parse_backtest_options(&args(&["--from", "evidence-gap"]), &mut calendar)
        .expect_err("calendar evidence hold");
    assert_eq!(
        evidence,
        BacktestCliError::DateCalendar {
            source: "calendar evidence unavailable".into(),
            value: "evidence-gap".into(),
        }
    );
    assert_eq!(evidence.source_diagnostic(), None);
}

/// pin the local source expressions represented by this pure boundary
#[test]
fn metadata_matches_current_typescript_source() {
    // pin each represented source predicate independently
    for fragment in [
        "if (process.argv.includes(\"--help\") || process.argv.includes(\"-h\"))",
        "const year = Number(getArgValue(args, \"--year\") ?? DEFAULT_YEAR);",
        "limit: options.limit ?? undefined",
        "order: [[\"departureTime\", \"ASC\"]]",
        "isCancelled: false",
        "totalCapacity: { [Op.gt]: 0 }",
        "[Op.gte]: options.from.minus({ years: HISTORY_YEARS }).toSeconds()",
        "[Op.lte]: options.to.plus({ days: 1 }).toSeconds()",
        "where: { year: { [Op.lte]: options.from.year } }",
    ] {
        assert!(
            NODE_SOURCE.contains(fragment),
            "missing source fragment: {fragment}"
        );
    }
    assert_eq!(BACKTEST_CROSSING_ATTRIBUTES.len(), 10);
    assert!(NODE_SOURCE.contains("Usage: yarn forecast:backtest [--year 2025]"));
    assert!(
        NODE_SOURCE.contains("Weather and tide presentation are intentionally outside this mode.")
    );
}
