//! Convert a UTF-8 string as ECMAScript Number without borrowing Rust's grammar.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    InputLimit,
    DecimalProjection,
}

// use the fixed ecmascript whitespace and line terminator set
pub fn is_space(value: char) -> bool {
    matches!(
        value,
        '\u{9}'..='\u{d}'
            | ' '
            | '\u{a0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200a}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202f}'
            | '\u{205f}'
            | '\u{3000}'
            | '\u{feff}'
    )
}

// report the fixed number of bits per digit for an unsigned nondecimal prefix
fn radix_width(text: &[u8]) -> Option<u8> {
    match text {
        [b'0', b'b' | b'B', ..] => Some(1),
        [b'0', b'o' | b'O', ..] => Some(3),
        [b'0', b'x' | b'X', ..] => Some(4),
        _ => None,
    }
}

// read only ascii digits of a supported power-of-two radix
fn radix_digit(byte: u8, width: u8) -> Option<u8> {
    let digit = match byte {
        b'0'..=b'9' => byte - b'0',
        b'a'..=b'f' => byte - b'a' + 10,
        b'A'..=b'F' => byte - b'A' + 10,
        _ => return None,
    };
    (digit < 1 << width).then_some(digit)
}

#[derive(Default)]
struct IntegerBits {
    count: u16,
    top: u64,
    guard: bool,
    sticky: bool,
}

impl IntegerBits {
    // retain the leading 53 bits and exact rounding information
    fn append(&mut self, bit: bool) {
        // count at most one bit beyond the finite exponent range
        self.count = (self.count + 1).min(1025);
        match self.count {
            1..=53 => self.top = (self.top << 1) | u64::from(bit),
            54 => self.guard = bit,
            _ => self.sticky |= bit,
        }
    }

    // convert once at the original precision without intermediate floating rounding
    fn finish(self) -> f64 {
        const FRACTION: u64 = (1 << 52) - 1;
        // the leading bits are the entire integer at this precision
        if self.count <= 53 {
            return self.top as f64;
        }
        // even the smallest integer of this size exceeds binary64
        if self.count > 1024 {
            return f64::INFINITY;
        }
        let mut exponent = u64::from(self.count) + 1022;
        let mut top = self.top + u64::from(self.guard && (self.sticky || self.top & 1 != 0));
        // rounding can carry into the next power of two or infinity
        if top == 1 << 53 {
            top >>= 1;
            exponent += 1;
        }
        f64::from_bits((exponent << 52) | (top & FRACTION))
    }
}

// consume and validate all digits before reporting an overflow or exact result
fn unsigned_integer(text: &[u8], width: u8) -> f64 {
    // a radix prefix must have at least one digit
    if text.is_empty() {
        return f64::NAN;
    }
    let mut bits = IntegerBits::default();
    // validate even digits beyond the infinity threshold
    for &byte in text {
        let Some(digit) = radix_digit(byte, width) else {
            return f64::NAN;
        };
        let width = if bits.count == 0 {
            // discard leading zeroes before counting the highest significant bit
            if digit == 0 {
                continue;
            }
            u8::BITS - digit.leading_zeros()
        } else {
            u32::from(width)
        };
        // a full digit contributes bits from most to least significant
        for shift in (0..width).rev() {
            bits.append(digit & (1 << shift) != 0);
        }
    }
    bits.finish()
}

// locate the end of an ascii decimal digit run
fn digits(text: &[u8]) -> &[u8] {
    let length = text.iter().take_while(|byte| byte.is_ascii_digit()).count();
    &text[length..]
}

// validate the full decimal grammar without treating Rust-only strings as numbers
fn is_decimal(mut text: &[u8]) -> bool {
    let start = text.len();
    text = digits(text);
    let mut has_digit = text.len() < start;
    // allow leading or trailing decimal points, but not a dot alone
    if let Some(rest) = text.strip_prefix(b".") {
        text = digits(rest);
        has_digit |= text.len() < rest.len();
    }
    // reject an empty mantissa before an optional exponent
    if !has_digit {
        return false;
    }
    // require the exponent marker, optional sign and nonempty digits together
    if let [b'e' | b'E', tail @ ..] = text {
        let remainder = without_sign(tail);
        return !remainder.is_empty() && digits(remainder).is_empty();
    }
    text.is_empty()
}

// separate one optional ascii sign without normalizing the number
fn without_sign(text: &[u8]) -> &[u8] {
    match text {
        [b'+' | b'-', rest @ ..] => rest,
        _ => text,
    }
}

// preserve numeric results including negative zero and nonfinite values
pub fn coerce(input: &str, input_limit: usize) -> Result<f64, Error> {
    // apply the byte cap before any lexical work
    if input.len() > input_limit {
        return Err(Error::InputLimit);
    }
    let text = input.trim_matches(is_space);
    match text {
        "" => return Ok(0.0),
        "Infinity" | "+Infinity" => return Ok(f64::INFINITY),
        "-Infinity" => return Ok(f64::NEG_INFINITY),
        _ => {}
    }
    let bytes = text.as_bytes();
    // check the unsigned radix prefix before removing a decimal sign
    if let Some(width) = radix_width(bytes) {
        return Ok(unsigned_integer(&bytes[2..], width));
    }
    // syntax failure is the javascript value nan, not a caller resource failure
    if !is_decimal(without_sign(bytes)) {
        return Ok(f64::NAN);
    }
    text.parse::<f64>().map_err(|_| Error::DecimalProjection)
}

#[cfg(test)]
#[path = "js_string_number_tests.rs"]
mod tests;
