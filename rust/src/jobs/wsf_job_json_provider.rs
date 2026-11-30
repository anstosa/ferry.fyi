//! Bind closed WSF job endpoints to provider custody and decoded projections.

use std::fmt;

use js_json_text::Json;

use super::{
    wsf_camera_refresh::WsfCamerasResponse,
    wsf_capacity_refresh::WsfCapacityTerminal,
    wsf_fare_endpoint::{
        WsfFareAdapterSourceValue, WsfFareEndpoint, WsfFareEndpointCompletion,
        WsfFareEndpointError, WsfFareEndpointOutcome, WsfFareEndpointProjection,
        WsfFareInvalidSource, WsfFareSourceFallback,
    },
    wsf_json_provider::{
        WsfJsonBodyDelivery, WsfJsonBodyReceipt, WsfJsonDelivery, WsfJsonDeliveryError,
        WsfJsonFailure, WsfJsonHeaderFailure, WsfJsonHeaderOutcome, WsfJsonProvider,
        WsfJsonReceipt, WsfJsonRequest, WsfJsonRequestStarted, WsfJsonStartError, WsfJsonStatus,
        WsfJsonTimeout, WsfJsonTransport,
    },
    wsf_json_shape::WsfJsonShapeError,
    wsf_metadata_json::{
        WSF_CAMERAS_URL, WSF_TERMINAL_CACHE_URL, WSF_TERMINAL_VERBOSE_URL, WSF_VESSEL_CACHE_URL,
        WSF_VESSEL_VERBOSE_URL, project_wsf_cameras, project_wsf_verbose_terminals,
        project_wsf_verbose_vessels,
    },
    wsf_normal_route_vessels::WsfNormalRouteSchedule,
    wsf_route_refresh::{WsfRouteDetails, WsfRouteMate},
    wsf_schedule_pair_refresh::WsfScheduleResponse,
    wsf_schedule_refresh::WsfScheduleValidRange,
    wsf_schedule_route_json::{
        project_wsf_normal_route_id, project_wsf_normal_route_schedule, project_wsf_route_details,
        project_wsf_route_mates, project_wsf_schedule_cache_flush_date,
        project_wsf_schedule_response, project_wsf_schedule_valid_range, wsf_route_details_url,
        wsf_schedule_cache_flush_url, wsf_schedule_pair_url, wsf_schedule_valid_range_url,
        wsf_terminals_and_mates_url,
    },
    wsf_short_refresh_json::{
        WSF_CAPACITY_URL, WSF_VESSEL_LOCATIONS_URL, WsfVesselLocation, project_wsf_capacity,
        project_wsf_vessel_locations,
    },
    wsf_terminal_refresh::WsfVerboseTerminal,
    wsf_vessel_metadata_refresh::WsfVerboseVessel,
};

/// Name every JSON endpoint admitted by the held WSF jobs.
#[derive(Debug, PartialEq)]
pub enum WsfJobJsonEndpoint {
    ScheduleCacheFlush,
    ScheduleValidRange,
    SchedulePair {
        date: String,
        departing_terminal_id: String,
        arriving_terminal_id: String,
    },
    NormalRouteSchedule {
        date: String,
        departing_terminal_id: String,
        arriving_terminal_id: String,
        route_id: f64,
    },
    TerminalsAndMates {
        date: String,
    },
    NormalRouteId {
        date: String,
        departing_terminal_id: String,
        arriving_terminal_id: String,
    },
    RouteDetails {
        date: String,
        departing_terminal_id: String,
        arriving_terminal_id: String,
    },
    Cameras,
    VesselCacheFlush,
    VerboseVessels,
    TerminalCacheFlush,
    VerboseTerminals,
    Capacity,
    VesselLocations,
    Fare(Box<WsfFareEndpoint>),
}

/// Identify the dynamic endpoint component that violated its caller contract.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WsfJobJsonEndpointField {
    Date,
    DepartingTerminalId,
    ArrivingTerminalId,
}

/// Reject dynamic data that could normalize into a different physical endpoint.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WsfJobJsonEndpointError {
    field: WsfJobJsonEndpointField,
}

impl WsfJobJsonEndpointError {
    /// Return the invalid dynamic component without retaining its contents.
    pub const fn field(&self) -> WsfJobJsonEndpointField {
        self.field
    }
}

enum WsfJobRawUrl {
    Static(&'static str),
    Owned(String),
}

impl WsfJobRawUrl {
    /// Borrow either a canonical static URL or its one dynamic allocation.
    fn as_str(&self) -> &str {
        match self {
            Self::Static(value) => value,
            Self::Owned(value) => value,
        }
    }
}

impl WsfJobJsonEndpoint {
    /// Bind one closed fare endpoint without enlarging the accepted endpoint enum.
    pub fn fare(endpoint: WsfFareEndpoint) -> Self {
        Self::Fare(Box::new(endpoint))
    }

    /// Enforce the canonical current date and numeric terminal-ID call patterns.
    fn validate(&self) -> Result<(), WsfJobJsonEndpointError> {
        match self {
            Self::SchedulePair {
                date,
                departing_terminal_id,
                arriving_terminal_id,
            }
            | Self::NormalRouteSchedule {
                date,
                departing_terminal_id,
                arriving_terminal_id,
                ..
            }
            | Self::NormalRouteId {
                date,
                departing_terminal_id,
                arriving_terminal_id,
            }
            | Self::RouteDetails {
                date,
                departing_terminal_id,
                arriving_terminal_id,
            } => {
                validate_date(date)?;
                validate_terminal_id(
                    departing_terminal_id,
                    WsfJobJsonEndpointField::DepartingTerminalId,
                )?;
                validate_terminal_id(
                    arriving_terminal_id,
                    WsfJobJsonEndpointField::ArrivingTerminalId,
                )
            }
            Self::TerminalsAndMates { date } => validate_date(date),
            Self::ScheduleCacheFlush
            | Self::ScheduleValidRange
            | Self::Cameras
            | Self::VesselCacheFlush
            | Self::VerboseVessels
            | Self::TerminalCacheFlush
            | Self::VerboseTerminals
            | Self::Capacity
            | Self::VesselLocations
            | Self::Fare(_) => Ok(()),
        }
    }

    /// Select only canonical accepted endpoint builders and constants.
    fn raw_url(&self) -> WsfJobRawUrl {
        match self {
            Self::ScheduleCacheFlush => WsfJobRawUrl::Static(wsf_schedule_cache_flush_url()),
            Self::ScheduleValidRange => WsfJobRawUrl::Static(wsf_schedule_valid_range_url()),
            Self::SchedulePair {
                date,
                departing_terminal_id,
                arriving_terminal_id,
            } => WsfJobRawUrl::Owned(wsf_schedule_pair_url(
                date,
                departing_terminal_id,
                arriving_terminal_id,
            )),
            Self::NormalRouteSchedule {
                date,
                departing_terminal_id,
                arriving_terminal_id,
                ..
            } => WsfJobRawUrl::Owned(wsf_schedule_pair_url(
                date,
                departing_terminal_id,
                arriving_terminal_id,
            )),
            Self::TerminalsAndMates { date } => {
                WsfJobRawUrl::Owned(wsf_terminals_and_mates_url(date))
            }
            Self::NormalRouteId {
                date,
                departing_terminal_id,
                arriving_terminal_id,
            } => WsfJobRawUrl::Owned(wsf_route_details_url(
                date,
                departing_terminal_id,
                arriving_terminal_id,
            )),
            Self::RouteDetails {
                date,
                departing_terminal_id,
                arriving_terminal_id,
            } => WsfJobRawUrl::Owned(wsf_route_details_url(
                date,
                departing_terminal_id,
                arriving_terminal_id,
            )),
            Self::Cameras => WsfJobRawUrl::Static(WSF_CAMERAS_URL),
            Self::VesselCacheFlush => WsfJobRawUrl::Static(WSF_VESSEL_CACHE_URL),
            Self::VerboseVessels => WsfJobRawUrl::Static(WSF_VESSEL_VERBOSE_URL),
            Self::TerminalCacheFlush => WsfJobRawUrl::Static(WSF_TERMINAL_CACHE_URL),
            Self::VerboseTerminals => WsfJobRawUrl::Static(WSF_TERMINAL_VERBOSE_URL),
            Self::Capacity => WsfJobRawUrl::Static(WSF_CAPACITY_URL),
            Self::VesselLocations => WsfJobRawUrl::Static(WSF_VESSEL_LOCATIONS_URL),
            Self::Fare(_) => unreachable!("fare URLs require their typed validation result"),
        }
    }

    /// Validate the selected endpoint and retain only its canonical URL.
    fn validated_raw_url(&self) -> Result<WsfJobRawUrl, WsfJobJsonLocalStartFailure> {
        // fare owns its richer totals and dynamic-field validation evidence
        if let Self::Fare(endpoint) = self {
            return endpoint
                .validated_url()
                .map(|url| match url {
                    std::borrow::Cow::Borrowed(value) => WsfJobRawUrl::Static(value),
                    std::borrow::Cow::Owned(value) => WsfJobRawUrl::Owned(value),
                })
                .map_err(WsfJobJsonLocalStartFailure::FareEndpoint);
        }
        self.validate()
            .map_err(WsfJobJsonLocalStartFailure::Endpoint)?;
        Ok(self.raw_url())
    }
}

/// Carry one decoded JSON view and its parser-selected root node.
pub struct WsfJobJsonDocument<J: Json> {
    json: J,
    root: J::Node,
}

impl<J: Json> WsfJobJsonDocument<J> {
    /// Construct one decoded document without selecting a parser implementation.
    pub const fn new(json: J, root: J::Node) -> Self {
        Self { json, root }
    }

    /// Move the borrowed view into the immediate projection boundary.
    fn into_parts(self) -> (J, J::Node) {
        (self.json, self.root)
    }
}

/// Decode JSON syntax into a view that may borrow the response bytes.
pub trait WsfJobJsonParser {
    type Error;
    type Node: Copy;
    type View<'body>: Json<Node = Self::Node>;

    /// Decode syntax only; endpoint-specific shape projection remains in the facade.
    fn decode<'body>(
        &mut self,
        bytes: &'body [u8],
    ) -> Result<WsfJobJsonDocument<Self::View<'body>>, Self::Error>;
}

/// Return the endpoint-specific owned value expected by its held job.
#[derive(Debug, PartialEq)]
pub enum WsfJobJsonValue {
    ScheduleCacheFlush(f64),
    ScheduleValidRange(Option<WsfScheduleValidRange>),
    SchedulePair(Option<WsfScheduleResponse>),
    NormalRouteSchedule(Option<WsfNormalRouteSchedule>),
    TerminalsAndMates(Option<Vec<WsfRouteMate>>),
    NormalRouteId(Option<String>),
    RouteDetails(Option<WsfRouteDetails>),
    Cameras(Option<WsfCamerasResponse>),
    VesselCacheFlush(f64),
    VerboseVessels(Option<Vec<WsfVerboseVessel>>),
    TerminalCacheFlush(f64),
    VerboseTerminals(Option<Vec<WsfVerboseTerminal>>),
    Capacity(Option<Vec<WsfCapacityTerminal>>),
    VesselLocations(Option<Vec<WsfVesselLocation>>),
    Fare(WsfFareAdapterSourceValue),
    FareFallback(WsfFareSourceFallback),
}

/// Separate provider unavailability from valid JSON with invalid job shape.
#[derive(Debug, PartialEq)]
pub enum WsfJobJsonOutcome<F> {
    Value(WsfJobJsonValue),
    Unavailable {
        fallback: WsfJobJsonValue,
        failure: F,
    },
    InvalidShape(WsfJsonShapeError),
    SourceUnavailable {
        fallback: WsfFareSourceFallback,
    },
    InvalidSource(WsfFareInvalidSource),
}

/// Bind one exact endpoint to its typed terminal outcome.
#[derive(Debug, PartialEq)]
pub struct WsfJobJsonCompletion<F> {
    endpoint: WsfJobJsonEndpoint,
    outcome: WsfJobJsonOutcome<F>,
}

impl<F> WsfJobJsonCompletion<F> {
    /// Borrow the endpoint selected before physical handoff.
    pub const fn endpoint(&self) -> &WsfJobJsonEndpoint {
        &self.endpoint
    }

    /// Borrow the typed value, source failure, or job-shape failure.
    pub const fn outcome(&self) -> &WsfJobJsonOutcome<F> {
        &self.outcome
    }

    /// Return endpoint association and outcome without cloning either.
    pub fn into_parts(self) -> (WsfJobJsonEndpoint, WsfJobJsonOutcome<F>) {
        (self.endpoint, self.outcome)
    }

    /// Change only the typed failure carried by an unavailable completion.
    pub fn map_failure<G>(self, map: impl FnOnce(F) -> G) -> WsfJobJsonCompletion<G> {
        let outcome = match self.outcome {
            WsfJobJsonOutcome::Value(value) => WsfJobJsonOutcome::Value(value),
            WsfJobJsonOutcome::Unavailable { fallback, failure } => {
                WsfJobJsonOutcome::Unavailable {
                    fallback,
                    failure: map(failure),
                }
            }
            WsfJobJsonOutcome::InvalidShape(source) => WsfJobJsonOutcome::InvalidShape(source),
            WsfJobJsonOutcome::SourceUnavailable { fallback } => {
                WsfJobJsonOutcome::SourceUnavailable { fallback }
            }
            WsfJobJsonOutcome::InvalidSource(source) => WsfJobJsonOutcome::InvalidSource(source),
        };
        WsfJobJsonCompletion {
            endpoint: self.endpoint,
            outcome,
        }
    }

    /// Narrow one endpoint-bound common completion into the fare actor contract.
    pub fn into_fare(self) -> Result<WsfFareEndpointCompletion<F>, Box<Self>> {
        let Self { endpoint, outcome } = self;
        let WsfJobJsonEndpoint::Fare(endpoint) = endpoint else {
            return Err(Box::new(Self { endpoint, outcome }));
        };
        let outcome = match outcome {
            WsfJobJsonOutcome::Value(WsfJobJsonValue::Fare(value)) => {
                WsfFareEndpointOutcome::Value(value)
            }
            WsfJobJsonOutcome::Unavailable {
                fallback: WsfJobJsonValue::FareFallback(fallback),
                failure,
            } => WsfFareEndpointOutcome::Unavailable {
                fallback,
                failure: Some(failure),
            },
            WsfJobJsonOutcome::SourceUnavailable { fallback } => {
                WsfFareEndpointOutcome::Unavailable {
                    fallback,
                    failure: None,
                }
            }
            WsfJobJsonOutcome::InvalidSource(error) => WsfFareEndpointOutcome::InvalidSource(error),
            outcome => {
                return Err(Box::new(Self {
                    endpoint: WsfJobJsonEndpoint::Fare(endpoint),
                    outcome,
                }));
            }
        };
        Ok(WsfFareEndpointCompletion::new(*endpoint, outcome))
    }
}

/// Carry endpoint ownership back from a local pre-handoff start failure.
#[derive(Debug, PartialEq)]
pub struct WsfJobJsonStartFailure {
    endpoint: WsfJobJsonEndpoint,
    source: WsfJobJsonLocalStartFailure,
}

/// Preserve local validation and identity failures without inventing source fallback.
#[derive(Debug, Eq, PartialEq)]
pub enum WsfJobJsonLocalStartFailure {
    Endpoint(WsfJobJsonEndpointError),
    FareEndpoint(WsfFareEndpointError),
    Request(super::wsf_json_provider::WsfJsonRequestError),
    RequestIdentityExhausted,
}

impl WsfJobJsonStartFailure {
    /// Borrow the endpoint whose physical handoff was refused.
    pub const fn endpoint(&self) -> &WsfJobJsonEndpoint {
        &self.endpoint
    }

    /// Borrow the exact provider start failure.
    pub const fn source(&self) -> &WsfJobJsonLocalStartFailure {
        &self.source
    }

    /// Return the refused endpoint and typed provider failure.
    pub fn into_parts(self) -> (WsfJobJsonEndpoint, WsfJobJsonLocalStartFailure) {
        (self.endpoint, self.source)
    }
}

/// Bind the endpoint to provider header-delivery authority.
pub struct WsfJobJsonReceipt {
    endpoint: WsfJobJsonEndpoint,
    receipt: WsfJsonReceipt,
}

impl fmt::Debug for WsfJobJsonReceipt {
    /// Expose endpoint association without provider generation authority.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("WsfJobJsonReceipt")
            .field("endpoint", &self.endpoint)
            .finish()
    }
}

/// Bind the same endpoint to admitted response-body authority.
pub struct WsfJobJsonBodyReceipt {
    endpoint: WsfJobJsonEndpoint,
    receipt: WsfJsonBodyReceipt,
}

impl fmt::Debug for WsfJobJsonBodyReceipt {
    /// Expose endpoint association without provider generation authority.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("WsfJobJsonBodyReceipt")
            .field("endpoint", &self.endpoint)
            .finish()
    }
}

/// Return a move-only receipt beside a rejected deferred delivery.
#[derive(Debug)]
pub struct WsfJobJsonDeliveryRejection<R> {
    source: WsfJsonDeliveryError,
    receipt: R,
}

impl<R> WsfJobJsonDeliveryRejection<R> {
    /// Return the exact foreign-or-replayed rejection category.
    pub const fn source(&self) -> WsfJsonDeliveryError {
        self.source
    }

    /// Restore caller custody of the rejected receipt.
    pub fn into_parts(self) -> (WsfJsonDeliveryError, R) {
        (self.source, self.receipt)
    }
}

/// Return either a terminal header fallback or endpoint-bound body custody.
#[derive(Debug)]
pub enum WsfJobJsonHeaderOutcome<E> {
    Completion(WsfJobJsonCompletion<WsfJsonHeaderFailure<E>>),
    Body(WsfJobJsonBodyReceipt),
}

/// Return physical custody or the source fallback for definite transport refusal.
#[derive(Debug, PartialEq)]
pub enum WsfJobJsonStartOutcome<E> {
    Started(WsfJsonRequestStarted),
    Unavailable(WsfJobJsonCompletion<WsfJsonStartError<E>>),
}

/// Supply synchronous custody transfer with an endpoint-bound receipt.
pub trait WsfJobJsonTransport {
    type Error: 'static;

    /// Accept one physical request or return the exact supplied receipt with definite refusal.
    ///
    /// `Ok(())` transfers receipt custody after this call returns. The runtime schedules the
    /// request timeout, retains it through headers and the awaited body, and clears it exactly
    /// once immediately before a terminal transport, timeout, or body delivery. An uncertain
    /// already-accepted attempt must stay on the receipt delivery path rather than returning
    /// `Err` or starting an automatic retry.
    ///
    /// Returning any earlier receipt violates this trusted runtime boundary's custody contract.
    fn start_wsf_job_json(
        &mut self,
        request: WsfJsonRequest,
        receipt: WsfJobJsonReceipt,
    ) -> Result<(), WsfJobJsonTransportRejection<Self::Error>>;
}

/// Restore the supplied receipt when no physical handoff occurred.
pub struct WsfJobJsonTransportRejection<E> {
    source: E,
    receipt: WsfJobJsonReceipt,
}

impl<E> WsfJobJsonTransportRejection<E> {
    /// Construct a definite local refusal with the unaccepted receipt.
    pub const fn new(source: E, receipt: WsfJobJsonReceipt) -> Self {
        Self { source, receipt }
    }

    /// Return the transport error and unaccepted receipt.
    pub fn into_parts(self) -> (E, WsfJobJsonReceipt) {
        (self.source, self.receipt)
    }
}

struct EndpointBindingTransport<'a, T> {
    endpoint: Option<WsfJobJsonEndpoint>,
    rejected_endpoint: Option<WsfJobJsonEndpoint>,
    transport: &'a mut T,
}

impl<T: WsfJobJsonTransport> WsfJsonTransport for EndpointBindingTransport<'_, T> {
    type Error = T::Error;

    /// Bind endpoint ownership at the same physical handoff as provider authority.
    fn start_wsf_json(
        &mut self,
        request: WsfJsonRequest,
        receipt: WsfJsonReceipt,
    ) -> Result<(), Self::Error> {
        let endpoint = self
            .endpoint
            .take()
            .expect("endpoint binding transport is single-use");
        let receipt = WsfJobJsonReceipt { endpoint, receipt };
        match self.transport.start_wsf_job_json(request, receipt) {
            Ok(()) => Ok(()),
            Err(rejection) => {
                let (source, receipt) = rejection.into_parts();
                self.rejected_endpoint = Some(receipt.endpoint);
                Err(source)
            }
        }
    }
}

/// Own common provider state and expose only closed job endpoints.
pub struct WsfJobJsonProvider {
    provider: WsfJsonProvider,
}

impl WsfJobJsonProvider {
    /// Construct initial common provider status with no active requests.
    pub fn new() -> Self {
        Self {
            provider: WsfJsonProvider::new(),
        }
    }

    /// Return the shared core, offline, and warming status snapshot.
    pub const fn status(&self) -> WsfJsonStatus {
        self.provider.status()
    }

    /// Preserve explicit core-readiness mutation outside response projection.
    pub fn set_core_ready(&mut self, ready: bool) {
        self.provider.set_core_ready(ready);
    }

    /// Preserve explicit warming mutation outside response projection.
    pub fn set_warming(&mut self, warming: bool) {
        self.provider.set_warming(warming);
    }

    /// Return every accepted request still awaiting headers or body completion.
    pub fn pending_requests(&self) -> usize {
        self.provider.pending_requests()
    }

    /// Start one canonical endpoint and bind it to physical transport custody.
    pub fn start<T: WsfJobJsonTransport>(
        &mut self,
        transport: &mut T,
        endpoint: WsfJobJsonEndpoint,
        access_code: &str,
        timeout: WsfJsonTimeout,
    ) -> Result<WsfJobJsonStartOutcome<T::Error>, WsfJobJsonStartFailure> {
        // reject path-changing dynamic values before common provider state is touched
        let raw_url = match endpoint.validated_raw_url() {
            Ok(raw_url) => raw_url,
            Err(source) => return Err(WsfJobJsonStartFailure { endpoint, source }),
        };
        let mut binding = EndpointBindingTransport {
            endpoint: Some(endpoint),
            rejected_endpoint: None,
            transport,
        };
        let result = self
            .provider
            .start(&mut binding, raw_url.as_str(), access_code, timeout);
        match result {
            Ok(started) => Ok(WsfJobJsonStartOutcome::Started(started)),
            Err(source) => {
                let endpoint = binding
                    .rejected_endpoint
                    .take()
                    .or_else(|| binding.endpoint.take())
                    .expect("failed start retains endpoint custody");
                match source {
                    WsfJsonStartError::Transport(source) => {
                        let fallback = unavailable_value(&endpoint);
                        Ok(WsfJobJsonStartOutcome::Unavailable(WsfJobJsonCompletion {
                            endpoint,
                            outcome: WsfJobJsonOutcome::Unavailable {
                                fallback,
                                failure: WsfJsonStartError::Transport(source),
                            },
                        }))
                    }
                    WsfJsonStartError::Request(source) => Err(WsfJobJsonStartFailure {
                        endpoint,
                        source: WsfJobJsonLocalStartFailure::Request(source),
                    }),
                    WsfJsonStartError::RequestIdentityExhausted => Err(WsfJobJsonStartFailure {
                        endpoint,
                        source: WsfJobJsonLocalStartFailure::RequestIdentityExhausted,
                    }),
                }
            }
        }
    }

    /// Settle headers without allowing the caller to replace the bound endpoint.
    pub fn deliver_headers<E>(
        &mut self,
        receipt: WsfJobJsonReceipt,
        delivery: WsfJsonDelivery<E>,
    ) -> Result<WsfJobJsonHeaderOutcome<E>, WsfJobJsonDeliveryRejection<WsfJobJsonReceipt>> {
        let WsfJobJsonReceipt { endpoint, receipt } = receipt;
        match self.provider.deliver_headers(&receipt, delivery) {
            Err(source) => Err(WsfJobJsonDeliveryRejection {
                source,
                receipt: WsfJobJsonReceipt { endpoint, receipt },
            }),
            Ok(WsfJsonHeaderOutcome::Unavailable(failure)) => {
                let fallback = unavailable_value(&endpoint);
                Ok(WsfJobJsonHeaderOutcome::Completion(WsfJobJsonCompletion {
                    endpoint,
                    outcome: WsfJobJsonOutcome::Unavailable { fallback, failure },
                }))
            }
            Ok(WsfJsonHeaderOutcome::Body(receipt)) => {
                Ok(WsfJobJsonHeaderOutcome::Body(WsfJobJsonBodyReceipt {
                    endpoint,
                    receipt,
                }))
            }
        }
    }

    /// Decode syntax, project the bound shape, and preserve typed source failures.
    pub fn deliver_body<'body, E, P, Body>(
        &mut self,
        receipt: WsfJobJsonBodyReceipt,
        delivery: WsfJsonBodyDelivery<E>,
        body: Body,
        parser: &mut P,
    ) -> Result<
        WsfJobJsonCompletion<WsfJsonFailure<'body, E, P::Error>>,
        WsfJobJsonDeliveryRejection<WsfJobJsonBodyReceipt>,
    >
    where
        P: WsfJobJsonParser,
        Body: FnOnce() -> &'body [u8],
    {
        let WsfJobJsonBodyReceipt { endpoint, receipt } = receipt;
        let outcome = self.provider.deliver_body(
            &receipt,
            delivery,
            body,
            |bytes| -> Result<WsfJobJsonProjection, P::Error> {
                let document = parser.decode(bytes)?;
                let (json, root) = document.into_parts();
                Ok(project_value(&endpoint, &json, root))
            },
        );
        match outcome {
            Err(source) => Err(WsfJobJsonDeliveryRejection {
                source,
                receipt: WsfJobJsonBodyReceipt { endpoint, receipt },
            }),
            Ok(super::wsf_json_provider::WsfJsonOutcome::Value(projection)) => {
                let outcome = match projection {
                    WsfJobJsonProjection::Value(value) => WsfJobJsonOutcome::Value(value),
                    WsfJobJsonProjection::InvalidShape(source) => {
                        WsfJobJsonOutcome::InvalidShape(source)
                    }
                    WsfJobJsonProjection::SourceUnavailable(fallback) => {
                        WsfJobJsonOutcome::SourceUnavailable { fallback }
                    }
                    WsfJobJsonProjection::InvalidSource(source) => {
                        WsfJobJsonOutcome::InvalidSource(source)
                    }
                };
                Ok(WsfJobJsonCompletion { endpoint, outcome })
            }
            Ok(super::wsf_json_provider::WsfJsonOutcome::Unavailable(failure)) => {
                let fallback = unavailable_value(&endpoint);
                Ok(WsfJobJsonCompletion {
                    endpoint,
                    outcome: WsfJobJsonOutcome::Unavailable { fallback, failure },
                })
            }
        }
    }
}

impl Default for WsfJobJsonProvider {
    /// Construct the source-compatible initial provider status.
    fn default() -> Self {
        Self::new()
    }
}

/// Preserve endpoint projection categories after syntax decoding succeeds.
enum WsfJobJsonProjection {
    Value(WsfJobJsonValue),
    InvalidShape(WsfJsonShapeError),
    SourceUnavailable(WsfFareSourceFallback),
    InvalidSource(WsfFareInvalidSource),
}

/// Project one decoded root with the endpoint fixed at physical handoff.
fn project_value<J: Json>(
    endpoint: &WsfJobJsonEndpoint,
    json: &J,
    root: J::Node,
) -> WsfJobJsonProjection {
    // fare projection owns source-unavailable and invalid-source categories
    if let WsfJobJsonEndpoint::Fare(endpoint) = endpoint {
        return match endpoint.project(json, root) {
            WsfFareEndpointProjection::Value(value) => {
                WsfJobJsonProjection::Value(WsfJobJsonValue::Fare(value))
            }
            WsfFareEndpointProjection::Unavailable(fallback) => {
                WsfJobJsonProjection::SourceUnavailable(fallback)
            }
            WsfFareEndpointProjection::InvalidSource(source) => {
                WsfJobJsonProjection::InvalidSource(source)
            }
        };
    }
    match project_non_fare_value(endpoint, json, root) {
        Ok(value) => WsfJobJsonProjection::Value(value),
        Err(source) => WsfJobJsonProjection::InvalidShape(source),
    }
}

/// Preserve the prior twelve endpoint projections without fare categorization.
fn project_non_fare_value<J: Json>(
    endpoint: &WsfJobJsonEndpoint,
    json: &J,
    root: J::Node,
) -> Result<WsfJobJsonValue, WsfJsonShapeError> {
    match endpoint {
        WsfJobJsonEndpoint::ScheduleCacheFlush => project_wsf_schedule_cache_flush_date(json, root)
            .map(WsfJobJsonValue::ScheduleCacheFlush),
        WsfJobJsonEndpoint::ScheduleValidRange => {
            project_wsf_schedule_valid_range(json, root).map(WsfJobJsonValue::ScheduleValidRange)
        }
        WsfJobJsonEndpoint::SchedulePair { .. } => {
            project_wsf_schedule_response(json, root).map(WsfJobJsonValue::SchedulePair)
        }
        WsfJobJsonEndpoint::NormalRouteSchedule { route_id, .. } => {
            project_wsf_normal_route_schedule(json, root, *route_id)
                .map(WsfJobJsonValue::NormalRouteSchedule)
        }
        WsfJobJsonEndpoint::TerminalsAndMates { .. } => {
            project_wsf_route_mates(json, root).map(WsfJobJsonValue::TerminalsAndMates)
        }
        WsfJobJsonEndpoint::NormalRouteId { .. } => {
            project_wsf_normal_route_id(json, root).map(WsfJobJsonValue::NormalRouteId)
        }
        WsfJobJsonEndpoint::RouteDetails { .. } => {
            project_wsf_route_details(json, root).map(WsfJobJsonValue::RouteDetails)
        }
        WsfJobJsonEndpoint::Cameras => {
            project_wsf_cameras(json, root).map(WsfJobJsonValue::Cameras)
        }
        WsfJobJsonEndpoint::VesselCacheFlush => {
            project_wsf_schedule_cache_flush_date(json, root).map(WsfJobJsonValue::VesselCacheFlush)
        }
        WsfJobJsonEndpoint::VerboseVessels => {
            project_wsf_verbose_vessels(json, root).map(WsfJobJsonValue::VerboseVessels)
        }
        WsfJobJsonEndpoint::TerminalCacheFlush => project_wsf_schedule_cache_flush_date(json, root)
            .map(WsfJobJsonValue::TerminalCacheFlush),
        WsfJobJsonEndpoint::VerboseTerminals => {
            project_wsf_verbose_terminals(json, root).map(WsfJobJsonValue::VerboseTerminals)
        }
        WsfJobJsonEndpoint::Capacity => {
            project_wsf_capacity(json, root).map(WsfJobJsonValue::Capacity)
        }
        WsfJobJsonEndpoint::VesselLocations => {
            project_wsf_vessel_locations(json, root).map(WsfJobJsonValue::VesselLocations)
        }
        WsfJobJsonEndpoint::Fare(_) => unreachable!("fare projection is handled before this match"),
    }
}

/// Return each source's unavailable value without hiding its provider failure.
fn unavailable_value(endpoint: &WsfJobJsonEndpoint) -> WsfJobJsonValue {
    match endpoint {
        WsfJobJsonEndpoint::ScheduleCacheFlush => WsfJobJsonValue::ScheduleCacheFlush(0.0),
        WsfJobJsonEndpoint::ScheduleValidRange => WsfJobJsonValue::ScheduleValidRange(None),
        WsfJobJsonEndpoint::SchedulePair { .. } => WsfJobJsonValue::SchedulePair(None),
        WsfJobJsonEndpoint::NormalRouteSchedule { .. } => {
            WsfJobJsonValue::NormalRouteSchedule(None)
        }
        WsfJobJsonEndpoint::TerminalsAndMates { .. } => WsfJobJsonValue::TerminalsAndMates(None),
        WsfJobJsonEndpoint::NormalRouteId { .. } => WsfJobJsonValue::NormalRouteId(None),
        WsfJobJsonEndpoint::RouteDetails { .. } => WsfJobJsonValue::RouteDetails(None),
        WsfJobJsonEndpoint::Cameras => WsfJobJsonValue::Cameras(None),
        WsfJobJsonEndpoint::VesselCacheFlush => WsfJobJsonValue::VesselCacheFlush(0.0),
        WsfJobJsonEndpoint::VerboseVessels => WsfJobJsonValue::VerboseVessels(None),
        WsfJobJsonEndpoint::TerminalCacheFlush => WsfJobJsonValue::TerminalCacheFlush(0.0),
        WsfJobJsonEndpoint::VerboseTerminals => WsfJobJsonValue::VerboseTerminals(None),
        WsfJobJsonEndpoint::Capacity => WsfJobJsonValue::Capacity(None),
        WsfJobJsonEndpoint::VesselLocations => WsfJobJsonValue::VesselLocations(None),
        WsfJobJsonEndpoint::Fare(endpoint) => WsfJobJsonValue::FareFallback(endpoint.fallback()),
    }
}

/// Accept exactly the fixed-width WSF date emitted by current callers.
fn validate_date(value: &str) -> Result<(), WsfJobJsonEndpointError> {
    let bytes = value.as_bytes();
    // the fixed shape excludes every path, query, fragment, and dot-segment delimiter
    if bytes.len() != 10
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || bytes
            .iter()
            .enumerate()
            .any(|(index, byte)| index != 4 && index != 7 && !byte.is_ascii_digit())
    {
        return Err(WsfJobJsonEndpointError {
            field: WsfJobJsonEndpointField::Date,
        });
    }
    Ok(())
}

/// Accept only terminal IDs produced by current numeric cache identities.
fn validate_terminal_id(
    value: &str,
    field: WsfJobJsonEndpointField,
) -> Result<(), WsfJobJsonEndpointError> {
    // numeric IDs cannot add or normalize URL path segments
    if value.is_empty() || value.bytes().any(|byte| !byte.is_ascii_digit()) {
        return Err(WsfJobJsonEndpointError { field });
    }
    Ok(())
}
