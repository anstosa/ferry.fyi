//! Exercise the actual Rust file planner on inert Node differential inputs.

#![forbid(unsafe_code)]

pub mod freshness;
pub mod static_asset;
pub mod static_file_response;
pub mod static_range;

use freshness::Freshness;
use static_asset::{StaticAssetRequest, StaticConditions};
#[cfg(test)]
use static_file_response::StaticFileMetadataError;
use static_file_response::{
    PublishedFile, StaticContentRange, StaticFileDelivery, plan_published_file,
};
use std::io::{self, BufRead, BufWriter, Write};

/// Recognize the oracle's absent-header marker without interpreting header text.
fn optional(value: &str) -> Option<&str> {
    (value != "-").then_some(value)
}

/// Format the transport writer's exact range field.
fn range_header(range: Option<StaticContentRange>) -> String {
    match range {
        None => "-".to_owned(),
        Some(StaticContentRange::Partial { span, full_length }) => {
            format!(
                "bytes {}-{}/{full_length}",
                span.start(),
                span.end_inclusive()
            )
        }
        Some(StaticContentRange::Unsatisfied { full_length }) => format!("bytes */{full_length}"),
    }
}

/// Use the same public data path for every observed file, not fixture expected output.
fn observe(line: &str) -> String {
    let fields: Vec<_> = line.split('\t').collect();
    let &[
        id,
        relative_path,
        method,
        size,
        time,
        if_match,
        unmodified,
        none,
        modified,
        range,
        if_range,
        cache_control,
    ] = fields.as_slice()
    else {
        panic!("unexpected static input shape");
    };
    let request = StaticAssetRequest {
        method,
        range: optional(range),
        if_range: optional(if_range),
        if_range_date_ms: if_range.parse().ok(),
        conditions: StaticConditions {
            if_match: optional(if_match),
            if_unmodified_since_ms: unmodified.parse().ok(),
            freshness: Freshness {
                if_none_match: optional(none),
                if_modified_since_ms: modified.parse().ok(),
                cache_control: optional(cache_control),
            },
        },
    };
    let file = PublishedFile {
        relative_path,
        byte_count: size.parse().expect("fixture size"),
        modified_ms: time.parse().expect("fixture timestamp"),
    };
    match plan_published_file(file, request).expect("valid fixture metadata") {
        StaticFileDelivery::Continue => format!("{id}\tcontinue"),
        StaticFileDelivery::Forward {
            status,
            content_range,
            ..
        } => format!("{id}\tforward\t{status}\t{}", range_header(content_range)),
        StaticFileDelivery::Send {
            status,
            headers,
            read,
        } => [
            id.to_owned(),
            status.to_string(),
            headers.etag,
            headers.last_modified,
            headers.accept_ranges.to_owned(),
            headers.cache.cache_control.to_owned(),
            headers.cache.cdn_cache_control.unwrap_or("-").to_owned(),
            headers.cache.surrogate_control.unwrap_or("-").to_owned(),
            headers.cache.vary.unwrap_or("-").to_owned(),
            headers.content_type.unwrap_or("-").to_owned(),
            headers
                .content_length
                .map_or_else(|| "-".to_owned(), |v| v.to_string()),
            range_header(headers.content_range),
            read.map_or_else(
                || "-".to_owned(),
                |window| format!("{}:{}", window.offset, window.count),
            ),
        ]
        .join("\t"),
    }
}

/// Emit one result per input and never open any representation file.
fn main() -> io::Result<()> {
    let mut output = BufWriter::new(io::stdout().lock());
    // read only the Node-generated fixture inputs on stdin
    for line in io::stdin().lock().lines() {
        writeln!(output, "{}", observe(&line?))?;
    }
    output.flush()
}

/// Reject metadata that cannot be represented exactly by the current sender.
#[cfg(test)]
#[test]
fn metadata_limits_are_explicit() {
    let request = StaticAssetRequest {
        method: "GET",
        range: None,
        if_range: None,
        if_range_date_ms: None,
        conditions: StaticConditions::default(),
    };
    let mut file = PublishedFile {
        relative_path: "assets/example.css",
        byte_count: 1_u64 << 53,
        modified_ms: 0,
    };
    assert_eq!(
        plan_published_file(file, request),
        Err(StaticFileMetadataError::ByteCount)
    );
    file.byte_count = 1;
    file.modified_ms = i64::MIN;
    assert_eq!(
        plan_published_file(file, request),
        Err(StaticFileMetadataError::ModificationTime)
    );
}
