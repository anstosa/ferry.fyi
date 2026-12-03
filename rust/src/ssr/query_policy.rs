//! Canonical public SSR query normalization and cache-key encoding.

use super::snapshot_identity::NormalizedQueryKey;

// use the canonical generated query-name enum and exact parsing
pub use crate::contract::generated_ssr_routing::PublicSsrQueryName as PublicQueryName;

/// One normalized value retained in route-allowed iteration order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NormalizedQueryValue {
    pub name: PublicQueryName,
    pub value: String,
}

/// TypeScript-compatible normalized values, rejections, and canonical cache key.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NormalizedPublicQuery {
    pub rejected: Vec<PublicQueryName>,
    pub values: Vec<NormalizedQueryValue>,
    cache_key: String,
}

impl NormalizedPublicQuery {
    /// Borrows the canonical key consumed by cache and snapshot identity adapters.
    pub fn query_key(&self) -> NormalizedQueryKey<'_> {
        NormalizedQueryKey(&self.cache_key)
    }

    /// Returns one normalized value by its canonical public name.
    pub fn value(&self, name: PublicQueryName) -> Option<&str> {
        self.values
            .iter()
            .find(|candidate| candidate.name == name)
            .map(|candidate| candidate.value.as_str())
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct QueryPair {
    name: String,
    value: String,
}

/// Applies URLSearchParams decoding and the exact route-allowed public query policy.
pub fn normalize_public_query(
    allowed: &[PublicQueryName],
    raw_search: &str,
) -> NormalizedPublicQuery {
    let pairs = parse_url_search_params(raw_search);
    let mut rejected = Vec::new();
    let mut values: Vec<NormalizedQueryValue> = Vec::new();
    // preserve route policy order while each allowed key reads all matching values
    for name in allowed {
        let mut matching = pairs.iter().filter(|pair| pair.name == name.as_str());
        let Some(first) = matching.next() else {
            continue;
        };
        let repeated = matching.next().is_some();
        let normalized =
            if repeated || first.value.is_empty() || first.value.encode_utf16().count() > 32 {
                None
            } else {
                normalize_value(*name, &first.value)
            };
        // record only present invalid or repeated allowed keys
        let Some(normalized) = normalized else {
            rejected.push(*name);
            continue;
        };
        // match object assignment if a canonical allowed list repeats a key
        if let Some(existing) = values.iter_mut().find(|value| value.name == *name) {
            existing.value = normalized;
        } else {
            values.push(NormalizedQueryValue {
                name: *name,
                value: normalized,
            });
        }
    }
    let cache_key = public_query_cache_key(&values);
    NormalizedPublicQuery {
        rejected,
        values,
        cache_key,
    }
}

/// Parses one raw URL query with WHATWG form-decoding behavior used by URLSearchParams.
fn parse_url_search_params(raw_search: &str) -> Vec<QueryPair> {
    let search = raw_search.strip_prefix('?').unwrap_or(raw_search);
    let mut pairs = Vec::new();
    // URLSearchParams ignores empty ampersand-separated sequences
    for sequence in search.split('&') {
        // skip sequences that cannot produce even an empty-name entry
        if sequence.is_empty() {
            continue;
        }
        let (name, value) = sequence.split_once('=').unwrap_or((sequence, ""));
        pairs.push(QueryPair {
            name: form_decode(name),
            value: form_decode(value),
        });
    }
    pairs
}

/// Decodes plus and valid percent bytes, then replaces malformed UTF-8 like the URL standard.
fn form_decode(value: &str) -> String {
    let input = value.as_bytes();
    let mut decoded = Vec::with_capacity(input.len());
    let mut index = 0;
    // consume one source byte or one complete percent triplet per iteration
    while index < input.len() {
        // translate form-encoded spaces before percent decoding
        if input[index] == b'+' {
            decoded.push(b' ');
            index += 1;
            continue;
        }
        // decode only complete hexadecimal percent triplets
        if input[index] == b'%' && index + 2 < input.len() {
            let high = hex_value(input[index + 1]);
            let low = hex_value(input[index + 2]);
            // preserve malformed percent text exactly when either nibble is invalid
            if let (Some(high), Some(low)) = (high, low) {
                decoded.push((high << 4) | low);
                index += 3;
                continue;
            }
        }
        decoded.push(input[index]);
        index += 1;
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

/// Converts one ASCII hexadecimal digit to its numeric nibble.
const fn hex_value(value: u8) -> Option<u8> {
    match value {
        b'0'..=b'9' => Some(value - b'0'),
        b'a'..=b'f' => Some(value - b'a' + 10),
        b'A'..=b'F' => Some(value - b'A' + 10),
        _ => None,
    }
}

/// Applies the exact value rule and numeric canonicalization for one public key.
fn normalize_value(name: PublicQueryName, value: &str) -> Option<String> {
    match name {
        PublicQueryName::Date => is_valid_iso_date(value).then(|| value.to_owned()),
        PublicQueryName::FareMode => {
            matches!(value, "bicycle" | "vehicle" | "walk-on").then(|| value.to_owned())
        }
        PublicQueryName::FareVehicle => {
            matches!(value, "motorcycle" | "short" | "standard" | "tall-or-long")
                .then(|| value.to_owned())
        }
        PublicQueryName::FareDriver => {
            matches!(value, "senior" | "standard").then(|| value.to_owned())
        }
        PublicQueryName::FareLength => normalize_bounded_integer(value, 1, 200),
        PublicQueryName::FareAdults
        | PublicQueryName::FareChildren
        | PublicQueryName::FareSeniors => normalize_bounded_integer(value, 0, 99),
    }
}

/// Validates the date-only ISO form accepted by Luxon in the UTC zone.
pub(super) fn is_valid_iso_date(value: &str) -> bool {
    let bytes = value.as_bytes();
    // require the policy's exact four-two-two ASCII date shape
    if bytes.len() != 10
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || !bytes
            .iter()
            .enumerate()
            .all(|(index, byte)| index == 4 || index == 7 || byte.is_ascii_digit())
    {
        return false;
    }
    let year = parse_decimal(&bytes[0..4]);
    let month = parse_decimal(&bytes[5..7]);
    let day = parse_decimal(&bytes[8..10]);
    let Some((year, month, day)) = year.zip(month).zip(day).map(|((y, m), d)| (y, m, d)) else {
        return false;
    };
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    day >= 1 && day <= days
}

/// Parses a short all-digit ASCII slice without accepting signs or whitespace.
fn parse_decimal(value: &[u8]) -> Option<u32> {
    let mut result = 0_u32;
    // each caller supplies a short slice already checked for ASCII digits
    for byte in value {
        result = result
            .checked_mul(10)?
            .checked_add(u32::from(*byte - b'0'))?;
    }
    Some(result)
}

/// Reproduces JavaScript Number comparison and String normalization for decimal digits.
fn normalize_bounded_integer(value: &str, minimum: u16, maximum: u16) -> Option<String> {
    // the JavaScript regular expression accepts only one or more ASCII digits
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let significant = value.trim_start_matches('0');
    let canonical = if significant.is_empty() {
        "0"
    } else {
        significant
    };
    let maximum_text = maximum.to_string();
    // reject values that JavaScript Number would compare above the fixed bound
    if canonical.len() > maximum_text.len()
        || (canonical.len() == maximum_text.len() && canonical > maximum_text.as_str())
    {
        return None;
    }
    let number = canonical.parse::<u16>().ok()?;
    // enforce the distinct zero rule for fare length versus passenger counts
    if number < minimum {
        return None;
    }
    Some(number.to_string())
}

/// Sorts normalized keys and applies encodeURIComponent-compatible byte escaping.
pub(crate) fn public_query_cache_key(values: &[NormalizedQueryValue]) -> String {
    let mut sorted: Vec<_> = values.iter().collect();
    sorted.sort_by(|left, right| left.name.as_str().cmp(right.name.as_str()));
    let mut result = String::new();
    // join every canonical name-value component with one ampersand
    for (index, value) in sorted.into_iter().enumerate() {
        // omit a separator before the first component
        if index > 0 {
            result.push('&');
        }
        encode_uri_component(value.name.as_str(), &mut result);
        result.push('=');
        encode_uri_component(&value.value, &mut result);
    }
    result
}

/// Appends the ASCII subset of JavaScript encodeURIComponent used by normalized values.
fn encode_uri_component(value: &str, output: &mut String) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    // encode UTF-8 bytes while preserving encodeURIComponent's unescaped set
    for byte in value.bytes() {
        // append safe ASCII bytes directly
        if byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')'
            )
        {
            output.push(char::from(byte));
        } else {
            output.push('%');
            output.push(char::from(HEX[usize::from(byte >> 4)]));
            output.push(char::from(HEX[usize::from(byte & 0x0f)]));
        }
    }
}
