//! Connect the typed Google Places owner to verified HTTPS and committed usage.

use super::{
    fixture_https::{Authority, FixtureHttpsError, HttpsClient, HttpsResponse},
    google_usage_sql::Database,
    postgres::ReadinessDatabase,
    production_http,
};
use ferry_application::{
    api::{
        address_suggestions::AddressSuggestionsResponse,
        google_places_provider::{
            GOOGLE_PLACES_ENDPOINT, GooglePlacePrediction, GooglePlacesBodyOutcome,
            GooglePlacesEntry, GooglePlacesHttpRequest, GooglePlacesHttpResponse,
            GooglePlacesProviderEffects, GooglePlacesResponse, GooglePlacesStage,
            GooglePlacesSuggestions, GooglePlacesTelemetry, GooglePlacesTransportOutcome,
            autocomplete_google_places,
        },
        google_routes_provider::{
            GoogleRoutesUsageBridgeError, GoogleRoutesUsageClock, GoogleRoutesUsageEffects,
            GoogleRoutesUsageHandle, GoogleRoutesUsageInstant, GoogleRoutesUsageOutcome,
            SqlGoogleRoutesUsageEffects,
        },
    },
    jobs::{
        forecast_public_named_zone::{PublicForecastNamedZones, ReviewedPublicForecastNamedZones},
        google_routes_usage_export::GoogleRoutesSku,
    },
    persistence::google_routes_usage::{
        GoogleRoutesUsageError, complete_google_routes_usage, open_google_routes_usage,
    },
    ssr::snapshot_scalars::ecmascript_iso,
};
use rustls::RootCertStore;
use serde_json::Value;
use std::{net::SocketAddr, time::Duration};
use tokio::time::Instant;

const MAX_BODY: usize = 256 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum GooglePlacesError {
    Configuration,
    Parity,
}

struct PlacesTransport<'a, U> {
    client: &'a HttpsClient,
    usage: &'a mut U,
    deadline_limit: Duration,
    clock: Instant,
    stage: Option<GooglePlacesStage>,
}

pub(super) struct ResponseBody(HttpsResponse, Instant);

/// Own the fixed Places transport and the physical committed usage adapter.
#[derive(Clone)]
pub(super) struct AccountedPlaces {
    client: Option<HttpsClient>,
    writer: Database,
    store: Database,
    live_clock: bool,
    deadline_limit: Duration,
    elapsed: Instant,
    stage: Option<GooglePlacesStage>,
}

impl AccountedPlaces {
    /// Open only an already-vetted loopback endpoint over a marked disposable database.
    pub(super) fn new(
        endpoint: SocketAddr,
        roots: RootCertStore,
        database: &ReadinessDatabase,
    ) -> Result<Self, GooglePlacesError> {
        database
            .require_fixture()
            .map_err(|_| GooglePlacesError::Configuration)?;
        let client = HttpsClient::new(endpoint, roots, Authority::GooglePlaces)
            .map_err(|_| GooglePlacesError::Configuration)?;
        let store = Database::new(database);
        Ok(Self {
            client: Some(client),
            writer: store.clone(),
            store,
            live_clock: false,
            deadline_limit: Duration::from_millis(1_500),
            elapsed: Instant::now(),
            stage: None,
        })
    }

    /// Install a production owner with transport available only when enabled and keyed.
    pub(super) fn production(
        roots: RootCertStore,
        database: &ReadinessDatabase,
        enabled: bool,
    ) -> Result<Self, GooglePlacesError> {
        let client = enabled
            .then(|| HttpsClient::production_places(roots))
            .transpose()
            .map_err(|_| GooglePlacesError::Configuration)?;
        let store = Database::production(database);
        Ok(Self {
            client,
            writer: store.clone(),
            store,
            live_clock: true,
            deadline_limit: Duration::from_millis(2_500),
            elapsed: Instant::now(),
            stage: None,
        })
    }

    /// Close the one shared physical usage pool after request admission stops.
    pub(super) async fn close(&self) {
        self.store.close().await;
    }
}

impl GoogleRoutesUsageEffects for AccountedPlaces {
    type Error = GoogleRoutesUsageBridgeError<
        super::google_usage_sql::DatabaseError,
        super::google_usage_sql::DatabaseError,
    >;
    type Instant = GoogleRoutesUsageInstant;

    /// Capture the Pacific billing month at the exact provider-attempt boundary.
    fn usage_instant(&mut self) -> Self::Instant {
        // keep the disposable accounting fixture deterministic
        if !self.live_clock {
            return FixtureClock.capture_usage_instant();
        }
        production_http::unix_time_milliseconds()
            .ok()
            .and_then(pacific_billing_instant)
            // the invalid month is rejected before any SQL or physical provider handoff
            .unwrap_or_else(|| GoogleRoutesUsageInstant {
                month: String::new(),
                at_millis: -1,
            })
    }

    /// Commit the counted attempt before any provider request is sent.
    async fn open_usage(
        &mut self,
        sku: GoogleRoutesSku,
        at: Self::Instant,
    ) -> Result<GoogleRoutesUsageHandle, Self::Error> {
        open_google_routes_usage(&mut self.writer, &at.month, sku, at.at_millis)
            .await
            .map_err(GoogleRoutesUsageBridgeError::Open)
    }

    /// Settle only a received provider status through the committed usage store.
    async fn complete_usage(
        &mut self,
        handle: &GoogleRoutesUsageHandle,
        outcome: GoogleRoutesUsageOutcome,
    ) -> Result<(), Self::Error> {
        let settled_at = if self.live_clock {
            production_http::unix_time_milliseconds().map_err(|_| {
                GoogleRoutesUsageBridgeError::Complete(GoogleRoutesUsageError::Store(
                    super::google_usage_sql::DatabaseError::Projection,
                ))
            })?
        } else {
            FixtureClock.settlement_millis()
        };
        complete_google_routes_usage(&mut self.store, handle, outcome, settled_at)
            .await
            .map_err(GoogleRoutesUsageBridgeError::Complete)
    }
}

impl GooglePlacesProviderEffects for AccountedPlaces {
    type TransportError = FixtureHttpsError;
    type Body = ResponseBody;

    /// Sample only aggregate provider elapsed time.
    fn now_millis(&mut self) -> i64 {
        i64::try_from(self.elapsed.elapsed().as_millis()).unwrap_or(i64::MAX)
    }

    /// Send one closed request to the fixed verified Places authority.
    async fn send_google_places(
        &mut self,
        request: GooglePlacesHttpRequest,
    ) -> GooglePlacesTransportOutcome<Self::TransportError, Self::Body> {
        // never allow the typed caller to replace the fixed provider endpoint
        if request.endpoint != GOOGLE_PLACES_ENDPOINT {
            return GooglePlacesTransportOutcome::Failed(FixtureHttpsError::Configuration);
        }
        let Some(client) = &self.client else {
            return GooglePlacesTransportOutcome::Failed(FixtureHttpsError::Configuration);
        };
        let deadline = Instant::now()
            + self
                .deadline_limit
                .min(Duration::from_millis(request.timeout_ms));
        match client
            .post_google_json(
                "/v1/places:autocomplete".parse().expect("fixed path"),
                &request.api_key,
                request.field_mask,
                request.body.into(),
                deadline,
            )
            .await
        {
            Ok(response) => GooglePlacesTransportOutcome::Response(GooglePlacesHttpResponse {
                status: response.status().as_u16(),
                body: ResponseBody(response, deadline),
            }),
            Err(FixtureHttpsError::HeaderTimeout) => GooglePlacesTransportOutcome::Timeout,
            Err(error) => GooglePlacesTransportOutcome::Failed(error),
        }
    }

    /// Decode only after the typed provider owner has settled accounting.
    async fn read_google_places_body(
        &mut self,
        body: Self::Body,
    ) -> GooglePlacesBodyOutcome<Self::TransportError> {
        match body.0.body(MAX_BODY, body.1).await {
            Ok(bytes) => {
                let text = String::from_utf8_lossy(&bytes);
                let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
                match serde_json::from_str(text) {
                    Ok(value) => GooglePlacesBodyOutcome::Decoded(project(value)),
                    Err(_) => GooglePlacesBodyOutcome::Invalid,
                }
            }
            Err(FixtureHttpsError::BodyTimeout) => GooglePlacesBodyOutcome::Timeout,
            Err(error) => GooglePlacesBodyOutcome::Failed(error),
        }
    }

    /// Retain only a fixed privacy-safe stage for local diagnostics.
    fn record_google_places(&mut self, telemetry: GooglePlacesTelemetry) {
        self.stage = Some(telemetry.stage);
    }
}

/// Project civil month at midnight Pacific rather than the ferry service-day boundary.
fn pacific_billing_instant(at_millis: i64) -> Option<GoogleRoutesUsageInstant> {
    let offset = ReviewedPublicForecastNamedZones
        .offset_seconds("America/Los_Angeles", at_millis)
        .ok()??;
    let local_millis = at_millis.checked_add(i64::from(offset) * 1_000)?;
    let iso = ecmascript_iso(local_millis)?;
    Some(GoogleRoutesUsageInstant {
        at_millis,
        month: iso.get(..7)?.to_owned(),
    })
}

#[cfg(test)]
mod billing_clock_tests {
    use super::pacific_billing_instant;

    /// Check civil month boundaries during both Pacific standard and daylight time.
    #[test]
    fn assigns_month_at_pacific_midnight() {
        // replay the final millisecond and exact boundary under both offsets
        for (at, month) in [
            (1_796_111_999_999, "2026-11"),
            (1_796_112_000_000, "2026-12"),
            (1_814_425_199_999, "2027-06"),
            (1_814_425_200_000, "2027-07"),
        ] {
            let instant = pacific_billing_instant(at).unwrap();
            assert_eq!(instant.at_millis, at);
            assert_eq!(instant.month, month);
        }
        assert!(pacific_billing_instant(i64::MAX).is_none());
    }
}

impl<U: GoogleRoutesUsageEffects> GoogleRoutesUsageEffects for PlacesTransport<'_, U> {
    type Error = U::Error;
    type Instant = U::Instant;

    /// Preserve the accounting store's own time and month capture.
    fn usage_instant(&mut self) -> Self::Instant {
        self.usage.usage_instant()
    }

    /// Return only after the accounting owner has opened the attempt.
    async fn open_usage(
        &mut self,
        sku: GoogleRoutesSku,
        at: Self::Instant,
    ) -> Result<GoogleRoutesUsageHandle, Self::Error> {
        self.usage.open_usage(sku, at).await
    }

    /// Settle only the response categories chosen by the existing service.
    async fn complete_usage(
        &mut self,
        handle: &GoogleRoutesUsageHandle,
        outcome: GoogleRoutesUsageOutcome,
    ) -> Result<(), Self::Error> {
        self.usage.complete_usage(handle, outcome).await
    }
}

impl<U: GoogleRoutesUsageEffects> GooglePlacesProviderEffects for PlacesTransport<'_, U> {
    type TransportError = FixtureHttpsError;
    type Body = ResponseBody;

    /// Sample aggregate elapsed time without recording addresses or credentials.
    fn now_millis(&mut self) -> i64 {
        i64::try_from(self.clock.elapsed().as_millis()).unwrap_or(i64::MAX)
    }

    /// Send the typed closed request once and hold response stream custody after status.
    async fn send_google_places(
        &mut self,
        request: GooglePlacesHttpRequest,
    ) -> GooglePlacesTransportOutcome<Self::TransportError, ResponseBody> {
        // neither the typed caller nor a redirect may select a different destination
        if request.endpoint != GOOGLE_PLACES_ENDPOINT {
            return GooglePlacesTransportOutcome::Failed(FixtureHttpsError::Configuration);
        }
        let deadline = Instant::now()
            + self
                .deadline_limit
                .min(Duration::from_millis(request.timeout_ms));
        match self
            .client
            .post_google_json(
                "/v1/places:autocomplete".parse().expect("fixed path"),
                &request.api_key,
                request.field_mask,
                request.body.into(),
                deadline,
            )
            .await
        {
            Ok(response) => GooglePlacesTransportOutcome::Response(GooglePlacesHttpResponse {
                status: response.status().as_u16(),
                body: ResponseBody(response, deadline),
            }),
            Err(FixtureHttpsError::HeaderTimeout) => GooglePlacesTransportOutcome::Timeout,
            Err(error) => GooglePlacesTransportOutcome::Failed(error),
        }
    }

    /// Decode only after accounting settlement and under the original deadline.
    async fn read_google_places_body(
        &mut self,
        body: ResponseBody,
    ) -> GooglePlacesBodyOutcome<Self::TransportError> {
        match body.0.body(MAX_BODY, body.1).await {
            Ok(bytes) => {
                let text = String::from_utf8_lossy(&bytes);
                let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
                match serde_json::from_str(text) {
                    Ok(value) => GooglePlacesBodyOutcome::Decoded(project(value)),
                    Err(_) => GooglePlacesBodyOutcome::Invalid,
                }
            }
            Err(FixtureHttpsError::BodyTimeout) => GooglePlacesBodyOutcome::Timeout,
            Err(error) => GooglePlacesBodyOutcome::Failed(error),
        }
    }

    /// Retain only the fixed stage for the isolated verification receipt.
    fn record_google_places(&mut self, telemetry: GooglePlacesTelemetry) {
        self.stage = Some(telemetry.stage);
    }
}

/// Map JSON types to the canonical parser without duplicating suggestion validation.
fn project(value: Value) -> GooglePlacesResponse {
    let Value::Object(mut document) = value else {
        return GooglePlacesResponse::Other;
    };
    let suggestions = match document.remove("suggestions") {
        None | Some(Value::Null) => None,
        Some(Value::Array(entries)) if entries.len() <= 5 => Some(GooglePlacesSuggestions::Array(
            entries.iter().map(project_entry).collect(),
        )),
        // malformed or expanded arrays produce the same unavailable response
        _ => Some(GooglePlacesSuggestions::Other),
    };
    GooglePlacesResponse::Object { suggestions }
}

/// Extract only the typed prediction fields, retaining invalid secondary text as rejection.
fn project_entry(entry: &Value) -> GooglePlacesEntry {
    let Some(prediction) = entry.get("placePrediction") else {
        return GooglePlacesEntry::Other;
    };
    let structure = prediction.get("structuredFormat").unwrap_or(&Value::Null);
    let secondary_text = match structure.pointer("/secondaryText/text") {
        None | Some(Value::Null) => None,
        Some(Value::String(value)) => Some(value.clone()),
        _ => return GooglePlacesEntry::Other,
    };
    GooglePlacesEntry::Place(GooglePlacePrediction {
        address: projection_text(prediction, "/text/text"),
        place_id: projection_text(prediction, "/placeId"),
        primary_text: projection_text(structure, "/mainText/text"),
        secondary_text,
    })
}

/// Select a declared string field without JavaScript coercion.
fn projection_text(value: &Value, pointer: &str) -> Option<String> {
    value
        .pointer(pointer)
        .and_then(Value::as_str)
        .map(str::to_owned)
}

#[derive(Default)]
struct AccountingFixture {
    opened: bool,
    settled: Option<GoogleRoutesUsageOutcome>,
}

impl GoogleRoutesUsageEffects for AccountingFixture {
    type Error = ();
    type Instant = ();

    /// The transport test does not need absolute billing dates.
    fn usage_instant(&mut self) -> Self::Instant {}

    /// Require exactly one autocomplete attempt in this isolated accounting observer.
    async fn open_usage(
        &mut self,
        sku: GoogleRoutesSku,
        (): (),
    ) -> Result<GoogleRoutesUsageHandle, ()> {
        // reject a repeated opening or a route request from another SKU
        if self.opened || sku != GoogleRoutesSku::AutocompleteRequests {
            return Err(());
        }
        self.opened = true;
        Ok(GoogleRoutesUsageHandle {
            month: "2026-11".to_owned(),
            sku,
        })
    }

    /// Require exactly one settlement after opening and retain only the category.
    async fn complete_usage(
        &mut self,
        handle: &GoogleRoutesUsageHandle,
        outcome: GoogleRoutesUsageOutcome,
    ) -> Result<(), ()> {
        // confirm the provider is not allowed to settle another month or SKU
        if !self.opened
            || self.settled.is_some()
            || handle.month != "2026-11"
            || handle.sku != GoogleRoutesSku::AutocompleteRequests
        {
            return Err(());
        }
        self.settled = Some(outcome);
        Ok(())
    }
}

type FixtureCase = (
    &'static str,
    Expected,
    Option<GoogleRoutesUsageOutcome>,
    GooglePlacesStage,
);

/// Use the same status and parser scenarios for isolated and fully accounted HTTP.
fn cases() -> [FixtureCase; 9] {
    use Expected::*;
    use GooglePlacesStage::{ProviderRequest, ProviderResponse};
    use GoogleRoutesUsageOutcome::{KnownFailure, Success};

    [
        (
            "Seattle ferry terminal",
            Two,
            Some(Success),
            ProviderResponse,
        ),
        ("empty matches", Empty, Some(Success), ProviderResponse),
        ("filtered entries", One, Some(Success), ProviderResponse),
        (
            "too many entries",
            Unavailable,
            Some(Success),
            ProviderResponse,
        ),
        (
            "http failure",
            Unavailable,
            Some(KnownFailure),
            ProviderResponse,
        ),
        ("invalid json", Unavailable, Some(Success), ProviderResponse),
        ("header timeout", Unavailable, None, ProviderRequest),
        ("body timeout", Unavailable, Some(Success), ProviderResponse),
        (
            "oversized body",
            Unavailable,
            Some(Success),
            ProviderResponse,
        ),
    ]
}

/// Verify one physical request and the actual provider's fixed post-settlement stage.
async fn verify_case<U: GoogleRoutesUsageEffects>(
    client: &HttpsClient,
    usage: &mut U,
    case: FixtureCase,
) -> Result<(), GooglePlacesError> {
    let (input, expected, _, stage) = case;
    let milliseconds = match input {
        "header timeout" | "body timeout" => 300,
        _ => 1_500,
    };
    let mut effects = PlacesTransport {
        client,
        usage,
        deadline_limit: Duration::from_millis(milliseconds),
        clock: Instant::now(),
        stage: None,
    };
    let actual =
        autocomplete_google_places(&mut effects, true, "disposable-google-fixture", input).await;
    (expected.matches(&actual) && effects.stage == Some(stage))
        .then_some(())
        .ok_or(GooglePlacesError::Parity)
}

/// Run the typed owner through real TLS, with an isolated accounting observer.
pub(super) async fn verify_fixture(
    endpoint: SocketAddr,
    roots: RootCertStore,
) -> Result<(), GooglePlacesError> {
    let client = HttpsClient::new(endpoint, roots, Authority::GooglePlaces)
        .map_err(|_| GooglePlacesError::Configuration)?;
    // serial calls allow the fixture to verify no hidden retries
    for case in cases() {
        let mut usage = AccountingFixture::default();
        verify_case(&client, &mut usage, case).await?;
        // headers settle status even if the subsequent body is incomplete
        if !usage.opened || usage.settled != case.2 {
            return Err(GooglePlacesError::Parity);
        }
    }
    Ok(())
}

struct FixtureClock;

const FIXTURE_MILLIS: i64 = 1_795_824_000_000;

impl GoogleRoutesUsageClock for FixtureClock {
    /// Capture a synthetic timestamp and its fixed corresponding Pacific month.
    fn capture_usage_instant(&mut self) -> GoogleRoutesUsageInstant {
        GoogleRoutesUsageInstant {
            at_millis: FIXTURE_MILLIS,
            month: "2026-11".to_owned(),
        }
    }

    /// Keep settlement distinct from the attempt's clock boundary.
    fn settlement_millis(&mut self) -> i64 {
        FIXTURE_MILLIS + 1_000
    }
}

/// Run the same typed request through committed attempts and real loopback TLS.
pub(super) async fn verify_accounted_fixture(
    endpoint: SocketAddr,
    roots: RootCertStore,
    database: &ReadinessDatabase,
) -> Result<(), GooglePlacesError> {
    database
        .require_fixture()
        .map_err(|_| GooglePlacesError::Configuration)?;
    let client = HttpsClient::new(endpoint, roots, Authority::GooglePlaces)
        .map_err(|_| GooglePlacesError::Configuration)?;
    let mut store = Database::new(database);
    let mut writer = store.clone();
    let mut usage = SqlGoogleRoutesUsageEffects {
        database: &mut writer,
        store: &mut store,
        clock: FixtureClock,
    };
    let mut result = Ok(());
    // a fixture failure ends admission and never retries a prior attempt
    for case in cases() {
        result = verify_case(&client, &mut usage, case).await;
        if result.is_err() {
            break;
        }
    }
    store.close().await;
    result
}

#[derive(Clone, Copy)]
enum Expected {
    Two,
    One,
    Empty,
    Unavailable,
}

impl Expected {
    /// Verify only the privacy-minimal source response shape.
    fn matches(self, response: &AddressSuggestionsResponse) -> bool {
        match self {
            Self::Two => {
                response.available
                    && response.suggestions.len() == 2
                    && response.suggestions[0].place_id == "fixture_1"
                    && response.suggestions[0].secondary_text == "Seattle, WA"
                    && response.suggestions[1].place_id == "fixture-2"
            }
            Self::One => {
                response.available
                    && response.suggestions.len() == 1
                    && response.suggestions[0].place_id == "kept_1"
            }
            Self::Empty => response.available && response.suggestions.is_empty(),
            Self::Unavailable => !response.available && response.suggestions.is_empty(),
        }
    }
}
