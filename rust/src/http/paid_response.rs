//! finalize paid-provider POST headers and bytes before a physical HTTP writer

use std::borrow::Cow;

use crate::{
    api::paid_public_routes::{PaidPublicWireResponse, write_paid_public_api_error},
    contract::WsfStatus,
};

use super::{
    api_policy::{ApiError, CorsResponse},
    buffered_response::{BufferedResponse, ContentLengthPlan, plan_buffered},
    cache::{CacheHeaders, CachePolicy},
    freshness::{Freshness, ResponseEntity},
    http_entity_digest::legacy_entity_tag_digest,
    rate_limit::Draft8Headers,
};

/// distinguish parser failures before CORS from post-policy paid responses
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PaidPostCors<'a> {
    pub access_control_allow_origin: Option<&'a str>,
    pub vary: Option<&'static str>,
}

impl<'a> PaidPostCors<'a> {
    /// retain that body parsing failed before the API router installed CORS
    pub const fn before_origin_policy() -> Self {
        Self {
            access_control_allow_origin: None,
            vary: None,
        }
    }

    /// accept only delegated CORS results, never the cors package's direct 204
    pub const fn from_origin_policy(response: CorsResponse<'a>) -> Option<Self> {
        // the direct cors end has distinct framing and bypasses the buffered sender
        if response.terminal_preflight.is_some() {
            return None;
        }
        Some(Self {
            access_control_allow_origin: response.origin,
            vary: response.vary,
        })
    }
}

/// immutable headers selected before a physical writer appends limit fields
#[derive(Debug)]
pub struct PaidPublicResponseHeaders<'a> {
    pub cache: CacheHeaders,
    pub content_type: Option<&'static str>,
    pub cors: PaidPostCors<'a>,
    /// preserve outer-minute then nested-daily append order
    pub limits: Vec<Draft8Headers>,
    pub www_authenticate: Option<String>,
    pub x_robots_tag: &'static str,
}

impl PaidPublicResponseHeaders<'_> {
    /// match repeated setHeader calls by retaining the last blocking value
    pub fn retry_after_seconds(&self) -> Option<u64> {
        self.limits
            .iter()
            .filter_map(|headers| headers.retry_after)
            .next_back()
    }
}

/// final uncompressed paid response and authoritative telemetry status input
#[derive(Debug)]
pub struct PaidPublicResponse<'headers> {
    pub status: u16,
    pub headers: PaidPublicResponseHeaders<'headers>,
    pub etag: Option<Cow<'static, str>>,
    pub content_length: Option<usize>,
    pub body: Option<Vec<u8>>,
}

/// finalize exact bytes without emitting completion telemetry before transport finish
pub fn finalize_paid_public_response<'headers>(
    wire: PaidPublicWireResponse,
    cors: PaidPostCors<'headers>,
    limits: Vec<Draft8Headers>,
    outer_cache: CachePolicy,
) -> PaidPublicResponse<'headers> {
    finalize_paid_response_for_method("POST", wire, cors, limits, outer_cache)
}

/// retain HEAD suppression for paid-family requests without a registered POST
pub(super) fn finalize_paid_response_for_method<'headers>(
    method: &str,
    wire: PaidPublicWireResponse,
    cors: PaidPostCors<'headers>,
    limits: Vec<Draft8Headers>,
    outer_cache: CachePolicy,
) -> PaidPublicResponse<'headers> {
    let PaidPublicWireResponse {
        cache_control,
        cdn_cache_control,
        content_type,
        status,
        surrogate_control,
        www_authenticate,
        x_robots_tag,
        representation,
    } = wire;
    let outer_cache = outer_cache.headers();
    // route privacy always owns browser caching while the outer policy owns CDN headers
    let cache = CacheHeaders {
        cache_control: Some(cache_control),
        cdn_cache_control: outer_cache.cdn_cache_control,
        surrogate_control: outer_cache.surrogate_control,
    };
    debug_assert!(
        cache
            .cdn_cache_control
            .is_none_or(|value| value == cdn_cache_control)
    );
    debug_assert!(
        cache
            .surrogate_control
            .is_none_or(|value| value == surrogate_control)
    );
    let plan = plan_buffered(
        BufferedResponse {
            method,
            status,
            body: Some(&representation),
            entity: ResponseEntity {
                etag: None,
                last_modified_ms: None,
            },
            freshness: Freshness::default(),
            transfer_encoding_present: false,
            generate_strong_etag: true,
        },
        legacy_entity_tag_digest,
    );
    let send_body = plan.body.is_some();
    PaidPublicResponse {
        status: plan.status,
        headers: PaidPublicResponseHeaders {
            cache,
            content_type: (!plan.strip_content_type).then_some(content_type),
            cors,
            limits,
            www_authenticate,
            x_robots_tag,
        },
        // the generated tag is already owned independently of the request method
        etag: plan.etag.map(|tag| Cow::Owned(tag.into_owned())),
        // preserve the buffered sender's status-specific length operation
        content_length: match plan.content_length {
            ContentLengthPlan::Set(length) => Some(length),
            ContentLengthPlan::Preserve | ContentLengthPlan::Remove => None,
        },
        body: send_body.then_some(representation),
    }
}

/// serialize and finalize one policy-selected parser, origin, or limiter error
pub fn finalize_paid_public_api_error<'headers>(
    error: ApiError<'_>,
    wsf_status: WsfStatus,
    cors: PaidPostCors<'headers>,
    limits: Vec<Draft8Headers>,
    outer_cache: CachePolicy,
) -> PaidPublicResponse<'headers> {
    finalize_paid_public_response(
        write_paid_public_api_error(error, wsf_status),
        cors,
        limits,
        outer_cache,
    )
}

#[cfg(test)]
#[path = "paid_response_tests.rs"]
mod tests;
