//! Transcribe the tidal cancellation scalar boundaries without DOM or time handling.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    ByteLimit,
    Allocation,
    Number(js_string_number::Error),
}

// identify the ascii word characters used by ecmascript regex boundaries
fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

// decode one or two known ascii digits without allocating
fn decimal(bytes: &[u8]) -> u8 {
    // preserve the capture's positional value
    if bytes.len() == 2 {
        (bytes[0] - b'0') * 10 + bytes[1] - b'0'
    } else {
        bytes[0] - b'0'
    }
}

// collapse ecmascript whitespace runs and trim both ends under a raw byte cap
pub fn normalize(input: &str, byte_limit: usize) -> Result<String, Error> {
    // cap the source before reserving storage or scanning it
    if input.len() > byte_limit {
        return Err(Error::ByteLimit);
    }
    let mut output = String::new();
    output
        .try_reserve(input.len())
        .map_err(|_| Error::Allocation)?;
    let mut pending_space = false;
    // project each scalar through the exact ecmascript whitespace set
    for value in input.chars() {
        // defer an interior run until a later nonspace proves it is not trailing
        if js_string_number::is_space(value) {
            pending_space = !output.is_empty();
            continue;
        }
        // emit one ascii space for a completed interior run
        if pending_space {
            output.push(' ');
            pending_space = false;
        }
        output.push(value);
    }
    Ok(output)
}

// capture the first four-digit ecmascript word-boundary match
pub fn year(normalized: &str) -> Option<u16> {
    let bytes = normalized.as_bytes();
    // reject inputs too short for the fixed capture before slicing candidates
    if bytes.len() < 4 {
        return None;
    }
    // scan candidate starts in regex left-to-right order
    for start in 0..=bytes.len() - 4 {
        // require all four ascii digits from the fixed capture
        if !bytes[start..start + 4].iter().all(u8::is_ascii_digit) {
            continue;
        }
        // require the leading ascii word boundary
        if start != 0 && is_word(bytes[start - 1]) {
            continue;
        }
        let end = start + 4;
        // require the trailing ascii word boundary
        if end != bytes.len() && is_word(bytes[end]) {
            continue;
        }
        let value = u16::from(decimal(&bytes[start..start + 2])) * 100
            + u16::from(decimal(&bytes[start + 2..end]));
        return (value != 0).then_some(value);
    }
    None
}

// capture the first greedy month and day pair at ecmascript word boundaries
pub fn month_day(normalized: &str) -> Option<(u8, u8)> {
    let bytes = normalized.as_bytes();
    // scan candidate starts in regex left-to-right order
    for start in 0..bytes.len() {
        // require the first digit and its leading ascii word boundary
        if !bytes[start].is_ascii_digit() || (start != 0 && is_word(bytes[start - 1])) {
            continue;
        }
        // try the regex's greedy two-digit month before its one-digit alternative
        for month_len in [2, 1] {
            let slash = start + month_len;
            // require a complete ascii month capture followed by its literal slash
            if slash >= bytes.len()
                || bytes[slash] != b'/'
                || !bytes[start..slash].iter().all(u8::is_ascii_digit)
            {
                continue;
            }
            let day_start = slash + 1;
            // try the regex's greedy two-digit day before its one-digit alternative
            for day_len in [2, 1] {
                let end = day_start + day_len;
                // require a complete ascii day capture
                if end > bytes.len() || !bytes[day_start..end].iter().all(u8::is_ascii_digit) {
                    continue;
                }
                // require the trailing ascii word boundary
                if end != bytes.len() && is_word(bytes[end]) {
                    continue;
                }
                return Some((
                    decimal(&bytes[start..slash]),
                    decimal(&bytes[day_start..end]),
                ));
            }
        }
    }
    None
}

// parse the exact anchored tidal clock capture and apply its period conversion
pub fn clock(normalized: &str, is_pm: bool) -> Option<(u8, u8)> {
    let bytes = normalized.as_bytes();
    // accept only one or two hour digits, a colon and two minute digits
    if !matches!(bytes.len(), 4 | 5) {
        return None;
    }
    let hour_len = bytes.len() - 3;
    // require the anchored ascii capture grammar
    if bytes[hour_len] != b':'
        || !bytes[..hour_len].iter().all(u8::is_ascii_digit)
        || !bytes[hour_len + 1..].iter().all(u8::is_ascii_digit)
    {
        return None;
    }
    let mut hour = decimal(&bytes[..hour_len]);
    let minute = decimal(&bytes[hour_len + 1..]);
    // add twelve only for the source's pre-noon pm values
    if is_pm && hour < 12 {
        hour += 12;
    }
    // convert exactly twelve am to midnight
    if !is_pm && hour == 12 {
        hour = 0;
    }
    Some((hour, minute))
}

// borrow the first digit capture from an exact resolved-href vessel parameter
pub fn vessel_id(resolved_href: &str) -> Option<&str> {
    const NAME: &[u8] = b"vessel_id=";
    let bytes = resolved_href.as_bytes();
    // scan parameter markers in regex left-to-right order
    for marker in 0..bytes.len() {
        // accept only the two source regex parameter markers
        if !matches!(bytes[marker], b'?' | b'&') {
            continue;
        }
        let name_start = marker + 1;
        let digit_start = name_start + NAME.len();
        // match the fixed parameter name with ascii-insensitive spelling
        if digit_start > bytes.len() || !bytes[name_start..digit_start].eq_ignore_ascii_case(NAME) {
            continue;
        }
        let mut end = digit_start;
        // consume the capture's maximal ascii digit run
        while end < bytes.len() && bytes[end].is_ascii_digit() {
            end += 1;
        }
        // require the regex capture's first digit
        if end == digit_start {
            continue;
        }
        return resolved_href.get(digit_start..end);
    }
    None
}

// coerce a present normalized position through the shared ecmascript number boundary
pub fn vessel_position(normalized: &str, byte_limit: usize) -> Result<Option<f64>, Error> {
    // omit only the empty normalized field used by the source object spread
    if normalized.is_empty() {
        return Ok(None);
    }
    js_string_number::coerce(normalized, byte_limit)
        .map(Some)
        .map_err(Error::Number)
}

#[cfg(test)]
#[path = "wsf_tide_scalar_tests.rs"]
mod tests;
