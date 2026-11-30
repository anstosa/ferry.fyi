//! Decode a JSON string token without replacing its escaped UTF-16 code units.

use std::borrow::Cow;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Limits {
    pub input_bytes: usize,
    pub units: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Syntax {
    OpeningQuote,
    Unterminated,
    Control,
    Escape,
    Hex,
    Trailing,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Syntax { offset: usize, kind: Syntax },
    InputLimit,
    UnitLimit,
    Allocation,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Projection {
    Strict,
    Lossy,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProjectError {
    UnpairedSurrogate,
    ByteLimit,
    Allocation,
}

#[derive(Debug)]
enum Storage<'a> {
    Utf8(&'a str),
    Units(Vec<u16>),
}

#[derive(Debug)]
pub struct StringValue<'a>(Storage<'a>);

impl StringValue<'_> {
    // borrow either original utf8 or decoded code units without copying
    pub fn view(&self) -> StringRef<'_> {
        match &self.0 {
            Storage::Utf8(text) => StringRef::Utf8(text),
            Storage::Units(units) => StringRef::Utf16(units),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub enum StringRef<'a> {
    Utf8(&'a str),
    Utf16(&'a [u16]),
}

enum Units<'a> {
    Utf8(std::str::EncodeUtf16<'a>),
    Wide(std::iter::Copied<std::slice::Iter<'a, u16>>),
}

impl Iterator for Units<'_> {
    type Item = u16;

    // preserve original code units in either storage representation
    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Self::Utf8(iter) => iter.next(),
            Self::Wide(iter) => iter.next(),
        }
    }
}

impl<'a> StringRef<'a> {
    // stream exact utf16 code units without replacement or allocation
    pub fn units(self) -> impl Iterator<Item = u16> + 'a {
        match self {
            Self::Utf8(text) => Units::Utf8(text.encode_utf16()),
            Self::Utf16(units) => Units::Wide(units.iter().copied()),
        }
    }

    // compare an existing property name without projecting away invalid units
    pub fn equals_utf8(self, name: &str) -> bool {
        match self {
            Self::Utf8(text) => text == name,
            Self::Utf16(_) => self.units().eq(name.encode_utf16()),
        }
    }

    // publish utf8 only when a caller explicitly chooses its surrogate policy
    pub fn project(
        self,
        mode: Projection,
        byte_limit: usize,
    ) -> Result<Cow<'a, str>, ProjectError> {
        let units = match self {
            Self::Utf8(text) => {
                // the borrowed path obeys the same byte cap as an owned projection
                if text.len() > byte_limit {
                    return Err(ProjectError::ByteLimit);
                }
                return Ok(Cow::Borrowed(text));
            }
            Self::Utf16(units) => units,
        };
        let mut output = String::new();
        // pair adjacent code units before checking isolated surrogate policy
        for symbol in char::decode_utf16(units.iter().copied()) {
            let value = match (symbol, mode) {
                (Ok(value), _) => value,
                (Err(_), Projection::Lossy) => char::REPLACEMENT_CHARACTER,
                (Err(_), Projection::Strict) => return Err(ProjectError::UnpairedSurrogate),
            };
            append_char(&mut output, value, byte_limit)?;
        }
        Ok(Cow::Owned(output))
    }

    // emit the same quoted value as well-formed javascript JSON.stringify
    pub fn quote(self, byte_limit: usize) -> Result<String, ProjectError> {
        let mut output = String::new();
        append(&mut output, "\"", byte_limit)?;
        match self {
            Self::Utf8(text) => {
                // valid utf8 contains only scalar characters
                for value in text.chars() {
                    quote_char(&mut output, value, byte_limit)?;
                }
            }
            Self::Utf16(units) => {
                // pair complete scalars but escape isolated code units losslessly
                for symbol in char::decode_utf16(units.iter().copied()) {
                    match symbol {
                        Ok(value) => quote_char(&mut output, value, byte_limit)?,
                        Err(isolated) => {
                            escape_unit(&mut output, isolated.unpaired_surrogate(), byte_limit)?
                        }
                    }
                }
            }
        }
        append(&mut output, "\"", byte_limit)?;
        Ok(output)
    }
}

// bound output bytes before writing any additional text
fn append(output: &mut String, value: &str, cap: usize) -> Result<(), ProjectError> {
    // check without adding two potentially large lengths
    if value.len() > cap.saturating_sub(output.len()) {
        return Err(ProjectError::ByteLimit);
    }
    output
        .try_reserve(value.len())
        .map_err(|_| ProjectError::Allocation)?;
    output.push_str(value);
    Ok(())
}

// append one scalar as utf8 after applying the output byte limit
fn append_char(output: &mut String, value: char, cap: usize) -> Result<(), ProjectError> {
    let mut bytes = [0; 4];
    append(output, value.encode_utf8(&mut bytes), cap)
}

// render lowercase json hex for one exact escaped code unit
fn escape_unit(output: &mut String, unit: u16, cap: usize) -> Result<(), ProjectError> {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let bytes = [
        b'\\',
        b'u',
        HEX[usize::from(unit >> 12)],
        HEX[usize::from((unit >> 8) & 15)],
        HEX[usize::from((unit >> 4) & 15)],
        HEX[usize::from(unit & 15)],
    ];
    let text = std::str::from_utf8(&bytes).expect("hex escape uses only ascii bytes");
    append(output, text, cap)
}

// serialize one scalar using the exact json short escapes where available
fn quote_char(output: &mut String, value: char, cap: usize) -> Result<(), ProjectError> {
    match value {
        '"' => append(output, "\\\"", cap),
        '\\' => append(output, "\\\\", cap),
        '\u{8}' => append(output, "\\b", cap),
        '\u{c}' => append(output, "\\f", cap),
        '\n' => append(output, "\\n", cap),
        '\r' => append(output, "\\r", cap),
        '\t' => append(output, "\\t", cap),
        '\u{0}'..='\u{1f}' => escape_unit(output, value as u16, cap),
        value => append_char(output, value, cap),
    }
}

// construct a byte-offset syntax error without surfacing provider text
fn syntax(offset: usize, kind: Syntax) -> Error {
    Error::Syntax { offset, kind }
}

// locate the next delimiter or raw forbidden control within the byte cap
fn marker(input: &str, start: usize, cap: usize) -> Result<(usize, u8), Error> {
    let end = cap.min(input.len());
    // ascii syntax bytes cannot occur inside a utf8 continuation sequence
    for (relative, &byte) in input.as_bytes()[start..end].iter().enumerate() {
        // return the next boundary without treating ordinary unicode as syntax
        if byte <= 0x1f || matches!(byte, b'"' | b'\\') {
            return Ok((start + relative, byte));
        }
    }
    if end < input.len() {
        Err(Error::InputLimit)
    } else {
        Err(syntax(end, Syntax::Unterminated))
    }
}

// read a syntax byte without searching beyond the admitted token
fn byte(input: &str, offset: usize, cap: usize, missing: Syntax) -> Result<u8, Error> {
    // distinguish an exhausted caller budget from a truncated token
    if offset >= cap && offset < input.len() {
        return Err(Error::InputLimit);
    }
    input
        .as_bytes()
        .get(offset)
        .copied()
        .ok_or_else(|| syntax(offset, missing))
}

// decode exactly one escape into a code unit rather than a unicode scalar
fn escape(input: &str, offset: usize, cap: usize) -> Result<(usize, u16), Error> {
    let name = byte(input, offset + 1, cap, Syntax::Escape)?;
    let value = match name {
        b'"' | b'\\' | b'/' => u16::from(name),
        b'b' => 8,
        b'f' => 12,
        b'n' => 10,
        b'r' => 13,
        b't' => 9,
        b'u' => {
            let mut value = 0u16;
            // read each required hex byte individually, conserving the precise error offset
            for index in offset + 2..offset + 6 {
                let digit = match byte(input, index, cap, Syntax::Hex)? {
                    digit @ b'0'..=b'9' => digit - b'0',
                    digit @ b'a'..=b'f' => digit - b'a' + 10,
                    digit @ b'A'..=b'F' => digit - b'A' + 10,
                    _ => return Err(syntax(index, Syntax::Hex)),
                };
                value = (value << 4) | u16::from(digit);
            }
            return Ok((offset + 6, value));
        }
        _ => return Err(syntax(offset + 1, Syntax::Escape)),
    };
    Ok((offset + 2, value))
}

// extend a retained code-unit buffer within the decoded unit cap
fn append_units(units: &mut Vec<u16>, raw: &str, cap: usize) -> Result<(), Error> {
    let encoded = raw.encode_utf16();
    let count = if raw.is_ascii() {
        raw.len()
    } else {
        encoded.clone().count()
    };
    // reserve only after the decoded unit count was admitted
    if count > cap.saturating_sub(units.len()) {
        return Err(Error::UnitLimit);
    }
    units.try_reserve(count).map_err(|_| Error::Allocation)?;
    units.extend(encoded);
    Ok(())
}

// scan one whole lexical string at the current parser position
pub fn decode_prefix(input: &str, limits: Limits) -> Result<(StringValue<'_>, usize), Error> {
    // the caller owns outer whitespace and token delimiters
    if byte(input, 0, limits.input_bytes, Syntax::OpeningQuote)? != b'"' {
        return Err(syntax(0, Syntax::OpeningQuote));
    }
    let (first, symbol) = marker(input, 1, limits.input_bytes)?;
    // retain a checked borrowed slice when no escape required materialization
    if symbol == b'"' {
        let raw = &input[1..first];
        // a byte count below the limit already bounds every possible utf16 expansion
        if raw.len() > limits.units && raw.encode_utf16().count() > limits.units {
            return Err(Error::UnitLimit);
        }
        return Ok((StringValue(Storage::Utf8(raw)), first + 1));
    }
    // do not allocate a buffer for a raw control syntax error
    if symbol != b'\\' {
        return Err(syntax(first, Syntax::Control));
    }
    let mut units = Vec::new();
    let mut start = 1;
    let mut next = first;
    let mut symbol = symbol;
    // alternate bounded literal segments and escaped units until the closing quote
    loop {
        match symbol {
            b'"' => {
                append_units(&mut units, &input[start..next], limits.units)?;
                return Ok((StringValue(Storage::Units(units)), next + 1));
            }
            b'\\' => {
                let (end, unit) = escape(input, next, limits.input_bytes)?;
                append_units(&mut units, &input[start..next], limits.units)?;
                // an escape consumes one original utf16 code unit, even for a surrogate
                if units.len() == limits.units {
                    return Err(Error::UnitLimit);
                }
                units.try_reserve(1).map_err(|_| Error::Allocation)?;
                units.push(unit);
                start = end;
                (next, symbol) = marker(input, start, limits.input_bytes)?;
            }
            _ => return Err(syntax(next, Syntax::Control)),
        }
    }
}

// decode a standalone lexical token and reject any unconsumed suffix
pub fn decode_token(input: &str, limits: Limits) -> Result<StringValue<'_>, Error> {
    let (value, consumed) = decode_prefix(input, limits)?;
    // whitespace and delimiters belong to the outer json grammar
    if consumed != input.len() {
        return Err(syntax(consumed, Syntax::Trailing));
    }
    Ok(value)
}

#[cfg(test)]
#[path = "js_json_string_tests.rs"]
mod tests;
