//! Apply existing finalized response plans to a typed, held HTTP output sink.

use super::{
    buffered_response::{BufferedPlan, ContentLengthPlan},
    cache::CacheHeaders,
    rate_limit::Draft8Headers,
};

/// Only reviewed response fields can reach the output adapter through this writer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BufferedHeaderName {
    CacheControl,
    CdnCacheControl,
    SurrogateControl,
    AccessControlAllowOrigin,
    AccessControlAllowMethods,
    AccessControlAllowHeaders,
    StrictTransportSecurity,
    Location,
    Allow,
    ContentSecurityPolicy,
    ContentSecurityPolicyReportOnly,
    PermissionsPolicy,
    ReferrerPolicy,
    XFrameOptions,
    RateLimit,
    RateLimitPolicy,
    RetryAfter,
    WwwAuthenticate,
    XRobotsTag,
    XContentTypeOptions,
    AcceptRanges,
    LastModified,
    ContentRange,
    ContentEncoding,
    ContentLanguage,
    ContentDisposition,
    ContentType,
    ContentLength,
    TransferEncoding,
    Etag,
}

/// Keep numeric lengths and retry delays typed until physical header formatting.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BufferedHeaderValue<'a> {
    Text(&'a str),
    Length(usize),
    FileLength(u64),
    Seconds(u64),
}

/// Typed route-specific header action; no raw serialized header text is introduced here.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BufferedHeaderOperation<'a> {
    Set(BufferedHeaderName, BufferedHeaderValue<'a>),
    Append(BufferedHeaderName, BufferedHeaderValue<'a>),
}

/// A transport-owned sink keeps physical header validation and transmission outside this graph.
pub trait BufferedResponseSink {
    type Error;

    /// Select the final status without sending bytes yet.
    fn status(&mut self, status: u16) -> Result<(), Self::Error>;
    /// Stage or replace one field without sending headers or body.
    fn set(
        &mut self,
        name: BufferedHeaderName,
        value: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error>;
    /// Append one ordered rate-limit header value to any prior occurrence.
    fn append(
        &mut self,
        name: BufferedHeaderName,
        value: BufferedHeaderValue<'_>,
    ) -> Result<(), Self::Error>;
    /// Append the existing Vary tokens with the transport's deduplicating field owner.
    fn vary(&mut self, tokens: &str) -> Result<(), Self::Error>;
    /// Remove an existing field according to the buffered sender's final status plan.
    fn remove(&mut self, name: BufferedHeaderName) -> Result<(), Self::Error>;
    /// End once with the exact selected representation or no body.
    fn end(&mut self, body: Option<&[u8]>) -> Result<(), Self::Error>;
}

/// Route and outer metadata in their actual installed precedence before final buffering.
pub struct BufferedResponseHeaders<'a> {
    pub cache: CacheHeaders,
    pub allow_origin: Option<&'a str>,
    pub strict_transport_security: Option<&'a str>,
    pub vary_append: &'a [&'a str],
    /// Actual ordered outer and nested limiter results; each is appended once.
    pub rate: &'a [&'a Draft8Headers],
    pub nested_rate: &'a [Draft8Headers],
    pub retry_after: Option<u64>,
    pub www_authenticate: Option<&'a str>,
    pub robots: Option<&'a str>,
    pub content_disposition: Option<&'a str>,
    pub content_type: Option<&'a str>,
    pub x_content_type_options: Option<&'a str>,
    /// Optional exact route-owned fields without allocation or placeholder values.
    pub additional: &'a [Option<BufferedHeaderOperation<'a>>],
}

/// Emit the existing final plan without reserializing, rehashing or copying its body.
pub fn write_buffered_response<S: BufferedResponseSink>(
    sink: &mut S,
    headers: BufferedResponseHeaders<'_>,
    plan: BufferedPlan<'_, '_>,
) -> Result<(), S::Error> {
    use BufferedHeaderName as Name;
    use BufferedHeaderValue as Value;
    sink.status(plan.status)?;
    // preserve absent route metadata rather than clearing previously installed policy fields
    for (name, value) in [
        (Name::CacheControl, headers.cache.cache_control),
        (Name::CdnCacheControl, headers.cache.cdn_cache_control),
        (Name::SurrogateControl, headers.cache.surrogate_control),
        (Name::AccessControlAllowOrigin, headers.allow_origin),
        (
            Name::StrictTransportSecurity,
            headers.strict_transport_security,
        ),
        (Name::WwwAuthenticate, headers.www_authenticate),
        (Name::XRobotsTag, headers.robots),
        (Name::XContentTypeOptions, headers.x_content_type_options),
        (Name::ContentDisposition, headers.content_disposition),
        (Name::ContentType, headers.content_type),
        (Name::Etag, plan.etag.as_deref()),
    ] {
        // only present values are set by their retained policy owner
        if let Some(value) = value {
            sink.set(name, Value::Text(value))?;
        }
    }
    // each reviewed route-specific field retains its set or append ownership
    for operation in headers.additional.iter().flatten() {
        match *operation {
            BufferedHeaderOperation::Set(name, value) => sink.set(name, value)?,
            BufferedHeaderOperation::Append(name, value) => sink.append(name, value)?,
        }
    }
    // each earlier middleware's Vary declaration appends rather than replacing prior tokens
    for tokens in headers.vary_append {
        sink.vary(tokens)?;
    }
    // draft-8 rate fields append in observation order; Retry-After replaces only when blocked
    for rate in headers
        .rate
        .iter()
        .copied()
        .chain(headers.nested_rate.iter())
    {
        sink.append(Name::RateLimit, Value::Text(&rate.rate_limit))?;
        sink.append(Name::RateLimitPolicy, Value::Text(&rate.policy))?;
        // successful limit accounting does not remove an earlier blocking delay
        if let Some(seconds) = rate.retry_after {
            sink.set(Name::RetryAfter, Value::Seconds(seconds))?;
        }
    }
    // a route-owned retry delay is applied after the installed quota headers
    if let Some(seconds) = headers.retry_after {
        sink.set(Name::RetryAfter, Value::Seconds(seconds))?;
    }
    // the final buffered sender owns length and entity header removal
    match plan.content_length {
        ContentLengthPlan::Preserve => {}
        ContentLengthPlan::Set(length) => sink.set(Name::ContentLength, Value::Length(length))?,
        ContentLengthPlan::Remove => sink.remove(Name::ContentLength)?,
    }
    // 204/304 remove the content type regardless of route metadata
    if plan.strip_content_type {
        sink.remove(Name::ContentType)?;
    }
    // 204/205/304 remove the transfer coding according to the existing plan
    if plan.strip_transfer_encoding {
        sink.remove(Name::TransferEncoding)?;
    }
    sink.end(plan.body)
}

#[cfg(test)]
#[path = "buffered_response_writer_tests.rs"]
pub(crate) mod tests;
