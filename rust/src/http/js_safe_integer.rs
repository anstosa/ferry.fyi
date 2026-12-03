//! JavaScript Number conversion restricted to signed safe integers.

#[path = "../../spikes/js_whitespace.rs"]
mod js_whitespace;

/// Trim the ECMAScript whitespace and line terminator set.
pub fn trim_js(input: &str) -> &str {
    // Rust's whitespace set also includes characters rejected by Number
    input.trim_matches(js_whitespace::is_js_whitespace)
}

/// Apply Number conversion and Number.isSafeInteger to a present string.
pub fn js_safe_integer(input: &str) -> Option<i64> {
    const MAX_SAFE: u64 = (1 << 53) - 1;
    let input = trim_js(input);
    // Number converts an empty present value to zero
    if input.is_empty() {
        return Some(0);
    }
    let radix = match input.as_bytes().get(..2) {
        Some(b"0x" | b"0X") => Some(16),
        Some(b"0o" | b"0O") => Some(8),
        Some(b"0b" | b"0B") => Some(2),
        _ => None,
    };
    // JavaScript rejects signs in nondecimal notation
    if let Some(radix) = radix {
        let digits = &input[2..];
        // from_str_radix alone would accept a leading plus
        if digits.starts_with('+') {
            return None;
        }
        let value = u64::from_str_radix(digits, radix).ok()?;
        return (value <= MAX_SAFE).then_some(value as i64);
    }
    let value = input.parse::<f64>().ok()?;
    // reject fractions, infinities and rounded-out-of-range integers
    (value.abs() <= MAX_SAFE as f64 && value.fract() == 0.0).then_some(value as i64)
}
