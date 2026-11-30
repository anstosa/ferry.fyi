use super::{Decoded, decode};

// shorten exact successful-decoding assertions
fn decoded(consumed: usize, first: char, second: Option<char>) -> Option<Decoded> {
    Some(Decoded {
        consumed,
        first,
        second,
    })
}

// decode explicit named references including astral and two-scalar values
#[test]
fn named_semicolon_values_preserve_unicode_shape() {
    assert_eq!(decode("amp;tail", false), decoded(4, '&', None));
    assert_eq!(decode("Afr;tail", false), decoded(4, '\u{1d504}', None));
    assert_eq!(
        decode("NotEqualTilde;tail", false),
        decoded(14, '\u{2242}', Some('\u{338}'))
    );
}

// retain longest legacy matches while rejecting missing prefixes
#[test]
fn legacy_text_uses_the_longest_valid_stored_name() {
    assert_eq!(decode("notit;", false), decoded(3, '\u{ac}', None));
    assert_eq!(decode("notin;", false), decoded(6, '\u{2209}', None));
    assert_eq!(decode("am", false), None);
    assert_eq!(decode("0amp;", false), None);
}

// enforce attribute lookahead and eof rules for semicolonless references
#[test]
fn attribute_legacy_values_reject_ambiguous_lookahead() {
    assert_eq!(decode("amp!", true), decoded(3, '&', None));
    assert_eq!(decode("amp=", true), None);
    assert_eq!(decode("ampx", true), None);
    assert_eq!(decode("amp0", true), None);
    assert_eq!(decode("amp", true), decoded(3, '&', None));
    assert_eq!(decode("noti", true), None);
}

// pin entities 7 stateNamedEntity's compact-run mismatch before attribute checks
#[test]
fn compact_run_mismatch_preserves_the_pinned_stored_legacy_value() {
    assert_eq!(decode("divide0", true), None);
    assert_eq!(decode("divideo0", true), decoded(6, '\u{f7}', None));
}

// accept numeric references without semicolons in either decoding mode
#[test]
fn numeric_references_consume_digits_and_optional_semicolon() {
    assert_eq!(decode("#65tail", false), decoded(3, 'A', None));
    assert_eq!(decode("#65;tail", true), decoded(4, 'A', None));
    assert_eq!(decode("#x41tail", false), decoded(4, 'A', None));
    assert_eq!(decode("#X41;tail", true), decoded(5, 'A', None));
    assert_eq!(decode("#", false), None);
    assert_eq!(decode("#x", false), None);
    assert_eq!(decode("#x;", false), None);
}

// match html replacement rules at null c1 and scalar-invalid boundaries
#[test]
fn numeric_replacement_matches_html_compatibility_rules() {
    assert_eq!(decode("#0;", false), decoded(3, '\u{fffd}', None));
    assert_eq!(decode("#128;", false), decoded(5, '\u{20ac}', None));
    assert_eq!(decode("#129;", false), decoded(5, '\u{81}', None));
    assert_eq!(decode("#xD800;", false), decoded(7, '\u{fffd}', None));
    assert_eq!(decode("#x10FFFF;", false), decoded(9, '\u{10ffff}', None));
    assert_eq!(decode("#x110000;", false), decoded(9, '\u{fffd}', None));
}

// consume all overflow digits before returning the replacement scalar
#[test]
fn numeric_overflow_is_bounded_without_shortening_consumption() {
    let decimal = format!("#{}!", "9".repeat(512));
    let hexadecimal = format!("#x{}!", "F".repeat(512));
    assert_eq!(decode(&decimal, false), decoded(513, '\u{fffd}', None));
    assert_eq!(decode(&hexadecimal, true), decoded(514, '\u{fffd}', None));
}
