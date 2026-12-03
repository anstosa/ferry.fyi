//! P3 cache-validator and variation policy on static response facts.

#[path = "static_asset_delivery.rs"]
mod static_asset_delivery;

use crate::static_asset_validators::{DateInput, prepare_date};
pub use static_asset_delivery::{
    AssetInputs, AssetPlan, AvailableSidecars, Coding, FullDelivery, Precompressed, SourceDelivery,
};
use static_asset_delivery::{js_whitespace, plan, plan_checking_range};
use std::borrow::Cow;

/// Validator fields from the original source, not from any compressed sidecar.
pub struct Validators<'a> {
    pub etag: Option<&'a str>,
    pub last_modified: DateValue<'a>,
}

/// Keep raw input intact until the controlling branch asks for a date.
#[derive(Clone, Copy)]
pub enum DateValue<'a> {
    /// None means absent or known invalid at a trusted preparation boundary.
    Prepared(Option<i64>),
    Raw(&'a str),
}

impl Default for DateValue<'_> {
    // represent an omitted date without parsing
    fn default() -> Self {
        DateValue::Prepared(None)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DateField {
    IfUnmodifiedSince,
    IfModifiedSince,
    IfRange,
    LastModified,
}

impl DateValue<'_> {
    // check presence without consulting a parser
    fn supplied(self) -> bool {
        match self {
            DateValue::Prepared(value) => value.is_some(),
            DateValue::Raw(header) => !header.is_empty(),
        }
    }

    // return only the typed field name if an actual date comparison is unproven
    fn resolve(self, field: DateField) -> Result<Option<i64>, DateField> {
        match self {
            DateValue::Prepared(value) => Ok(value),
            DateValue::Raw(raw) => match prepare_date(Some(raw)) {
                DateInput::Missing => Ok(None),
                DateInput::Parsed(value) => Ok(Some(value)),
                DateInput::Unverified => Err(field),
            },
        }
    }
}

#[derive(Clone, Copy, Default)]
pub enum RangeValidator<'a> {
    #[default]
    Absent,
    Raw(&'a str),
    Prepared {
        header: &'a str,
        date_ms: Option<i64>,
    },
}

impl<'a> RangeValidator<'a> {
    // keep quote dispatch tied to the original if-range value
    fn present(self) -> Option<(&'a str, DateValue<'a>)> {
        let (header, date) = match self {
            RangeValidator::Absent => return None,
            RangeValidator::Raw(header) => (header, DateValue::Raw(header)),
            RangeValidator::Prepared { header, date_ms } => (header, DateValue::Prepared(date_ms)),
        };
        (!header.is_empty()).then_some((header, date))
    }
}

#[derive(Default)]
pub struct Conditions<'a> {
    pub if_match: Option<&'a str>,
    pub if_unmodified_since: DateValue<'a>,
    pub if_none_match: Option<&'a str>,
    pub if_modified_since: DateValue<'a>,
    pub if_range: RangeValidator<'a>,
    pub request_cache_control: Option<&'a str>,
}

pub enum StaticPlan<'a> {
    /// Sender-level 412; the route still owns the error response.
    PreconditionFailed,
    /// The date can change the response; no header or source is selected.
    UnverifiedDate(DateField),
    Delivery {
        asset: AssetPlan,
        /// Replace the existing joined Vary value only when this is Some.
        set_vary: Option<Cow<'a, str>>,
    },
}

// recognize the presence semantics of the installed string reads
fn present(value: Option<&str>) -> Option<&str> {
    value.filter(|text| !text.is_empty())
}

// preserve the token treatment of the current send and fresh implementations
fn weak_match(candidate: &str, source: &str) -> bool {
    candidate == source
        || candidate.strip_prefix("W/") == Some(source)
        || source.strip_prefix("W/") == Some(candidate)
}

// compare a token list without rewriting its spaces or casing
fn etag_list_contains(raw: &str, source: &str, drop_empty: bool) -> bool {
    raw.split(',').any(|member| {
        let candidate = member.trim_matches(' ');
        (!drop_empty || !candidate.is_empty()) && weak_match(candidate, source)
    })
}

// fail if-match before looking at if-unmodified-since
fn precondition_failed(
    request: &Conditions<'_>,
    source: &Validators<'_>,
) -> Result<bool, DateField> {
    // retain sender behavior when there is no response tag even for a wildcard
    if let Some(matching) = present(request.if_match) {
        return Ok(!present(source.etag)
            .is_some_and(|tag| matching == "*" || etag_list_contains(matching, tag, true)));
    }
    // an absent or known invalid request date has no precondition effect
    let Some(limit) = request
        .if_unmodified_since
        .resolve(DateField::IfUnmodifiedSince)?
    else {
        return Ok(false);
    };
    Ok(source
        .last_modified
        .resolve(DateField::LastModified)?
        .is_none_or(|actual| actual > limit))
}

// compare only when both date operands can contribute to the answer
fn date_fresh(
    source: &Validators<'_>,
    request: DateValue<'_>,
    field: DateField,
) -> Result<bool, DateField> {
    // a missing or known-invalid operand cannot make a response fresh
    if !source.last_modified.supplied() || !request.supplied() {
        return Ok(false);
    }
    Ok(source
        .last_modified
        .resolve(DateField::LastModified)?
        .zip(request.resolve(field)?)
        .is_some_and(|(actual, limit)| actual <= limit))
}

// apply request caching policy before selecting a not-modified response
fn not_modified(request: &Conditions<'_>, source: &Validators<'_>) -> Result<bool, DateField> {
    // keep the installed case-sensitive no-cache directive behavior
    if request.request_cache_control.is_some_and(|header| {
        header
            .split(',')
            .any(|value| value.trim_matches(js_whitespace) == "no-cache")
    }) {
        return Ok(false);
    }
    // a present if-none-match wins even when the date would take another branch
    if let Some(excluding) = present(request.if_none_match) {
        return Ok(excluding == "*"
            || present(source.etag).is_some_and(|tag| etag_list_contains(excluding, tag, false)));
    }
    date_fresh(
        source,
        request.if_modified_since,
        DateField::IfModifiedSince,
    )
}

// apply the installed if-range tag or date branch to canonical validators
fn fresh_range(
    value: &str,
    date: DateValue<'_>,
    source: &Validators<'_>,
) -> Result<bool, DateField> {
    // range matching deliberately does not use weak list comparison
    if value.contains('"') {
        return Ok(present(source.etag).is_some_and(|tag| value.contains(tag)));
    }
    date_fresh(source, date, DateField::IfRange)
}

// add one vary token while preserving existing values and deduplication
fn append_accept_encoding(existing: Option<&str>) -> Option<Cow<'_, str>> {
    const TOKEN: &str = "Accept-Encoding";
    let Some(existing) = present(existing) else {
        return Some(Cow::Borrowed(TOKEN));
    };
    let mut has_encoding = false;
    // a wildcard dominates even if an explicit token occurs first
    for raw in existing.split(',') {
        let member = raw.trim_matches(' ');
        if member == "*" {
            return (existing != "*").then_some(Cow::Borrowed("*"));
        }
        has_encoding |= member.eq_ignore_ascii_case(TOKEN);
    }
    // reuse the caller's value if the field is already present
    if has_encoding {
        return None;
    }
    let mut appended = String::with_capacity(existing.len() + 2 + TOKEN.len());
    appended.push_str(existing);
    appended.push_str(", ");
    appended.push_str(TOKEN);
    Some(Cow::Owned(appended))
}

/// Plan a normal cacheable static asset after header reading, before file delivery.
pub fn plan_with_conditions<'a>(
    mut asset: AssetInputs<'_>,
    request: &Conditions<'_>,
    source: &Validators<'_>,
    existing_vary: Option<&'a str>,
) -> StaticPlan<'a> {
    // never open a body or negotiate an encoder for a failed precondition
    match precondition_failed(request, source) {
        Ok(true) => return StaticPlan::PreconditionFailed,
        Ok(false) => {}
        Err(field) => return StaticPlan::UnverifiedDate(field),
    }
    // recompute conditional facts from the original source even if hints were supplied
    asset.not_modified = match not_modified(request, source) {
        Ok(fresh) => fresh,
        Err(field) => return StaticPlan::UnverifiedDate(field),
    };
    asset.if_range_fresh = true;
    // callback runs only when a span or unsatisfiable result could become full
    let asset = match request.if_range.present() {
        None => plan(&asset),
        Some((header, date)) => {
            match plan_checking_range(&asset, || fresh_range(header, date, source)) {
                Ok(plan) => plan,
                Err(field) => return StaticPlan::UnverifiedDate(field),
            }
        }
    };
    let wants_vary = matches!(
        asset,
        AssetPlan::Full {
            vary_accept_encoding: true,
            ..
        } | AssetPlan::Partial {
            vary_accept_encoding: true,
            ..
        }
    );
    let set_vary = wants_vary
        .then(|| append_accept_encoding(existing_vary))
        .flatten();
    StaticPlan::Delivery { asset, set_vary }
}
