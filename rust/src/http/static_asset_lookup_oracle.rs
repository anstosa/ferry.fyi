//! Exercise admitted relative paths and exact sender outcomes using synthetic metadata.

#![forbid(unsafe_code)]

pub mod freshness;
pub mod response_location;
pub mod static_asset;
pub mod static_asset_lookup;
pub mod static_file_response;
pub mod static_range;

use static_asset::{StaticAssetRequest, StaticConditions};
use static_asset_lookup::{
    AssetLookup, AssetLookupFailure, AssetStat, DirectoryRedirect, OriginalAssetTarget,
    PublishedAssetStore, lookup_published_asset,
};
use static_file_response::{StaticContentRange, StaticFileDelivery};
use std::{
    fmt::Write as _,
    io::{self, BufRead, BufWriter, Write},
};

#[derive(Default)]
struct Store {
    trace: Vec<String>,
}

impl PublishedAssetStore for Store {
    type File = &'static str;
    type Error = &'static str;

    /// Do no I/O and keep each normalized lookup observable in the trace.
    fn stat_published(&mut self, relative: &str) -> Result<AssetStat<Self::File>, Self::Error> {
        self.trace.push(relative.to_owned());
        match relative {
            "" | "assets" | "a%2Fb" | "a+b" | "café" | "emoji😀" | "dir.name" => {
                Ok(AssetStat::Directory)
            }
            "asset.txt" | "assets/file.js" | "x#y.txt" | "x?y.txt" | "two words.txt"
            | "two\\parts.txt" => Ok(AssetStat::File {
                byte_count: 2048,
                modified_ms: 1_750_000_000_000,
                source: "inert",
            }),
            "inert-stat-fault" => Err("stat"),
            _ => Ok(AssetStat::Missing),
        }
    }
}

/// Encode response fields that might contain a tab or a sibling encoding marker.
fn hex(text: &str) -> String {
    let mut encoded = String::with_capacity(text.len() * 2);
    for byte in text.bytes() {
        write!(encoded, "{byte:02x}").unwrap();
    }
    encoded
}

/// Decode the oracle transport, not the HTTP path itself.
fn unhex(text: &str) -> String {
    let bytes: Vec<_> = text
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect();
    String::from_utf8(bytes).unwrap()
}

/// Compare the sender's encoded content range only when emitted.
fn range_text(range: Option<StaticContentRange>) -> String {
    match range {
        Some(StaticContentRange::Partial { span, full_length }) => {
            format!(
                "bytes {}-{}/{full_length}",
                span.start(),
                span.end_inclusive()
            )
        }
        Some(StaticContentRange::Unsatisfied { full_length }) => format!("bytes */{full_length}"),
        None => "-".into(),
    }
}

/// Run one parsed target through the Rust lookup and body planning boundaries.
fn observe(line: &str) -> String {
    let values: Vec<_> = line.split('\t').collect();
    let &[
        id,
        method,
        mounted,
        original,
        search,
        fragment,
        range,
        etag,
        if_match,
    ] = values.as_slice()
    else {
        panic!("unexpected lookup case shape");
    };
    let mounted = unhex(mounted);
    let original = unhex(original);
    let search = unhex(search);
    let fragment = unhex(fragment);
    let mut store = Store::default();
    let outcome = lookup_published_asset(
        &mounted,
        OriginalAssetTarget {
            pathname: &original,
            search: (!search.is_empty()).then_some(search.as_str()),
            fragment: (!fragment.is_empty()).then_some(fragment.as_str()),
        },
        StaticAssetRequest {
            method,
            range: (range != "-").then_some(range),
            if_range: None,
            if_range_date_ms: None,
            conditions: StaticConditions {
                if_match: (if_match != "-").then_some(if_match),
                freshness: freshness::Freshness {
                    if_none_match: (etag != "-").then_some(etag),
                    ..Default::default()
                },
                ..Default::default()
            },
        },
        &mut store,
    );
    let observed = match outcome {
        AssetLookup::Continue => "continue".into(),
        AssetLookup::Failed(AssetLookupFailure::Store(error)) => {
            format!("forward\t500\t-\t{error}")
        }
        AssetLookup::Failed(AssetLookupFailure::Metadata(error)) => panic!("{error:?}"),
        AssetLookup::Directory(plan) => [
            "directory".into(),
            DirectoryRedirect::STATUS.to_string(),
            hex(&plan.location),
            plan.content_length.to_string(),
            DirectoryRedirect::CONTENT_TYPE.into(),
            DirectoryRedirect::CONTENT_SECURITY_POLICY.into(),
            DirectoryRedirect::CONTENT_TYPE_OPTIONS.into(),
            plan.body.map_or_else(|| "-".into(), |body| hex(&body)),
        ]
        .join("\t"),
        AssetLookup::File { delivery, source } => match delivery {
            StaticFileDelivery::Continue => panic!("an admitted method cannot fall through here"),
            StaticFileDelivery::Forward {
                status,
                content_range,
                ..
            } => {
                assert!(source.is_none());
                format!("forward\t{status}\t{}\t-", range_text(content_range))
            }
            StaticFileDelivery::Send {
                status,
                headers,
                read,
            } => {
                assert_eq!(source, read.map(|_| "inert"));
                [
                    "file".into(),
                    status.to_string(),
                    headers.content_type.unwrap_or("-").into(),
                    headers.cache.cache_control.into(),
                    headers
                        .content_length
                        .map_or_else(|| "-".into(), |n| n.to_string()),
                    range_text(headers.content_range),
                    read.map_or_else(
                        || "-".into(),
                        |window| format!("{}:{}", window.offset, window.count),
                    ),
                ]
                .join("\t")
            }
        },
    };
    assert!(store.trace.len() <= 1);
    let trace = store
        .trace
        .first()
        .map_or_else(|| "-".into(), |name| hex(name));
    format!("{id}\t{observed}\t{trace}")
}

/// Keep all fixture observations inside this process and write one record per request.
fn main() -> io::Result<()> {
    let mut output = BufWriter::new(io::stdout().lock());
    for line in io::stdin().lock().lines() {
        writeln!(output, "{}", observe(&line?))?;
    }
    output.flush()
}
