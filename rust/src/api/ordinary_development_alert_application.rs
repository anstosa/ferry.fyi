//! execute admitted development alert requests through the existing typed model owner.
//!
//! common JSON decoding remains outside this boundary. The canonical development alert dispatcher
//! retains the environment and operation gate; the existing route and wire owners retain index
//! validation, create-only cache ordering, public serialization and final status sampling. Newly
//! created notification work remains held as typed custody and is never executed here.

use crate::{
    http::{
        buffered_response::BufferedPlan,
        buffered_response_writer::BufferedResponseSink,
        cache::CacheHeaders,
        freshness::Freshness,
        ordinary_request_body::{BoundOrdinaryApplicationRequest, OrdinaryParsedDispatch},
        rate_limit::Draft8Headers,
    },
    jobs::wsf_bulletin_cache::{
        WsfBulletinCache, WsfBulletinCreationNotification, WsfBulletinInput,
        WsfBulletinNormalizationAuthority, WsfSerializedBulletin,
    },
};

use super::{
    development_alert_route::{DevelopmentAlertDispatch, dispatch_development_alert},
    development_alert_route_wire::{
        DevelopmentAlertWireError, DevelopmentAlertWireResponse, serve_development_alert_route,
        serve_prepared_development_alert,
    },
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
};

/// a completed development alert retaining admitted fields and held constructor custody.
#[must_use = "new Bulletin construction may carry held notification custody"]
pub struct OrdinaryDevelopmentAlertResponse<'request> {
    pub allow_origin: Option<&'request str>,
    pub cache: CacheHeaders,
    pub rate: Option<Draft8Headers>,
    pub strict_transport_security: Option<&'static str>,
    pub vary_append: Option<&'static str>,
    response: DevelopmentAlertWireResponse,
}

impl OrdinaryDevelopmentAlertResponse<'_> {
    /// apply the existing POST sender without changing the model-owned representation.
    pub fn plan<'body, 'headers>(
        &'body self,
        freshness: Freshness<'headers>,
    ) -> OrdinaryDevelopmentAlertResponsePlan<'body, 'headers> {
        let buffered = self.response.plan_post(freshness);
        OrdinaryDevelopmentAlertResponsePlan {
            content_type: (!buffered.strip_content_type).then_some(self.response.content_type),
            robots: self.response.x_robots_tag,
            buffered,
        }
    }

    /// lend the complete existing ordinary response representation.
    pub fn representation(&self) -> &[u8] {
        self.response.representation()
    }

    /// borrow held constructor notification custody without executing it.
    pub fn creation_notification(&self) -> Option<&WsfBulletinCreationNotification> {
        self.response.creation_notification.as_ref()
    }

    /// transfer held constructor notification custody to a later approved owner.
    pub fn take_creation_notification(&mut self) -> Option<WsfBulletinCreationNotification> {
        self.response.creation_notification.take()
    }
}

/// final route-owned fields beside the shared buffered sender result.
pub struct OrdinaryDevelopmentAlertResponsePlan<'body, 'headers> {
    pub buffered: BufferedPlan<'body, 'headers>,
    pub content_type: Option<&'static str>,
    pub robots: Option<&'static str>,
}

/// return production, wrong-method and unrelated routes to their original owner unchanged.
pub enum OrdinaryDevelopmentAlert<'request, T> {
    Response(OrdinaryDevelopmentAlertResponse<'request>),
    Other(BoundOrdinaryApplicationRequest<'request, T>),
}

/// existing cache, normalization and final-status ports borrowed for one admitted request.
pub struct OrdinaryDevelopmentAlertPorts<'ports, A, S> {
    pub cache: &'ports mut WsfBulletinCache,
    pub authority: &'ports mut A,
    pub status: &'ports mut S,
}

/// execute only the canonical development POST while retaining notification custody.
pub fn execute_ordinary_development_alert<'request, T, A, S>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    input: &WsfBulletinInput,
    ports: OrdinaryDevelopmentAlertPorts<'_, A, S>,
) -> Result<OrdinaryDevelopmentAlert<'request, T>, DevelopmentAlertWireError<A::HtmlError>>
where
    A: WsfBulletinNormalizationAuthority,
    S: FnMut() -> crate::contract::WsfStatus,
{
    let resolution = request.resolution(environment);
    let DevelopmentAlertDispatch::Route(route) = dispatch_development_alert(&resolution) else {
        return Ok(OrdinaryDevelopmentAlert::Other(request));
    };
    let response = serve_development_alert_route(
        route,
        input,
        ports.cache,
        ports.authority,
        &mut *ports.status,
    )?;
    Ok(OrdinaryDevelopmentAlert::Response(
        finish_development_alert(request, response),
    ))
}

/// Finish one actor-prepared model only after reselecting the canonical development route.
pub fn execute_prepared_ordinary_development_alert<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    serialized: WsfSerializedBulletin,
    status: impl FnOnce() -> crate::contract::WsfStatus,
) -> Result<OrdinaryDevelopmentAlert<'request, T>, super::public_schedule_json::ScheduleWireError> {
    let resolution = request.resolution(environment);
    let DevelopmentAlertDispatch::Route(_) = dispatch_development_alert(&resolution) else {
        return Ok(OrdinaryDevelopmentAlert::Other(request));
    };
    let response = serve_prepared_development_alert(serialized, status())?;
    Ok(OrdinaryDevelopmentAlert::Response(
        finish_development_alert(request, response),
    ))
}

/// Keep notification custody distinct from transport completion, including an output failure.
#[must_use = "the newly created alert may carry held notification custody even if output fails"]
pub struct OrdinaryDevelopmentAlertDelivery<E> {
    pub output: Result<(), E>,
    pub notification: Option<WsfBulletinCreationNotification>,
}

/// The selected alert delivery or the original unselected parsed request.
pub type OrdinaryDevelopmentAlertTerminalHandoff<'request, T, E> =
    Result<OrdinaryDevelopmentAlertDelivery<E>, OrdinaryParsedDispatch<'request, T>>;

/// deliver the existing development response without preparing or executing notification work.
pub fn execute_ordinary_development_alert_terminal<'request, T, A, S, O>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    input: &WsfBulletinInput,
    ports: OrdinaryDevelopmentAlertPorts<'_, A, S>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<
    OrdinaryDevelopmentAlertTerminalHandoff<'request, T, O::Error>,
    DevelopmentAlertWireError<A::HtmlError>,
>
where
    A: WsfBulletinNormalizationAuthority,
    S: FnMut() -> crate::contract::WsfStatus,
    O: BufferedResponseSink,
{
    // non-admitted parser outcomes retain their existing owner
    let OrdinaryParsedDispatch::Admitted(request) = dispatch else {
        return Ok(Err(dispatch));
    };
    match execute_ordinary_development_alert(request, environment, input, ports)? {
        OrdinaryDevelopmentAlert::Response(mut response) => {
            let output = response.write(freshness, output);
            // even a failed sink must not silently discard the new model's notification custody
            let notification = response.take_creation_notification();
            Ok(Ok(OrdinaryDevelopmentAlertDelivery {
                output,
                notification,
            }))
        }
        OrdinaryDevelopmentAlert::Other(request) => {
            Ok(Err(OrdinaryParsedDispatch::Admitted(request)))
        }
    }
}

/// bind exact alert metadata to already-admitted outer response fields.
fn finish_development_alert<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    response: DevelopmentAlertWireResponse,
) -> OrdinaryDevelopmentAlertResponse<'request> {
    let strict_transport_security = request.ingress().selection().strict_transport_security;
    OrdinaryDevelopmentAlertResponse {
        allow_origin: request.cors.origin,
        cache: CacheHeaders {
            cache_control: Some(response.cache_control),
            cdn_cache_control: Some(response.cdn_cache_control),
            surrogate_control: Some(response.surrogate_control),
        },
        rate: request.rate_headers,
        strict_transport_security,
        vary_append: request.cors.vary,
        response,
    }
}

#[cfg(test)]
#[path = "ordinary_development_alert_application_tests.rs"]
mod tests;
