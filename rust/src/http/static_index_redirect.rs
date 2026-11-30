//! Route-owned index redirect before compression and published-file delivery.

use std::{borrow::Cow, cmp::Ordering, collections::HashSet};

const PLAIN_BODY: &[u8] = b"Moved Permanently. Redirecting to /";
const HTML_BODY: &[u8] = b"<!DOCTYPE html><head><title>Moved Permanently</title></head><body><p>Moved Permanently. Redirecting to /</p></body>";

/// The exact representation and private cache fields of the existing redirect.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct IndexRedirect {
    pub status: u16,
    pub location: &'static str,
    pub cache_control: &'static str,
    pub cdn_cache_control: &'static str,
    pub surrogate_control: &'static str,
    pub vary: &'static str,
    pub content_type: Option<&'static str>,
    pub content_length: usize,
    pub body: Option<&'static [u8]>,
}

/// Recognize the original GET route and implicit HEAD from a parsed request path.
pub fn plan_index_redirect(
    method: &str,
    path: &str,
    accept: Option<&str>,
) -> Option<IndexRedirect> {
    // Express selects its route case-insensitively, but redirect suppresses only HEAD
    if !method.eq_ignore_ascii_case("GET") && !method.eq_ignore_ascii_case("HEAD") {
        return None;
    }
    let is_head = method == "HEAD";
    let route = path.strip_suffix('/').unwrap_or(path);
    // match the Express non-strict alias before any static representation lookup
    if !route.eq_ignore_ascii_case("/index.html") {
        return None;
    }
    let (content_type, body) = match negotiate(accept) {
        Some(Offer::Plain) => (Some("text/plain; charset=utf-8"), PLAIN_BODY),
        Some(Offer::Html) => (Some("text/html; charset=utf-8"), HTML_BODY),
        None => (None, &[] as &[u8]),
    };
    Some(IndexRedirect {
        status: 301,
        location: "/",
        cache_control: "no-store",
        cdn_cache_control: "no-store",
        surrogate_control: "no-store",
        vary: "Host, Accept",
        content_type,
        content_length: body.len(),
        body: (!is_head).then_some(body),
    })
}

/// The installed redirect offers plain text before HTML.
#[derive(Clone, Copy)]
pub(super) enum Offer {
    Plain,
    Html,
}

impl Offer {
    /// Return the bare subtype used by the existing offer comparison.
    const fn subtype(self) -> &'static str {
        match self {
            Self::Plain => "plain",
            Self::Html => "html",
        }
    }
}

/// Keep internal per-offer specificity separate from final quality ordering.
#[derive(Clone, Copy)]
struct Priority {
    specificity: u8,
    quality: f64,
    ordinal: usize,
}

impl Priority {
    /// For one offer, specificity wins and equal duplicates take the later row.
    fn wins_same_offer(self, previous: Self) -> bool {
        self.specificity
            .cmp(&previous.specificity)
            .then_with(|| quality_order(self.quality, previous.quality))
            .then_with(|| self.ordinal.cmp(&previous.ordinal))
            .is_gt()
    }
}

/// Treat NaN like a falsy JS subtraction result only for comparisons.
fn quality_order(left: f64, right: f64) -> Ordering {
    left.partial_cmp(&right).unwrap_or(Ordering::Equal)
}

/// Select the exact Express redirect offer without parsing unrelated media types.
pub(super) fn negotiate(accept: Option<&str>) -> Option<Offer> {
    // accepts returns the first offer when the header itself is absent or falsey
    let Some(accept) = accept.filter(|header| !header.is_empty()) else {
        return Some(Offer::Plain);
    };
    let offers = [Offer::Plain, Offer::Html];
    let mut selected = [None::<Priority>; 2];
    let mut cursor = 0;
    let mut ordinal = 0;
    // advance using the actual content-type cursor, including escaped quoted values
    while cursor < accept.len() {
        let (spec, next_cursor) = parse_media(accept, cursor);
        cursor = next_cursor;
        ordinal += 1;
        let Some(spec) = spec else {
            continue;
        };
        for (offer, entry) in offers.iter().zip(&mut selected) {
            let specificity = if spec.subtype.eq_ignore_ascii_case(offer.subtype()) {
                spec.specificity | 2
            } else if spec.subtype == "*" {
                spec.specificity
            } else {
                continue;
            };
            let next = Priority {
                specificity,
                ordinal,
                quality: spec.quality,
            };
            // the negotiator's initial wildcard rank has specificity zero and quality zero
            let eligible =
                specificity > 0 || spec.quality.partial_cmp(&0.0) != Some(Ordering::Less);
            if eligible && entry.is_none_or(|previous| next.wins_same_offer(previous)) {
                *entry = Some(next);
            }
        }
    }
    let [plain, html] = selected.map(|entry| entry.filter(|row| row.quality > 0.0));
    match (plain, html) {
        (Some(plain), Some(html)) => {
            // across offers prefer higher quality, then specificity, then earlier source order
            let ord = quality_order(plain.quality, html.quality)
                .then_with(|| plain.specificity.cmp(&html.specificity))
                .then_with(|| html.ordinal.cmp(&plain.ordinal));
            Some(if ord.is_lt() {
                Offer::Html
            } else {
                Offer::Plain
            })
        }
        (Some(_), None) => Some(Offer::Plain),
        (None, Some(_)) => Some(Offer::Html),
        (None, None) => None,
    }
}

/// One installed negotiator media specification eligible for these two offers.
struct MediaSpec<'a> {
    subtype: &'a str,
    specificity: u8,
    quality: f64,
}

/// Read one row through the installed content-type comma/parameter grammar.
fn parse_media(input: &str, cursor: usize) -> (Option<MediaSpec<'_>>, usize) {
    let start = skip_ows(input, cursor);
    let mut cursor = skip_value(input, start);
    let identity = input[start..cursor].trim_end_matches(is_ows);
    let mut spec = offer_identity(identity);
    let mut quality_seen = false;
    let mut seen = HashSet::<Cow<'_, str>>::new();
    // parse parameters even for unrelated types, since quoted commas change row boundaries
    'parameter: while cursor < input.len() && input.as_bytes()[cursor] != b',' {
        let key_start = skip_ows(input, cursor + 1);
        cursor = key_start;
        while cursor < input.len() {
            match input.as_bytes()[cursor] {
                b',' => break 'parameter,
                b';' => continue 'parameter,
                b'=' => {
                    let key = input[key_start..cursor].trim_end_matches(is_ows);
                    let start = skip_ows(input, cursor + 1);
                    let (value, stop) = if input.as_bytes().get(start) == Some(&b'"') {
                        read_quoted(input, start + 1)
                    } else {
                        let end = skip_value(input, start);
                        (
                            Some(Cow::Borrowed(input[start..end].trim_end_matches(is_ows))),
                            end,
                        )
                    };
                    cursor = stop;
                    if let (Some(value), Some(current)) = (value, &mut spec) {
                        // the common q-only list never allocates a parameter collection
                        if key.eq_ignore_ascii_case("q") {
                            if !quality_seen {
                                quality_seen = true;
                                if !value.is_empty() {
                                    current.quality = parse_float(&value);
                                }
                            }
                        } else {
                            let key = lowercase_key(key);
                            // a rejected first value can never be replaced by a later duplicate
                            if value.is_empty() || value == "*" {
                                seen.insert(key);
                                current.specificity |= 1;
                            } else if !seen.contains(&key) {
                                spec = None;
                            }
                        }
                    }
                    continue 'parameter;
                }
                _ => cursor += 1,
            }
        }
    }
    (spec, cursor + 1)
}

/// Recognize only the installed redirect's text and wildcard candidates.
fn offer_identity(identity: &str) -> Option<MediaSpec<'_>> {
    let (media, subtype) = identity.split_once('/')?;
    let specificity = if media.eq_ignore_ascii_case("text") {
        4
    } else if media == "*" {
        0
    } else {
        return None;
    };
    Some(MediaSpec {
        subtype,
        specificity,
        quality: 1.0,
    })
}

/// Stop a bare media or parameter value at its next structural delimiter.
fn skip_value(input: &str, start: usize) -> usize {
    input.as_bytes()[start..]
        .iter()
        .position(|byte| matches!(byte, b';' | b','))
        .map_or(input.len(), |offset| start + offset)
}

/// Unwrap a valid quoted pair and leave an unterminated value unset.
fn read_quoted(input: &str, start: usize) -> (Option<Cow<'_, str>>, usize) {
    let mut cursor = start;
    let mut segment = start;
    let mut decoded = None::<String>;
    // only quoted backslashes and closing quotes affect cursor advancement
    while let Some(byte) = input.as_bytes().get(cursor) {
        if *byte == b'"' {
            let tail = &input[segment..cursor];
            let value = if let Some(mut text) = decoded {
                text.push_str(tail);
                Cow::Owned(text)
            } else {
                Cow::Borrowed(tail)
            };
            return (Some(value), skip_value(input, cursor + 1));
        }
        if *byte == b'\\' && cursor + 1 < input.len() {
            let text = decoded.get_or_insert_with(String::new);
            text.push_str(&input[segment..cursor]);
            let escaped = input[cursor + 1..]
                .chars()
                .next()
                .expect("checked escape width");
            text.push(escaped);
            cursor += 1 + escaped.len_utf8();
            segment = cursor;
        } else {
            cursor += 1;
        }
    }
    (None, input.len())
}

/// Skip exactly the content-type parser's SP and HTAB.
fn skip_ows(input: &str, start: usize) -> usize {
    start
        + input.as_bytes()[start..]
            .iter()
            .take_while(|byte| matches!(byte, b' ' | b'\t'))
            .count()
}

/// Classify optional HTTP whitespace without Unicode expansion.
fn is_ows(value: char) -> bool {
    matches!(value, ' ' | '\t')
}

/// Keep lowercase ASCII borrowed; preserve default Unicode case for other keys.
fn lowercase_key(key: &str) -> Cow<'_, str> {
    if key
        .bytes()
        .all(|byte| byte.is_ascii() && !byte.is_ascii_uppercase())
    {
        Cow::Borrowed(key)
    } else {
        Cow::Owned(key.to_lowercase())
    }
}

/// Parse only the longest numeric prefix that JavaScript parseFloat consumes.
fn parse_float(value: &str) -> f64 {
    let value = value.trim_start_matches(js_space);
    let bytes = value.as_bytes();
    let mut stop = usize::from(
        bytes
            .first()
            .is_some_and(|byte| matches!(byte, b'+' | b'-')),
    );
    if value[stop..].starts_with("Infinity") {
        return if value.starts_with('-') {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        };
    }
    let before = stop;
    stop = digits(bytes, stop);
    let mut has_digits = stop > before;
    if bytes.get(stop) == Some(&b'.') {
        stop += 1;
        let fractional = stop;
        stop = digits(bytes, stop);
        has_digits |= stop > fractional;
    }
    if !has_digits {
        return f64::NAN;
    }
    // an exponent without digits is not part of the numeric prefix
    if bytes
        .get(stop)
        .is_some_and(|byte| matches!(byte, b'e' | b'E'))
    {
        let mut exponent = stop + 1;
        if bytes
            .get(exponent)
            .is_some_and(|byte| matches!(byte, b'+' | b'-'))
        {
            exponent += 1;
        }
        let end = digits(bytes, exponent);
        if end > exponent {
            stop = end;
        }
    }
    value[..stop].parse().unwrap_or(f64::NAN)
}

/// Scan an ASCII decimal run without copying text.
fn digits(bytes: &[u8], start: usize) -> usize {
    start
        + bytes[start..]
            .iter()
            .take_while(|byte| byte.is_ascii_digit())
            .count()
}

/// The exact JavaScript whitespace set used by trim and the media regex.
fn js_space(value: char) -> bool {
    matches!(
        value,
        '\t'..='\r' | ' ' | '\u{00a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}'
            | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}'
    )
}
