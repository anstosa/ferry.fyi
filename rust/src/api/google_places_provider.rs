//! Fixed-host Google Places autocomplete request and privacy-safe normalization.

use std::future::Future;

use crate::{
    jobs::google_routes_usage_export::GoogleRoutesSku, ssr::snapshot_scalars::push_json_string,
};

use super::{
    address_suggestions::{AddressSuggestion, AddressSuggestionsResponse},
    google_routes_provider::{
        GoogleRoutesUsageEffects, GoogleRoutesUsageOutcome, trim_ecmascript_whitespace,
        valid_google_place_id,
    },
};

pub const GOOGLE_PLACES_ENDPOINT: &str = "https://places.googleapis.com/v1/places:autocomplete";
pub const GOOGLE_PLACES_TIMEOUT_MS: u64 = 2_500;
pub const GOOGLE_PLACES_FIELD_MASK: &str = "suggestions.placePrediction.placeId,suggestions.placePrediction.text.text,suggestions.placePrediction.structuredFormat.mainText.text,suggestions.placePrediction.structuredFormat.secondaryText.text";

/// Name the last completed privacy-safe stage without retaining the query.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum GooglePlacesStage {
    AccountingOpen,
    ProviderRequest,
    AccountingComplete,
    ProviderResponse,
}

impl GooglePlacesStage {
    /// Return the exact fixed diagnostic label.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AccountingOpen => "accounting-open",
            Self::ProviderRequest => "provider-request",
            Self::AccountingComplete => "accounting-complete",
            Self::ProviderResponse => "provider-response",
        }
    }
}

/// Emit only aggregate time, availability, and fixed-stage evidence.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GooglePlacesTelemetry {
    pub duration_ms: i64,
    pub available: bool,
    pub stage: GooglePlacesStage,
}

/// Closed Places request with no caller-selected host, mask, or location bias.
pub struct GooglePlacesHttpRequest {
    pub api_key: String,
    pub body: String,
    pub endpoint: &'static str,
    pub field_mask: &'static str,
    pub timeout_ms: u64,
}

/// One decoded provider place prediction.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct GooglePlacePrediction {
    pub address: Option<String>,
    pub place_id: Option<String>,
    pub primary_text: Option<String>,
    pub secondary_text: Option<String>,
}

/// Ignore query predictions and malformed values without retaining their fields.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum GooglePlacesEntry {
    Place(GooglePlacePrediction),
    Other,
}

/// Distinguish an array from an explicitly malformed suggestions field.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum GooglePlacesSuggestions {
    Array(Vec<GooglePlacesEntry>),
    Other,
}

/// Preserve whether the decoded top-level provider value was an object.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum GooglePlacesResponse {
    Object {
        suggestions: Option<GooglePlacesSuggestions>,
    },
    Other,
}

/// Separate HTTP receipt from JSON decoding, which happens after settlement.
pub struct GooglePlacesHttpResponse<Body> {
    pub body: Body,
    pub status: u16,
}

/// Preserve unresolved attempts without marking them as known provider failures.
pub enum GooglePlacesTransportOutcome<E, Body> {
    Response(GooglePlacesHttpResponse<Body>),
    Timeout,
    Failed(E),
}

/// Decode a successful body only after durable response settlement.
pub enum GooglePlacesBodyOutcome<E> {
    Decoded(GooglePlacesResponse),
    Invalid,
    Timeout,
    Failed(E),
}

/// Own clocks, transport, accounting, and isolated diagnostic delivery.
pub trait GooglePlacesProviderEffects: GoogleRoutesUsageEffects {
    type TransportError;
    type Body;

    /// Read monotonic-compatible wall milliseconds for aggregate diagnostics.
    fn now_millis(&mut self) -> i64;

    /// Execute the already-closed request exactly once.
    fn send_google_places(
        &mut self,
        request: GooglePlacesHttpRequest,
    ) -> impl Future<Output = GooglePlacesTransportOutcome<Self::TransportError, Self::Body>>;

    /// Await and decode the successful body after durable settlement.
    fn read_google_places_body(
        &mut self,
        body: Self::Body,
    ) -> impl Future<Output = GooglePlacesBodyOutcome<Self::TransportError>>;

    /// Record a sanitized event; implementations must isolate sink failures.
    fn record_google_places(&mut self, telemetry: GooglePlacesTelemetry);
}

/// Return the stable unavailable response without retaining input or provider fields.
fn unavailable() -> AddressSuggestionsResponse {
    AddressSuggestionsResponse {
        available: false,
        suggestions: Vec::new(),
    }
}

/// Perform one gated, durably accounted, fixed-host autocomplete request.
pub async fn autocomplete_google_places<E: GooglePlacesProviderEffects>(
    effects: &mut E,
    enabled: bool,
    api_key: &str,
    input: &str,
) -> AddressSuggestionsResponse {
    // disabled, unconfigured, or invalid calls perform no paid work and no diagnostic
    if !enabled || api_key.is_empty() || !valid_autocomplete_input(input) {
        return unavailable();
    }
    let started_at = effects.now_millis();
    let mut stage = GooglePlacesStage::AccountingOpen;
    let mut result = unavailable();
    let at = effects.usage_instant();
    let handle = match effects
        .open_usage(GoogleRoutesSku::AutocompleteRequests, at)
        .await
    {
        Ok(handle) => handle,
        Err(_) => {
            finish_telemetry(effects, started_at, result.available, stage);
            return result;
        }
    };
    stage = GooglePlacesStage::ProviderRequest;
    let request = GooglePlacesHttpRequest {
        api_key: api_key.to_owned(),
        body: build_places_body(input),
        endpoint: GOOGLE_PLACES_ENDPOINT,
        field_mask: GOOGLE_PLACES_FIELD_MASK,
        timeout_ms: GOOGLE_PLACES_TIMEOUT_MS,
    };
    let response = match effects.send_google_places(request).await {
        GooglePlacesTransportOutcome::Response(response) => response,
        GooglePlacesTransportOutcome::Timeout | GooglePlacesTransportOutcome::Failed(_) => {
            finish_telemetry(effects, started_at, result.available, stage);
            return result;
        }
    };
    stage = GooglePlacesStage::AccountingComplete;
    let settlement = if (200..300).contains(&response.status) {
        GoogleRoutesUsageOutcome::Success
    } else {
        GoogleRoutesUsageOutcome::KnownFailure
    };
    if effects.complete_usage(&handle, settlement).await.is_err() {
        finish_telemetry(effects, started_at, result.available, stage);
        return result;
    }
    stage = GooglePlacesStage::ProviderResponse;
    // error bodies are never parsed or exposed
    if !(200..300).contains(&response.status) {
        finish_telemetry(effects, started_at, result.available, stage);
        return result;
    }
    match effects.read_google_places_body(response.body).await {
        GooglePlacesBodyOutcome::Decoded(payload) => result = normalize_suggestions(payload),
        GooglePlacesBodyOutcome::Invalid
        | GooglePlacesBodyOutcome::Timeout
        | GooglePlacesBodyOutcome::Failed(_) => {}
    }
    finish_telemetry(effects, started_at, result.available, stage);
    result
}

/// Emit one fixed diagnostic after all provider state has been discarded.
fn finish_telemetry<E: GooglePlacesProviderEffects>(
    effects: &mut E,
    started_at: i64,
    available: bool,
    stage: GooglePlacesStage,
) {
    let duration_ms = effects.now_millis().saturating_sub(started_at).max(0);
    effects.record_google_places(GooglePlacesTelemetry {
        duration_ms,
        available,
        stage,
    });
}

/// Match the string-only validation performed by parseAddressSuggestionInput.
fn valid_autocomplete_input(input: &str) -> bool {
    let trimmed = trim_ecmascript_whitespace(input);
    trimmed.encode_utf16().count() >= 3
        && input.encode_utf16().count() <= 200
        && !input.chars().any(|character| {
            let code = u32::from(character);
            code < 32 || code == 127
        })
}

/// Serialize the exact fixed country, language, and Pacific Northwest bias.
fn build_places_body(input: &str) -> String {
    let mut body = Vec::new();
    body.extend_from_slice(b"{\"input\":");
    push_json_string(&mut body, input);
    body.extend_from_slice(
        b",\"includeQueryPredictions\":false,\"languageCode\":\"en-US\",\"regionCode\":\"us\",\"locationBias\":{\"rectangle\":{\"low\":{\"latitude\":45,\"longitude\":-125},\"high\":{\"latitude\":50,\"longitude\":-119}}}}",
    );
    String::from_utf8(body).expect("JSON writer emits valid UTF-8")
}

/// Normalize no more than five distinct, bounded place predictions.
pub(crate) fn normalize_suggestions(payload: GooglePlacesResponse) -> AddressSuggestionsResponse {
    let GooglePlacesResponse::Object { suggestions } = payload else {
        return unavailable();
    };
    let entries = match suggestions {
        None => Vec::new(),
        Some(GooglePlacesSuggestions::Array(entries)) if entries.len() <= 5 => entries,
        Some(GooglePlacesSuggestions::Array(_) | GooglePlacesSuggestions::Other) => {
            return unavailable();
        }
    };
    let mut suggestions = Vec::new();
    for entry in entries {
        let GooglePlacesEntry::Place(prediction) = entry else {
            continue;
        };
        let Some(address) = prediction.address else {
            continue;
        };
        let Some(place_id) = prediction.place_id else {
            continue;
        };
        let Some(primary_text) = prediction.primary_text else {
            continue;
        };
        let secondary_text = prediction.secondary_text.unwrap_or_default();
        // canonical shared validation and duplicate filtering precede browser delivery
        if !valid_google_place_id(&place_id)
            || !valid_text(&address, true)
            || !valid_text(&primary_text, true)
            || !valid_text(&secondary_text, false)
            || suggestions
                .iter()
                .any(|existing: &AddressSuggestion| existing.place_id == place_id)
        {
            continue;
        }
        suggestions.push(AddressSuggestion {
            address,
            place_id,
            primary_text,
            secondary_text,
        });
    }
    AddressSuggestionsResponse {
        available: true,
        suggestions,
    }
}

/// Preserve canonical bounded text semantics for provider predictions.
fn valid_text(value: &str, nonempty: bool) -> bool {
    value.encode_utf16().count() <= 200
        && (!nonempty || !trim_ecmascript_whitespace(value).is_empty())
}

#[cfg(test)]
#[path = "google_places_provider_tests.rs"]
mod tests;
