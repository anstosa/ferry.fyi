//! ad measurement and click mutation controller boundary

extern crate alloc;

use alloc::{boxed::Box, string::String};
use core::future::Future;

use super::ad_exposure_route::{
    AdExposureAuth, AdExposureOrigin, AdExposureSupporter, is_trusted_mutation_origin,
};
use crate::contract::WsfStatus;
use crate::contract::generated_ads::AdMeasurementEvent;
use crate::http::application_auth::{AuthDecision, AuthorizedUser};

/// one untrusted JSON string field after object projection
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdMutationStringField<'request> {
    String(&'request str),
    MissingOrOther,
}

/// raw event plus the exact JavaScript String(event) result
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdMutationEventInput<'request> {
    String(&'request str),
    Array(&'request str),
    Other(&'request str),
    StringificationFailed,
}

/// internal raw kind retained across admission parsing
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum AdMutationEventKind {
    String,
    Array,
    Other,
}

/// exact measurement JSON projection consumed by the controller
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdMeasureInput<'request> {
    Object {
        event: AdMutationEventInput<'request>,
        token: AdMutationStringField<'request>,
    },
    Other,
}

/// exact click JSON projection consumed by the controller
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdClickInput<'request> {
    Object {
        campaign_id: AdMutationStringField<'request>,
        token: AdMutationStringField<'request>,
    },
    Other,
}

/// raw event kind intentionally forwarded after String(event) admission
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForwardedAdMeasurementEvent {
    String(AdMeasurementEvent),
    Array(AdMeasurementEvent),
    Other(AdMeasurementEvent),
}

impl ForwardedAdMeasurementEvent {
    /// return the canonical value used only for admission and tracing
    pub const fn admitted_as(self) -> AdMeasurementEvent {
        match self {
            Self::String(value) | Self::Array(value) | Self::Other(value) => value,
        }
    }
}

/// injected supporter, claim, and destination effects
pub trait AdMutationEffects {
    /// project ad preference only for one verified subject
    fn supporter<'effect>(
        &'effect self,
        subject: &'effect str,
    ) -> impl Future<Output = Result<AdExposureSupporter, ()>> + Send + 'effect;

    /// forward the admitted event without converting its raw kind
    fn claim<'effect>(
        &'effect self,
        token: &'effect str,
        event: ForwardedAdMeasurementEvent,
    ) -> impl Future<Output = Result<(), ()>> + Send + 'effect;

    /// resolve only the sanitized persisted destination for one click
    fn resolve_click<'effect>(
        &'effect self,
        campaign_id: &'effect str,
        token: &'effect str,
    ) -> impl Future<Output = Result<Option<String>, ()>> + Send + 'effect;
}

/// fixed public errors emitted by these routes and the shared handler
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdMutationErrorBody {
    InternalError,
    InvalidRequest,
    OriginNotAllowed,
    ResourceNotFound,
    Unauthorized,
}

impl AdMutationErrorBody {
    /// return the exact public error value
    pub const fn value(self) -> &'static str {
        match self {
            Self::InternalError => "internal_error",
            Self::InvalidRequest => "invalid_request",
            Self::OriginNotAllowed => "origin_not_allowed",
            Self::ResourceNotFound => "resource_not_found",
            Self::Unauthorized => "unauthorized",
        }
    }
}

/// click destination or one fixed public error
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AdMutationResponseBody {
    Error(AdMutationErrorBody),
    TargetUrl(String),
}

/// preserve bodyless 204, route, and shared-handler response boundaries
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AdMutationApiEnvelope {
    NoBody,
    Route {
        wsf_status: WsfStatus,
        body: AdMutationResponseBody,
    },
    ErrorHandler {
        body: AdMutationResponseBody,
        wsf_status: WsfStatus,
    },
}

/// exact no-store metadata for ad mutations
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdMutationResponseMetadata {
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub content_type: Option<&'static str>,
    pub status: u16,
    pub surrogate_control: &'static str,
    pub www_authenticate: Option<String>,
    pub x_robots_tag: &'static str,
}

/// one transport-neutral measurement or click response
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdMutationResponse {
    pub envelope: AdMutationApiEnvelope,
    pub metadata: AdMutationResponseMetadata,
}

/// apply auth, origin, validation, supporter, and claim ordering
pub async fn handle_post_ad_measure<E: AdMutationEffects>(
    auth: AdExposureAuth<'_, '_>,
    origin: AdExposureOrigin<'_>,
    input: AdMeasureInput<'_>,
    wsf_status: WsfStatus,
    effects: &E,
) -> AdMutationResponse {
    handle_post_ad_measure_with_status(auth, origin, input, || wsf_status, effects).await
}

/// sample WSF status only when the final measure response contains an envelope
pub async fn handle_post_ad_measure_with_status<E: AdMutationEffects>(
    auth: AdExposureAuth<'_, '_>,
    origin: AdExposureOrigin<'_>,
    input: AdMeasureInput<'_>,
    mut status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> AdMutationResponse {
    let identity = match identity_from_auth(auth, &mut status) {
        Ok(identity) => identity,
        Err(response) => return *response,
    };
    // the shared ad origin gate runs before request validation
    if !is_trusted_mutation_origin(origin) {
        return route_error_response(403, AdMutationErrorBody::OriginNotAllowed, status());
    }
    let AdMeasureInput::Object {
        event,
        token: AdMutationStringField::String(token),
    } = input
    else {
        return route_error_response(400, AdMutationErrorBody::InvalidRequest, status());
    };
    let (coerced, raw_kind) = match event {
        AdMutationEventInput::String(value) => (value, AdMutationEventKind::String),
        AdMutationEventInput::Array(value) => (value, AdMutationEventKind::Array),
        AdMutationEventInput::Other(value) => (value, AdMutationEventKind::Other),
        AdMutationEventInput::StringificationFailed => {
            return error_response(500, AdMutationErrorBody::InternalError, status(), None);
        }
    };
    let Some(admitted) = AdMeasurementEvent::parse(coerced) else {
        return route_error_response(400, AdMutationErrorBody::InvalidRequest, status());
    };
    let forwarded = match raw_kind {
        AdMutationEventKind::String => ForwardedAdMeasurementEvent::String(admitted),
        AdMutationEventKind::Array => ForwardedAdMeasurementEvent::Array(admitted),
        AdMutationEventKind::Other => ForwardedAdMeasurementEvent::Other(admitted),
    };
    // active supporter suppression stops before the claim effect
    match should_suppress(identity, effects, &mut status).await {
        Ok(true) => return no_content_response(),
        Ok(false) => {}
        Err(response) => return *response,
    }
    match effects.claim(token, forwarded).await {
        Ok(()) => no_content_response(),
        Err(()) => error_response(500, AdMutationErrorBody::InternalError, status(), None),
    }
}

/// apply auth, origin, validation, supporter, and destination ordering
pub async fn handle_post_ad_click<E: AdMutationEffects>(
    auth: AdExposureAuth<'_, '_>,
    origin: AdExposureOrigin<'_>,
    input: AdClickInput<'_>,
    wsf_status: WsfStatus,
    effects: &E,
) -> AdMutationResponse {
    handle_post_ad_click_with_status(auth, origin, input, || wsf_status, effects).await
}

/// sample WSF status only when the final click response contains an envelope
pub async fn handle_post_ad_click_with_status<E: AdMutationEffects>(
    auth: AdExposureAuth<'_, '_>,
    origin: AdExposureOrigin<'_>,
    input: AdClickInput<'_>,
    mut status: impl FnMut() -> WsfStatus,
    effects: &E,
) -> AdMutationResponse {
    let identity = match identity_from_auth(auth, &mut status) {
        Ok(identity) => identity,
        Err(response) => return *response,
    };
    // the shared ad origin gate runs before request validation
    if !is_trusted_mutation_origin(origin) {
        return route_error_response(403, AdMutationErrorBody::OriginNotAllowed, status());
    }
    let AdClickInput::Object {
        campaign_id: AdMutationStringField::String(campaign_id),
        token: AdMutationStringField::String(token),
    } = input
    else {
        return route_error_response(400, AdMutationErrorBody::InvalidRequest, status());
    };
    // active supporter suppression hides whether the click exists
    match should_suppress(identity, effects, &mut status).await {
        Ok(true) => {
            return route_error_response(404, AdMutationErrorBody::ResourceNotFound, status());
        }
        Ok(false) => {}
        Err(response) => return *response,
    }
    match effects.resolve_click(campaign_id, token).await {
        Ok(Some(target_url)) => target_response(target_url, status()),
        Ok(None) => route_error_response(404, AdMutationErrorBody::ResourceNotFound, status()),
        Err(()) => error_response(500, AdMutationErrorBody::InternalError, status(), None),
    }
}

/// admit only anonymous or cryptographically authorized identities
fn identity_from_auth<'decision, 'request>(
    auth: AdExposureAuth<'decision, 'request>,
    status: &mut impl FnMut() -> WsfStatus,
) -> Result<Option<&'decision AuthorizedUser<'request>>, Box<AdMutationResponse>> {
    match auth {
        AdExposureAuth::Decision(AuthDecision::Anonymous) => Ok(None),
        AdExposureAuth::Decision(AuthDecision::User(user)) => Ok(Some(user)),
        AdExposureAuth::Decision(AuthDecision::Unauthorized) => Err(Box::new(
            route_error_response(401, AdMutationErrorBody::Unauthorized, status()),
        )),
        AdExposureAuth::ValidationRejected { www_authenticate } => Err(Box::new(error_response(
            401,
            AdMutationErrorBody::Unauthorized,
            status(),
            www_authenticate,
        ))),
        AdExposureAuth::ValidationFailed => Err(Box::new(error_response(
            500,
            AdMutationErrorBody::InternalError,
            status(),
            None,
        ))),
    }
}

/// project the supporter preference only for an authorized subject
async fn should_suppress<E: AdMutationEffects>(
    identity: Option<&AuthorizedUser<'_>>,
    effects: &E,
    status: &mut impl FnMut() -> WsfStatus,
) -> Result<bool, Box<AdMutationResponse>> {
    let Some(user) = identity else {
        return Ok(false);
    };
    let supporter = effects.supporter(user.subject()).await.map_err(|()| {
        Box::new(error_response(
            500,
            AdMutationErrorBody::InternalError,
            status(),
            None,
        ))
    })?;
    Ok(supporter.active && !supporter.ads_enabled)
}

/// build one bodyless measurement response
fn no_content_response() -> AdMutationResponse {
    AdMutationResponse {
        envelope: AdMutationApiEnvelope::NoBody,
        metadata: metadata(204, None, "noindex, noarchive, nofollow", None),
    }
}

/// expose only the destination returned by the trusted resolver
fn target_response(target_url: String, wsf_status: WsfStatus) -> AdMutationResponse {
    AdMutationResponse {
        envelope: AdMutationApiEnvelope::Route {
            wsf_status,
            body: AdMutationResponseBody::TargetUrl(target_url),
        },
        metadata: metadata(
            200,
            Some("application/json; charset=utf-8"),
            "noindex, noarchive, nofollow",
            None,
        ),
    }
}

/// build one controller-owned direct error
fn route_error_response(
    status: u16,
    error: AdMutationErrorBody,
    wsf_status: WsfStatus,
) -> AdMutationResponse {
    AdMutationResponse {
        envelope: AdMutationApiEnvelope::Route {
            wsf_status,
            body: AdMutationResponseBody::Error(error),
        },
        metadata: metadata(
            status,
            Some("application/json; charset=utf-8"),
            "noindex, noarchive",
            None,
        ),
    }
}

/// hide auth and effect failures behind the shared API error handler
fn error_response(
    status: u16,
    error: AdMutationErrorBody,
    wsf_status: WsfStatus,
    www_authenticate: Option<String>,
) -> AdMutationResponse {
    AdMutationResponse {
        envelope: AdMutationApiEnvelope::ErrorHandler {
            body: AdMutationResponseBody::Error(error),
            wsf_status,
        },
        metadata: metadata(
            status,
            Some("application/json; charset=utf-8"),
            "noindex, noarchive",
            www_authenticate,
        ),
    }
}

/// bind exact global and ads-router response metadata
fn metadata(
    status: u16,
    content_type: Option<&'static str>,
    x_robots_tag: &'static str,
    www_authenticate: Option<String>,
) -> AdMutationResponseMetadata {
    AdMutationResponseMetadata {
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        content_type,
        status,
        surrogate_control: "no-store",
        www_authenticate,
        x_robots_tag,
    }
}
