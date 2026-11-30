use super::*;

#[test]
// apply the empty-attribute default before javascript whitespace conversion
fn parses_string_numeric_literal_boundaries() {
    assert_eq!(start(""), 1.0);
    assert_eq!(start(" \u{00a0}\u{feff}"), 0.0);
    assert_eq!(start("0x20000000000001"), 9_007_199_254_740_992.0);
    assert_eq!(start("0b101"), 5.0);
    assert_eq!(start("0O77"), 63.0);
    assert_eq!(start("+.5"), 0.5);
    assert!(start("+0x10").is_nan());
    assert!(start("1e").is_nan());
    assert_eq!(start("1e309"), f64::INFINITY);
    assert!(start("-0").is_sign_negative());
}

#[test]
// preserve the installed alphabetic formatter's coercion quirks
fn formats_alphabetic_markers() {
    assert_eq!(number(1.0, "a"), Ok("a".into()));
    assert_eq!(number(27.0, "A"), Ok("AA".into()));
    assert_eq!(number(0.0, "a"), Ok("`".into()));
    assert_eq!(number(-1.0, "A"), Ok("?".into()));
    assert_eq!(number(f64::NAN, "a"), Ok("\0".into()));
    assert_eq!(number(9_007_199_254_740_992.0, "a"), Ok("f".into()));
}

#[test]
// match normal and pathological Roman conversion or its reference exception
fn formats_roman_markers() {
    assert_eq!(number(3999.0, "I"), Ok("MMMCMXCIX".into()));
    assert_eq!(number(4000.0, "i"), Ok("mundefined".into()));
    assert_eq!(number(-2.0, "I"), Ok("XCII".into()));
    assert_eq!(number(0.1, "i"), Ok("xci".into()));
    assert_eq!(number(f64::NAN, "I"), Ok("CMXCIX".into()));
    assert_eq!(number(4_294_967_295.0, "I"), Err(MarkerError::Rejected));
}

#[test]
// use ECMAScript exponent thresholds and spellings for decimal list markers
fn formats_decimal_markers() {
    assert_eq!(number(-0.0, "1"), Ok("0".into()));
    assert_eq!(number(1e-7, "other"), Ok("1e-7".into()));
    assert_eq!(number(1e-6, "1"), Ok("0.000001".into()));
    assert_eq!(number(1e21, "1"), Ok("1e+21".into()));
    assert_eq!(
        number(9_007_199_254_740_991.0, "1"),
        Ok("9007199254740991".into())
    );
    assert_eq!(number(f64::INFINITY, "1"), Ok("Infinity".into()));
    assert_eq!(number(f64::NAN, "1"), Ok("NaN".into()));
    assert_eq!(
        number(f64::from_bits(0x4305_541a_096f_dae2), "1"),
        Ok("750430664391516.2".into())
    );
    assert_eq!(
        number(f64::from_bits(0xc2ef_160e_98b7_3a84), "1"),
        Ok("-273436757047764.12".into())
    );
}
