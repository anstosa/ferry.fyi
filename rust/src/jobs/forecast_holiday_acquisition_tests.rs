use super::*;

use std::collections::{HashMap, VecDeque};

use crate::jobs::forecast_holiday_acquisition::{
    FORECAST_HOLIDAY_FETCH_WARNING, ForecastHolidayAcquisitionError, ForecastHolidayFetchFailure,
    ForecastHolidayFetchRequest, ForecastHolidayFetchSettlement, ForecastHolidayPending,
    ForecastHolidayReadPort, acquire_forecast_holidays, decode_forecast_holiday_http,
};
use crate::jobs::forecast_holiday_years::ForecastHolidayYear;
use crate::jobs::{
    forecast_holiday_provider_response::ForecastHolidayJsonValue,
    forecast_holiday_request_cache::ForecastHolidayRequestCache,
};

pub(super) use crate::jobs::{
    forecast_holiday_years::ForecastHolidayYear::Calendar,
    forecast_worker_holiday_reads::run_source_forecast_worker_with_holidays,
};

type HolidayResponse = Result<ForecastHolidayJsonValue, ForecastHolidayFetchFailure<&'static str>>;

pub(super) struct HolidayProvider {
    trace: Trace,
    responses: HashMap<ForecastHolidayYear, VecDeque<HolidayResponse>>,
    pending_once: bool,
    foreign_once: bool,
}

impl HolidayProvider {
    /// Keep every fake response inert until its retained request is observed.
    pub(super) fn new(trace: Trace) -> Self {
        Self {
            trace,
            responses: HashMap::new(),
            pending_once: false,
            foreign_once: false,
        }
    }

    /// Queue one explicit retained result for the source year.
    pub(super) fn add(&mut self, year: ForecastHolidayYear, response: HolidayResponse) {
        self.responses.entry(year).or_default().push_back(response);
    }
}

/// Preserve the JavaScript URL year token in readable fixture traces.
fn year_text(year: ForecastHolidayYear) -> String {
    match year {
        Calendar(year) => year.to_string(),
        ForecastHolidayYear::Invalid => "NaN".to_owned(),
    }
}

impl ForecastHolidayReadPort for HolidayProvider {
    type Error = &'static str;
    type Pending = ForecastHolidayYear;

    /// Register each exact source URL before any effect is observed.
    fn start_holiday_fetch(&mut self, request: ForecastHolidayFetchRequest) -> Self::Pending {
        let year = year_text(request.year);
        assert_eq!(
            request.url,
            format!("https://date.nager.at/api/v3/PublicHolidays/{year}/US")
        );
        self.trace.event(format!("holiday-start:{year}"));
        request.year
    }

    /// Settle the latest underlying start first to model independent effects.
    async fn observe_first_holiday_fetch<'a>(
        &'a mut self,
        pending: &'a [ForecastHolidayPending<'a, Self::Pending>],
    ) -> ForecastHolidayFetchSettlement<Self::Error> {
        // one fixture exercises a real suspension before any response is available
        if std::mem::take(&mut self.pending_once) {
            let mut first = true;
            poll_fn(|context| {
                // wake once to model the selected response becoming complete
                if std::mem::take(&mut first) {
                    context.waker().wake_by_ref();
                    Poll::Pending
                } else {
                    Poll::Ready(())
                }
            })
            .await;
        }
        // return deliberately foreign custody only when requested by its negative fixture
        if std::mem::take(&mut self.foreign_once) {
            return ForecastHolidayFetchSettlement {
                pending_index: pending.len(),
                response: Ok(ForecastHolidayJsonValue::Null),
            };
        }
        let pending_index = pending.len() - 1;
        let ready = &pending[pending_index];
        assert_eq!(ready.year, *ready.handle);
        self.trace
            .event(format!("holiday-observe:{}", year_text(ready.year)));
        let response = self
            .responses
            .get_mut(&ready.year)
            .and_then(VecDeque::pop_front)
            .expect("fixture provides each expected response");
        ForecastHolidayFetchSettlement {
            pending_index,
            response,
        }
    }

    /// Record the typed warning in the same order as response settlement.
    fn warn_holiday_fetch_failure(
        &mut self,
        year: ForecastHolidayYear,
        error: &ForecastHolidayFetchFailure<Self::Error>,
    ) {
        assert_eq!(
            FORECAST_HOLIDAY_FETCH_WARNING,
            "Unable to fetch Washington holidays"
        );
        self.trace.event(format!(
            "holiday-warning:{}:{}",
            year_text(year),
            error.source_message()
        ));
    }
}

/// Construct one public nationwide response with an observed source date.
pub(super) fn payload(date: &str) -> ForecastHolidayJsonValue {
    use ForecastHolidayJsonValue::{Array, Bool, Object, String};
    Array(vec![Object(vec![
        ("types".to_owned(), Array(vec![String("Public".to_owned())])),
        ("global".to_owned(), Bool(true)),
        ("date".to_owned(), String(date.to_owned())),
    ])])
}

/// Keep source year starts, actual pending, reversed completion, and retry behavior independent.
#[test]
fn holiday_acquisition_preserves_yield_warning_order_and_success_cache() {
    use ForecastHolidayYear::Invalid;
    let trace = Trace::default();
    let mut port = HolidayProvider::new(trace.clone());
    port.pending_once = true;
    port.add(Calendar(2026), Ok(payload("2026-06-22")));
    port.add(
        Calendar(2024),
        Err(ForecastHolidayFetchFailure::HttpStatus(503)),
    );
    port.add(Calendar(2024), Ok(payload("2024-01-01")));
    port.add(Invalid, Ok(ForecastHolidayJsonValue::Array(Vec::new())));
    port.add(Calendar(2025), Ok(ForecastHolidayJsonValue::Null));
    port.add(Calendar(2025), Ok(payload("2025-01-01")));
    let mut cache = ForecastHolidayRequestCache::default();
    let mut local = ForecastLocalCalendarAuthority::new(ForecastServerLocalZone::Utc);
    let schedule = schedule(
        "holiday-years",
        vec![slot(FIRST), slot(1_704_067_200.0), slot(f64::NAN)],
    );
    let history = [crossing(1_735_689_600.0, 38.0, 12.0)];
    let first = {
        let mut future = std::pin::pin!(acquire_forecast_holidays(
            &schedule, &history, &mut local, &mut port, &mut cache,
        ));
        assert!(
            future
                .as_mut()
                .poll(&mut Context::from_waker(Waker::noop()))
                .is_pending()
        );
        assert_eq!(
            *trace.0.borrow(),
            [
                "holiday-start:2026",
                "holiday-start:2024",
                "holiday-start:NaN",
                "holiday-start:2025",
            ]
        );
        settle(future).expect("ordinary failures contribute empty buckets")
    };
    assert_eq!(first.len(), 1);
    assert!(first.contains(&ForecastLocalDate::new(2026, 6, 22).unwrap()));
    assert_eq!(
        &trace.0.borrow()[4..],
        [
            "holiday-observe:2025",
            "holiday-warning:2025:Holiday API returned invalid holiday list",
            "holiday-observe:NaN",
            "holiday-observe:2024",
            "holiday-warning:2024:Holiday API returned 503",
            "holiday-observe:2026",
        ]
    );
    let next = settle(acquire_forecast_holidays(
        &schedule, &history, &mut local, &mut port, &mut cache,
    ))
    .expect("retry failed years while retaining successful empty buckets");
    assert_eq!(next.len(), 3);
    assert_eq!(
        &trace.0.borrow()[10..],
        [
            "holiday-start:2024",
            "holiday-start:2025",
            "holiday-observe:2025",
            "holiday-observe:2024",
        ]
    );
}

/// Foreign completion must not consume the admitted request or open a duplicate.
#[test]
fn holiday_acquisition_rejects_foreign_settlement_and_retains_inflight_request() {
    let trace = Trace::default();
    let mut port = HolidayProvider::new(trace.clone());
    port.foreign_once = true;
    port.add(Calendar(2026), Ok(payload("2026-06-22")));
    let mut cache = ForecastHolidayRequestCache::default();
    let mut local = ForecastLocalCalendarAuthority::new(ForecastServerLocalZone::Utc);
    let schedule = schedule("retained-holiday", vec![slot(FIRST)]);
    assert!(matches!(
        settle(acquire_forecast_holidays(
            &schedule,
            &[],
            &mut local,
            &mut port,
            &mut cache,
        )),
        Err(ForecastHolidayAcquisitionError::SettlementOutsideGroup { index: 1, count: 1 })
    ));
    let result = settle(acquire_forecast_holidays(
        &schedule,
        &[],
        &mut local,
        &mut port,
        &mut cache,
    ))
    .expect("retry joins the original request");
    assert_eq!(result.len(), 1);
    assert_eq!(
        *trace.0.borrow(),
        ["holiday-start:2026", "holiday-observe:2026"]
    );
}

/// Reject a bad status before invoking the decoder and preserve successful decode errors.
#[test]
fn holiday_http_status_precedes_body_decoding() {
    let rejected = settle(decode_forecast_holiday_http(
        300,
        || -> std::future::Ready<Result<ForecastHolidayJsonValue, &'static str>> {
            panic!("source does not decode unsuccessful HTTP responses");
        },
    ));
    assert_eq!(rejected, Err(ForecastHolidayFetchFailure::HttpStatus(300)));
    let decode = settle(decode_forecast_holiday_http(299, || {
        ready(Err("fixture decode failure"))
    }));
    assert_eq!(
        decode,
        Err(ForecastHolidayFetchFailure::Decode(
            "fixture decode failure"
        ))
    );
    let result = settle(decode_forecast_holiday_http(200, || {
        ready(Ok::<_, &'static str>(ForecastHolidayJsonValue::Null))
    }));
    assert_eq!(result, Ok(ForecastHolidayJsonValue::Null));
}
