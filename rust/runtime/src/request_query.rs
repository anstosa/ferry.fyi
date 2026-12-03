//! Decode exact query keys as the installed Express simple parser does.

const MAX_PAIRS: usize = 1_000;

pub(super) enum Parameter {
    Missing,
    Scalar(String),
    Multiple,
}

/// Select one decoded key and preserve repeated keys as a non-scalar input.
pub(super) fn parameter(query: Option<&str>, name: &str) -> Parameter {
    let mut result = Parameter::Missing;
    // Express uses Node querystring's default 1000-pair bound, including empty segments
    for pair in query.unwrap_or_default().split('&').take(MAX_PAIRS) {
        // a raw empty pair is ignored rather than creating an empty key
        if pair.is_empty() {
            continue;
        }
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        // bracket notation is literal under the installed simple query parser
        if decode_form(key) != name {
            continue;
        }
        if matches!(result, Parameter::Scalar(_)) {
            return Parameter::Multiple;
        }
        result = Parameter::Scalar(decode_form(value));
    }
    result
}

/// Apply forgiving URL-form decoding with replacement for malformed UTF-8.
pub(super) fn decode_form(value: &str) -> String {
    let input = value.as_bytes();
    let mut decoded = Vec::with_capacity(input.len());
    let mut index = 0;
    // consume one literal byte or one complete percent triplet per iteration
    while index < input.len() {
        if input[index] == b'+' {
            decoded.push(b' ');
            index += 1;
            continue;
        }
        if input[index] == b'%' {
            let encoded = input
                .get(index + 1..index + 3)
                .and_then(|pair| Some((hex(pair[0])? << 4) | hex(pair[1])?));
            // WHATWG form parsing retains a malformed percent mark literally
            if let Some(byte) = encoded {
                decoded.push(byte);
                index += 3;
                continue;
            }
        }
        decoded.push(input[index]);
        index += 1;
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

/// Decode one ASCII hexadecimal digit.
const fn hex(value: u8) -> Option<u8> {
    match value {
        b'0'..=b'9' => Some(value - b'0'),
        b'a'..=b'f' => Some(value - b'a' + 10),
        b'A'..=b'F' => Some(value - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Preserve the actual parser's key decoding and maximum pair positions.
    #[test]
    fn selects_literal_scalar_only_within_the_node_pair_limit() {
        assert!(
            matches!(parameter(Some("%70eriod=month&period[]=week"), "period"),
            Parameter::Scalar(value) if value == "month")
        );
        assert!(matches!(
            parameter(Some("period&%70eriod=all"), "period"),
            Parameter::Multiple
        ));
        assert!(
            matches!(parameter(Some(&format!("{}period=week", "&".repeat(999))), "period"),
            Parameter::Scalar(value) if value == "week")
        );
        assert!(matches!(
            parameter(Some(&format!("{}period=week", "&".repeat(1_000))), "period"),
            Parameter::Missing
        ));
    }
}
