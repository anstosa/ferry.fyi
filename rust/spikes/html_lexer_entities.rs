//! One-shot HTML character-reference decoding for already-valid UTF-8 lexer input.
//!
//! The compact trie is generated from the `entities` 7.0.1 copy installed below
//! htmlparser2 10.1.0. Its BSD-2-Clause notice and exact provenance live beside
//! `html_lexer_entities_data.bin`.

#[path = "html_lexer_entities_data.rs"]
mod data;

use data::HTML_DECODE_TREE;

const VALUE_LENGTH: u16 = 0b1100_0000_0000_0000;
const FLAG13: u16 = 0b0010_0000_0000_0000;
const BRANCH_LENGTH: u16 = 0b0001_1111_1000_0000;
const JUMP_TABLE: u16 = 0b0000_0000_0111_1111;
const REPLACEMENT: char = '\u{fffd}';

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Decoded {
    pub(crate) consumed: usize,
    pub(crate) first: char,
    pub(crate) second: Option<char>,
}

// decode one reference beginning immediately after its ampersand
pub(crate) fn decode(after_amp: &str, in_attribute: bool) -> Option<Decoded> {
    // numeric references have an independent grammar
    if after_amp.as_bytes().first() == Some(&b'#') {
        decode_numeric(after_amp)
    } else {
        decode_named(after_amp, in_attribute)
    }
}

// decode decimal or hexadecimal digits while retaining html's permissive terminator
fn decode_numeric(after_amp: &str) -> Option<Decoded> {
    let bytes = after_amp.as_bytes();
    let mut offset = 1usize;
    let mut radix = 10u32;
    // x selects hexadecimal only directly after the number sign
    if bytes
        .get(offset)
        .is_some_and(|byte| *byte == b'x' || *byte == b'X')
    {
        radix = 16;
        offset += 1;
    }
    let first_digit = offset;
    let mut value = 0u32;
    // consume every valid digit even after the scalar value has overflowed
    while let Some(digit) = bytes.get(offset).and_then(|byte| digit_value(*byte, radix)) {
        value = value.saturating_mul(radix).saturating_add(digit);
        offset += 1;
    }
    // at least one digit is required
    if offset == first_digit {
        return None;
    }
    // a semicolon belongs to the reference when present
    if bytes.get(offset) == Some(&b';') {
        offset += 1;
    }
    Some(Decoded {
        consumed: offset,
        first: replace_numeric(value),
        second: None,
    })
}

// interpret one ascii byte as a digit in the selected numeric grammar
fn digit_value(byte: u8, radix: u32) -> Option<u32> {
    // decimal digits are valid in either grammar
    if byte.is_ascii_digit() {
        return Some(u32::from(byte - b'0'));
    }
    // hexadecimal letters are invalid in decimal references
    if radix == 16 && byte.is_ascii_hexdigit() {
        return Some(u32::from(byte.to_ascii_lowercase() - b'a') + 10);
    }
    None
}

// apply the html numeric-reference replacement table
fn replace_numeric(value: u32) -> char {
    // reject scalar-invalid values before constructing a rust char
    if (0xd800..=0xdfff).contains(&value) || value > 0x10ffff {
        return REPLACEMENT;
    }
    // retain the exact windows-1252 compatibility replacements
    let replaced = match value {
        0 => 0xfffd,
        128 => 8364,
        130 => 8218,
        131 => 402,
        132 => 8222,
        133 => 8230,
        134 => 8224,
        135 => 8225,
        136 => 710,
        137 => 8240,
        138 => 352,
        139 => 8249,
        140 => 338,
        142 => 381,
        145 => 8216,
        146 => 8217,
        147 => 8220,
        148 => 8221,
        149 => 8226,
        150 => 8211,
        151 => 8212,
        152 => 732,
        153 => 8482,
        154 => 353,
        155 => 8250,
        156 => 339,
        158 => 382,
        159 => 376,
        other => other,
    };
    char::from_u32(replaced).expect("numeric replacement is a valid scalar")
}

// follow the installed compact trie including its streaming end-state behavior
fn decode_named(after_amp: &str, in_attribute: bool) -> Option<Decoded> {
    let bytes = after_amp.as_bytes();
    let mut offset = 0usize;
    let mut result = 0usize;
    let mut tree_index = 0usize;
    let mut consumed = 1usize;
    let mut excess = 1usize;
    let mut current = word(tree_index);
    let mut value_length = decoded_value_length(current);
    // process only bytes that can advance or terminate the ascii trie
    while offset < bytes.len() {
        // compact runs require their entire encoded suffix before branching
        if value_length == 0 && current & FLAG13 != 0 {
            let run_length = usize::from((current & BRANCH_LENGTH) >> 7);
            let first = (current & JUMP_TABLE) as u8;
            // entities 7 stateNamedEntity emits its stored legacy value before attribute checks
            if bytes[offset] != first {
                return emit_stored(result, consumed);
            }
            offset += 1;
            excess += 1;
            let mut run_consumed = 1usize;
            // compare the packed remainder without treating a mismatch as an attribute tail
            while run_consumed < run_length {
                // an unfinished run reaches the decoder's distinct eof rule
                if offset >= bytes.len() {
                    return finish_named(result, tree_index, consumed, in_attribute);
                }
                let packed_offset = run_consumed - 1;
                let packed = word(tree_index + 1 + (packed_offset >> 1));
                let expected = if packed_offset.is_multiple_of(2) {
                    (packed & 0xff) as u8
                } else {
                    (packed >> 8) as u8
                };
                // preserve the compact-run mismatch behavior before attribute checks
                if bytes[offset] != expected {
                    return emit_stored(result, consumed);
                }
                offset += 1;
                excess += 1;
                run_consumed += 1;
            }
            tree_index += 1 + (run_length >> 1);
            current = word(tree_index);
            value_length = decoded_value_length(current);
        }
        // a completed compact run can still end exactly at eof
        if offset >= bytes.len() {
            break;
        }
        let byte = bytes[offset];
        // some terminal semicolons are implicit rather than child nodes
        if byte == b';' && value_length != 0 && current & FLAG13 != 0 {
            return Some(emit_value(tree_index, value_length, consumed + excess));
        }
        let next = determine_branch(current, tree_index + value_length.max(1), byte);
        // a missing branch either rejects the attribute or emits the longest legacy value
        let Some(next_index) = next else {
            if result == 0
                || (in_attribute && (value_length == 0 || is_invalid_attribute_lookahead(byte)))
            {
                return None;
            }
            return emit_stored(result, consumed);
        };
        tree_index = next_index;
        current = word(tree_index);
        value_length = decoded_value_length(current);
        // remember or emit nodes carrying decoded data
        if value_length != 0 {
            // explicit semicolons finish in either mode
            if byte == b';' {
                return Some(emit_value(tree_index, value_length, consumed + excess));
            }
            // only non-semicolon-required nodes can become stored legacy values
            if current & FLAG13 == 0 {
                result = tree_index;
                consumed += excess;
                excess = 0;
            }
        }
        offset += 1;
        excess += 1;
    }
    finish_named(result, tree_index, consumed, in_attribute)
}

// reproduce the decoder's attribute-specific eof restriction
fn finish_named(
    result: usize,
    tree_index: usize,
    consumed: usize,
    in_attribute: bool,
) -> Option<Decoded> {
    // attribute eof accepts only a value at the current trie node
    if result == 0 || (in_attribute && result != tree_index) {
        None
    } else {
        emit_stored(result, consumed)
    }
}

// emit a previously recorded legacy value when one exists
fn emit_stored(result: usize, consumed: usize) -> Option<Decoded> {
    // zero is the root sentinel rather than an entity result
    if result == 0 {
        return None;
    }
    Some(emit_value(
        result,
        decoded_value_length(word(result)),
        consumed,
    ))
}

// extract one or two unicode scalar values from a trie value
fn emit_value(tree_index: usize, value_length: usize, consumed: usize) -> Decoded {
    let (first_unit, second_unit) = match value_length {
        1 => (u32::from(word(tree_index) & !(VALUE_LENGTH | FLAG13)), None),
        2 => (u32::from(word(tree_index + 1)), None),
        3 => (
            u32::from(word(tree_index + 1)),
            Some(u32::from(word(tree_index + 2))),
        ),
        _ => unreachable!("pinned trie value length"),
    };
    // combine the utf-16 pair used by the installed trie for astral scalars
    if let Some(second) = second_unit
        && (0xd800..=0xdbff).contains(&first_unit)
        && (0xdc00..=0xdfff).contains(&second)
    {
        let scalar = 0x10000 + ((first_unit - 0xd800) << 10) + (second - 0xdc00);
        return Decoded {
            consumed: consumed - 1,
            first: char::from_u32(scalar).expect("paired trie surrogates form a scalar"),
            second: None,
        };
    }
    Decoded {
        consumed: consumed - 1,
        first: char::from_u32(first_unit).expect("trie first value is a scalar"),
        second: second_unit
            .map(|value| char::from_u32(value).expect("trie second value is a scalar")),
    }
}

// find one child using the trie's single jump-table or dictionary encoding
fn determine_branch(current: u16, node_index: usize, byte: u8) -> Option<usize> {
    let branch_count = usize::from((current & BRANCH_LENGTH) >> 7);
    let jump_offset = (current & JUMP_TABLE) as u8;
    // a zero branch count stores one exact byte inline
    if branch_count == 0 {
        return (jump_offset != 0 && byte == jump_offset).then_some(node_index);
    }
    // a nonzero jump offset indexes a dense range with zero holes
    if jump_offset != 0 {
        let value = usize::from(byte.checked_sub(jump_offset)?);
        // bytes outside the dense range have no branch
        if value >= branch_count {
            return None;
        }
        return usize::from(word(node_index + value)).checked_sub(1);
    }
    let packed_slots = (branch_count + 1) >> 1;
    let mut low = 0usize;
    let mut high = branch_count;
    // binary-search the packed sorted dictionary keys
    while low < high {
        let middle = (low + high) >> 1;
        let packed = word(node_index + (middle >> 1));
        let key = ((packed >> ((middle & 1) * 8)) & 0xff) as u8;
        // retain the half that can contain the requested byte
        if key < byte {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    // only an exact packed key owns the parallel child slot
    if low >= branch_count {
        return None;
    }
    let packed = word(node_index + (low >> 1));
    let key = ((packed >> ((low & 1) * 8)) & 0xff) as u8;
    // reject the insertion point when its key differs
    if key != byte {
        return None;
    }
    Some(usize::from(word(node_index + packed_slots + low)))
}

// identify the html attribute exception's ascii-only lookahead set
fn is_invalid_attribute_lookahead(byte: u8) -> bool {
    byte == b'=' || byte.is_ascii_alphanumeric()
}

// read one little-endian word from the pinned compact data
fn word(index: usize) -> u16 {
    let offset = index * 2;
    // javascript typed-array reads outside the compact tree coerce to zero in bitwise use
    if offset + 1 >= HTML_DECODE_TREE.len() {
        return 0;
    }
    u16::from_le_bytes([HTML_DECODE_TREE[offset], HTML_DECODE_TREE[offset + 1]])
}

// extract the encoded value word count from a trie node
fn decoded_value_length(current: u16) -> usize {
    usize::from((current & VALUE_LENGTH) >> 14)
}

#[cfg(test)]
#[path = "html_lexer_entities_tests.rs"]
mod tests;
