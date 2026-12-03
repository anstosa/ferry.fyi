//! Carry the canonical accounted Routes request over verified fixed-host TLS.

use super::{
    fixture_https::{Authority, FixtureHttpsError, HttpsClient, HttpsResponse},
    google_places_https::AccountedPlaces,
    production_http,
};
use bytes::Bytes;
use ferry_application::{
    api::google_routes_provider::{
        GOOGLE_ROUTES_ENDPOINT, GOOGLE_ROUTES_TIMEOUT_MS, GoogleGeocoderStatus,
        GoogleManualOriginEvidence, GoogleRouteCandidate, GoogleRouteLeg, GoogleRouteStep,
        GoogleRouteTraversal, GoogleRouteWarning, GoogleRoutesBodyOutcome, GoogleRoutesHttpRequest,
        GoogleRoutesHttpResponse, GoogleRoutesProviderEffects, GoogleRoutesResponse,
        GoogleRoutesTransportOutcome, GoogleRoutesUsageEffects, GoogleRoutesUsageHandle,
        GoogleRoutesUsageOutcome,
    },
    jobs::google_routes_usage_export::GoogleRoutesSku,
};
use rustls::RootCertStore;
use serde_json::Value;
use std::{net::SocketAddr, time::Duration};
use tokio::time::Instant;

const MAX_RESPONSE: usize = 2 * 1024 * 1024;

#[derive(Clone)]
pub(super) struct Transport(HttpsClient);

impl Transport {
    /// Configure only the real Routes hostname; never borrow the Places credential.
    pub(super) fn production(roots: RootCertStore) -> Result<Self, FixtureHttpsError> {
        HttpsClient::production_routes(roots).map(Self)
    }

    /// Reuse exactly the real hostname over marked loopback fixture transport.
    pub(super) fn fixture(
        endpoint: SocketAddr,
        roots: RootCertStore,
    ) -> Result<Self, FixtureHttpsError> {
        HttpsClient::new(endpoint, roots, Authority::GoogleRoutes).map(Self)
    }
}

pub(super) struct Effects<'a> {
    pub(super) transport: &'a Transport,
    pub(super) usage: &'a mut AccountedPlaces,
}

impl GoogleRoutesUsageEffects for Effects<'_> {
    type Error = <AccountedPlaces as GoogleRoutesUsageEffects>::Error;
    type Instant = <AccountedPlaces as GoogleRoutesUsageEffects>::Instant;

    /// Share precisely the existing Pacific-month ledger custody.
    fn usage_instant(&mut self) -> Self::Instant {
        self.usage.usage_instant()
    }

    /// Open and commit the attempt before any HTTP send.
    async fn open_usage(
        &mut self,
        sku: GoogleRoutesSku,
        at: Self::Instant,
    ) -> Result<GoogleRoutesUsageHandle, Self::Error> {
        self.usage.open_usage(sku, at).await
    }

    /// Settle only a definitely received status before decoding its body.
    async fn complete_usage(
        &mut self,
        handle: &GoogleRoutesUsageHandle,
        outcome: GoogleRoutesUsageOutcome,
    ) -> Result<(), Self::Error> {
        self.usage.complete_usage(handle, outcome).await
    }
}

pub(super) struct Response(HttpsResponse, Instant);

impl GoogleRoutesProviderEffects for Effects<'_> {
    type TransportError = FixtureHttpsError;
    type Body = Response;

    /// Sample the leave-now wall clock after the attempt commits.
    fn route_requested_at(&mut self) -> f64 {
        production_http::unix_time_milliseconds().map_or(f64::NAN, |value| value as f64 / 1_000.0)
    }

    /// Send only the sealed request with the original absolute stage deadline.
    async fn send_google_routes(
        &mut self,
        request: GoogleRoutesHttpRequest,
    ) -> GoogleRoutesTransportOutcome<FixtureHttpsError, Response> {
        // the concrete adapter must not reinterpret even a typed closed request
        if request.endpoint != GOOGLE_ROUTES_ENDPOINT
            || request.timeout_ms != GOOGLE_ROUTES_TIMEOUT_MS
        {
            return GoogleRoutesTransportOutcome::Failed(FixtureHttpsError::Configuration);
        }
        let deadline = Instant::now() + Duration::from_millis(request.timeout_ms);
        match self
            .transport
            .0
            .post_google_routes(
                &request.api_key,
                request.field_mask,
                Bytes::from(request.body),
                deadline,
            )
            .await
        {
            Ok(response) => GoogleRoutesTransportOutcome::Response(GoogleRoutesHttpResponse {
                status: response.status().as_u16(),
                body: Response(response, deadline),
            }),
            Err(FixtureHttpsError::HeaderTimeout) => GoogleRoutesTransportOutcome::Timeout,
            Err(error) => GoogleRoutesTransportOutcome::Failed(error),
        }
    }

    /// Decode a successful body after the received status is durably accounted for.
    async fn read_google_routes_body(
        &mut self,
        body: Response,
    ) -> GoogleRoutesBodyOutcome<FixtureHttpsError> {
        match body.0.body(MAX_RESPONSE, body.1).await {
            Ok(bytes) => match serde_json::from_slice::<Value>(&bytes) {
                Ok(value) => decode(&value),
                Err(_) => GoogleRoutesBodyOutcome::Invalid,
            },
            Err(FixtureHttpsError::BodyTimeout) => GoogleRoutesBodyOutcome::Timeout,
            Err(error) => GoogleRoutesBodyOutcome::Failed(error),
        }
    }
}

/// Decode only source-normalization inputs without retaining any place identifier or raw geography.
fn decode(value: &Value) -> GoogleRoutesBodyOutcome<FixtureHttpsError> {
    // JavaScript's property access throws on a null root rather than reporting no route
    if value.is_null() {
        return GoogleRoutesBodyOutcome::UnexpectedNormalization;
    }
    let text = |value: &Value| value.as_str().map(str::to_owned);
    let origin = &value["geocodingResults"]["origin"];
    let manual_origin = origin.as_object().map(|_| GoogleManualOriginEvidence {
        partial_match: origin["partialMatch"].as_bool(),
        status: origin.get("geocoderStatus").map(|status| match status {
            Value::String(text) => GoogleGeocoderStatus::String(text.clone()),
            Value::Object(object) => GoogleGeocoderStatus::Object {
                code: object
                    .get("code")
                    .map(|code| code.as_f64().unwrap_or(f64::NAN)),
            },
            _ => GoogleGeocoderStatus::Other,
        }),
    });
    let routes = value.get("routes").filter(|value| !value.is_null());
    let routes = match routes {
        None => None,
        Some(Value::Array(routes)) => Some(routes.iter().map(project_route).collect()),
        // defer malformed route arrays until the manual origin is evaluated first
        Some(_) => Some(vec![GoogleRouteCandidate {
            traversal: GoogleRouteTraversal::Throws,
            ..GoogleRouteCandidate::default()
        }]),
    };
    GoogleRoutesBodyOutcome::Decoded(GoogleRoutesResponse {
        manual_origin,
        routes,
        fallback_routing_mode: text(&value["fallbackInfo"]["routingMode"]),
    })
}

/// Preserve malformed property failures only when the source reaches an alternative.
fn project_route(value: &Value) -> GoogleRouteCandidate {
    let text = |value: &Value| value.as_str().map(str::to_owned);
    let mut route = GoogleRouteCandidate {
        duration: text(&value["duration"]),
        static_duration: text(&value["staticDuration"]),
        warnings: value["warnings"].as_array().map(|warnings| {
            warnings
                .iter()
                .map(|warning| {
                    text(warning).map_or(GoogleRouteWarning::Other, GoogleRouteWarning::Text)
                })
                .collect()
        }),
        ..GoogleRouteCandidate::default()
    };
    let legs = value.get("legs").filter(|value| !value.is_null());
    if value.is_null() || legs.is_some_and(|value| !value.is_array()) {
        route.traversal = GoogleRouteTraversal::Throws;
        return route;
    }
    if let Some(legs) = legs.and_then(Value::as_array) {
        let mut projected = Vec::with_capacity(legs.len());
        // the installed source flatMap evaluates every leg before testing any step
        for leg in legs {
            if leg.is_null() {
                route.traversal = GoogleRouteTraversal::Throws;
                return route;
            }
            let values = leg.get("steps").filter(|value| !value.is_null());
            let steps = values.map(|value| match value.as_array() {
                Some(values) => values.iter().map(project_step).collect(),
                None => vec![project_step(value)],
            });
            projected.push(GoogleRouteLeg { steps });
        }
        route.legs = Some(projected);
    }
    route
}

/// Borrow only traversal and ferry-exclusion fields from each provider step.
fn project_step(value: &Value) -> GoogleRouteStep {
    let text = |value: &Value| value.as_str().map(str::to_owned);
    GoogleRouteStep {
        maneuver: text(&value["navigationInstruction"]["maneuver"]),
        transit_vehicle_type: text(&value["transitDetails"]["transitLine"]["vehicle"]["type"]),
        travel_mode: text(&value["travelMode"]),
        traversal: if value.is_null() {
            GoogleRouteTraversal::Throws
        } else {
            GoogleRouteTraversal::Decoded
        },
    }
}
