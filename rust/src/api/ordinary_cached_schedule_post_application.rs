//! Execute admitted cache-only current and dated schedule POST registrations.
//!
//! The existing OTA/schedule dispatcher retains registration and parameter decoding. The
//! retained schedule route owns cache lookup, WSF wrapping, metadata, and POST sender policy.

use crate::http::{
    buffered_response::BufferedPlan, cache::CacheHeaders, freshness::Freshness,
    ordinary_request_body::BoundOrdinaryApplicationRequest, rate_limit::Draft8Headers,
};

use super::{
    current_schedule::CurrentServiceDate,
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_schedule_read_application::OrdinaryCurrentServiceDatePort,
    ota_schedule_ordinary_dispatch::{
        CurrentSchedulePostDispatchRoute, DatedSchedulePostDispatchRoute,
        OtaScheduleOrdinaryDispatch, OtaScheduleOrdinaryDispatchInput, OtaScheduleOrdinaryRoute,
        dispatch_ota_schedule_ordinary,
    },
    public_schedule_json::ScheduleWireError,
    public_schedule_route_wire::{PublicScheduleRouteStatusPort, PublicScheduleWireResponse},
    public_schedule_service::{PublicScheduleCachePort, PublicScheduleService},
    public_schedule_wire::PublicScheduleLiveWire,
};

/// A completed cache-only schedule POST retaining its admitted outer middleware fields.
pub struct OrdinaryCachedSchedulePostResponse<'request> {
    pub allow_origin: Option<&'request str>,
    pub cache: CacheHeaders,
    pub rate: Option<Draft8Headers>,
    pub strict_transport_security: Option<&'static str>,
    pub vary_append: Option<&'static str>,
    response: PublicScheduleWireResponse,
}

impl OrdinaryCachedSchedulePostResponse<'_> {
    /// Apply the actual POST sender without conditional-read semantics.
    pub fn plan<'body, 'headers>(
        &'body self,
        freshness: Freshness<'headers>,
    ) -> OrdinaryCachedSchedulePostResponsePlan<'body, 'headers> {
        let buffered = self.response.plan_post(freshness);
        OrdinaryCachedSchedulePostResponsePlan {
            content_type: (!buffered.strip_content_type)
                .then_some(self.response.metadata.content_type),
            robots: self.response.metadata.x_robots_tag,
            www_authenticate: self.response.www_authenticate.as_deref(),
            buffered,
        }
    }

    /// Lend the exact existing ordinary WSF response representation.
    pub fn representation(&self) -> &[u8] {
        self.response.representation()
    }
}

/// Final route fields beside the shared buffered POST sender result.
pub struct OrdinaryCachedSchedulePostResponsePlan<'body, 'headers> {
    pub buffered: BufferedPlan<'body, 'headers>,
    pub content_type: Option<&'static str>,
    pub robots: Option<&'static str>,
    pub www_authenticate: Option<&'body str>,
}

/// Return unrelated admitted requests to their original application owner unchanged.
pub enum OrdinaryCachedSchedulePost<'request, T> {
    Response(OrdinaryCachedSchedulePostResponse<'request>),
    Other(BoundOrdinaryApplicationRequest<'request, T>),
}

/// Transfer only the cache-only route and its decoded segments to the schedule actor.
pub enum CachedSchedulePostCommand {
    Current(CurrentSchedulePostDispatchRoute),
    Dated(DatedSchedulePostDispatchRoute),
}

impl CachedSchedulePostCommand {
    /// Distinguish the branch that needs an independently sampled Pacific service date.
    pub const fn needs_current_date(&self) -> bool {
        matches!(self, Self::Current(_))
    }

    /// Execute only the existing cache lookup without history, provider or timer authority.
    pub fn execute<P>(
        self,
        service: &PublicScheduleService,
        current_date: Option<CurrentServiceDate<'_>>,
        ports: &mut P,
    ) -> Result<Option<PublicScheduleWireResponse>, ScheduleWireError>
    where
        P: PublicScheduleCachePort + PublicScheduleRouteStatusPort,
        P::LiveSnapshot: PublicScheduleLiveWire,
    {
        match self {
            Self::Current(route) => current_date
                .map(|date| route.execute(service, date, ports))
                .transpose(),
            Self::Dated(route) => route.execute(service, ports).map(Some),
        }
    }
}

/// Keep the admitted response state at the web tier while the cache owner works.
pub struct PendingCachedSchedulePost<'request, T>(BoundOrdinaryApplicationRequest<'request, T>);

impl<'request, T> PendingCachedSchedulePost<'request, T> {
    /// Match the source POST writer with the response from this admitted route.
    pub fn finish(
        self,
        response: PublicScheduleWireResponse,
    ) -> OrdinaryCachedSchedulePostResponse<'request> {
        finish_cached_schedule_post(self.0, response)
    }
}

/// Select only the two cache-only POST operations and return every other owner unchanged.
#[expect(
    clippy::result_large_err,
    reason = "a miss returns the original linear parser owner without allocating"
)]
pub fn start_cached_schedule_post<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
) -> Result<
    (
        CachedSchedulePostCommand,
        PendingCachedSchedulePost<'request, T>,
    ),
    BoundOrdinaryApplicationRequest<'request, T>,
> {
    let resolution = request.resolution(environment);
    let command = match dispatch_ota_schedule_ordinary(
        &resolution,
        OtaScheduleOrdinaryDispatchInput::without_ota_body(),
    ) {
        OtaScheduleOrdinaryDispatch::Route(OtaScheduleOrdinaryRoute::CurrentSchedulePost(
            route,
        )) => CachedSchedulePostCommand::Current(route),
        OtaScheduleOrdinaryDispatch::Route(OtaScheduleOrdinaryRoute::DatedSchedulePost(route)) => {
            CachedSchedulePostCommand::Dated(route)
        }
        _ => return Err(request),
    };
    Ok((command, PendingCachedSchedulePost(request)))
}

/// Dispatch and execute one admitted current or dated cache-only schedule POST.
pub fn execute_ordinary_cached_schedule_post<'request, T, D, P>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    service: &PublicScheduleService,
    dates: &mut D,
    ports: &mut P,
) -> Result<OrdinaryCachedSchedulePost<'request, T>, ScheduleWireError>
where
    D: OrdinaryCurrentServiceDatePort,
    P: PublicScheduleCachePort + PublicScheduleRouteStatusPort,
    P::LiveSnapshot: PublicScheduleLiveWire,
{
    let (command, pending) = match start_cached_schedule_post(request, environment) {
        Ok(admitted) => admitted,
        Err(request) => return Ok(OrdinaryCachedSchedulePost::Other(request)),
    };
    // only this route needs the current-date port
    let current_date = command
        .needs_current_date()
        .then(|| dates.current_service_date());
    let response = command
        .execute(service, current_date, ports)?
        .expect("the selected cache-only POST has its required service date");
    Ok(OrdinaryCachedSchedulePost::Response(
        pending.finish(response),
    ))
}

/// Bind exact schedule metadata and bytes to their admitted outer response fields.
fn finish_cached_schedule_post<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    response: PublicScheduleWireResponse,
) -> OrdinaryCachedSchedulePostResponse<'request> {
    let strict_transport_security = request.ingress().selection().strict_transport_security;
    OrdinaryCachedSchedulePostResponse {
        allow_origin: request.cors.origin,
        cache: CacheHeaders {
            cache_control: Some(response.metadata.cache_control),
            cdn_cache_control: Some(response.metadata.cdn_cache_control),
            surrogate_control: Some(response.metadata.surrogate_control),
        },
        rate: request.rate_headers,
        strict_transport_security,
        vary_append: request.cors.vary,
        response,
    }
}

#[cfg(test)]
#[path = "ordinary_cached_schedule_post_application_tests.rs"]
mod tests;
