//! Bind canonical non-WSF public registrations to their existing typed route owners.
//!
//! This boundary does not execute the outer ordinary anonymous-read middleware. It
//! accepts only its sealed canonical resolution, retains already-decoded query input,
//! and returns routing and parameter-decoder conditions as nonterminal handoffs.

use std::sync::Arc;

use js_json_text::Json;

use crate::{
    contract::{AuthClass, PublicApiOperation, RateClass, WsfStatus},
    http::rate_limit::IpPartition,
};

use super::{
    leaderboards::PublicLeaderboardPeriodQuery,
    ordinary_api_dispatch::{
        DecodedRouteParameter, OrdinaryApiEndpoint, OrdinaryApiResolution,
        OrdinaryApiResolutionKind, RouteParameterDecodeError,
    },
    public_fare_catalog_service::PublicFareQueryEffects,
    public_fare_route::{PublicFareCatalogQuery, PublicFareRoute, PublicFareRouteStatusPort},
    public_fare_route_wire::{PublicFareReadMethod, PublicFareWireResponse},
    public_feature_read::PublicFeatureReadEffects,
    public_feature_route::{
        PublicFeatureReadMethod, PublicFeatureRouteResponse, read_public_feature_route,
    },
    public_leaderboard_read::PublicLeaderboardReadEffects,
    public_leaderboard_route::{
        PublicLeaderboardReadMethod, PublicLeaderboardWireResponse,
        read_public_terminal_leaderboard_route, read_public_vessel_leaderboard_route,
    },
    public_schedule_json::ScheduleWireError,
};

const FARE_CATALOG: &str = "getFareCatalog";
const FARE_QUOTE: &str = "quoteFare";
const PUBLIC_FEATURES: &str = "getPublicFeatures";
const TERMINAL_LEADERBOARD: &str = "getTerminalLeaderboard";
const VESSEL_LEADERBOARD: &str = "getVesselLeaderboard";
const WEATHER_ADVISORIES: &str = "getRouteWeatherAdvisories";

/// Already-decoded query shapes supplied by the existing ordinary request boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PublicNonWsfDispatchInput<'request> {
    pub fare_catalog_query: PublicFareCatalogQuery<'request>,
    pub leaderboard_period_query: PublicLeaderboardPeriodQuery<'request>,
}

impl PublicNonWsfDispatchInput<'_> {
    /// Construct the source defaults for routes without either query family.
    pub const fn without_query() -> Self {
        Self {
            fare_catalog_query: PublicFareCatalogQuery {
                arriving_terminal_id: None,
                departing_terminal_id: None,
                trip_date: None,
            },
            leaderboard_period_query: PublicLeaderboardPeriodQuery::Missing,
        }
    }
}

/// A nonterminal return to the installed ordinary router or component decoder.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PublicNonWsfDispatchHandoff {
    OrdinaryMiddleware,
    NotPublicNonWsf,
    RouteParameters(RouteParameterDecodeError),
    MissingRouteParameter(&'static str),
}

/// Exact existing route owner selected by one canonical public operation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PublicNonWsfRouteFamily {
    FareCatalog,
    FareQuote,
    Features,
    TerminalLeaderboard,
    VesselLeaderboard,
    WeatherAdvisories,
}

/// A canonical route ready for the installed anonymous middleware or a handoff.
pub enum PublicNonWsfDispatch<'request> {
    Route(PublicNonWsfRoute<'request>),
    Handoff(PublicNonWsfDispatchHandoff),
}

/// Every ordinary non-WSF public registration grouped by its actual route function.
pub enum PublicNonWsfRoute<'request> {
    FareCatalog(PublicFareCatalogDispatchRoute<'request>),
    FareQuote(PublicFareQuoteDispatchRoute),
    Features(PublicFeatureDispatchRoute),
    TerminalLeaderboard(PublicLeaderboardDispatchRoute<'request>),
    VesselLeaderboard(PublicLeaderboardDispatchRoute<'request>),
    WeatherAdvisories(PublicWeatherDispatchRoute),
}

impl PublicNonWsfRoute<'_> {
    /// Return the selected route family without consuming its typed input.
    pub const fn family(&self) -> PublicNonWsfRouteFamily {
        match self {
            Self::FareCatalog(_) => PublicNonWsfRouteFamily::FareCatalog,
            Self::FareQuote(_) => PublicNonWsfRouteFamily::FareQuote,
            Self::Features(_) => PublicNonWsfRouteFamily::Features,
            Self::TerminalLeaderboard(_) => PublicNonWsfRouteFamily::TerminalLeaderboard,
            Self::VesselLeaderboard(_) => PublicNonWsfRouteFamily::VesselLeaderboard,
            Self::WeatherAdvisories(_) => PublicNonWsfRouteFamily::WeatherAdvisories,
        }
    }

    /// Return the exact canonical operation retained by the ordinary resolver.
    pub const fn operation(&self) -> &'static PublicApiOperation {
        match self {
            Self::FareCatalog(route) => route.operation,
            Self::FareQuote(route) => route.operation,
            Self::Features(route) => route.operation,
            Self::TerminalLeaderboard(route) | Self::VesselLeaderboard(route) => route.operation,
            Self::WeatherAdvisories(route) => route.operation,
        }
    }
}

/// retain the admitted pair and transmission method
pub struct PublicWeatherDispatchRoute {
    operation: &'static PublicApiOperation,
    pub departing_id: String,
    pub arriving_id: String,
    pub head: bool,
}

/// One admitted fare-catalog read retaining the source query and GET/HEAD variant.
pub struct PublicFareCatalogDispatchRoute<'request> {
    operation: &'static PublicApiOperation,
    method: PublicFareReadMethod,
    query: PublicFareCatalogQuery<'request>,
}

/// Existing fare owner, effects, nested rate input, and final status source.
pub struct PublicFareExecution<'owner, 'status, E, S> {
    pub owner: &'owner PublicFareRoute,
    pub effects: Arc<E>,
    pub trusted_partition: IpPartition,
    pub now_ms: u64,
    pub status: &'status mut S,
}

impl PublicFareCatalogDispatchRoute<'_> {
    /// Preserve the registered GET/HEAD response branch for the transport owner.
    pub const fn method(&self) -> PublicFareReadMethod {
        self.method
    }

    /// Execute the existing fare owner with its nested trusted-partition limiter.
    pub async fn execute<E, S>(
        self,
        execution: PublicFareExecution<'_, '_, E, S>,
    ) -> Result<PublicFareWireResponse, ScheduleWireError>
    where
        E: PublicFareQueryEffects + Send + 'static,
        S: PublicFareRouteStatusPort,
    {
        execution
            .owner
            .read_catalog(
                execution.effects,
                self.query,
                execution.trusted_partition,
                execution.now_ms,
                execution.status,
            )
            .await
    }
}

/// One admitted fare-quote registration whose body projection stays behind its limiter.
pub struct PublicFareQuoteDispatchRoute {
    operation: &'static PublicApiOperation,
}

impl PublicFareQuoteDispatchRoute {
    /// Execute the existing fare owner using the common decoder's JSON graph.
    pub async fn execute<J, E, S>(
        self,
        execution: PublicFareExecution<'_, '_, E, S>,
        json: &J,
        root: Option<J::Node>,
    ) -> Result<PublicFareWireResponse, ScheduleWireError>
    where
        J: Json,
        E: PublicFareQueryEffects + Send + 'static,
        S: PublicFareRouteStatusPort,
    {
        execution
            .owner
            .quote(
                execution.effects,
                json,
                root,
                execution.trusted_partition,
                execution.now_ms,
                execution.status,
            )
            .await
    }
}

/// One admitted public-feature read retaining the GET/HEAD transmission variant.
pub struct PublicFeatureDispatchRoute {
    operation: &'static PublicApiOperation,
    method: PublicFeatureReadMethod,
}

impl PublicFeatureDispatchRoute {
    /// Preserve the registered GET/HEAD response branch for the transport owner.
    pub const fn method(&self) -> PublicFeatureReadMethod {
        self.method
    }

    /// Execute the existing feature route after outer anonymous-read admission.
    pub async fn execute<E: PublicFeatureReadEffects>(
        self,
        effects: &mut E,
        status: impl FnOnce() -> WsfStatus,
    ) -> PublicFeatureRouteResponse {
        read_public_feature_route(effects, status).await
    }
}

/// One admitted public leaderboard read retaining its decoded entity and period query.
pub struct PublicLeaderboardDispatchRoute<'request> {
    operation: &'static PublicApiOperation,
    kind: PublicLeaderboardDispatchKind,
    method: PublicLeaderboardReadMethod,
    entity_id: String,
    period_query: PublicLeaderboardPeriodQuery<'request>,
}

/// Exact existing leaderboard route function selected by the canonical operation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PublicLeaderboardDispatchKind {
    Terminal,
    Vessel,
}

impl PublicLeaderboardDispatchRoute<'_> {
    /// Preserve the registered GET/HEAD response branch for the transport owner.
    pub const fn method(&self) -> PublicLeaderboardReadMethod {
        self.method
    }

    /// Execute only the terminal or vessel function selected by the canonical operation.
    pub async fn execute<E>(
        self,
        effects: &mut E,
        status: impl FnOnce() -> WsfStatus,
    ) -> Result<PublicLeaderboardWireResponse, ScheduleWireError>
    where
        E: PublicFeatureReadEffects + PublicLeaderboardReadEffects,
    {
        match self.kind {
            PublicLeaderboardDispatchKind::Terminal => {
                read_public_terminal_leaderboard_route(
                    &self.entity_id,
                    self.period_query,
                    effects,
                    status,
                )
                .await
            }
            PublicLeaderboardDispatchKind::Vessel => {
                read_public_vessel_leaderboard_route(
                    &self.entity_id,
                    self.period_query,
                    effects,
                    status,
                )
                .await
            }
        }
    }
}

/// Dispatch one sealed canonical public operation without owning an error response.
pub fn dispatch_public_nonwsf<'request>(
    resolution: &OrdinaryApiResolution<'_, '_>,
    input: PublicNonWsfDispatchInput<'request>,
) -> PublicNonWsfDispatch<'request> {
    let operation = match resolution.kind() {
        OrdinaryApiResolutionKind::Endpoint(OrdinaryApiEndpoint::Public(operation)) => operation,
        OrdinaryApiResolutionKind::Endpoint(OrdinaryApiEndpoint::Registered(_)) => {
            return PublicNonWsfDispatch::Handoff(PublicNonWsfDispatchHandoff::NotPublicNonWsf);
        }
        _ => {
            return PublicNonWsfDispatch::Handoff(PublicNonWsfDispatchHandoff::OrdinaryMiddleware);
        }
    };
    // Exact public metadata prevents this route family from acquiring bearer or paid authority.
    if operation.auth != AuthClass::Public || operation.rate != RateClass::AnonymousRead {
        return PublicNonWsfDispatch::Handoff(PublicNonWsfDispatchHandoff::OrdinaryMiddleware);
    }
    // Reject unrelated public contracts before their parameters reach this decoder owner.
    if !matches!(
        operation.operation_id,
        FARE_CATALOG | FARE_QUOTE | PUBLIC_FEATURES | TERMINAL_LEADERBOARD | VESSEL_LEADERBOARD
            | WEATHER_ADVISORIES
    ) {
        return PublicNonWsfDispatch::Handoff(PublicNonWsfDispatchHandoff::NotPublicNonWsf);
    }
    let parameters = match resolution.decode_parameters() {
        Ok(parameters) => parameters,
        Err(error) => {
            return PublicNonWsfDispatch::Handoff(PublicNonWsfDispatchHandoff::RouteParameters(
                error,
            ));
        }
    };
    dispatch_public_operation(
        operation,
        resolution.ingress().request().method,
        &parameters,
        input,
    )
}

/// Bind one recognized public operation to its actual typed route function.
fn dispatch_public_operation<'request>(
    operation: &'static PublicApiOperation,
    method: &str,
    parameters: &[DecodedRouteParameter<'_>],
    input: PublicNonWsfDispatchInput<'request>,
) -> PublicNonWsfDispatch<'request> {
    let read_method = read_method(method);
    let leaderboard_method = leaderboard_method(method);
    let route = match operation.operation_id {
        FARE_CATALOG => PublicNonWsfRoute::FareCatalog(PublicFareCatalogDispatchRoute {
            operation,
            method: read_method,
            query: input.fare_catalog_query,
        }),
        FARE_QUOTE => PublicNonWsfRoute::FareQuote(PublicFareQuoteDispatchRoute { operation }),
        PUBLIC_FEATURES => PublicNonWsfRoute::Features(PublicFeatureDispatchRoute {
            operation,
            method: feature_method(method),
        }),
        TERMINAL_LEADERBOARD => {
            let entity_id = match parameter(parameters, "terminalId") {
                Ok(entity_id) => entity_id,
                Err(handoff) => return PublicNonWsfDispatch::Handoff(handoff),
            };
            PublicNonWsfRoute::TerminalLeaderboard(PublicLeaderboardDispatchRoute {
                operation,
                kind: PublicLeaderboardDispatchKind::Terminal,
                method: leaderboard_method,
                entity_id,
                period_query: input.leaderboard_period_query,
            })
        }
        VESSEL_LEADERBOARD => {
            let entity_id = match parameter(parameters, "vesselId") {
                Ok(entity_id) => entity_id,
                Err(handoff) => return PublicNonWsfDispatch::Handoff(handoff),
            };
            PublicNonWsfRoute::VesselLeaderboard(PublicLeaderboardDispatchRoute {
                operation,
                kind: PublicLeaderboardDispatchKind::Vessel,
                method: leaderboard_method,
                entity_id,
                period_query: input.leaderboard_period_query,
            })
        }
        WEATHER_ADVISORIES => {
            let departing_id = match parameter(parameters, "departingId") {
                Ok(id) => id,
                Err(handoff) => return PublicNonWsfDispatch::Handoff(handoff),
            };
            let arriving_id = match parameter(parameters, "arrivingId") {
                Ok(id) => id,
                Err(handoff) => return PublicNonWsfDispatch::Handoff(handoff),
            };
            PublicNonWsfRoute::WeatherAdvisories(PublicWeatherDispatchRoute {
                operation,
                departing_id,
                arriving_id,
                head: method == "HEAD"
            })
        }
        _ => return PublicNonWsfDispatch::Handoff(PublicNonWsfDispatchHandoff::NotPublicNonWsf),
    };
    PublicNonWsfDispatch::Route(route)
}

/// Copy one decoded path component rather than its encoded request spelling.
fn parameter(
    parameters: &[DecodedRouteParameter<'_>],
    name: &'static str,
) -> Result<String, PublicNonWsfDispatchHandoff> {
    parameters
        .iter()
        .find(|parameter| parameter.name == name)
        .map(|parameter| parameter.value.to_string())
        .ok_or(PublicNonWsfDispatchHandoff::MissingRouteParameter(name))
}

/// Project one already-matched fare GET or implicit HEAD registration.
fn read_method(method: &str) -> PublicFareReadMethod {
    match method {
        "HEAD" => PublicFareReadMethod::Head,
        _ => PublicFareReadMethod::Get,
    }
}

/// Project one already-matched feature GET or implicit HEAD registration.
fn feature_method(method: &str) -> PublicFeatureReadMethod {
    match method {
        "HEAD" => PublicFeatureReadMethod::Head,
        _ => PublicFeatureReadMethod::Get,
    }
}

/// Project one already-matched leaderboard GET or implicit HEAD registration.
fn leaderboard_method(method: &str) -> PublicLeaderboardReadMethod {
    match method {
        "HEAD" => PublicLeaderboardReadMethod::Head,
        _ => PublicLeaderboardReadMethod::Get,
    }
}

#[cfg(test)]
#[path = "public_nonwsf_dispatch_tests.rs"]
mod tests;
