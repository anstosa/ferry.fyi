//! Sequential OSPI job policy over explicit intents, without a transport or database.
//! The caller supplies the resolved window, school-year sequence and Pacific calendar.

use ospi_school_breaks::{self as school, BreakRange, Date, SchoolYear, Source};
use std::fmt::Write;
use std::mem;

const OSPI_BASE: &str = "https://ospi.k12.wa.us/about-ospi/about-school-districts/";
const ACCEPT_HTML: &str = "text/html";
const EVENT_TYPE: &str = "school-break";
const LOCATION: &str = "washington-state";
const PRESSURE: f64 = 0.08;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DayBounds {
    pub start_ms: i64,
    pub end_ms: i64,
}

// resolve one date through the eventual named system-zoneinfo authority
pub trait PacificCalendar {
    fn day(&self, date: Date) -> Option<DayBounds>;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Window {
    pub from_ms: i64,
    pub to_ms: i64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Limits {
    pub years: usize,
    pub ranges: usize,
    pub school: school::Limits,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Effect {
    Fetch,
    Cleanup,
    Persist,
}

#[derive(Debug)]
pub enum Error {
    InvalidYears,
    YearLimit,
    RangeLimit,
    Calendar(Date),
    Selection(school::Error),
    UnexpectedAnswer,
    External(Effect),
    Allocation,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Cleanup {
    pub year: i32,
    pub starts_at: i64,
    pub ends_before: i64,
    pub event_type: &'static str,
    pub sources: [&'static str; 2],
}

#[derive(Debug, PartialEq)]
pub struct Event {
    pub starts_at: i64,
    pub ends_at: i64,
    pub event_type: &'static str,
    pub location: &'static str,
    pub pressure: f64,
    pub source: Source,
    pub source_id: String,
    pub title: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Summary {
    pub events_written: usize,
    pub official_events: usize,
}

#[derive(Debug, PartialEq)]
pub enum Action<'a> {
    Fetch {
        year: i32,
        url: &'a str,
        accept: &'static str,
    },
    Cleanup(Cleanup),
    Persist(&'a [Event]),
    Complete(Summary),
    Stopped,
}

pub enum Answer<'a> {
    Response { status: u16, body: &'a [u8] },
    Cleaned,
    Persisted,
    Failed(Effect),
}

enum State {
    Fetch(String),
    Cleanup(Cleanup, SchoolYear),
    Persist(Vec<Event>),
    Complete(Summary),
    Stopped,
}

pub struct Job<'a, C: PacificCalendar> {
    years: &'a [i32],
    index: usize,
    window: Window,
    calendar: &'a C,
    limits: Limits,
    ranges: Vec<BreakRange>,
    official_events: usize,
    state: State,
}

// preserve the school-year slug including javascript's last-two-character rule
fn url(year: i32) -> Result<String, Error> {
    let mut next = String::new();
    next.try_reserve_exact(11).map_err(|_| Error::Allocation)?;
    write!(&mut next, "{}", year + 1).expect("formatting into a string succeeds");
    let suffix = &next[next.len().saturating_sub(2)..];
    let mut url = String::new();
    url.try_reserve_exact(OSPI_BASE.len() + 32)
        .map_err(|_| Error::Allocation)?;
    write!(&mut url, "{OSPI_BASE}{year}-{suffix}-school-breaks")
        .expect("formatting into a string succeeds");
    Ok(url)
}

// require exact second-aligned midnight and inclusive end milliseconds
fn day(calendar: &impl PacificCalendar, date: Date) -> Result<DayBounds, Error> {
    calendar
        .day(date)
        .filter(|bounds| {
            bounds.start_ms <= bounds.end_ms
                && bounds.start_ms.rem_euclid(1000) == 0
                && bounds.end_ms.rem_euclid(1000) == 999
        })
        .ok_or(Error::Calendar(date))
}

// build exactly the august-to-august filter, without performing a cleanup
fn cleanup(calendar: &impl PacificCalendar, year: i32) -> Result<Cleanup, Error> {
    let start = day(
        calendar,
        Date {
            year,
            month: 8,
            day: 1,
        },
    )?;
    let end = day(
        calendar,
        Date {
            year: year + 1,
            month: 8,
            day: 1,
        },
    )?;
    Ok(Cleanup {
        year,
        starts_at: start.start_ms.div_euclid(1000),
        ends_before: end.start_ms.div_euclid(1000),
        event_type: EVENT_TYPE,
        sources: [Source::Generated.as_str(), Source::Ospi.as_str()],
    })
}

// preserve all fields supplied to the existing demand event persistence boundary
fn event(range: BreakRange, start_ms: i64, end_ms: i64) -> Result<Event, Error> {
    let kind = range.kind.as_str();
    let source = range.source.as_str();
    let mut source_id = String::new();
    source_id
        .try_reserve_exact(96)
        .map_err(|_| Error::Allocation)?;
    write!(
        &mut source_id,
        "{source}-{kind}-{}-{}",
        range.start, range.end
    )
    .expect("formatting into a string succeeds");
    let mut title = String::new();
    title.try_reserve_exact(40).map_err(|_| Error::Allocation)?;
    write!(&mut title, "Washington {kind} school break")
        .expect("formatting into a string succeeds");
    Ok(Event {
        starts_at: start_ms.div_euclid(1000),
        ends_at: end_ms.div_euclid(1000),
        event_type: EVENT_TYPE,
        location: LOCATION,
        pressure: PRESSURE,
        source: range.source,
        source_id,
        title,
    })
}

impl<'a, C: PacificCalendar> Job<'a, C> {
    // admit the externally resolved years without deriving an ambient current time
    pub fn new(
        years: &'a [i32],
        window: Window,
        calendar: &'a C,
        limits: Limits,
    ) -> Result<Self, Error> {
        // bound fetch intents and require the caller's sorted distinct years
        if years.len() > limits.years {
            return Err(Error::YearLimit);
        }
        if years.windows(2).any(|pair| pair[0] >= pair[1])
            || years.iter().any(|&year| !school::complete_year(year))
        {
            return Err(Error::InvalidYears);
        }
        let mut job = Self {
            years,
            index: 0,
            window,
            calendar,
            limits,
            ranges: Vec::new(),
            official_events: 0,
            state: State::Stopped,
        };
        job.state = job.next()?;
        Ok(job)
    }

    // borrow exactly one requested effect or the terminal summary
    pub fn action(&self) -> Action<'_> {
        match &self.state {
            State::Fetch(url) => Action::Fetch {
                year: self.years[self.index],
                url,
                accept: ACCEPT_HTML,
            },
            State::Cleanup(cleanup, _) => Action::Cleanup(*cleanup),
            State::Persist(rows) => Action::Persist(rows),
            State::Complete(summary) => Action::Complete(*summary),
            State::Stopped => Action::Stopped,
        }
    }

    // complete one already requested effect; failures never schedule another effect
    pub fn accept(&mut self, answer: Answer<'_>) -> Result<(), Error> {
        // retain terminal proof when a caller tries to use the machine again
        if matches!(self.state, State::Complete(_) | State::Stopped) {
            return Err(Error::UnexpectedAnswer);
        }
        let previous = mem::replace(&mut self.state, State::Stopped);
        self.state = match (previous, answer) {
            (State::Fetch(_), Answer::Response { status, body }) => self.response(status, body)?,
            (State::Cleanup(_, plan), Answer::Cleaned) => self.record(plan)?,
            (State::Persist(rows), Answer::Persisted) => State::Complete(Summary {
                events_written: rows.len(),
                official_events: self.official_events,
            }),
            (State::Fetch(_), Answer::Failed(effect @ Effect::Fetch))
            | (State::Cleanup(_, _), Answer::Failed(effect @ Effect::Cleanup))
            | (State::Persist(_), Answer::Failed(effect @ Effect::Persist)) => {
                return Err(Error::External(effect));
            }
            _ => return Err(Error::UnexpectedAnswer),
        };
        Ok(())
    }

    // ignore an unsuccessful response body rather than using its bytes or text limits
    fn response(&mut self, status: u16, body: &[u8]) -> Result<State, Error> {
        let year = self.years[self.index];
        let plan = if (200..=299).contains(&status) {
            school::plan_year(body, year, self.limits.school)
        } else {
            school::generated_year(year)
        }
        .map_err(Error::Selection)?;
        // existing rows are only removed when at least one official range was recognized
        if plan.official_count > 0 {
            Ok(State::Cleanup(cleanup(self.calendar, year)?, plan))
        } else {
            self.record(plan)
        }
    }

    // retain selected ranges only when any required cleanup was acknowledged
    fn record(&mut self, mut plan: SchoolYear) -> Result<State, Error> {
        // enforce capacity before moving any new data into the job
        if plan.ranges.len() > self.limits.ranges - self.ranges.len() {
            return Err(Error::RangeLimit);
        }
        self.ranges
            .try_reserve(plan.ranges.len())
            .map_err(|_| Error::Allocation)?;
        self.official_events += plan.official_count;
        self.ranges.append(&mut plan.ranges);
        self.index += 1;
        self.next()
    }

    // project the whole accumulated range list only after all fetches and cleanups
    fn next(&mut self) -> Result<State, Error> {
        // preserve an observable cleanup before the next fetch instead of batching all deletes
        if let Some(&year) = self.years.get(self.index) {
            return Ok(State::Fetch(url(year)?));
        }
        let ranges = mem::take(&mut self.ranges);
        let mut events = Vec::new();
        // luxon treats reversed intervals as invalid and still calls persistence with no rows
        if self.window.from_ms <= self.window.to_ms {
            events
                .try_reserve_exact(ranges.len())
                .map_err(|_| Error::Allocation)?;
            // retain insertion order within and across the resolved school years
            for range in ranges {
                let start = day(self.calendar, range.start)?;
                let end = if range.start == range.end {
                    start
                } else {
                    day(self.calendar, range.end)?
                };
                // the reference compares to the exact inclusive final millisecond, not next midnight
                if end.end_ms > self.window.from_ms && start.start_ms < self.window.to_ms {
                    events.push(event(range, start.start_ms, end.end_ms)?);
                }
            }
        }
        Ok(State::Persist(events))
    }
}

#[cfg(test)]
#[path = "ospi_school_job_tests.rs"]
mod tests;
