//! Selects the terminal status and file read before opening an asset body stream.

pub use super::freshness::ResponseEntity as StaticEntity;
use super::freshness::{Freshness, contains_matching_token, is_cacheable_status, nonempty};
use super::static_range::{AssetValidators, ByteSpan, RangePlan, plan_range};

/// Conditions whose date values have been prepared by the HTTP adapter.
#[derive(Clone, Copy, Debug, Default)]
pub struct StaticConditions<'a> {
    pub if_match: Option<&'a str>,
    pub if_unmodified_since_ms: Option<i64>,
    pub freshness: Freshness<'a>,
}

#[derive(Clone, Copy, Debug)]
pub struct StaticAssetRequest<'a> {
    pub method: &'a str,
    pub range: Option<&'a str>,
    pub if_range: Option<&'a str>,
    pub if_range_date_ms: Option<i64>,
    pub conditions: StaticConditions<'a>,
}

#[derive(Clone, Copy, Debug)]
pub struct StaticAsset<'a> {
    pub original_status: u16,
    pub length: u64,
    pub accepts_ranges: bool,
    pub entity: StaticEntity<'a>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FileRead {
    pub offset: u64,
    pub count: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AssetPlan {
    NotModified,
    FailedPrecondition,
    UnsatisfiableRange,
    Send {
        status: u16,
        content_length: u64,
        content_range: Option<ByteSpan>,
        read: Option<FileRead>,
    },
}

impl AssetPlan {
    /// Lists only representation fields that the existing 304 response removes.
    pub const fn stripped_headers(self) -> &'static [&'static str] {
        match self {
            Self::NotModified => &[
                "Content-Encoding",
                "Content-Language",
                "Content-Length",
                "Content-Range",
                "Content-Type",
            ],
            _ => &[],
        }
    }
}

/// Orders 412 and 304 ahead of ranges and produces a read only for a body response.
pub fn plan_asset(asset: StaticAsset<'_>, request: StaticAssetRequest<'_>) -> AssetPlan {
    // a failed precondition is not a freshness hit, even with an equal none-match tag
    if precondition_failed(asset.entity, request.conditions) {
        return AssetPlan::FailedPrecondition;
    }
    // noncacheable response statuses cannot become 304
    if is_cacheable_status(asset.original_status)
        && request.conditions.freshness.matches(asset.entity)
    {
        return AssetPlan::NotModified;
    }
    let (status, length, content_range, offset) = match plan_range(
        asset.length,
        asset.accepts_ranges,
        request.range,
        AssetValidators {
            if_range: request.if_range,
            response_etag: asset.entity.etag,
            last_modified_ms: asset.entity.last_modified_ms,
            if_range_date_ms: request.if_range_date_ms,
        },
    ) {
        RangePlan::Full => (asset.original_status, asset.length, None, 0),
        RangePlan::Partial(span) => (206, span.byte_count(), Some(span), span.start()),
        RangePlan::Unsatisfiable => return AssetPlan::UnsatisfiableRange,
    };
    AssetPlan::Send {
        status,
        content_length: length,
        content_range,
        read: (request.method != "HEAD").then_some(FileRead {
            offset,
            count: length,
        }),
    }
}

/// Applies the sender's deliberately exclusive If-Match / date precedence.
fn precondition_failed(entity: StaticEntity<'_>, request: StaticConditions<'_>) -> bool {
    // a candidate etag must exist even for the sender's wildcard if-match
    if let Some(if_match) = nonempty(request.if_match) {
        return nonempty(entity.etag)
            .is_none_or(|etag| if_match != "*" && !contains_matching_token(if_match, etag));
    }
    request.if_unmodified_since_ms.is_some_and(|required| {
        entity
            .last_modified_ms
            .is_none_or(|last_modified| last_modified > required)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // conditional decisions must never let a later range allocate a file read
    #[test]
    fn validation_precedes_even_an_unsatisfiable_range() {
        let asset = StaticAsset {
            original_status: 200,
            length: 12,
            accepts_ranges: true,
            entity: StaticEntity {
                etag: Some("\"asset\""),
                last_modified_ms: Some(20),
            },
        };
        let mut request = StaticAssetRequest {
            method: "GET",
            range: Some("bytes=99-"),
            if_range: None,
            if_range_date_ms: None,
            conditions: StaticConditions {
                freshness: Freshness {
                    if_none_match: Some("W/\"asset\""),
                    ..Default::default()
                },
                ..Default::default()
            },
        };
        assert_eq!(plan_asset(asset, request), AssetPlan::NotModified);
        request.conditions.if_match = Some("\"other\"");
        assert_eq!(plan_asset(asset, request), AssetPlan::FailedPrecondition);
        request.conditions.if_match = None;
        request.conditions.freshness.cache_control = Some("max-age=0, no-cache");
        assert_eq!(plan_asset(asset, request), AssetPlan::UnsatisfiableRange);
    }
}
