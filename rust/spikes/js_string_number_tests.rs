use super::*;

const CAP: usize = 2048;

// preserve signs, decimals, exponent overflow and underflow
#[test]
fn preserves_decimal_bits_and_boundary_values() {
    // compare expected encodings without losing the sign of zero
    for (input, expected) in [
        ("-0", -0.0),
        ("-.0", -0.0),
        ("-1e-10000", -0.0),
        ("5e-324", f64::from_bits(1)),
        ("1.7976931348623157e308", f64::MAX),
        ("1.7976931348623159e308", f64::INFINITY),
        ("1.23e+3", 1230.0),
        ("+.125", 0.125),
        ("1.e2", 100.0),
        ("+Infinity", f64::INFINITY),
        ("-Infinity", f64::NEG_INFINITY),
    ] {
        assert_eq!(
            coerce(input, CAP).unwrap().to_bits(),
            expected.to_bits(),
            "{input}"
        );
    }
}

// enforce lexical rejection without reusing a permissive rust parser
#[test]
fn rejects_partial_and_non_javascript_spellings() {
    // require whole-token rejection for each invalid grammar feature
    for input in [
        "+", ".", "e9", "1e+", "1e 4", "１２", "inf", "infinity", "1_000", "+0x10", "-0o11",
        "-0b1", "0x", "0b2", "0o8", "0x1.0", "0x1p2", "0x1g", "1\0",
    ] {
        assert!(coerce(input, CAP).unwrap().is_nan(), "{input}");
    }
}

// normalize only the ecmascript whitespace characters
#[test]
fn admits_the_exact_space_set_and_caps_raw_bytes() {
    let spaces = "\u{9}\u{a}\u{b}\u{c}\u{d} \u{a0}\u{1680}\u{2000}\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}\u{feff}";
    assert_eq!(coerce(spaces, CAP).unwrap().to_bits(), 0);
    let padded = format!("{spaces}0X10{spaces}");
    assert_eq!(coerce(&padded, CAP).unwrap(), 16.0);
    // preserve historically excluded or visually blank characters
    for separator in ['\u{85}', '\u{180e}', '\u{200b}', '\u{2060}'] {
        assert!(coerce(&format!("{separator}1"), CAP).unwrap().is_nan());
    }
    assert_eq!(coerce("\u{feff}1", 3), Err(Error::InputLimit));
}

// round exact radix values only once at their original precision
#[test]
fn handles_binary_octal_and_hex_nearest_even() {
    assert_eq!(coerce("0B1111111111111", CAP).unwrap(), 8191.0);
    assert_eq!(coerce("0O1000", CAP).unwrap(), 512.0);
    assert_eq!(coerce("0x0000000", CAP).unwrap().to_bits(), 0);
    assert_eq!(coerce("0x20000000000001", CAP).unwrap(), 9007199254740992.0);
    assert_eq!(coerce("0x20000000000003", CAP).unwrap(), 9007199254740996.0);
    assert_eq!(
        coerce("0x40000000000003", CAP).unwrap(),
        18014398509481988.0
    );
}

// distinguish the high-exponent tie from the final finite integer rounding bin
#[test]
fn rounds_radix_overflow_and_still_validates_the_suffix() {
    let finite = format!("0b{}0{}", "1".repeat(53), "1".repeat(970));
    let halfway = format!("0b{}{}", "1".repeat(54), "0".repeat(970));
    assert_eq!(coerce(&finite, CAP).unwrap(), f64::MAX);
    assert_eq!(coerce(&halfway, CAP).unwrap(), f64::INFINITY);
    let overflow = format!("0x1{}", "0".repeat(256));
    assert_eq!(coerce(&overflow, CAP).unwrap(), f64::INFINITY);
    assert!(coerce(&(overflow + "G"), CAP).unwrap().is_nan());
}
