//! Shared header encoding and HTML escaping for route-owned redirect locations.

use std::fmt::Write;

/// Match the installed location encoder without decoding existing escapes.
pub(super) fn encode_location(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    let mut remaining = value;
    // preserve complete escapes and gather adjacent transformations like encodeurl
    while let Some(character) = remaining.chars().next() {
        if let Some(length) = encoded_run_part(remaining) {
            let mut run = length;
            // encodeurl submits each adjacent matching run to encodeURI
            while let Some(next) = encoded_run_part(&remaining[run..]) {
                run += next;
            }
            for byte in remaining[..run].bytes() {
                if byte.is_ascii_alphanumeric() || b"-_.!~*'();,/?:@&=+$,#".contains(&byte) {
                    output.push(char::from(byte));
                } else {
                    write!(&mut output, "%{byte:02X}").expect("String writes are infallible");
                }
            }
            remaining = &remaining[run..];
        } else {
            output.push(character);
            remaining = &remaining[character.len_utf8()..];
        }
    }
    output
}

/// Match either a non-URL character or one malformed escape at the cursor.
fn encoded_run_part(input: &str) -> Option<usize> {
    let character = input.chars().next()?;
    if !matches!(u32::from(character), 0x21 | 0x23..=0x3b | 0x3d | 0x3f..=0x5f | 0x61..=0x7a | 0x7c | 0x7e)
    {
        return Some(character.len_utf8());
    }
    if character != '%' {
        return None;
    }
    let mut tail = input[1..].chars();
    match (tail.next(), tail.next()) {
        (None, _) => Some(1),
        (Some(first), _) if !first.is_ascii_hexdigit() => Some(1 + first.len_utf8()),
        (Some(_), Some(second)) if !second.is_ascii_hexdigit() => Some(2 + second.len_utf8()),
        _ => None,
    }
}

/// Escape the exact Location before including it in an HTML response body.
pub(super) fn push_escaped_html(output: &mut String, location: &str) {
    for character in location.chars() {
        match character {
            '&' => output.push_str("&amp;"),
            '\'' => output.push_str("&#39;"),
            '"' => output.push_str("&quot;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            _ => output.push(character),
        }
    }
}
