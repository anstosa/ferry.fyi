//! Bind the exact paid address route to committed Places usage.

use super::{
    google_places_https::AccountedPlaces, production_http, request_codec::RequestCodec,
    sailing_recommendations_runtime as routes,
};
use ferry_application::{
    api::{
        fill_timing::FillTimingObservation,
        google_places_provider::{
            GooglePlacesBodyOutcome, GooglePlacesHttpRequest, GooglePlacesProviderEffects,
            GooglePlacesTelemetry, GooglePlacesTransportOutcome,
        },
        google_routes_provider::{
            GoogleRouteDestination, GoogleRouteResult, GoogleRoutesUsageEffects,
            GoogleRoutesUsageHandle, GoogleRoutesUsageOutcome,
        },
        paid_public_request_json::PaidPublicRequestJson,
        paid_public_routes::{AddressSuggestionRouteEffects, PaidPublicRouteStatus},
        sailing_recommendation_service::{
            SailingProviderAdmissionError, SailingRecommendationServiceEffects,
            SailingRecommendationTelemetry,
        },
        sailing_recommendations::{SailingRecommendationRequest, TravelMode},
    },
    contract::WsfStatus,
    http::{
        api_policy::RequestOrigin,
        body_policy::{BodyMeta, JsonCharset},
        buffered_response_writer::BufferedResponseSink,
        framed_request_body::{BodyErrorOutput, BodyOutputReadiness, RequestBodyFrame},
        http_ingress_root_application::BoundHttpIngressHandoff,
        http_ingress_root_execution::{
            HttpIngressPreparation, HttpIngressPrepared, prepare_bound_http_paid,
        },
        paid_ingress::{
            PaidIngressClock, PaidIngressDecodedJson, PaidIngressJsonFailure,
            PaidIngressJsonParser, PaidIngressRuntime,
        },
        paid_rate_limits::SharedPaidRateLimits,
        paid_terminal_application::{
            PaidTerminalExecution, PaidTerminalPreparation, PaidTerminalRequestMetadata,
        },
        rate_limit::IpPartition,
    },
    jobs::{
        forecast_pacific_calendar::{ForecastPacificCalendar, ForecastPacificCalendarError},
        google_routes_usage_export::GoogleRoutesSku,
        wsf_capacity_projected_timing::WsfCapacityProjectedTimingClock,
        wsf_public_schedule_record::WsfPublicScheduleRecord,
    },
    js_json_text::{Json, Kind},
    persistence::fill_timing_observation_read::FillTimingObservationReadInput,
};
use serde_json::Value as JsonValue;
use std::{collections::BTreeMap, convert::Infallible, future::Future, sync::Arc, time::Instant};

const FIXTURE_API_KEY: &str = "disposable-google-fixture";

/// Share the paid budgets and usage pool without serializing provider I/O.
pub(super) struct PaidPlacesHttp {
    limits: SharedPaidRateLimits,
    runtime: Runtime,
    rotation: std::sync::Mutex<Rotation>,
}

impl PaidPlacesHttp {
    /// Install the existing paid limiters beside the verified provider owner.
    pub(super) fn new(places: AccountedPlaces) -> Self {
        Self::configured(places, Some(Arc::from(FIXTURE_API_KEY)), None)
    }

    /// Bind the installed API limiter override and provider enable switch.
    pub(super) fn configured(
        places: AccountedPlaces,
        api_key: Option<Arc<str>>,
        minute_override: Option<&str>,
    ) -> Self {
        let started = Instant::now();
        let limits = SharedPaidRateLimits::new(minute_override, || 0.0);
        Self {
            limits,
            runtime: Runtime {
                places,
                started,
                api_key,
                status: cold_wsf_status(),
                routes: None,
            },
            rotation: std::sync::Mutex::new(Rotation::default()),
        }
    }

    /// Close committed usage sessions after all admitted request work settles.
    pub(super) async fn close(&self) {
        // retire the independently pooled causal data reads first
        if let Some(routes) = &self.runtime.routes {
            routes.close().await;
        }
        self.runtime.places.close().await;
    }

    /// Attach the optional production routing capability without lending it the Places key.
    pub(super) fn install_routes(&mut self, routes: routes::Runtime) {
        self.runtime.routes = Some(routes);
    }

    /// Execute the canonical paid continuation and its existing response writer.
    #[expect(
        clippy::too_many_arguments,
        reason = "trusted transport metadata stays explicit at the paid intake boundary"
    )]
    pub(super) async fn write<S: BufferedResponseSink>(
        &self,
        selected: BoundHttpIngressHandoff<'_>,
        body_meta: BodyMeta<'_>,
        body: &[u8],
        origin: RequestOrigin<'_>,
        requested_method: Option<&str>,
        requested_headers: Option<&str>,
        partition: IpPartition,
        digest: [u8; 6],
        status: WsfStatus,
        output: &mut S,
    ) -> Result<bool, S::Error> {
        let preparation = prepare_bound_http_paid(
            selected,
            |_| PaidTerminalRequestMetadata {
                body: body_meta,
                origin,
                requested_method,
                requested_headers,
                trusted_partition: partition,
                partition_digest: digest,
            },
            RequestCodec::new,
        );
        let HttpIngressPreparation::Selected(HttpIngressPrepared { preparation, .. }) = preparation
        else {
            return Ok(false);
        };
        let request = match preparation {
            PaidTerminalPreparation::Complete(request) => request,
            PaidTerminalPreparation::Read(reader) => {
                // Hyper has already collected exactly one complete physical body.
                let framed = match reader.frame(RequestBodyFrame::Data(body)) {
                    Ok(reader) => reader.end(),
                    Err(failure) => Err(failure),
                };
                match framed {
                    Ok(request) => request,
                    Err(failure) => {
                        let settled = failure
                            .settle(BodyOutputReadiness::Drained, || status, output)
                            .map_err(|error| match error {
                                ferry_application::api::ordinary_intake_terminal::OrdinaryTerminalError::Output(error) => error,
                                ferry_application::api::ordinary_intake_terminal::OrdinaryTerminalError::Wire(_) => unreachable!("fixed paid refusal wire"),
                            })?;
                        return Ok(matches!(settled, BodyErrorOutput::Written));
                    }
                }
            }
            PaidTerminalPreparation::Refused(failure) => {
                let settled = failure
                    .settle(BodyOutputReadiness::Drained, || status, output)
                    .map_err(|error| match error {
                        ferry_application::api::ordinary_intake_terminal::OrdinaryTerminalError::Output(error) => error,
                        ferry_application::api::ordinary_intake_terminal::OrdinaryTerminalError::Wire(_) => unreachable!("fixed paid refusal wire"),
                    })?;
                return Ok(matches!(settled, BodyErrorOutput::Written));
            }
            PaidTerminalPreparation::Handoff(_) | PaidTerminalPreparation::Inconsistent(_) => {
                return Ok(false);
            }
        };
        // expire idle partitions without creating a job or resetting an active quota
        self.rotate_idle_partitions();
        let mut effects = self.runtime.clone();
        effects.status = status;
        let mut runtime = PaidIngressRuntime::new(self.limits.clone(), effects);
        let result = request
            .execute(
                BodyOutputReadiness::Drained.drained().expect("drained"),
                &mut Parser(JsonCharset::from_label(body_meta.charset)),
                &mut runtime,
                output,
            )
            .await
            .map_err(|error| match error {
                ferry_application::http::paid_terminal_application::PaidTerminalOutputError::Output(error) => error,
            })?;
        Ok(matches!(result, PaidTerminalExecution::Responded(_)))
    }

    /// Bound retained partition windows using the same monotonic admission clock.
    fn rotate_idle_partitions(&self) {
        let elapsed = self.runtime.started.elapsed().as_secs();
        let Ok(mut prior) = self.rotation.lock() else {
            return;
        };
        rotate_windows(&mut prior.minute, elapsed / 60, || {
            self.limits.rotate_minute()
        });
        rotate_windows(&mut prior.day, elapsed / 86_400, || {
            self.limits.rotate_daily()
        });
    }
}

#[derive(Default)]
struct Rotation {
    minute: u64,
    day: u64,
}

/// Retire at most two generations because no partition survives a full missing window.
fn rotate_windows<E>(prior: &mut u64, current: u64, mut rotate: impl FnMut() -> Result<(), E>) {
    // keep the immediately preceding generation on a window transition
    for _ in 0..current.saturating_sub(*prior).min(2) {
        let _ = rotate();
    }
    *prior = (*prior).max(current);
}

/// Own separate place and routing capabilities behind their common admission boundary.
#[derive(Clone)]
struct Runtime {
    places: AccountedPlaces,
    started: Instant,
    api_key: Option<Arc<str>>,
    status: WsfStatus,
    routes: Option<routes::Runtime>,
}

impl PaidIngressClock for Runtime {
    /// Sample monotonic elapsed time for the minute and daily limiter windows.
    fn paid_limit_now_ms(&mut self) -> u64 {
        self.started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64
    }
}

impl PaidPublicRouteStatus for Runtime {
    /// Preserve the current WSF status on the shared API response.
    fn wsf_status(&mut self) -> WsfStatus {
        self.status
    }
}

impl WsfCapacityProjectedTimingClock for Runtime {
    type Error = ForecastPacificCalendarError;
    type PacificServiceDate = String;

    /// Keep one source-compatible wall clock for schedule delay projection.
    fn local_now_seconds(&mut self) -> f64 {
        self.now_seconds()
    }

    /// Preserve the 03:00 local service-day rollover.
    fn pacific_service_date(&mut self, at: f64) -> Result<String, Self::Error> {
        ForecastPacificCalendar::project_service_date(at).map(Option::unwrap_or_default)
    }
}

impl SailingRecommendationServiceEffects for Runtime {
    type ServiceError = routes::Error;

    /// Sample an independent wall clock at each canonical service boundary.
    fn now_seconds(&mut self) -> f64 {
        production_http::unix_time_milliseconds().map_or(f64::NAN, |value| value as f64 / 1_000.0)
    }

    /// Do not take a database or provider capability when disabled.
    fn routing_enabled(&mut self) -> bool {
        self.routes.is_some()
    }

    /// Resolve only this terminal's owner-configured booth.
    fn access_point(
        &mut self,
        terminal: &str,
        _: TravelMode,
    ) -> impl Future<Output = Result<Option<GoogleRouteDestination>, Self::ServiceError>> + '_ {
        let terminal = terminal.to_owned();
        async move {
            self.routes
                .as_ref()
                .ok_or(routes::Error::Store)?
                .destination(&terminal)
                .await
        }
    }

    /// Resolve one exact directed service-day publication.
    fn schedule(
        &mut self,
        departure: &str,
        arrival: &str,
        date: &str,
    ) -> impl Future<Output = Result<Option<WsfPublicScheduleRecord>, Self::ServiceError>> + '_
    {
        let (departure, arrival, date) =
            (departure.to_owned(), arrival.to_owned(), date.to_owned());
        async move {
            self.routes
                .as_ref()
                .ok_or(routes::Error::Schedule)?
                .schedule(&departure, &arrival, &date)
                .await
        }
    }

    /// Never bypass the enclosing paid runtime's aggregate admission.
    fn admit_provider_call(&mut self) -> Result<bool, SailingProviderAdmissionError> {
        Ok(false)
    }

    /// Perform the scoped route fetch only through its committed usage ledger.
    fn route(
        &mut self,
        request: &SailingRecommendationRequest,
        destination: GoogleRouteDestination,
    ) -> impl Future<Output = Result<GoogleRouteResult, Self::ServiceError>> + '_ {
        let request = request.clone();
        async move {
            self.routes
                .as_ref()
                .ok_or(routes::Error::Provider)?
                .route(&mut self.places, &request, destination)
                .await
        }
    }

    /// Freeze only admitted timing facts and never retain private routing input.
    fn observations(
        &mut self,
        input: FillTimingObservationReadInput<'_>,
    ) -> impl Future<Output = Result<Vec<FillTimingObservation>, Self::ServiceError>> + '_ {
        let arrival_id = input.arrival_id.to_owned();
        let departure_id = input.departure_id.to_owned();
        let dates = input.departure_times.to_vec();
        let as_of = input.as_of;
        async move {
            self.routes
                .as_ref()
                .ok_or(routes::Error::Store)?
                .observations(FillTimingObservationReadInput {
                    arrival_id: &arrival_id,
                    departure_id: &departure_id,
                    departure_times: &dates,
                    as_of,
                })
                .await
        }
    }

    /// Log only fixed categorical data after recommendation settlement.
    fn emit_telemetry(
        &mut self,
        event: SailingRecommendationTelemetry,
    ) -> Result<(), Self::ServiceError> {
        eprintln!("sailing recommendation {event:?}");
        Ok(())
    }
}

impl AddressSuggestionRouteEffects for Runtime {
    type RouteError = Infallible;

    /// Prevent direct runtime use from bypassing the held paid limiter owner.
    fn admit_address_provider_call(&mut self) -> Result<bool, Self::RouteError> {
        Ok(false)
    }

    /// Preserve the source fallback when disabled or missing credentials.
    fn google_places_enabled(&mut self) -> bool {
        self.api_key.is_some()
    }

    /// Lend only the configured credential to the sealed provider request.
    fn google_places_api_key(&mut self) -> String {
        self.api_key.as_deref().unwrap_or_default().to_owned()
    }
}

impl GoogleRoutesUsageEffects for Runtime {
    type Error = <AccountedPlaces as GoogleRoutesUsageEffects>::Error;
    type Instant = <AccountedPlaces as GoogleRoutesUsageEffects>::Instant;

    /// Delegate the attempt clock to the committed usage owner.
    fn usage_instant(&mut self) -> Self::Instant {
        self.places.usage_instant()
    }

    /// Open one committed attempt before forwarding provider work.
    async fn open_usage(
        &mut self,
        sku: GoogleRoutesSku,
        at: Self::Instant,
    ) -> Result<GoogleRoutesUsageHandle, Self::Error> {
        self.places.open_usage(sku, at).await
    }

    /// Complete the committed attempt after a provider response arrives.
    async fn complete_usage(
        &mut self,
        handle: &GoogleRoutesUsageHandle,
        outcome: GoogleRoutesUsageOutcome,
    ) -> Result<(), Self::Error> {
        self.places.complete_usage(handle, outcome).await
    }
}

impl GooglePlacesProviderEffects for Runtime {
    type TransportError = <AccountedPlaces as GooglePlacesProviderEffects>::TransportError;
    type Body = <AccountedPlaces as GooglePlacesProviderEffects>::Body;

    /// Delegate aggregate provider timing without observing request content.
    fn now_millis(&mut self) -> i64 {
        self.places.now_millis()
    }

    /// Send the already-closed Places request through the configured verified transport.
    async fn send_google_places(
        &mut self,
        request: GooglePlacesHttpRequest,
    ) -> GooglePlacesTransportOutcome<Self::TransportError, Self::Body> {
        self.places.send_google_places(request).await
    }

    /// Decode the settled provider body through the existing bounded projection.
    async fn read_google_places_body(
        &mut self,
        body: Self::Body,
    ) -> GooglePlacesBodyOutcome<Self::TransportError> {
        self.places.read_google_places_body(body).await
    }

    /// Retain only the existing privacy-safe stage.
    fn record_google_places(&mut self, telemetry: GooglePlacesTelemetry) {
        self.places.record_google_places(telemetry);
    }
}

/// Return the fixture's non-live WSF status at final response time.
fn cold_wsf_status() -> WsfStatus {
    WsfStatus {
        core_ready: Some(false),
        offline: true,
        warming: Some(true),
    }
}

/// Store one decoded JSON tree behind copyable node identifiers.
enum Node {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<usize>),
    Object(BTreeMap<String, usize>),
}

/// Expose strict own-field JSON semantics to the canonical paid request projector.
struct Document(Vec<Node>);

impl Document {
    /// Flatten one serde value into an index-addressed tree.
    fn insert(&mut self, value: JsonValue) -> usize {
        let node = match value {
            JsonValue::Null => Node::Null,
            JsonValue::Bool(value) => Node::Bool(value),
            JsonValue::Number(value) => Node::Number(value.as_f64().unwrap_or(f64::NAN)),
            JsonValue::String(value) => Node::String(value),
            JsonValue::Array(values) => {
                Node::Array(values.into_iter().map(|value| self.insert(value)).collect())
            }
            JsonValue::Object(values) => Node::Object(
                values
                    .into_iter()
                    .map(|(name, value)| (name, self.insert(value)))
                    .collect(),
            ),
        };
        let id = self.0.len();
        self.0.push(node);
        id
    }
}

impl Json for Document {
    type Node = usize;

    /// Classify one decoded node without JavaScript coercion.
    fn kind(&self, node: usize) -> Kind<'_> {
        match &self.0[node] {
            Node::Null => Kind::Null,
            Node::Bool(value) => Kind::Bool(*value),
            Node::Number(value) => Kind::Number(*value),
            Node::String(value) => Kind::String(value),
            Node::Array(_) => Kind::Array,
            Node::Object(_) => Kind::Object,
        }
    }

    /// Read only an object's own decoded field.
    fn field(&self, node: usize, name: &str) -> Option<usize> {
        match &self.0[node] {
            Node::Object(fields) => fields.get(name).copied(),
            _ => None,
        }
    }

    /// Return the exact dense array length.
    fn array_len(&self, node: usize) -> Option<usize> {
        match &self.0[node] {
            Node::Array(items) => Some(items.len()),
            _ => None,
        }
    }

    /// Return one in-bounds dense array item.
    fn array_item(&self, node: usize, index: usize) -> Option<usize> {
        match &self.0[node] {
            Node::Array(items) => items.get(index).copied(),
            _ => None,
        }
    }
}

impl PaidPublicRequestJson for Document {
    /// Return only an object's exact own-key count.
    fn object_len(&self, node: usize) -> Option<usize> {
        match &self.0[node] {
            Node::Object(fields) => Some(fields.len()),
            _ => None,
        }
    }
}

/// Retain the decoded tree and its exact top-level node.
struct Decoded {
    document: Document,
    root: usize,
}

impl PaidIngressDecodedJson for Decoded {
    type Json = Document;

    /// Borrow the original decoded view without reparsing provider input.
    fn decoded(&self) -> (&Document, usize) {
        (&self.document, self.root)
    }
}

/// Decode one already-bounded common JSON representation.
struct Parser(Option<JsonCharset>);

impl PaidIngressJsonParser for Parser {
    type Decoded<'body> = Decoded;

    /// Reject syntax errors without retaining payload-bearing diagnostics.
    fn decode<'body>(
        &'body mut self,
        body: &'body [u8],
    ) -> Result<Self::Decoded<'body>, PaidIngressJsonFailure> {
        let charset = self.0.ok_or(PaidIngressJsonFailure::InvalidRequest)?;
        let value = super::request_codec::json_value_with_charset(body, charset)
            .ok_or(PaidIngressJsonFailure::InvalidRequest)?;
        let mut document = Document(Vec::new());
        let root = document.insert(value);
        Ok(Decoded { document, root })
    }
}
