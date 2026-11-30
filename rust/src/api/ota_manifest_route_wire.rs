//! Serialize the actual top-level OTA route without the ordinary WSF API envelope.

use crate::http::{
    buffered_response::{BufferedPlan, BufferedResponse, plan_buffered},
    freshness::{Freshness, ResponseEntity},
    http_entity_digest::legacy_entity_tag_digest,
};

use super::{
    ota_manifest::{
        OtaManifestEffects, OtaManifestJson, OtaManifestResponse, OtaManifestRouteBody,
        handle_post_ota_manifest,
    },
    public_schedule_json::{ScheduleJsonWriter, ScheduleWireError},
};

/// Complete top-level OTA response metadata and the exact JSON representation.
pub struct OtaManifestWireResponse {
    pub cache_control: Option<&'static str>,
    pub cdn_cache_control: Option<&'static str>,
    pub content_type: &'static str,
    pub status: u16,
    pub surrogate_control: Option<&'static str>,
    pub x_robots_tag: Option<&'static str>,
    representation: Vec<u8>,
}

impl OtaManifestWireResponse {
    /// Lend the exact bytes returned to the native updater.
    pub fn representation(&self) -> &[u8] {
        &self.representation
    }

    /// Apply the installed buffered sender without granting POST freshness semantics.
    pub fn plan_post<'body, 'request>(
        &'body self,
        freshness: Freshness<'request>,
    ) -> BufferedPlan<'body, 'request> {
        plan_buffered(
            BufferedResponse {
                method: "POST",
                status: self.status,
                body: Some(&self.representation),
                entity: ResponseEntity::default(),
                freshness,
                transfer_encoding_present: false,
                generate_strong_etag: true,
            },
            legacy_entity_tag_digest,
        )
    }
}

/// Select and serialize one decoded OTA request through the existing service boundary.
pub async fn serve_ota_manifest_route<E: OtaManifestEffects>(
    input: &OtaManifestJson,
    effects: &E,
) -> Result<OtaManifestWireResponse, ScheduleWireError> {
    encode_ota_manifest_response(handle_post_ota_manifest(input, effects).await)
}

/// Preserve the actual runtime release shape rather than the narrower declared client union.
pub fn encode_ota_manifest_response(
    response: OtaManifestResponse,
) -> Result<OtaManifestWireResponse, ScheduleWireError> {
    let mut writer = ScheduleJsonWriter::new();
    match response.body {
        OtaManifestRouteBody::Available(release) => writer.object(|object| {
            object.string("channel", release.channel.as_str())?;
            object.string("checksum", &release.checksum)?;
            object.string("url", &release.url)?;
            object.string("version", release.version.as_str())
        })?,
        OtaManifestRouteBody::NoUpdate(no_update) => writer.object(|object| {
            object.string("error", no_update.error.as_str())?;
            object.string("kind", no_update.kind.as_str())?;
            object.string("message", &no_update.message)
        })?,
    }
    let metadata = response.metadata;
    Ok(OtaManifestWireResponse {
        cache_control: metadata.cache_control,
        cdn_cache_control: metadata.cdn_cache_control,
        content_type: metadata.content_type,
        status: metadata.status,
        surrogate_control: metadata.surrogate_control,
        x_robots_tag: metadata.x_robots_tag,
        representation: writer.finish(),
    })
}

#[cfg(test)]
#[path = "ota_manifest_route_wire_tests.rs"]
mod tests;
