//! Apply the buffered sender's validators to GET and HEAD without changing OPTIONS.

use super::buffered_response::{BufferedResponse, ContentLengthPlan, plan_buffered};
use super::freshness::{Freshness, ResponseEntity};
use super::probes::{ProbeRoute, recognize_probe, response_for_probe};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ConditionalProbe {
    pub status: u16,
    pub content_type: Option<&'static str>,
    pub content_length: Option<usize>,
    pub cache_control: Option<&'static str>,
    pub etag: Option<&'static str>,
    pub retry_after: Option<&'static str>,
    pub allow: Option<&'static str>,
    pub content_type_options: Option<&'static str>,
    pub body: &'static [u8],
}

/// Selects the probe before using the readiness result or checking freshness.
pub fn plan_probe(
    method: &str,
    target: &str,
    freshness: Freshness<'_>,
    ready: impl FnOnce() -> bool,
) -> Option<ConditionalProbe> {
    let path = target.split_once('?').map_or(target, |(path, _)| path);
    let route = recognize_probe(method, path)?;
    // the ready handler resolves its readiness effect before any conditional response
    let ready = route == ProbeRoute::Ready && ready();
    Some(plan_selected_probe(route, method, freshness, ready))
}

/// Plan the already selected probe without routing the request again.
pub fn plan_selected_probe(
    route: ProbeRoute,
    method: &str,
    freshness: Freshness<'_>,
    ready: bool,
) -> ConditionalProbe {
    // HEAD needs the original GET entity for its representation metadata
    let base = response_for_probe(route, "GET", ready);
    let mut output = ConditionalProbe {
        status: base.status,
        content_type: Some(base.content_type),
        content_length: Some(base.content_length),
        cache_control: base.cache_control,
        etag: base.etag,
        retry_after: base.retry_after,
        allow: base.allow,
        content_type_options: base.content_type_options,
        body: base.body,
    };
    // stock automatic options uses a raw response and never goes through send
    if route == ProbeRoute::Options {
        return output;
    }
    let plan = plan_buffered(
        BufferedResponse {
            method,
            status: base.status,
            body: Some(base.body),
            entity: ResponseEntity {
                etag: base.etag,
                last_modified_ms: None,
            },
            freshness,
            transfer_encoding_present: false,
            generate_strong_etag: false,
        },
        |_| unreachable!("fixed probe representations already have a strong tag"),
    );
    output.status = plan.status;
    output.content_type = (!plan.strip_content_type).then_some(base.content_type);
    output.content_length = match plan.content_length {
        ContentLengthPlan::Preserve => Some(base.content_length),
        ContentLengthPlan::Set(length) => Some(length),
        ContentLengthPlan::Remove => None,
    };
    output.body = plan.body.unwrap_or_default();
    output
}
