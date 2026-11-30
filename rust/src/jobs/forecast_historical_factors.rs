//! exact historical forecast explanations over final numeric calibration

use crate::{
    contract::{ForecastFactor, ForecastFactorImpact, ForecastFullRisk, ForecastRouteClass},
    jobs::forecast_historical_numeric_pipeline::ForecastHistoricalNumericEstimate,
};

const HISTORY_YEAR_SECONDS: i64 = 31_557_600;
const MAX_SAFE_INTEGER: u64 = (1_u64 << 53) - 1;

/// Seal an actual nonnegative integer count representable exactly by JavaScript.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ForecastHistoricalCount(u64);

impl ForecastHistoricalCount {
    /// Admit one actual count without accepting non-number runtime shapes.
    pub const fn new(value: u64) -> Option<Self> {
        // database and array counts cannot exceed JavaScript's exact integer domain
        if value <= MAX_SAFE_INTEGER {
            Some(Self(value))
        } else {
            None
        }
    }

    /// Convert one Rust collection length into the same exact count domain.
    pub fn from_usize(value: usize) -> Option<Self> {
        u64::try_from(value).ok().and_then(Self::new)
    }

    /// Return the admitted integer count.
    pub const fn value(self) -> u64 {
        self.0
    }
}

/// Seal one actual database epoch-second integer without admitting malformed numbers.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ForecastHistoricalDepartureTime(i64);

impl ForecastHistoricalDepartureTime {
    /// Admit exactly epoch-second integers that JavaScript represents without rounding.
    pub const fn new(value: i64) -> Option<Self> {
        // compare through unsigned magnitude without overflowing at i64 minimum
        if value.unsigned_abs() <= MAX_SAFE_INTEGER {
            Some(Self(value))
        } else {
            None
        }
    }

    /// Return the admitted epoch-second integer.
    pub const fn value(self) -> i64 {
        self.0
    }
}

/// Preserve the database or raw crossing range summary consumed by factor text.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ForecastHistoricalRecordSummary {
    pub history_years: ForecastHistoricalCount,
    pub total_sailings: ForecastHistoricalCount,
}

/// Hold factor-only profile fields after calendar and event derivation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ForecastHistoricalFactorProfile<'a> {
    pub days_until_holiday: Option<f64>,
    pub holiday_name: Option<&'a str>,
    pub is_holiday_date: bool,
    pub is_holiday_window: bool,
    pub school_break_name: Option<&'a str>,
    pub school_break_pressure: f64,
    pub sports_event_pressure: f64,
    pub sports_team_name: Option<&'a str>,
    pub summer_weekend_pressure: f64,
}

/// Reject only collection lengths outside the admitted JavaScript count domain.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastHistoricalFactorError {
    UnrepresentableSampleCount,
}

/// Reject only raw collection lengths outside the exact JavaScript count domain.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForecastHistoricalRecordSummaryError {
    UnrepresentableTotalSailings,
}

/// Summarize an already-held raw list of exact departure times.
pub fn get_historical_record_summary(
    departure_times: &[ForecastHistoricalDepartureTime],
) -> Result<ForecastHistoricalRecordSummary, ForecastHistoricalRecordSummaryError> {
    let total_sailings = ForecastHistoricalCount::from_usize(departure_times.len())
        .ok_or(ForecastHistoricalRecordSummaryError::UnrepresentableTotalSailings)?;
    // empty raw history has no minimum one-year floor
    if departure_times.is_empty() {
        return Ok(zero_record_summary());
    }
    let mut earliest = departure_times[0].value();
    let mut latest = earliest;
    // preserve Math.min and Math.max over the admitted integer domain
    for departure_time in &departure_times[1..] {
        earliest = earliest.min(departure_time.value());
        latest = latest.max(departure_time.value());
    }
    Ok(ForecastHistoricalRecordSummary {
        history_years: history_years(earliest, latest),
        total_sailings,
    })
}

/// Summarize held database count and nullable range observations.
pub fn get_historical_record_summary_from_range(
    earliest_departure: Option<ForecastHistoricalDepartureTime>,
    latest_departure: Option<ForecastHistoricalDepartureTime>,
    total_sailings: ForecastHistoricalCount,
) -> ForecastHistoricalRecordSummary {
    // zero count or either missing endpoint preserves the observed total with zero years
    let (Some(earliest), Some(latest)) = (earliest_departure, latest_departure) else {
        return ForecastHistoricalRecordSummary {
            history_years: ForecastHistoricalCount(0),
            total_sailings,
        };
    };
    if total_sailings.value() == 0 {
        return ForecastHistoricalRecordSummary {
            history_years: ForecastHistoricalCount(0),
            total_sailings,
        };
    }
    ForecastHistoricalRecordSummary {
        history_years: history_years(earliest.value(), latest.value()),
        total_sailings,
    }
}

/// Build every source-ordered historical factor from final numeric calibration.
pub fn get_historical_forecast_factors(
    numeric: ForecastHistoricalNumericEstimate,
    profile: ForecastHistoricalFactorProfile<'_>,
    persisted_full_bias: Option<f64>,
    record_summary: ForecastHistoricalRecordSummary,
) -> Result<Vec<ForecastFactor>, ForecastHistoricalFactorError> {
    let sample_size = ForecastHistoricalCount::from_usize(numeric.sample_size)
        .ok_or(ForecastHistoricalFactorError::UnrepresentableSampleCount)?;
    let mut factors = vec![ForecastFactor {
        detail: get_historical_pattern_detail(record_summary, sample_size),
        impact: ForecastFactorImpact::Neutral,
        label: "Historical pattern".to_owned(),
    }];
    // school pressure retains explicit empty names and falls back only for null
    if profile.school_break_pressure > 0.0 {
        factors.push(higher_factor(
            "Washington school break",
            profile.school_break_name.unwrap_or("school break"),
        ));
    }
    // summer pressure carries no detail text
    if profile.summer_weekend_pressure > 0.0 {
        factors.push(higher_factor("Summer weekend", ""));
    }
    // sports pressure retains explicit empty names and falls back only for null
    if profile.sports_event_pressure > 0.0 {
        factors.push(higher_factor(
            "Major Seattle home game",
            profile.sports_team_name.unwrap_or("Seattle team"),
        ));
    }
    // a holiday date or exact day-before match takes priority over the wider window
    if profile.is_holiday_date || profile.days_until_holiday == Some(1.0) {
        let label = if profile.is_holiday_date {
            "Washington holiday"
        } else {
            "Day before Washington holiday"
        };
        factors.push(higher_factor(
            label,
            profile.holiday_name.unwrap_or("holiday"),
        ));
    } else if profile.is_holiday_window {
        factors.push(higher_factor(
            "Washington holiday travel window",
            profile.holiday_name.unwrap_or("holiday"),
        ));
    }
    // route class explanations follow all calendar factors
    match numeric.calibration.route_class {
        ForecastRouteClass::Reservation => {
            factors.push(higher_factor("Reservation-heavy route", ""));
        }
        ForecastRouteClass::HighVariance => {
            factors.push(higher_factor("Less predictable terminal", ""));
        }
        ForecastRouteClass::Standard => {}
    }
    let learned_bias = persisted_full_bias.unwrap_or(1.0);
    // final candidate risk or an exact learned-bias threshold emits spike history
    if numeric.calibration.full_risk != ForecastFullRisk::Low || learned_bias >= 1.05 {
        factors.push(higher_factor("Full-boat spikes on this route", ""));
    }
    // peak selection is the final historical explanation
    if numeric.calibration.should_use_peak_capacity {
        factors.push(higher_factor("Busier than average pattern", ""));
    }
    Ok(factors)
}

/// Build the historical-pattern prose with exact grouping and singular grammar.
fn get_historical_pattern_detail(
    record_summary: ForecastHistoricalRecordSummary,
    sample_size: ForecastHistoricalCount,
) -> String {
    let sample_label = plural(sample_size, "sailing");
    let total_label = plural(record_summary.total_sailings, "sailing");
    let year_label = plural(record_summary.history_years, "year");
    format!(
        "{} comparable past {sample_label} are weighted by date, time, route, and vessel capacity. {} total {total_label} over {} {year_label} recorded for this route.",
        format_count(sample_size),
        format_count(record_summary.total_sailings),
        format_count(record_summary.history_years),
    )
}

/// Format one admitted integer through exact en-US three-digit grouping.
fn format_count(count: ForecastHistoricalCount) -> String {
    let digits = count.value().to_string();
    let first_group = digits.len() % 3;
    let mut output = String::with_capacity(digits.len() + digits.len() / 3);
    // retain the shorter leading group when the digit count is not divisible by three
    if first_group != 0 {
        output.push_str(&digits[..first_group]);
    }
    // append every remaining full group with a separator after prior output
    for group_start in (first_group..digits.len()).step_by(3) {
        if !output.is_empty() {
            output.push(',');
        }
        output.push_str(&digits[group_start..group_start + 3]);
    }
    output
}

/// Select source singular grammar only for the exact count one.
fn plural(count: ForecastHistoricalCount, singular: &'static str) -> String {
    // every count other than one uses the regular plural suffix
    if count.value() == 1 {
        singular.to_owned()
    } else {
        format!("{singular}s")
    }
}

/// Construct one standard higher-impact factor.
fn higher_factor(label: &str, detail: &str) -> ForecastFactor {
    ForecastFactor {
        detail: detail.to_owned(),
        impact: ForecastFactorImpact::Higher,
        label: label.to_owned(),
    }
}

/// Calculate the source ceiling-year span with a minimum for nonempty history.
fn history_years(earliest_departure: i64, latest_departure: i64) -> ForecastHistoricalCount {
    let range = latest_departure as f64 - earliest_departure as f64;
    let years = (range / HISTORY_YEAR_SECONDS as f64).ceil().max(1.0) as u64;
    ForecastHistoricalCount::new(years)
        .expect("admitted epoch bounds retain an exact representable year count")
}

/// Return the source empty-history summary.
const fn zero_record_summary() -> ForecastHistoricalRecordSummary {
    ForecastHistoricalRecordSummary {
        history_years: ForecastHistoricalCount(0),
        total_sailings: ForecastHistoricalCount(0),
    }
}

#[cfg(test)]
#[path = "forecast_historical_factors_tests.rs"]
mod tests;
