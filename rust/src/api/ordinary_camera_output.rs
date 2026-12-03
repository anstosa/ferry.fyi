//! Bind existing camera response sender variants to the held typed output adapter.

use super::{
    ordinary_camera_ai_mutation_application::OrdinaryCameraAiMutationResponse,
    ordinary_camera_detect_current_application::OrdinaryCameraDetectCurrentResponse,
    ordinary_camera_diagnostic_mutation_application::OrdinaryCameraDiagnosticMutationResponse,
    ordinary_camera_diagnostic_read_application::OrdinaryCameraDiagnosticReadResponse,
    ordinary_development_guard_application::OrdinaryDevelopmentGuardResponse,
    ordinary_public_camera_diagnostic_read_application::OrdinaryPublicCameraDiagnosticReadResponse,
};
use crate::http::{
    buffered_response::{BufferedPlan, ContentLengthPlan},
    buffered_response_writer::{
        BufferedResponseHeaders, BufferedResponseSink, write_buffered_response,
    },
    freshness::Freshness,
};

/// Preserve the existing raw end or buffered sender branch without adding raw ETags.
fn write_selected<S: BufferedResponseSink>(
    sink: &mut S,
    headers: BufferedResponseHeaders<'_>,
    buffered: Option<BufferedPlan<'_, '_>>,
    status: u16,
    route_length: Option<usize>,
    raw_body: Option<&[u8]>,
) -> Result<(), S::Error> {
    let mut plan = match buffered {
        Some(plan) => plan,
        None => BufferedPlan {
            status,
            etag: None,
            content_length: ContentLengthPlan::Preserve,
            strip_content_type: false,
            strip_transfer_encoding: false,
            body: raw_body,
        },
    };
    // the existing route length only applies when the selected sender preserves it
    if plan.content_length == ContentLengthPlan::Preserve
        && let Some(length) = route_length
    {
        plan.content_length = ContentLengthPlan::Set(length);
    }
    write_buffered_response(sink, headers, plan)
}

// The three raw mutation/public read shapes share exact observed header ownership.
macro_rules! camera_output {
    ($response:ident) => {
        impl $response<'_> {
            /// Deliver the existing selected raw or buffered response with its route-local rates.
            pub fn write<S: BufferedResponseSink>(
                &self,
                freshness: Freshness<'_>,
                sink: &mut S,
            ) -> Result<(), S::Error> {
                let plan = self.plan(freshness);
                write_selected(
                    sink,
                    BufferedResponseHeaders {
                        cache: self.cache,
                        allow_origin: self.allow_origin,
                        strict_transport_security: self.strict_transport_security,
                        vary_append: self.vary_append.as_slice(),
                        rate: self.ordinary_rate.as_ref().as_slice(),
                        nested_rate: self.diagnostic_rate_headers(),
                        retry_after: None,
                        www_authenticate: None,
                        robots: plan.robots,
                        content_disposition: None,
                        content_type: plan.content_type,
                        x_content_type_options: None,
                        additional: &[],
                    },
                    plan.buffered,
                    plan.status,
                    None,
                    plan.raw_body,
                )
            }
        }
    };
}

camera_output!(OrdinaryCameraAiMutationResponse);
camera_output!(OrdinaryCameraDetectCurrentResponse);
camera_output!(OrdinaryCameraDiagnosticMutationResponse);
camera_output!(OrdinaryPublicCameraDiagnosticReadResponse);

impl OrdinaryCameraDiagnosticReadResponse<'_> {
    /// Retain attachment, content length, privacy, rate and raw/HEAD semantics of the source owner.
    pub fn write<S: BufferedResponseSink>(
        &self,
        freshness: Freshness<'_>,
        sink: &mut S,
    ) -> Result<(), S::Error> {
        let plan = self.plan(freshness);
        write_selected(
            sink,
            BufferedResponseHeaders {
                cache: self.cache,
                allow_origin: self.allow_origin,
                strict_transport_security: self.strict_transport_security,
                vary_append: self.vary_append.as_slice(),
                rate: self.ordinary_rate.as_ref().as_slice(),
                nested_rate: self.diagnostic_rate_headers(),
                retry_after: None,
                www_authenticate: None,
                robots: plan.robots,
                content_disposition: plan.content_disposition,
                content_type: plan.content_type,
                x_content_type_options: plan.x_content_type_options,
                additional: &[],
            },
            plan.buffered,
            plan.status,
            plan.content_length,
            plan.raw_body,
        )
    }
}

impl OrdinaryDevelopmentGuardResponse<'_> {
    /// Preserve the source child-guard's direct bodyless end without invoking buffering.
    pub fn write<S: BufferedResponseSink>(&self, sink: &mut S) -> Result<(), S::Error> {
        write_selected(
            sink,
            BufferedResponseHeaders {
                cache: self.cache,
                allow_origin: self.allow_origin,
                strict_transport_security: self.strict_transport_security,
                vary_append: self.vary_append.as_slice(),
                rate: self.rate.as_ref().as_slice(),
                nested_rate: &[],
                retry_after: None,
                www_authenticate: None,
                robots: None,
                content_disposition: None,
                content_type: None,
                x_content_type_options: None,
                additional: &[],
            },
            None,
            self.status,
            None,
            None,
        )
    }
}
