//! Execute an admitted ordinary OTA manifest POST through the existing raw route owner.
//!
//! The common decoder owns JSON parsing. The canonical OTA dispatcher and route retain
//! manifest validation, release selection, top-level JSON bytes, and POST sender policy.

use crate::http::{
    buffered_response::BufferedPlan, cache::CacheHeaders, freshness::Freshness,
    ordinary_request_body::BoundOrdinaryApplicationRequest, rate_limit::Draft8Headers,
};

use super::{
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ota_manifest::{OtaManifestEffects, OtaManifestJson},
    ota_manifest_route_wire::OtaManifestWireResponse,
    ota_schedule_ordinary_dispatch::{
        OtaScheduleOrdinaryDispatch, OtaScheduleOrdinaryDispatchInput, OtaScheduleOrdinaryRoute,
        dispatch_ota_schedule_ordinary,
    },
    public_schedule_json::ScheduleWireError,
};

/// One completed raw OTA response retaining every admitted outer response field.
pub struct OrdinaryOtaManifestResponse<'request> {
    pub allow_origin: Option<&'request str>,
    pub cache: CacheHeaders,
    pub rate: Option<Draft8Headers>,
    pub strict_transport_security: Option<&'static str>,
    pub vary_append: Option<&'static str>,
    response: OtaManifestWireResponse,
}

impl OrdinaryOtaManifestResponse<'_> {
    /// Apply the existing POST sender without conditional-read semantics.
    pub fn plan<'body, 'headers>(
        &'body self,
        freshness: Freshness<'headers>,
    ) -> OrdinaryOtaManifestResponsePlan<'body, 'headers> {
        let buffered = self.response.plan_post(freshness);
        OrdinaryOtaManifestResponsePlan {
            content_type: (!buffered.strip_content_type).then_some(self.response.content_type),
            robots: self.response.x_robots_tag,
            buffered,
        }
    }

    /// Lend the exact top-level bytes returned to the native updater.
    pub fn representation(&self) -> &[u8] {
        self.response.representation()
    }
}

/// Final raw OTA representation fields beside the shared buffered sender result.
pub struct OrdinaryOtaManifestResponsePlan<'body, 'headers> {
    pub buffered: BufferedPlan<'body, 'headers>,
    pub content_type: Option<&'static str>,
    pub robots: Option<&'static str>,
}

/// Return unrelated admitted requests to their original application owner unchanged.
pub enum OrdinaryOtaManifest<'request> {
    Response(OrdinaryOtaManifestResponse<'request>),
    Other(BoundOrdinaryApplicationRequest<'request, OtaManifestJson>),
}

/// Dispatch and execute one admitted OTA manifest request through its raw owner.
pub async fn execute_ordinary_ota_manifest<'request, E>(
    request: BoundOrdinaryApplicationRequest<'request, OtaManifestJson>,
    environment: OrdinaryRuntimeEnvironment,
    effects: &E,
) -> Result<OrdinaryOtaManifest<'request>, ScheduleWireError>
where
    E: OtaManifestEffects,
{
    let input = request.body().cloned().map_or_else(
        OtaScheduleOrdinaryDispatchInput::without_ota_body,
        OtaScheduleOrdinaryDispatchInput::ota_manifest,
    );
    let resolution = request.resolution(environment);
    let OtaScheduleOrdinaryDispatch::Route(OtaScheduleOrdinaryRoute::OtaManifest(route)) =
        dispatch_ota_schedule_ordinary(&resolution, input)
    else {
        return Ok(OrdinaryOtaManifest::Other(request));
    };
    let response = route.execute(effects).await?;
    Ok(OrdinaryOtaManifest::Response(finish_ota_manifest(
        request, response,
    )))
}

/// Bind exact route metadata and bytes to their already-admitted outer fields.
fn finish_ota_manifest<'request>(
    request: BoundOrdinaryApplicationRequest<'request, OtaManifestJson>,
    response: OtaManifestWireResponse,
) -> OrdinaryOtaManifestResponse<'request> {
    let strict_transport_security = request.ingress().selection().strict_transport_security;
    OrdinaryOtaManifestResponse {
        allow_origin: request.cors.origin,
        cache: CacheHeaders {
            cache_control: response.cache_control,
            cdn_cache_control: response.cdn_cache_control,
            surrogate_control: response.surrogate_control,
        },
        rate: request.rate_headers,
        strict_transport_security,
        vary_append: request.cors.vary,
        response,
    }
}

#[cfg(test)]
#[path = "ordinary_ota_manifest_application_tests.rs"]
mod tests;
