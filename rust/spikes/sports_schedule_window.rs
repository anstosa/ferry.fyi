//! Resolve explicit and default sports endpoints using the common civil-time rules.

use ospi_school_window::{Calendar, Error, OffsetSource, Zoned};
use sports_schedule::Window;

#[derive(Debug, Eq, PartialEq)]
pub struct Prepared {
    from: Endpoint,
    to: Endpoint,
}

#[derive(Debug, Eq, PartialEq)]
struct Endpoint {
    millis: i64,
    year: i32,
    date: String,
}

impl Prepared {
    // supply both the original-zone strings and absolute comparison instants
    pub fn window(&self) -> Window<'_> {
        Window {
            from_date: &self.from.date,
            to_date: &self.to.date,
            from_year: self.from.year,
            to_year: self.to.year,
            from_ms: self.from.millis,
            to_ms: self.to.millis,
        }
    }
}

// keep the chosen timezone's calendar spelling without changing its instant
fn endpoint(
    calendar: &Calendar<'_, impl OffsetSource>,
    value: Zoned<'_>,
) -> Result<Endpoint, Error> {
    let date = calendar.civil_date(value)?;
    Ok(Endpoint {
        millis: value.millis,
        year: date.year,
        date: date.to_string(),
    })
}

// use the current seattle day only for an omitted endpoint
pub fn resolve(
    source: &impl OffsetSource,
    now_ms: i64,
    from: Option<Zoned<'_>>,
    to: Option<Zoned<'_>>,
) -> Result<Prepared, Error> {
    let calendar = Calendar::new(source, now_ms)?;
    let today = calendar.pacific_midnight();
    let from = match from {
        Some(value) => value,
        None => Zoned {
            millis: calendar.shift_months(today, -1)?,
            ..today
        },
    };
    let to = match to {
        Some(value) => value,
        None => Zoned {
            millis: calendar.shift_years(today, 1)?,
            ..today
        },
    };
    Ok(Prepared {
        from: endpoint(&calendar, from)?,
        to: endpoint(&calendar, to)?,
    })
}

#[cfg(test)]
#[path = "sports_schedule_window_tests.rs"]
mod tests;
