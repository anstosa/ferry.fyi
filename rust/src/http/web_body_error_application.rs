//! Retain production outer errors until the transport can finish them.

use crate::api::ad_report_surface::{AdReportPrivateHeaders, AdReportRateLimitResult};

use super::{
    body_policy::BodyProfile,
    buffered_response_writer::{
        BufferedHeaderName as Name, BufferedHeaderValue as Value, BufferedResponseSink,
    },
    framed_request_body::{BodyOutputReadiness, DrainedBodyOutput, RequestBodyFailure},
    freshness::HttpIngressResponseContext,
    ingress_body_error::{EarlyBodyError, plan_early_body_error},
    ingress_dispatch::{BoundIngress, IngressBody, IngressMount},
    probe_web_ingress::{WebBodyFailure, WebBodyFailureKind, WebBodyPreparation},
};

/// Write once, retain an undelivered result, or return only the request on loss.
pub enum WebBodyOutput<'request> {
    Written,
    AwaitDrain(WebBodyErrorResponse<'request>),
    TransportUnowned {
        ingress: Box<BoundIngress<'request>>,
        context: HttpIngressResponseContext<'request>,
    },
}

/// Keep unselected metadata failures with their original owners.
#[expect(
    clippy::large_enum_variant,
    reason = "the normal web handoff keeps its bounded reader without another heap allocation"
)]
pub enum WebBodyPreparationWire<'request, D> {
    Terminal(WebBodyErrorResponse<'request>),
    Handoff(WebBodyPreparation<'request, D>),
}

/// Keep connection framing and unsupported responders outside the HTML sender.
pub enum WebBodyFailureWire<'request> {
    Terminal(WebBodyErrorResponse<'request>),
    Handoff(WebBodyFailure<'request>),
}

#[derive(Clone, Copy)]
struct ErrorDocument {
    status: u16,
    body: &'static [u8],
}

// build exactly the fixed finalhandler document without accepting diagnostic text
macro_rules! document {
    ($message:literal) => {
        concat!(
            "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n",
            "<title>Error</title>\n</head>\n<body>\n<pre>",
            $message,
            "</pre>\n</body>\n</html>\n",
        )
        .as_bytes()
    };
}

/// A selected, non-replayable production final response with its original request.
pub struct WebBodyErrorResponse<'request> {
    ingress: Box<BoundIngress<'request>>,
    context: HttpIngressResponseContext<'request>,
    document: ErrorDocument,
}

impl<'request> WebBodyErrorResponse<'request> {
    /// Observe the request whose original parser failed.
    pub fn ingress(&self) -> &BoundIngress<'request> {
        &self.ingress
    }

    /// Observe the retained context without renegotiating the final handler.
    pub const fn context(&self) -> HttpIngressResponseContext<'request> {
        self.context
    }

    /// Observe the normalized status while the transport completes the request.
    pub const fn status(&self) -> u16 {
        self.document.status
    }

    /// Consume the eligible plan only after the transport reports a drained request.
    pub fn write<S: BufferedResponseSink>(
        self,
        readiness: BodyOutputReadiness,
        sink: &mut S,
    ) -> Result<WebBodyOutput<'request>, S::Error> {
        match readiness {
            BodyOutputReadiness::DrainRequired | BodyOutputReadiness::WritableBeforeDrain => {
                Ok(WebBodyOutput::AwaitDrain(self))
            }
            BodyOutputReadiness::TransportUnowned => Ok(WebBodyOutput::TransportUnowned {
                ingress: self.ingress,
                context: self.context,
            }),
            BodyOutputReadiness::Drained => {
                self.write_drained(sink)?;
                Ok(WebBodyOutput::Written)
            }
        }
    }

    /// Apply the fixed final response without replacing unrelated earlier headers.
    fn write_drained<S: BufferedResponseSink>(&self, sink: &mut S) -> Result<(), S::Error> {
        write_outer_document(&self.ingress, self.document, |_| Ok(()), sink)
    }
}

/// retain one production ad-report error with its originally selected head
pub(super) struct ReportDefaultError<'head, 'request> {
    ingress: &'head BoundIngress<'request>,
    document: ErrorDocument,
}

impl ReportDefaultError<'_, '_> {
    /// write only with a drained transport and the headers installed at the failing stage
    pub(super) fn write<S: BufferedResponseSink>(
        self,
        _drained: DrainedBodyOutput,
        handler: Option<(AdReportPrivateHeaders, &AdReportRateLimitResult)>,
        sink: &mut S,
    ) -> Result<(), S::Error> {
        write_outer_document(
            self.ingress,
            self.document,
            |sink| {
                // parser failures retain the general referrer policy with no report or rate fields
                let Some((private, rate)) = handler else {
                    return sink.set(
                        Name::ReferrerPolicy,
                        Value::Text("strict-origin-when-cross-origin"),
                    );
                };
                // a handler failure leaves its installed fields except those finalhandler replaces
                for (name, value) in [
                    (Name::CacheControl, private.cache_control),
                    (Name::CdnCacheControl, private.cdn_cache_control),
                    (Name::SurrogateControl, private.surrogate_control),
                    (Name::ReferrerPolicy, private.referrer_policy),
                    (Name::XRobotsTag, private.x_robots_tag),
                ] {
                    sink.set(name, Value::Text(value))?;
                }
                sink.append(Name::RateLimit, Value::Text(&rate.rate_limit))?;
                sink.append(Name::RateLimitPolicy, Value::Text(&rate.rate_limit_policy))?;
                // keep the limiter's retry delay if it actually installed one
                if let Some(delay) = rate.retry_after_seconds {
                    sink.set(Name::RetryAfter, Value::Seconds(delay))?;
                }
                Ok(())
            },
            sink,
        )
    }
}

/// seal the existing private report post without adopting other mounts or diagnostics
pub(super) fn select_report_default_error<'head, 'request>(
    ingress: &'head BoundIngress<'request>,
    status: u16,
) -> Option<ReportDefaultError<'head, 'request>> {
    let head = ingress.request();
    let selection = ingress.selection();
    // leave development diagnostics and non-report owners with the original boundary
    if !head.production
        || head.method != "POST"
        || selection.mount != IngressMount::AdReport
        || selection.body != IngressBody::AdReportJson
    {
        return None;
    }
    document_for_status(status).map(|document| ReportDefaultError { ingress, document })
}

/// reuse one fixed finalhandler response writer without leaking error objects
fn write_outer_document<S: BufferedResponseSink>(
    ingress: &BoundIngress<'_>,
    document: ErrorDocument,
    apply_previous: impl FnOnce(&mut S) -> Result<(), S::Error>,
    sink: &mut S,
) -> Result<(), S::Error> {
    let selection = ingress.selection();
    let cache = selection.cache.headers();
    sink.status(document.status)?;
    // retain existing early policy without inventing cache headers for route-owned paths
    for (name, value) in [
        (Name::CacheControl, cache.cache_control),
        (Name::CdnCacheControl, cache.cdn_cache_control),
        (Name::SurrogateControl, cache.surrogate_control),
        (
            Name::StrictTransportSecurity,
            selection.strict_transport_security,
        ),
    ] {
        // an absent early field leaves the existing transport state untouched
        if let Some(value) = value {
            sink.set(name, Value::Text(value))?;
        }
    }
    apply_previous(sink)?;
    write_error_entity(ingress.request().method, document, None, sink)
}

/// Apply the production sender's fixed document and explicitly supplied error range.
fn write_error_entity<S: BufferedResponseSink>(
    method: &str,
    document: ErrorDocument,
    content_range: Option<&str>,
    sink: &mut S,
) -> Result<(), S::Error> {
    // finalhandler removes stale content headers and sets its own representation
    for name in [
        Name::ContentEncoding,
        Name::ContentLanguage,
        Name::ContentRange,
    ] {
        sink.remove(name)?;
    }
    // finalhandler reapplies error-provided response headers after clearing stale ones
    if let Some(range) = content_range {
        sink.set(Name::ContentRange, Value::Text(range))?;
    }
    sink.set(
        Name::ContentSecurityPolicy,
        Value::Text("default-src 'none'"),
    )?;
    sink.set(Name::XContentTypeOptions, Value::Text("nosniff"))?;
    sink.set(Name::ContentType, Value::Text("text/html; charset=utf-8"))?;
    sink.set(Name::ContentLength, Value::Length(document.body.len()))?;
    sink.end((method != "HEAD").then_some(document.body))
}

/// Finish only the two sender errors that come with installed file metadata.
pub(super) fn write_asset_error_entity<S: BufferedResponseSink>(
    method: &str,
    status: u16,
    content_range: Option<&str>,
    sink: &mut S,
) -> Result<(), S::Error> {
    let body = match status {
        412 => document!("Precondition Failed"),
        416 => document!("Range Not Satisfiable"),
        _ => unreachable!("unknown typed static sender error"),
    };
    write_error_entity(method, ErrorDocument { status, body }, content_range, sink)
}

/// Write a sanitized final document for a failed configured policy operation.
pub(super) fn write_policy_error_entity<S: BufferedResponseSink>(
    method: &str,
    sink: &mut S,
) -> Result<(), S::Error> {
    write_error_entity(
        method,
        document_for_status(500).expect("fixed internal error document"),
        None,
        sink,
    )
}

/// Select only completed, public production web parser states with pinned bodies.
fn selected_document(ingress: &BoundIngress<'_>, error: EarlyBodyError) -> Option<ErrorDocument> {
    // development diagnostics and every non-web owner stay outside this sender
    if !ingress.request().production
        || ingress.selection().mount != IngressMount::WebStaticFallback
        || ingress.selection().body != IngressBody::Verified(BodyProfile::CommonJson)
    {
        return None;
    }
    let EarlyBodyError::OuterDefault { status } = error else {
        return None;
    };
    // the web parser cannot manufacture a not-found result
    if status == 404 {
        return None;
    }
    document_for_status(status)
}

/// use only fixed production html labels and never reflect a request or error string
fn document_for_status(status: u16) -> Option<ErrorDocument> {
    let body = match status {
        400 => document!("Bad Request"),
        404 => document!("Not Found"),
        413 => document!("Payload Too Large"),
        415 => document!("Unsupported Media Type"),
        500 => document!("Internal Server Error"),
        _ => return None,
    };
    Some(ErrorDocument { status, body })
}

/// Normalize decoder failures but never turn an incomplete frame into HTML.
fn decoded_document(
    ingress: &BoundIngress<'_>,
    failure: RequestBodyFailure,
) -> Option<ErrorDocument> {
    let RequestBodyFailure::Decode(failure) = failure else {
        return None;
    };
    let request = ingress.request();
    selected_document(
        ingress,
        plan_early_body_error(request.method, request.target, failure),
    )
}

/// Build the known outer response only from the originally selected body preparation.
pub fn finalize_web_body_preparation<'request, D>(
    preparation: WebBodyPreparation<'request, D>,
) -> WebBodyPreparationWire<'request, D> {
    // inspect without consuming so all unselected states retain exact custody
    let document = match &preparation {
        WebBodyPreparation::Refused {
            ingress, refusal, ..
        } => selected_document(ingress, *refusal),
        WebBodyPreparation::ReaderFailed {
            ingress, failure, ..
        } => decoded_document(ingress, *failure),
        _ => None,
    };
    let Some(document) = document else {
        return WebBodyPreparationWire::Handoff(preparation);
    };
    // only the two admitted metadata/decoder branches can have an exact document
    match preparation {
        WebBodyPreparation::Refused {
            ingress, context, ..
        }
        | WebBodyPreparation::ReaderFailed {
            ingress, context, ..
        } => WebBodyPreparationWire::Terminal(WebBodyErrorResponse {
            ingress: Box::new(ingress),
            context,
            document,
        }),
        other => WebBodyPreparationWire::Handoff(other),
    }
}

/// Build the known outer response only after an actual parser or decoded-body failure.
pub fn finalize_web_body_failure(failure: WebBodyFailure<'_>) -> WebBodyFailureWire<'_> {
    let document = match failure.failure {
        WebBodyFailureKind::Reader(reader) => decoded_document(&failure.ingress, reader),
        WebBodyFailureKind::Parser(error) => selected_document(&failure.ingress, error),
    };
    let Some(document) = document else {
        return WebBodyFailureWire::Handoff(failure);
    };
    WebBodyFailureWire::Terminal(WebBodyErrorResponse {
        ingress: failure.ingress,
        context: failure.context,
        document,
    })
}

#[cfg(test)]
#[path = "web_body_error_application_tests.rs"]
mod tests;
