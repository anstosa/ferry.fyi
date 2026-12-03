//! Adapt the prepared PostgreSQL dispatcher to the forecast environment read phases.

use crate::jobs::{
    forecast_postgres_environment_query::{
        ForecastPostgresEnvironmentQueryError, ForecastPostgresEnvironmentQueryInput,
        build_forecast_postgres_environment_query,
    },
    forecast_postgres_environment_rows::{
        decode_forecast_postgres_tide_rows, decode_forecast_postgres_weather_rows,
        decode_forecast_postgres_weather_rule_rows,
    },
    forecast_postgres_query::ForecastPostgresQueryKind as Kind,
    forecast_postgres_read_adapter::{
        ForecastPostgresDriverError, ForecastPostgresQueryRows, ForecastPostgresReadTransport,
        ForecastPostgresSingleError, ForecastPostgresWaiting, observe_forecast_single,
    },
    forecast_schedule_environment_reads::{
        ForecastEnvironmentReadPort, OwnedTideForecastRow, ScheduleTideRowsQuery,
        ScheduleWeatherFirstFailure, ScheduleWeatherReadBranch, ScheduleWeatherReadSettlement,
        ScheduleWeatherReadValues, ScheduleWeatherRemainingCustody, ScheduleWeatherRowsQuery,
        ScheduleWeatherRulesQuery,
    },
};

/// Preserve database and protocol faults without pretending a failed query returned no rows.
#[derive(Debug, PartialEq)]
pub enum ForecastPostgresEnvironmentError<E> {
    Query(ForecastPostgresEnvironmentQueryError),
    Driver(ForecastPostgresDriverError<E>),
    WrongRows(Kind),
    EmptyDelivery,
    UnknownCompletion(Kind),
    IncompleteWeather,
}

/// Keep a local plan failure at its original observation boundary.
pub struct ForecastPostgresEnvironmentPending<H>(Result<H, ForecastPostgresEnvironmentQueryError>);

/// Run the production-shaped environment phase against an injected prepared dispatcher.
pub struct ForecastPostgresEnvironmentAdapter<'a, P> {
    transport: &'a mut P,
}

impl<'a, P> ForecastPostgresEnvironmentAdapter<'a, P> {
    /// Borrow the caller's authorized dispatcher without opening any connection.
    pub const fn new(transport: &'a mut P) -> Self {
        Self { transport }
    }
}

type WeatherResult<E> = ScheduleWeatherReadSettlement<ForecastPostgresEnvironmentError<E>>;

impl<P: ForecastPostgresReadTransport> ForecastPostgresEnvironmentAdapter<'_, P> {
    /// Start one independent query or retain its plan error for group observation.
    fn start(
        &mut self,
        query: ForecastPostgresEnvironmentQueryInput<'_>,
    ) -> ForecastPostgresEnvironmentPending<P::Pending> {
        ForecastPostgresEnvironmentPending(
            build_forecast_postgres_environment_query(query)
                .map(|query| self.transport.start_forecast_query(query)),
        )
    }

    /// Return the first observed weather failure and retain only undelivered handles.
    fn fail_weather(
        &mut self,
        waiting: [(Kind, Option<P::Pending>); 2],
        branch: ScheduleWeatherReadBranch,
        error: ForecastPostgresEnvironmentError<P::Error>,
    ) -> WeatherResult<P::Error> {
        // sibling listeners remain registered with the original dispatcher
        for (kind, handle) in waiting {
            // delivered handles were already removed while draining the turn
            if let Some(handle) = handle {
                self.transport.retain_forecast_query(kind, handle);
            }
        }
        ScheduleWeatherReadSettlement::FirstFailure(ScheduleWeatherFirstFailure {
            branch,
            error,
            remaining_custody: ScheduleWeatherRemainingCustody::PortSettlementHandlers,
        })
    }
}

impl<P: ForecastPostgresReadTransport> ForecastEnvironmentReadPort
    for ForecastPostgresEnvironmentAdapter<'_, P>
{
    type Error = ForecastPostgresEnvironmentError<P::Error>;
    type WeatherPending = ForecastPostgresEnvironmentPending<P::Pending>;
    type RulesPending = ForecastPostgresEnvironmentPending<P::Pending>;

    /// Start weather with the terminal, hour membership and freshness predicate.
    fn start_weather_forecasts(
        &mut self,
        request: ScheduleWeatherRowsQuery<'_>,
    ) -> Self::WeatherPending {
        self.start(ForecastPostgresEnvironmentQueryInput::WeatherForecasts(
            request,
        ))
    }

    /// Start the directional rules query independently of actual weather rows.
    fn start_weather_rules(
        &mut self,
        request: ScheduleWeatherRulesQuery<'_>,
    ) -> Self::RulesPending {
        self.start(ForecastPostgresEnvironmentQueryInput::WeatherRules(request))
    }

    /// Settle the flat weather Promise.all without the route history group's nested priority.
    async fn observe_weather_group(
        &mut self,
        forecasts: Self::WeatherPending,
        rules: Self::RulesPending,
    ) -> WeatherResult<P::Error> {
        use ScheduleWeatherReadBranch::{AdjustmentRules, Forecasts};
        let mut pending = match (forecasts.0, rules.0) {
            (Ok(forecasts), Ok(rules)) => [
                (Kind::WeatherForecasts, Some(forecasts)),
                (Kind::WeatherRules, Some(rules)),
            ],
            (Err(error), rules) => {
                return self.fail_weather(
                    [
                        (Kind::WeatherForecasts, None),
                        (Kind::WeatherRules, rules.ok()),
                    ],
                    Forecasts,
                    ForecastPostgresEnvironmentError::Query(error),
                );
            }
            (Ok(forecasts), Err(error)) => {
                return self.fail_weather(
                    [
                        (Kind::WeatherForecasts, Some(forecasts)),
                        (Kind::WeatherRules, None),
                    ],
                    AdjustmentRules,
                    ForecastPostgresEnvironmentError::Query(error),
                );
            }
        };
        let mut forecast_rows = None;
        let mut rule_rows = None;
        // only the first rejection ends the group before both responses arrive
        while pending.iter().any(|(_, handle)| handle.is_some()) {
            // attribute a delivery fault to the first still-active source branch
            let active_branch = if pending[0].1.is_some() {
                Forecasts
            } else {
                AdjustmentRules
            };
            let waiting = pending
                .iter()
                .filter_map(|(kind, handle)| {
                    handle.as_ref().map(|handle| ForecastPostgresWaiting {
                        kind: *kind,
                        handle,
                    })
                })
                .collect::<Vec<_>>();
            let delivered = self.transport.observe_forecast_turn(&waiting).await;
            // an idle dispatcher stays pending rather than yielding an empty delivery
            if delivered.is_empty() {
                return self.fail_weather(
                    pending,
                    active_branch,
                    ForecastPostgresEnvironmentError::EmptyDelivery,
                );
            }
            let mut first = None;
            // drain every delivered handle before reporting the first observed failure
            for response in delivered {
                let kind = response.kind;
                let Some(index) = pending
                    .iter()
                    .position(|(expected, handle)| *expected == kind && handle.is_some())
                else {
                    first.get_or_insert((
                        active_branch,
                        ForecastPostgresEnvironmentError::UnknownCompletion(kind),
                    ));
                    continue;
                };
                pending[index].1 = None;
                let branch = match kind {
                    Kind::WeatherRules => AdjustmentRules,
                    // only a selected forecast handle can otherwise reach this point
                    _ => Forecasts,
                };
                match (kind, response.result) {
                    (
                        Kind::WeatherForecasts,
                        Ok(ForecastPostgresQueryRows::WeatherForecasts(rows)),
                    ) => {
                        forecast_rows = Some(decode_forecast_postgres_weather_rows(rows));
                    }
                    (Kind::WeatherRules, Ok(ForecastPostgresQueryRows::WeatherRules(rows))) => {
                        rule_rows = Some(decode_forecast_postgres_weather_rule_rows(rows));
                    }
                    (_, Err(error)) => {
                        first.get_or_insert((
                            branch,
                            ForecastPostgresEnvironmentError::Driver(error),
                        ));
                    }
                    _ => {
                        first.get_or_insert((
                            branch,
                            ForecastPostgresEnvironmentError::WrongRows(kind),
                        ));
                    }
                }
            }
            // neither a later error nor the order of the two handles can replace the first
            if let Some((branch, error)) = first {
                return self.fail_weather(pending, branch, error);
            }
        }
        match (forecast_rows, rule_rows) {
            (Some(forecasts), Some(rules)) => {
                ScheduleWeatherReadSettlement::Complete(ScheduleWeatherReadValues {
                    forecasts,
                    rules,
                })
            }
            _ => self.fail_weather(
                pending,
                Forecasts,
                ForecastPostgresEnvironmentError::IncompleteWeather,
            ),
        }
    }

    /// Complete one terminal's exact tide read before the caller admits the next.
    async fn read_tide_rows<'a>(
        &'a mut self,
        request: ScheduleTideRowsQuery<'a>,
    ) -> Result<Vec<OwnedTideForecastRow>, Self::Error> {
        let handle = self
            .start(ForecastPostgresEnvironmentQueryInput::TideForecasts(
                request,
            ))
            .0
            .map_err(ForecastPostgresEnvironmentError::Query)?;
        let rows = observe_forecast_single(self.transport, Kind::TideForecasts, handle)
            .await
            .map_err(|error| match error {
                ForecastPostgresSingleError::Driver(error) => {
                    ForecastPostgresEnvironmentError::Driver(error)
                }
                ForecastPostgresSingleError::EmptyDelivery => {
                    ForecastPostgresEnvironmentError::EmptyDelivery
                }
                ForecastPostgresSingleError::UnknownCompletion(kind) => {
                    ForecastPostgresEnvironmentError::UnknownCompletion(kind)
                }
            })?;
        match rows {
            ForecastPostgresQueryRows::TideForecasts(rows) => {
                Ok(decode_forecast_postgres_tide_rows(rows))
            }
            _ => Err(ForecastPostgresEnvironmentError::WrongRows(
                Kind::TideForecasts,
            )),
        }
    }
}
