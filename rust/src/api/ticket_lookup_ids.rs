//! Canonical ticket lookup-ID policy over the held exact WHATWG absolute URL parser.

#[path = "../../spikes/js_whitespace.rs"]
mod js_whitespace;

use js_whitespace::is_js_whitespace;

const LOOKUP_PARAMETERS: [&str; 5] = ["VisualID", "visualID", "visualId", "ticketId", "id"];
const QR_PREFIX: &str = "qr:";

/// The exact serialized pathname and search returned by new URL(input).
pub struct TicketLookupUrl {
    pub pathname: String,
    pub search: String,
}

/// Runtime parsing authority, without a separately implemented URL grammar.
pub trait TicketLookupUrlParser {
    /// Parse an absolute URL without a base; return absence only for a source parse failure.
    fn parse_ticket_lookup_url(&self, input: &str) -> Option<TicketLookupUrl>;
}

/// Convert one ASCII hexadecimal digit as required by URI percent decoding.
fn hex_digit(value: u8) -> Option<u8> {
    match value {
        b'0'..=b'9' => Some(value - b'0'),
        b'a'..=b'f' => Some(value - b'a' + 10),
        b'A'..=b'F' => Some(value - b'A' + 10),
        _ => None,
    }
}

/// Decode percent bytes in either strict URI component or forgiving form mode.
fn decode(value: &str, form: bool) -> Option<String> {
    let input = value.as_bytes();
    let mut bytes = Vec::with_capacity(input.len());
    let mut i = 0;
    // consume one byte or a complete percent triplet
    while i < input.len() {
        // form encoding converts a literal plus before percent decoding
        if form && input[i] == b'+' {
            bytes.push(b' ');
            i += 1;
            continue;
        }
        // invalid percent sequences are retained only by URLSearchParams
        if input[i] == b'%' {
            let pair = input
                .get(i + 1..i + 3)
                .and_then(|pair| Some((hex_digit(pair[0])? << 4) | hex_digit(pair[1])?));
            if let Some(byte) = pair {
                bytes.push(byte);
                i += 3;
                continue;
            }
            if !form {
                return None;
            }
        }
        bytes.push(input[i]);
        i += 1;
    }
    // form decoding replaces malformed UTF-8 while decodeURIComponent rejects it
    if form {
        Some(String::from_utf8_lossy(&bytes).into_owned())
    } else {
        String::from_utf8(bytes).ok()
    }
}

/// Take the first value per URLSearchParams key, then apply canonical key precedence.
fn source_query_id(search: &str) -> Option<String> {
    let search = search.strip_prefix('?').unwrap_or(search);
    let mut observed: [Option<String>; LOOKUP_PARAMETERS.len()] = Default::default();
    // empty sequences never produce a URLSearchParams entry
    for sequence in search.split('&').filter(|sequence| !sequence.is_empty()) {
        let (key, value) = sequence.split_once('=').unwrap_or((sequence, ""));
        let key = decode(key, true).expect("form decode is total");
        // a duplicate value must not override the first even when the first is blank
        if let Some(index) = LOOKUP_PARAMETERS.iter().position(|name| *name == key)
            && observed[index].is_none()
        {
            observed[index] = decode(value, true);
        }
    }
    observed.into_iter().flatten().find_map(|value| {
        let trimmed = value.trim_matches(is_js_whitespace);
        (!trimmed.is_empty()).then(|| trimmed.to_owned())
    })
}

/// Preserve raw whitespace-only input, URL query priority, last path segment and form fallback.
pub fn get_ticket_lookup_id(raw: &str, parser: &impl TicketLookupUrlParser) -> String {
    let trimmed = raw.trim_matches(is_js_whitespace);
    // the original source returns the untrimmed string when it trims to empty
    if trimmed.is_empty() {
        return raw.to_owned();
    }
    // source URL parsing and strict path decoding share one try/catch
    if let Some(url) = parser.parse_ticket_lookup_url(trimmed) {
        if let Some(id) = source_query_id(&url.search) {
            return id;
        }
        if let Some(segment) = url.pathname.split('/').rfind(|segment| !segment.is_empty())
            && let Some(id) = decode(segment, false)
        {
            return id;
        }
    }
    // source compatibility: parse the entire trimmed original string as URLSearchParams
    // after URL parsing or strict path decoding fails, or no URL ID is present
    source_query_id(trimmed).unwrap_or_else(|| trimmed.to_owned())
}

/// Decode the saved QR wrapper once, then apply the same lookup policy as public reads.
pub fn get_saved_ticket_lookup_id(raw: &str, parser: &impl TicketLookupUrlParser) -> String {
    // source compatibility: malformed encoded QR text is retained for normal lookup
    if let Some(encoded) = raw.strip_prefix(QR_PREFIX) {
        let decoded = decode(encoded, false).unwrap_or_else(|| encoded.to_owned());
        return get_ticket_lookup_id(&decoded, parser);
    }
    get_ticket_lookup_id(raw, parser)
}

#[cfg(test)]
#[path = "ticket_lookup_ids_tests.rs"]
mod tests;
