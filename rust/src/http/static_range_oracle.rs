//! Projects sender options without opening any files.

use super::freshness::Freshness;
use super::http_date_oracle::fixture_millis as fixture_ms;
use super::static_asset::{
    AssetPlan, StaticAsset, StaticAssetRequest, StaticConditions, StaticEntity, plan_asset,
};
use super::static_range::{AssetValidators, RangePlan, plan_range};

/// Compares the static sender's read plan, status and range headers.
pub fn run() {
    // use only synthetic asset lengths and prepared validator headers
    for line in include_str!("static_range_cases.tsv").lines() {
        let fields: Vec<_> = line.split('\t').collect();
        let [
            id,
            size,
            method,
            accepts,
            header,
            if_range,
            etag,
            last_modified,
        ] = fields.as_slice()
        else {
            panic!("invalid static range fixture");
        };
        let len: u64 = size.parse().unwrap();
        let accepts = *accepts == "yes";
        let headers = AssetValidators {
            if_range: optional(if_range),
            response_etag: optional(etag),
            last_modified_ms: fixture_ms(last_modified),
            if_range_date_ms: fixture_ms(if_range),
        };
        let range = match *header {
            "-" => None,
            "TAB" => Some("\tbytes=0-2"),
            value => Some(value),
        };
        let (status, span, count, read) = match plan_range(len, accepts, range, headers) {
            RangePlan::Full => (200, "-".to_owned(), Some(len), (0, len.saturating_sub(1))),
            RangePlan::Partial(range) => (
                206,
                format!("bytes {}-{}/{len}", range.start(), range.end_inclusive()),
                Some(range.byte_count()),
                (range.start(), range.end_inclusive()),
            ),
            RangePlan::Unsatisfiable => (416, format!("bytes */{len}"), None, (0, 0)),
        };
        // HEAD and failed ranges produce no stream operation
        let read = if *method == "HEAD" || count.is_none() {
            "-".to_owned()
        } else {
            format!("{}-{}", read.0, read.1)
        };
        println!(
            "{id}\t{status}\t{}\t{span}\t{}\t{read}",
            if accepts { "bytes" } else { "-" },
            count.map_or_else(|| "-".to_owned(), |count| count.to_string())
        );
    }
    conditional_cases();
}

// verify conditional freshness and subsequent reads against the same sender
fn conditional_cases() {
    const LENGTH: u64 = 20;
    // the separate format retains each condition, including absence and invalid dates
    for line in include_str!("static_asset_cases.tsv").lines() {
        let fields: Vec<_> = line.split('\t').collect();
        let [
            id,
            original_status,
            method,
            etag,
            modified,
            if_match,
            if_unmodified_since,
            if_none_match,
            if_modified_since,
            cache_control,
            range,
            if_range,
        ] = fields.as_slice()
        else {
            panic!("invalid static asset case");
        };
        let plan = plan_asset(
            StaticAsset {
                original_status: original_status.parse().unwrap(),
                length: LENGTH,
                accepts_ranges: true,
                entity: StaticEntity {
                    etag: optional(etag),
                    last_modified_ms: fixture_ms(modified),
                },
            },
            StaticAssetRequest {
                method,
                range: optional(range),
                if_range: optional(if_range),
                if_range_date_ms: fixture_ms(if_range),
                conditions: StaticConditions {
                    if_match: match *if_match {
                        "TAB-MATCH" => Some("\t\"slot\""),
                        value => optional(value),
                    },
                    if_unmodified_since_ms: fixture_ms(if_unmodified_since),
                    freshness: Freshness {
                        if_none_match: optional(if_none_match),
                        if_modified_since_ms: fixture_ms(if_modified_since),
                        cache_control: optional(cache_control),
                    },
                },
            },
        );
        let (status, range_header, count, read) = match plan {
            AssetPlan::NotModified => (304, "-".to_owned(), None, None),
            AssetPlan::FailedPrecondition => (412, "-".to_owned(), None, None),
            AssetPlan::UnsatisfiableRange => (416, format!("bytes */{LENGTH}"), None, None),
            AssetPlan::Send {
                status,
                content_length,
                content_range,
                read,
            } => {
                let header = content_range.map_or_else(
                    || "-".to_owned(),
                    |span| format!("bytes {}-{}/{LENGTH}", span.start(), span.end_inclusive()),
                );
                (status, header, Some(content_length), read)
            }
        };
        let read = read.map_or_else(
            || "-".to_owned(),
            |read| {
                format!(
                    "{}-{}",
                    read.offset,
                    read.offset + read.count.saturating_sub(1)
                )
            },
        );
        // report the exact ordered removal set rather than only status
        let stripped = match plan.stripped_headers() {
            [] => "-".to_owned(),
            headers => headers.join(","),
        };
        println!(
            "{id}\t{status}\tbytes\t{range_header}\t{}\t{read}\t{stripped}",
            count.map_or_else(|| "-".to_owned(), |count| count.to_string())
        );
    }
}

// map only the explicit fixture marker to a missing header
fn optional(value: &str) -> Option<&str> {
    match value {
        "-" => None,
        "EMPTY" => Some(""),
        value => Some(value),
    }
}
