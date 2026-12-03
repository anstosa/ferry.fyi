//! Connect decoded ad POST bodies, actual route handlers, and the ordinary buffered sender.

use js_json_text::{Json, Kind, Limits, coerce};

use crate::{
    contract::WsfStatus,
    http::{
        body_policy::BodyProfile,
        buffered_response::{BufferedPlan, BufferedResponse, plan_buffered},
        freshness::{Freshness, ResponseEntity},
        http_entity_digest::legacy_entity_tag_digest,
    },
};

use super::{
    ad_exposure_route::{
        AdExposure, AdExposureApiEnvelope, AdExposureAuth, AdExposureEffects, AdExposureInput,
        AdExposureOrigin, AdExposurePlacementKey, AdExposureResponse, AdExposureResponseBody,
        handle_post_ad_exposure_with_status,
    },
    ad_mutation_route::{
        AdClickInput, AdMeasureInput, AdMutationApiEnvelope, AdMutationEffects,
        AdMutationEventInput, AdMutationResponse, AdMutationResponseBody, AdMutationStringField,
        handle_post_ad_click_with_status, handle_post_ad_measure_with_status,
    },
    public_read_wire::write_wsf_status,
    public_schedule_json::{ScheduleJsonWriter, ScheduleWireError},
};

/// Preserve route-specific headers and distinguish an absent body from an empty representation.
pub struct AdRouteWireResponse {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: Option<&'static str>,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub www_authenticate: Option<String>,
    pub x_robots_tag: &'static str,
    representation: Option<Vec<u8>>,
}

impl AdRouteWireResponse {
    /// Expose exact bytes only when the current controller actually sends JSON.
    pub fn representation(&self) -> Option<&[u8]> {
        self.representation.as_deref()
    }

    /// Finalize the POST response without applying conditional GET freshness.
    pub fn plan_post<'body, 'request>(
        &'body self,
        freshness: Freshness<'request>,
    ) -> BufferedPlan<'body, 'request> {
        plan_buffered(
            BufferedResponse {
                method: "POST",
                status: self.status,
                body: self.representation(),
                entity: ResponseEntity::default(),
                freshness,
                transfer_encoding_present: false,
                generate_strong_etag: true,
            },
            legacy_entity_tag_digest,
        )
    }
}

/// Read only an already-decoded object rather than introducing a second JSON parser.
fn object_root<J: Json>(json: &J, root: Option<J::Node>) -> Option<J::Node> {
    root.filter(|node| matches!(json.kind(*node), Kind::Object))
}

/// Preserve the controller's strict string field checks.
fn exact_string<'a, J: Json>(json: &'a J, root: J::Node, key: &str) -> Option<&'a str> {
    match json.kind(json.field(root, key)?) {
        Kind::String(value) => Some(value),
        _ => None,
    }
}

/// Pass missing or nonstring fields through the existing typed rejection path.
fn mutation_field<'a, J: Json>(json: &'a J, root: J::Node, key: &str) -> AdMutationStringField<'a> {
    exact_string(json, root, key).map_or(
        AdMutationStringField::MissingOrOther,
        AdMutationStringField::String,
    )
}

/// Delegate exposure handling and sample WSF status only at the final send.
pub async fn serve_ad_exposure_json_route<E: AdExposureEffects, J: Json>(
    auth: AdExposureAuth<'_, '_>,
    origin: AdExposureOrigin<'_>,
    json: &J,
    root: Option<J::Node>,
    status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> Result<AdRouteWireResponse, ScheduleWireError> {
    let input =
        object_root(json, root).map_or(AdExposureInput::Other, |root| AdExposureInput::Object {
            placement_key: exact_string(json, root, "placementKey").map_or(
                AdExposurePlacementKey::MissingOrOther,
                AdExposurePlacementKey::String,
            ),
        });
    encode_exposure(handle_post_ad_exposure_with_status(auth, origin, input, status, effects).await)
}

/// Project the original measurement event kind with its ordinary JavaScript text.
pub async fn serve_ad_measure_json_route<E: AdMutationEffects, J: Json>(
    auth: AdExposureAuth<'_, '_>,
    origin: AdExposureOrigin<'_>,
    json: &J,
    root: Option<J::Node>,
    status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> Result<AdRouteWireResponse, ScheduleWireError> {
    // the decoded view is bounded by the existing ads parser before this adapter is entered
    let response = match object_root(json, root) {
        None => {
            handle_post_ad_measure_with_status(auth, origin, AdMeasureInput::Other, status, effects)
                .await
        }
        Some(root) => {
            let event = json.field(root, "event");
            let token = mutation_field(json, root, "token");
            // bound conversion by the existing representation limit with room for numeric expansion
            let limit = BodyProfile::AdsJson.limit();
            let text = coerce(
                json,
                event,
                Limits {
                    bytes: limit * 24,
                    depth: limit,
                    visits: limit * 2,
                },
            );
            let event = match &text {
                Ok(text) => match event.map(|node| json.kind(node)) {
                    Some(Kind::String(_)) => AdMutationEventInput::String(text.as_str()),
                    Some(Kind::Array) => AdMutationEventInput::Array(text.as_str()),
                    _ => AdMutationEventInput::Other(text.as_str()),
                },
                Err(_) => AdMutationEventInput::StringificationFailed,
            };
            handle_post_ad_measure_with_status(
                auth,
                origin,
                AdMeasureInput::Object { event, token },
                status,
                effects,
            )
            .await
        }
    };
    encode_mutation(response)
}

/// Delegate click resolution using only the original strict JSON string fields.
pub async fn serve_ad_click_json_route<E: AdMutationEffects, J: Json>(
    auth: AdExposureAuth<'_, '_>,
    origin: AdExposureOrigin<'_>,
    json: &J,
    root: Option<J::Node>,
    status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> Result<AdRouteWireResponse, ScheduleWireError> {
    let input = object_root(json, root).map_or(AdClickInput::Other, |root| AdClickInput::Object {
        campaign_id: mutation_field(json, root, "campaignId"),
        token: mutation_field(json, root, "token"),
    });
    encode_mutation(handle_post_ad_click_with_status(auth, origin, input, status, effects).await)
}

/// Serialize status-first controller sends and body-first shared errors in their source order.
fn envelope(
    status: WsfStatus,
    shared_error: bool,
    body: impl FnOnce(&mut ScheduleJsonWriter) -> Result<(), ScheduleWireError>,
) -> Result<Vec<u8>, ScheduleWireError> {
    let mut writer = ScheduleJsonWriter::new();
    writer.object(|object| {
        // the source error handler passes an already-wrapped object to Express
        if shared_error {
            object.field("body", body)?;
            object.field("wsfStatus", |writer| write_wsf_status(writer, status))
        } else {
            object.field("wsfStatus", |writer| write_wsf_status(writer, status))?;
            object.field("body", body)
        }
    })?;
    Ok(writer.finish())
}

/// Preserve null rather than omitted exposure fields and the service constructor order.
fn write_exposure(
    writer: &mut ScheduleJsonWriter,
    exposure: &AdExposure,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| {
        object.field("creative", |writer| match &exposure.creative {
            Some(creative) => writer.object(|object| {
                object.string("advertiserName", &creative.advertiser_name)?;
                object.string("body", &creative.body)?;
                object.string("campaignId", &creative.campaign_id)?;
                object.string("headline", &creative.headline)?;
                object.string("placementKey", &creative.placement_key)?;
                object.string("targetUrl", &creative.target_url)
            }),
            None => writer.null(),
        })?;
        object.field("expiresAt", |writer| match &exposure.expires_at {
            Some(value) => writer.string(value),
            None => writer.null(),
        })?;
        object.field("token", |writer| match &exposure.token {
            Some(value) => writer.string(value),
            None => writer.null(),
        })
    })
}

/// Encode an actual exposure result without resampling status or running another effect.
pub fn encode_exposure(
    response: AdExposureResponse,
) -> Result<AdRouteWireResponse, ScheduleWireError> {
    let (status, body, shared_error) = match response.envelope {
        AdExposureApiEnvelope::Route { wsf_status, body } => (wsf_status, body, false),
        AdExposureApiEnvelope::ErrorHandler { wsf_status, body } => (wsf_status, body, true),
    };
    let representation = envelope(status, shared_error, |writer| match body {
        AdExposureResponseBody::Exposure(exposure) => write_exposure(writer, &exposure),
        AdExposureResponseBody::Error(error) => {
            writer.object(|object| object.string("error", error.value()))
        }
    })?;
    let metadata = response.metadata;
    Ok(AdRouteWireResponse {
        cache_control: metadata.cache_control,
        cdn_cache_control: metadata.cdn_cache_control,
        content_type: Some(metadata.content_type),
        status: metadata.status,
        surrogate_control: metadata.surrogate_control,
        www_authenticate: metadata.www_authenticate,
        x_robots_tag: metadata.x_robots_tag,
        representation: Some(representation),
    })
}

/// Encode an actual mutation result including bodyless successful measurement.
pub fn encode_mutation(
    response: AdMutationResponse,
) -> Result<AdRouteWireResponse, ScheduleWireError> {
    let representation = match response.envelope {
        AdMutationApiEnvelope::NoBody => None,
        AdMutationApiEnvelope::Route { wsf_status, body } => {
            Some(envelope(wsf_status, false, |writer| {
                write_mutation(writer, &body)
            })?)
        }
        AdMutationApiEnvelope::ErrorHandler { body, wsf_status } => {
            Some(envelope(wsf_status, true, |writer| {
                write_mutation(writer, &body)
            })?)
        }
    };
    let metadata = response.metadata;
    Ok(AdRouteWireResponse {
        cache_control: metadata.cache_control,
        cdn_cache_control: metadata.cdn_cache_control,
        content_type: metadata.content_type,
        status: metadata.status,
        surrogate_control: metadata.surrogate_control,
        www_authenticate: metadata.www_authenticate,
        x_robots_tag: metadata.x_robots_tag,
        representation,
    })
}

/// Serialize only the existing typed destination or canonical public error.
fn write_mutation(
    writer: &mut ScheduleJsonWriter,
    body: &AdMutationResponseBody,
) -> Result<(), ScheduleWireError> {
    writer.object(|object| match body {
        AdMutationResponseBody::Error(error) => object.string("error", error.value()),
        AdMutationResponseBody::TargetUrl(url) => object.string("targetUrl", url),
    })
}

#[cfg(test)]
#[path = "ad_route_wire_tests.rs"]
mod tests;
