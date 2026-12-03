//! preserve direct forecast-backtest CLI and source read intent without performing effects

use std::cmp::Ordering;

pub const DEFAULT_BACKTEST_YEAR: f64 = 2025.0;
pub const DEFAULT_BACKTEST_MAX_CANDIDATES: f64 = 5.0;
pub const DEFAULT_BACKTEST_LEAD_MINUTES: f64 = 30.0;
pub const BACKTEST_HISTORY_YEARS: u32 = 2;
pub const BACKTEST_HELP: &str = "Usage: yarn forecast:backtest [--year 2025] [--from YYYY-MM-DD] [--to YYYY-MM-DD] [--pair departure-arrival] [--lead-minutes N] [--compare-demand-shock] [--limit N] [--max-candidates N] [--json] [--assert] [--persist-calibration] [--use-calibration]\n\nRuns a leak-free historical/calendar forecast estimator against confirmed DB crossings. --compare-demand-shock evaluates the bounded candidate from identical base samples plus full direction history. Weather and tide presentation are intentionally outside this mode.";

pub const BACKTEST_CROSSING_ATTRIBUTES: [&str; 10] = [
    "id",
    "arrivalId",
    "departureDelta",
    "departureId",
    "departureTime",
    "driveUpCapacity",
    "hasReservations",
    "isCancelled",
    "reservableCapacity",
    "totalCapacity",
];

/// project only the Pacific calendar operations owned by Luxon in the source script
pub trait BacktestCliCalendar {
    type Error;
    type Instant: Clone;

    /// create January first for the exact JavaScript-number year
    fn year_start(&mut self, year: f64) -> Result<Self::Instant, Self::Error>;

    /// parse one source ISO value in America/Los_Angeles and select its day start
    fn parse_iso_day_start(
        &mut self,
        value: &str,
    ) -> Result<Self::Instant, BacktestCliDateParseError<Self::Error>>;

    /// shift one local instant by whole calendar years
    fn shift_local_years(
        &mut self,
        instant: &Self::Instant,
        years: i32,
    ) -> Result<Self::Instant, Self::Error>;

    /// shift one local instant by whole calendar days
    fn shift_local_days(
        &mut self,
        instant: &Self::Instant,
        days: i32,
    ) -> Result<Self::Instant, Self::Error>;

    /// expose the source DateTime year field
    fn year(&self, instant: &Self::Instant) -> i32;

    /// expose source DateTime epoch seconds for database predicates
    fn epoch_seconds(&self, instant: &Self::Instant) -> f64;

    /// compare two valid source DateTimes
    fn compare(&self, left: &Self::Instant, right: &Self::Instant) -> Ordering;
}

/// distinguish invalid source text from unavailable calendar evidence
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BacktestCliDateParseError<E> {
    Calendar(E),
    InvalidDate,
}

/// preserve parse failures without manufacturing a host calendar fallback
#[derive(Debug, PartialEq)]
pub enum BacktestCliError<E> {
    Calendar(E),
    DateCalendar { source: E, value: String },
    InvalidDate { value: String },
    InvalidLeadMinutes { value: String },
    Number(js_string_number::Error),
    HolidayRangeDidNotAdvance,
}

impl<E> BacktestCliError<E> {
    /// render only diagnostics whose source operand and failure are both proven
    pub fn source_diagnostic(&self) -> Option<String> {
        match self {
            Self::InvalidDate { value } => Some(format!("Invalid date: {value}")),
            Self::InvalidLeadMinutes { value } => Some(format!("Invalid lead minutes: {value}")),
            Self::Calendar(_)
            | Self::DateCalendar { .. }
            | Self::Number(_)
            | Self::HolidayRangeDidNotAdvance => None,
        }
    }
}

/// retain the exact direct-script options after source parsing
#[derive(Clone, Debug, PartialEq)]
pub struct BacktestCliOptions<I> {
    pub assert_thresholds: bool,
    pub compare_demand_shock: bool,
    pub from: I,
    pub json: bool,
    pub lead_minutes: f64,
    pub limit: Option<f64>,
    pub max_candidates: f64,
    pub pair: Option<String>,
    pub persist_calibration: bool,
    pub to: I,
    pub use_calibration: bool,
}

/// stop at help or carry the effect-free parsed options forward
#[derive(Clone, Debug, PartialEq)]
pub enum BacktestCliPlan<I> {
    Help(&'static str),
    Run(BacktestCliOptions<I>),
}

/// preserve a source route filter including an undefined arrival segment
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BacktestPairFilter {
    pub arrival_id: Option<String>,
    pub departure_id: String,
}

/// preserve one ordered raw crossing query intent
#[derive(Clone, Debug, PartialEq)]
pub struct BacktestCrossingRead {
    pub attributes: [&'static str; 10],
    pub departure_time_gte: f64,
    pub departure_time_lt: f64,
    pub is_cancelled: bool,
    pub limit: Option<f64>,
    pub order_departure_time_ascending: bool,
    pub pair: Option<BacktestPairFilter>,
    pub raw: bool,
    pub total_capacity_gt: f64,
}

/// preserve the inclusive demand-event read window
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BacktestDemandEventRead {
    pub raw: bool,
    pub starts_at_gte: f64,
    pub starts_at_lte: f64,
}

/// preserve the conditional calibration read
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BacktestCalibrationRead {
    pub raw: bool,
    pub year_lte: i32,
}

/// retain all five concurrent source reads without executing any of them
#[derive(Clone, Debug, PartialEq)]
pub struct BacktestReadPlan {
    pub calibrations: Option<BacktestCalibrationRead>,
    pub demand_events: BacktestDemandEventRead,
    pub history: BacktestCrossingRead,
    pub holiday_years: Vec<i32>,
    pub targets: BacktestCrossingRead,
}

/// short-circuit help before consulting calendar or number owners
pub fn plan_backtest_cli<C: BacktestCliCalendar>(
    args: &[String],
    calendar: &mut C,
) -> Result<BacktestCliPlan<C::Instant>, BacktestCliError<C::Error>> {
    // help precedes all runtime setup
    if has_flag(args, "--help") || has_flag(args, "-h") {
        return Ok(BacktestCliPlan::Help(BACKTEST_HELP));
    }
    parse_backtest_options(args, calendar).map(BacktestCliPlan::Run)
}

/// parse the canonical first-occurrence CLI values without starting runtime effects
pub fn parse_backtest_options<C: BacktestCliCalendar>(
    args: &[String],
    calendar: &mut C,
) -> Result<BacktestCliOptions<C::Instant>, BacktestCliError<C::Error>> {
    let year = javascript_number(get_arg_value(args, "--year").unwrap_or("2025"))?;
    let default_from = calendar
        .year_start(year)
        .map_err(BacktestCliError::Calendar)?;
    let default_to = calendar
        .shift_local_years(&default_from, 1)
        .map_err(BacktestCliError::Calendar)?;
    let from = parse_optional_date(args, "--from", default_from, calendar)?;
    let lead_value = get_arg_value(args, "--lead-minutes");
    let lead_minutes = lead_value.map_or(Ok(DEFAULT_BACKTEST_LEAD_MINUTES), javascript_number)?;
    // reject the same lead values as the shared source helper
    if !lead_minutes.is_finite() || lead_minutes < 0.0 {
        return Err(BacktestCliError::InvalidLeadMinutes {
            value: lead_value.unwrap_or("30").to_owned(),
        });
    }
    let limit = truthy_arg(args, "--limit")
        .map(javascript_number)
        .transpose()?;
    let max_candidates = truthy_arg(args, "--max-candidates")
        .map(javascript_number)
        .transpose()?
        .unwrap_or(DEFAULT_BACKTEST_MAX_CANDIDATES);
    let to = parse_optional_inclusive_to(args, default_to, calendar)?;
    Ok(BacktestCliOptions {
        assert_thresholds: has_flag(args, "--assert"),
        compare_demand_shock: has_flag(args, "--compare-demand-shock"),
        from,
        json: has_flag(args, "--json"),
        lead_minutes,
        limit,
        max_candidates,
        pair: get_arg_value(args, "--pair").map(str::to_owned),
        persist_calibration: has_flag(args, "--persist-calibration"),
        to,
        use_calibration: has_flag(args, "--use-calibration"),
    })
}

/// derive the source query shapes and holiday year scope without database access
pub fn build_backtest_read_plan<C: BacktestCliCalendar>(
    options: &BacktestCliOptions<C::Instant>,
    calendar: &mut C,
) -> Result<BacktestReadPlan, BacktestCliError<C::Error>> {
    let history_from = calendar
        .shift_local_years(&options.from, -(BACKTEST_HISTORY_YEARS as i32))
        .map_err(BacktestCliError::Calendar)?;
    let demand_to = calendar
        .shift_local_days(&options.to, 1)
        .map_err(BacktestCliError::Calendar)?;
    let holiday_years = collect_holiday_years(&history_from, &options.to, calendar)?;
    let from_seconds = calendar.epoch_seconds(&options.from);
    let to_seconds = calendar.epoch_seconds(&options.to);
    let history_from_seconds = calendar.epoch_seconds(&history_from);
    let pair = options.pair.as_deref().filter(|value| !value.is_empty());
    Ok(BacktestReadPlan {
        calibrations: options.use_calibration.then(|| BacktestCalibrationRead {
            raw: true,
            year_lte: calendar.year(&options.from),
        }),
        demand_events: BacktestDemandEventRead {
            raw: true,
            starts_at_gte: history_from_seconds,
            starts_at_lte: calendar.epoch_seconds(&demand_to),
        },
        history: crossing_read(history_from_seconds, to_seconds, None, None),
        holiday_years,
        targets: crossing_read(
            from_seconds,
            to_seconds,
            options.limit,
            pair.map(split_pair_filter),
        ),
    })
}

/// return the first source argument occurrence and its following value
fn get_arg_value<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    let index = args.iter().position(|value| value == name)?;
    args.get(index + 1).map(String::as_str)
}

/// preserve JavaScript string truthiness for optional numeric arguments
fn truthy_arg<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    get_arg_value(args, name).filter(|value| !value.is_empty())
}

/// test exact flag membership like Array.includes
fn has_flag(args: &[String], name: &str) -> bool {
    args.iter().any(|value| value == name)
}

/// project one optional truthy ISO value or retain its default
fn parse_optional_date<C: BacktestCliCalendar>(
    args: &[String],
    name: &str,
    default: C::Instant,
    calendar: &mut C,
) -> Result<C::Instant, BacktestCliError<C::Error>> {
    let Some(value) = truthy_arg(args, name) else {
        return Ok(default);
    };
    calendar
        .parse_iso_day_start(value)
        .map_err(|error| match error {
            BacktestCliDateParseError::InvalidDate => BacktestCliError::InvalidDate {
                value: value.to_owned(),
            },
            BacktestCliDateParseError::Calendar(source) => BacktestCliError::DateCalendar {
                source,
                value: value.to_owned(),
            },
        })
}

/// make only an explicit inclusive to-date exclusive by adding one local day
fn parse_optional_inclusive_to<C: BacktestCliCalendar>(
    args: &[String],
    default: C::Instant,
    calendar: &mut C,
) -> Result<C::Instant, BacktestCliError<C::Error>> {
    let Some(value) = truthy_arg(args, "--to") else {
        return Ok(default);
    };
    let parsed = calendar
        .parse_iso_day_start(value)
        .map_err(|error| match error {
            BacktestCliDateParseError::InvalidDate => BacktestCliError::InvalidDate {
                value: value.to_owned(),
            },
            BacktestCliDateParseError::Calendar(source) => BacktestCliError::DateCalendar {
                source,
                value: value.to_owned(),
            },
        })?;
    calendar
        .shift_local_days(&parsed, 1)
        .map_err(BacktestCliError::Calendar)
}

/// use the accepted ECMAScript Number owner without an artificial byte cap
fn javascript_number<E>(value: &str) -> Result<f64, BacktestCliError<E>> {
    js_string_number::coerce(value, value.len()).map_err(BacktestCliError::Number)
}

/// preserve String.split first and second segments including undefined arrival
fn split_pair_filter(value: &str) -> BacktestPairFilter {
    let mut segments = value.split('-');
    BacktestPairFilter {
        departure_id: segments.next().unwrap_or_default().to_owned(),
        arrival_id: segments.next().map(str::to_owned),
    }
}

/// build one canonical confirmed-crossing read shape
fn crossing_read(
    departure_time_gte: f64,
    departure_time_lt: f64,
    limit: Option<f64>,
    pair: Option<BacktestPairFilter>,
) -> BacktestCrossingRead {
    BacktestCrossingRead {
        attributes: BACKTEST_CROSSING_ATTRIBUTES,
        departure_time_gte,
        departure_time_lt,
        is_cancelled: false,
        limit,
        order_departure_time_ascending: true,
        pair,
        raw: true,
        total_capacity_gt: 0.0,
    }
}

/// collect insertion-order holiday years across the inclusive source range
fn collect_holiday_years<C: BacktestCliCalendar>(
    from: &C::Instant,
    to: &C::Instant,
    calendar: &mut C,
) -> Result<Vec<i32>, BacktestCliError<C::Error>> {
    let mut years = Vec::new();
    let mut cursor = from.clone();
    // preserve the inclusive source loop
    while calendar.compare(&cursor, to) != Ordering::Greater {
        let year = calendar.year(&cursor);
        // preserve Set insertion semantics
        if !years.contains(&year) {
            years.push(year);
        }
        let next = calendar
            .shift_local_years(&cursor, 1)
            .map_err(BacktestCliError::Calendar)?;
        // reject a corrupt calendar port instead of hanging
        if calendar.compare(&next, &cursor) != Ordering::Greater {
            return Err(BacktestCliError::HolidayRangeDidNotAdvance);
        }
        cursor = next;
    }
    Ok(years)
}

#[cfg(test)]
#[path = "forecast_backtest_cli_tests.rs"]
mod tests;
