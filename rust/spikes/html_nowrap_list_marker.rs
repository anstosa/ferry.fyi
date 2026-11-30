//! ECMAScript number coercion and ordered-list marker text for html-to-text 10.0.1.
//! The caller owns list prefixes, item alignment, and the post-marker index increment.

use html_nowrap_layout::ecma_space;

const MAX_MARKER_BYTES: usize = 256;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum MarkerError {
    Rejected,
    Allocation,
}

// parse the exact Number(attribute || "1") boundary used for ordered lists
pub(crate) fn start(raw: &str) -> f64 {
    // javascript applies the default before StringNumericLiteral whitespace trimming
    if raw.is_empty() {
        return 1.0;
    }
    let input = raw.trim_matches(ecma_space);
    // a nonempty whitespace-only attribute is truthy before Number converts it to zero
    if input.is_empty() {
        return 0.0;
    }
    // infinity is the only accepted nondecimal word and remains case-sensitive
    match input {
        "Infinity" | "+Infinity" => return f64::INFINITY,
        "-Infinity" => return f64::NEG_INFINITY,
        _ => {}
    }
    // signed nondecimal prefixes are invalid StringNumericLiterals
    if let Some(body) = input
        .strip_prefix("0x")
        .or_else(|| input.strip_prefix("0X"))
    {
        return radix(body, 4, |byte| match byte {
            b'0'..=b'9' => Some(byte - b'0'),
            b'a'..=b'f' => Some(byte - b'a' + 10),
            b'A'..=b'F' => Some(byte - b'A' + 10),
            _ => None,
        });
    }
    if let Some(body) = input
        .strip_prefix("0b")
        .or_else(|| input.strip_prefix("0B"))
    {
        return radix(body, 1, |byte| match byte {
            b'0' | b'1' => Some(byte - b'0'),
            _ => None,
        });
    }
    if let Some(body) = input
        .strip_prefix("0o")
        .or_else(|| input.strip_prefix("0O"))
    {
        return radix(body, 3, |byte| match byte {
            b'0'..=b'7' => Some(byte - b'0'),
            _ => None,
        });
    }
    // validate ECMAScript decimal grammar before using Rust's correctly rounded conversion
    if !decimal(input.as_bytes()) {
        return f64::NAN;
    }
    input.parse::<f64>().unwrap_or(f64::NAN)
}

// validate decimal digits, optional point, and optional signed exponent
fn decimal(bytes: &[u8]) -> bool {
    let mut at = 0;
    // consume the only permitted leading signs
    if bytes
        .get(at)
        .is_some_and(|byte| matches!(byte, b'+' | b'-'))
    {
        at += 1;
    }
    let integer = digits(bytes, &mut at);
    let fraction = if bytes.get(at) == Some(&b'.') {
        at += 1;
        digits(bytes, &mut at)
    } else {
        0
    };
    // one side of the decimal point must contain a digit
    if integer + fraction == 0 {
        return false;
    }
    if bytes
        .get(at)
        .is_some_and(|byte| matches!(byte, b'e' | b'E'))
    {
        at += 1;
        // exponent signs are valid only after an exponent marker
        if bytes
            .get(at)
            .is_some_and(|byte| matches!(byte, b'+' | b'-'))
        {
            at += 1;
        }
        if digits(bytes, &mut at) == 0 {
            return false;
        }
    }
    at == bytes.len()
}

// advance over one maximal ascii digit run without allocation
fn digits(bytes: &[u8], at: &mut usize) -> usize {
    let start = *at;
    // non-ascii numerals are not decimal StringNumericLiteral digits
    while bytes.get(*at).is_some_and(u8::is_ascii_digit) {
        *at += 1;
    }
    *at - start
}

// correctly round an arbitrary power-of-two-radix integer into binary64
fn radix(body: &str, bits: usize, digit: impl Fn(u8) -> Option<u8>) -> f64 {
    // an empty prefix body is invalid rather than zero
    if body.is_empty() {
        return f64::NAN;
    }
    let mut first = None;
    let mut first_value = 0_u8;
    // validate the complete source before considering its numeric prefix
    for (position, byte) in body.bytes().enumerate() {
        let Some(value) = digit(byte) else {
            return f64::NAN;
        };
        if first.is_none() && value != 0 {
            first = Some(position);
            first_value = value;
        }
    }
    let Some(first) = first else {
        return 0.0;
    };
    let first_bits =
        usize::try_from(u8::BITS - first_value.leading_zeros()).expect("digit bits fit");
    let bit_length = first_bits.saturating_add((body.len() - first - 1).saturating_mul(bits));
    // every integer above binary64's maximum exponent is infinite after rounding
    if bit_length > 1024 {
        return f64::INFINITY;
    }
    let mut significand = 0_u64;
    let mut seen = 0_usize;
    let mut round = false;
    let mut sticky = false;
    // traverse significant source bits from most to least significant
    for (position, byte) in body.as_bytes()[first..].iter().copied().enumerate() {
        // the first pass proved every byte has a value under the same decoder
        let value = digit(byte).expect("validated radix digit");
        let width = if position == 0 { first_bits } else { bits };
        for shift in (0..width).rev() {
            let bit = (value >> shift) & 1;
            if seen < 53 {
                significand = (significand << 1) | u64::from(bit);
            } else if seen == 53 {
                round = bit != 0;
            } else {
                sticky |= bit != 0;
            }
            seen += 1;
        }
    }
    // binary64 rounds halfway cases to an even significand
    if round && (sticky || significand & 1 != 0) {
        significand += 1;
    }
    let exponent = bit_length.saturating_sub(53);
    (significand as f64) * 2_f64.powi(i32::try_from(exponent).expect("binary64 exponent fits"))
}

// produce only the marker body selected by the installed list formatter
pub(crate) fn number(index: f64, kind: &str) -> Result<String, MarkerError> {
    match kind {
        "a" => letters(index, b'a'),
        "A" => letters(index, b'A'),
        "i" => roman(index, true),
        "I" => roman(index, false),
        // unknown types select the same decimal marker as type 1
        _ => js_number(index),
    }
}

// reproduce numberToLetterSequence, including its first-step floating remainder
fn letters(mut value: f64, base: u8) -> Result<String, MarkerError> {
    let mut units = [0_u16; 8];
    let mut count = 0;
    loop {
        value -= 1.0;
        let remainder = value % 26.0;
        // fromcharcode applies ToUint16 and later UTF-8 encoding replaces lone surrogates
        let code = to_uint16(f64::from(base) + remainder);
        units[count] = if (0xD800..=0xDFFF).contains(&code) {
            0xFFFD
        } else {
            code
        };
        count += 1;
        value = f64::from(to_int32(value / 26.0));
        // after the first ToInt32 at most seven more base-26 digits remain
        if value <= 0.0 {
            break;
        }
    }
    let mut output = String::new();
    output
        .try_reserve(count * 3)
        .map_err(|_| MarkerError::Allocation)?;
    // javascript reverses numeric digit results before String.fromCharCode
    for &unit in units[..count].iter().rev() {
        let ch = char::from_u32(u32::from(unit)).ok_or(MarkerError::Rejected)?;
        output.push(ch);
    }
    bounded(output)
}

// reproduce numberToRoman over the ECMAScript number string's individual characters
fn roman(value: f64, lowercase: bool) -> Result<String, MarkerError> {
    let wire = js_number(value)?;
    let mut pieces = Vec::new();
    pieces
        .try_reserve_exact(wire.chars().count())
        .map_err(|_| MarkerError::Allocation)?;
    // the reference maps the reversed number string with the reversed position as magnitude
    for (index, ch) in wire.chars().rev().enumerate() {
        let digit = ch.to_digit(10).map_or(f64::NAN, f64::from);
        pieces.push(roman_piece(digit, index)?);
    }
    let mut output = String::new();
    // reject before a piecewise join can exceed the fixed marker boundary
    let size = pieces.iter().try_fold(0_usize, |size, piece| {
        size.checked_add(piece.len()).ok_or(MarkerError::Rejected)
    })?;
    if size > MAX_MARKER_BYTES {
        return Err(MarkerError::Rejected);
    }
    output
        .try_reserve_exact(size)
        .map_err(|_| MarkerError::Allocation)?;
    for piece in pieces.into_iter().rev() {
        output.push_str(&piece);
    }
    if lowercase {
        output.make_ascii_lowercase();
    }
    Ok(output)
}

// render one reversed Roman digit with javascript's undefined-array semantics
fn roman_piece(value: f64, index: usize) -> Result<String, MarkerError> {
    const I: [&str; 4] = ["I", "X", "C", "M"];
    const V: [&str; 3] = ["V", "L", "D"];
    let mut output = String::new();
    output
        .try_reserve_exact(18)
        .map_err(|_| MarkerError::Allocation)?;
    if value % 5.0 < 4.0 {
        // a missing receiver throws before repeat can convert its count
        let repeated = I.get(index).ok_or(MarkerError::Rejected)?;
        if value >= 5.0 {
            output.push_str(V.get(index).copied().unwrap_or("undefined"));
        }
        // only ordinary digits enter this branch, so repeat count is zero through three
        for _ in 0..((value % 5.0) as usize) {
            output.push_str(repeated);
        }
    } else {
        let right = if value < 5.0 {
            V.get(index)
        } else {
            I.get(index + 1)
        };
        // two undefined operands add numerically to NaN; one string operand concatenates
        match (I.get(index), right) {
            (None, None) => output.push_str("NaN"),
            (left, right) => {
                output.push_str(left.copied().unwrap_or("undefined"));
                output.push_str(right.copied().unwrap_or("undefined"));
            }
        }
    }
    bounded(output)
}

// format a binary64 with ECMAScript's decimal/exponential display thresholds
fn js_number(value: f64) -> Result<String, MarkerError> {
    let output = if value.is_nan() {
        "NaN".to_owned()
    } else if value == f64::INFINITY {
        "Infinity".to_owned()
    } else if value == f64::NEG_INFINITY {
        "-Infinity".to_owned()
    } else if value == 0.0 {
        "0".to_owned()
    } else if value.fract() == 0.0 && value.abs() <= 9_007_199_254_740_991.0 {
        // ordinary list counters use a stack buffer and one fallible result allocation
        safe_integer(value as i64)?
    } else {
        // Rust and ECMAScript choose opposite shortest digits at exact decimal midpoints
        let scientific = value.abs() >= 1e21 || value.abs() < 1e-6;
        let rust = if scientific {
            format!("{value:e}")
        } else {
            value.to_string()
        };
        let (negative, mut digits, mut power) = decimal_components(&rust)?;
        let selected = digits.parse::<u128>().map_err(|_| MarkerError::Rejected)?;
        // ECMAScript resolves an exact midpoint to the candidate ending in an even digit
        if selected & 1 != 0 && is_midpoint(value.abs(), selected, power) {
            digits = (selected - 1).to_string();
            // discard zeroes made redundant by the corrected shortest candidate
            while digits.ends_with('0') {
                digits.pop();
                power += 1;
            }
        }
        format_decimal(negative, &digits, power, scientific)?
    };
    bounded(output)
}

// encode one exactly representable safe integer without a formatting allocation
fn safe_integer(value: i64) -> Result<String, MarkerError> {
    let mut digits = [0_u8; 16];
    let mut count = 0;
    let mut remaining = value.unsigned_abs();
    // extract at least one digit even though the public caller handles zero earlier
    loop {
        digits[count] = u8::try_from(remaining % 10).expect("decimal digit fits");
        count += 1;
        remaining /= 10;
        // the quotient reaches zero within the fixed safe-integer buffer
        if remaining == 0 {
            break;
        }
    }
    let size = count + usize::from(value < 0);
    let mut output = String::new();
    output
        .try_reserve_exact(size)
        .map_err(|_| MarkerError::Allocation)?;
    // retain the sign before reversing the extracted decimal digits
    if value < 0 {
        output.push('-');
    }
    for digit in digits[..count].iter().rev() {
        output.push(char::from(b'0' + digit));
    }
    Ok(output)
}

// recover integer digits and their decimal power from one Rust shortest representation
fn decimal_components(value: &str) -> Result<(bool, String, i32), MarkerError> {
    let (negative, unsigned) = value
        .strip_prefix('-')
        .map_or((false, value), |rest| (true, rest));
    let (mantissa, exponent) = unsigned.split_once('e').map_or((unsigned, 0), |(m, e)| {
        (m, e.parse::<i32>().unwrap_or(i32::MAX))
    });
    if exponent == i32::MAX {
        return Err(MarkerError::Rejected);
    }
    let fraction = mantissa.split_once('.').map_or(0, |(_, tail)| tail.len());
    let mut digits = String::new();
    digits
        .try_reserve_exact(mantissa.len())
        .map_err(|_| MarkerError::Allocation)?;
    // remove the one decimal separator without changing any selected digits
    for ch in mantissa.chars() {
        if ch != '.' {
            digits.push(ch);
        }
    }
    let power = exponent
        .checked_sub(i32::try_from(fraction).map_err(|_| MarkerError::Rejected)?)
        .ok_or(MarkerError::Rejected)?;
    Ok((negative, digits, power))
}

// detect equality with the midpoint immediately below Rust's chosen decimal candidate
fn is_midpoint(value: f64, selected: u128, power: i32) -> bool {
    let Some(mut odd) = selected
        .checked_mul(2)
        .and_then(|value| value.checked_sub(1))
    else {
        return false;
    };
    let target_exponent;
    if power >= 0 {
        // 10^p / 2 is 5^p times 2^(p-1)
        for _ in 0..power {
            let Some(next) = odd.checked_mul(5) else {
                return false;
            };
            odd = next;
        }
        target_exponent = power - 1;
    } else {
        // an odd binary rational can equal the midpoint only after all factors of five divide out
        for _ in 0..power.unsigned_abs() {
            if !odd.is_multiple_of(5) {
                return false;
            }
            odd /= 5;
        }
        target_exponent = power - 1;
    }
    let bits = value.to_bits();
    let encoded_exponent = i32::try_from((bits >> 52) & 0x7ff).expect("binary exponent fits");
    let mut mantissa = bits & ((1_u64 << 52) - 1);
    let mut binary_exponent = if encoded_exponent == 0 {
        -1074
    } else {
        mantissa |= 1_u64 << 52;
        encoded_exponent - 1023 - 52
    };
    // compare canonical odd-integer times power-of-two representations
    let zeros = mantissa.trailing_zeros();
    mantissa >>= zeros;
    binary_exponent += i32::try_from(zeros).expect("mantissa width fits");
    u128::from(mantissa) == odd && binary_exponent == target_exponent
}

// render corrected digits under ECMAScript's fixed/exponential thresholds
fn format_decimal(
    negative: bool,
    digits: &str,
    power: i32,
    scientific: bool,
) -> Result<String, MarkerError> {
    let mut output = String::new();
    let digits_len = i32::try_from(digits.len()).map_err(|_| MarkerError::Rejected)?;
    let decimal = digits_len.checked_add(power).ok_or(MarkerError::Rejected)?;
    let reserve = if scientific {
        digits.len().checked_add(16)
    } else {
        digits
            .len()
            .checked_add(decimal.unsigned_abs() as usize)
            .and_then(|size| size.checked_add(16))
    }
    .ok_or(MarkerError::Rejected)?;
    if reserve > MAX_MARKER_BYTES {
        return Err(MarkerError::Rejected);
    }
    output
        .try_reserve_exact(reserve)
        .map_err(|_| MarkerError::Allocation)?;
    if negative {
        output.push('-');
    }
    if scientific {
        let exponent = decimal - 1;
        output.push_str(&digits[..1]);
        if digits.len() != 1 {
            output.push('.');
            output.push_str(&digits[1..]);
        }
        output.push('e');
        if exponent >= 0 {
            output.push('+');
        }
        output.push_str(&exponent.to_string());
    } else if decimal <= 0 {
        output.push_str("0.");
        output.extend(std::iter::repeat_n(
            '0',
            usize::try_from(-decimal).map_err(|_| MarkerError::Rejected)?,
        ));
        output.push_str(digits);
    } else if decimal >= digits_len {
        output.push_str(digits);
        output.extend(std::iter::repeat_n(
            '0',
            usize::try_from(decimal - digits_len).map_err(|_| MarkerError::Rejected)?,
        ));
    } else {
        let at = usize::try_from(decimal).map_err(|_| MarkerError::Rejected)?;
        output.push_str(&digits[..at]);
        output.push('.');
        output.push_str(&digits[at..]);
    }
    Ok(output)
}

// apply ToInt32 without relying on saturating float-to-integer casts
fn to_int32(value: f64) -> i32 {
    if !value.is_finite() || value == 0.0 {
        return 0;
    }
    let unsigned = value.trunc().rem_euclid(4_294_967_296.0);
    if unsigned >= 2_147_483_648.0 {
        (unsigned - 4_294_967_296.0) as i32
    } else {
        unsigned as i32
    }
}

// apply ToUint16 for String.fromCharCode
fn to_uint16(value: f64) -> u16 {
    if !value.is_finite() || value == 0.0 {
        return 0;
    }
    value.trunc().rem_euclid(65_536.0) as u16
}

// keep even pathological reference marker results under one explicit output cap
fn bounded(output: String) -> Result<String, MarkerError> {
    if output.len() > MAX_MARKER_BYTES {
        Err(MarkerError::Rejected)
    } else {
        Ok(output)
    }
}

#[cfg(test)]
#[path = "html_nowrap_list_marker_tests.rs"]
mod tests;
