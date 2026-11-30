//! Read source holiday year buckets through retained, explicitly supplied effects.

use std::{borrow::Cow, collections::BTreeSet, fmt::Display, future::Future};

use crate::{
    contract::Crossing,
    jobs::{
        forecast_historical_candidates::{ForecastLocalCalendarProjection, ForecastLocalDate},
        forecast_holiday_provider_response::{
            ForecastHolidayJsonValue, ForecastHolidayProviderResponseError,
            normalize_forecast_holiday_provider_response,
        },
        forecast_holiday_request_cache::{ForecastHolidayCacheError, ForecastHolidayRequestCache},
        forecast_holiday_years::{
            ForecastHolidayYear, ForecastHolidayYearsError,
            collect_forecast_holiday_years_for_times,
        },
        forecast_schedule_read_prepare::ForecastScheduleMetadata,
    },
};

const HOLIDAY_API_BASE: &str = "https://date.nager.at/api/v3/PublicHolidays";
pub const FORECAST_HOLIDAY_FETCH_WARNING: &str = "Unable to fetch Washington holidays";

/// Carry the exact, inert HTTPS GET selected by the source year.
#[derive(Debug, Eq, PartialEq)]
pub struct ForecastHolidayFetchRequest {
    pub year: ForecastHolidayYear,
    pub url: String,
}

impl ForecastHolidayFetchRequest {
    /// Preserve JavaScript number text even for the invalid calendar year.
    fn for_year(year: ForecastHolidayYear) -> Self {
        let url = match year {
            ForecastHolidayYear::Calendar(value) => format!("{HOLIDAY_API_BASE}/{value}/US"),
            ForecastHolidayYear::Invalid => format!("{HOLIDAY_API_BASE}/NaN/US"),
        };
        Self { year, url }
    }
}

/// Retain the ordinary fetch failure while allowing the source empty-year policy.
#[derive(Debug, PartialEq)]
pub enum ForecastHolidayFetchFailure<E> {
    Transport(E),
    HttpStatus(u16),
    Decode(E),
    Response(ForecastHolidayProviderResponseError),
}

impl<E: Display> ForecastHolidayFetchFailure<E> {
    /// Preserve the source diagnostic text without serializing the response payload.
    pub fn source_message(&self) -> Cow<'_, str> {
        match self {
            Self::Transport(error) | Self::Decode(error) => Cow::Owned(error.to_string()),
            Self::HttpStatus(status) => Cow::Owned(format!("Holiday API returned {status}")),
            Self::Response(error) => Cow::Borrowed(error.source_message()),
        }
    }
}

/// Apply the source response.ok check before starting JSON body decoding.
pub async fn decode_forecast_holiday_http<E, F>(
    status: u16,
    decode: impl FnOnce() -> F,
) -> Result<ForecastHolidayJsonValue, ForecastHolidayFetchFailure<E>>
where
    F: Future<Output = Result<ForecastHolidayJsonValue, E>>,
{
    // non-2xx responses reject on status and never attempt JSON decoding
    if !(200..=299).contains(&status) {
        return Err(ForecastHolidayFetchFailure::HttpStatus(status));
    }
    decode().await.map_err(ForecastHolidayFetchFailure::Decode)
}

/// Borrow one pending request already registered with the transport.
pub struct ForecastHolidayPending<'a, H> {
    pub year: ForecastHolidayYear,
    pub handle: &'a H,
    ticket_index: usize,
}

/// Identify the first settlement visible in the provided outstanding set.
pub struct ForecastHolidayFetchSettlement<E> {
    pub pending_index: usize,
    pub response: Result<ForecastHolidayJsonValue, ForecastHolidayFetchFailure<E>>,
}

/// Enqueue inert requests and observe their independent completion.
pub trait ForecastHolidayReadPort {
    type Error;
    type Pending;

    /// Enqueue a retained GET without waiting for its response.
    fn start_holiday_fetch(&mut self, request: ForecastHolidayFetchRequest) -> Self::Pending;

    /// Observe the first ready terminal response using the shared HTTP status gate.
    fn observe_first_holiday_fetch<'a>(
        &'a mut self,
        pending: &'a [ForecastHolidayPending<'a, Self::Pending>],
    ) -> impl Future<Output = ForecastHolidayFetchSettlement<Self::Error>> + 'a;

    /// Report the source warning and year exactly once for a failed underlying fetch.
    fn warn_holiday_fetch_failure(
        &mut self,
        year: ForecastHolidayYear,
        error: &ForecastHolidayFetchFailure<Self::Error>,
    );
}

/// Expose invariant and calendar failures instead of treating them as provider misses.
#[derive(Debug, PartialEq)]
pub enum ForecastHolidayAcquisitionError<Calendar> {
    Years(ForecastHolidayYearsError<Calendar>),
    Cache(ForecastHolidayCacheError),
    MissingPending(ForecastHolidayYear),
    SettlementOutsideGroup { index: usize, count: usize },
}

/// Query the source schedule and crossing years, preserving start and completion order.
pub async fn acquire_forecast_holidays<S, L, P>(
    schedule: &S,
    crossings: &[Crossing],
    calendar: &mut L,
    port: &mut P,
    cache: &mut ForecastHolidayRequestCache<P::Pending>,
) -> Result<BTreeSet<ForecastLocalDate>, ForecastHolidayAcquisitionError<L::Error>>
where
    S: ForecastScheduleMetadata + ?Sized,
    L: ForecastLocalCalendarProjection,
    P: ForecastHolidayReadPort,
{
    let years =
        collect_forecast_holiday_years_for_times(schedule.slot_times(), crossings, calendar)
            .map_err(ForecastHolidayAcquisitionError::Years)?;
    let tickets = years
        .into_iter()
        .map(|year| {
            cache.get_or_start(year, || {
                port.start_holiday_fetch(ForecastHolidayFetchRequest::for_year(year))
            })
        })
        .collect::<Vec<_>>();
    // the source starts every miss before observing the first settlement
    loop {
        let (ticket_index, response) = {
            let mut pending = Vec::new();
            // keep outstanding handles paired with their original ticket positions
            for (index, ticket) in tickets.iter().enumerate() {
                // completed tickets contribute dates only after the group settles
                if ticket.dates().is_none() {
                    let handle = cache
                        .pending_handle(ticket)
                        .map_err(ForecastHolidayAcquisitionError::Cache)?
                        .ok_or(ForecastHolidayAcquisitionError::MissingPending(
                            ticket.year(),
                        ))?;
                    pending.push(ForecastHolidayPending {
                        year: ticket.year(),
                        handle,
                        ticket_index: index,
                    });
                }
            }
            // no unsettled tickets remain in the original request group
            if pending.is_empty() {
                break;
            }
            let settlement = port.observe_first_holiday_fetch(&pending).await;
            let index = pending
                .get(settlement.pending_index)
                .ok_or(ForecastHolidayAcquisitionError::SettlementOutsideGroup {
                    index: settlement.pending_index,
                    count: pending.len(),
                })?
                .ticket_index;
            (index, settlement.response)
        };
        let ticket = &tickets[ticket_index];
        let year = ticket.year();
        let normalized = response.and_then(|payload| {
            normalize_forecast_holiday_provider_response(year, payload)
                .map_err(ForecastHolidayFetchFailure::Response)
        });
        let dates = match normalized {
            Ok(dates) => Some(dates),
            Err(error) => {
                port.warn_holiday_fetch_failure(year, &error);
                None
            }
        };
        cache
            .finish(ticket, dates)
            .map_err(ForecastHolidayAcquisitionError::Cache)?;
    }
    let mut dates = BTreeSet::new();
    // consume only the source lookup-equivalent dates in each settled year
    for ticket in tickets {
        let settled = ticket
            .dates()
            .ok_or(ForecastHolidayAcquisitionError::MissingPending(
                ticket.year(),
            ))?;
        dates.extend(settled.iter().copied());
    }
    Ok(dates)
}
