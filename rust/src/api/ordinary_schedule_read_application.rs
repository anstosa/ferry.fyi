//! Execute canonical current and dated schedule reads from admitted ordinary requests.
//!
//! The existing dispatcher, schedule service, route wire and buffered sender retain all
//! route behavior. This layer only composes their admitted outer CORS, quota, cache and
//! transport-security fields without acquiring provider, database or listener authority.

use crate::http::{
    buffered_response::BufferedPlan, cache::CacheHeaders, freshness::Freshness,
    ordinary_request_body::BoundOrdinaryApplicationRequest, rate_limit::Draft8Headers,
};

use super::{
    current_schedule::CurrentServiceDate,
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_application_dispatch::{
        OrdinaryApplicationBinding, OrdinaryApplicationFamily, OrdinaryApplicationInput,
        OrdinaryApplicationRoute, OrdinaryApplicationSelection, select_ordinary_application,
    },
    public_schedule_json::ScheduleWireError,
    public_schedule_route_wire::{
        PublicScheduleReadMethod, PublicScheduleRouteErrorPort, PublicScheduleRouteStatusPort,
        PublicScheduleWireResponse,
    },
    public_schedule_service::{PublicScheduleActivePort, PublicScheduleService},
    public_schedule_wire::PublicScheduleLiveWire,
    wsf_ordinary_dispatch::{
        WsfCurrentScheduleRoute, WsfDatedScheduleRoute, WsfOrdinaryDispatchInput, WsfOrdinaryRoute,
    },
};

/// Supply the runtime-validated service date only for the current schedule branch.
pub trait OrdinaryCurrentServiceDatePort {
    /// Return the exact current service date selected by the retained clock owner.
    fn current_service_date(&mut self) -> CurrentServiceDate<'_>;
}

/// A completed schedule response retaining its actual admitted outer middleware fields.
pub struct OrdinaryScheduleReadResponse<'request> {
    pub allow_origin: Option<&'request str>,
    pub cache: CacheHeaders,
    pub rate: Option<Draft8Headers>,
    pub strict_transport_security: Option<&'static str>,
    pub vary_append: Option<&'static str>,
    method: PublicScheduleReadMethod,
    response: PublicScheduleWireResponse,
}

impl OrdinaryScheduleReadResponse<'_> {
    /// Apply conditional-read and HEAD policy to the retained schedule representation.
    pub fn plan<'body, 'headers>(
        &'body self,
        freshness: Freshness<'headers>,
    ) -> OrdinaryScheduleReadResponsePlan<'body, 'headers> {
        let buffered = self.response.plan_read(self.method, freshness);
        OrdinaryScheduleReadResponsePlan {
            content_type: (!buffered.strip_content_type)
                .then_some(self.response.metadata.content_type),
            robots: self.response.metadata.x_robots_tag,
            www_authenticate: self.response.www_authenticate.as_deref(),
            buffered,
        }
    }

    /// Lend the exact existing schedule route representation for adapter writes.
    pub fn representation(&self) -> &[u8] {
        self.response.representation()
    }
}

/// Final route fields beside the existing buffered response sender decision.
pub struct OrdinaryScheduleReadResponsePlan<'body, 'headers> {
    pub buffered: BufferedPlan<'body, 'headers>,
    pub content_type: Option<&'static str>,
    pub robots: Option<&'static str>,
    pub www_authenticate: Option<&'body str>,
}

/// Return unrelated admitted requests to their original application owner unchanged.
pub enum OrdinaryScheduleRead<'request, T> {
    Response(OrdinaryScheduleReadResponse<'request>),
    Other(BoundOrdinaryApplicationRequest<'request, T>),
}

/// keep admitted HTTP fields outside the independently owned schedule actor
pub struct PendingScheduleRead<'request, T> {
    request: BoundOrdinaryApplicationRequest<'request, T>,
    method: PublicScheduleReadMethod,
}

impl<'request, T> PendingScheduleRead<'request, T> {
    /// Bind the exact wire response back to the original admitted request.
    pub fn finish(
        self,
        response: PublicScheduleWireResponse,
    ) -> OrdinaryScheduleReadResponse<'request> {
        finish_schedule_read(self.request, self.method, response)
    }
}

/// Detach only an admitted explicit-date GET or HEAD without creating provider authority.
#[expect(
    clippy::result_large_err,
    reason = "a miss returns the original linear parser owner without allocating"
)]
pub fn start_dated_schedule_read<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
) -> Result<
    (WsfDatedScheduleRoute, PendingScheduleRead<'request, T>),
    BoundOrdinaryApplicationRequest<'request, T>,
> {
    let Some(selected) = select_schedule_read(&request, environment) else {
        return Err(request);
    };
    let Some(method) = selected.read_method() else {
        return Err(request);
    };
    let WsfOrdinaryRoute::DatedSchedule(route) = selected else {
        return Err(request);
    };
    Ok((
        route,
        PendingScheduleRead {
            request,
            method: method.schedule(),
        },
    ))
}

/// detach only the admitted current schedule and preserve GET/HEAD on return
#[expect(
    clippy::result_large_err,
    reason = "a miss returns the original linear parser owner"
)]
pub fn start_current_schedule_read<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
) -> Result<
    (WsfCurrentScheduleRoute, PendingScheduleRead<'request, T>),
    BoundOrdinaryApplicationRequest<'request, T>,
> {
    let Some(selected) = select_schedule_read(&request, environment) else {
        return Err(request);
    };
    let Some(method) = selected.read_method() else {
        return Err(request);
    };
    let WsfOrdinaryRoute::CurrentSchedule(route) = selected else {
        return Err(request);
    };
    Ok((
        route,
        PendingScheduleRead {
            request,
            method: method.schedule(),
        },
    ))
}

/// Dispatch and execute one admitted current or dated public schedule request.
pub async fn execute_ordinary_schedule_read<'request, T, D, P>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    service: &PublicScheduleService,
    dates: &mut D,
    ports: &mut P,
) -> Result<OrdinaryScheduleRead<'request, T>, ScheduleWireError>
where
    D: OrdinaryCurrentServiceDatePort,
    P: PublicScheduleActivePort
        + PublicScheduleRouteStatusPort
        + PublicScheduleRouteErrorPort<
            <P as crate::jobs::public_schedule_historical_read::PublicScheduleHistoricalPort>::Error,
        >,
    P::LiveSnapshot: PublicScheduleLiveWire,
{
    let Some(route) = select_schedule_read(&request, environment) else {
        return Ok(OrdinaryScheduleRead::Other(request));
    };
    let Some(method) = route.read_method() else {
        return Ok(OrdinaryScheduleRead::Other(request));
    };
    let response = match route {
        WsfOrdinaryRoute::CurrentSchedule(route) => {
            let date = dates.current_service_date();
            route.execute(service, date, ports).await?
        }
        WsfOrdinaryRoute::DatedSchedule(route) => route.execute(service, ports).await?,
        _ => return Ok(OrdinaryScheduleRead::Other(request)),
    };
    Ok(OrdinaryScheduleRead::Response(finish_schedule_read(
        request,
        method.schedule(),
        response,
    )))
}

/// Select only canonical WSF registrations without rematching their raw path locally.
fn select_schedule_read<T>(
    request: &BoundOrdinaryApplicationRequest<'_, T>,
    environment: OrdinaryRuntimeEnvironment,
) -> Option<WsfOrdinaryRoute> {
    let resolution = request.resolution(environment);
    let OrdinaryApplicationSelection::Route(selected) = select_ordinary_application(&resolution)
    else {
        return None;
    };
    // leave every unrelated family with its already-selected application owner
    if selected.family() != OrdinaryApplicationFamily::Wsf {
        return None;
    }
    let OrdinaryApplicationBinding::Route(OrdinaryApplicationRoute::Wsf(route)) = selected.bind(
        OrdinaryApplicationInput::Wsf(WsfOrdinaryDispatchInput::default()),
    ) else {
        return None;
    };
    Some(route)
}

/// Bind route metadata and representation to the already-admitted outer response fields.
fn finish_schedule_read<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    method: PublicScheduleReadMethod,
    response: PublicScheduleWireResponse,
) -> OrdinaryScheduleReadResponse<'request> {
    let strict_transport_security = request.ingress().selection().strict_transport_security;
    OrdinaryScheduleReadResponse {
        allow_origin: request.cors.origin,
        cache: CacheHeaders {
            cache_control: Some(response.metadata.cache_control),
            cdn_cache_control: Some(response.metadata.cdn_cache_control),
            surrogate_control: Some(response.metadata.surrogate_control),
        },
        rate: request.rate_headers,
        strict_transport_security,
        vary_append: request.cors.vary,
        method,
        response,
    }
}

#[cfg(test)]
#[path = "ordinary_schedule_read_application_tests.rs"]
mod tests;
