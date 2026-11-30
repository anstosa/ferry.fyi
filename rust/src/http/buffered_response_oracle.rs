//! Projects buffered response metadata and exact bytes with fixed digest vectors.

use super::buffered_response::{BufferedResponse, ContentLengthPlan, plan_buffered};
use super::freshness::{Freshness, ResponseEntity};
use super::http_date_oracle::fixture_millis as time;

// load only exact fixture bytes with their independent expected hasher output
fn fixture_body(name: &str) -> (Option<&'static [u8]>, &'static str) {
    match name {
        "ascii" => (Some(b"abc"), "a9993e364706816aba3e25717850c26c9cd0d89d"),
        "unicode" => (
            Some("Ferry ⛴️".as_bytes()),
            "f6438affcfdd6ac0466f1bc0f71bde90ab0b969d",
        ),
        "binary" => (
            Some(&[0, 255, 127]),
            "6157fd21706ec7ac8b87cc54caaf4936ad41cce7",
        ),
        "empty" => (Some(b""), "-"),
        "none" => (None, "-"),
        _ => panic!("invalid buffered fixture payload"),
    }
}

// translate selected header sentinels; otherwise keep input verbatim
fn header(value: &str) -> Option<&str> {
    match value {
        "-" => None,
        "EMPTY" => Some(""),
        "ASCII-TAG" => Some("\"3-qZk+NkcGgWq6PiVxeFDCbJzQ2J0\""),
        value => Some(value),
    }
}

// reuse the actual response finalizer with no package or wire writes
pub fn run() {
    // each matrix row has one fixed serialized byte slice and header condition
    for line in include_str!("buffered_response_cases.tsv").lines() {
        let fields: Vec<_> = line.split('\t').collect();
        let [
            id,
            method,
            status,
            payload,
            generated,
            etag,
            last_modified,
            if_none_match,
            if_modified_since,
            cache_control,
            transfer,
        ] = fields.as_slice()
        else {
            panic!("invalid buffered response case");
        };
        let (body, digest_hex) = fixture_body(payload);
        let mut digest_calls = 0;
        let has_transfer = *transfer == "yes";
        let result = plan_buffered(
            BufferedResponse {
                method,
                status: status.parse().unwrap(),
                body,
                entity: ResponseEntity {
                    etag: header(etag),
                    last_modified_ms: time(last_modified),
                },
                freshness: Freshness {
                    if_none_match: header(if_none_match),
                    if_modified_since_ms: time(if_modified_since),
                    cache_control: header(cache_control),
                },
                transfer_encoding_present: has_transfer,
                generate_strong_etag: *generated == "yes",
            },
            |bytes| {
                assert_eq!(Some(bytes), body);
                digest_calls += 1;
                std::array::from_fn(|index| {
                    u8::from_str_radix(&digest_hex[2 * index..2 * index + 2], 16).unwrap()
                })
            },
        );
        let count = match result.content_length {
            ContentLengthPlan::Set(count) => count.to_string(),
            ContentLengthPlan::Remove | ContentLengthPlan::Preserve => "-".to_owned(),
        };
        let body = result.body.unwrap_or_default();
        let rendered = if body.is_empty() {
            "-".to_owned()
        } else {
            use std::fmt::Write;
            let mut result = String::with_capacity(body.len() * 2);
            // compare all selected bytes, including non-UTF-8 payloads
            for byte in body {
                write!(&mut result, "{byte:02x}").unwrap();
            }
            result
        };
        println!(
            "{id}\t{}\t{}\t{count}\t{}\t{}\t{rendered}\t{digest_calls}",
            result.status,
            result.etag.as_deref().unwrap_or("-"),
            if result.strip_content_type {
                "-"
            } else {
                "application/octet-stream"
            },
            if has_transfer && !result.strip_transfer_encoding {
                "chunked"
            } else {
                "-"
            },
        );
    }
}
