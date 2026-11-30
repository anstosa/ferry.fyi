//! Preserve the public HTTP boundary after the Node-only rendering handoff.

use super::{
    browser_navigation_wait::NavigationResult,
    buffered_response::{BufferedResponse, ContentLengthPlan, plan_buffered, strong_entity_tag},
    cache::{CacheHeaders, CachePolicy},
    freshness::{Freshness, ResponseEntity},
    http_entity_digest::legacy_entity_tag_digest,
    response_location::{encode_location, push_escaped_html},
    static_index_redirect::{Offer, negotiate},
};
use std::borrow::Cow;

pub const DOCUMENT_RESPONSE_TIMEOUT_MS: u64 = 15_000;
const PRIVATE_ROBOTS: &str = "noindex, noarchive";
const RETRY_AFTER_SECONDS: u8 = 30;
const HTML: &str = "text/html; charset=utf-8";

/// Reuse a validated document and its exact Express tag across requests.
#[derive(Debug, Eq, PartialEq)]
pub struct PreparedSsrHtml<'a> {
    html: Cow<'a, str>,
    tag: Cow<'static, str>,
}

impl<'a> PreparedSsrHtml<'a> {
    /// Prepare immutable rendered or marker HTML before storing it for reuse.
    pub fn prepare(html: impl Into<Cow<'a, str>>) -> Self {
        let html = html.into();
        let tag = strong_entity_tag(html.as_bytes(), legacy_entity_tag_digest);
        Self { html, tag }
    }

    /// Retain the verified bytes and tag without rehashing content held by the cache.
    pub fn into_owned(self) -> PreparedSsrHtml<'static> {
        PreparedSsrHtml {
            html: Cow::Owned(self.html.into_owned()),
            tag: self.tag,
        }
    }
}

/// Borrow the four warmed marker bodies from the release template.
pub struct MarkerSources<'a> {
    pub callback: &'a str,
    pub disabled: &'a str,
    pub failure: &'a str,
    pub private: &'a str,
}

/// Cache marker ETags alongside the immutable marker bodies.
pub struct PreparedSsrMarkers<'a> {
    callback: PreparedSsrHtml<'a>,
    disabled: PreparedSsrHtml<'a>,
    failure: PreparedSsrHtml<'a>,
    private: PreparedSsrHtml<'a>,
}

impl<'a> PreparedSsrMarkers<'a> {
    /// Install the complete prepared marker set as one artifact.
    pub fn prepare(markers: MarkerSources<'a>) -> Self {
        Self {
            callback: PreparedSsrHtml::prepare(markers.callback),
            disabled: PreparedSsrHtml::prepare(markers.disabled),
            failure: PreparedSsrHtml::prepare(markers.failure),
            private: PreparedSsrHtml::prepare(markers.private),
        }
    }

    /// Keep startup-warmed marker bytes and computed tags in the server-owned release.
    pub fn into_owned(self) -> PreparedSsrMarkers<'static> {
        PreparedSsrMarkers {
            callback: self.callback.into_owned(),
            disabled: self.disabled.into_owned(),
            failure: self.failure.into_owned(),
            private: self.private.into_owned(),
        }
    }
}

/// Only the document runtime can classify a completed rendering.
#[derive(Debug)]
pub enum BrowserRuntimeReply<'a> {
    Snapshot(&'a PreparedSsrHtml<'a>),
    NotFoundSnapshot(&'a PreparedSsrHtml<'a>),
    UnknownRoute,
    Callback,
    Private,
    Disabled,
    Unavailable,
    CanonicalRedirect(&'a str),
}

/// The navigation deadline does not cancel a continuing renderer/cache fill.
pub type BrowserDocumentRace<'a> = NavigationResult<BrowserRuntimeReply<'a>>;

/// The HTTP adapter supplies the method and pre-parsed conditional fields.
#[derive(Clone, Copy, Debug)]
pub struct BrowserSsrRequest<'a> {
    pub method: &'a str,
    pub freshness: Freshness<'a>,
    pub accept: Option<&'a str>,
}

/// Browser cache and robots policy are not writable by renderer IPC output.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BrowserSsrHeaders {
    pub cache: CacheHeaders,
    pub vary: &'static str,
    pub robots: Option<&'static str>,
    pub retry_after_seconds: Option<u8>,
}

impl BrowserSsrHeaders {
    /// Preserve no-store on every browser path, including forwarded failures.
    fn document(private: bool, retry_after_seconds: Option<u8>, vary: &'static str) -> Self {
        Self {
            cache: CachePolicy::Live.headers(),
            vary,
            robots: private.then_some(PRIVATE_ROBOTS),
            retry_after_seconds,
        }
    }
}

/// Final browser response before the already-mounted output compression.
#[derive(Debug, Eq, PartialEq)]
pub struct BrowserSsrResponse<'a> {
    pub status: u16,
    pub headers: BrowserSsrHeaders,
    pub content_type: Option<&'static str>,
    pub content_length: Option<usize>,
    pub etag: Option<&'a str>,
    pub location: Option<String>,
    pub body: Option<Cow<'a, [u8]>>,
}

/// Forward a safe reason to the outer error handler without error payloads.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BrowserSsrFailure {
    RuntimeRejected,
    InvalidCanonicalRedirect,
}

#[derive(Debug, Eq, PartialEq)]
pub enum BrowserSsrOutcome<'a> {
    Send(BrowserSsrResponse<'a>),
    Forward {
        failure: BrowserSsrFailure,
        headers: BrowserSsrHeaders,
    },
}

/// Match the browser's distinct timeout, unavailable, private and render results.
pub fn plan_browser_document<'a>(
    request: BrowserSsrRequest<'_>,
    settled: BrowserDocumentRace<'a>,
    markers: &'a PreparedSsrMarkers<'a>,
) -> BrowserSsrOutcome<'a> {
    let (status, html, private, retry_after) = match settled {
        BrowserDocumentRace::Deadline => (200, &markers.failure, true, None),
        BrowserDocumentRace::Rejected => {
            return forward(BrowserSsrFailure::RuntimeRejected);
        }
        BrowserDocumentRace::Ready(reply) => match reply {
            BrowserRuntimeReply::Snapshot(html) => (200, html, false, None),
            BrowserRuntimeReply::NotFoundSnapshot(html) => (404, html, true, None),
            BrowserRuntimeReply::UnknownRoute => (404, &markers.private, true, None),
            BrowserRuntimeReply::Callback => (200, &markers.callback, true, None),
            BrowserRuntimeReply::Private => (200, &markers.private, true, None),
            BrowserRuntimeReply::Disabled => (200, &markers.disabled, true, None),
            BrowserRuntimeReply::Unavailable => {
                (503, &markers.failure, true, Some(RETRY_AFTER_SECONDS))
            }
            BrowserRuntimeReply::CanonicalRedirect(location) => {
                return redirect(request, location);
            }
        },
    };
    let plan = plan_buffered(
        BufferedResponse {
            method: request.method,
            status,
            freshness: request.freshness,
            body: Some(html.html.as_bytes()),
            entity: ResponseEntity {
                etag: Some(html.tag.as_ref()),
                last_modified_ms: None,
            },
            transfer_encoding_present: false,
            generate_strong_etag: false,
        },
        legacy_entity_tag_digest,
    );
    BrowserSsrOutcome::Send(BrowserSsrResponse {
        status: plan.status,
        headers: BrowserSsrHeaders::document(private, retry_after, "Host"),
        content_type: (!plan.strip_content_type).then_some(HTML),
        content_length: match plan.content_length {
            ContentLengthPlan::Set(length) => Some(length),
            ContentLengthPlan::Remove | ContentLengthPlan::Preserve => None,
        },
        etag: Some(html.tag.as_ref()),
        location: None,
        body: plan.body.map(Cow::Borrowed),
    })
}

/// Keep the browser's initial cache policy when a terminal handler threw.
fn forward(failure: BrowserSsrFailure) -> BrowserSsrOutcome<'static> {
    BrowserSsrOutcome::Forward {
        failure,
        headers: BrowserSsrHeaders::document(false, None, "Host"),
    }
}

/// Redirect only to a canonical local path or the fixed public Ferry origin.
fn redirect<'a>(request: BrowserSsrRequest<'_>, target: &str) -> BrowserSsrOutcome<'a> {
    let path = target.strip_prefix("https://ferry.fyi").unwrap_or(target);
    // the caller's validated classifier never returns an arbitrary origin
    if !path.starts_with('/')
        || path.starts_with("//")
        || path
            .bytes()
            .any(|byte| byte == b'\\' || byte.is_ascii_control())
    {
        return forward(BrowserSsrFailure::InvalidCanonicalRedirect);
    }
    let reply = permanent_redirect_representation(request.method, request.accept, target);
    BrowserSsrOutcome::Send(BrowserSsrResponse {
        status: 301,
        headers: BrowserSsrHeaders::document(true, None, "Host, Accept"),
        content_type: reply.content_type,
        content_length: Some(reply.content_length),
        etag: None,
        location: Some(reply.location),
        body: reply.body.map(Cow::Owned),
    })
}

/// The shared Express permanent redirect representation after target admission.
pub(super) struct PermanentRedirectRepresentation {
    pub location: String,
    pub content_type: Option<&'static str>,
    pub content_length: usize,
    pub body: Option<Vec<u8>>,
}

/// Render a previously admitted target without reapplying a route's header policy.
pub(super) fn permanent_redirect_representation(
    method: &str,
    accept: Option<&str>,
    target: &str,
) -> PermanentRedirectRepresentation {
    let location = encode_location(target);
    let (content_type, representation) = match negotiate(accept) {
        Some(Offer::Plain) => {
            let mut text = String::from("Moved Permanently. Redirecting to ");
            text.push_str(&location);
            (Some("text/plain; charset=utf-8"), text)
        }
        Some(Offer::Html) => {
            let mut markup = String::with_capacity(112 + location.len());
            markup.push_str("<!DOCTYPE html><head><title>Moved Permanently</title></head><body><p>Moved Permanently. Redirecting to ");
            push_escaped_html(&mut markup, &location);
            markup.push_str("</p></body>");
            (Some(HTML), markup)
        }
        None => (None, String::new()),
    };
    PermanentRedirectRepresentation {
        location,
        content_type,
        content_length: representation.len(),
        body: (method != "HEAD").then(|| representation.into_bytes()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Use distinct fixture bodies so unexpected mode changes cannot be hidden.
    fn markers() -> PreparedSsrMarkers<'static> {
        PreparedSsrMarkers::prepare(MarkerSources {
            callback: "inert callback",
            disabled: "inert disabled",
            failure: "inert failure",
            private: "inert private",
        })
    }

    /// Verify one body is borrowed from prepared content for both failure paths.
    #[test]
    fn navigation_timeout_is_not_runtime_unavailability() {
        let markers = markers();
        let request = BrowserSsrRequest {
            method: "GET",
            freshness: Freshness::default(),
            accept: None,
        };
        let BrowserSsrOutcome::Send(timeout) =
            plan_browser_document(request, BrowserDocumentRace::Deadline, &markers)
        else {
            panic!("timeout must produce the existing recoverable page");
        };
        let BrowserSsrOutcome::Send(unavailable) = plan_browser_document(
            request,
            BrowserDocumentRace::Ready(BrowserRuntimeReply::Unavailable),
            &markers,
        ) else {
            panic!("runtime failure must produce the existing retry page");
        };
        assert_eq!(timeout.status, 200);
        assert_eq!(unavailable.status, 503);
        assert_eq!(timeout.headers.retry_after_seconds, None);
        assert_eq!(unavailable.headers.retry_after_seconds, Some(30));
        assert_eq!(timeout.etag, unavailable.etag);
        assert!(
            matches!(timeout.body, Some(Cow::Borrowed(source)) if core::ptr::eq(source, markers.failure.html.as_bytes()))
        );
        assert_eq!(timeout.body, unavailable.body);
    }

    /// Invalid destinations must never become bare Location response values.
    #[test]
    fn protects_the_canonical_redirect_boundary() {
        let markers = markers();
        let request = BrowserSsrRequest {
            method: "GET",
            freshness: Freshness::default(),
            accept: None,
        };
        let response = plan_browser_document(
            request,
            BrowserDocumentRace::Ready(BrowserRuntimeReply::CanonicalRedirect(
                "https://fixture.invalid/about",
            )),
            &markers,
        );
        assert!(matches!(
            response,
            BrowserSsrOutcome::Forward {
                failure: BrowserSsrFailure::InvalidCanonicalRedirect,
                ..
            }
        ));
    }
}
