//! Execute admitted supporter preferences, reconciliation, and management operations.
//!
//! Required authentication remains outside this application and supplies only an
//! `AuthorizedUser`. Existing route owners retain token-time use, consent projection, durable
//! management admission, provider custody, response serialization, and public failure policy.

use js_json_text::Json;

use crate::{
    http::{
        application_auth::AuthorizedUser,
        buffered_response::BufferedPlan,
        buffered_response_writer::BufferedResponseSink,
        cache::CacheHeaders,
        freshness::Freshness,
        ordinary_request_body::{BoundOrdinaryApplicationRequest, OrdinaryParsedDispatch},
        rate_limit::Draft8Headers,
    },
    persistence::{
        supporter_management_admission::{
            SupporterManagementAdmissionDatabase, SupporterManagementIpHasher,
            SupporterManagementIpSecretSource,
        },
        supporter_management_read_sql::SupporterManagementSubscriptionSqlTransport,
    },
};

use super::{
    account_ordinary_dispatch::{
        AccountOrdinaryDispatch, AccountOrdinaryRoute, dispatch_account_ordinary,
    },
    ordinary_api_dispatch::OrdinaryRuntimeEnvironment,
    ordinary_intake_terminal::OrdinaryTerminalError,
    public_schedule_json::ScheduleWireError,
    supporter_management::{
        SupporterManagementDeliveryError, SupporterManagementPending,
        SupporterManagementProviderBody, SupporterManagementProviderDelivery,
        SupporterManagementProviderFailure, SupporterManagementProviderPort,
        SupporterManagementProviderReceipt,
    },
    supporter_management_application::{
        SupporterManagementApplication, SupporterManagementApplicationFailure,
        SupporterManagementApplicationPorts,
    },
    supporter_management_route_wire::{
        SupporterManagementRouteError, SupporterManagementRouteStatusPort,
        SupporterManagementWireResponse, SupporterManagementWireStart,
        deliver_supporter_management_wire,
    },
    supporter_preferences::SupporterPreferencesEffects,
    supporter_preferences_route_wire::SupporterPreferencesWireResponse,
    supporter_status_route::SupporterStatusEffects,
    supporter_status_route_wire::{SupporterStatusRouteStatusPort, SupporterStatusWireResponse},
};

/// existing opaque user, decoded consent, final status and held effects for one preference PUT.
pub struct OrdinarySupporterPreferencesTerminalPorts<'ports, E, J, F>
where
    J: Json,
{
    pub user: &'ports AuthorizedUser<'ports>,
    pub json: &'ports J,
    pub root: Option<J::Node>,
    pub status: F,
    pub effects: &'ports E,
}

/// identify the existing supporter operation retained by one response.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OrdinarySupporterKind {
    Preferences,
    Reconcile,
    Management,
}

enum OrdinarySupporterWireResponse {
    Preferences(SupporterPreferencesWireResponse),
    Reconcile(SupporterStatusWireResponse),
    Management(SupporterManagementWireResponse),
}

/// a completed supporter operation with admitted and route-owned response fields.
pub struct OrdinarySupporterResponse<'request> {
    pub allow_origin: Option<&'request str>,
    pub cache: CacheHeaders,
    pub kind: OrdinarySupporterKind,
    pub rate: Option<Draft8Headers>,
    pub strict_transport_security: Option<&'static str>,
    pub vary_append: Option<&'static str>,
    response: OrdinarySupporterWireResponse,
}

impl OrdinarySupporterResponse<'_> {
    /// apply the selected existing PUT or POST buffered sender.
    pub fn plan<'body, 'headers>(
        &'body self,
        freshness: Freshness<'headers>,
    ) -> OrdinarySupporterPlan<'body, 'headers> {
        match &self.response {
            OrdinarySupporterWireResponse::Preferences(response) => {
                let buffered = response.plan_put(freshness);
                OrdinarySupporterPlan {
                    content_type: (!buffered.strip_content_type)
                        .then_some(response.metadata.content_type),
                    retry_after: None,
                    robots: Some(response.metadata.x_robots_tag),
                    www_authenticate: None,
                    buffered,
                }
            }
            OrdinarySupporterWireResponse::Reconcile(response) => {
                let buffered = response.plan_post(freshness);
                OrdinarySupporterPlan {
                    content_type: (!buffered.strip_content_type)
                        .then_some(response.metadata.content_type),
                    retry_after: None,
                    robots: Some(response.metadata.x_robots_tag),
                    www_authenticate: response.metadata.www_authenticate.as_deref(),
                    buffered,
                }
            }
            OrdinarySupporterWireResponse::Management(response) => {
                let buffered = response.plan_post(freshness);
                OrdinarySupporterPlan {
                    content_type: (!buffered.strip_content_type)
                        .then_some(response.metadata.content_type),
                    retry_after: response.metadata.retry_after,
                    robots: Some(response.metadata.x_robots_tag),
                    www_authenticate: response.metadata.www_authenticate.as_deref(),
                    buffered,
                }
            }
        }
    }

    /// lend the existing route owner's exact private representation.
    pub fn representation(&self) -> &[u8] {
        match &self.response {
            OrdinarySupporterWireResponse::Preferences(response) => response.representation(),
            OrdinarySupporterWireResponse::Reconcile(response) => response.representation(),
            OrdinarySupporterWireResponse::Management(response) => response.representation(),
        }
    }
}

/// final supporter fields beside the shared buffered sender result.
pub struct OrdinarySupporterPlan<'body, 'headers> {
    pub buffered: BufferedPlan<'body, 'headers>,
    pub content_type: Option<&'static str>,
    pub retry_after: Option<u32>,
    pub robots: Option<&'static str>,
    pub www_authenticate: Option<&'body str>,
}

/// return nonmatching admitted routes to their original application owner.
pub enum OrdinarySupporterMutation<'request, T> {
    Response(OrdinarySupporterResponse<'request>),
    Other(BoundOrdinaryApplicationRequest<'request, T>),
}

/// retain admitted outer fields while an existing management provider call is pending.
pub struct OrdinarySupporterManagementPending<'request, T> {
    request: BoundOrdinaryApplicationRequest<'request, T>,
    pending: SupporterManagementPending,
}

impl<T> OrdinarySupporterManagementPending<'_, T> {
    /// expose only the existing telemetry identity for the held provider request.
    pub const fn request_id(&self) -> u64 {
        self.pending.request_id()
    }
}

/// couple one completed management response to its retained typed failure evidence.
pub struct OrdinarySupporterManagementCompletion<'request, F> {
    pub response: OrdinarySupporterResponse<'request>,
    pub failure: Option<F>,
}

/// Preserve a completed delivery or every owned deferred input rejected before consumption.
pub enum OrdinarySupporterManagementDelivery<'request, T, E, N> {
    Complete(
        OrdinarySupporterManagementCompletion<'request, SupporterManagementProviderFailure<E>>,
    ),
    Rejected {
        error: SupporterManagementDeliveryError,
        pending: OrdinarySupporterManagementPending<'request, T>,
        delivery: SupporterManagementProviderDelivery<E>,
        body: Result<Option<N>, E>,
    },
}

/// preserve immediate completion, held provider custody, or an unrelated route.
pub enum OrdinarySupporterManagementStart<'request, T, F> {
    Pending(OrdinarySupporterManagementPending<'request, T>),
    Complete(OrdinarySupporterManagementCompletion<'request, F>),
    Other(BoundOrdinaryApplicationRequest<'request, T>),
}

/// execute `/api/supporter/preferences` with a verified subject and decoded JSON graph.
pub async fn execute_ordinary_supporter_preferences<'request, T, E, J>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    user: &AuthorizedUser<'_>,
    json: &J,
    root: Option<J::Node>,
    status: impl FnOnce() -> crate::contract::WsfStatus,
    effects: &E,
) -> Result<OrdinarySupporterMutation<'request, T>, ScheduleWireError>
where
    E: SupporterPreferencesEffects,
    J: Json,
{
    let Some(AccountOrdinaryRoute::SupporterPreferences(route)) =
        select_supporter_route(&request, environment)
    else {
        return Ok(OrdinarySupporterMutation::Other(request));
    };
    let response = route.execute(user, json, root, status, effects).await?;
    Ok(OrdinarySupporterMutation::Response(finish_supporter(
        request,
        OrdinarySupporterKind::Preferences,
        OrdinarySupporterWireResponse::Preferences(response),
    )))
}

/// execute and write only an exact admitted supporter preferences update.
pub async fn execute_ordinary_supporter_preferences_terminal<'request, T, E, J, F, O>(
    dispatch: OrdinaryParsedDispatch<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    ports: OrdinarySupporterPreferencesTerminalPorts<'_, E, J, F>,
    freshness: Freshness<'_>,
    output: &mut O,
) -> Result<Option<OrdinaryParsedDispatch<'request, T>>, OrdinaryTerminalError<O::Error>>
where
    E: SupporterPreferencesEffects,
    J: Json,
    F: FnOnce() -> crate::contract::WsfStatus,
    O: BufferedResponseSink,
{
    use OrdinaryTerminalError as Error;
    let OrdinaryParsedDispatch::Admitted(request) = dispatch else {
        return Ok(Some(dispatch));
    };
    match execute_ordinary_supporter_preferences(
        request,
        environment,
        ports.user,
        ports.json,
        ports.root,
        ports.status,
        ports.effects,
    )
    .await
    .map_err(Error::Wire)?
    {
        OrdinarySupporterMutation::Response(response) => {
            response.write(freshness, output).map_err(Error::Output)?;
            Ok(None)
        }
        OrdinarySupporterMutation::Other(request) => {
            Ok(Some(OrdinaryParsedDispatch::Admitted(request)))
        }
    }
}

/// execute `/api/supporter/reconcile` through its token-time-aware route owner.
pub async fn execute_ordinary_supporter_reconcile<'request, T, E, S>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    user: &AuthorizedUser<'_>,
    effects: &E,
    status: &mut S,
) -> Result<OrdinarySupporterMutation<'request, T>, ScheduleWireError>
where
    E: SupporterStatusEffects,
    S: SupporterStatusRouteStatusPort,
{
    let Some(AccountOrdinaryRoute::SupporterReconcile(route)) =
        select_supporter_route(&request, environment)
    else {
        return Ok(OrdinarySupporterMutation::Other(request));
    };
    let response = route.execute(user, effects, status).await?;
    Ok(OrdinarySupporterMutation::Response(finish_supporter(
        request,
        OrdinarySupporterKind::Reconcile,
        OrdinarySupporterWireResponse::Reconcile(response),
    )))
}

/// start `/api/supporter/management` through existing reads, admission, and custody owners.
pub async fn start_ordinary_supporter_management<'request, T, Read, D, Secrets, H, P, Status>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    application: &mut SupporterManagementApplication,
    user: &AuthorizedUser<'_>,
    caller_ip: Option<&str>,
    ports: SupporterManagementApplicationPorts<'_, Read, D, Secrets, H, P>,
    status: &mut Status,
) -> Result<
    OrdinarySupporterManagementStart<
        'request,
        T,
        SupporterManagementApplicationFailure<Read, D, H, P>,
    >,
    ScheduleWireError,
>
where
    Read: SupporterManagementSubscriptionSqlTransport,
    Read::Error: 'static,
    D: SupporterManagementAdmissionDatabase,
    Secrets: SupporterManagementIpSecretSource,
    H: SupporterManagementIpHasher,
    P: SupporterManagementProviderPort,
    Status: SupporterManagementRouteStatusPort,
{
    let Some(AccountOrdinaryRoute::SupporterManagement(route)) =
        select_supporter_route(&request, environment)
    else {
        return Ok(OrdinarySupporterManagementStart::Other(request));
    };
    match route
        .start(application, user, caller_ip, ports, status)
        .await?
    {
        SupporterManagementWireStart::Pending(pending) => {
            Ok(OrdinarySupporterManagementStart::Pending(
                OrdinarySupporterManagementPending { request, pending },
            ))
        }
        SupporterManagementWireStart::Complete(completion) => Ok(
            OrdinarySupporterManagementStart::Complete(OrdinarySupporterManagementCompletion {
                response: finish_supporter(
                    request,
                    OrdinarySupporterKind::Management,
                    OrdinarySupporterWireResponse::Management(completion.response),
                ),
                failure: completion.failure,
            }),
        ),
    }
}

/// complete one held management provider operation through its existing delivery owner.
pub fn deliver_ordinary_supporter_management<'request, T, J, E, Status>(
    pending: OrdinarySupporterManagementPending<'request, T>,
    application: &mut SupporterManagementApplication,
    receipt: &SupporterManagementProviderReceipt,
    delivery: SupporterManagementProviderDelivery<E>,
    json: &J,
    body: Result<Option<J::Node>, E>,
    status: &mut Status,
) -> Result<
    OrdinarySupporterManagementDelivery<'request, T, E, J::Node>,
    SupporterManagementRouteError,
>
where
    J: Json,
    Status: SupporterManagementRouteStatusPort,
{
    // reject mismatched identity before moving the pending request or decoded one-shot body
    if let Err(error) = application.validate_delivery(&pending.pending, receipt) {
        return Ok(OrdinarySupporterManagementDelivery::Rejected {
            error,
            pending,
            delivery,
            body,
        });
    }
    let OrdinarySupporterManagementPending { request, pending } = pending;
    let completion = deliver_supporter_management_wire(
        application,
        &pending,
        receipt,
        delivery,
        json,
        body,
        status,
    )?;
    Ok(OrdinarySupporterManagementDelivery::Complete(
        OrdinarySupporterManagementCompletion {
            response: finish_supporter(
                request,
                OrdinarySupporterKind::Management,
                OrdinarySupporterWireResponse::Management(completion.response),
            ),
            failure: completion.failure,
        },
    ))
}

/// complete one held management request from an already-projected provider body.
pub fn deliver_ordinary_supporter_management_body<'request, T, E, Status>(
    pending: OrdinarySupporterManagementPending<'request, T>,
    application: &mut SupporterManagementApplication,
    receipt: &SupporterManagementProviderReceipt,
    delivery: SupporterManagementProviderDelivery<E>,
    body: Result<SupporterManagementProviderBody, E>,
    status: &mut Status,
) -> Result<
    OrdinarySupporterManagementDelivery<'request, T, E, SupporterManagementProviderBody>,
    SupporterManagementRouteError,
>
where
    Status: SupporterManagementRouteStatusPort,
{
    // reject mismatched identity before consuming deferred body custody
    if let Err(error) = application.validate_delivery(&pending.pending, receipt) {
        return Ok(OrdinarySupporterManagementDelivery::Rejected {
            error,
            pending,
            delivery,
            body: body.map(Some),
        });
    }
    let OrdinarySupporterManagementPending { request, pending } = pending;
    let completion = application
        .deliver(&pending, receipt, delivery, || body, || status.wsf_status())
        .map_err(SupporterManagementRouteError::Delivery)?;
    let response = super::supporter_management_route_wire::encode_supporter_management_response(
        &completion.response,
    )
    .map_err(SupporterManagementRouteError::Wire)?;
    Ok(OrdinarySupporterManagementDelivery::Complete(
        OrdinarySupporterManagementCompletion {
            response: finish_supporter(
                request,
                OrdinarySupporterKind::Management,
                OrdinarySupporterWireResponse::Management(response),
            ),
            failure: completion.failure,
        },
    ))
}

/// select only canonical supporter routes without adding authentication policy.
fn select_supporter_route<T>(
    request: &BoundOrdinaryApplicationRequest<'_, T>,
    environment: OrdinaryRuntimeEnvironment,
) -> Option<AccountOrdinaryRoute> {
    let resolution = request.resolution(environment);
    match dispatch_account_ordinary(&resolution) {
        AccountOrdinaryDispatch::Route(route) => Some(route),
        AccountOrdinaryDispatch::Handoff(_) => None,
    }
}

/// bind exact route metadata to the already-admitted outer response fields.
fn finish_supporter<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    kind: OrdinarySupporterKind,
    response: OrdinarySupporterWireResponse,
) -> OrdinarySupporterResponse<'request> {
    let (cache_control, cdn_cache_control, surrogate_control) = match &response {
        OrdinarySupporterWireResponse::Preferences(response) => (
            response.metadata.cache_control,
            response.metadata.cdn_cache_control,
            response.metadata.surrogate_control,
        ),
        OrdinarySupporterWireResponse::Reconcile(response) => (
            response.metadata.cache_control,
            response.metadata.cdn_cache_control,
            response.metadata.surrogate_control,
        ),
        OrdinarySupporterWireResponse::Management(response) => (
            response.metadata.cache_control,
            response.metadata.cdn_cache_control,
            response.metadata.surrogate_control,
        ),
    };
    let strict_transport_security = request.ingress().selection().strict_transport_security;
    OrdinarySupporterResponse {
        allow_origin: request.cors.origin,
        cache: CacheHeaders {
            cache_control: Some(cache_control),
            cdn_cache_control: Some(cdn_cache_control),
            surrogate_control: Some(surrogate_control),
        },
        kind,
        rate: request.rate_headers,
        strict_transport_security,
        vary_append: request.cors.vary,
        response,
    }
}

#[cfg(test)]
#[path = "ordinary_supporter_application_tests.rs"]
mod tests;
