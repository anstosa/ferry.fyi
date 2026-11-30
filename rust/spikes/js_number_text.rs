//! Project an already-decoded binary64 number to ECMAScript radix-ten text.

use std::fmt::{self, Write};

const CAPACITY: usize = 32;
const MAX_DIGITS: usize = 17;
const MAX_SAFE_INTEGER: u64 = (1 << 53) - 1;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Capacity,
    FormatterContract,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AsciiNumber {
    bytes: [u8; CAPACITY],
    len: usize,
}

impl AsciiNumber {
    // start with empty bounded stack storage
    const fn empty() -> Self {
        Self {
            bytes: [0; CAPACITY],
            len: 0,
        }
    }

    // borrow the complete emitted number
    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.bytes[..self.len])
            .expect("ascii number stores only checked ascii")
    }
}

impl Write for AsciiNumber {
    // keep the formatter inside the documented ascii capacity
    fn write_str(&mut self, text: &str) -> fmt::Result {
        // any capacity or character violation is a typed formatter failure
        if !text.is_ascii() || text.len() > self.bytes.len() - self.len {
            return Err(fmt::Error);
        }
        let next = self.len + text.len();
        self.bytes[self.len..next].copy_from_slice(text.as_bytes());
        self.len = next;
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct Decimal {
    digits: [u8; MAX_DIGITS],
    len: usize,
    exponent: i16,
}

impl Decimal {
    // consume the pinned formatter's scientific decimal components
    fn scientific(text: &str) -> Result<Self, Error> {
        let (mantissa, exponent) = text.split_once('e').ok_or(Error::FormatterContract)?;
        let exponent: i16 = exponent.parse().map_err(|_| Error::FormatterContract)?;
        // the formatter emits either one digit or one digit, point and fraction
        if mantissa.len() != 1 && (mantissa.len() < 3 || mantissa.as_bytes().get(1) != Some(&b'.'))
        {
            return Err(Error::FormatterContract);
        }
        let mut digits = [0; MAX_DIGITS];
        let mut len = 0;
        // reject anything outside the normalized positive scientific digit shape
        for (index, byte) in mantissa.bytes().enumerate() {
            // the only optional point is immediately after the first digit
            if index == 1 && byte == b'.' {
                continue;
            }
            // the leading digit of a nonzero normalized number cannot be zero
            if len == MAX_DIGITS || !byte.is_ascii_digit() || (len == 0 && byte == b'0') {
                return Err(Error::FormatterContract);
            }
            digits[len] = byte;
            len += 1;
        }
        // the endpoints cover minimum subnormal through maximum finite
        if len == 0 || !(-324..=308).contains(&exponent) {
            return Err(Error::FormatterContract);
        }
        Ok(Self {
            digits,
            len,
            exponent,
        })
    }

    // convert the raw digit count to a normalized coefficient for output
    fn trim(mut self) -> Self {
        // zero padding can appear after rounding carries into the next decade
        while self.len > 1 && self.digits[self.len - 1] == b'0' {
            self.len -= 1;
        }
        self
    }

    // expose the bounded coefficient without an intermediate allocation
    fn digits(&self) -> &str {
        std::str::from_utf8(&self.digits[..self.len])
            .expect("decimal coefficient contains only ascii digits")
    }

    // render positional decimal or signed scientific spelling at the js cutoffs
    fn write(self, out: &mut AsciiNumber) -> fmt::Result {
        let digits = self.digits();
        let n = self.exponent + 1;
        const ZEROS: &str = "000000000000000000000";
        match n {
            -5..=0 => {
                out.write_str("0.")?;
                out.write_str(&ZEROS[..usize::from(n.unsigned_abs())])?;
                out.write_str(digits)
            }
            1..=21 => {
                let n = usize::from(n.unsigned_abs());
                // fill integer positions when the decimal coefficient stops earlier
                if n >= digits.len() {
                    out.write_str(digits)?;
                    out.write_str(&ZEROS[..n - digits.len()])
                } else {
                    out.write_str(&digits[..n])?;
                    out.write_char('.')?;
                    out.write_str(&digits[n..])
                }
            }
            _ => {
                out.write_str(&digits[..1])?;
                // a one-digit coefficient omits the decimal point
                if digits.len() > 1 {
                    out.write_char('.')?;
                    out.write_str(&digits[1..])?;
                }
                write!(out, "e{:+}", self.exponent)
            }
        }
    }
}

// test whether the decimal candidate belongs to this binary64 rounding interval
fn same_number(text: &str, input: f64) -> bool {
    text.parse::<f64>()
        .is_ok_and(|value| value.to_bits() == input.to_bits())
}

// compare the shortest legal decimal with the exactly rounded coefficient
fn decimal(input: f64) -> Result<Decimal, Error> {
    let mut shortest = AsciiNumber::empty();
    write!(shortest, "{input:e}").map_err(|_| Error::Capacity)?;
    let original = Decimal::scientific(shortest.as_str())?;
    let precision = original.len - 1;
    let mut nearest = AsciiNumber::empty();
    write!(nearest, "{input:.precision$e}").map_err(|_| Error::Capacity)?;
    // skip reparsing when both decimal choices have the same components
    if nearest.as_str() == shortest.as_str() {
        return Ok(original.trim());
    }
    // the exact precision pass picks the nearer decimal, including even midway ties
    if same_number(nearest.as_str(), input) {
        return Ok(Decimal::scientific(nearest.as_str())?.trim());
    }
    // at asymmetric binary rounding intervals the closest decimal can miss the
    // interval; the shortest formatter explicitly selects an in-interval decimal
    if same_number(shortest.as_str(), input) {
        return Ok(original.trim());
    }
    Err(Error::FormatterContract)
}

// format an already-decoded number without allocating on the heap
pub fn number_to_string(number: f64) -> Result<AsciiNumber, Error> {
    let mut output = AsciiNumber::empty();
    // preserve javascript's single nan and zero spellings without a minus sign
    if number.is_nan() {
        output.write_str("NaN").map_err(|_| Error::Capacity)?;
        return Ok(output);
    }
    if number == 0.0 {
        output.write_str("0").map_err(|_| Error::Capacity)?;
        return Ok(output);
    }
    // represent the sign once before formatting the magnitude
    if number.is_sign_negative() {
        output.write_char('-').map_err(|_| Error::Capacity)?;
    }
    let magnitude = number.abs();
    // keep infinity distinct from finite exponent overflow
    if magnitude.is_infinite() {
        output.write_str("Infinity").map_err(|_| Error::Capacity)?;
        return Ok(output);
    }
    // use one integer format pass within the consecutive exact integer range
    if magnitude <= MAX_SAFE_INTEGER as f64 && magnitude.fract() == 0.0 {
        write!(output, "{}", magnitude as u64).map_err(|_| Error::Capacity)?;
        return Ok(output);
    }
    decimal(magnitude)?
        .write(&mut output)
        .map_err(|_| Error::Capacity)?;
    Ok(output)
}

#[cfg(test)]
#[path = "js_number_text_tests.rs"]
mod tests;
