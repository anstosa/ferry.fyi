//! Exact Node-equivalent confirmation projection for an ASCII expected phrase.
//!
//! This is not general-purpose NFKC. The pinned generator proves that an input
//! whose normalized form can match ASCII uses only admitted scalar
//! decompositions, and those decompositions cannot reorder or compose within
//! the admitted alphabet. Unrepresentable inputs cannot match and are refused.

extern crate alloc;

use alloc::{borrow::Cow, string::String};

#[path = "generated_confirmation_normalization.rs"]
mod table;

/// Normalize only against a printable ASCII expected phrase.
///
/// The outer guard owns the UTF-16 input cap and timing-safe comparison. An
/// absent projection means the Node result would escape printable ASCII.
pub fn normalize_confirmation_ascii(input: &str) -> Option<Cow<'_, str>> {
    // the usual canonical phrase stays borrowed and avoids Unicode lookup
    if canonical_printable_ascii(input.as_bytes()) {
        return Some(Cow::Borrowed(input));
    }
    let mut output = String::with_capacity(input.len());
    let mut pending_space = false;
    // walk whole Unicode scalars; the proof excludes cross-scalar composition
    for character in input.chars() {
        if character.is_ascii() {
            let byte = character as u8;
            // use generated JS whitespace rather than the Rust or Unicode set
            if table::ASCII_WHITESPACE.contains(&byte) {
                append(b' ', &mut output, &mut pending_space);
            } else if (0x21..=0x7e).contains(&byte) {
                append(byte, &mut output, &mut pending_space);
            } else {
                return None;
            }
            continue;
        }
        let index = table::NON_ASCII
            .binary_search_by_key(&(character as u32), |(code, _)| *code)
            .ok()?;
        // table bytes are printable ASCII with zero padding at the end
        for byte in table::NON_ASCII[index].1.to_le_bytes() {
            if byte == 0 {
                break;
            }
            append(byte, &mut output, &mut pending_space);
        }
    }
    // an unconsumed space at the end is discarded
    Some(Cow::Owned(output))
}

/// Confirm ASCII is already printable, trimmed and single-spaced.
fn canonical_printable_ascii(bytes: &[u8]) -> bool {
    let mut previous_space = true;
    // leave the common borrowed path as soon as a byte needs normalization
    for &byte in bytes {
        if (0x21..=0x7e).contains(&byte) {
            previous_space = false;
        } else if byte == b' ' && !previous_space {
            previous_space = true;
        } else {
            return false;
        }
    }
    bytes.is_empty() || !previous_space
}

/// Keep only one pending separator between visible output bytes.
fn append(byte: u8, output: &mut String, pending_space: &mut bool) {
    // leading whitespace is not emitted; trailing whitespace remains pending
    if byte == b' ' {
        *pending_space = !output.is_empty();
        return;
    }
    // insert a separator only when another visible byte follows it
    if *pending_space {
        output.push(' ');
        *pending_space = false;
    }
    output.push(char::from(byte));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Canonical ASCII stays borrowed and irregular ASCII spacing is normalized.
    #[test]
    fn standard_ascii_does_not_allocate() {
        let canonical = "CONFIRM clear-cache fixture:example";
        assert!(matches!(
            normalize_confirmation_ascii(canonical),
            Some(Cow::Borrowed(_))
        ));
        assert_eq!(
            normalize_confirmation_ascii("\tCONFIRM\u{b} clear-cache\r  fixture:example\n")
                .as_deref(),
            Some(canonical)
        );
        assert_eq!(normalize_confirmation_ascii("\t \n").as_deref(), Some(""));
    }

    /// Preserve compatibility expansions, exact JS whitespace and refusal.
    #[test]
    fn unicode_requires_a_wholly_representable_result() {
        assert_eq!(
            normalize_confirmation_ascii(
                "\u{feff}ＣＯＮＦＩＲＭ\u{2000}clear-cache\u{2007}fixture：ﬃ\u{2029}"
            )
            .as_deref(),
            Some("CONFIRM clear-cache fixture:ffi")
        );
        assert_eq!(normalize_confirmation_ascii("e\u{301}"), None);
        assert_eq!(normalize_confirmation_ascii("X\u{85}Y"), None);
        assert_eq!(normalize_confirmation_ascii("X\u{200b}Y"), None);
        assert_eq!(normalize_confirmation_ascii("X\0Y"), None);
    }
}
