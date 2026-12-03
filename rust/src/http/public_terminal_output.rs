//! Deliver already-finalized public terminal responses to the held HTTP output adapter.

use std::borrow::Cow;

use crate::api::ad_report_route_wire::AdReportWireResponse;

use super::{
    browser_ssr_response::BrowserSsrResponse,
    buffered_response::{BufferedPlan, ContentLengthPlan},
    buffered_response_writer::{
        BufferedHeaderName as Name, BufferedHeaderOperation as Operation,
        BufferedHeaderValue as Value, BufferedResponseHeaders, BufferedResponseSink,
        write_buffered_response,
    },
    cache::CacheHeaders,
    freshness::Freshness,
    ingress_https_redirect::EarlyHttpsRedirect,
    ingress_probe_handoff::IngressProbeResponse,
    paid_response::PaidPublicResponse,
    static_index_redirect::IndexRedirect,
    static_policy_documents::StaticPolicyQuota,
    static_policy_output::static_quota_headers,
};

/// Restore the exact finalized sender fields without serializing or recomputing validators.
pub(super) fn finalized<'body, 'headers>(
    status: u16,
    etag: Option<&'headers str>,
    length: Option<usize>,
    body: Option<&'body [u8]>,
) -> BufferedPlan<'body, 'headers> {
    let strip_content_type = matches!(status, 204 | 304);
    BufferedPlan {
        status,
        etag: etag.map(Cow::Borrowed),
        content_length: if strip_content_type {
            ContentLengthPlan::Remove
        } else {
            length.map_or(ContentLengthPlan::Preserve, ContentLengthPlan::Set)
        },
        strip_content_type,
        strip_transfer_encoding: matches!(status, 204 | 205 | 304),
        body,
    }
}

impl PaidPublicResponse<'_> {
    /// Write the selected paid POST response before existing transport completion telemetry.
    pub fn write<S: BufferedResponseSink>(
        &self,
        strict_transport_security: Option<&str>,
        sink: &mut S,
    ) -> Result<(), S::Error> {
        write_buffered_response(
            sink,
            BufferedResponseHeaders {
                cache: self.headers.cache,
                allow_origin: self.headers.cors.access_control_allow_origin,
                strict_transport_security,
                vary_append: self.headers.cors.vary.as_slice(),
                rate: &[],
                nested_rate: &self.headers.limits,
                retry_after: None,
                www_authenticate: self.headers.www_authenticate.as_deref(),
                robots: Some(self.headers.x_robots_tag),
                content_disposition: None,
                content_type: self.headers.content_type,
                x_content_type_options: None,
                additional: &[],
            },
            finalized(
                self.status,
                self.etag.as_deref(),
                self.content_length,
                self.body.as_deref(),
            ),
        )
    }
}

impl EarlyHttpsRedirect {
    /// Deliver the exact selected global redirect location and uncompressed representation.
    pub fn write<S: BufferedResponseSink>(&self, sink: &mut S) -> Result<(), S::Error> {
        write_buffered_response(
            sink,
            BufferedResponseHeaders {
                cache: self.cache,
                allow_origin: None,
                strict_transport_security: self.strict_transport_security,
                vary_append: &[self.vary],
                rate: &[],
                nested_rate: &[],
                retry_after: None,
                www_authenticate: None,
                robots: None,
                content_disposition: None,
                content_type: self.content_type,
                x_content_type_options: None,
                additional: &[Some(Operation::Set(
                    Name::Location,
                    Value::Text(&self.location),
                ))],
            },
            finalized(
                self.status,
                None,
                Some(self.content_length),
                self.body.as_deref(),
            ),
        )
    }
}

impl IndexRedirect {
    /// Deliver the index route before the existing compression middleware.
    pub fn write<S: BufferedResponseSink>(
        &self,
        strict_transport_security: Option<&str>,
        sink: &mut S,
    ) -> Result<(), S::Error> {
        write_buffered_response(
            sink,
            BufferedResponseHeaders {
                cache: CacheHeaders {
                    cache_control: Some(self.cache_control),
                    cdn_cache_control: Some(self.cdn_cache_control),
                    surrogate_control: Some(self.surrogate_control),
                },
                allow_origin: None,
                strict_transport_security,
                vary_append: &[self.vary],
                rate: &[],
                nested_rate: &[],
                retry_after: None,
                www_authenticate: None,
                robots: None,
                content_disposition: None,
                content_type: self.content_type,
                x_content_type_options: None,
                additional: &[Some(Operation::Set(
                    Name::Location,
                    Value::Text(self.location),
                ))],
            },
            finalized(self.status, None, Some(self.content_length), self.body),
        )
    }
}

impl BrowserSsrResponse<'_> {
    /// Deliver the actual Rust-owned browser response before existing output compression.
    pub fn write<S: BufferedResponseSink>(
        &self,
        quota: &StaticPolicyQuota,
        strict_transport_security: Option<&str>,
        sink: &mut S,
    ) -> Result<(), S::Error> {
        let location = self
            .location
            .as_deref()
            .map(|value| Operation::Set(Name::Location, Value::Text(value)));
        let quota = static_quota_headers(quota);
        // browser quota precedes the selected route fields and may have either draft-8 header
        let additional = [
            quota
                .rate_limit
                .map(|value| Operation::Append(Name::RateLimit, Value::Text(value))),
            quota
                .rate_limit_policy
                .map(|value| Operation::Append(Name::RateLimitPolicy, Value::Text(value))),
            location,
        ];
        write_buffered_response(
            sink,
            BufferedResponseHeaders {
                cache: self.headers.cache,
                allow_origin: None,
                strict_transport_security,
                vary_append: &[self.headers.vary],
                rate: &[],
                nested_rate: &[],
                retry_after: self
                    .headers
                    .retry_after_seconds
                    .map(u64::from)
                    .or(quota.retry_after_secs),
                www_authenticate: None,
                robots: self.headers.robots,
                content_disposition: None,
                content_type: self.content_type,
                x_content_type_options: None,
                additional: &additional,
            },
            finalized(
                self.status,
                self.etag,
                self.content_length,
                self.body.as_deref(),
            ),
        )
    }
}

impl IngressProbeResponse {
    /// Deliver the selected probe with its exact early cache and transport ownership.
    pub fn write<S: BufferedResponseSink>(&self, sink: &mut S) -> Result<(), S::Error> {
        let probe = &self.response;
        let mut cache = self.ingress.cache.headers();
        // the actual selected health/readiness route overrides only its browser cache field
        if probe.cache_control.is_some() {
            cache.cache_control = probe.cache_control;
        }
        let allow = probe
            .allow
            .map(|value| Operation::Set(Name::Allow, Value::Text(value)));
        write_buffered_response(
            sink,
            BufferedResponseHeaders {
                cache,
                allow_origin: None,
                strict_transport_security: self.ingress.strict_transport_security,
                vary_append: &[],
                rate: &[],
                nested_rate: &[],
                retry_after: probe.retry_after.map(|value| {
                    value
                        .parse::<u64>()
                        .expect("fixed source probe retry delay")
                }),
                www_authenticate: None,
                robots: None,
                content_disposition: None,
                content_type: probe.content_type,
                x_content_type_options: probe.content_type_options,
                additional: &[allow],
            },
            finalized(
                probe.status,
                probe.etag,
                probe.content_length,
                (!probe.body.is_empty()).then_some(probe.body),
            ),
        )
    }
}

impl AdReportWireResponse {
    /// Deliver the exact existing private report sender with route-owned security and quota fields.
    pub fn write<S: BufferedResponseSink>(
        &self,
        method: &str,
        freshness: Freshness<'_>,
        outer_cache: CacheHeaders,
        strict_transport_security: Option<&str>,
        sink: &mut S,
    ) -> Result<(), S::Error> {
        let metadata = &self.metadata;
        let private = metadata.private;
        let cache = private.map_or(outer_cache, |headers| CacheHeaders {
            cache_control: Some(headers.cache_control),
            cdn_cache_control: Some(headers.cdn_cache_control),
            surrogate_control: Some(headers.surrogate_control),
        });
        // all route fields are explicit; stack slots retain their source order without cloning
        let additional = [
            private.map(|headers| {
                Operation::Set(
                    Name::ContentSecurityPolicy,
                    Value::Text(headers.content_security_policy),
                )
            }),
            private.map(|headers| {
                Operation::Set(Name::ReferrerPolicy, Value::Text(headers.referrer_policy))
            }),
            metadata
                .rate_limit
                .as_deref()
                .map(|value| Operation::Append(Name::RateLimit, Value::Text(value))),
            metadata
                .rate_limit_policy
                .as_deref()
                .map(|value| Operation::Append(Name::RateLimitPolicy, Value::Text(value))),
        ];
        let mut plan = self.plan(method, freshness);
        // a route-owned explicit length is retained only when the sender preserves it
        if plan.content_length == ContentLengthPlan::Preserve
            && let Some(length) = metadata.content_length
        {
            plan.content_length = ContentLengthPlan::Set(length);
        }
        write_buffered_response(
            sink,
            BufferedResponseHeaders {
                cache,
                allow_origin: None,
                strict_transport_security,
                vary_append: &[],
                rate: &[],
                nested_rate: &[],
                retry_after: metadata.retry_after_seconds,
                www_authenticate: None,
                robots: private.map(|headers| headers.x_robots_tag),
                content_disposition: metadata.content_disposition,
                content_type: Some(metadata.content_type),
                x_content_type_options: None,
                additional: &additional,
            },
            plan,
        )
    }
}

#[cfg(test)]
#[path = "public_terminal_output_tests.rs"]
mod tests;
