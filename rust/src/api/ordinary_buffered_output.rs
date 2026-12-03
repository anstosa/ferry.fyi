//! Connect existing public ordinary route output plans to the held shared response sink.

use std::borrow::Cow;

use crate::http::{
    buffered_response::{BufferedPlan, ContentLengthPlan},
    buffered_response_writer::{
        BufferedResponseHeaders, BufferedResponseSink, write_buffered_response,
    },
    freshness::Freshness,
};

use super::{
    ordinary_cached_schedule_post_application::OrdinaryCachedSchedulePostResponse,
    ordinary_fare_quote_application::OrdinaryFareQuoteResponse,
    ordinary_ingress_policy_wire::OrdinaryIngressPolicyResponse,
    ordinary_ota_manifest_application::OrdinaryOtaManifestResponse,
    ordinary_public_leaderboard_application::OrdinaryPublicLeaderboardReadResponse,
    ordinary_public_nonwsf_application::OrdinaryPublicNonWsfReadResponse,
    ordinary_schedule_read_application::OrdinaryScheduleReadResponse,
    ordinary_wsf_camera_application::OrdinaryWsfCameraResponse,
    ordinary_wsf_refresh_application::OrdinaryWsfRefreshResponse,
};

// These route plans share the exact same outer and representation header shape.
macro_rules! ordinary_output {
    ($response:ident, $challenge:ident) => {
        impl $response<'_> {
            /// Write the existing finalized route plan without reconstructing its body.
            pub fn write<S: BufferedResponseSink>(&self, freshness: Freshness<'_>, sink: &mut S) -> Result<(), S::Error> {
                let plan = self.plan(freshness);
                write_buffered_response(sink, BufferedResponseHeaders {
                    cache: self.cache,
                    allow_origin: self.allow_origin,
                    strict_transport_security: self.strict_transport_security,
                    vary_append: self.vary_append.as_slice(),
                    rate: self.rate.as_ref().as_slice(),
                    nested_rate: &[],
                    retry_after: None,
                    www_authenticate: ordinary_output!(@challenge plan, $challenge),
                    robots: plan.robots,
                    content_disposition: None,
                    content_type: plan.content_type,
                    x_content_type_options: None,
                    additional: &[],
                }, plan.buffered)
            }
        }
    };
    (@challenge $plan:ident, none) => { None };
    (@challenge $plan:ident, retained) => { $plan.www_authenticate };
}

pub(crate) use ordinary_output;

ordinary_output!(OrdinaryScheduleReadResponse, retained);
ordinary_output!(OrdinaryCachedSchedulePostResponse, retained);
ordinary_output!(OrdinaryPublicNonWsfReadResponse, none);
ordinary_output!(OrdinaryPublicLeaderboardReadResponse, none);
ordinary_output!(OrdinaryFareQuoteResponse, none);
ordinary_output!(OrdinaryOtaManifestResponse, none);
ordinary_output!(OrdinaryWsfCameraResponse, none);

impl OrdinaryWsfRefreshResponse<'_> {
    /// Send the actual refresh POST plan and retained outer metadata once.
    pub fn write<S: BufferedResponseSink>(
        &self,
        freshness: Freshness<'_>,
        sink: &mut S,
    ) -> Result<(), S::Error> {
        let plan = self.plan(freshness);
        write_buffered_response(
            sink,
            BufferedResponseHeaders {
                cache: plan.cache,
                allow_origin: self.headers.allow_origin,
                strict_transport_security: self.headers.strict_transport_security,
                vary_append: self.headers.vary_append.as_slice(),
                rate: self.headers.rate.as_ref().as_slice(),
                nested_rate: &[],
                retry_after: None,
                www_authenticate: None,
                robots: plan.robots,
                content_disposition: None,
                content_type: plan.content_type,
                x_content_type_options: None,
                additional: &[],
            },
            plan.buffered,
        )
    }
}

impl OrdinaryIngressPolicyResponse<'_> {
    /// Write the already-finalized error plan without rehashing or inventing route effects.
    pub fn write<S: BufferedResponseSink>(
        &self,
        strict_transport_security: Option<&str>,
        sink: &mut S,
    ) -> Result<(), S::Error> {
        self.write_with_nested_rates(strict_transport_security, &[], sink)
    }

    /// Include the limits already charged by routers that later forwarded a miss or error.
    pub(super) fn write_with_nested_rates<S: BufferedResponseSink>(
        &self,
        strict_transport_security: Option<&str>,
        nested_rate: &[crate::http::rate_limit::Draft8Headers],
        sink: &mut S,
    ) -> Result<(), S::Error> {
        write_buffered_response(
            sink,
            BufferedResponseHeaders {
                cache: self.headers.cache,
                allow_origin: self.headers.access_control_allow_origin,
                strict_transport_security,
                vary_append: self.headers.vary_append.as_slice(),
                rate: self.headers.rate.as_ref().as_slice(),
                nested_rate,
                retry_after: None,
                www_authenticate: self.headers.www_authenticate.as_deref(),
                robots: Some(self.headers.x_robots_tag),
                content_disposition: None,
                content_type: self.headers.content_type,
                x_content_type_options: None,
                additional: &[],
            },
            BufferedPlan {
                status: self.status,
                etag: self.etag.as_deref().map(Cow::Borrowed),
                content_length: self
                    .content_length
                    .map_or(ContentLengthPlan::Preserve, ContentLengthPlan::Set),
                strip_content_type: false,
                strip_transfer_encoding: false,
                body: self.body.as_deref(),
            },
        )
    }
}

#[cfg(test)]
#[path = "ordinary_buffered_output_tests.rs"]
mod tests;
