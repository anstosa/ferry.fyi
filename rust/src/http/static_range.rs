//! Byte-range read planning after an opened asset has passed its preconditions.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ByteSpan {
    start: u64,
    end_inclusive: u64,
}

impl ByteSpan {
    /// Returns the zero-based beginning of the file window.
    pub const fn start(self) -> u64 {
        self.start
    }

    /// Returns the inclusive final byte in the window.
    pub const fn end_inclusive(self) -> u64 {
        self.end_inclusive
    }

    /// Returns the number of asset bytes selected by this valid span.
    pub fn byte_count(self) -> u64 {
        self.end_inclusive - self.start + 1
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RangePlan {
    Full,
    Partial(ByteSpan),
    Unsatisfiable,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct AssetValidators<'a> {
    pub if_range: Option<&'a str>,
    pub response_etag: Option<&'a str>,
    /// Times are parsed from the exact emitted Last-Modified and incoming If-Range headers.
    pub last_modified_ms: Option<i64>,
    pub if_range_date_ms: Option<i64>,
}

impl AssetValidators<'_> {
    /// Mirrors the existing sender's tag-vs-date choice without interpreting a date twice.
    fn range_is_current(self) -> bool {
        let raw = self.if_range.unwrap_or_default();
        // an absent or empty validator never suppresses a range
        if raw.is_empty() {
            return true;
        }
        // preserve the sender's existing exact emitted-tag containment rule
        if raw.contains('"') {
            return self
                .response_etag
                .is_some_and(|tag| !tag.is_empty() && raw.contains(tag));
        }
        self.last_modified_ms
            .zip(self.if_range_date_ms)
            .is_some_and(|(last_modified, supplied)| last_modified <= supplied)
    }
}

/// Plans one bounded read for the current Node sender's range behavior.
pub fn plan_range(
    length: u64,
    accept_ranges: bool,
    raw_header: Option<&str>,
    validators: AssetValidators<'_>,
) -> RangePlan {
    // range planning runs only after ordinary asset validators and header admission
    if !accept_ranges {
        return RangePlan::Full;
    }
    let Some(raw_ranges) =
        raw_header.and_then(|header| header.trim_start_matches(' ').strip_prefix("bytes="))
    else {
        return RangePlan::Full;
    };
    // ignore an if-range header when no byte range was actually requested
    if !validators.range_is_current() {
        return RangePlan::Full;
    }
    // the common single range does not allocate any temporary interval storage
    if !raw_ranges.contains(',') {
        return match parse_member(raw_ranges, length) {
            Ok(Some(span)) => RangePlan::Partial(span),
            Ok(None) => RangePlan::Unsatisfiable,
            Err(()) => RangePlan::Full,
        };
    }
    let mut spans = Vec::new();
    // one malformed member disables the entire range, even if others are valid
    for member in raw_ranges.split(',') {
        match parse_member(member, length) {
            Ok(Some(span)) => spans.push(span),
            Ok(None) => {}
            Err(()) => return RangePlan::Full,
        }
    }
    spans.sort_unstable_by_key(|span| span.start);
    let mut ordered = spans.into_iter();
    let Some(mut range) = ordered.next() else {
        return RangePlan::Unsatisfiable;
    };
    // any disjoint spans result in the ordinary full response, not multipart
    for next in ordered {
        if next.start > range.end_inclusive.saturating_add(1) {
            return RangePlan::Full;
        }
        range.end_inclusive = range.end_inclusive.max(next.end_inclusive);
    }
    RangePlan::Partial(range)
}

/// Parses one inclusive member and keeps unsatisfiable distinct from malformed.
fn parse_member(member: &str, length: u64) -> Result<Option<ByteSpan>, ()> {
    let (left, right) = member.split_once('-').ok_or(())?;
    let (left, right) = (trim_js(left), trim_js(right));
    let last_byte = length.checked_sub(1);
    // the node sender ignores a suffix larger than the available representation
    if left.is_empty() {
        let suffix = decimal(right)?;
        return Ok(length
            .checked_sub(suffix)
            .zip(last_byte)
            .filter(|(start, end)| start <= end)
            .map(|(start, end_inclusive)| ByteSpan {
                start,
                end_inclusive,
            }));
    }
    let start = decimal(left)?;
    let explicit_end = if right.is_empty() {
        None
    } else {
        Some(decimal(right)?)
    };
    Ok(last_byte
        .map(|last| explicit_end.map_or(last, |end| end.min(last)))
        .filter(|&end| start <= end)
        .map(|end_inclusive| ByteSpan {
            start,
            end_inclusive,
        }))
}

/// Applies the sender's JS trim to member fields, not to the units prefix.
fn trim_js(value: &str) -> &str {
    value.trim_matches(|ch: char| (ch.is_whitespace() && ch != '\u{0085}') || ch == '\u{feff}')
}

/// Parses unsigned positions without allocating or overflowing on big numbers.
fn decimal(value: &str) -> Result<u64, ()> {
    // empty input is never a numeric position
    if value.is_empty() {
        return Err(());
    }
    let mut number = 0_u64;
    // positions above the admitted file-size range need only remain out of bounds
    for byte in value.bytes() {
        if !byte.is_ascii_digit() {
            return Err(());
        }
        number = number
            .saturating_mul(10)
            .saturating_add(u64::from(byte - b'0'));
    }
    Ok(number)
}

#[cfg(test)]
mod tests {
    use super::*;

    // preserve the common single-range optimization and zero-length behavior
    #[test]
    fn plans_inclusive_file_reads() {
        let validators = AssetValidators::default();
        assert_eq!(
            plan_range(20, true, Some("bytes=0-2, 1-4, 5-6"), validators),
            RangePlan::Partial(ByteSpan {
                start: 0,
                end_inclusive: 6
            }),
        );
        assert_eq!(
            plan_range(0, true, Some("bytes=0-"), validators),
            RangePlan::Unsatisfiable
        );
        assert_eq!(
            plan_range(20, true, Some("bytes=-21"), validators),
            RangePlan::Unsatisfiable
        );
    }
}
