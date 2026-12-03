//! Canonical scalar serialization for Rust public snapshot producers.

/// Reuse one exact ECMAScript number formatter across every snapshot writer.
#[path = "../../spikes/js_number_text.rs"]
pub mod js_number_text;

pub const MAX_JAVASCRIPT_DATE_MILLIS: i64 = 8_640_000_000_000_000;

/// encode valid rust unicode with JSON.stringify-compatible string escapes.
pub fn push_json_string(output: &mut Vec<u8>, value: &str) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let bytes = value.as_bytes();
    output.push(b'"');
    let mut start = 0;
    // copy unchanged UTF-8 spans and encode only JSON-significant ASCII bytes
    for (index, &byte) in bytes.iter().enumerate() {
        let escaped = match byte {
            b'"' => b'"',
            b'\\' => b'\\',
            b'\x08' => b'b',
            b'\x0c' => b'f',
            b'\n' => b'n',
            b'\r' => b'r',
            b'\t' => b't',
            0..=31 => b'u',
            _ => continue,
        };
        output.extend_from_slice(&bytes[start..index]);
        output.extend_from_slice(&[b'\\', escaped]);
        // other control bytes use the fixed lowercase JSON unicode escape
        if escaped == b'u' {
            output.extend_from_slice(&[
                b'0',
                b'0',
                HEX[(byte >> 4) as usize],
                HEX[(byte & 15) as usize],
            ]);
        }
        start = index + 1;
    }
    output.extend_from_slice(&bytes[start..]);
    output.push(b'"');
}

/// format one ECMAScript Date-range millisecond value as Date.toISOString.
pub fn ecmascript_iso(epoch_millis: i64) -> Option<String> {
    // date rejects values outside its inclusive time clip boundary
    if !(-MAX_JAVASCRIPT_DATE_MILLIS..=MAX_JAVASCRIPT_DATE_MILLIS).contains(&epoch_millis) {
        return None;
    }
    const DAY_MILLIS: i64 = 86_400_000;
    let day = epoch_millis.div_euclid(DAY_MILLIS);
    let day_millis = epoch_millis.rem_euclid(DAY_MILLIS);
    let (year, month, date) = civil_from_unix_day(day);
    let hour = day_millis / 3_600_000;
    let minute = day_millis % 3_600_000 / 60_000;
    let second = day_millis % 60_000 / 1_000;
    let millis = day_millis % 1_000;
    let year = match year {
        0..=9_999 => format!("{year:04}"),
        _ => format!("{year:+07}"),
    };
    Some(format!(
        "{year}-{month:02}-{date:02}T{hour:02}:{minute:02}:{second:02}.{millis:03}Z"
    ))
}

/// convert a Unix day number into the proleptic Gregorian calendar.
fn civil_from_unix_day(day: i64) -> (i64, i64, i64) {
    let shifted = day + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let date = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = month_prime
        + match month_prime < 10 {
            true => 3,
            false => -9,
        };
    year += i64::from(month <= 2);
    (year, month, date)
}
