//! actual paid public route orchestration without a physical HTTP listener

use js_json_text::Kind;

use crate::{
    contract::WsfStatus,
    http::api_policy::{ApiError, ErrorEnvelope},
    ssr::snapshot_scalars::push_json_string,
};

use super::{
    address_suggestions::{
        AddressSuggestionApiEnvelope, AddressSuggestionDailyAdmission,
        AddressSuggestionInputCandidate, AddressSuggestionProcessAdmission,
        AddressSuggestionProcessDecision, AddressSuggestionProviderOutcome,
        AddressSuggestionRequestDecision, AddressSuggestionResponse, AddressSuggestionResponseBody,
        begin_address_suggestion_daily_admission_with_status,
        begin_post_address_suggestions_with_status,
        complete_address_suggestion_process_admission_with_status,
        complete_post_address_suggestions_with_status,
    },
    google_places_provider::{GooglePlacesProviderEffects, autocomplete_google_places},
    paid_public_request_json::{
        PaidPublicRequestJson, project_address_suggestion_candidate,
        project_sailing_recommendation_candidate,
    },
    sailing_recommendation_compute::is_recommendation_direction,
    sailing_recommendation_identity::unavailable_recommendation,
    sailing_recommendation_service::{
        SailingRecommendationServiceEffects, serve_sailing_recommendation,
    },
    sailing_recommendation_wire::{
        SailingRecommendationWireError, append_sailing_recommendation_payload,
    },
    sailing_recommendations::{
        SailingRecommendationAdmission, SailingRecommendationApiEnvelope,
        SailingRecommendationComputeOutcome, SailingRecommendationRequestCandidate,
        SailingRecommendationRequestDecision, SailingRecommendationResponse,
        SailingRecommendationResponseBody, begin_post_sailing_recommendation_with_status,
        complete_post_sailing_recommendation_with_status,
        generated_request::{
            RecommendationFailureReason, SailingRecommendationResponse as Payload, TravelMode,
        },
        quota_travel_mode,
    },
};

/// complete buffered HTTP representation and immutable response metadata
pub struct PaidPublicWireResponse {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: &'static str,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub www_authenticate: Option<String>,
    pub x_robots_tag: &'static str,
    pub(crate) representation: Vec<u8>,
}

impl PaidPublicWireResponse {
    /// lend the exact body bytes to the future physical HTTP sender
    pub fn representation(&self) -> &[u8] {
        &self.representation
    }
}

/// serialize one already-selected ordinary API error without reclassifying policy
pub fn write_paid_public_api_error(
    error: ApiError<'_>,
    wsf_status: WsfStatus,
) -> PaidPublicWireResponse {
    let mut writer = RouteJsonWriter::new();
    // sendApiError inserts the body before mutable WSF status when wrapped
    match error.envelope {
        ErrorEnvelope::Bare => writer.object(|body| {
            body.field("error", |writer| writer.string(error.code.wire()));
        }),
        ErrorEnvelope::WithWsfStatus => writer.object(|envelope| {
            envelope.field("body", |writer| {
                writer.object(|body| {
                    body.field("error", |writer| writer.string(error.code.wire()));
                });
            });
            envelope.field("wsfStatus", |writer| writer.wsf_status(wsf_status));
        }),
    }
    PaidPublicWireResponse {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_type: "application/json; charset=utf-8",
        status: error.status,
        surrogate_control: "no-store",
        www_authenticate: error.www_authenticate.map(str::to_owned),
        x_robots_tag: "noindex, noarchive",
        representation: writer.finish(),
    }
}

/// read WSF status only when an ordinary or error response is ready to send
pub trait PaidPublicRouteStatus {
    /// sample the mutable status object at the final response boundary
    fn wsf_status(&mut self) -> WsfStatus;
}

/// own the address route's separate process-wide provider admission and configuration
pub trait AddressSuggestionRouteEffects:
    GooglePlacesProviderEffects + PaidPublicRouteStatus
{
    type RouteError;

    /// admit this endpoint through its own process-local bucket after validation
    fn admit_address_provider_call(&mut self) -> Result<bool, Self::RouteError>;

    /// read the explicit default-off Places gate without opening provider work
    fn google_places_enabled(&mut self) -> bool;

    /// copy the server-only credential before lending the effects owner to the provider
    fn google_places_api_key(&mut self) -> String;
}

/// project one decoded JSON body and execute the address route
pub async fn serve_address_suggestion_json_route<E, J>(
    effects: &mut E,
    json: &J,
    root: J::Node,
    daily_admission: AddressSuggestionDailyAdmission,
) -> AddressSuggestionResponse
where
    E: AddressSuggestionRouteEffects,
    J: PaidPublicRequestJson,
{
    // address daily admission occurs before route body projection
    if let Some(response) =
        begin_address_suggestion_daily_admission_with_status(daily_admission, || {
            effects.wsf_status()
        })
    {
        return response;
    }
    // admitted decoded bodies project into the canonical candidate
    let candidate = match project_address_suggestion_candidate(json, root) {
        Ok(candidate) => candidate,
        Err(_) => {
            return complete_post_address_suggestions_with_status(
                AddressSuggestionProviderOutcome::Failed,
                || effects.wsf_status(),
            );
        }
    };
    serve_address_suggestion_route(
        effects,
        &candidate,
        AddressSuggestionDailyAdmission::Admitted,
    )
    .await
}

/// Build the outer minute quota response without invoking the nested daily limiter.
pub fn serve_address_suggestion_minute_limit_route<E>(effects: &mut E) -> AddressSuggestionResponse
where
    E: PaidPublicRouteStatus,
{
    begin_address_suggestion_daily_admission_with_status(
        AddressSuggestionDailyAdmission::Limited,
        || effects.wsf_status(),
    )
    .expect("the fixed limited admission is terminal")
}

/// execute the installed address controller ordering through the actual Places adapter
pub async fn serve_address_suggestion_route<E>(
    effects: &mut E,
    candidate: &AddressSuggestionInputCandidate,
    daily_admission: AddressSuggestionDailyAdmission,
) -> AddressSuggestionResponse
where
    E: AddressSuggestionRouteEffects,
{
    let first = begin_post_address_suggestions_with_status(candidate, daily_admission, || {
        effects.wsf_status()
    });
    // terminal daily or validation responses skip process admission
    let input = match first {
        AddressSuggestionRequestDecision::Respond(response) => return response,
        AddressSuggestionRequestDecision::CheckProcessAdmission(input) => input,
    };
    // process admission stays separate from the shared recommendation bucket
    let process_admission = match effects.admit_address_provider_call() {
        Ok(true) => AddressSuggestionProcessAdmission::Admitted,
        Ok(false) => AddressSuggestionProcessAdmission::Limited,
        Err(_) => AddressSuggestionProcessAdmission::Failed,
    };
    let second =
        complete_address_suggestion_process_admission_with_status(input, process_admission, || {
            effects.wsf_status()
        });
    // terminal process responses skip provider configuration and transport
    let input = match second {
        AddressSuggestionProcessDecision::Respond(response) => return response,
        AddressSuggestionProcessDecision::QueryProvider(input) => input,
    };
    let api_key = effects.google_places_api_key();
    let enabled = effects.google_places_enabled();
    let response = autocomplete_google_places(effects, enabled, &api_key, &input).await;
    complete_post_address_suggestions_with_status(
        AddressSuggestionProviderOutcome::Completed(response),
        || effects.wsf_status(),
    )
}

/// serialize one address route result with the installed wrapper field ordering
pub fn write_address_suggestion_route_response(
    response: &AddressSuggestionResponse,
) -> PaidPublicWireResponse {
    let mut writer = RouteJsonWriter::new();
    // route and error-handler envelopes retain their installed insertion order
    writer.object(|envelope| match &response.envelope {
        AddressSuggestionApiEnvelope::Route { body, wsf_status } => {
            envelope.field("wsfStatus", |writer| writer.wsf_status(*wsf_status));
            envelope.field("body", |writer| writer.address_body(body));
        }
        AddressSuggestionApiEnvelope::ErrorHandler { body, wsf_status } => {
            envelope.field("body", |writer| writer.address_body(body));
            envelope.field("wsfStatus", |writer| writer.wsf_status(*wsf_status));
        }
    });
    PaidPublicWireResponse {
        cache_control: response.metadata.cache_control,
        cdn_cache_control: response.metadata.cdn_cache_control,
        content_type: response.metadata.content_type,
        status: response.metadata.status,
        surrogate_control: response.metadata.surrogate_control,
        www_authenticate: None,
        x_robots_tag: response.metadata.x_robots_tag,
        representation: writer.finish(),
    }
}

/// result of the one daily limiter shared by both recommendation protocol paths
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SailingRecommendationDailyAdmission {
    Admitted,
    Limited { observed_at: f64 },
    Failed,
}

/// execute daily admission, parsing, the actual service, and the final API wrapper
pub async fn serve_sailing_recommendation_route<E>(
    effects: &mut E,
    candidate: SailingRecommendationRequestCandidate,
    path: &str,
    daily_admission: SailingRecommendationDailyAdmission,
) -> SailingRecommendationResponse<Payload>
where
    E: SailingRecommendationServiceEffects + PaidPublicRouteStatus,
{
    // one shared daily result serves both protocol paths
    let admission = match daily_admission {
        SailingRecommendationDailyAdmission::Admitted => SailingRecommendationAdmission::Admitted,
        SailingRecommendationDailyAdmission::Limited { observed_at } => {
            let mode = quota_travel_mode(&candidate, is_recommendation_direction);
            SailingRecommendationAdmission::Limited(unavailable_recommendation(
                mode,
                RecommendationFailureReason::ProviderQuotaUnavailable,
                observed_at,
            ))
        }
        SailingRecommendationDailyAdmission::Failed => SailingRecommendationAdmission::Failed,
    };
    let decision = begin_post_sailing_recommendation_with_status(
        candidate,
        path,
        admission,
        is_recommendation_direction,
        || effects.wsf_status(),
    );
    // only admitted valid calls reach the actual service
    let compute = match decision {
        SailingRecommendationRequestDecision::Respond(response) => return response,
        SailingRecommendationRequestDecision::Compute(compute) => compute,
    };
    let payload = serve_sailing_recommendation(effects, &compute).await;
    complete_post_sailing_recommendation_with_status(
        SailingRecommendationComputeOutcome::Completed(payload),
        || effects.wsf_status(),
    )
}

/// project one decoded JSON body and execute the selected recommendation protocol
pub async fn serve_sailing_recommendation_json_route<E, J>(
    effects: &mut E,
    json: &J,
    root: J::Node,
    path: &str,
    daily_admission: SailingRecommendationDailyAdmission,
) -> SailingRecommendationResponse<Payload>
where
    E: SailingRecommendationServiceEffects + PaidPublicRouteStatus,
    J: PaidPublicRequestJson,
{
    // daily store failure aborts before the limiter handler projects a mode
    if matches!(daily_admission, SailingRecommendationDailyAdmission::Failed) {
        return complete_post_sailing_recommendation_with_status(
            SailingRecommendationComputeOutcome::Failed,
            || effects.wsf_status(),
        );
    }
    // projection inconsistency follows the shared error-handler boundary
    let candidate = match project_sailing_recommendation_candidate(json, root) {
        Ok(candidate) => candidate,
        Err(_) => {
            return complete_post_sailing_recommendation_with_status(
                SailingRecommendationComputeOutcome::Failed,
                || effects.wsf_status(),
            );
        }
    };
    serve_sailing_recommendation_route(effects, candidate, path, daily_admission).await
}

/// Project only the body mode read by the ordinary minute limiter's handler.
pub fn serve_sailing_recommendation_minute_limit_json_route<E, J>(
    effects: &mut E,
    json: &J,
    root: J::Node,
) -> SailingRecommendationResponse<Payload>
where
    E: PaidPublicRouteStatus + SailingRecommendationServiceEffects,
    J: PaidPublicRequestJson,
{
    let mode = json
        .field(root, "mode")
        .and_then(|node| match json.kind(node) {
            Kind::String(value) => TravelMode::parse(value),
            _ => None,
        })
        .unwrap_or(TravelMode::Drive);
    let observed_at = effects.now_seconds();
    serve_sailing_recommendation_minute_limit_route(effects, mode, observed_at)
}

/// Project the full daily-limiter mode before sampling its quota response clock.
pub fn serve_sailing_recommendation_daily_limit_json_route<E, J>(
    effects: &mut E,
    json: &J,
    root: J::Node,
) -> SailingRecommendationResponse<Payload>
where
    E: PaidPublicRouteStatus + SailingRecommendationServiceEffects,
    J: PaidPublicRequestJson,
{
    let candidate = match project_sailing_recommendation_candidate(json, root) {
        Ok(candidate) => candidate,
        Err(_) => {
            return complete_post_sailing_recommendation_with_status(
                SailingRecommendationComputeOutcome::Failed,
                || effects.wsf_status(),
            );
        }
    };
    serve_sailing_recommendation_daily_limit_route(effects, candidate)
}

/// Validate one daily-limit candidate mode before sampling its response clock.
pub fn serve_sailing_recommendation_daily_limit_route<E>(
    effects: &mut E,
    candidate: SailingRecommendationRequestCandidate,
) -> SailingRecommendationResponse<Payload>
where
    E: PaidPublicRouteStatus + SailingRecommendationServiceEffects,
{
    let mode = quota_travel_mode(&candidate, is_recommendation_direction);
    let observed_at = effects.now_seconds();
    serve_sailing_recommendation_minute_limit_route(effects, mode, observed_at)
}

/// Build the outer minute quota wrapper without daily, validation, or process effects.
pub fn serve_sailing_recommendation_minute_limit_route<E>(
    effects: &mut E,
    mode: TravelMode,
    observed_at: f64,
) -> SailingRecommendationResponse<Payload>
where
    E: PaidPublicRouteStatus,
{
    let payload = unavailable_recommendation(
        mode,
        RecommendationFailureReason::ProviderQuotaUnavailable,
        observed_at,
    );
    let decision = begin_post_sailing_recommendation_with_status(
        SailingRecommendationRequestCandidate {
            arriving_terminal_id: None,
            buffer_minutes: None,
            departing_terminal_id: None,
            has_unknown_keys: false,
            key_count: 0,
            mode: None,
            origin: super::sailing_recommendations::RecommendationOriginCandidate::Invalid,
        },
        "/",
        SailingRecommendationAdmission::Limited(payload),
        is_recommendation_direction,
        || effects.wsf_status(),
    );
    match decision {
        SailingRecommendationRequestDecision::Respond(response) => response,
        SailingRecommendationRequestDecision::Compute(_) => {
            unreachable!("the fixed limited admission cannot compute")
        }
    }
}

/// serialize one recommendation route result with the installed wrapper field ordering
pub fn write_sailing_recommendation_route_response(
    response: &SailingRecommendationResponse<Payload>,
) -> Result<PaidPublicWireResponse, SailingRecommendationWireError> {
    let mut writer = RouteJsonWriter::new();
    // route and error-handler envelopes retain their installed insertion order
    match &response.envelope {
        SailingRecommendationApiEnvelope::Route { body, wsf_status } => {
            writer.object_result(|envelope| {
                envelope.field("wsfStatus", |writer| writer.wsf_status(*wsf_status));
                envelope.field_result("body", |writer| writer.sailing_body(body))
            })?;
        }
        SailingRecommendationApiEnvelope::ErrorHandler { body, wsf_status } => {
            writer.object_result(|envelope| {
                envelope.field_result("body", |writer| writer.sailing_body(body))?;
                envelope.field("wsfStatus", |writer| writer.wsf_status(*wsf_status));
                Ok(())
            })?;
        }
    }
    Ok(PaidPublicWireResponse {
        cache_control: response.metadata.cache_control,
        cdn_cache_control: response.metadata.cdn_cache_control,
        content_type: response.metadata.content_type,
        status: response.metadata.status,
        surrogate_control: response.metadata.surrogate_control,
        www_authenticate: None,
        x_robots_tag: response.metadata.x_robots_tag,
        representation: writer.finish(),
    })
}

/// minimal direct JSON writer for the two paid route envelopes
struct RouteJsonWriter {
    bytes: Vec<u8>,
}

impl RouteJsonWriter {
    /// create one response buffer without an intermediate JSON tree
    fn new() -> Self {
        Self { bytes: Vec::new() }
    }

    /// transfer the completed representation to the buffered response owner
    fn finish(self) -> Vec<u8> {
        self.bytes
    }

    /// write a JSON object and scope separators to that object
    fn object(&mut self, fields: impl FnOnce(&mut RouteJsonObject<'_>)) {
        self.bytes.push(b'{');
        fields(&mut RouteJsonObject {
            writer: self,
            separated: false,
        });
        self.bytes.push(b'}');
    }

    /// write a fallible JSON object without hiding scalar projection errors
    fn object_result(
        &mut self,
        fields: impl FnOnce(&mut RouteJsonObject<'_>) -> Result<(), SailingRecommendationWireError>,
    ) -> Result<(), SailingRecommendationWireError> {
        self.bytes.push(b'{');
        fields(&mut RouteJsonObject {
            writer: self,
            separated: false,
        })?;
        self.bytes.push(b'}');
        Ok(())
    }

    /// write one string through the shared ECMAScript-compatible scalar owner
    fn string(&mut self, value: &str) {
        push_json_string(&mut self.bytes, value);
    }

    /// write one boolean without allocating a temporary string
    fn boolean(&mut self, value: bool) {
        self.bytes
            .extend_from_slice(if value { b"true" } else { b"false" });
    }

    /// write the WSF status object with optional fields omitted exactly
    fn wsf_status(&mut self, status: WsfStatus) {
        self.object(|object| {
            // optional fields retain their insertion position when present
            if let Some(value) = status.core_ready {
                object.field("coreReady", |writer| writer.boolean(value));
            }
            object.field("offline", |writer| writer.boolean(status.offline));
            // warming follows offline in the canonical mutable source object
            if let Some(value) = status.warming {
                object.field("warming", |writer| writer.boolean(value));
            }
        });
    }

    /// write one controller body without reordering provider projections
    fn address_body(&mut self, body: &AddressSuggestionResponseBody) {
        self.object(|object| match body {
            AddressSuggestionResponseBody::Error(error) => {
                object.field("error", |writer| writer.string(error.value()));
            }
            AddressSuggestionResponseBody::Suggestions(response) => {
                object.field("available", |writer| writer.boolean(response.available));
                object.field("suggestions", |writer| {
                    writer.bytes.push(b'[');
                    // preserve provider-normalized order and duplicate filtering
                    for (index, suggestion) in response.suggestions.iter().enumerate() {
                        // delimit only entries after the first suggestion
                        if index != 0 {
                            writer.bytes.push(b',');
                        }
                        writer.object(|suggestion_object| {
                            suggestion_object
                                .field("address", |writer| writer.string(&suggestion.address));
                            suggestion_object
                                .field("placeId", |writer| writer.string(&suggestion.place_id));
                            suggestion_object.field("primaryText", |writer| {
                                writer.string(&suggestion.primary_text)
                            });
                            suggestion_object.field("secondaryText", |writer| {
                                writer.string(&suggestion.secondary_text)
                            });
                        });
                    }
                    writer.bytes.push(b']');
                });
            }
        });
    }

    /// write either the canonical recommendation payload or one fixed error
    fn sailing_body(
        &mut self,
        body: &SailingRecommendationResponseBody<Payload>,
    ) -> Result<(), SailingRecommendationWireError> {
        // fixed errors remain objects while payload bytes embed directly
        match body {
            SailingRecommendationResponseBody::Error(error) => {
                self.object(|object| {
                    object.field("error", |writer| writer.string(error.value()));
                });
                Ok(())
            }
            SailingRecommendationResponseBody::Recommendation(payload) => {
                append_sailing_recommendation_payload(&mut self.bytes, payload)
            }
        }
    }
}

/// field-scoped separator state for one direct JSON object
struct RouteJsonObject<'a> {
    writer: &'a mut RouteJsonWriter,
    separated: bool,
}

impl RouteJsonObject<'_> {
    /// append one key and value while preserving insertion order
    fn field(&mut self, key: &str, value: impl FnOnce(&mut RouteJsonWriter)) {
        // delimit only fields after the first present member
        if self.separated {
            self.writer.bytes.push(b',');
        }
        self.separated = true;
        self.writer.string(key);
        self.writer.bytes.push(b':');
        value(self.writer);
    }

    /// append one fallible field while retaining the same separator state
    fn field_result(
        &mut self,
        key: &str,
        value: impl FnOnce(&mut RouteJsonWriter) -> Result<(), SailingRecommendationWireError>,
    ) -> Result<(), SailingRecommendationWireError> {
        // delimit only fields after the first present member
        if self.separated {
            self.writer.bytes.push(b',');
        }
        self.separated = true;
        self.writer.string(key);
        self.writer.bytes.push(b':');
        value(self.writer)
    }
}

#[cfg(test)]
#[path = "paid_public_routes_tests.rs"]
mod tests;
