//! Deliver the already selected published asset without looking up the file again.

use super::{
    buffered_response_writer::{
        BufferedHeaderName as Name, BufferedHeaderValue as Value, BufferedResponseSink,
    },
    cache::CacheHeaders,
    static_asset::FileRead,
    static_asset_lookup::{AssetLookup, DirectoryRedirect},
    static_file_response::{StaticContentRange, StaticFileDelivery, StaticFileHeaders},
    web_body_error_application::write_asset_error_entity,
};

/// Transfer the selected store-owned source and exact read window to the held transport.
pub trait StaticAssetSink<F>: BufferedResponseSink {
    /// End once using the supplied source's selected window, not a new path lookup.
    fn end_file(&mut self, source: F, read: FileRead) -> Result<(), Self::Error>;
}

/// Keep inconsistent file custody separate from a sink-owned output error.
#[derive(Debug, Eq, PartialEq)]
pub enum StaticAssetOutputError<E> {
    InconsistentCustody,
    Sink(E),
}

/// Retain already selected global cache and HSTS before the selected static sender.
pub(super) fn outer_headers<S: BufferedResponseSink>(
    cache: CacheHeaders,
    hsts: Option<&str>,
    sink: &mut S,
) -> Result<(), S::Error> {
    // optional fields preserve earlier middleware ownership
    for (name, value) in [
        (Name::CacheControl, cache.cache_control),
        (Name::CdnCacheControl, cache.cdn_cache_control),
        (Name::SurrogateControl, cache.surrogate_control),
        (Name::StrictTransportSecurity, hsts),
    ] {
        // only present outer fields are written
        if let Some(value) = value {
            sink.set(name, Value::Text(value))?;
        }
    }
    Ok(())
}

/// Apply the existing serve-static directory response to the shared output sink.
fn write_directory<S: BufferedResponseSink>(
    response: DirectoryRedirect,
    cache: CacheHeaders,
    hsts: Option<&str>,
    sink: &mut S,
) -> Result<(), S::Error> {
    sink.status(DirectoryRedirect::STATUS)?;
    outer_headers(cache, hsts, sink)?;
    sink.set(Name::Location, Value::Text(&response.location))?;
    sink.set(
        Name::ContentSecurityPolicy,
        Value::Text(DirectoryRedirect::CONTENT_SECURITY_POLICY),
    )?;
    sink.set(
        Name::XContentTypeOptions,
        Value::Text(DirectoryRedirect::CONTENT_TYPE_OPTIONS),
    )?;
    sink.set(
        Name::ContentType,
        Value::Text(DirectoryRedirect::CONTENT_TYPE),
    )?;
    sink.set(Name::ContentLength, Value::Length(response.content_length))?;
    sink.end(response.body.as_deref().map(str::as_bytes))
}

/// Format a selected normal range only when the file sender actually emits one.
fn content_range(range: StaticContentRange) -> String {
    match range {
        StaticContentRange::Partial { span, full_length } => {
            format!(
                "bytes {}-{}/{full_length}",
                span.start(),
                span.end_inclusive()
            )
        }
        StaticContentRange::Unsatisfied { full_length } => format!("bytes */{full_length}"),
    }
}

/// Apply the selected file metadata without reading or copying the representation.
fn write_file_headers<S: BufferedResponseSink>(
    status: u16,
    headers: &StaticFileHeaders,
    outer_cache: CacheHeaders,
    hsts: Option<&str>,
    sink: &mut S,
) -> Result<(), S::Error> {
    sink.status(status)?;
    outer_headers(
        CacheHeaders {
            cache_control: Some(headers.cache.cache_control),
            cdn_cache_control: headers
                .cache
                .cdn_cache_control
                .or(outer_cache.cdn_cache_control),
            surrogate_control: headers
                .cache
                .surrogate_control
                .or(outer_cache.surrogate_control),
        },
        hsts,
        sink,
    )?;
    sink.set(Name::Etag, Value::Text(&headers.etag))?;
    sink.set(Name::LastModified, Value::Text(&headers.last_modified))?;
    sink.set(Name::AcceptRanges, Value::Text(headers.accept_ranges))?;
    // preserve the selected file callback's host variance
    if let Some(vary) = headers.cache.vary {
        sink.vary(vary)?;
    }
    // serve-static has its own exact not-modified entity removal list
    if status == 304 {
        for name in [
            Name::ContentEncoding,
            Name::ContentLanguage,
            Name::ContentLength,
            Name::ContentRange,
            Name::ContentType,
        ] {
            sink.remove(name)?;
        }
        return Ok(());
    }
    // the successful file sender supplies these only when selected
    if let Some(value) = headers.content_type {
        sink.set(Name::ContentType, Value::Text(value))?;
    }
    if let Some(length) = headers.content_length {
        sink.set(Name::ContentLength, Value::FileLength(length))?;
    }
    if let Some(range) = headers.content_range {
        sink.set(Name::ContentRange, Value::Text(&content_range(range)))?;
    }
    Ok(())
}

impl<F, E> AssetLookup<F, E> {
    /// Finish a forwarded sender error with its original validators and fixed HTML.
    pub(super) fn write_forward<S: StaticAssetSink<F>>(
        &self,
        method: &str,
        cache: CacheHeaders,
        hsts: Option<&str>,
        sink: &mut S,
    ) -> Result<bool, StaticAssetOutputError<S::Error>> {
        let Self::File {
            delivery:
                StaticFileDelivery::Forward {
                    status,
                    content_range: range,
                    headers,
                },
            source,
        } = self
        else {
            return Ok(false);
        };
        // forwarded errors must not retain a source
        if source.is_some() {
            return Err(StaticAssetOutputError::InconsistentCustody);
        }
        write_file_headers(*status, headers, cache, hsts, sink)
            .map_err(StaticAssetOutputError::Sink)?;
        let range = range.map(content_range);
        write_asset_error_entity(method, *status, range.as_deref(), sink)
            .map_err(StaticAssetOutputError::Sink)?;
        Ok(true)
    }

    /// Deliver a selected asset (None) or return the original pending ownership (Some).
    pub fn write<S: StaticAssetSink<F>>(
        self,
        cache: CacheHeaders,
        hsts: Option<&str>,
        sink: &mut S,
    ) -> Result<Option<Self>, StaticAssetOutputError<S::Error>> {
        use StaticAssetOutputError as Error;
        match self {
            Self::Continue | Self::Failed(_) => Ok(Some(self)),
            Self::Directory(response) => {
                write_directory(response, cache, hsts, sink).map_err(Error::Sink)?;
                Ok(None)
            }
            Self::File { delivery, source } => match delivery {
                StaticFileDelivery::Continue | StaticFileDelivery::Forward { .. } => {
                    Ok(Some(Self::File { delivery, source }))
                }
                StaticFileDelivery::Send {
                    status,
                    headers,
                    read,
                } => {
                    // source custody must agree with the existing selected read before output
                    if source.is_some() != read.is_some() {
                        return Err(Error::InconsistentCustody);
                    }
                    write_file_headers(status, &headers, cache, hsts, sink).map_err(Error::Sink)?;
                    match (source, read) {
                        (Some(source), Some(window)) => sink.end_file(source, window),
                        (None, None) => sink.end(None),
                        _ => return Err(Error::InconsistentCustody),
                    }
                    .map_err(Error::Sink)?;
                    Ok(None)
                }
            },
        }
    }
}

#[cfg(test)]
#[path = "static_asset_output_tests.rs"]
mod tests;
