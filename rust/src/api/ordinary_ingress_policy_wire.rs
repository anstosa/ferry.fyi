//! Final ordinary-ingress policy errors and preserve every nonterminal owner.

use std::borrow::Cow;

use crate::{
    contract::WsfStatus,
    http::{
        api_policy::{
            ApiClass, ApiError, ChallengeHint, CorsResponse, ErrorEnvelope, ErrorHints,
            ResponseStage, api_error, api_not_found,
        },
        application_owner::OwnerErrorResponse,
        body_policy::BodyProfile,
        buffered_response::{BufferedResponse, ContentLengthPlan, plan_buffered},
        cache::{CacheHeaders, CachePolicy},
        framed_request_body::DrainedBodyOutput,
        freshness::{Freshness, ResponseEntity},
        http_entity_digest::legacy_entity_tag_digest,
        ingress_dispatch::{BoundIngress, IngressBody, IngressMount},
        ordinary_ingress_policy::{OrdinaryApiLimitError, OrdinaryIngressAdmission},
        ordinary_request_body::BoundOrdinaryApplicationRequest,
        rate_limit::Draft8Headers,
    },
};

use super::{
    operation_match::{request_path, route_path_matches},
    ordinary_api_dispatch::{
        OrdinaryApiResolutionKind, OrdinaryRuntimeEnvironment, ordinary_top_level_has_child,
    },
    public_read_wire::write_wsf_status,
    public_schedule_json::{ScheduleJsonWriter, ScheduleWireError},
};

/// Exact immutable header state awaiting one physical HTTP response writer.
#[derive(Debug)]
pub struct OrdinaryIngressPolicyHeaders<'request> {
    pub cache: CacheHeaders,
    pub content_type: Option<&'static str>,
    pub access_control_allow_origin: Option<&'request str>,
    /// Append this token list to an existing Vary field rather than replacing it.
    pub vary_append: Option<&'static str>,
    pub rate: Option<Draft8Headers>,
    pub www_authenticate: Option<String>,
    pub x_robots_tag: &'static str,
}

impl OrdinaryIngressPolicyHeaders<'_> {
    /// Project the blocking delay set by the installed limiter, when present.
    pub fn retry_after_seconds(&self) -> Option<u64> {
        self.rate.as_ref().and_then(|headers| headers.retry_after)
    }
}

/// One fully buffered ordinary policy response with no transport side effect.
#[derive(Debug)]
pub struct OrdinaryIngressPolicyResponse<'request> {
    pub status: u16,
    pub headers: OrdinaryIngressPolicyHeaders<'request>,
    pub etag: Option<String>,
    pub content_length: Option<usize>,
    pub body: Option<Vec<u8>>,
}

/// Keep admitted, paid, unrelated, and held-preflight states outside this writer.
pub enum OrdinaryIngressPolicyWire<'head, 'request> {
    Handoff(OrdinaryIngressAdmission<'head, 'request>),
    Terminal(OrdinaryIngressPolicyResponse<'request>),
}

#[derive(Clone, Copy)]
struct PendingError<'error> {
    status: u16,
    code: &'static str,
    envelope: ErrorEnvelope,
    www_authenticate: Option<&'error str>,
    wsf_status_first: bool,
}

impl<'error> PendingError<'error> {
    /// Accept only the wrapped API errors reachable from this non-OTA owner.
    fn from_wrapped_api_error(error: ApiError<'error>) -> Self {
        assert_eq!(
            error.envelope,
            ErrorEnvelope::WithWsfStatus,
            "ordinary policy terminals require the installed WSF wrapper"
        );
        Self::from_api_error(error)
    }

    /// Preserve the normalized envelope and challenge without reclassifying its error.
    fn from_api_error(error: ApiError<'error>) -> Self {
        Self {
            status: error.status,
            code: error.code.wire(),
            envelope: error.envelope,
            www_authenticate: error.www_authenticate,
            wsf_status_first: false,
        }
    }
}

/// Finalize only terminal nonpaid policy states through the buffered sender.
pub fn finalize_ordinary_ingress_policy<'head, 'request>(
    ingress: &'head BoundIngress<'request>,
    admission: OrdinaryIngressAdmission<'head, 'request>,
    wsf_status: impl FnOnce() -> WsfStatus,
) -> Result<OrdinaryIngressPolicyWire<'head, 'request>, ScheduleWireError> {
    // terminal variants retain their own CORS and optional rate observations
    let (cors, rate, error) = match admission {
        OrdinaryIngressAdmission::OriginDenied { cors, error } => {
            (cors, None, PendingError::from_wrapped_api_error(error))
        }
        OrdinaryIngressAdmission::RateLimited { cors, headers } => (
            cors,
            Some(headers),
            PendingError {
                status: OrdinaryIngressAdmission::RATE_LIMIT_STATUS,
                code: OrdinaryIngressAdmission::RATE_LIMIT_CODE,
                envelope: ErrorEnvelope::WithWsfStatus,
                www_authenticate: None,
                wsf_status_first: false,
            },
        ),
        OrdinaryIngressAdmission::AccountingFailed { cors, error } => {
            // the only accounting failure is intentionally reduced to the ordinary 500 contract
            let OrdinaryApiLimitError::Poisoned = error;
            let normalized = api_error(
                ordinary_class(ingress),
                ResponseStage::AfterApiWrapper,
                ErrorHints {
                    status: None,
                    status_code: None,
                    canonical_challenge: ChallengeHint::Nullish,
                    lowercase_challenge: ChallengeHint::Nullish,
                },
            );
            (cors, None, PendingError::from_wrapped_api_error(normalized))
        }
        handoff => return Ok(OrdinaryIngressPolicyWire::Handoff(handoff)),
    };
    assert!(
        cors.terminal_preflight.is_none(),
        "ordinary policy wire cannot adopt automatic OPTIONS"
    );
    let response = terminal_response(
        ingress.request().method,
        ingress.selection().cache,
        cors,
        rate,
        error,
        wsf_status,
    )?;
    Ok(OrdinaryIngressPolicyWire::Terminal(response))
}

/// Distinguish direct auth sends from errors forwarded to the installed API handler.
pub enum OrdinaryRequiredAuthRefusal<'error> {
    DirectUnauthorized,
    MiddlewareError(ErrorHints<'error>),
}

/// Finalize required auth with the original admission headers and wrapper order.
pub fn finalize_ordinary_required_auth_refusal<'request, T>(
    request: &mut BoundOrdinaryApplicationRequest<'request, T>,
    refusal: OrdinaryRequiredAuthRefusal<'_>,
    wsf_status: impl FnOnce() -> WsfStatus,
) -> Result<OrdinaryIngressPolicyResponse<'request>, ScheduleWireError> {
    // direct auth sends are wrapped on send; forwarded errors use sendApiError
    let error = match refusal {
        OrdinaryRequiredAuthRefusal::DirectUnauthorized => PendingError {
            status: 401,
            code: "unauthorized",
            envelope: ErrorEnvelope::WithWsfStatus,
            www_authenticate: None,
            wsf_status_first: true,
        },
        OrdinaryRequiredAuthRefusal::MiddlewareError(hints) => {
            PendingError::from_wrapped_api_error(api_error(
                request.class,
                ResponseStage::AfterApiWrapper,
                hints,
            ))
        }
    };
    let rate_headers = request.rate_headers.take();
    terminal_response(
        request.ingress().request().method,
        request.ingress().selection().cache,
        request.cors,
        rate_headers,
        error,
        wsf_status,
    )
}

/// Apply the ordinary API wrapper to the owner's direct refusal.
pub(super) fn finalize_ordinary_options_owner_refusal<'request, T>(
    mut request: BoundOrdinaryApplicationRequest<'request, T>,
    refusal: OwnerErrorResponse,
    wsf_status: impl FnOnce() -> WsfStatus,
) -> Result<OrdinaryIngressPolicyResponse<'request>, ScheduleWireError> {
    // the owner's direct response is wrapped by the already-installed API send hook
    let rate_headers = request.rate_headers.take();
    terminal_response(
        request.ingress().request().method,
        request.ingress().selection().cache,
        request.cors,
        rate_headers,
        PendingError {
            status: refusal.status,
            code: refusal.message,
            envelope: ErrorEnvelope::WithWsfStatus,
            www_authenticate: None,
            wsf_status_first: true,
        },
        wsf_status,
    )
}

/// Keep the subject gate's two terminal paths distinct.
pub(super) enum OrdinaryLeaderboardOptionsRefusal<'error> {
    Disabled,
    MiddlewareError(ErrorHints<'error>),
}

/// Preserve exact response wrapping after authentication and subject gating.
pub(super) fn finalize_ordinary_leaderboard_options_refusal<'request, T>(
    mut request: BoundOrdinaryApplicationRequest<'request, T>,
    refusal: OrdinaryLeaderboardOptionsRefusal<'_>,
    wsf_status: impl FnOnce() -> WsfStatus,
) -> Result<OrdinaryIngressPolicyResponse<'request>, ScheduleWireError> {
    // a disabled flag sends an empty 404 that the wrapper fills in wsf-first order
    let error = match refusal {
        OrdinaryLeaderboardOptionsRefusal::Disabled => PendingError {
            status: 404,
            code: "resource_not_found",
            envelope: ErrorEnvelope::WithWsfStatus,
            www_authenticate: None,
            wsf_status_first: true,
        },
        OrdinaryLeaderboardOptionsRefusal::MiddlewareError(hints) => {
            PendingError::from_wrapped_api_error(api_error(
                ordinary_class(request.ingress()),
                ResponseStage::AfterApiWrapper,
                hints,
            ))
        }
    };
    let rate_headers = request.rate_headers.take();
    terminal_response(
        request.ingress().request().method,
        request.ingress().selection().cache,
        request.cors,
        rate_headers,
        error,
        wsf_status,
    )
}

/// Finalize the ordinary API terminal selected after the child mount's middleware.
pub(super) fn finalize_ordinary_options_child_fallback<'request, T>(
    mut request: BoundOrdinaryApplicationRequest<'request, T>,
    invalid_parameter: bool,
    wsf_status: impl FnOnce() -> WsfStatus,
) -> Result<OrdinaryIngressPolicyResponse<'request>, ScheduleWireError> {
    // a matched layer's decode failure goes through the same error handler as other api errors
    let error = if invalid_parameter {
        api_error(
            request.class,
            ResponseStage::AfterApiWrapper,
            ErrorHints {
                status: Some(400.0),
                status_code: None,
                canonical_challenge: ChallengeHint::Nullish,
                lowercase_challenge: ChallengeHint::Nullish,
            },
        )
    } else {
        api_not_found(request.class, ResponseStage::AfterApiWrapper)
    };
    let rate_headers = request.rate_headers.take();
    terminal_response(
        request.ingress().request().method,
        request.ingress().selection().cache,
        request.cors,
        rate_headers,
        PendingError::from_wrapped_api_error(error),
        wsf_status,
    )
}

/// finalize a drained pre-wrapper parser error without adding cors or quota state
pub fn finalize_ordinary_before_wrapper<'request>(
    _drained: DrainedBodyOutput,
    ingress: &BoundIngress<'request>,
    error: ApiError<'static>,
    wsf_status: impl FnOnce() -> WsfStatus,
) -> Result<OrdinaryIngressPolicyResponse<'request>, ScheduleWireError> {
    finalize_before_wrapper(ingress, ordinary_class(ingress), None, error, wsf_status)
}

/// preserve the already emitted raw-route quota fields in the outer api error
pub(crate) fn finalize_revenuecat_before_wrapper<'request>(
    _drained: DrainedBodyOutput,
    ingress: &BoundIngress<'request>,
    rate: Draft8Headers,
    error: ApiError<'static>,
    wsf_status: impl FnOnce() -> WsfStatus,
) -> Result<OrdinaryIngressPolicyResponse<'request>, ScheduleWireError> {
    assert_eq!(ingress.selection().mount, IngressMount::RevenueCatWebhook);
    assert_eq!(
        ingress.selection().body,
        IngressBody::Verified(BodyProfile::RevenueCatRaw)
    );
    finalize_before_wrapper(
        ingress,
        ApiClass::Authenticated,
        Some(rate),
        error,
        wsf_status,
    )
}

/// keep the original pre-wrapper shape without adding cors admission
fn finalize_before_wrapper<'request>(
    ingress: &BoundIngress<'request>,
    class: ApiClass,
    rate: Option<Draft8Headers>,
    error: ApiError<'static>,
    wsf_status: impl FnOnce() -> WsfStatus,
) -> Result<OrdinaryIngressPolicyResponse<'request>, ScheduleWireError> {
    let envelope = if class == ApiClass::Ota {
        ErrorEnvelope::Bare
    } else {
        ErrorEnvelope::WithWsfStatus
    };
    assert_eq!(
        error.envelope, envelope,
        "parser error retains its original wrapper stage"
    );
    terminal_response(
        ingress.request().method,
        ingress.selection().cache,
        CorsResponse {
            origin: None,
            vary: None,
            terminal_preflight: None,
        },
        rate,
        PendingError::from_api_error(error),
        wsf_status,
    )
}

/// A completed ordinary root rejection retains the already-installed transport field.
pub struct OrdinaryTopLevelNotFoundResponse<'request> {
    pub strict_transport_security: Option<&'static str>,
    pub response: OrdinaryIngressPolicyResponse<'request>,
}

/// Unmatched child routers remain with their existing auth and fallthrough owners.
pub enum OrdinaryTopLevelNotFound<'request, T> {
    Terminal(OrdinaryTopLevelNotFoundResponse<'request>),
    Other(BoundOrdinaryApplicationRequest<'request, T>),
}

/// finalize unmatched top-level requests and bare camera reads after outer admission.
pub fn finalize_ordinary_top_level_not_found<'request, T>(
    request: BoundOrdinaryApplicationRequest<'request, T>,
    environment: OrdinaryRuntimeEnvironment,
    wsf_status: impl FnOnce() -> WsfStatus,
) -> Result<OrdinaryTopLevelNotFound<'request, T>, ScheduleWireError> {
    let resolution = request.resolution(environment);
    let head = request.ingress().request();
    let path = request_path(head.target);
    // the camera mount has no root get handler or inherited authentication
    let bare_camera_read = matches!(head.method, "GET" | "HEAD")
        && path.is_some_and(|path| route_path_matches("/api/cameras", path));
    // other child mounts retain middleware and automatic options before api not-found
    if !matches!(
        resolution.kind(),
        OrdinaryApiResolutionKind::Unmatched | OrdinaryApiResolutionKind::Preflight
    ) || (!bare_camera_read
        && path.and_then(|path| ordinary_top_level_has_child(path, environment)) != Some(false))
    {
        return Ok(OrdinaryTopLevelNotFound::Other(request));
    }
    let outer_cache = request.ingress().selection().cache;
    let strict_transport_security = request.ingress().selection().strict_transport_security;
    let error = api_not_found(
        ordinary_class(request.ingress()),
        ResponseStage::AfterApiWrapper,
    );
    let response = terminal_response(
        head.method,
        outer_cache,
        request.cors,
        request.rate_headers,
        PendingError::from_wrapped_api_error(error),
        wsf_status,
    )?;
    Ok(OrdinaryTopLevelNotFound::Terminal(
        OrdinaryTopLevelNotFoundResponse {
            strict_transport_security,
            response,
        },
    ))
}

/// Read the class sealed beside the admission that reached this owner.
fn ordinary_class(ingress: &BoundIngress<'_>) -> ApiClass {
    // accounting can only be attempted for an ordinary API selection
    let IngressMount::OrdinaryApi(class) = &ingress.selection().mount else {
        unreachable!("ordinary accounting admission requires ordinary ingress")
    };
    *class
}

/// Serialize the source envelope and apply the process-wide buffered sender rules.
fn terminal_response<'request>(
    method: &'request str,
    outer_cache: CachePolicy,
    cors: CorsResponse<'request>,
    rate: Option<Draft8Headers>,
    error: PendingError<'_>,
    wsf_status: impl FnOnce() -> WsfStatus,
) -> Result<OrdinaryIngressPolicyResponse<'request>, ScheduleWireError> {
    let mut writer = ScheduleJsonWriter::new();
    // pre-wrapper OTA errors stay bare and never sample the WSF state
    match error.envelope {
        ErrorEnvelope::Bare => writer.object(|body| body.string("error", error.code))?,
        ErrorEnvelope::WithWsfStatus => {
            let status = wsf_status();
            writer.object(|envelope| {
                // the direct api wrapper inserts status first only for an unwrapped send
                if error.wsf_status_first {
                    envelope.field("wsfStatus", |writer| write_wsf_status(writer, status))?;
                }
                envelope.field("body", |writer| {
                    writer.object(|body| body.string("error", error.code))
                })?;
                // already-wrapped errors keep the body-first order from sendApiError
                if !error.wsf_status_first {
                    envelope.field("wsfStatus", |writer| write_wsf_status(writer, status))?;
                }
                Ok(())
            })?;
        }
    }
    let representation = writer.finish();
    let plan = plan_buffered(
        BufferedResponse {
            method,
            status: error.status,
            body: Some(&representation),
            entity: ResponseEntity::default(),
            // error statuses are not cacheable, so request validators cannot alter the result
            freshness: Freshness::default(),
            transfer_encoding_present: false,
            generate_strong_etag: true,
        },
        legacy_entity_tag_digest,
    );
    let send_body = plan.body.is_some();
    let mut cache = outer_cache.headers();
    // applyApiErrorHeaders overrides only the browser cache field after outer cache policy
    cache.cache_control = Some("no-store");
    Ok(OrdinaryIngressPolicyResponse {
        status: plan.status,
        headers: OrdinaryIngressPolicyHeaders {
            cache,
            content_type: (!plan.strip_content_type).then_some("application/json; charset=utf-8"),
            access_control_allow_origin: cors.origin,
            vary_append: cors.vary,
            rate,
            www_authenticate: error.www_authenticate.map(str::to_owned),
            x_robots_tag: "noindex, noarchive",
        },
        etag: plan.etag.map(Cow::into_owned),
        content_length: match plan.content_length {
            ContentLengthPlan::Set(length) => Some(length),
            ContentLengthPlan::Preserve | ContentLengthPlan::Remove => None,
        },
        body: send_body.then_some(representation),
    })
}

#[cfg(test)]
#[path = "ordinary_ingress_policy_wire_tests.rs"]
mod tests;
