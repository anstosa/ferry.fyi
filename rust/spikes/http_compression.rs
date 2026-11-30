//! P3 response selection spike. Does not parse HTTP framing or encode a body.

const THRESHOLD: u64 = 1024;
const TOKENS: [&str; 4] = ["br", "gzip", "deflate", "identity"];
const IDENTITY: usize = 3;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Coding {
    Brotli,
    Gzip,
    Zlib,
}

/// Response facts after routing and conditional handling.
pub struct Response<'a> {
    pub compressible: bool,
    /// The valid explicit content length, if any.
    pub content_length: Option<u64>,
    /// The length known when ending before the headers were written.
    pub estimated_end_chunk_length: Option<u64>,
    pub head: bool,
    pub content_encoding: Option<&'a str>,
    pub cache_control: Option<&'a str>,
}

#[derive(Debug, Eq, PartialEq)]
pub struct Selection {
    /// A new encoder to apply; None leaves any existing coding alone.
    pub coding: Option<Coding>,
    pub vary_accept_encoding: bool,
}

#[derive(Clone, Copy)]
struct Priority {
    quality: f64,
    position: usize,
}

// use the same whitespace classes as the installed javascript middleware
pub(super) fn js_whitespace(ch: char) -> bool {
    matches!(
        ch,
        '\u{0009}'..='\u{000d}' | '\u{0020}' | '\u{00a0}' | '\u{1680}'
            | '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}'
            | '\u{205f}' | '\u{3000}' | '\u{feff}'
    )
}

// count the leading decimal digits without allocating
fn digits(bytes: &[u8]) -> usize {
    bytes
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .count()
}

// match the number prefix consumed by the legacy quality parser
fn quality_prefix(value: &str) -> f64 {
    let value = value.trim_start_matches(js_whitespace);
    let bytes = value.as_bytes();
    let sign = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
    // keep the legacy signed infinity spelling
    if value[sign..].starts_with("Infinity") {
        return if bytes[0] == b'-' {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        };
    }
    let integral = digits(&bytes[sign..]);
    let mut end = sign + integral;
    let mut fractional = 0;
    // a fraction can start at the decimal point
    if bytes.get(end) == Some(&b'.') {
        fractional = digits(&bytes[end + 1..]);
        end += 1 + fractional;
    }
    // reject strings without any decimal digits
    if integral + fractional == 0 {
        return f64::NAN;
    }
    // use only a complete exponent
    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        let start = end + 1;
        let exponent = start + usize::from(matches!(bytes.get(start), Some(b'+' | b'-')));
        let count = digits(&bytes[exponent..]);
        if count != 0 {
            end = exponent + count;
        }
    }
    value[..end].parse().unwrap_or(f64::NAN)
}

// distinguish coding and first case-sensitive quality parameter
fn member(item: &str) -> Option<(&str, f64)> {
    let (name, parameters) = item
        .trim_matches(js_whitespace)
        .split_once(';')
        .unwrap_or((item, ""));
    let name = name.trim_matches(js_whitespace);
    // match the legacy token and parameter boundaries
    if name.is_empty()
        || name.chars().any(js_whitespace)
        || parameters.contains(['\r', '\n', '\u{2028}', '\u{2029}'])
    {
        return None;
    }
    // preserve the first quality entry and the part before another equals sign
    for parameter in parameters.split(';') {
        let mut fields = parameter.trim_matches(js_whitespace).split('=');
        if fields.next() == Some("q") {
            return Some((name, quality_prefix(fields.next().unwrap_or(""))));
        }
    }
    Some((name, 1.0))
}

// same specificity ties replace earlier members
fn record(slot: &mut Option<Priority>, next: Priority) {
    // unordered comparisons follow the legacy index comparison
    if slot.is_none_or(|old| {
        next.quality.is_nan() || old.quality.is_nan() || next.quality >= old.quality
    }) {
        *slot = Some(next);
    }
}

// compare without sorting the common fixed set of four choices
fn outranks(candidate: (usize, Priority, bool), current: (usize, Priority, bool)) -> bool {
    let (index, next, exact) = candidate;
    let (other, prior, prior_exact) = current;
    // unequal positive qualities always have priority
    if next.quality != prior.quality {
        return next.quality > prior.quality;
    }
    // the middleware prefers br then gzip regardless of specificity on ties
    if index < 2 || other < 2 {
        return index < other;
    }
    (exact, core::cmp::Reverse(next.position)) > (prior_exact, core::cmp::Reverse(prior.position))
}

// choose a coding with the installed origin's ordering
fn negotiate(header: &str) -> Option<Coding> {
    let mut exact = [None; TOKENS.len()];
    let mut wildcard = None;
    let mut seen_wildcard = false;
    let mut lowest = 1.0_f64;
    let mut count = 0;
    // keep one slot per provided coding and a shared wildcard priority
    for (position, item) in header.split(',').enumerate() {
        count = position + 1;
        let Some((name, quality)) = member(item) else {
            continue;
        };
        // include unsupported codings in the implicit identity quality
        if quality != 0.0 && !quality.is_nan() {
            lowest = lowest.min(quality);
        }
        let next = Priority { quality, position };
        if name == "*" {
            seen_wildcard = true;
            // a wildcard initially competes with the zero-quality default
            if wildcard.is_some() || quality >= 0.0 || quality.is_nan() {
                record(&mut wildcard, next);
            }
        } else if let Some(index) = TOKENS
            .iter()
            .position(|token| name.eq_ignore_ascii_case(token))
        {
            record(&mut exact[index], next);
        }
    }
    // a wildcard counts as explicit identity coverage even with zero quality
    if exact[IDENTITY].is_none() && !seen_wildcard {
        exact[IDENTITY] = Some(Priority {
            quality: lowest,
            position: count,
        });
    }
    let mut best = None;
    // explicit preferences override wildcard quality for their own coding
    for (index, explicit) in exact.into_iter().enumerate() {
        let Some(priority) = explicit.or(wildcard).filter(|item| item.quality > 0.0) else {
            continue;
        };
        let candidate = (index, priority, explicit.is_some());
        if best.is_none_or(|old| outranks(candidate, old)) {
            best = Some(candidate);
        }
    }
    match best.map(|(index, _, _)| index) {
        Some(0) => Some(Coding::Brotli),
        Some(1) => Some(Coding::Gzip),
        Some(2) => Some(Coding::Zlib),
        _ => None,
    }
}

// detect a bare no-transform directive before adding vary
fn no_transform(cache_control: &str) -> bool {
    cache_control.split(',').any(|part| {
        part.trim_matches(js_whitespace)
            .eq_ignore_ascii_case("no-transform")
    })
}

/// Accepts the prepared header values, not socket bytes or a MIME classification.
pub fn select(response: &Response<'_>, accept_encoding: Option<&str>) -> Selection {
    // type filtering and no-transform happen before response variation
    let vary_accept_encoding =
        response.compressible && !response.cache_control.is_some_and(no_transform);
    let already_encoded = !matches!(response.content_encoding, None | Some("" | "identity"));
    let too_small = [response.content_length, response.estimated_end_chunk_length]
        .into_iter()
        .flatten()
        .any(|length| length < THRESHOLD);
    // preserve known lengths and existing coding on bypass
    let coding = if !vary_accept_encoding || already_encoded || too_small || response.head {
        None
    } else {
        accept_encoding.and_then(negotiate)
    };
    Selection {
        coding,
        vary_accept_encoding,
    }
}
