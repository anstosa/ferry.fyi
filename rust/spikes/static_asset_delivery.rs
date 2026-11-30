//! P3 asset selection spike; no file opens, HTTP writes, or sidecar creation.

#[path = "http_compression.rs"]
mod http_compression;

pub use http_compression::Coding;
use http_compression::Response;

const JS_SAFE_LENGTH: u64 = (1_u64 << 53) - 1;

// share the exact javascript whitespace rule with the validator spike
pub(super) fn js_whitespace(ch: char) -> bool {
    http_compression::js_whitespace(ch)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Precompressed {
    Brotli,
    Gzip,
}

/// Treat these as prepared inputs from a future verified manifest, not file paths.
#[derive(Clone, Copy, Default)]
pub struct AvailableSidecars {
    pub brotli: bool,
    pub gzip: bool,
}

/// Uses only canonical source bytes, with optional on-demand encoding.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SourceDelivery {
    Head,
    Identity,
    Encode(Coding),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FullDelivery {
    Source(SourceDelivery),
    WholeSidecar(Precompressed),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PlainSpan {
    start: u64,
    end_exclusive: u64,
}

impl PlainSpan {
    // expose the checked bounds without allowing callers to forge a span
    pub fn bounds(self) -> (u64, u64) {
        (self.start, self.end_exclusive)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AssetPlan {
    OutsideSafeLength,
    NotModified,
    Unsatisfiable {
        source_length: u64,
    },
    Full {
        source_length: u64,
        delivery: FullDelivery,
        vary_accept_encoding: bool,
    },
    Partial {
        source_length: u64,
        span: PlainSpan,
        delivery: SourceDelivery,
        vary_accept_encoding: bool,
    },
}

pub struct AssetInputs<'a> {
    pub source_length: u64,
    pub range: Option<&'a str>,
    pub if_range_fresh: bool,
    pub not_modified: bool,
    pub head: bool,
    pub compressible: bool,
    pub accept_encoding: Option<&'a str>,
    pub cache_control: Option<&'a str>,
    pub available_sidecars: AvailableSidecars,
}

enum RangeChoice {
    Full,
    Partial(PlainSpan),
    Unsatisfiable,
}

// saturate at the first magnitude that is beyond the source
fn bounded_decimal(text: &str, cap: u64) -> Option<u64> {
    // require digits even when no magnitude beyond the cap is needed
    if text.is_empty() {
        return None;
    }
    let mut value = 0_u64;
    // preserve syntax checking after saturation
    for digit in text.bytes() {
        if !digit.is_ascii_digit() {
            return None;
        }
        // the admitted source length bounds the cap to 2^53
        value = (value * 10 + u64::from(digit - b'0')).min(cap);
    }
    Some(value)
}

// parse one range member without skipping malformed syntax
fn member(source_length: u64, text: &str) -> Result<Option<PlainSpan>, ()> {
    let (left, right) = text.split_once('-').ok_or(())?;
    let left = left.trim_matches(js_whitespace);
    let right = right.trim_matches(js_whitespace);
    let cap = source_length + 1;
    // suffixes must be nonzero and no larger than the original file
    if left.is_empty() {
        let suffix = bounded_decimal(right, cap).ok_or(())?;
        return Ok(source_length
            .checked_sub(suffix)
            .filter(|start| *start < source_length)
            .map(|start| PlainSpan {
                start,
                end_exclusive: source_length,
            }));
    }
    let start = bounded_decimal(left, cap).ok_or(())?;
    // clamp an explicit inclusive end to the original file
    let end_exclusive = if right.is_empty() {
        source_length
    } else {
        (bounded_decimal(right, cap).ok_or(())? + 1).min(source_length)
    };
    Ok((start < end_exclusive).then_some(PlainSpan {
        start,
        end_exclusive,
    }))
}

// retain current single-response behavior after combining ranges
fn ranges(source_length: u64, raw: &str) -> RangeChoice {
    // match the exact installed byte-unit admission check
    let Some(values) = raw.trim_start_matches(' ').strip_prefix("bytes=") else {
        return RangeChoice::Full;
    };
    let mut first = None;
    let mut rest = Vec::new();
    // malformed members invalidate the whole field
    for item in values.split(',') {
        match member(source_length, item) {
            Ok(None) => {}
            Ok(Some(span)) => {
                // keep the common single satisfiable interval off the heap
                if first.is_none() {
                    first = Some(span);
                } else {
                    rest.push(span);
                }
            }
            Err(()) => return RangeChoice::Full,
        }
    }
    let Some(mut span) = first else {
        return RangeChoice::Unsatisfiable;
    };
    // coalesce only if multiple valid intervals survived
    if !rest.is_empty() {
        rest.push(span);
        rest.sort_unstable_by_key(|item| item.start);
        span = rest[0];
        // one real gap causes a full response rather than multipart output
        for next in &rest[1..] {
            if next.start > span.end_exclusive {
                return RangeChoice::Full;
            }
            span.end_exclusive = span.end_exclusive.max(next.end_exclusive);
        }
    }
    RangeChoice::Partial(span)
}

// choose coding against the original selected length
fn encode(input: &AssetInputs<'_>, source_bytes: u64) -> (SourceDelivery, bool) {
    let facts = Response {
        compressible: input.compressible,
        content_length: Some(source_bytes),
        estimated_end_chunk_length: None,
        head: input.head,
        content_encoding: None,
        cache_control: input.cache_control,
    };
    let decision = http_compression::select(&facts, input.accept_encoding);
    // head preserves original length but never selects an encoded body
    let delivery = if input.head {
        SourceDelivery::Head
    } else {
        decision
            .coding
            .map_or(SourceDelivery::Identity, SourceDelivery::Encode)
    };
    (delivery, decision.vary_accept_encoding)
}

// a sidecar can replace only the same negotiated coding of the full source
fn full_delivery(source: SourceDelivery, available: AvailableSidecars) -> FullDelivery {
    match source {
        SourceDelivery::Encode(Coding::Brotli) if available.brotli => {
            FullDelivery::WholeSidecar(Precompressed::Brotli)
        }
        SourceDelivery::Encode(Coding::Gzip) if available.gzip => {
            FullDelivery::WholeSidecar(Precompressed::Gzip)
        }
        _ => FullDelivery::Source(source),
    }
}

/// Select source and coding after the caller has resolved request preconditions.
pub fn plan(input: &AssetInputs<'_>) -> AssetPlan {
    match plan_checking_range(input, || Ok::<bool, core::convert::Infallible>(true)) {
        Ok(found) => found,
        Err(never) => match never {},
    }
}

// resolve if-range only when it can change the selected response
pub(super) fn plan_checking_range<E>(
    input: &AssetInputs<'_>,
    check_freshness: impl FnOnce() -> Result<bool, E>,
) -> Result<AssetPlan, E> {
    let source_length = input.source_length;
    // preserve the validated numeric domain of the current origin
    if source_length > JS_SAFE_LENGTH {
        return Ok(AssetPlan::OutsideSafeLength);
    }
    // conditional success is bodyless and does not add compression variation
    if input.not_modified {
        return Ok(AssetPlan::NotModified);
    }
    // a stale if-range makes the whole source eligible again
    let mut choice = input
        .range
        .filter(|_| input.if_range_fresh)
        .map_or(RangeChoice::Full, |raw| ranges(source_length, raw));
    // a full fallback cannot depend on an unresolved validator
    if !matches!(choice, RangeChoice::Full) && !check_freshness()? {
        choice = RangeChoice::Full;
    }
    Ok(match choice {
        RangeChoice::Unsatisfiable => AssetPlan::Unsatisfiable { source_length },
        RangeChoice::Full => {
            let (source, vary_accept_encoding) = encode(input, source_length);
            AssetPlan::Full {
                source_length,
                delivery: full_delivery(source, input.available_sidecars),
                vary_accept_encoding,
            }
        }
        RangeChoice::Partial(span) => {
            let (delivery, vary_accept_encoding) = encode(input, span.end_exclusive - span.start);
            AssetPlan::Partial {
                source_length,
                span,
                delivery,
                vary_accept_encoding,
            }
        }
    })
}
